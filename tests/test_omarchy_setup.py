"""Task 015 A2/A3: ``--omarchy-setup status|add|remove`` (core/omarchysetup.py), through cli.main.

Everything runs in tmp_path: HOME (so ``~/.config`` and ``~/.local/state``),
a fake ``$OMARCHY_PATH`` folder and a fake ``hyprctl`` on PATH. The fake
prints tests/fixtures/omarchy_binds.json for ``binds -j``, ``ok`` for
``reload``, the stock reply (auto-reload on, tests/fixtures/omarchy_getoption_*.json)
for ``getoption misc:disable_autoreload -j``, and for ``configerrors`` the R0
stock output (two blank lines) plus, while our module exists (and holds
``error-trigger``), one of the R0 error formats
(tests/fixtures/omarchy_configerrors_*.txt). It logs every argv, and the
monotonic time of each ``reload`` (F1: reload spacing).

Security rules carry a ``*_problems`` check that is [] for the real module
and non-empty for a mutant with the rule taken out (``test_proof_*``).
"""

import builtins
import hashlib
import json
import os
import re
import signal
import stat
import sys
import time
from pathlib import Path

import pytest

from conftest import fixture
from hearthwire import cli
from hearthwire.core import omarchysetup, webdata
from test_frontend import mutant

# The files of every fake tool here and in test_omarchy_bar_setup. The helper may kill a tool at any moment, so a
# file is replaced as a whole and a log line is one write. "stall" holds one moment, "TOOL ARGS: MOMENT": the tool
# makes "stalled" there and hangs until it is killed.
FAKE_FILES = r'''
fake = os.environ["FAKE_HYPR"]


def read(name, default=""):
    try:
        with open(os.path.join(fake, name)) as handle:
            return handle.read()
    except FileNotFoundError:
        return default


def stall(moment):
    if read("stall") == " ".join([os.path.basename(sys.argv[0]), *sys.argv[1:]]) + ": " + moment:
        open(os.path.join(fake, "stalled"), "w").close()
        time.sleep(30)


def put(name, data):
    path, part = os.path.join(fake, name), os.path.join(fake, "part." + str(os.getpid()))
    with open(part, "wb") as handle:
        handle.write(data)
    if os.path.exists(path):
        os.chmod(part, os.stat(path).st_mode & 0o777)
    stall("put " + name)
    os.replace(part, path)


def log(name, line):
    descriptor = os.open(os.path.join(fake, name), os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
    os.write(descriptor, (line + "\n").encode())
    os.close(descriptor)
'''

HYPRCTL = r'''#!{python}
import json, os, re, sys, time
{files}


def on_disk():
    """Our module as Hyprland would load it now: only while hyprland.lua requires it."""
    hypr = os.environ["FAKE_HYPR_DIR"]
    try:
        with open(os.path.join(hypr, "hyprland.lua"), "rb") as handle:
            config = handle.read()
        with open(os.path.join(hypr, "hearthwire.lua"), "rb") as handle:
            module = handle.read()
    except FileNotFoundError:
        return ""
    return module.decode("latin-1") if b'require("hypr.hearthwire")' in config else ""


MASKS = dict(SHIFT=1, CTRL=4, ALT=8, SUPER=64)
args = sys.argv[1:]
command = args[0] if args else ""
count = int(read("count." + command, "0")) + 1
put("count." + command, str(count).encode())
log("calls.log", json.dumps(args))
log(command + "-times.log", repr(time.monotonic()))
# What Hyprland has loaded: "disk" (it reloads on every write), "reload" (only at a reload), "never" (frozen),
# "fixed" (binds.json alone, no bind of ours added).
loads = read("loads", "disk")
if args == ["reload"] and loads == "reload":
    put("loaded.lua", on_disk().encode())
loaded = on_disk() if loads == "disk" else read("loaded.lua")
time.sleep(float(read("sleep." + command, "0") or 0))
if args == ["binds", "-j"]:
    text = read("binds.json", "[]")
    bound = re.search(r'hl\.bind\("([A-Z0-9 +]+)"', loaded)
    try:
        binds = json.loads(text)
    except ValueError:
        binds = None
    if bound and loads != "fixed" and isinstance(binds, list):
        *modifiers, key = bound.group(1).split(" + ")
        binds.append(dict(modmask=sum(MASKS[name] for name in modifiers), key=key, description="Hearthwire",
                          dispatcher="exec"))
        text = json.dumps(binds)
    sys.stdout.write(text)
elif args == ["reload"]:
    if read("swap-config-on-reload") and count == 1:
        config = os.path.join(os.environ["FAKE_HYPR_DIR"], "hyprland.lua")
        os.replace(config, config + ".moved")
        os.symlink(config + ".moved", config)
    if read("stop-on-reload") and count == 1:
        import signal
        os.kill(os.getppid(), signal.SIGTERM)
    sys.stdout.write("ok")
elif args == ["getoption", "misc:disable_autoreload", "-j"]:
    sys.stdout.write(read("getoption.json"))
elif args == ["configerrors"]:
    out = read("configerrors.txt", "\n\n")
    if loaded and read("error-trigger") in loaded and count >= int(read("error-from", "0") or 0):
        out += read("module-errors.txt")
    sys.stdout.write(out)
else:
    sys.exit(64)
failing = read("fail-from." + command)
sys.exit(1 if failing and count >= int(failing) else 0)
'''

STOCK = b'-- Omarchy\nrequire("default.hypr.omarchy")\n\nrequire("hypr.bindings")\n'
# Written out by hand from the plan (task 015 "Keybind item"); never built with the module's code.
BLOCK = (b'\n-- >>> hearthwire (remove: hearthwire --omarchy-setup remove --keybind) >>>\n'
         b'require("hypr.hearthwire")\n-- <<< hearthwire <<<\n')


def golden_module(lua_key):
    return (
        "-- Managed by Hearthwire; `hearthwire --omarchy-setup remove --keybind` deletes it.\n"
        f'hl.bind("{lua_key}", hl.dsp.exec_cmd("/usr/bin/hearthwire-hyprland --toggle"), '
        '{ description = "Hearthwire" })\n'
        'hl.window_rule({ name = "hearthwire-hyprland", match = { class = "hearthwire-hyprland" }, '
        "float = true, center = true })\n"
        'hl.window_rule({ name = "hearthwire-askpass", match = { class = "hearthwire-askpass" }, '
        "float = true, center = true })\n"
    ).encode()


DEFAULT_MODULE = golden_module("SUPER + SHIFT + U")
DESKTOP = (b"[Desktop Entry]\nType=Application\nName=Hearthwire\nExec=/usr/bin/hearthwire-hyprland --background\n"
           b"Icon=hearthwire\nX-Hearthwire-Managed=true\n")
FRESH = {"ok": True, "omarchy": True, "hyprland": "lua", "keybind": False, "key": None, "keyConflict": None,
         "autostart": False, "bar": False, "barOutdated": False, "barOrphan": False, "collectors": []}
BACKUP = re.compile(r"(hyprland|hearthwire)\.lua\.hearthwire-backup-[0-9]{8}T[0-9]{6}Z(\.[1-9][0-9]?)?")


def sha(data):
    return hashlib.sha256(data).hexdigest()


class Setup:
    def __init__(self, tmp_path, monkeypatch, capsys):
        self.tmp = tmp_path
        self.monkeypatch = monkeypatch
        self.capsys = capsys
        self.gap = 0.0  # F1: the spacing between two reload triggers (the spacing tests set it).
        self.home = tmp_path / "home"
        self.config = self.home / ".config"
        self.hypr = self.config / "hypr"
        self.hypr.mkdir(parents=True)
        for folder in (self.home, self.config, self.hypr):
            folder.chmod(0o755)
        self.config_file = self.hypr / "hyprland.lua"
        self.config_file.write_bytes(STOCK)
        self.config_file.chmod(0o644)
        self.module = self.hypr / "hearthwire.lua"
        self.autostart = self.config / "autostart"
        self.desktop = self.autostart / "hearthwire-hyprland.desktop"
        self.state_dir = self.home / ".local" / "state" / "hearthwire"
        self.state_file = self.state_dir / "omarchy-setup.json"
        monkeypatch.setenv("HOME", str(self.home))
        monkeypatch.delenv("XDG_CONFIG_HOME", raising=False)
        monkeypatch.delenv("XDG_STATE_HOME", raising=False)
        self.omarchy = tmp_path / "omarchy"
        self.omarchy.mkdir()
        self.omarchy.chmod(0o755)
        monkeypatch.setenv("OMARCHY_PATH", str(self.omarchy))
        self.bin = tmp_path / "bin"
        self.bin.mkdir()
        self.hyprctl = self.bin / "hyprctl"
        self.hyprctl.write_text(HYPRCTL.format(python=sys.executable, files=FAKE_FILES))
        self.hyprctl.chmod(0o755)
        monkeypatch.setenv("PATH", str(self.bin))
        self.fake = tmp_path / "fake"
        self.fake.mkdir()
        monkeypatch.setenv("FAKE_HYPR", str(self.fake))
        monkeypatch.setenv("FAKE_HYPR_DIR", str(self.hypr))
        self.fake_file("binds.json", fixture("omarchy_binds.json").read_text())
        self.fake_file("configerrors.txt", fixture("omarchy_configerrors_stock.txt").read_text())
        self.autoreload(True)

    def autoreload(self, on):
        """Hyprland's ``misc:disable_autoreload`` as the stock (on) or the user's (off) getoption reply."""
        self.fake_file("getoption.json", fixture(f"omarchy_getoption_autoreload_{'on' if on else 'off'}.json").read_text())

    def hyprland_loads(self, mode):
        """What Hyprland has loaded from now on (M1): "disk" (default: it reloads on every write), "reload"
        (only at a ``hyprctl reload``), "never" (frozen) or "fixed" (binds.json alone). Starts from what is
        loaded now: our module while hyprland.lua requires it."""
        config = self.config_file.read_bytes() if self.config_file.exists() else b""
        loaded = self.module.read_bytes() if self.module.exists() and b'require("hypr.hearthwire")' in config else b""
        (self.fake / "loaded.lua").write_bytes(loaded)
        self.fake_file("loads", mode)

    def fake_file(self, name, text):
        (self.fake / name).write_text(text)

    def module_errors(self, fixture_name, trigger="", error_from=0):
        self.fake_file("module-errors.txt", fixture(fixture_name).read_text())
        self.fake_file("error-trigger", trigger)
        self.fake_file("error-from", str(error_from))

    def run(self, *argv, module=None):
        """One ``--omarchy-setup`` run through cli.main; its one-line JSON reply (stderr must stay empty)."""
        module = module or omarchysetup
        self.monkeypatch.setattr(module, "ERROR_CHECK_DELAYS", (0.0, 0.0, 0.0))
        self.monkeypatch.setattr(module, "WRITE_GAP", self.gap)
        self.monkeypatch.setattr(cli, "omarchysetup", module)
        assert cli.main(["--omarchy-setup", *argv]) == 0
        captured = self.capsys.readouterr()
        assert captured.err == ""
        assert captured.out.count("\n") == 1
        return json.loads(captured.out)

    def add(self, key="SUPER+SHIFT+U", module=None):
        return self.run("add", "--keybind", "--key", key, module=module)

    def calls(self):
        log = self.fake / "calls.log"
        return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []

    def clear_calls(self):
        (self.fake / "calls.log").unlink(missing_ok=True)

    def state(self):
        return json.loads(self.state_file.read_text())

    def snapshot(self):
        """Every entry below HOME and the fake Omarchy folder: kind, mode and bytes (a link: its target)."""
        found = {}
        for root in (self.home, self.omarchy):
            for path in sorted(root.rglob("*")):
                info = os.lstat(path)
                if stat.S_ISLNK(info.st_mode):
                    found[str(path)] = ("link", os.readlink(path))
                elif stat.S_ISFIFO(info.st_mode):
                    found[str(path)] = ("fifo", stat.S_IMODE(info.st_mode))
                elif stat.S_ISDIR(info.st_mode):
                    found[str(path)] = ("dir", stat.S_IMODE(info.st_mode))
                else:
                    found[str(path)] = ("file", stat.S_IMODE(info.st_mode), path.read_bytes())
        return found

    def unchanged(self, before):
        """Every entry of ``before`` is still there as it was (new entries, such as the state folder, aside)."""
        return {path: value for path, value in self.snapshot().items() if path in before} == before

    def backups(self, prefix="hyprland"):
        return sorted(name for name in os.listdir(self.hypr) if BACKUP.fullmatch(name) and name.startswith(prefix)
                      and not (self.hypr / name).is_symlink())


@pytest.fixture
def setup(tmp_path, monkeypatch, capsys):
    return Setup(tmp_path, monkeypatch, capsys)


def mode(path):
    return stat.S_IMODE(os.lstat(path).st_mode)


# --- status ------------------------------------------------------------------------------------------


def test_status_on_a_fresh_omarchy(setup):
    assert setup.run("status") == FRESH
    assert setup.calls() == []
    assert not setup.state_dir.exists()  # status writes nothing


def test_status_names_the_hyprland_config(setup):
    setup.config_file.unlink()
    assert setup.run("status")["hyprland"] == "none"
    (setup.hypr / "hyprland.conf").write_text("bind = SUPER, W, killactive\n")
    assert setup.run("status")["hyprland"] == "conf"
    setup.config_file.symlink_to(setup.tmp / "elsewhere.lua")
    assert setup.run("status")["hyprland"] == "lua"


def test_status_works_in_both_modes(setup, monkeypatch):
    monkeypatch.setenv("HEARTHWIRE_FRONTEND", "app")
    assert setup.run("status") == FRESH
    monkeypatch.setenv("HEARTHWIRE_FRONTEND", "plasma")
    assert setup.run("status") == FRESH


# --- add, change and remove the keybind -------------------------------------------------------------------


def installed(key="SUPER+SHIFT+U", conflict=False):
    return {**FRESH, "keybind": True, "key": key, "keyConflict": conflict}


def test_add_a_keybind(setup):
    reply = setup.add()
    assert reply == installed()
    assert setup.module.read_bytes() == DEFAULT_MODULE
    assert mode(setup.module) == 0o600
    assert setup.config_file.read_bytes() == STOCK + BLOCK
    assert mode(setup.config_file) == 0o644
    (backup,) = setup.backups()
    assert (setup.hypr / backup).read_bytes() == STOCK and mode(setup.hypr / backup) == 0o600
    assert setup.state() == {"format": "hearthwire-omarchy-setup", "version": 1,
                             "keybind": {"key": "SUPER+SHIFT+U", "sha256": sha(DEFAULT_MODULE)},
                             "autostart": None, "bar": None}
    assert mode(setup.state_file) == 0o600 and mode(setup.state_dir) == 0o700
    # The first binds -j after the looks shows our bind (M1); the last is the status's (K1: keyConflict).
    assert setup.calls() == [["binds", "-j"], ["configerrors"], ["getoption", "misc:disable_autoreload", "-j"],
                             ["configerrors"], ["configerrors"], ["configerrors"], ["binds", "-j"], ["binds", "-j"]]
    assert sorted(os.listdir(setup.hypr)) == sorted(["hyprland.lua", "hearthwire.lua", backup])
    assert setup.run("status") == reply


@pytest.mark.parametrize("original", [STOCK, STOCK.rstrip(b"\n"), b"", b"-- one line, no newline",
                                      b"a\r\nb\r\n", b"\n\n\n", "-- caf\u00e9 \u2603\n".encode()])
def test_add_then_remove_is_byte_identical(setup, original):
    setup.config_file.write_bytes(original)
    setup.config_file.chmod(0o640)
    assert setup.add()["keybind"] is True
    assert setup.config_file.read_bytes() == original + BLOCK
    assert setup.run("remove", "--keybind") == FRESH
    assert setup.config_file.read_bytes() == original
    assert mode(setup.config_file) == 0o640
    assert not setup.module.exists()
    assert setup.state()["keybind"] is None


def remove_problems(setup, module):
    """Remove cuts exactly our block, wherever the user's lines are, and nothing else."""
    problems = []
    for before, after in ((STOCK, b""), (STOCK.rstrip(b"\n"), b"-- added by the user later\n"),
                          (b"", b"x = 1"), (STOCK, b"\n\n")):
        setup.config_file.write_bytes(before)
        setup.add(module=module)
        setup.config_file.write_bytes(setup.config_file.read_bytes() + after)
        reply = setup.run("remove", "--keybind", module=module)
        if reply != FRESH or setup.config_file.read_bytes() != before + after:
            problems.append(f"{before!r} + {after!r}: {reply}, {setup.config_file.read_bytes()!r}")
    return problems


REMOVE_MUTATIONS = {
    "strip around the block": ("hypr.config.replace(BLOCK, b\"\", 1),\n", "hypr.config.replace(BLOCK.strip(), b\"\", 1),\n"),
    "cut to the end": ("hypr.config.replace(BLOCK, b\"\", 1),\n", "hypr.config[:hypr.config.index(BLOCK)],\n"),
    "trim the user's end on add": ("    written = hypr.config if adopt else hypr.config + BLOCK\n",
                                   "    written = hypr.config if adopt else hypr.config.rstrip(b\"\\n\") + BLOCK\n"),
}


def test_remove_cuts_only_our_block(setup):
    assert remove_problems(setup, omarchysetup) == []


@pytest.mark.parametrize("name", sorted(REMOVE_MUTATIONS))
def test_proof_the_remove_check_catches(setup, name):
    assert remove_problems(setup, mutant(omarchysetup, *REMOVE_MUTATIONS[name]))


def test_change_the_key(setup):
    setup.add()
    setup.clear_calls()
    reply = setup.add("SUPER+CTRL+U")
    assert reply == installed("SUPER+CTRL+U")
    assert setup.module.read_bytes() == golden_module("SUPER + CTRL + U")
    assert mode(setup.module) == 0o600
    assert setup.config_file.read_bytes() == STOCK + BLOCK  # The block stays.
    (module_backup,) = setup.backups("hearthwire")
    assert (setup.hypr / module_backup).read_bytes() == DEFAULT_MODULE
    assert setup.state()["keybind"] == {"key": "SUPER+CTRL+U", "sha256": sha(golden_module("SUPER + CTRL + U"))}
    assert setup.calls() == [["binds", "-j"], ["configerrors"], ["getoption", "misc:disable_autoreload", "-j"],
                             ["configerrors"], ["configerrors"], ["configerrors"], ["binds", "-j"], ["binds", "-j"]]
    assert setup.run("remove", "--keybind") == FRESH
    assert setup.config_file.read_bytes() == STOCK and not setup.module.exists()


def test_adding_the_installed_key_again_changes_nothing(setup):
    setup.add()
    before = setup.snapshot()
    setup.clear_calls()
    assert setup.add() == installed()
    assert setup.calls() == [["binds", "-j"]] and setup.snapshot() == before  # The status's look only.


def test_remove_when_nothing_is_installed(setup):
    before = setup.snapshot()
    assert setup.run("remove", "--keybind") == FRESH
    assert setup.calls() == []
    assert setup.unchanged(before)
    new = sorted(path for path in setup.snapshot() if path not in before)
    assert new == sorted(str(path) for path in (setup.home / ".local", setup.home / ".local" / "state",
                                                setup.state_dir, setup.state_dir / "omarchy-setup.lock"))
    assert mode(setup.state_dir) == 0o700 and mode(setup.state_dir / "omarchy-setup.lock") == 0o600


def test_remove_keeps_an_edited_module_as_a_backup(setup):
    setup.add()
    setup.module.write_bytes(DEFAULT_MODULE + b"-- my own line\n")
    assert setup.run("remove", "--keybind") == FRESH
    assert not setup.module.exists() and setup.config_file.read_bytes() == STOCK
    (kept,) = setup.backups("hearthwire")
    assert (setup.hypr / kept).read_bytes() == DEFAULT_MODULE + b"-- my own line\n"


def test_remove_cleans_up_a_block_without_module(setup):
    setup.add()
    setup.module.unlink()
    assert setup.run("remove", "--keybind") == FRESH
    assert setup.config_file.read_bytes() == STOCK


def test_backups_keep_our_newest_three(setup):
    (setup.hypr / "hyprland.lua.hearthwire-backup-my-own").write_text("mine")
    (setup.hypr / "hyprland.lua.hearthwire-backup-19990101T000000Z").symlink_to(setup.tmp / "nowhere")
    for _ in range(3):
        setup.add()
        setup.run("remove", "--keybind")
    ours = setup.backups()
    assert len(ours) == 3
    assert all((setup.hypr / name).read_bytes() in (STOCK, STOCK + BLOCK) for name in ours)
    assert (setup.hypr / "hyprland.lua.hearthwire-backup-my-own").read_text() == "mine"
    assert (setup.hypr / "hyprland.lua.hearthwire-backup-19990101T000000Z").is_symlink()


# --- the key ----------------------------------------------------------------------------------------------

VECTORS = json.loads(fixture("omarchy_keys.json").read_text(encoding="utf-8"))
# Hand-worked: the Lua key text and Hyprland's modmask (SHIFT 1, CTRL 4, ALT 8, SUPER 64).
GOLDEN_KEYS = {
    "SUPER+SHIFT+U": ("SUPER + SHIFT + U", 65),
    "SUPER+CTRL+U": ("SUPER + CTRL + U", 68),
    "CTRL+ALT+1": ("CTRL + ALT + 1", 12),
    "ALT+F4": ("ALT + F4", 8),
    "CTRL+SHIFT+A": ("CTRL + SHIFT + A", 5),
    "SUPER+CTRL+ALT+SHIFT+Z": ("SUPER + CTRL + ALT + SHIFT + Z", 77),
    "SUPER+F11": ("SUPER + F11", 64),
}
# K1: SUPER with a digit is reserved (Omarchy's workspace keys are Lua binds that binds -j can't show).
SUPER_DIGITS = {key for key in VECTORS["valid"] if key.startswith("SUPER+") and key[-1].isdigit()}
_TOKENS = r"(SUPER|CTRL|ALT|SHIFT)( \+ (CTRL|ALT|SHIFT))* \+ ([A-Z0-9]|F[1-9]|F1[0-2])"


def test_the_golden_keys_are_valid_vectors():
    assert set(GOLDEN_KEYS) <= set(VECTORS["valid"])


@pytest.mark.parametrize("key", sorted(GOLDEN_KEYS))
def test_golden_module_bytes_and_modmask(setup, key):
    lua, mask = GOLDEN_KEYS[key]
    assert setup.add(key)["key"] == key
    assert setup.module.read_bytes() == golden_module(lua)
    setup.run("remove", "--keybind")
    name = key.split("+")[-1]
    setup.fake_file("binds.json", json.dumps([{"modmask": mask, "key": name.lower(), "description": "taken"}]))
    assert setup.add(key) == {"ok": False, "error": "key-taken"}


@pytest.mark.parametrize("key", VECTORS["valid"])
def test_every_valid_vector_installs_only_tokens(setup, key):
    reply = setup.add(key)
    if reply == {"ok": False, "error": "key-taken"}:
        assert key == "SUPER+W" or key in SUPER_DIGITS  # SUPER+W is taken in the binds fixture, as on stock.
        return
    assert reply["key"] == key
    lines = setup.module.read_bytes().split(b"\n")
    match = re.fullmatch(rb'hl\.bind\("(.*)", hl\.dsp\.exec_cmd\("/usr/bin/hearthwire-hyprland --toggle"\), '
                         rb'\{ description = "Hearthwire" \}\)', lines[1])
    assert match and re.fullmatch(_TOKENS, match.group(1).decode())
    assert lines[:1] + lines[2:] == DEFAULT_MODULE.split(b"\n")[:1] + DEFAULT_MODULE.split(b"\n")[2:]


def bad_key_problems(setup, module):
    """Every invalid vector: bad-key, no hyprctl, no file changed, and the value never echoed."""
    problems = []
    before = setup.snapshot()
    for key in VECTORS["invalid"]:
        reply = setup.add(key, module=module)
        if reply != {"ok": False, "error": "bad-key"}:
            problems.append(f"{key!r}: {reply}")
    if setup.calls():
        problems.append("hyprctl ran")
    if not setup.unchanged(before):
        problems.append("a file changed")
    if setup.module.exists():
        problems.append("a module was written")
    return problems


def test_every_invalid_vector_is_bad_key(setup):
    assert bad_key_problems(setup, omarchysetup) == []


GRAMMAR_MUTATIONS = {
    "ignore case": ('KEY_PATTERN = re.compile(r"(SUPER\\+)?(CTRL\\+)?(ALT\\+)?(SHIFT\\+)?([A-Z]|[0-9]|F[1-9]|F1[0-2])")',
                    'KEY_PATTERN = re.compile(r"(SUPER\\+)?(CTRL\\+)?(ALT\\+)?(SHIFT\\+)?([A-Z]|[0-9]|F[1-9]|F1[0-2])", '
                    're.IGNORECASE)'),
    "any digit": ("([A-Z]|[0-9]|F[1-9]|F1[0-2])\")", "([A-Z]|\\d|F[1-9]|F1[0-2])\")"),
    "a prefix match": ("    match = KEY_PATTERN.fullmatch(value)\n", "    match = KEY_PATTERN.match(value)\n"),
    "a search": ("    match = KEY_PATTERN.fullmatch(value)\n", "    match = KEY_PATTERN.search(value)\n"),
    "no main modifier needed": ('    if not {"SUPER", "CTRL", "ALT"} & set(modifiers):\n        return None\n', ""),
    "the console switch allowed": ('    if {"CTRL", "ALT"} <= set(modifiers) and _FUNCTION_KEY.fullmatch(key):\n'
                                   "        return None\n", ""),
    "F13 and up": ("([A-Z]|[0-9]|F[1-9]|F1[0-2])\")", "([A-Z]|[0-9]|F[1-9]|F1[0-9])\")"),
    "any order": ('KEY_PATTERN = re.compile(r"(SUPER\\+)?(CTRL\\+)?(ALT\\+)?(SHIFT\\+)?',
                  'KEY_PATTERN = re.compile(r"(SUPER\\+|CTRL\\+|ALT\\+|SHIFT\\+)?(SUPER\\+|CTRL\\+|ALT\\+|SHIFT\\+)?'
                  '(SUPER\\+|CTRL\\+|ALT\\+|SHIFT\\+)?(SUPER\\+|CTRL\\+|ALT\\+|SHIFT\\+)?'),
}


@pytest.mark.parametrize("name", sorted(GRAMMAR_MUTATIONS))
def test_proof_the_key_grammar_catches(setup, name):
    assert bad_key_problems(setup, mutant(omarchysetup, *GRAMMAR_MUTATIONS[name]))


def test_the_key_never_reaches_stderr_or_the_reply(setup, capsys):
    sentinel = "SUPER+U\") os.execute(\"SENTINEL-7f3a"
    assert setup.add(sentinel) == {"ok": False, "error": "bad-key"}
    with pytest.raises(SystemExit):
        cli.main(["--omarchy-setup", "add", "--autostart", "--key", sentinel])
    assert "SENTINEL" not in capsys.readouterr().err


# --- the key is free ----------------------------------------------------------------------------------------


@pytest.mark.parametrize("key", ["SUPER+W", "SUPER+CTRL+E", "SUPER+ALT+SHIFT+F5", "SUPER+SHIFT+B"])
def test_a_taken_key_changes_nothing(setup, key):
    before = setup.snapshot()
    assert setup.add(key) == {"ok": False, "error": "key-taken"}
    assert setup.calls() == [["binds", "-j"]]
    assert setup.unchanged(before)
    assert not setup.module.exists() and setup.backups() == []


def test_odd_binds_entries_are_ignored(setup):
    """The fixture's keycode bind (empty key), string and bool modmasks and a non-object never count."""
    for key in ("SUPER+SHIFT+H", "SUPER+SHIFT+J", "SUPER+U"):
        assert setup.add(key)["key"] == key


def test_a_taken_key_blocks_a_change_and_keeps_the_installed_one(setup):
    setup.add()
    before = setup.snapshot()
    assert setup.add("SUPER+W") == {"ok": False, "error": "key-taken"}
    assert setup.snapshot() == before


TAKEN_MUTATIONS = {
    "never taken": ("        if bound_mask == mask and bound_key.casefold() == name:\n", "        if False:\n"),
    "case matters": ("    mask, name = modmask(key), key.split(\"+\")[-1].casefold()\n",
                     "    mask, name = modmask(key), key.split(\"+\")[-1]\n"),
}


def taken_problems(setup, module):
    problems = []
    for key in ("SUPER+W", "SUPER+CTRL+E"):
        reply = setup.add(key, module=module)
        if reply != {"ok": False, "error": "key-taken"}:
            problems.append(f"{key}: {reply}")
            setup.run("remove", "--keybind")
    return problems


def test_taken_keys_are_found(setup):
    assert taken_problems(setup, omarchysetup) == []


@pytest.mark.parametrize("name", sorted(TAKEN_MUTATIONS))
def test_proof_the_taken_check_catches(setup, name):
    assert taken_problems(setup, mutant(omarchysetup, *TAKEN_MUTATIONS[name]))


# --- configerrors: a new line restores ----------------------------------------------------------------------


def restore_problems(setup, module):
    """R0 formats: the two-line syntax error, a runtime error, one that shows only at the third look;
    each restores hyprland.lua byte-exact and removes our module (add), or puts the old module back (change)."""
    problems = []
    for name, error_from in (("omarchy_configerrors_syntax.txt", 0), ("omarchy_configerrors_runtime.txt", 0),
                             ("omarchy_configerrors_runtime.txt", 4)):
        setup.module_errors(name, error_from=error_from)
        for counter in setup.fake.glob("count.*"):
            counter.unlink()
        setup.clear_calls()
        reply = setup.add(module=module)
        if reply != {"ok": False, "error": "config-error-restored"}:
            problems.append(f"add {name}@{error_from}: {reply}")
        if setup.config_file.read_bytes() != STOCK or mode(setup.config_file) != 0o644 or setup.module.exists():
            problems.append(f"add {name}@{error_from}: not restored")
        if ["reload"] in setup.calls():
            problems.append(f"add {name}@{error_from}: a reload on top of Hyprland's own (F1)")
        if setup.run("status", module=module) != FRESH:
            problems.append(f"add {name}@{error_from}: status")
    (setup.fake / "module-errors.txt").unlink()
    setup.add(module=module)
    setup.module_errors("omarchy_configerrors_runtime.txt", trigger="SUPER + CTRL + U")
    reply = setup.add("SUPER+CTRL+U", module=module)
    if reply != {"ok": False, "error": "config-error-restored"}:
        problems.append(f"change: {reply}")
    if setup.module.read_bytes() != DEFAULT_MODULE or setup.config_file.read_bytes() != STOCK + BLOCK:
        problems.append("change: not restored")
    if setup.run("status", module=module)["key"] != "SUPER+SHIFT+U":
        problems.append("change: the state moved")
    return problems


def test_a_new_config_error_restores(setup):
    assert restore_problems(setup, omarchysetup) == []


RESTORE_MUTATIONS = {
    "no diff": ("            if baseline is not None and _error_lines(tool, interruptible=True) - baseline:\n",
                "            if False:\n"),
    "one look only": ("        for delay in ERROR_CHECK_DELAYS:\n", "        for delay in ERROR_CHECK_DELAYS[:1]:\n"),
    "no baseline": ("        baseline = _error_lines(tool)\n", "        baseline = collections.Counter()\n"),
}


@pytest.mark.parametrize("name", sorted(RESTORE_MUTATIONS))
def test_proof_the_restore_catches(setup, name):
    if name == "no baseline":
        # Counting every line as new would refuse every add: shown by a user error that was there before.
        setup.fake_file("configerrors.txt", fixture("omarchy_configerrors_user.txt").read_text())
        assert setup.add(module=mutant(omarchysetup, *RESTORE_MUTATIONS[name]))["ok"] is False
        return
    assert restore_problems(setup, mutant(omarchysetup, *RESTORE_MUTATIONS[name]))


def test_an_existing_user_error_still_allows_add(setup):
    setup.fake_file("configerrors.txt", fixture("omarchy_configerrors_user.txt").read_text())
    assert setup.add()["key"] == "SUPER+SHIFT+U"
    assert setup.config_file.read_bytes() == STOCK + BLOCK


def test_an_unreadable_configerrors_after_the_change_restores(setup):
    setup.fake_file("fail-from.configerrors", "2")
    assert setup.add() == {"ok": False, "error": "os-error"}
    assert setup.config_file.read_bytes() == STOCK and not setup.module.exists()
    assert setup.run("status") == FRESH


# --- refusals: nothing changes ----------------------------------------------------------------------------


def _foreign(monkeypatch, path):
    """Report ``path`` as another user's (the filesystem is the boundary: no chown in tests)."""
    target = os.stat(path, follow_symlinks=False)
    real = {name: getattr(os, name) for name in ("stat", "lstat", "fstat")}

    def other(result):
        if (result.st_dev, result.st_ino) != (target.st_dev, target.st_ino):
            return result
        values = list(result[:10])
        values[4] = os.getuid() + 1
        return os.stat_result(values)

    for name, function in real.items():
        monkeypatch.setattr(os, name, lambda *a, _f=function, **k: other(_f(*a, **k)))


def make_link(setup):
    target = setup.tmp / "dotfiles-hyprland.lua"
    target.write_bytes(STOCK)
    setup.config_file.unlink()
    setup.config_file.symlink_to(target)


def make_folder_link(setup):
    real = setup.tmp / "dotfiles-hypr"
    setup.hypr.rename(real)
    setup.hypr.symlink_to(real)


REFUSALS = {
    "a linked hyprland.lua": make_link,
    "a linked hypr folder": make_folder_link,
    "a foreign hyprland.lua": lambda setup: _foreign(setup.monkeypatch, setup.config_file),
    "a foreign hypr folder": lambda setup: _foreign(setup.monkeypatch, setup.hypr),
    "a group-writable hypr folder": lambda setup: setup.hypr.chmod(0o775),
    "an other-writable hypr folder": lambda setup: setup.hypr.chmod(0o757),
    "an oversize hyprland.lua": lambda setup: setup.config_file.write_bytes(b"-" * (1024 * 1024 + 1)),
    "a fifo hyprland.lua": lambda setup: (setup.config_file.unlink(), os.mkfifo(setup.config_file)),
    "a module of the user's": lambda setup: setup.module.write_text("-- mine\n"),
    "a linked module": lambda setup: setup.module.symlink_to(setup.tmp / "nowhere.lua"),
    "a marker without the block": lambda setup: setup.config_file.write_bytes(
        STOCK + b"-- >>> hearthwire (remove: hearthwire --omarchy-setup remove --keybind) >>>\n"),
    "an end marker": lambda setup: setup.config_file.write_bytes(STOCK + b"-- <<< hearthwire <<<\n"),
}


def refusal_problems(setup, module, name):
    REFUSALS[name](setup)
    before = setup.snapshot()
    reply = setup.add(module=module)
    problems = [] if reply == {"ok": False, "error": "unsafe-file"} else [f"reply {reply}"]
    if not setup.unchanged(before):
        problems.append("a file changed")
    if setup.calls():
        problems.append("hyprctl ran")
    return problems


@pytest.mark.parametrize("name", sorted(REFUSALS))
def test_unsafe_files_are_refused(setup, name):
    assert refusal_problems(setup, omarchysetup, name) == []


REFUSAL_MUTATIONS = {
    "a linked hyprland.lua": ("_READ_FLAGS = os.O_RDONLY | os.O_NOFOLLOW |", "_READ_FLAGS = os.O_RDONLY |"),
    "a foreign hyprland.lua": ("        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_size > limit:\n",
                               "        if not stat.S_ISREG(info.st_mode) or info.st_size > limit:\n"),
    "a group-writable hypr folder": ("    if info.st_uid != os.getuid() or info.st_mode & _FOREIGN_WRITE:\n",
                                     "    if info.st_uid != os.getuid():\n"),
    "an oversize hyprland.lua": ("MAX_CONFIG_BYTES = 1024 * 1024\n", "MAX_CONFIG_BYTES = 4 * 1024 * 1024\n"),
    # Without the check the O_EXCL module write still refuses, as os-error: red at the seam.
    "a module of the user's": ("        if hypr.module is not None:\n            generated = ",
                               "        if False:\n            generated = "),
    "a marker without the block": ("        elif _has_marker(hypr.config):\n", "        elif False:\n"),
}


@pytest.mark.parametrize("name", sorted(REFUSAL_MUTATIONS))
def test_proof_the_refusals_catch(setup, name):
    assert refusal_problems(setup, mutant(omarchysetup, *REFUSAL_MUTATIONS[name]), name)


def edited_problems(setup, module):
    """After an add: an edited module blocks a change; an edited or doubled block blocks remove."""
    problems = []
    setup.add(module=module)
    setup.module.write_bytes(DEFAULT_MODULE + b"-- edited\n")
    before = setup.snapshot()
    if setup.add("SUPER+CTRL+U", module=module) != {"ok": False, "error": "unsafe-file"} or not setup.unchanged(before):
        problems.append("an edited module was replaced")
    setup.module.write_bytes(DEFAULT_MODULE)
    for config in (STOCK + BLOCK.replace(b"require", b"-- require"), STOCK + BLOCK + BLOCK):
        setup.config_file.write_bytes(config)
        before = setup.snapshot()
        reply = setup.run("remove", "--keybind", module=module)
        if reply != {"ok": False, "error": "unsafe-file"} or not setup.unchanged(before):
            problems.append(f"remove with {config[-60:]!r}: {reply}")
    return problems


def test_edited_files_are_refused(setup):
    assert edited_problems(setup, omarchysetup) == []


EDITED_MUTATIONS = {
    "edited module": ("            if not isinstance(installed, dict) or _sha256(hypr.module) != installed[\"sha256\"]:\n"
                      "                raise HelperError(\"unsafe-file\")  # Not ours",
                      "            if False:\n                raise HelperError(\"unsafe-file\")  # Not ours"),
    "edited block": ("            if blocks > 1 or (blocks == 0 and _has_marker(hypr.config)):\n",
                     "            if blocks > 1:\n"),
    "doubled block": ("            if blocks > 1 or (blocks == 0 and _has_marker(hypr.config)):\n",
                      "            if blocks == 0 and _has_marker(hypr.config):\n"),
}


@pytest.mark.parametrize("name", sorted(EDITED_MUTATIONS))
def test_proof_the_edited_checks_catch(setup, name):
    assert edited_problems(setup, mutant(omarchysetup, *EDITED_MUTATIONS[name]))


def test_a_backup_comes_before_any_change(setup, monkeypatch):
    """The backup is written before the module and the block; a failing backup changes nothing."""
    def fail(*args, **kwargs):
        raise omarchysetup.HelperError("os-error")

    monkeypatch.setattr(omarchysetup, "_backup", fail)
    before = setup.snapshot()
    assert setup.add() == {"ok": False, "error": "os-error"}
    assert setup.unchanged(before)
    assert not setup.module.exists()


# --- not Omarchy, no hyprctl ------------------------------------------------------------------------------


@pytest.mark.parametrize("change", ["no-config", "conf-only", "omarchy-missing", "omarchy-link", "omarchy-writable",
                                    "omarchy-file", "omarchy-dotdot"])
def test_not_omarchy(setup, monkeypatch, change):
    if change == "no-config":
        setup.config_file.unlink()
    elif change == "conf-only":
        setup.config_file.unlink()
        (setup.hypr / "hyprland.conf").write_text("")
    elif change == "omarchy-missing":
        monkeypatch.setenv("OMARCHY_PATH", str(setup.tmp / "missing"))
    elif change == "omarchy-link":
        (setup.tmp / "omarchy-link").symlink_to(setup.omarchy)
        monkeypatch.setenv("OMARCHY_PATH", str(setup.tmp / "omarchy-link"))
    elif change == "omarchy-writable":
        setup.omarchy.chmod(0o775)
    elif change == "omarchy-file":
        (setup.tmp / "omarchy-file").write_text("")
        monkeypatch.setenv("OMARCHY_PATH", str(setup.tmp / "omarchy-file"))
    else:
        monkeypatch.setenv("OMARCHY_PATH", str(setup.omarchy) + "/../omarchy")
    before = setup.snapshot()
    assert setup.add() == {"ok": False, "error": "not-omarchy"}
    assert setup.unchanged(before)
    assert setup.calls() == []
    assert setup.run("status")["omarchy"] is (change in ("no-config", "conf-only"))


def test_omarchy_path_resolution(setup, monkeypatch):
    monkeypatch.setenv("OMARCHY_PATH", str(setup.omarchy) + "/")
    assert setup.run("status")["omarchy"] is True
    monkeypatch.setattr(omarchysetup, "DEFAULT_OMARCHY_PATH", str(setup.omarchy))
    for value in ("relative/omarchy", "", "~/omarchy"):
        monkeypatch.setenv("OMARCHY_PATH", value)
        assert setup.run("status")["omarchy"] is True, value  # Not absolute: the default.
    monkeypatch.delenv("OMARCHY_PATH")
    assert setup.run("status")["omarchy"] is True
    monkeypatch.setattr(omarchysetup, "DEFAULT_OMARCHY_PATH", str(setup.tmp / "absent"))
    assert setup.run("status")["omarchy"] is False


def test_missing_hyprctl(setup):
    setup.hyprctl.unlink()
    before = setup.snapshot()
    assert setup.add() == {"ok": False, "error": "missing-tool"}
    assert setup.unchanged(before)


@pytest.mark.parametrize("fault", ["exit", "slow", "huge", "not-json", "not-a-list"])
def test_a_failing_binds_query_changes_nothing(setup, monkeypatch, fault):
    monkeypatch.setattr(omarchysetup, "HYPRCTL_TIMEOUT", 0.5)
    if fault == "exit":
        setup.fake_file("fail-from.binds", "1")
    elif fault == "slow":
        setup.fake_file("sleep.binds", "5")
    elif fault == "huge":
        setup.fake_file("binds.json", "[" + ",".join(["{}"] * 600000) + "]")
    elif fault == "not-json":
        setup.fake_file("binds.json", "[{")
    else:
        setup.fake_file("binds.json", "{}")
    before = setup.snapshot()
    assert setup.add() == {"ok": False, "error": "os-error"}
    assert setup.unchanged(before)


def test_a_busy_setup_lock_is_os_error(setup, monkeypatch):
    import fcntl

    setup.state_dir.mkdir(parents=True, mode=0o700)
    holder = os.open(setup.state_dir / "omarchy-setup.lock", os.O_RDWR | os.O_CREAT, 0o600)
    try:
        fcntl.flock(holder, fcntl.LOCK_EX)
        monkeypatch.setattr(omarchysetup, "LOCK_WAIT_SECONDS", 0.1)
        assert setup.add() == {"ok": False, "error": "os-error"}
        assert setup.calls() == [] and not setup.module.exists()
    finally:
        os.close(holder)


def test_a_linked_state_folder_is_refused(setup):
    elsewhere = setup.tmp / "elsewhere"
    elsewhere.mkdir()
    setup.state_dir.parent.mkdir(parents=True)
    setup.state_dir.symlink_to(elsewhere)
    assert setup.add() == {"ok": False, "error": "unsafe-file"}
    assert os.listdir(elsewhere) == [] and not setup.module.exists()


def test_xdg_folders_are_used_only_when_absolute(setup, monkeypatch):
    config = setup.tmp / "xdg-config"
    (config / "hypr").mkdir(parents=True)
    (config / "hypr").chmod(0o755)
    (config / "hypr" / "hyprland.lua").write_bytes(b"-- xdg\n")
    monkeypatch.setenv("XDG_CONFIG_HOME", str(config))
    monkeypatch.setenv("XDG_STATE_HOME", str(setup.tmp / "xdg-state"))
    monkeypatch.setenv("FAKE_HYPR_DIR", str(config / "hypr"))
    assert setup.add()["keybind"] is True
    assert (config / "hypr" / "hyprland.lua").read_bytes() == b"-- xdg\n" + BLOCK
    assert (setup.tmp / "xdg-state" / "hearthwire" / "omarchy-setup.json").exists()
    assert setup.config_file.read_bytes() == STOCK
    monkeypatch.setenv("XDG_CONFIG_HOME", "relative")
    monkeypatch.setenv("XDG_STATE_HOME", "relative")
    assert setup.run("status") == FRESH  # Back to ~/.config and ~/.local/state, where nothing is installed.


# --- autostart (A3) ------------------------------------------------------------------------------------------


def test_autostart_add_and_remove(setup):
    reply = setup.run("add", "--autostart")
    assert reply == {**FRESH, "autostart": True}
    assert setup.desktop.read_bytes() == DESKTOP
    assert mode(setup.desktop) == 0o600 and mode(setup.autostart) == 0o700
    assert setup.state()["autostart"] == {"sha256": sha(DESKTOP)}
    assert setup.run("add", "--autostart") == reply  # Again: nothing changes.
    assert setup.run("remove", "--autostart") == FRESH
    assert not setup.desktop.exists() and setup.autostart.is_dir()
    assert setup.state()["autostart"] is None
    assert setup.run("remove", "--autostart") == FRESH
    assert setup.calls() == []


def test_autostart_keeps_an_existing_folder_mode(setup):
    setup.autostart.mkdir()
    setup.autostart.chmod(0o755)
    (setup.autostart / "other.desktop").write_text("[Desktop Entry]\n")
    assert setup.run("add", "--autostart")["autostart"] is True
    assert mode(setup.autostart) == 0o755
    assert (setup.autostart / "other.desktop").read_text() == "[Desktop Entry]\n"


def test_autostart_adopts_identical_bytes(setup):
    setup.autostart.mkdir(mode=0o700)
    setup.desktop.write_bytes(DESKTOP)
    assert setup.run("add", "--autostart")["autostart"] is True
    assert setup.run("remove", "--autostart") == FRESH and not setup.desktop.exists()


def autostart_problems(setup, module):
    problems = []
    setup.autostart.mkdir(mode=0o700)
    setup.desktop.write_bytes(DESKTOP.replace(b"--background", b"--tab chat"))
    before = setup.snapshot()
    if setup.run("add", "--autostart", module=module) != {"ok": False, "error": "unsafe-file"}:
        problems.append("add over a foreign file")
    if setup.run("remove", "--autostart", module=module) != {"ok": False, "error": "unsafe-file"}:
        problems.append("remove of a file without our hash")
    if not setup.unchanged(before):
        problems.append("a foreign desktop file changed")
    setup.desktop.unlink(missing_ok=True)  # A mutant may have deleted it.
    setup.run("add", "--autostart", module=module)
    setup.desktop.write_bytes(DESKTOP + b"X-Edited=true\n")
    if setup.run("remove", "--autostart", module=module) != {"ok": False, "error": "unsafe-file"}:
        problems.append("remove of an edited file")
    if not setup.desktop.exists() or setup.desktop.read_bytes() != DESKTOP + b"X-Edited=true\n":
        problems.append("an edited desktop file changed")
    setup.desktop.unlink(missing_ok=True)
    target = setup.tmp / "target.desktop"
    target.write_bytes(DESKTOP)
    setup.desktop.symlink_to(target)
    for operation in ("add", "remove"):
        if setup.run(operation, "--autostart", module=module) != {"ok": False, "error": "unsafe-file"}:
            problems.append(f"{operation} through a link")
    if not setup.desktop.is_symlink() or target.read_bytes() != DESKTOP:
        problems.append("the link or its target changed")
    return problems


def test_autostart_refuses_files_that_are_not_ours(setup):
    assert autostart_problems(setup, omarchysetup) == []


AUTOSTART_MUTATIONS = {
    "add over anything": ("        if current is not None and current != DESKTOP and not ours:\n", "        if False:\n"),
    "remove without the hash": ("            if not isinstance(installed, dict) or _sha256(current) != installed[\"sha256\"]:\n"
                                "                raise HelperError(\"unsafe-file\")\n            assert autostart",
                                "            assert autostart"),
}


@pytest.mark.parametrize("name", sorted(AUTOSTART_MUTATIONS))
def test_proof_the_autostart_rules_catch(setup, name):
    assert autostart_problems(setup, mutant(omarchysetup, *AUTOSTART_MUTATIONS[name]))


def test_autostart_refuses_a_linked_or_open_folder(setup):
    (setup.tmp / "auto").mkdir()
    setup.autostart.symlink_to(setup.tmp / "auto")
    assert setup.run("add", "--autostart") == {"ok": False, "error": "unsafe-file"}
    assert os.listdir(setup.tmp / "auto") == []
    setup.autostart.unlink()
    setup.autostart.mkdir()
    setup.autostart.chmod(0o777)
    assert setup.run("add", "--autostart") == {"ok": False, "error": "unsafe-file"}
    assert os.listdir(setup.autostart) == []


def test_autostart_needs_no_omarchy_and_no_hyprctl(setup, monkeypatch):
    monkeypatch.setenv("OMARCHY_PATH", str(setup.tmp / "missing"))
    setup.hyprctl.unlink()
    assert setup.run("add", "--autostart")["autostart"] is True


# --- collectors and $OMARCHY_PATH (A3) ------------------------------------------------------------------------


def _executable(path, mode_bits=0o755):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("#!/bin/sh\nexit 0\n")
    path.chmod(mode_bits)


def test_collectors(setup):
    _executable(setup.bin / "omarchy-agent-usage-claude")
    _executable(setup.omarchy / "bin" / "omarchy-agent-usage-agy")
    _executable(setup.omarchy / "bin" / "omarchy-agent-usage-grok")
    _executable(setup.omarchy / "bin" / "omarchy-agent-usage-codex", 0o644)  # not executable
    (setup.omarchy / "bin" / "omarchy-agent-usage-cursor").mkdir()  # not a file
    _executable(setup.omarchy / "bin" / "omarchy-agent-usage-antigravity")  # Omarchy's name is agy
    _executable(setup.omarchy / "bin" / "omarchy-agent-usage-qwen")  # not ours
    assert setup.run("status")["collectors"] == ["claude", "antigravity", "grok"]


def test_collectors_need_a_valid_omarchy_path(setup, monkeypatch):
    _executable(setup.omarchy / "bin" / "omarchy-agent-usage-devin")
    _executable(setup.bin / "omarchy-agent-usage-copilot")
    setup.omarchy.chmod(0o775)
    assert setup.run("status")["collectors"] == ["copilot"]


def omarchy_opened(setup, module, monkeypatch):
    """Paths below $OMARCHY_PATH that status opened (os.open or open); os.stat is allowed."""
    opened = []
    real_open, real_builtin = os.open, builtins.open

    def where(path, dir_fd=None):
        path = os.fsdecode(path)
        if dir_fd is not None and not os.path.isabs(path):
            path = os.path.join(os.readlink(f"/proc/self/fd/{dir_fd}"), path)
        return os.path.realpath(path)

    def spy_open(path, flags, mode=0o777, *, dir_fd=None):
        opened.append(where(path, dir_fd))
        return real_open(path, flags, mode, dir_fd=dir_fd)

    def spy_builtin(file, *args, **kwargs):
        if isinstance(file, (str, bytes, os.PathLike)):
            opened.append(where(file))
        return real_builtin(file, *args, **kwargs)

    _executable(setup.omarchy / "bin" / "omarchy-agent-usage-claude")
    monkeypatch.setattr(os, "open", spy_open)
    monkeypatch.setattr(builtins, "open", spy_builtin)
    try:
        reply = setup.run("status", module=module)
    finally:
        monkeypatch.setattr(os, "open", real_open)
        monkeypatch.setattr(builtins, "open", real_builtin)
    assert reply["collectors"] == ["claude"]
    root = os.path.realpath(setup.omarchy)
    return [path for path in opened if path == root or path.startswith(root + os.sep)]


def test_nothing_below_omarchy_path_is_opened(setup, monkeypatch):
    assert omarchy_opened(setup, omarchysetup, monkeypatch) == []


def test_proof_the_open_spy_catches(setup, monkeypatch):
    copy = mutant(omarchysetup, "                info = os.stat(os.path.join(omarchy, \"bin\", program))\n",
                  "                os.close(os.open(os.path.join(omarchy, \"bin\", program), os.O_RDONLY))\n"
                  "                info = os.stat(os.path.join(omarchy, \"bin\", program))\n")
    assert omarchy_opened(setup, copy, monkeypatch)


# --- arguments ------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("argv", [
    ["--omarchy-setup", "add"], ["--omarchy-setup", "remove"], ["--omarchy-setup", "add", "--keybind"],
    ["--omarchy-setup", "add", "--keybind", "--autostart", "--key", "SUPER+U"],
    ["--omarchy-setup", "remove", "--keybind", "--bar"], ["--omarchy-setup", "status", "--keybind"],
    ["--omarchy-setup", "status", "--key", "SUPER+U"], ["--omarchy-setup", "remove", "--keybind", "--key", "SUPER+U"],
    ["--omarchy-setup", "add", "--autostart", "--key", "SUPER+U"], ["--keybind"], ["--autostart"], ["--bar"],
    ["--key", "SUPER+U"], ["--omarchy-setup", "add", "--keybind", "--key", "SUPER+U", "--key", "SUPER+I"],
    ["--omarchy-setup", "add", "--keybind", "--keybind", "--key", "SUPER+U"],
    ["--omarchy-setup", "status", "--omarchy-setup", "status"], ["--omarchy-setup", "list"],
    ["--omarchy-setup", "status", "--json"], ["--omarchy-setup", "status", "--providers=claude"],
    ["--omarchy-setup", "status", "--prompts", "list"], ["--omarchy-setup", "status", "--applet", "1"],
    ["--omarchy-setup", "status", "--install-info"], ["--omarchy-setup", "status", "--catalog"],
    ["--omarchy", "status"], ["--omarchy-setup", "add", "--key-bind", "--key", "SUPER+U"],
])
def test_bad_setup_arguments_exit_2_and_run_nothing(setup, capsys, monkeypatch, argv):
    monkeypatch.setattr(omarchysetup, "run", lambda *a, **k: pytest.fail("must not run"))
    with pytest.raises(SystemExit) as raised:
        cli.main(argv)
    assert raised.value.code == 2
    captured = capsys.readouterr()
    assert captured.out == ""
    assert "SUPER+U" not in captured.err and "SUPER+I" not in captured.err
    assert setup.calls() == [] and not setup.state_dir.exists()


def test_replies_hold_no_path_or_file_bytes(setup):
    replies = [setup.run("status"), setup.add(), setup.add("SUPER+W"), setup.run("add", "--autostart"),
               setup.run("remove", "--keybind"), setup.add("bad"), setup.run("remove", "--autostart")]
    text = json.dumps(replies)
    for word in (str(setup.tmp), "hearthwire.lua", "hyprland.lua", "hl.bind", "Desktop Entry", "/"):
        assert word not in text


# --- K1: the default key, SUPER with a digit, keyConflict ------------------------------------------------------


@pytest.mark.parametrize("key", ["SUPER+0", "SUPER+9", "SUPER+SHIFT+1", "SUPER+CTRL+ALT+5", "SUPER+ALT+SHIFT+3"])
def test_super_with_a_digit_is_taken(setup, key):
    """Omarchy's workspace keys are Lua binds: binds -j shows them with key "" (R0b), so the rule reserves them."""
    setup.fake_file("binds.json", "[]")
    before = setup.snapshot()
    assert setup.add(key) == {"ok": False, "error": "key-taken"}
    assert setup.unchanged(before) and not setup.module.exists()


@pytest.mark.parametrize("key", ["CTRL+ALT+1", "ALT+0", "CTRL+9"])
def test_a_digit_without_super_is_free(setup, key):
    assert setup.add(key) == installed(key)


def test_the_reserved_table_is_taken(setup, monkeypatch):
    monkeypatch.setattr(omarchysetup, "OMARCHY_LUA_RESERVED", frozenset({(65, "Y")}))
    assert setup.add("SUPER+SHIFT+Y") == {"ok": False, "error": "key-taken"}
    assert setup.add("SUPER+Y") == installed("SUPER+Y")


def test_the_default_key_installs_when_taken_and_reports_the_conflict(setup):
    """K1: SUPER+CTRL+ALT+U (modmask 76) is never refused; the clash shows as keyConflict for the page's warning."""
    setup.fake_file("binds.json", json.dumps([{"modmask": 76, "key": "u", "description": "Something else"}]))
    assert setup.add("SUPER+CTRL+ALT+U") == installed("SUPER+CTRL+ALT+U", conflict=True)
    assert setup.module.read_bytes() == golden_module("SUPER + CTRL + ALT + U")
    assert setup.add("SUPER+CTRL+ALT+SHIFT+U") == installed("SUPER+CTRL+ALT+SHIFT+U")
    setup.fake_file("binds.json", json.dumps([{"modmask": 77, "key": "U", "description": "Other"}]))
    assert setup.add("SUPER+CTRL+ALT+U") == installed("SUPER+CTRL+ALT+U")  # The change back is not refused.


OURS = {"modmask": 65, "key": "U", "description": "Hearthwire", "dispatcher": "exec"}
MINE = {"modmask": 65, "key": "u", "description": "Mine", "dispatcher": "__lua"}


def conflict_problems(setup, module):
    """keyConflict after the install: our own bind is not a clash, anyone else's is (a second "Hearthwire" too)."""
    problems = []
    setup.add(module=module)
    setup.hyprland_loads("fixed")  # binds.json is all Hyprland shows.
    for binds, expected in (([OURS], False), ([], False), ([OURS, MINE], True), ([MINE], True), ([OURS, OURS], True),
                            ([{**OURS, "modmask": 64}], False)):
        setup.fake_file("binds.json", json.dumps(binds))
        found = setup.run("status", module=module)["keyConflict"]
        if found is not expected:
            problems.append(f"{binds}: {found}")
    return problems


def test_status_reports_a_conflict_with_the_installed_key(setup):
    assert conflict_problems(setup, omarchysetup) == []


def test_key_conflict_is_null_when_hyprctl_cannot_tell(setup):
    setup.add()
    setup.fake_file("fail-from.binds", "1")
    assert setup.run("status") == installed(conflict=None)
    setup.hyprctl.unlink()
    assert setup.run("status") == installed(conflict=None)


K1_MUTATIONS = {
    "no SUPER digits": ('    if (mask & MODMASK["SUPER"] and name in _DIGITS) or ', "    if "),
    "no reserved table": (' or (mask, key.split("+")[-1]) in OMARCHY_LUA_RESERVED:', ":"),
    "the default refused too": ("        if _taken(_binds(tool), key, menu=_menu_binds(environ)) and key != DEFAULT_KEY:\n",
                                "        if _taken(_binds(tool), key, menu=_menu_binds(environ)):\n"),
    "our own bind counts": ('            if own and bind.get("description") == "Hearthwire":\n', "            if False:\n"),
    "every Hearthwire bind skipped": ('            if own and bind.get("description")', '            if bind.get("description")'),
}


def k1_problems(setup, module, monkeypatch):
    problems = []
    setup.fake_file("binds.json", "[]")
    if setup.add("SUPER+4", module=module) != {"ok": False, "error": "key-taken"}:
        problems.append("SUPER+4 free")
    setup.run("remove", "--keybind", module=module)
    monkeypatch.setattr(module, "OMARCHY_LUA_RESERVED", frozenset({(65, "Y")}))
    if setup.add("SUPER+SHIFT+Y", module=module) != {"ok": False, "error": "key-taken"}:
        problems.append("a reserved key free")
    setup.run("remove", "--keybind", module=module)
    setup.fake_file("binds.json", json.dumps([{"modmask": 76, "key": "U", "description": "Other"}]))
    if setup.add("SUPER+CTRL+ALT+U", module=module).get("keyConflict") is not True:
        problems.append("the default key refused or its conflict unreported")
    setup.run("remove", "--keybind", module=module)
    setup.fake_file("binds.json", json.dumps(GOLDEN_BINDS))
    return problems + conflict_problems(setup, module)


GOLDEN_BINDS = json.loads(fixture("omarchy_binds.json").read_text())


def test_the_k1_rules_hold(setup, monkeypatch):
    assert k1_problems(setup, omarchysetup, monkeypatch) == []


@pytest.mark.parametrize("name", sorted(K1_MUTATIONS))
def test_proof_the_k1_rules_catch(setup, monkeypatch, name):
    assert k1_problems(setup, mutant(omarchysetup, *K1_MUTATIONS[name]), monkeypatch)


# --- review A follow-ups: L2 (the user's module), L3 (failure paths), L4 (stop signal), L5, L6 ----------------


def users_module_problems(setup, module):
    setup.module.write_text("-- mine, not Hearthwire's\n")
    before = setup.snapshot()
    reply = setup.run("remove", "--keybind", module=module)
    problems = [] if reply == {"ok": False, "error": "unsafe-file"} else [f"reply {reply}"]
    return problems + ([] if setup.unchanged(before) else ["a file changed"])


def test_remove_leaves_a_module_of_the_users(setup):
    assert users_module_problems(setup, omarchysetup) == []


def test_proof_the_users_module_check_catches(setup):
    copy = mutant(omarchysetup, '                raise HelperError("unsafe-file")  # Review A L2', "                pass  #")
    assert users_module_problems(setup, copy)


def adopt_problems(setup, module):
    """Our block with no module (the user deleted it): Add makes the module again, the block stays as it is."""
    problems = []
    setup.config_file.write_bytes(STOCK + BLOCK)
    if setup.add(module=module) != installed():
        problems.append("not adopted")
    if setup.config_file.read_bytes() != STOCK + BLOCK or not setup.module.exists() \
            or setup.module.read_bytes() != DEFAULT_MODULE:
        problems.append("adopted wrong")
        return problems
    if setup.backups():
        problems.append("hyprland.lua backed up though unchanged")
    setup.module.unlink()
    setup.module_errors("omarchy_configerrors_syntax.txt")
    if setup.add(module=module) != {"ok": False, "error": "config-error-restored"}:
        problems.append("no restore")
    if setup.config_file.read_bytes() != STOCK + BLOCK or setup.module.exists():
        problems.append("restore changed the block or kept the module")
    return problems


def test_add_adopts_our_block_without_its_module(setup):
    assert adopt_problems(setup, omarchysetup) == []


def test_proof_the_adoption_is_needed(setup):
    copy = mutant(omarchysetup, "        elif hypr.config.count(BLOCK) == 1 and not _has_marker(", "        elif False and (")
    assert adopt_problems(setup, copy)


def test_a_block_with_a_stray_marker_is_not_adopted(setup):
    setup.config_file.write_bytes(STOCK + BLOCK + b"-- <<< hearthwire <<<\n")
    before = setup.snapshot()
    assert setup.add() == {"ok": False, "error": "unsafe-file"}
    assert setup.unchanged(before)


def failing_state_write(monkeypatch):
    real = os.replace

    def replace(source, target, *args, **kwargs):
        if target == "omarchy-setup.json":
            raise OSError(5, "I/O error")
        return real(source, target, *args, **kwargs)

    monkeypatch.setattr(os, "replace", replace)
    return lambda: monkeypatch.setattr(os, "replace", real)


def state_write_problems(setup, module, monkeypatch):
    """A state file that can't be written undoes the add (and the change): nothing is left unrecorded."""
    problems = []
    setup.autoreload(False)  # So the undo's reload shows in the log.
    restore = failing_state_write(monkeypatch)
    reply = setup.add(module=module)
    restore()
    if reply != {"ok": False, "error": "os-error"}:
        problems.append(f"add: {reply}")
    if setup.config_file.read_bytes() != STOCK or setup.module.exists() or setup.calls()[-1:] != [["reload"]]:
        problems.append("add: not undone")
    setup.add(module=module)
    restore = failing_state_write(monkeypatch)
    reply = setup.add("SUPER+CTRL+U", module=module)
    restore()
    if reply != {"ok": False, "error": "os-error"} or setup.module.read_bytes() != DEFAULT_MODULE:
        problems.append(f"change: {reply}")
    if not setup.state_file.exists() or (setup.state()["keybind"] or {}).get("key") != "SUPER+SHIFT+U":
        problems.append("change: the state moved")
    return problems


def test_a_failed_state_write_undoes_the_change(setup, monkeypatch):
    assert state_write_problems(setup, omarchysetup, monkeypatch) == []


def test_proof_the_state_write_check_catches(setup, monkeypatch):
    copy = mutant(omarchysetup, "            commit()\n            return\n",
                  "            try:\n                commit()\n            except HelperError:\n                pass\n"
                  "            return\n")
    assert state_write_problems(setup, copy, monkeypatch)


def failed_restore_problems(setup, module):
    """hyprland.lua swapped for a link during the check: its restore fails, the module still goes and Hyprland reloads."""
    setup.module_errors("omarchy_configerrors_runtime.txt")
    setup.autoreload(False)  # The fake swaps the config at our reload.
    setup.fake_file("swap-config-on-reload", "1")
    reply = setup.add(module=module)
    problems = [] if reply == {"ok": False, "error": "config-error-restored"} else [f"reply {reply}"]
    if setup.module.exists():
        problems.append("the broken module stayed")
    if setup.calls()[-1:] != [["reload"]]:
        problems.append("no reload")
    if (setup.hypr / "hyprland.lua.moved").read_bytes() != STOCK + BLOCK:
        problems.append("the moved config changed")
    return problems


def test_a_failed_restore_still_removes_the_module(setup):
    assert failed_restore_problems(setup, omarchysetup) == []


def test_proof_the_guarded_restore_is_needed(setup):
    copy = mutant(omarchysetup, "            try:\n                _restore_config(hypr, written, reloads)\n"
                  "            except HelperError:\n                pass\n", "            _restore_config(hypr, written, reloads)\n")
    assert failed_restore_problems(setup, copy)


def stop_problems(setup, module, capsys):
    """A stop signal (the app quits) during the configerrors check: old bytes back, reply interrupted, exit 143."""
    setup.monkeypatch.setattr(module, "ERROR_CHECK_DELAYS", (0.0, 0.0, 0.0))
    setup.monkeypatch.setattr(cli, "omarchysetup", module)
    setup.autoreload(False)  # The fake sends the stop signal at our reload.
    setup.fake_file("stop-on-reload", "1")
    code = cli.main(["--omarchy-setup", "add", "--keybind", "--key", "SUPER+SHIFT+U"])
    reply = json.loads(capsys.readouterr().out)
    problems = [] if (code, reply) == (143, {"ok": False, "error": "interrupted"}) else [f"{code} {reply}"]
    if setup.config_file.read_bytes() != STOCK or setup.module.exists():
        problems.append("not undone")
    if setup.calls()[-1:] != [["reload"]] or setup.calls().count(["reload"]) != 2:
        problems.append("the undo sent no reload of its own")  # The check's reload, then the undo's.
    if setup.state_file.exists() and setup.state()["keybind"] is not None:
        problems.append("recorded")
    return problems


def test_a_stop_signal_during_the_check_undoes_the_add(setup, capsys):
    assert stop_problems(setup, omarchysetup, capsys) == []


def test_proof_the_stop_check_catches(setup, capsys):
    """The undo on a stop taken out: our module and block stay. (Every call and wait of the check ends on a
    stop signal since review L1/L2, so taking out one wait point alone no longer shows.)"""
    copy = mutant(omarchysetup, "    except termination.Stopped:\n        undo()\n        raise\n",
                  "    except termination.Stopped:\n        raise\n")
    assert stop_problems(setup, copy, capsys)


OLD_DESKTOP = DESKTOP.replace(b"Icon=hearthwire\n", b"Icon=hearthwire-old\n")


def older_autostart_problems(setup, module):
    """L5: the desktop file the state file names (an older release's) is ours: Add rewrites it."""
    setup.autostart.mkdir(mode=0o700)
    setup.desktop.write_bytes(OLD_DESKTOP)
    setup.desktop.chmod(0o600)
    setup.state_dir.mkdir(parents=True, mode=0o700)
    setup.state_file.write_text(json.dumps({"format": "hearthwire-omarchy-setup", "version": 1, "keybind": None,
                                            "autostart": {"sha256": sha(OLD_DESKTOP)}, "bar": None}))
    reply = setup.run("add", "--autostart", module=module)
    problems = [] if reply == {**FRESH, "autostart": True} else [f"reply {reply}"]
    if setup.desktop.read_bytes() != DESKTOP or mode(setup.desktop) != 0o600:
        problems.append("not rewritten")
    return problems


def test_add_rewrites_an_older_autostart_file_of_ours(setup):
    assert older_autostart_problems(setup, omarchysetup) == []


def test_proof_the_older_autostart_is_ours(setup):
    copy = mutant(omarchysetup, "        if current is not None and current != DESKTOP and not ours:\n",
                  "        if current is not None and current != DESKTOP:\n")
    assert older_autostart_problems(setup, copy)


def _lax_open_child_dir(parent, name, *, create, mode=0o700):
    """webdata.open_child_dir without its owner check for the hypr folder: shows omarchysetup's own check bites (L6)."""
    if name != "hypr":
        return webdata.open_child_dir(parent, name, create=create, mode=mode)
    try:
        return os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent)
    except FileNotFoundError:
        return None


def test_a_foreign_hypr_folder_is_refused_by_our_own_check(setup):
    setup.monkeypatch.setattr(omarchysetup, "open_child_dir", _lax_open_child_dir)
    assert refusal_problems(setup, omarchysetup, "a foreign hypr folder") == []


def test_proof_the_foreign_folder_check_catches(setup):
    copy = mutant(omarchysetup, "    if info.st_uid != os.getuid() or info.st_mode & _FOREIGN_WRITE:\n",
                  "    if info.st_mode & _FOREIGN_WRITE:\n")
    setup.monkeypatch.setattr(copy, "open_child_dir", _lax_open_child_dir)
    assert refusal_problems(setup, copy, "a foreign hypr folder")


def test_proof_the_fifo_check_catches(setup):
    copy = mutant(omarchysetup, "        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_size > limit:\n",
                  "        if info.st_uid != os.getuid() or info.st_size > limit:\n")
    assert refusal_problems(setup, copy, "a fifo hyprland.lua")


# --- R0c: omarchy-menu-keybindings --print lists the Lua binds too ------------------------------------------------

MENU = r"""#!{python}
import json, os, sys, time
{files}
if os.path.exists(os.path.join(fake, "menu.sleep")):
    time.sleep(float(open(os.path.join(fake, "menu.sleep")).read()))
log("menu.log", json.dumps({{"argv": sys.argv[1:], "omarchy": os.environ.get("OMARCHY_PATH"),
                            "hearthwire": sorted(k for k in os.environ if k.startswith("HEARTHWIRE_"))}}))
with open(os.path.join(fake, "menu.txt")) as handle:
    sys.stdout.write(handle.read())
sys.exit(int(open(os.path.join(fake, "menu.rc")).read()) if os.path.exists(os.path.join(fake, "menu.rc")) else 0)
"""
# Shaped like the R0c output (probe-0c-raw.md P7b.menu-print-head); the U lines are made up for the tests.
MENU_TEXT = ("SUPER + K                            Keybindings\n"
             "SUPER + SPACE                        Omarchy menu\n"
             "SUPER + RETURN                       Terminal\n"
             "SUPER + SHIFT + U                    A Lua bind hyprctl can't show\n"
             "SUPER\tCTRL + J\tnot a combination\n"
             "HYPER + U                            unknown modifier\n"
             "SUPER + <U>                          odd key\n")


def add_menu(setup, text=MENU_TEXT):
    tool = setup.bin / "omarchy-menu-keybindings"
    tool.write_text(MENU.format(python=sys.executable, files=FAKE_FILES))
    tool.chmod(0o755)
    setup.fake_file("menu.txt", text)


def menu_log(setup):
    log = setup.fake / "menu.log"
    return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []


def test_a_key_the_menu_lists_is_taken(setup, monkeypatch):
    add_menu(setup)
    monkeypatch.setenv("HEARTHWIRE_FRONTEND", "app")
    setup.fake_file("binds.json", "[]")
    before = setup.snapshot()
    for key in ("SUPER+SHIFT+U", "SUPER+K"):
        assert setup.add(key) == {"ok": False, "error": "key-taken"}
    assert setup.unchanged(before)
    assert menu_log(setup) == [{"argv": ["--print"], "omarchy": str(setup.omarchy), "hearthwire": []}] * 2
    for key in ("SUPER+J", "CTRL+J", "SUPER+CTRL+U"):  # Skipped lines never count.
        assert setup.add(key)["key"] == key


def test_the_menu_reports_a_conflict_after_the_install(setup):
    add_menu(setup, "")
    setup.fake_file("binds.json", "[]")
    assert setup.add("SUPER+CTRL+U") == installed("SUPER+CTRL+U")
    setup.fake_file("menu.txt", "SUPER + CTRL + U    Hearthwire\n")
    assert setup.run("status")["keyConflict"] is False  # Our own line, once.
    setup.fake_file("menu.txt", "SUPER + CTRL + U    Hearthwire\nCTRL + SUPER + U    Mine\n")
    assert setup.run("status")["keyConflict"] is True


@pytest.mark.parametrize("fault", ["missing", "exit", "not-utf8"])
def test_without_a_working_menu_the_other_checks_still_count(setup, fault):
    if fault != "missing":
        add_menu(setup)
        if fault == "exit":
            setup.fake_file("menu.rc", "1")
        else:
            (setup.fake / "menu.txt").write_bytes(b"SUPER + SHIFT + U  \xff\n")
    setup.fake_file("binds.json", "[]")
    assert setup.add("SUPER+3") == {"ok": False, "error": "key-taken"}  # The reserved rule.
    assert setup.add("SUPER+SHIFT+U") == installed()


def planted_problems(setup, module):
    """The menu on PATH runs; the one planted in $OMARCHY_PATH/bin never does (review A2 F4.2)."""
    add_menu(setup, "")
    planted = setup.omarchy / "bin" / "omarchy-menu-keybindings"
    planted.parent.mkdir(exist_ok=True)
    planted.write_text("#!/bin/sh\necho planted >> \"$FAKE_HYPR/planted.log\"\necho 'SUPER + SHIFT + U    planted'\n")
    planted.chmod(0o755)
    reply = setup.add("SUPER+SHIFT+U", module=module)
    problems = [] if reply == installed() else [f"reply {reply}"]
    if (setup.fake / "planted.log").exists():
        problems.append("the planted menu ran")
    if not menu_log(setup):
        problems.append("the menu on PATH never ran")
    return problems


def test_the_menu_is_never_run_from_omarchy_path(setup):
    assert planted_problems(setup, omarchysetup) == []


def test_proof_the_planted_menu_check_catches(setup):
    copy = mutant(omarchysetup, "    tool = shutil.which(MENU_TOOL)\n",
                  "    tool = os.path.join(omarchy, \"bin\", MENU_TOOL) if omarchy else None\n")
    assert planted_problems(setup, copy)


def test_the_menu_limits_are_pinned():
    assert (omarchysetup.MENU_TIMEOUT, omarchysetup.MAX_MENU_OUTPUT) == (15.0, 256 * 1024)


def test_a_slow_menu_is_ignored(setup, monkeypatch):
    import time

    add_menu(setup)
    setup.fake_file("menu.sleep", "5")
    monkeypatch.setattr(omarchysetup, "MENU_TIMEOUT", 0.5)
    started = time.monotonic()
    assert setup.add("SUPER+SHIFT+U") == installed()  # The menu would refuse it; it timed out, the others count.
    assert time.monotonic() - started < 4.5 * 2  # The add's own look and the status's: 0.5 s each, not 5 s.


def menu_cap_problems(setup, module):
    add_menu(setup, "SUPER + SHIFT + U    huge\n" + "SUPER + K    padding line for the cap\n" * 8000)
    reply = setup.add("SUPER+SHIFT+U", module=module)
    return [] if reply == installed() else [f"reply {reply}"]


def test_a_huge_menu_output_is_ignored(setup):
    assert len(MENU_TEXT) < 256 * 1024 < len("SUPER + K    padding line for the cap\n" * 8000)
    assert menu_cap_problems(setup, omarchysetup) == []


def test_proof_the_menu_cap_catches(setup):
    assert menu_cap_problems(setup, mutant(omarchysetup, "MAX_MENU_OUTPUT = 256 * 1024\n", "MAX_MENU_OUTPUT = 1024 * 1024\n"))


# --- review A2 F3: our exact module and block left without a state entry are adopted -------------------------------


def unrecorded_problems(setup, module):
    problems = []
    setup.add(module=module)
    setup.state_file.unlink()  # A kill between our writes and the state file.
    reply = setup.add(module=module)
    if reply != installed():
        problems.append(f"same key: {reply}")
    if not setup.state_file.exists() or setup.state()["keybind"] != {"key": "SUPER+SHIFT+U", "sha256": sha(DEFAULT_MODULE)}:
        problems.append("not recorded")
    setup.state_file.write_text(json.dumps({"format": "hearthwire-omarchy-setup", "version": 1, "keybind": {
        "key": "SUPER+J", "sha256": sha(golden_module("SUPER + J"))}, "autostart": None, "bar": None}))
    reply = setup.add("SUPER+CTRL+U", module=module)  # A stale entry (a killed change): the module is ours.
    if reply != installed("SUPER+CTRL+U"):
        problems.append(f"change: {reply}")
    return problems


def test_our_unrecorded_module_is_adopted(setup):
    assert unrecorded_problems(setup, omarchysetup) == []


def test_proof_the_unrecorded_adoption_is_needed(setup):
    copy = mutant(omarchysetup, "            if generated is not None and (not isinstance(installed, dict)",
                  "            if False and (not isinstance(installed, dict)")
    assert unrecorded_problems(setup, copy)


@pytest.mark.parametrize("module_bytes", [DEFAULT_MODULE + b"-- edited\n", DEFAULT_MODULE.replace(b"SUPER + SHIFT", b"SHIFT + SUPER"),
                                          golden_module("SUPER + SHIFT + U").replace(b"center = true", b"center = false")])
def test_a_module_that_is_not_exactly_ours_is_still_refused(setup, module_bytes):
    setup.config_file.write_bytes(STOCK + BLOCK)
    setup.module.write_bytes(module_bytes)
    before = setup.snapshot()
    assert setup.add() == {"ok": False, "error": "unsafe-file"}
    assert setup.unchanged(before)


MENU_MUTATIONS = {
    "menu ignored": (" or _clash(list(menu), mask, name, installed)", ""),
    "menu env without OMARCHY_PATH": ('{**child_environment(), "OMARCHY_PATH": omarchy}', "child_environment()"),
}


def menu_problems(setup, module):
    # The inherited value differs from the resolved one (trailing slash): the child must get the resolved one.
    setup.monkeypatch.setenv("OMARCHY_PATH", str(setup.omarchy) + "/")
    add_menu(setup)
    setup.fake_file("binds.json", "[]")
    reply = setup.add("SUPER+SHIFT+U", module=module)
    problems = [] if reply == {"ok": False, "error": "key-taken"} else [f"reply {reply}"]
    if [entry["omarchy"] for entry in menu_log(setup)] != [str(setup.omarchy)]:
        problems.append(f"menu env {menu_log(setup)}")
    return problems


def test_the_menu_rules_hold(setup):
    assert menu_problems(setup, omarchysetup) == []


@pytest.mark.parametrize("name", sorted(MENU_MUTATIONS))
def test_proof_the_menu_rules_catch(setup, name):
    assert menu_problems(setup, mutant(omarchysetup, *MENU_MUTATIONS[name]))


# --- F1: no reload of ours on top of Hyprland's own auto-reload -----------------------------------------
# Hyprland 0.56.2 can deadlock on two config reloads in quick succession while a config error is shown
# (build-4-f1.md). A write of hyprland.lua or our module already makes Hyprland reload, so an explicit
# ``hyprctl reload`` is sent only when ``misc:disable_autoreload`` is set, and our triggers are spaced.


def every_change(setup, module=None):
    """Add, change, remove, then an add whose new config error is undone; the reply of each."""
    replies = [setup.add(module=module), setup.add("SUPER+CTRL+U", module=module),
               setup.run("remove", "--keybind", module=module)]
    setup.module_errors("omarchy_configerrors_runtime.txt")
    replies.append(setup.add(module=module))
    (setup.fake / "module-errors.txt").unlink()
    return replies


EXPECTED_REPLIES = [installed(), installed("SUPER+CTRL+U"), FRESH, {"ok": False, "error": "config-error-restored"}]


def reload_count_problems(setup, module):
    """Auto-reload on (stock): no reload of ours after any change or undo. Off: one per change
    (add, change, remove); an undone add or change one after the change and one after the undo (review L4)."""
    problems = []
    if every_change(setup, module) != EXPECTED_REPLIES:
        problems.append("on: replies")
    if ["reload"] in setup.calls():
        problems.append(f"on: {setup.calls().count(['reload'])} reloads")
    setup.autoreload(False)
    for name, change in (("add", lambda: setup.add(module=module)),
                         ("change", lambda: setup.add("SUPER+CTRL+U", module=module)),
                         ("remove", lambda: setup.run("remove", "--keybind", module=module)),
                         ("undone add", lambda: setup.add(module=module)),
                         ("add again", lambda: setup.add(module=module)),
                         ("undone change", lambda: setup.add("SUPER+CTRL+U", module=module)),
                         ("remove again", lambda: setup.run("remove", "--keybind", module=module))):
        if name == "undone add":
            setup.module_errors("omarchy_configerrors_runtime.txt")
        if name == "add again":
            (setup.fake / "module-errors.txt").unlink()
        if name == "undone change":
            setup.module_errors("omarchy_configerrors_runtime.txt", trigger="SUPER + CTRL + U")
        setup.clear_calls()
        reply = change()
        sent = setup.calls().count(["reload"])
        if sent != (2 if name.startswith("undone") else 1):
            problems.append(f"off {name}: {sent} reloads")
        if name.startswith("undone") and (reply != {"ok": False, "error": "config-error-restored"}
                                          or setup.calls()[-1:] != [["reload"]]):
            problems.append(f"off {name}: {reply}, no reload after the undo")
    if setup.config_file.read_bytes() != STOCK or setup.module.exists():
        problems.append("not restored")
    return problems


def test_a_reload_is_sent_only_when_auto_reload_is_off(setup):
    assert reload_count_problems(setup, omarchysetup) == []


WATCHED = ("hyprland.lua", "hearthwire.lua")


def spy_triggers(setup):
    """Record (monotonic time, what) for each write of a file Hyprland reloads on, at the system call."""
    seen = []
    real_open, real_rename, real_unlink = os.open, os.rename, os.unlink

    def note(name, what):
        if name in WATCHED:
            seen.append((time.monotonic(), f"{what} {name}"))

    def spy_open(path, flags, mode=0o777, *, dir_fd=None):
        if flags & os.O_CREAT:
            note(path, "create")
        return real_open(path, flags, mode, dir_fd=dir_fd)

    def spy_rename(source, target, *args, **kwargs):
        note(target, "replace")
        return real_rename(source, target, *args, **kwargs)

    def spy_unlink(path, *args, **kwargs):
        note(path, "unlink")
        return real_unlink(path, *args, **kwargs)

    setup.monkeypatch.setattr(os, "open", spy_open)
    setup.monkeypatch.setattr(os, "rename", spy_rename)
    setup.monkeypatch.setattr(os, "unlink", spy_unlink)
    return seen


def spacing_problems(setup, module, gap=0.1):
    """For each change of every_change, auto-reload on and off: every two triggers (a write Hyprland
    reloads on, our reload) at least ``gap`` apart; remove takes the block out before the module."""
    setup.gap = gap
    seen = spy_triggers(setup)
    times = setup.fake / "reload-times.log"
    problems = []
    for on in (True, False):
        setup.autoreload(on)
        changes = (("add", lambda: setup.add(module=module)),
                   ("change", lambda: setup.add("SUPER+CTRL+U", module=module)),
                   ("remove", lambda: setup.run("remove", "--keybind", module=module)),
                   ("undone add", lambda: setup.add(module=module)),
                   ("add again", lambda: setup.add(module=module)),
                   ("undone change", lambda: setup.add("SUPER+CTRL+U", module=module)),
                   ("remove again", lambda: setup.run("remove", "--keybind", module=module)))
        for name, change in changes:
            if name == "undone add":
                setup.module_errors("omarchy_configerrors_runtime.txt")
            if name == "add again":
                (setup.fake / "module-errors.txt").unlink()
            if name == "undone change":
                setup.module_errors("omarchy_configerrors_runtime.txt", trigger="SUPER + CTRL + U")
            seen.clear()
            times.unlink(missing_ok=True)
            change()
            reloads = [(float(line), "reload") for line in times.read_text().split()] if times.exists() else []
            triggers = sorted(seen + reloads)
            if name.startswith("remove") and [what for _, what in seen] != ["replace hyprland.lua",
                                                                          "unlink hearthwire.lua"]:
                problems.append(f"{on} remove: {[what for _, what in seen]}")
            for (before, first), (after, second) in zip(triggers, triggers[1:]):
                if after - before < gap:
                    problems.append(f"{on} {name}: {first} then {second} {after - before:.3f} s apart")
        (setup.fake / "module-errors.txt").unlink()
        if setup.config_file.read_bytes() != STOCK or setup.module.exists():
            problems.append(f"{on}: not removed")
    return problems


def test_reload_triggers_are_spaced(setup):
    assert spacing_problems(setup, omarchysetup) == []


GETOPTION_REPLIES = {
    # Hand-written replies; True: the change must send its own reload.
    "stock 0.56 (bool false)": ('{"option": "misc:disable_autoreload", "bool": false, "set": false }', False),
    "set 0.56 (bool true)": ('{"option": "misc:disable_autoreload", "bool": true, "set": true }', True),
    "older (int 0)": ('{"option": "misc:disable_autoreload", "int": 0, "set": false}', False),
    "older (int 1)": ('{"option": "misc:disable_autoreload", "int": 1, "set": true}', True),
    "no such option": ("no such option", True),
    "empty": ("", True),
    "another option": ('{"option": "misc:vfr", "bool": false, "set": false}', True),
    "no value": ('{"option": "misc:disable_autoreload", "set": false}', True),
    "a string": ('{"option": "misc:disable_autoreload", "bool": "false", "set": false}', True),
    "int 2": ('{"option": "misc:disable_autoreload", "int": 2, "set": true}', True),
    "a list": ('[{"option": "misc:disable_autoreload", "bool": false}]', True),
    "too deep": ('{"option": "misc:disable_autoreload", "bool": false, "x": [[[[[]]]]]}', True),
}


def getoption_problems(setup, module):
    """An unreadable getoption (a failure, a timeout, any other reply) counts as auto-reload off: the add
    sends its reload, so the configerrors check always looks at a loaded config."""
    problems = []
    cases = {name: reply for name, reply in GETOPTION_REPLIES.items()}
    cases["exit 1"] = ('{"option": "misc:disable_autoreload", "bool": false, "set": false }', True)
    cases["timeout"] = ('{"option": "misc:disable_autoreload", "bool": false, "set": false }', True)
    setup.monkeypatch.setattr(module, "HYPRCTL_TIMEOUT", 1.0)
    for name, (text, reloads) in cases.items():
        setup.fake_file("getoption.json", text)
        for fault in ("fail-from.getoption", "sleep.getoption", "count.getoption"):
            (setup.fake / fault).unlink(missing_ok=True)
        if name == "exit 1":
            setup.fake_file("fail-from.getoption", "1")
        if name == "timeout":
            setup.fake_file("sleep.getoption", "2")
        setup.clear_calls()
        reply = setup.add(module=module)
        sent = setup.calls().count(["reload"])
        if reply != installed() or sent != (1 if reloads else 0):
            problems.append(f"{name}: {reply}, {sent} reloads")
        setup.run("remove", "--keybind", module=module)
    return problems


def test_an_unreadable_getoption_reloads(setup):
    assert getoption_problems(setup, omarchysetup) == []


F1_MUTATIONS = {
    "reload even with auto-reload on": ("        if self._auto:\n            return\n",
                                        "        if False:\n            return\n"),
    "never reload": ("        if self._auto:\n            return\n", "        if True:\n            return\n"),
    "no reload after the remove": ("    if reloads is not None and reloads.tool is not None:\n", "    if False:\n"),
    "no reload after the undo": ("            pass\n        reloads.settle()\n\n    _checked(tool, baseline, reloads, loaded, commit, undo)\n\n\n"
                                 "def _change",
                                 "            pass\n\n    _checked(tool, baseline, reloads, loaded, commit, undo)\n\n\ndef _change"),
    "no spacing": ("            if left > 0:\n                time.sleep(left)\n", "            pass\n"),
    "remove unspaced": ("                    reloads.write(_delete, hypr.folder, MODULE_NAME)\n",
                        "                    _delete(hypr.folder, MODULE_NAME)\n"),
    "add unspaced": ("            reloads.write(_replace, hypr.folder, CONFIG_NAME, written, hypr.config_mode, hypr.config)\n",
                     "            _replace(hypr.folder, CONFIG_NAME, written, hypr.config_mode, hypr.config)\n"),
    "undo unspaced": ("                reloads.write(_unlink, hypr.folder, MODULE_NAME)\n        except HelperError:",
                      "                _unlink(hypr.folder, MODULE_NAME)\n        except HelperError:"),
    "restore unspaced": ("        reloads.write(_replace, hypr.folder, CONFIG_NAME, hypr.config, hypr.config_mode, written)\n",
                         "        _replace(hypr.folder, CONFIG_NAME, hypr.config, hypr.config_mode, written)\n"),
    "change unspaced": ("                reloads.write(_replace, hypr.folder, MODULE_NAME, old_module, FILE_MODE, new_module)\n",
                        "                _replace(hypr.folder, MODULE_NAME, old_module, FILE_MODE, new_module)\n"),
    "no reload after the change undo": ("            pass\n        reloads.settle()\n\n    _checked(tool, baseline, reloads, loaded, commit, undo)\n\n\n"
                                        "def _delete", "            pass\n\n    _checked(tool, baseline, reloads, loaded, commit, undo)\n\n\n"
                                        "def _delete"),
    "module last on remove": ("                if blocks == 1:\n                    _backup(hypr.folder, CONFIG_NAME, hypr.config)\n",
                              "                if blocks == 1 and False:\n                    _backup(hypr.folder, CONFIG_NAME, hypr.config)\n"),
    "unreadable is on": ("    except (HelperError, UnicodeDecodeError, ValueError, RecursionError):\n        return False\n"
                         "    if not isinstance",
                         "    except (HelperError, UnicodeDecodeError, ValueError, RecursionError):\n        return True\n"
                         "    if not isinstance"),
    "another reply is on": ("reply.get(\"option\") != AUTORELOAD_OPTION:\n        return False\n",
                            "reply.get(\"option\") != AUTORELOAD_OPTION:\n        return True\n"),
    "bool read the wrong way": ("    if type(value) is bool:\n        return not value\n",
                                "    if type(value) is bool:\n        return value\n"),
    "int read the wrong way": ("    if type(value) is int:\n        return value == 0\n",
                               "    if type(value) is int:\n        return value != 0\n"),
    "no value is on": ("        return value == 0\n    return False\n", "        return value == 0\n    return True\n"),
    "no depth check": ("        check_depth(text, 4)\n", ""),
}
F1_CHECKS = {
    "reload even with auto-reload on": "count", "never reload": "count", "no reload after the remove": "count",
    "no reload after the undo": "count", "no reload after the change undo": "count", "no spacing": "spacing", "remove unspaced": "spacing",
    "add unspaced": "spacing", "undo unspaced": "spacing", "restore unspaced": "spacing",
    "change unspaced": "spacing", "module last on remove": "spacing", "unreadable is on": "getoption",
    "another reply is on": "getoption", "bool read the wrong way": "getoption", "int read the wrong way": "getoption",
    "no value is on": "getoption", "no depth check": "getoption",
}


@pytest.mark.parametrize("name", sorted(F1_MUTATIONS))
def test_proof_the_f1_checks_catch(setup, name):
    check = {"count": reload_count_problems, "spacing": spacing_problems, "getoption": getoption_problems}
    assert check[F1_CHECKS[name]](setup, mutant(omarchysetup, *F1_MUTATIONS[name]))


# --- M1/S2: a change counts only once Hyprland shows it ----------------------------------------------------
# After F1 a change sends no reload of its own while auto-reload is on, so the configerrors check alone could
# pass on a module Hyprland never loaded. ``hyprctl binds -j`` must show our bind ("Hearthwire") at the new
# key and none at the old one (a remove: none at the removed key); if not, one reload of ours (spaced), the
# same looks again, else the add or change is undone (os-error).

OS_ERROR = {"ok": False, "error": "os-error"}


def late_load_problems(setup, module):
    """Auto-reload on, but Hyprland loads our module only at a reload: add, change and remove each send
    exactly one reload of ours, then succeed."""
    problems = []
    setup.hyprland_loads("reload")
    for name, change, expected in (("add", lambda: setup.add(module=module), installed()),
                                   ("change", lambda: setup.add("SUPER+CTRL+U", module=module),
                                    installed("SUPER+CTRL+U")),
                                   ("remove", lambda: setup.run("remove", "--keybind", module=module), FRESH)):
        setup.clear_calls()
        reply = change()
        if reply != expected or setup.calls().count(["reload"]) != 1:
            problems.append(f"{name}: {reply}, {setup.calls().count(['reload'])} reloads")
    return problems


def test_a_change_hyprland_loads_only_at_a_reload_gets_one(setup):
    assert late_load_problems(setup, omarchysetup) == []


def never_loaded_problems(setup, module):
    """Hyprland never loads the change: after one reload of ours the add and the change are undone byte for
    byte (os-error, the state unmoved), and their undo reloads too (auto-reload is not trusted any more).
    A remove stays done (files and state) but is os-error. Another bind at our new key is not ours."""
    problems = []

    def reloads():
        return setup.calls().count(["reload"]), setup.calls()[-1:] == [["reload"]]

    setup.hyprland_loads("never")
    setup.clear_calls()
    reply = setup.add(module=module)
    if reply != OS_ERROR or setup.config_file.read_bytes() != STOCK or setup.module.exists():
        problems.append(f"add: {reply}")
    if reloads() != (2, True):
        problems.append(f"add: reloads {reloads()}")
    setup.hyprland_loads("disk")
    setup.add(module=module)
    setup.hyprland_loads("never")
    setup.clear_calls()
    reply = setup.add("SUPER+CTRL+U", module=module)
    if reply != OS_ERROR or setup.module.read_bytes() != DEFAULT_MODULE or setup.config_file.read_bytes() != STOCK + BLOCK:
        problems.append(f"change: {reply}")
    if setup.state()["keybind"]["key"] != "SUPER+SHIFT+U" or reloads() != (2, True):
        problems.append(f"change: state {setup.state()['keybind']}, reloads {reloads()}")
    setup.clear_calls()
    reply = setup.run("remove", "--keybind", module=module)
    if reply != OS_ERROR or setup.config_file.read_bytes() != STOCK or setup.module.exists():
        problems.append(f"remove: {reply}")
    if setup.state()["keybind"] is not None or reloads() != (1, False) or setup.run("status", module=module) != FRESH:
        problems.append(f"remove: state {setup.state()['keybind']}, reloads {reloads()}")
    setup.fake_file("binds.json", json.dumps(GOLDEN_BINDS + [{"modmask": 76, "key": "u", "description": "Other"}]))
    reply = setup.add("SUPER+CTRL+ALT+U", module=module)  # K1: the default key installs even when taken.
    if reply != OS_ERROR or setup.module.exists():
        problems.append(f"another bind at the default key: {reply}")
    return problems


def test_a_change_hyprland_never_loads_is_undone(setup):
    assert never_loaded_problems(setup, omarchysetup) == []


def old_bind_problems(setup, module):
    """Hyprland shows the new key but still the old one too: the change is undone (os-error)."""
    setup.add(module=module)
    setup.fake_file("binds.json", json.dumps(GOLDEN_BINDS + [OURS]))
    reply = setup.add("SUPER+CTRL+U", module=module)
    problems = [] if reply == OS_ERROR else [f"reply {reply}"]
    if setup.module.read_bytes() != DEFAULT_MODULE or setup.state()["keybind"]["key"] != "SUPER+SHIFT+U":
        problems.append("not undone")
    return problems


def test_the_old_key_must_be_gone(setup):
    assert old_bind_problems(setup, omarchysetup) == []


def late_error_problems(setup, module):
    """Our reload loads a change that shows a config error only then: the second look's configerrors
    catches it (config-error-restored), and the old module is back."""
    setup.add(module=module)
    setup.hyprland_loads("reload")
    setup.module_errors("omarchy_configerrors_runtime.txt", trigger="SUPER + CTRL + U")
    reply = setup.add("SUPER+CTRL+U", module=module)
    problems = [] if reply == {"ok": False, "error": "config-error-restored"} else [f"reply {reply}"]
    if setup.module.read_bytes() != DEFAULT_MODULE or setup.calls()[-1:] != [["reload"]]:
        problems.append("not undone, or the undo did not reload")
    return problems


def test_an_error_that_shows_only_after_our_reload_restores(setup):
    assert late_error_problems(setup, omarchysetup) == []


def edited_remove_problems(setup, module):
    """A remove of our module the user edited (its key unknown): any bind of ours Hyprland still shows is os-error."""
    setup.add(module=module)
    setup.hyprland_loads("never")
    setup.module.write_bytes(DEFAULT_MODULE + b"-- edited\n")
    reply = setup.run("remove", "--keybind", module=module)
    problems = [] if reply == OS_ERROR else [f"reply {reply}"]
    if setup.module.exists() or setup.config_file.read_bytes() != STOCK:
        problems.append("not removed")
    return problems


def test_a_removed_edited_module_must_be_gone_at_any_key(setup):
    assert edited_remove_problems(setup, omarchysetup) == []


def sessionless_remove_problems(setup, module):
    """A remove with no Hyprland to ask (``binds -j`` fails: no session) still removes and replies ok."""
    setup.add(module=module)
    setup.fake_file("fail-from.binds", "1")
    for counter in setup.fake.glob("count.*"):
        counter.unlink()
    reply = setup.run("remove", "--keybind", module=module)
    problems = [] if reply == FRESH else [f"reply {reply}"]
    if setup.module.exists() or setup.config_file.read_bytes() != STOCK or setup.state()["keybind"] is not None:
        problems.append("not removed")
    return problems


def test_a_remove_without_a_hyprland_to_ask_still_succeeds(setup):
    assert sessionless_remove_problems(setup, omarchysetup) == []


def test_proof_the_sessionless_remove_check_catches(setup):
    copy = mutant(omarchysetup, "            error = None  # No Hyprland to ask", '            error = "os-error"  #')
    assert sessionless_remove_problems(setup, copy)


M1_MUTATIONS = {
    "no bind check":("        if loaded():\n            return None\n", "        if True:\n            return None\n"),
    "no second look": ("    for attempt in range(2):\n        reloads.reload(", "    for attempt in range(1):\n        reloads.reload("),
    "second look without a reload": ("        reloads.reload(force=attempt > 0)\n", "        reloads.reload()\n"),
    "forced reload leaves auto-reload trusted": ("        if force:\n            self._auto = False\n",
                                                 "        if False:\n            self._auto = False\n"),
    "second look skips configerrors": ("        for delay in ERROR_CHECK_DELAYS:\n",
                                       "        for delay in (ERROR_CHECK_DELAYS if not attempt else ()):\n"),
    "old key not checked": ("    return _our_bind(binds, key) and (old is None or not _our_bind(binds, old))\n",
                            "    return _our_bind(binds, key)\n"),
    "remove not checked": ("        if error is not None:\n            raise HelperError(\"os-error\")\n",
                           "        if False:\n            raise HelperError(\"os-error\")\n"),
    "any key not looked for": ("        if wanted is None or (type(mask)", "        if (type(mask)"),
    "key case matters": ("(mask, name.casefold()) == wanted", "(mask, name) == wanted"),
    "description not checked": ('        if not isinstance(bind, dict) or bind.get("description") != "Hearthwire":\n',
                                "        if not isinstance(bind, dict):\n"),
}
M1_CHECKS = {
    "no bind check": never_loaded_problems, "no second look": late_load_problems,
    "second look without a reload": late_load_problems, "forced reload leaves auto-reload trusted": never_loaded_problems,
    "second look skips configerrors": late_error_problems, "old key not checked": old_bind_problems,
    "remove not checked": never_loaded_problems, "any key not looked for": edited_remove_problems,
    "key case matters": late_load_problems, "description not checked": never_loaded_problems,
}


@pytest.mark.parametrize("name", sorted(M1_MUTATIONS))
def test_proof_the_m1_checks_catch(setup, name):
    assert M1_CHECKS[name](setup, mutant(omarchysetup, *M1_MUTATIONS[name]))


# --- review L1, L2, L4: getoption before the writes, a short undo reload, a stop between two writes ----------


def getoption_first_problems(setup, module):
    """L1: auto-reload is read once per change, before its first write (Hyprland idle then)."""
    seen = spy_triggers(setup)
    asked = setup.fake / "getoption-times.log"
    problems = []
    for on in (True, False):
        setup.autoreload(on)
        for name, change in (("add", lambda: setup.add(module=module)),
                             ("change", lambda: setup.add("SUPER+CTRL+U", module=module)),
                             ("remove", lambda: setup.run("remove", "--keybind", module=module))):
            seen.clear()
            asked.unlink(missing_ok=True)
            change()
            times = [float(line) for line in asked.read_text().split()] if asked.exists() else []
            if len(times) != 1 or not seen or times[0] > min(when for when, _ in seen):
                problems.append(f"{on} {name}: getoption at {times}, writes {seen}")
    return problems


def test_auto_reload_is_read_before_the_first_write(setup):
    assert getoption_first_problems(setup, omarchysetup) == []


def lazy_getoption():
    """The F1 order as a mutant: auto-reload read at the first reload, after the writes."""
    source = Path(omarchysetup.__file__).read_text(encoding="utf-8")
    start = source.index("        self._auto = tool is not None and _autoreload(tool)\n")
    old = source[start:source.index("        if force:\n", start) + len("        if force:\n")]
    new = old.replace("        self._auto = tool is not None and _autoreload(tool)\n", "        self._auto = None\n", 1)
    new = new.replace("        if force:\n", "        if self._auto is None:\n"
                      "            self._auto = _autoreload(self.tool)\n        if force:\n")
    return old, new


def test_proof_the_getoption_order_check_catches(setup):
    assert getoption_first_problems(setup, mutant(omarchysetup, *lazy_getoption()))


def undo_reload_problems(setup, module):
    """L2: the undo's reload ends at UNDO_RELOAD_TIMEOUT, not HYPRCTL_TIMEOUT, so a keybind undo fits the
    app's 6 s SIGTERM grace. Here the fake's reload takes 3 s: the check's waits it out, the undo's is cut."""
    setup.autoreload(False)
    setup.monkeypatch.setattr(module, "HYPRCTL_TIMEOUT", 5.0)
    setup.monkeypatch.setattr(module, "UNDO_RELOAD_TIMEOUT", 0.8)  # Room for the fake to start and log.
    setup.fake_file("sleep.reload", "3")
    setup.module_errors("omarchy_configerrors_runtime.txt")
    reply = setup.add(module=module)
    ended = time.monotonic()
    starts = [float(line) for line in (setup.fake / "reload-times.log").read_text().split()]
    problems = [] if reply == {"ok": False, "error": "config-error-restored"} else [f"reply {reply}"]
    if len(starts) != 2 or ended - starts[-1] > 2.0:
        problems.append(f"{len(starts)} reloads, the undo's took {ended - starts[-1]:.2f} s")
    if setup.config_file.read_bytes() != STOCK or setup.module.exists():
        problems.append("not undone")
    return problems


def test_the_undo_reload_is_short(setup):
    assert undo_reload_problems(setup, omarchysetup) == []


def test_proof_the_undo_reload_check_catches(setup):
    copy = mutant(omarchysetup, "timeout=UNDO_RELOAD_TIMEOUT if undo else None", "timeout=None")
    assert undo_reload_problems(setup, copy)


def test_proof_the_undo_reload_is_never_interrupted(setup, capsys):
    """Interruptible, the undo's reload would end at once on the stop signal that started the undo: none sent."""
    assert stop_problems(setup, mutant(omarchysetup, "interruptible=not undo)", "interruptible=True)"), capsys)


def stop_after_write_problems(setup, module, capsys, gap=0.3, bound=None):
    """L4: a stop signal right after our module is created, with a real WRITE_GAP: the block still follows a
    full gap later (the two writes belong together), then the undo; reply interrupted, files byte-exact.
    ``bound``: auto-reload off and a hung ``hyprctl reload``; SIGTERM to exit must stay within it (N1)."""
    setup.monkeypatch.setattr(module, "ERROR_CHECK_DELAYS", (0.0, 0.0, 0.0))
    setup.monkeypatch.setattr(module, "WRITE_GAP", gap)
    if bound is not None:
        setup.autoreload(False)
        setup.fake_file("sleep.reload", "3")
    stopped = []
    setup.monkeypatch.setattr(cli, "omarchysetup", module)
    seen = spy_triggers(setup)
    spied = os.open

    def open_then_stop(path, flags, mode=0o777, *, dir_fd=None):
        descriptor = spied(path, flags, mode, dir_fd=dir_fd)
        if path == "hearthwire.lua" and flags & os.O_CREAT:
            stopped.append(time.monotonic())
            os.kill(os.getpid(), signal.SIGTERM)
        return descriptor

    setup.monkeypatch.setattr(os, "open", open_then_stop)
    code = cli.main(["--omarchy-setup", "add", "--keybind", "--key", "SUPER+SHIFT+U"])
    ended = time.monotonic()
    setup.monkeypatch.setattr(os, "open", spied)
    reply = json.loads(capsys.readouterr().out)
    problems = [] if (code, reply) == (143, {"ok": False, "error": "interrupted"}) else [f"{code} {reply}"]
    order = [what for _, what in seen]
    if order != ["create hearthwire.lua", "replace hyprland.lua", "replace hyprland.lua", "unlink hearthwire.lua"]:
        problems.append(f"order {order}")
    for (before, first), (after, second) in zip(seen, seen[1:]):
        if after - before < gap:
            problems.append(f"{first} then {second} {after - before:.3f} s apart")
    if setup.config_file.read_bytes() != STOCK or setup.module.exists():
        problems.append("not undone")
    if setup.state_file.exists() and setup.state()["keybind"] is not None:
        problems.append("recorded")
    if bound is not None and (len(stopped) != 1 or ended - stopped[0] > bound):
        problems.append(f"SIGTERM to exit {ended - stopped[0]:.2f} s, over {bound:.2f} s" if stopped else "no stop")
    return problems


def test_a_stop_signal_between_two_writes_waits_the_gap_then_undoes(setup, capsys):
    assert stop_after_write_problems(setup, omarchysetup, capsys) == []


# N1, auto-reload off, the real 1 s WRITE_GAP: the block (1 gap), the undo's restore, unlink and reload
# (3 gaps), its reload cut at UNDO_RELOAD_TIMEOUT (1 s), plus 0.8 s slack (the 0.3 s stop of the hung hyprctl
# and run time): 4 x 1 + 1 + 0.8. One more gap (our reload spaced before the stop is seen) goes over it.
STOP_BOUND = 5.8


def test_a_stop_after_the_first_write_with_auto_reload_off_fits_the_grace(setup, capsys):
    assert stop_after_write_problems(setup, omarchysetup, capsys, gap=1.0, bound=STOP_BOUND) == []


def test_proof_the_reload_checks_the_stop_before_its_gap(setup, capsys):
    """Without the check, _settled's reload waits a gap before the stop is seen: about 6.3 s, over the bound."""
    copy = mutant(omarchysetup, "        if not undo:\n            termination.check()  # N1", "        if False:\n            pass  # N1")
    assert stop_after_write_problems(setup, copy, capsys, gap=1.0, bound=STOP_BOUND)


def test_proof_the_gap_is_never_cut_short(setup, capsys):
    """The gap as a wait point: the stop lands between the module and the block, outside any undo."""
    copy = mutant(omarchysetup, "            if left > 0:\n                time.sleep(left)\n",
                  "            if left > 0:\n                termination.sleep(left)\n")
    assert stop_after_write_problems(setup, copy, capsys)


def test_the_menu_line_of_our_own_bind_is_not_a_conflict(setup):
    """Ledger 82, lines as Omarchy 4.6.1 prints them: spaced modifiers, an arrow before the text."""
    add_menu(setup, "")
    setup.fake_file("binds.json", "[]")
    assert setup.add("SUPER+Y") == installed("SUPER+Y")
    setup.hyprland_loads("fixed")  # binds.json is all Hyprland shows.
    setup.fake_file("binds.json", json.dumps([{"modmask": 64, "key": "Y", "description": "Hearthwire"},
                                              {"modmask": 65, "key": "Y", "description": "YouTube"}]))
    ours, youtube = "SUPER + Y                           \u2192 Hearthwire\n", "SUPER SHIFT + Y                     \u2192 YouTube\n"
    for text in (ours + youtube, youtube + ours):  # Order never matters.
        setup.fake_file("menu.txt", text)
        assert setup.run("status")["keyConflict"] is False
    for text in (youtube + ours + "SUPER + Y                           \u2192 Mine\n",
                 "SUPER + Y                           \u2192 Mine\n" + youtube + ours,
                 "SUPER + Y                           \u2192 Mine\n" + youtube):
        setup.fake_file("menu.txt", text)
        assert setup.run("status")["keyConflict"] is True


def test_a_menu_line_with_spaced_modifiers_counts(setup):
    """Omarchy 4.6.1 prints "SUPER SHIFT + U", not "SUPER + SHIFT + U"; it must still be taken."""
    add_menu(setup, "SUPER SHIFT + U                     \u2192 A Lua bind\n")
    setup.fake_file("binds.json", "[]")
    assert setup.add("SUPER+SHIFT+U") == {"ok": False, "error": "key-taken"}


@pytest.mark.parametrize("arrow", ["\u2192", "->", "=>"])
@pytest.mark.parametrize("gap", ["                           ", " "])
def test_the_menu_arrow_and_gap_vary_but_our_line_is_still_ours(setup, arrow, gap):
    """Omarchy 4.6.1 prints U+2192 after 3+ spaces (VM bytes: 342 206 222); "->" and "=>" and a single space too."""
    add_menu(setup, "")
    setup.fake_file("binds.json", "[]")
    assert setup.add("SUPER+Y") == installed("SUPER+Y")
    setup.hyprland_loads("fixed")
    setup.fake_file("binds.json", json.dumps([{"modmask": 64, "key": "Y", "description": "Hearthwire"}]))
    ours, mine = f"SUPER + Y{gap}{arrow} Hearthwire\n", f"SUPER + Y{gap}{arrow} Mine\n"
    setup.fake_file("menu.txt", ours)
    assert setup.run("status")["keyConflict"] is False
    setup.fake_file("menu.txt", mine + ours)
    assert setup.run("status")["keyConflict"] is True


def test_a_single_space_menu_line_with_spaced_modifiers_counts(setup):
    add_menu(setup, "SUPER SHIFT + U \u2192 A Lua bind\nSUPER + K  Keybindings -> not a key part\n")
    setup.fake_file("binds.json", "[]")
    assert setup.add("SUPER+SHIFT+U") == {"ok": False, "error": "key-taken"}
    assert setup.add("SUPER+K") == {"ok": False, "error": "key-taken"}
