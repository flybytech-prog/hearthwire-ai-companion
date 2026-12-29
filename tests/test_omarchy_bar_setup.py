"""Task 015 A5b: ``--omarchy-setup add|remove --bar`` and the bar fields of status (R0c results).

Through cli.main with the test_omarchy_setup harness (tmp HOME, fake OMARCHY_PATH,
fake hyprctl). Fake Omarchy tools on PATH stand in for ``omarchy``,
``omarchy-plugin-catalog`` and ``omarchy-shell``. They behave as probe-0c.md
recorded: the catalog lists a new plugin folder only after a while (or after
``omarchy-shell shell rescanPlugins``), ``omarchy plugin enable`` adds
``{"id": ID}`` to ``bar.layout.right`` and ``omarchy plugin disable`` restores
shell.json byte for byte, except when the plugin folder is already gone (the
orphan stays). Every run is logged with its argv, OMARCHY_PATH, any
HEARTHWIRE_* name, and whether our manifest was there at that moment.

The packaged files are the real app/omarchy-bar/hearthwire-usage/ files
(read only), copied to a tmp "package" folder.
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from hearthwire import cli
from hearthwire.core import omarchysetup
from test_frontend import mutant
from test_omarchy_setup import FAKE_FILES, FRESH, Setup, mode

SOURCE = Path(__file__).resolve().parent.parent / "app" / "omarchy-bar" / "hearthwire-usage"
FILES = ("manifest.json", "BarWidget.qml", "BarLogic.js")
STOCK_SHELL = (b'{\n  "bar": {\n    "layout": {\n      "right": [\n        {\n          "id": "omarchy.tray"\n'
               b'        }\n      ]\n    }\n  },\n  "version": 1\n}\n')

TOOL = r'''#!{python}
import json, os, signal, sys, time
{files}
manifest = os.path.join(os.environ["FAKE_PLUGINS"], "hearthwire-usage", "manifest.json")
shell = os.environ["FAKE_SHELL"]
name, args = os.path.basename(sys.argv[0]), sys.argv[1:]
stall("start")
count = int(read("count." + name, "0")) + 1
put("count." + name, str(count).encode())
log("tools.log", json.dumps({{"tool": name, "argv": args, "omarchy": os.environ.get("OMARCHY_PATH"),
                             "hearthwire": sorted(k for k in os.environ if k.startswith("HEARTHWIRE_")),
                             "folder": os.path.exists(manifest)}}))
if read("spawn." + name) and count == 1:
    import subprocess
    grandchild = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"])
    put("pids." + name, f"{{os.getpid()}} {{grandchild.pid}}".encode())
if read("stop." + name) and count == 1:
    os.kill(os.getppid(), signal.SIGTERM)
time.sleep(float(read("sleep." + name, "0") or 0))
if name == "omarchy-plugin-catalog":
    listed = (os.path.exists(manifest) and not read("catalog-never")
              and (read("rescanned") or count >= int(read("catalog-from", "1"))))
    print(json.dumps([{{"id": "omarchy.tray"}}] + ([{{"id": "hearthwire.usage", "kinds": ["bar-widget"]}}] if listed else [])))
elif name == "omarchy-shell":
    if args == ["shell", "rescanPlugins"]:
        put("rescanned", b"1")
elif name == "omarchy":
    pre = os.path.join(fake, "pre-enable")
    if args[:2] == ["plugin", "enable"]:
        if count < int(read("enable-from", "1")):
            print("not known")
            sys.exit(1)
        with open(shell, "rb") as handle:
            before = handle.read()
        data = json.loads(before)
        right = data["bar"]["layout"]["right"]
        if {{"id": args[2]}} not in right:
            put(pre, before)
            right.append({{"id": args[2]}})
            put(shell, (json.dumps(data, indent=2, sort_keys=True) + "\n").encode())
        print("Enabled " + args[2])
    elif args[:2] == ["plugin", "disable"]:
        if read("disable-fails"):
            sys.exit(1)
        if os.path.exists(manifest) and os.path.exists(pre):
            with open(pre, "rb") as handle:
                restored = handle.read()
            put(shell, restored)
            os.unlink(pre)
        print("Disabled " + args[2])
    else:
        sys.exit(64)
else:
    sys.exit(64)
'''


def sha(data):
    return hashlib.sha256(data).hexdigest()


class Bar(Setup):
    def __init__(self, tmp_path, monkeypatch, capsys):
        super().__init__(tmp_path, monkeypatch, capsys)
        self.omarchy_config = self.config / "omarchy"
        self.plugins = self.omarchy_config / "plugins"
        self.plugins.mkdir(parents=True)
        for folder in (self.omarchy_config, self.plugins):
            folder.chmod(0o755)
        self.shell = self.omarchy_config / "shell.json"
        self.shell.write_bytes(STOCK_SHELL)
        self.shell.chmod(0o644)
        self.ours = self.plugins / "hearthwire-usage"
        self.package = tmp_path / "package" / "hearthwire-usage"
        self.package.mkdir(parents=True)
        for name in FILES:
            shutil.copyfile(SOURCE / name, self.package / name)
            (self.package / name).chmod(0o644)
        self.package.chmod(0o755)
        self.packaged = {name: (SOURCE / name).read_bytes() for name in FILES}
        monkeypatch.setattr(omarchysetup, "PACKAGED_BAR_DIR", str(self.package))
        monkeypatch.setattr(omarchysetup, "BAR_WAIT", 1.5)
        monkeypatch.setattr(omarchysetup, "BAR_POLL", 0.02)
        monkeypatch.setenv("FAKE_PLUGINS", str(self.plugins))
        monkeypatch.setenv("FAKE_SHELL", str(self.shell))
        for tool in ("omarchy", "omarchy-plugin-catalog", "omarchy-shell"):
            path = self.bin / tool
            path.write_text(TOOL.format(python=sys.executable, files=FAKE_FILES))
            path.chmod(0o755)
        self.bar_file = self.state_dir / "bar" / "usage.json"
        self.asked = []  # What the helper asked its tool runner for, also when the deadline refused the start.
        self.children = children = []  # What it started, also when the tool was killed before its log line.

        class Recorded(subprocess.Popen):
            def __init__(self, argv, *args, **kwargs):
                super().__init__(argv, *args, **kwargs)
                children.append(([os.path.basename(argv[0]), *argv[1:]], self))

        monkeypatch.setattr(subprocess, "Popen", Recorded)

    def run(self, *argv, module=None):
        module = module or omarchysetup
        real = module._omarchy_run

        def recorded(tool, args, *rest, **kwargs):
            self.asked.append([os.path.basename(tool), *args])
            return real(tool, args, *rest, **kwargs)

        with self.monkeypatch.context() as patch:
            patch.setattr(module, "_omarchy_run", recorded)
            return super().run(*argv, module=module)

    def started(self):
        return [command for command, _ in self.children]

    def tools(self):
        log = self.fake / "tools.log"
        return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []

    def commands(self):
        return [[entry["tool"], *entry["argv"]] for entry in self.tools()]

    def clear_tools(self):
        self.asked.clear()
        self.children.clear()
        (self.fake / "tools.log").unlink(missing_ok=True)
        for counter in self.fake.glob("count.omarchy*"):
            counter.unlink()

    def entry(self, files=None):
        return {"pluginId": "hearthwire.usage", "files": {name: sha((files or self.packaged)[name]) for name in FILES}}


@pytest.fixture
def bar(tmp_path, monkeypatch, capsys):
    return Bar(tmp_path, monkeypatch, capsys)


INSTALLED = {**FRESH, "bar": True}
ENABLE = ["omarchy", "plugin", "enable", "hearthwire.usage"]
DISABLE = ["omarchy", "plugin", "disable", "hearthwire.usage"]


def test_add_the_bar(bar, monkeypatch):
    monkeypatch.setenv("HEARTHWIRE_FRONTEND", "app")
    assert bar.run("add", "--bar") == INSTALLED
    for name in FILES:
        assert (bar.ours / name).read_bytes() == bar.packaged[name] and mode(bar.ours / name) == 0o600
    assert mode(bar.ours) == 0o700
    assert sorted(os.listdir(bar.ours)) == sorted(FILES)
    assert bar.state()["bar"] == bar.entry()
    assert bar.commands() == [["omarchy-plugin-catalog"], ENABLE]
    assert {entry["omarchy"] for entry in bar.tools()} == {str(bar.omarchy)}
    assert all(entry["hearthwire"] == [] and entry["folder"] for entry in bar.tools())
    assert {"id": "hearthwire.usage"} in json.loads(bar.shell.read_bytes())["bar"]["layout"]["right"]
    bar.clear_tools()
    assert bar.run("status") == INSTALLED
    assert bar.tools() == []  # Status runs no Omarchy tool.


def configure(bar, module):
    """A mutant copy gets the same package folder and waits as the fixture gave the real module."""
    module.PACKAGED_BAR_DIR, module.BAR_WAIT, module.BAR_POLL = str(bar.package), 1.5, 0.02
    return module


def remove_problems(bar, module):
    """Disable FIRST, while our folder is still there; then our folder and the bar file go; shell.json as before."""
    if module is not omarchysetup:
        configure(bar, module)
    bar.run("add", "--bar", module=module)
    bar.bar_file.parent.mkdir(parents=True, mode=0o700)
    bar.bar_file.write_text("{}")
    (bar.bar_file.parent / ".usage.json.0123456789abcdef.tmp").write_text("{")
    bar.clear_tools()
    reply = bar.run("remove", "--bar", module=module)
    problems = [] if reply == FRESH else [f"reply {reply}"]
    if [entry for entry in bar.tools() if [entry["tool"], *entry["argv"]] == DISABLE] != \
            [{"tool": "omarchy", "argv": DISABLE[1:], "omarchy": str(bar.omarchy), "hearthwire": [], "folder": True}]:
        problems.append(f"disable: {bar.tools()}")
    if bar.ours.exists() or bar.shell.read_bytes() != STOCK_SHELL:
        problems.append("not removed byte for byte")
    if bar.bar_file.parent.exists():
        problems.append("the bar file stayed")
    if not bar.state_file.exists() or bar.state()["bar"] is not None:
        problems.append("still recorded")
    return problems


def test_remove_disables_first_then_deletes(bar):
    assert remove_problems(bar, omarchysetup) == []


DISABLE_LINE = '            _omarchy_run(_which(OMARCHY_TOOL), ["plugin", "disable", PLUGIN_ID], omarchy)\n'
REMOVE_MUTATIONS = {
    "no disable": (DISABLE_LINE, "            pass\n"),
    "delete first": (DISABLE_LINE, "            [os.unlink(n, dir_fd=plugin) for n in os.listdir(plugin)] "
                                   "if plugin is not None else None\n" + DISABLE_LINE),
    "bar file kept": ("    _remove_bar_file(folder)\n", ""),
}


@pytest.mark.parametrize("name", sorted(REMOVE_MUTATIONS))
def test_proof_the_remove_rules_catch(bar, name):
    assert remove_problems(bar, mutant(omarchysetup, *REMOVE_MUTATIONS[name]))


def test_the_catalog_is_polled_then_rescanned(bar):
    bar.fake_file("catalog-from", "1000")
    assert bar.run("add", "--bar") == INSTALLED
    commands = bar.commands()
    rescans = [index for index, command in enumerate(commands) if command == ["omarchy-shell", "shell", "rescanPlugins"]]
    assert len(rescans) == 1 and commands[-2:] == [["omarchy-plugin-catalog"], ENABLE]
    assert commands[:rescans[0]] and set(map(tuple, commands[:rescans[0]])) == {("omarchy-plugin-catalog",)}


def failed_add_problems(bar, module, setting):
    bar.fake_file(*setting)
    before = bar.snapshot()
    reply = bar.run("add", "--bar", module=module)
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"reply {reply}"]
    if not bar.unchanged(before) or bar.ours.exists():
        problems.append("not undone")
    if bar.state_file.exists() and bar.state()["bar"] is not None:
        problems.append("recorded")
    return problems


def test_a_plugin_the_catalog_never_lists_is_undone(bar):
    assert failed_add_problems(bar, omarchysetup, ("catalog-never", "1")) == []
    assert ENABLE not in bar.commands()


def test_a_failing_enable_is_undone(bar):
    assert failed_add_problems(bar, omarchysetup, ("enable-from", "1000")) == []
    assert bar.commands()[-1] == DISABLE  # The undo disables first.


def test_enable_is_tried_again_while_the_shell_catches_up(bar):
    bar.fake_file("enable-from", "3")
    assert bar.run("add", "--bar") == INSTALLED
    assert bar.commands().count(ENABLE) == 3


def test_proof_the_undo_catches(bar):
    copy = mutant(omarchysetup, "        except (HelperError, termination.Stopped):\n            undo()\n            raise\n",
                  "        except (HelperError, termination.Stopped):\n            raise\n")
    assert failed_add_problems(bar, configure(bar, copy), ("catalog-never", "1"))


def stop_problems(bar, module, capsys):
    """A stop signal while the catalog is polled: our files go again, reply interrupted, exit 143."""
    bar.monkeypatch.setattr(cli, "omarchysetup", module)
    bar.fake_file("catalog-never", "1")
    bar.fake_file("stop.omarchy-plugin-catalog", "1")
    code = cli.main(["--omarchy-setup", "add", "--bar"])
    reply = json.loads(capsys.readouterr().out)
    problems = [] if (code, reply) == (143, {"ok": False, "error": "interrupted"}) else [f"{code} {reply}"]
    if bar.ours.exists() or ENABLE in bar.commands():
        problems.append("not undone")
    return problems


def test_a_stop_signal_undoes_the_add(bar, capsys):
    assert stop_problems(bar, omarchysetup, capsys) == []


def hung_problems(bar, module, capsys):
    """Review A3 L2: a stop signal while a tool hangs is acted on at once: its group is stopped, the add undone."""
    import time

    bar.monkeypatch.setattr(cli, "omarchysetup", module)
    bar.fake_file("stop.omarchy-plugin-catalog", "1")
    bar.fake_file("sleep.omarchy-plugin-catalog", "6")
    bar.fake_file("spawn.omarchy-plugin-catalog", "1")
    started = time.monotonic()
    code = cli.main(["--omarchy-setup", "add", "--bar"])
    elapsed = time.monotonic() - started
    reply = json.loads(capsys.readouterr().out)
    problems = [] if (code, reply) == (143, {"ok": False, "error": "interrupted"}) else [f"{code} {reply}"]
    if elapsed > 3.0:
        problems.append(f"took {elapsed:.1f} s")
    if bar.ours.exists():
        problems.append("not undone")
    pids = [int(pid) for pid in (bar.fake / "pids.omarchy-plugin-catalog").read_text().split()]
    deadline = time.monotonic() + 2.0
    while [pid for pid in pids if alive(pid)] and time.monotonic() < deadline:
        time.sleep(0.05)
    left = [pid for pid in pids if alive(pid)]
    for pid in left:
        os.kill(pid, 9)  # Never leave a sleeper behind, also when the check fails.
    if left:
        problems.append("the tool or a process of its group still runs")
    return problems


def alive(pid):
    """Running (a zombie waiting for its reaper counts as gone)."""
    try:
        with open(f"/proc/{pid}/stat") as handle:
            return handle.read().rsplit(")", 1)[1].split()[0] != "Z"
    except (FileNotFoundError, ProcessLookupError, IndexError):
        return False


def test_a_stop_signal_during_a_hung_tool_is_acted_on_at_once(bar, capsys):
    assert hung_problems(bar, omarchysetup, capsys) == []


def test_proof_the_hung_tool_check_catches(bar, capsys):
    copy = mutant(omarchysetup, '"OMARCHY_PATH": omarchy},\n                interruptible=interruptible, undo=undo)',
                  '"OMARCHY_PATH": omarchy},\n                interruptible=False, undo=undo)')
    assert hung_problems(bar, configure(bar, copy), capsys)


def budget_problems(bar, module):
    """Review A3 L2, round 3: one deadline for the whole add (64 s); here 1 s, with a catalog that hangs 5 s
    per call."""
    import time

    if module is not omarchysetup:
        configure(bar, module)
    module.ADD_BAR_DEADLINE = 1.0
    bar.fake_file("sleep.omarchy-plugin-catalog", "5")
    started = time.monotonic()
    reply = bar.run("add", "--bar", module=module)
    elapsed = time.monotonic() - started
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"reply {reply}"]
    if elapsed > 3.0:
        problems.append(f"took {elapsed:.1f} s")
    if bar.ours.exists():
        problems.append("not undone")
    return problems


def test_the_add_has_one_time_budget(bar, monkeypatch):
    monkeypatch.setattr(omarchysetup, "ADD_BAR_DEADLINE", omarchysetup.ADD_BAR_DEADLINE)
    assert (omarchysetup.ADD_BAR_DEADLINE, omarchysetup.UNDO_TIMEOUT) == (64.0, 4.0)
    assert budget_problems(bar, omarchysetup) == []


def test_proof_the_budget_catches(bar):
    assert budget_problems(bar, mutant(omarchysetup, "        timeout = _DEADLINE.cap(timeout)\n",
                                       "        _DEADLINE.cap(timeout)\n"))


def failed_state_write(monkeypatch):
    real = os.replace

    def replace(source, target, *args, **kwargs):
        if target == "omarchy-setup.json":
            raise OSError(5, "I/O error")
        return real(source, target, *args, **kwargs)

    monkeypatch.setattr(os, "replace", replace)
    return lambda: monkeypatch.setattr(os, "replace", real)


def rollback_disable_problems(bar, module):
    """Review A3 M1: enabled, then the state write fails and the undo's disable fails too: every file
    stays (deleting them would leave an orphan id); the next Add adopts them, Remove disables first."""
    if module is not omarchysetup:
        configure(bar, module)
    bar.fake_file("disable-fails", "1")
    restore = failed_state_write(bar.monkeypatch)
    reply = bar.run("add", "--bar", module=module)
    restore()
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"reply {reply}"]
    if not all((bar.ours / name).exists() and (bar.ours / name).read_bytes() == bar.packaged[name] for name in FILES):
        return problems + ["our files were deleted while the id may be in shell.json"]
    if DISABLE not in bar.commands():
        problems.append("the undo never tried to disable")
    (bar.fake / "disable-fails").unlink()
    if bar.run("add", "--bar", module=module) != INSTALLED:
        problems.append("the next add did not adopt")
    if bar.run("remove", "--bar", module=module) != FRESH or bar.ours.exists() or bar.shell.read_bytes() != STOCK_SHELL:
        problems.append("remove did not clean up")
    return problems


def test_a_failed_disable_in_the_undo_keeps_our_files(bar):
    assert rollback_disable_problems(bar, omarchysetup) == []


def test_proof_the_failed_disable_check_catches(bar):
    # "Delete anyway": the undo goes on to delete our files after its disable failed.
    copy = mutant(omarchysetup, "                    return\n            for name, old in reversed(written):",
                  "            for name, old in reversed(written):")
    assert rollback_disable_problems(bar, copy)


def test_a_failed_disable_in_remove_keeps_everything(bar):
    bar.run("add", "--bar")
    bar.fake_file("disable-fails", "1")
    before = bar.snapshot()
    assert bar.run("remove", "--bar") == {"ok": False, "error": "os-error"}
    assert bar.unchanged(before)
    assert bar.state()["bar"] == bar.entry()


def upgrade(bar):
    """A package upgrade: every packaged file changes."""
    for name in FILES:
        data = (bar.package / name).read_bytes()
        if name == "manifest.json":
            manifest = json.loads(data)
            manifest["version"] = "9.9.9"
            data = json.dumps(manifest).encode()
        else:
            data += b"\n// upgraded\n"
        (bar.package / name).write_bytes(data)


def finish(bar, module, then):
    """``add``: the whole catalog + enable path, then installed; ``remove``: disable, then nothing left."""
    bar.clear_tools()
    reply = bar.run(then, "--bar", module=module)
    if then == "add":
        if reply != INSTALLED or ENABLE not in bar.commands() or ["omarchy-plugin-catalog"] not in bar.commands():
            return [f"add after the cleanup entry: {reply} {bar.commands()}"]
        return []
    if reply != FRESH or bar.ours.exists() or DISABLE not in bar.commands() or bar.state()["bar"] is not None:
        return [f"remove after the cleanup entry: {reply} {bar.commands()}"]
    return []


def partial_remove_problems(bar, module, then):
    """Review A3 L1 + re-review: disabled, then a delete fails with files left. The state keeps them as a
    cleanup entry (enabled false), so after a package upgrade Add re-installs (catalog + enable) and Remove
    finishes; neither says unsafe-file."""
    if module is not omarchysetup:
        configure(bar, module)
    bar.run("add", "--bar", module=module)
    old = {name: sha(bar.packaged[name]) for name in FILES}
    real = os.unlink

    def unlink(path, *args, **kwargs):
        if os.fsdecode(path) == "BarLogic.js":
            raise OSError(16, "busy")
        return real(path, *args, **kwargs)

    bar.monkeypatch.setattr(os, "unlink", unlink)
    reply = bar.run("remove", "--bar", module=module)
    bar.monkeypatch.setattr(os, "unlink", real)
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"remove: {reply}"]
    if bar.state()["bar"] != {"pluginId": "hearthwire.usage", "files": old, "enabled": False, "pending": "cleanup"}:
        problems.append(f"state after the failed delete: {bar.state()['bar']}")
    if not (bar.ours / "BarLogic.js").exists() or (bar.ours / "manifest.json").exists():
        problems.append("the delete did not stop where it failed")
    if bar.run("status", module=module)["bar"] is not None:
        problems.append("status")
    upgrade(bar)
    return problems + finish(bar, module, then)


@pytest.mark.parametrize("then", ["add", "remove"])
def test_a_partly_failed_remove_survives_an_upgrade(bar, then):
    assert partial_remove_problems(bar, omarchysetup, then) == []


PENDING_MUTATIONS = {
    "L1 entry dropped": ("            pending = _pending_entry(current, False)\n", "            pending = None\n"),
    "a cleanup entry taken as installed": ('            if not isinstance(installed, dict) or installed.get("pending"):\n',
                                           "            if not isinstance(installed, dict):\n"),
}


@pytest.mark.parametrize("name,then", [("L1 entry dropped", "add"), ("L1 entry dropped", "remove"),
                                       ("a cleanup entry taken as installed", "add")])
def test_proof_the_cleanup_entry_is_needed(bar, name, then):
    assert partial_remove_problems(bar, mutant(omarchysetup, *PENDING_MUTATIONS[name]), then)


def failed_rollback_problems(bar, module, then):
    """Review A3 M1 + re-review: the enable never works and the undo's disable fails: the kept files are
    recorded as a cleanup entry (enabled unknown), so after an upgrade Add and Remove still succeed."""
    if module is not omarchysetup:
        configure(bar, module)
    bar.fake_file("enable-from", "1000")
    bar.fake_file("disable-fails", "1")
    reply = bar.run("add", "--bar", module=module)
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"add: {reply}"]
    entry = bar.state()["bar"] if bar.state_file.exists() else None
    if entry != {"pluginId": "hearthwire.usage", "files": {name: sha(bar.packaged[name]) for name in FILES},
                 "enabled": None, "pending": "cleanup"}:
        problems.append(f"state after the failed rollback: {entry}")
    if not all((bar.ours / name).exists() for name in FILES):
        problems.append("files deleted")
    (bar.fake / "enable-from").unlink()
    (bar.fake / "disable-fails").unlink()
    upgrade(bar)
    return problems + finish(bar, module, then)


@pytest.mark.parametrize("then", ["add", "remove"])
def test_a_failed_rollback_survives_an_upgrade(bar, then):
    assert failed_rollback_problems(bar, omarchysetup, then) == []


@pytest.mark.parametrize("then", ["add", "remove"])
def test_proof_the_rollback_entry_is_needed(bar, then):
    copy = mutant(omarchysetup, '                        _write_state(folder, {**state, "bar": _pending_entry(on_disk, None)})\n',
                  "                        pass\n")
    assert failed_rollback_problems(bar, copy, then)


def test_the_state_file_takes_only_exact_cleanup_entries(bar):
    bar.run("add", "--bar")
    state = bar.state()
    good = {"pluginId": "hearthwire.usage", "files": {"BarLogic.js": "a" * 64}, "enabled": False, "pending": "cleanup"}
    for odd in ({**good, "pending": "later"}, {**good, "enabled": True}, {**good, "enabled": 0},
                {**good, "files": {"Other.qml": "a" * 64}},
                {key: value for key, value in good.items() if key != "enabled"}):
        bar.state_file.write_text(json.dumps({**state, "bar": odd}))
        # 0 == False in Python: only the identity check refuses it (enabled is false or null, nothing else).
        assert omarchysetup.parse_state(bar.state_file.read_bytes())["bar"] is None
        assert bar.run("status")["bar"] is None
    bar.state_file.write_text(json.dumps({**state, "bar": good}))
    assert bar.run("status") == {**INSTALLED, "bar": None}


def undo_order_problems(bar, module, monkeypatch):
    """The undo of a failed add deletes manifest.json first (it was written last)."""
    if module is not omarchysetup:
        configure(bar, module)
    bar.fake_file("catalog-never", "1")
    unlinked = []
    real_unlink = os.unlink

    def unlink(path, *args, **kwargs):
        unlinked.append(os.fsdecode(path))
        return real_unlink(path, *args, **kwargs)

    monkeypatch.setattr(os, "unlink", unlink)
    try:
        reply = bar.run("add", "--bar", module=module)
    finally:
        monkeypatch.setattr(os, "unlink", real_unlink)
    ours = [name for name in unlinked if name in FILES]
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"reply {reply}"]
    if ours[:1] != ["manifest.json"] or sorted(ours) != sorted(FILES):
        problems.append(f"undo deleted {ours}")
    return problems


def test_the_undo_deletes_the_manifest_first(bar, monkeypatch):
    assert undo_order_problems(bar, omarchysetup, monkeypatch) == []


def test_proof_the_undo_order_catches(bar, monkeypatch):
    copy = mutant(omarchysetup, "            for name, old in reversed(written):  # manifest.json first",
                  "            for name, old in written:  # manifest.json first")
    assert undo_order_problems(bar, copy, monkeypatch)


def order_problems(bar, module, monkeypatch):
    """Review A3 L3: manifest.json is written last and deleted first."""
    if module is not omarchysetup:
        configure(bar, module)
    renamed, unlinked = [], []
    real_rename, real_unlink = os.rename, os.unlink

    def rename(source, target, *args, **kwargs):
        renamed.append(os.fsdecode(target))
        return real_rename(source, target, *args, **kwargs)

    def unlink(path, *args, **kwargs):
        unlinked.append(os.fsdecode(path))
        return real_unlink(path, *args, **kwargs)

    monkeypatch.setattr(os, "rename", rename)
    monkeypatch.setattr(os, "unlink", unlink)
    try:
        bar.run("add", "--bar", module=module)
        bar.run("remove", "--bar", module=module)
    finally:
        monkeypatch.setattr(os, "rename", real_rename)
        monkeypatch.setattr(os, "unlink", real_unlink)
    ours_written = [name for name in renamed if name in FILES]
    ours_deleted = [name for name in unlinked if name in FILES]
    problems = []
    if ours_written[-1:] != ["manifest.json"] or sorted(ours_written) != sorted(FILES):
        problems.append(f"written {ours_written}")
    if ours_deleted[:1] != ["manifest.json"] or sorted(ours_deleted) != sorted(FILES):
        problems.append(f"deleted {ours_deleted}")
    return problems


def test_the_manifest_is_written_last_and_deleted_first(bar, monkeypatch):
    assert order_problems(bar, omarchysetup, monkeypatch) == []


@pytest.mark.parametrize("old,new", [
    ('BAR_WRITE_ORDER = ("BarWidget.qml", "BarLogic.js", "manifest.json")',
     'BAR_WRITE_ORDER = ("manifest.json", "BarWidget.qml", "BarLogic.js")'),
    ('                for name in sorted(names, key=lambda entry: entry != "manifest.json"):',
     '                for name in sorted(names, key=lambda entry: entry == "manifest.json"):'),
])
def test_proof_the_order_catches(bar, monkeypatch, old, new):
    assert order_problems(bar, mutant(omarchysetup, old, new), monkeypatch)


def test_update_replaces_the_files_in_place(bar):
    bar.run("add", "--bar")
    newer = bar.packaged["BarLogic.js"] + b"\n// newer\n"
    (bar.package / "BarLogic.js").write_bytes(newer)
    assert bar.run("status") == {**INSTALLED, "barOutdated": True}
    bar.clear_tools()
    assert bar.run("add", "--bar") == INSTALLED
    assert bar.tools() == []  # No catalog, no disable/enable (R0c).
    assert (bar.ours / "BarLogic.js").read_bytes() == newer and mode(bar.ours / "BarLogic.js") == 0o600
    assert bar.state()["bar"] == bar.entry({**bar.packaged, "BarLogic.js": newer})


def test_the_bar_is_removed_with_files_of_an_older_package(bar):
    bar.run("add", "--bar")
    (bar.package / "BarLogic.js").write_bytes(b"// newer package\n")
    assert bar.run("remove", "--bar") == FRESH  # The state file's hashes say the old files are ours.
    assert not bar.ours.exists()


EDITS = {
    "an edited file": lambda bar: (bar.ours / "BarWidget.qml").write_bytes(b"// mine\n"),
    "an extra file": lambda bar: (bar.ours / "Extra.qml").write_text("Item {}\n"),
    "a linked file": lambda bar: ((bar.ours / "BarLogic.js").unlink(),
                                  (bar.ours / "BarLogic.js").symlink_to(bar.package / "BarLogic.js")),
    "an open folder": lambda bar: bar.ours.chmod(0o777),
}


@pytest.mark.parametrize("name", sorted(EDITS))
def test_our_folder_edited_is_refused(bar, name):
    bar.run("add", "--bar")
    EDITS[name](bar)
    bar.clear_tools()
    before = bar.snapshot()
    for operation in ("add", "remove"):
        assert bar.run(operation, "--bar") == {"ok": False, "error": "unsafe-file"}
    assert bar.unchanged(before) and bar.tools() == []
    assert bar.run("status")["bar"] is None


def test_a_folder_of_ours_left_unrecorded_is_adopted(bar):
    """A kill before the state file was written: the exact packaged files are ours."""
    bar.ours.mkdir(mode=0o700)
    for name in FILES:
        (bar.ours / name).write_bytes(bar.packaged[name])
    assert bar.run("add", "--bar") == INSTALLED


def test_a_foreign_folder_is_refused(bar):
    bar.ours.mkdir(mode=0o700)
    (bar.ours / "manifest.json").write_text('{"id": "someone.else"}')
    before = bar.snapshot()
    assert bar.run("add", "--bar") == {"ok": False, "error": "unsafe-file"}
    assert bar.unchanged(before) and bar.tools() == []


def test_a_linked_plugin_folder_is_refused(bar):
    elsewhere = bar.tmp / "elsewhere"
    elsewhere.mkdir()
    bar.ours.symlink_to(elsewhere)
    assert bar.run("add", "--bar") == {"ok": False, "error": "unsafe-file"}
    assert os.listdir(elsewhere) == [] and bar.tools() == []


@pytest.mark.parametrize("change", ["no package", "a linked package file", "a writable package file",
                                    "a foreign manifest id", "an oversize package file"])
def test_a_bad_package_changes_nothing(bar, change):
    if change == "no package":
        shutil.rmtree(bar.package)
    elif change == "a linked package file":
        (bar.package / "BarLogic.js").unlink()
        (bar.package / "BarLogic.js").symlink_to(SOURCE / "BarLogic.js")
    elif change == "a writable package file":
        (bar.package / "BarWidget.qml").chmod(0o666)
    elif change == "a foreign manifest id":
        (bar.package / "manifest.json").write_text('{"id": "someone.else"}')
    else:
        (bar.package / "BarLogic.js").write_bytes(b"x" * (64 * 1024 + 1))
    before = bar.snapshot()
    reply = bar.run("add", "--bar")
    assert reply["ok"] is False and reply["error"] in ("missing-tool", "unsafe-file", "os-error")
    assert bar.unchanged(before) and not bar.ours.exists() and bar.tools() == []


@pytest.mark.parametrize("tool", ["omarchy", "omarchy-plugin-catalog", "omarchy-shell"])
def test_a_missing_tool_changes_nothing(bar, tool):
    (bar.bin / tool).unlink()
    before = bar.snapshot()
    assert bar.run("add", "--bar") == {"ok": False, "error": "missing-tool"}
    assert bar.unchanged(before) and not bar.ours.exists()


def test_tools_below_omarchy_path_are_never_run(bar):
    """The tools are taken from PATH only, even when $OMARCHY_PATH/bin has them."""
    (bar.omarchy / "bin").mkdir()
    for tool in ("omarchy", "omarchy-plugin-catalog", "omarchy-shell"):
        planted = bar.omarchy / "bin" / tool
        planted.write_text("#!/bin/sh\necho planted >> \"$FAKE_HYPR/planted.log\"\nexit 1\n")
        planted.chmod(0o755)
        (bar.bin / tool).unlink()
    assert bar.run("add", "--bar") == {"ok": False, "error": "missing-tool"}
    assert not (bar.fake / "planted.log").exists()


@pytest.mark.parametrize("change", ["no plugins folder", "omarchy-missing"])
def test_not_omarchy(bar, monkeypatch, change):
    if change == "no plugins folder":
        bar.plugins.rmdir()
    else:
        monkeypatch.setenv("OMARCHY_PATH", str(bar.tmp / "missing"))
    before = bar.snapshot()
    assert bar.run("add", "--bar") == {"ok": False, "error": "not-omarchy"}
    assert bar.unchanged(before) and bar.tools() == []


def test_an_orphan_is_reported_never_edited(bar):
    """Our folder deleted while enabled: the id stays in shell.json (R0c); status says so, nobody edits it."""
    bar.run("add", "--bar")
    shutil.rmtree(bar.ours)
    enabled = bar.shell.read_bytes()
    assert bar.run("status") == {**INSTALLED, "bar": None, "barOrphan": True}
    assert bar.run("remove", "--bar") == {**FRESH, "barOrphan": True}
    assert bar.shell.read_bytes() == enabled  # Disable ran; the orphan stays; we never write shell.json.
    assert DISABLE in bar.commands()


def test_remove_with_nothing_installed_runs_no_tool_but_removes_the_bar_file(bar):
    bar.bar_file.parent.mkdir(parents=True, mode=0o700)
    bar.bar_file.write_text("{}")
    (bar.bar_file.parent / "notes.txt").write_text("mine")
    for tool in ("omarchy", "omarchy-plugin-catalog", "omarchy-shell"):
        (bar.bin / tool).unlink()
    assert bar.run("remove", "--bar") == FRESH
    assert not bar.bar_file.exists() and (bar.bar_file.parent / "notes.txt").exists()


def undeletable_bar_file_problems(bar, module):
    """The bar file holds usage numbers: a delete that fails is os-error, never a silent ok (final review nit)."""
    bar.bar_file.parent.mkdir(parents=True, mode=0o700)
    bar.bar_file.write_text("{}")
    real = os.unlink

    def unlink(path, *args, **kwargs):
        if os.fsdecode(path) == "usage.json":
            raise OSError(16, "busy")
        return real(path, *args, **kwargs)

    bar.monkeypatch.setattr(os, "unlink", unlink)
    reply = bar.run("remove", "--bar", module=module)
    bar.monkeypatch.setattr(os, "unlink", real)
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"reply {reply}"]
    return problems + ([] if bar.bar_file.exists() else ["the file went anyway"])


def test_a_bar_file_that_cannot_be_deleted_is_reported(bar):
    assert undeletable_bar_file_problems(bar, omarchysetup) == []


def test_proof_the_bar_file_delete_check_catches(bar):
    copy = configure(bar, mutant(omarchysetup, "                _delete(bar, name)\n", "                _unlink(bar, name)\n"))
    assert undeletable_bar_file_problems(bar, copy)


def test_shell_json_is_never_written_by_the_helper(bar, monkeypatch):
    """Only the fake Omarchy tool (a child) writes shell.json: the helper process never opens it for writing."""
    import builtins

    written = []
    real_open, real_builtin = os.open, builtins.open

    def spy_open(path, flags, *args, **kwargs):
        if os.fsdecode(path).endswith("shell.json") and flags & (os.O_WRONLY | os.O_RDWR):
            written.append(path)
        return real_open(path, flags, *args, **kwargs)

    def spy_builtin(file, mode="r", *args, **kwargs):
        if isinstance(file, (str, os.PathLike)) and os.fspath(file).endswith("shell.json") and set(mode) & set("wa+x"):
            written.append(file)
        return real_builtin(file, mode, *args, **kwargs)

    monkeypatch.setattr(os, "open", spy_open)
    monkeypatch.setattr(builtins, "open", spy_builtin)
    try:
        bar.run("add", "--bar")
        bar.run("remove", "--bar")
    finally:
        monkeypatch.setattr(os, "open", real_open)
        monkeypatch.setattr(builtins, "open", real_builtin)
    assert written == [] and bar.shell.read_bytes() == STOCK_SHELL


def test_the_state_file_takes_only_an_exact_bar_entry(bar):
    bar.run("add", "--bar")
    state = bar.state()
    for odd in ({**state["bar"], "pluginId": "someone.else"}, {**state["bar"], "extra": 1},
                {"pluginId": "hearthwire.usage", "files": {"manifest.json": "0" * 64}}):
        bar.state_file.write_text(json.dumps({**state, "bar": odd}))
        assert bar.run("status")["bar"] is None  # Our files there, but no valid record: can't tell.
