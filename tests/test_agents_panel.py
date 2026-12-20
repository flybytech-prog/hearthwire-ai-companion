"""Task 015 A1: Omarchy Agents-panel records after the app's usage run, and ``--agents-panel clear``.

Everything runs through cli.main in tmp_path (HOME and the state folder).
The network is the boundary: ``collect_snapshot`` returns the sanitized
tests/fixtures/omarchy_usage_snapshot.json (five providers: ok, transient,
unauthenticated, an expired sign-in with a markup name, rate limited with odd
windows). The clock is fixed. Expected records are written out by hand from
the plan's "R0b results" and "Agents-panel records".

Security rules carry a ``*_problems`` check that is [] for the real module and
non-empty for a mutant with the rule taken out (``test_proof_*``).
"""

import copy
import json
import os
import stat
from datetime import datetime, timedelta, timezone

import pytest

from conftest import fixture
from hearthwire import cli
from hearthwire.core import agentspanel
from test_frontend import mutant

SNAPSHOT = json.loads(fixture("omarchy_usage_snapshot.json").read_text(encoding="utf-8"))
NOW = datetime(2026, 11, 30, 12, 34, 56, tzinfo=timezone.utc)
PROVIDERS = "--providers=claude,codex,cursor,copilot,devin"
AUTH = "Sign in with the provider CLI, then Hearthwire shows its limits here."
STALE = "These numbers may be out of date: Hearthwire hasn't refreshed them recently."
OMARCHY_RECORD = b'{"schemaVersion":1,"id":"claude","name":"Claude","limits":[]}'


def expected(provider_id):
    """Hand-worked from the fixture (limitsFetchedAt: `date -u -d 2026-11-30T12:00:00Z +%s` = 1796040000).

    Task 030 item 7 (Omarchy 4.6.1 lab VM): the fixture holds the real captions "Session · 5h" and
    "Weekly · 7d", which Omarchy reads as Session and Weekly only as "Session (5-hour)" and
    "Weekly (7-day)"; retryAdvised is always false (true made Omarchy re-run every 30 s); Claude's
    reading is 34 min old at NOW (more than 20), so it is marked stale with its own help text;
    authHelpText is the sign-in line only for a sign-in problem."""
    base = {"schemaVersion": 1, "id": f"hearthwire-{provider_id}", "updatedAt": "2026-11-30T12:34:56Z",
            "limitsStale": False, "authHelpText": "", "retryAdvised": False,
            "hasLocalStats": False, "hasPromptStats": False}
    return {**base, **{
        "claude": {"name": "Claude Code (Hearthwire)", "ready": True, "tierLabel": "Max",
                   "limits": [{"label": "Session (5-hour)", "percent": 0.42, "resetsAt": "2026-12-01T03:00:00Z"},
                              {"label": "Weekly (7-day)", "percent": 0.885, "resetsAt": "2026-12-05T08:30:00Z"}],
                   "limitsFetchedAt": 1796040000123, "usageStatusText": "",
                   "limitsStale": True, "authHelpText": STALE},
        "codex": {"name": "Codex (Hearthwire)", "ready": False, "tierLabel": "Other",
                  "limits": [{"label": "Limit", "percent": 1.0, "resetsAt": ""}],
                  "limitsFetchedAt": 1796030100000, "usageStatusText": "Codex limits unavailable"},
        "cursor": {"name": "Cursor (Hearthwire)", "ready": False, "tierLabel": "", "limits": [],
                   "limitsFetchedAt": 0, "usageStatusText": "Waiting for auth", "authHelpText": AUTH},
        "copilot": {"name": "GitHub Copilot (Hearthwire)", "ready": False, "tierLabel": "Other", "limits": [],
                    "limitsFetchedAt": 0, "usageStatusText": "Sign-in expired", "authHelpText": AUTH},
        "devin": {"name": "Devin (Hearthwire)", "ready": False, "tierLabel": "Team",
                  "limits": [{"label": "Daily", "percent": 0.0, "resetsAt": ""},
                             {"label": "Limit", "percent": 0.595, "resetsAt": "2026-12-02T00:00:00Z"}],
                  "limitsFetchedAt": 0, "usageStatusText": "Devin limits unavailable"},
    }[provider_id]}


RECORD_KEYS = {"schemaVersion", "id", "name", "updatedAt", "ready", "tierLabel", "limits", "limitsStale",
               "limitsFetchedAt", "retryAdvised", "usageStatusText", "authHelpText", "hasLocalStats", "hasPromptStats"}


def mode(path):
    return stat.S_IMODE(os.lstat(path).st_mode)


class Panel:
    def __init__(self, tmp_path, monkeypatch, capsys):
        self.tmp = tmp_path
        self.monkeypatch = monkeypatch
        self.capsys = capsys
        self.home = tmp_path / "home"
        self.state = self.home / ".local" / "state"
        self.usage = self.state / "omarchy" / "agents" / "usage"
        self.usage.mkdir(parents=True)
        for folder in (self.home, self.home / ".local", self.state, self.state / "omarchy",
                       self.state / "omarchy" / "agents", self.usage):
            folder.chmod(0o755)
        self.omarchy_record = self.usage / "claude.json"
        self.omarchy_record.write_bytes(OMARCHY_RECORD)
        self.omarchy_record.chmod(0o600)
        monkeypatch.setenv("HOME", str(self.home))
        monkeypatch.delenv("XDG_STATE_HOME", raising=False)
        monkeypatch.setenv("HEARTHWIRE_FRONTEND", "app")
        monkeypatch.delenv("HEARTHWIRE_AGENTS_PANEL", raising=False)
        monkeypatch.delenv("HEARTHWIRE_OMARCHY_BAR", raising=False)
        self.snapshot = copy.deepcopy(SNAPSHOT)
        monkeypatch.setattr(cli, "collect_snapshot", lambda **kwargs: copy.deepcopy(self.snapshot))
        monkeypatch.setattr(agentspanel, "_now", lambda: NOW)

    def usage_run(self, *argv, module=None):
        """The app's usage run; (exit code, stdout, stderr)."""
        self.monkeypatch.setattr(cli, "agentspanel", module or agentspanel)
        code = cli.main(list(argv or ("--json", PROVIDERS)))
        captured = self.capsys.readouterr()
        return code, captured.out, captured.err

    def run(self, *argv, module=None):
        code, out, err = self.usage_run(*argv, module=module)
        assert code == 0 and err == "" and out.count("\n") == 1
        return json.loads(out)

    def records(self):
        """Our records: hearthwire-<catalog id>.json, regular files."""
        names = {f"hearthwire-{provider}.json" for provider in ("claude", "codex", "cursor", "antigravity", "copilot",
                                                                 "devin", "grok")}
        return {path.name: json.loads(path.read_bytes()) for path in sorted(self.usage.glob("hearthwire-*.json"))
                if path.name in names and path.is_file() and not path.is_symlink()}

    def files(self, root=None):
        """Every entry below ``root`` (default HOME): kind, mode, bytes or link target."""
        found = {}
        for path in sorted((root or self.home).rglob("*")):
            info = os.lstat(path)
            if stat.S_ISLNK(info.st_mode):
                found[str(path)] = ("link", os.readlink(path))
            elif stat.S_ISDIR(info.st_mode):
                found[str(path)] = ("dir", stat.S_IMODE(info.st_mode))
            else:
                found[str(path)] = ("file", stat.S_IMODE(info.st_mode), path.read_bytes())
        return found


@pytest.fixture
def panel(tmp_path, monkeypatch, capsys):
    return Panel(tmp_path, monkeypatch, capsys)


# --- records ---------------------------------------------------------------------------------------------


def records_problems(panel, module):
    """Every listed provider of the snapshot gets exactly the allow-listed record; nothing secret reaches a byte."""
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude,codex,cursor,copilot,devin")
    panel.usage_run(module=module)
    problems = []
    found = panel.records()
    if sorted(found) != sorted(f"hearthwire-{name}.json" for name in ("claude", "codex", "cursor", "copilot", "devin")):
        problems.append(f"records {sorted(found)}")
    for name, value in found.items():
        provider = name[len("hearthwire-"):-len(".json")]
        if set(value) != RECORD_KEYS:
            problems.append(f"{name}: keys {sorted(set(value) ^ RECORD_KEYS)}")
        elif value != expected(provider):
            problems.append(f"{name}: {value}")
        if mode(panel.usage / name) != 0o600:
            problems.append(f"{name}: mode {oct(mode(panel.usage / name))}")
    for path in panel.home.rglob("*"):
        if path.is_file() and not path.is_symlink():
            data = path.read_bytes()
            for word in (b"SENTINEL", b"@", b"error_message", b"<", b"&", b"\\n", b"12.5", b"used_amount"):
                if word in data:
                    problems.append(f"{path.name} holds {word!r}")
    return problems


def test_records_hold_exactly_the_allow_list(panel):
    assert records_problems(panel, agentspanel) == []
    assert panel.omarchy_record.read_bytes() == OMARCHY_RECORD and mode(panel.omarchy_record) == 0o600
    assert mode(panel.usage) == 0o755  # Omarchy's folder: never changed by us.


RECORD_MUTATIONS = {
    "a field copied from the provider": ('        "hasPromptStats": False,\n    }',
                                         '        "hasPromptStats": False,\n'
                                         '        **{k: v for k, v in provider.items() if k == "error_message"},\n    }'),
    "a label unchecked": ('            "label": _plain(_label(window.get("caption")), RECORD_CHARSET, "Limit"),',
                          '            "label": str(window.get("caption")),'),
    "a name unchecked": ('    display = _plain(provider.get("display_name"), RECORD_CHARSET, catalog_name)',
                         '    display = str(provider.get("display_name"))'),
    "percent not a fraction": ('            "percent": round(min(max(used / 100, 0.0), 1.0), 4),',
                               '            "percent": used,'),
    "time as ISO": ('        "limitsFetchedAt": int(fetched.timestamp() * 1000) if fetched else 0,',
                    '        "limitsFetchedAt": _iso_z(fetched) if fetched else 0,'),
    "stats flags left out": ('        "hasLocalStats": False,\n', ""),
}


@pytest.mark.parametrize("name", sorted(RECORD_MUTATIONS))
def test_proof_the_record_rules_catch(panel, name):
    assert records_problems(panel, mutant(agentspanel, *RECORD_MUTATIONS[name]))


def listing_problems(panel, module):
    """Only (snapshot ∩ list) gets a record; our other records go; foreign names stay; none removes all of ours."""
    stale = panel.usage / "hearthwire-codex.json"
    stale.write_text("{}")
    foreign = {panel.usage / name: b"x" for name in ("hearthwire-notes.json", "hearthwire-qwen.json", "codex.json",
                                                      "hearthwire-claude.json.bak")}
    for path, data in foreign.items():
        path.write_bytes(data)
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude,grok")  # grok is not in the snapshot.
    panel.usage_run(module=module)
    problems = []
    if sorted(panel.records()) != ["hearthwire-claude.json"]:
        problems.append(f"after claude,grok: {sorted(panel.records())}")
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "none")
    panel.usage_run(module=module)
    if panel.records():
        problems.append(f"after none: {sorted(panel.records())}")
    if any(not path.exists() or path.read_bytes() != data for path, data in foreign.items()):
        problems.append("a foreign file changed")
    if panel.omarchy_record.read_bytes() != OMARCHY_RECORD:
        problems.append("Omarchy's record changed")
    return problems


def test_only_listed_providers_of_the_snapshot_get_a_record(panel):
    assert listing_problems(panel, agentspanel) == []


LISTING_MUTATIONS = {
    "every provider written": ('        listed = [provider for provider in providers\n'
                               '                  if provider["provider_id"] in wanted and provider["provider_id"] in run]',
                               "        listed = list(providers)"),
    "foreign names removed": ("    for provider_id in PROVIDER_IDS:\n        if provider_id in kept:",
                              '    for provider_id in [*PROVIDER_IDS, "notes", "qwen"]:\n        if provider_id in kept:'),
    "nothing removed": ("            os.unlink(f\"{RECORD_PREFIX}{provider_id}.json\", dir_fd=folder)\n",
                        "            pass\n"),
}


@pytest.mark.parametrize("name", sorted(LISTING_MUTATIONS))
def test_proof_the_listing_rules_catch(panel, name):
    assert listing_problems(panel, mutant(agentspanel, *LISTING_MUTATIONS[name]))


def test_stdout_stderr_and_exit_are_the_same_with_records(panel):
    plain = panel.usage_run()
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude,devin")
    panel.monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    assert panel.usage_run() == plain
    assert sorted(panel.records()) == ["hearthwire-claude.json", "hearthwire-devin.json"]
    assert plain[0] == 0 and plain[2] == "" and json.loads(plain[1]) == SNAPSHOT


def test_a_failing_write_changes_nothing_the_app_sees(panel, monkeypatch):
    plain = panel.usage_run()

    def broken(*args, **kwargs):
        raise RuntimeError("boom")

    monkeypatch.setattr(os, "rename", broken)
    monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude")
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    assert panel.usage_run() == plain
    assert panel.records() == {}


# --- gating: app mode, the exact value, the usage run ---------------------------------------------------------


GATES = {
    "plasma mode": {"HEARTHWIRE_FRONTEND": None},
    "no --providers": {"argv": ("--json",)},
    **{f"value {value!r}": {"HEARTHWIRE_AGENTS_PANEL": value} for value in (
        "", "claude,claude", "Claude", "claude,", ",claude", " claude", "claude ", "none,claude", "qwen",
        "claude codex", "claude;codex", "NONE", "all", "claude,\ncodex")},
}


def gate_problems(panel, module, name):
    stale = panel.usage / "hearthwire-codex.json"
    stale.write_text("{}")
    gate = GATES[name]
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude")
    for variable, value in gate.items():
        if variable == "argv":
            continue
        if value is None:
            panel.monkeypatch.delenv(variable, raising=False)
        else:
            panel.monkeypatch.setenv(variable, value)
    before = panel.files()
    panel.usage_run(*gate.get("argv", ()), module=module)
    return [] if panel.files() == before else [f"{name}: files changed"]


@pytest.mark.parametrize("name", sorted(GATES))
def test_records_need_app_mode_an_exact_list_and_the_usage_run(panel, name):
    assert gate_problems(panel, agentspanel, name) == []


GATE_MUTATIONS = {
    "no app-mode check": ("        if frontend.mode(values) != frontend.APP:\n            return\n", "", "plasma mode"),
    "no grammar": ("    if _LIST.fullmatch(value) is None:\n        return None\n", "", "value 'Claude'"),
    "duplicates allowed": ("    return ids if len(set(ids)) == len(ids) else None\n", "    return ids\n",
                           "value 'claude,claude'"),
}


@pytest.mark.parametrize("name", sorted(GATE_MUTATIONS))
def test_proof_the_gates_catch(panel, name):
    old, new, gate = GATE_MUTATIONS[name]
    assert gate_problems(panel, mutant(agentspanel, old, new), gate)


def test_the_usage_run_without_providers_is_gated_in_cli(panel, monkeypatch):
    """cli calls publish only for --providers runs (the RefreshGate shape)."""
    calls = []
    monkeypatch.setattr(agentspanel, "publish", lambda payload, **kwargs: calls.append(payload))
    monkeypatch.setattr(cli, "agentspanel", agentspanel)
    for argv in (["--json"], ["--catalog"], ["--agents-panel", "clear"]):
        cli.main(argv)
    assert calls == []
    cli.main(["--json", "--providers=claude"])
    assert len(calls) == 1
    panel.capsys.readouterr()


# --- the records folder ---------------------------------------------------------------------------------------


def _foreign(monkeypatch, path):
    """Report ``path`` as another user's (no chown in tests)."""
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


def link_usage(panel):
    elsewhere = panel.tmp / "elsewhere-usage"
    elsewhere.mkdir()
    panel.usage.rename(panel.tmp / "moved-usage")
    panel.usage.symlink_to(elsewhere)
    return elsewhere


def link_omarchy(panel):
    real = panel.tmp / "elsewhere-omarchy"
    (panel.state / "omarchy").rename(real)
    (panel.state / "omarchy").symlink_to(real)
    return real / "agents" / "usage"


FOLDERS = {
    "a linked usage folder": link_usage,
    "a linked omarchy folder": link_omarchy,
    "a group-writable usage folder": lambda panel: panel.usage.chmod(0o775),
    "an other-writable usage folder": lambda panel: panel.usage.chmod(0o757),
    "a group-writable state folder": lambda panel: panel.state.chmod(0o775),
    "a foreign usage folder": lambda panel: _foreign(panel.monkeypatch, panel.usage),
}


def folder_problems(panel, module, name):
    target = FOLDERS[name](panel) or panel.usage
    before = panel.files(panel.tmp)
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude")
    panel.usage_run(module=module)
    after = panel.files(panel.tmp)
    problems = [] if after == before else [f"{name}: files changed"]
    if any(path.name.startswith("hearthwire-") for path in target.iterdir()):
        problems.append(f"{name}: a record was written")
    return problems


@pytest.mark.parametrize("name", sorted(FOLDERS))
def test_an_unsafe_records_folder_is_refused(panel, name):
    assert folder_problems(panel, agentspanel, name) == []


def test_proof_the_folder_checks_catch(panel):
    copy_ = mutant(agentspanel,
                   '    return _open_folder(str(Path.home()), (".local", "state", *RECORDS_DIRS), opened)',
                   '    opened.append(fd := os.open(os.path.join(str(Path.home()), ".local", "state", *RECORDS_DIRS), '
                   'os.O_RDONLY | os.O_DIRECTORY))\n    return fd')
    assert folder_problems(panel, copy_, "a linked usage folder")


def test_a_missing_records_folder_is_never_made(panel):
    for path in sorted(panel.usage.iterdir()):
        path.unlink()
    panel.usage.rmdir()
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude")
    panel.usage_run()
    assert not panel.usage.exists()


def linked_record_problems(panel, module):
    """A link where our record goes is replaced, never followed."""
    target = panel.tmp / "target.json"
    target.write_bytes(b"keep")
    (panel.usage / "hearthwire-claude.json").symlink_to(target)
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude")
    panel.usage_run(module=module)
    problems = [] if target.read_bytes() == b"keep" else ["the link was followed"]
    record = panel.usage / "hearthwire-claude.json"
    if record.is_symlink() or mode(record) != 0o600:
        problems.append("the record is not our own 0600 file")
    return problems


def test_a_linked_record_is_replaced_not_followed(panel):
    assert linked_record_problems(panel, agentspanel) == []


def test_proof_the_no_follow_write_catches(panel):
    copy_ = mutant(agentspanel, '    temporary = f".{name}.{os.urandom(8).hex()}.tmp"\n    _write_new(folder, temporary, data)\n',
                   '    with open(f"/proc/self/fd/{folder}/{name}", "wb") as handle:\n        handle.write(data)\n'
                   '    return\n    temporary = ""\n')
    assert linked_record_problems(panel, copy_)


def test_xdg_state_home_is_used_only_when_absolute(panel, monkeypatch):
    xdg = panel.tmp / "xdg-state"
    (xdg / "omarchy" / "agents" / "usage").mkdir(parents=True)
    for folder in (xdg, xdg / "omarchy", xdg / "omarchy" / "agents", xdg / "omarchy" / "agents" / "usage"):
        folder.chmod(0o755)
    monkeypatch.setenv("XDG_STATE_HOME", str(xdg))
    monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude")
    panel.usage_run()
    assert (xdg / "omarchy" / "agents" / "usage" / "hearthwire-claude.json").is_file()
    assert panel.records() == {}
    monkeypatch.setenv("XDG_STATE_HOME", "relative")
    panel.usage_run()
    assert sorted(panel.records()) == ["hearthwire-claude.json"]


# --- --agents-panel clear ------------------------------------------------------------------------------------------


def plant(panel):
    for name in ("claude", "codex", "grok"):
        (panel.usage / f"hearthwire-{name}.json").write_text("{}")
    for name in ("hearthwire-notes.json", "codex.json", ".hearthwire-other.json.tmp", "hearthwire-claude.json.bak"):
        (panel.usage / name).write_text("foreign")
    (panel.usage / ".hearthwire-codex.json.0123456789abcdef.tmp").write_text("{")


def clear_problems(panel, module):
    problems = []
    plant(panel)
    reply = panel.run("--agents-panel", "clear", "--keep-providers=claude,grok", module=module)
    if reply != {"ok": True, "removed": 1} or sorted(panel.records()) != ["hearthwire-claude.json",
                                                                           "hearthwire-grok.json"]:
        problems.append(f"keep claude,grok: {reply} {sorted(panel.records())}")
    if (panel.usage / ".hearthwire-codex.json.0123456789abcdef.tmp").exists():
        problems.append("our temporary stayed")
    reply = panel.run("--agents-panel", "clear", module=module)
    if reply != {"ok": True, "removed": 2} or panel.records():
        problems.append(f"clear: {reply}")
    reply = panel.run("--agents-panel", "clear", "--keep-providers=none", module=module)
    if reply != {"ok": True, "removed": 0}:
        problems.append(f"none: {reply}")
    for name in ("hearthwire-notes.json", "codex.json", ".hearthwire-other.json.tmp", "hearthwire-claude.json.bak"):
        if not (panel.usage / name).exists() or (panel.usage / name).read_text() != "foreign":
            problems.append(f"{name} changed")
    if panel.omarchy_record.read_bytes() != OMARCHY_RECORD:
        problems.append("Omarchy's record changed")
    return problems


def test_clear_removes_ours_but_the_kept_ones(panel):
    assert clear_problems(panel, agentspanel) == []


CLEAR_MUTATIONS = {
    "keep ignored": ("        if provider_id in kept:\n            continue\n", ""),
    "foreign names removed": LISTING_MUTATIONS["foreign names removed"],
    "temporaries kept": ("            if _RECORD_TEMPORARY.fullmatch(name):\n", "            if False:\n"),
}


@pytest.mark.parametrize("name", sorted(CLEAR_MUTATIONS))
def test_proof_the_clear_rules_catch(panel, name):
    assert clear_problems(panel, mutant(agentspanel, *CLEAR_MUTATIONS[name]))


def test_clear_works_in_both_modes_and_without_a_folder(panel, monkeypatch):
    plant(panel)
    monkeypatch.delenv("HEARTHWIRE_FRONTEND")
    assert panel.run("--agents-panel", "clear") == {"ok": True, "removed": 3}
    for path in sorted(panel.usage.iterdir()):
        path.unlink()
    panel.usage.rmdir()
    monkeypatch.setenv("HEARTHWIRE_FRONTEND", "app")
    assert panel.run("--agents-panel", "clear") == {"ok": True, "removed": 0}
    assert not panel.usage.exists()


def test_clear_refuses_an_unsafe_folder(panel):
    elsewhere = link_usage(panel)
    (elsewhere / "hearthwire-claude.json").write_text("{}")
    assert panel.run("--agents-panel", "clear") == {"ok": False, "error": "unsafe-file"}
    assert (elsewhere / "hearthwire-claude.json").exists()


@pytest.mark.parametrize("argv", [
    ["--keep-providers=claude"], ["--agents-panel", "clear", "--keep-providers=claude,claude"],
    ["--agents-panel", "clear", "--keep-providers="], ["--agents-panel", "clear", "--keep-providers=Claude"],
    ["--agents-panel", "clear", "--keep-providers=none,claude"], ["--agents-panel", "list"],
    ["--agents-panel", "clear", "--json"], ["--agents-panel", "clear", "--providers=claude"],
    ["--agents-panel", "clear", "--omarchy-setup", "status"], ["--agents-panel", "clear", "--agents-panel", "clear"],
    ["--agents-panel", "clear", "--keep", "1"], ["--agents-panel", "clear", "--keep-provider=claude"],
    ["--agents-panel", "clear", "--keep-providers=claude", "--keep-providers=codex"],
])
def test_bad_clear_arguments_exit_2_and_remove_nothing(panel, argv):
    plant(panel)
    before = panel.files()
    with pytest.raises(SystemExit) as raised:
        cli.main(argv)
    assert raised.value.code == 2
    assert panel.capsys.readouterr().out == ""
    assert panel.files() == before


# --- review A2 follow-ups: F1 (one odd value), F2 (flush first), F4 (folder proofs, the record cap, unset) -------


def overflow_problems(panel, module):
    """A time that overflows on its way to UTC and a number too large for a float: those values drop,
    every listed provider still gets its record, and the stale one still goes."""
    claude, codex, cursor = (copy.deepcopy(provider) for provider in SNAPSHOT["providers"][:3])
    claude["windows"] = [{"caption": "Session", "used_percent": 5, "resets_at": "9999-12-31T23:00:00-05:00"}]
    codex["windows"] = [{"caption": "Weekly", "used_percent": 10**400, "resets_at": None}]
    codex["last_updated"] = "9999-12-31T23:00:00-05:00"
    panel.snapshot["providers"] = [claude, codex, cursor]
    (panel.usage / "hearthwire-devin.json").write_text("{}")
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude,codex,cursor")
    panel.monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    code, _, err = panel.usage_run(module=module)
    found = panel.records()
    problems = [] if (code, err) == (0, "") else [f"run {code} {err!r}"]
    if sorted(found) != ["hearthwire-claude.json", "hearthwire-codex.json", "hearthwire-cursor.json"]:
        return problems + [f"records {sorted(found)}"]
    if found["hearthwire-claude.json"]["limits"] != [{"label": "Session", "percent": 0.05, "resetsAt": ""}]:
        problems.append(f"claude {found['hearthwire-claude.json']['limits']}")
    if found["hearthwire-codex.json"]["limits"] != [] or found["hearthwire-codex.json"]["limitsFetchedAt"] != 0:
        problems.append("codex")
    bar_file = panel.state / "hearthwire" / "bar" / "usage.json"
    if not bar_file.exists() or json.loads(bar_file.read_bytes())["text"] != "5%":
        problems.append("bar")
    return problems


def test_one_odd_value_never_blocks_the_others(panel):
    assert overflow_problems(panel, agentspanel) == []


OVERFLOW_MUTATIONS = {
    "time overflow not caught": ("    except (ValueError, OverflowError):  # Review A2 F1", "    except ValueError:  # Review A2 F1"),
    "number overflow not caught": ("    except OverflowError:  # Review A2 F1", "    except ZeroDivisionError:  # Review A2 F1"),
}


@pytest.mark.parametrize("name", sorted(OVERFLOW_MUTATIONS))
def test_proof_the_overflow_rules_catch(panel, name):
    assert overflow_problems(panel, mutant(agentspanel, *OVERFLOW_MUTATIONS[name]))


def test_the_reply_is_flushed_before_the_files_are_written(panel, monkeypatch):
    import sys

    events = []
    monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude")
    monkeypatch.setattr(sys.stdout, "flush", lambda: events.append("flush"))
    monkeypatch.setattr(agentspanel, "write_records", lambda *args, **kwargs: events.append("records"))
    monkeypatch.setattr(cli, "agentspanel", agentspanel)
    cli.main(["--json", PROVIDERS])
    assert events[:2] == ["flush", "records"]
    panel.capsys.readouterr()


def cap_record_problems(panel, module):
    """A record over the cap is not written and its old file goes (the cap forced low through the constant)."""
    module.MAX_RECORD_BYTES = len(json.dumps(expected("cursor"), separators=(",", ":")).encode())
    (panel.usage / "hearthwire-claude.json").write_text('{"old": true}')
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude,cursor")
    panel.usage_run(module=module)
    found = panel.records()
    return [] if sorted(found) == ["hearthwire-cursor.json"] else [f"records {sorted(found)}"]


def test_a_record_over_the_cap_is_skipped(panel, monkeypatch):
    monkeypatch.setattr(agentspanel, "MAX_RECORD_BYTES", agentspanel.MAX_RECORD_BYTES)
    assert agentspanel.MAX_RECORD_BYTES == 16 * 1024
    assert cap_record_problems(panel, agentspanel) == []


def test_proof_the_record_cap_catches(panel):
    copy_ = mutant(agentspanel, "                if len(data) > MAX_RECORD_BYTES:\n                    continue\n", "")
    assert cap_record_problems(panel, copy_)


def _lax_open_child_dir(parent, name, *, create, mode=0o700):
    """webdata.open_child_dir without its owner check: omarchysetup._private_folder's own check must bite."""
    try:
        return os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent)
    except FileNotFoundError:
        return None


def test_the_folder_checks_bite_on_their_own(panel):
    from hearthwire.core import omarchysetup

    panel.monkeypatch.setattr(omarchysetup, "open_child_dir", _lax_open_child_dir)
    assert folder_problems(panel, agentspanel, "a foreign usage folder") == []


@pytest.mark.parametrize("name,old,new", [
    ("a group-writable usage folder", "    if info.st_uid != os.getuid() or info.st_mode & _FOREIGN_WRITE:\n",
     "    if info.st_uid != os.getuid():\n"),
    ("an other-writable usage folder", "    if info.st_uid != os.getuid() or info.st_mode & _FOREIGN_WRITE:\n",
     "    if info.st_uid != os.getuid():\n"),
    ("a foreign usage folder", "    if info.st_uid != os.getuid() or info.st_mode & _FOREIGN_WRITE:\n",
     "    if info.st_mode & _FOREIGN_WRITE:\n"),
])
def test_proof_the_private_folder_checks_catch(panel, name, old, new):
    from hearthwire.core import omarchysetup

    copy_ = mutant(omarchysetup, old, new)
    panel.monkeypatch.setattr(copy_, "open_child_dir", _lax_open_child_dir)
    panel.monkeypatch.setattr(agentspanel, "_open_folder", copy_._open_folder)
    assert folder_problems(panel, agentspanel, name)


def test_app_mode_without_either_variable_writes_nothing(panel):
    before = panel.files(panel.tmp)
    panel.usage_run()
    assert panel.files(panel.tmp) == before
    assert not (panel.state / "hearthwire").exists()


# --- retention (manager decision after review-b2 N1): P = panel list, R = --providers, S = snapshot -----------------


def retention_problems(panel, module):
    """P = claude,codex,grok; R = claude,codex,cursor; S = claude only (codex is not installed this run).
    P∩R∩S (claude) is written; devin (not in P) and codex (P∩R−S) go; grok (P−R) is left as it is."""
    for provider in ("claude", "codex", "grok", "devin"):
        (panel.usage / f"hearthwire-{provider}.json").write_text('{"old": true}')
    panel.snapshot["providers"] = [copy.deepcopy(SNAPSHOT["providers"][0])]
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude,codex,grok")
    panel.usage_run("--json", "--providers=claude,codex,cursor", module=module)
    found = panel.records()
    problems = []
    if sorted(found) != ["hearthwire-claude.json", "hearthwire-grok.json"]:
        problems.append(f"records {sorted(found)}")
    if found.get("hearthwire-claude.json") != expected("claude"):
        problems.append("claude not written")
    if found.get("hearthwire-grok.json") != {"old": True}:
        problems.append("grok (P-R) touched")
    return problems


def test_records_of_providers_outside_this_run_are_kept(panel):
    assert retention_problems(panel, agentspanel) == []


def test_a_subset_run_keeps_the_other_runs_records(panel):
    """Two runs with different --providers: each keeps the other's records."""
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude,devin")
    panel.usage_run("--json", "--providers=claude")
    panel.usage_run("--json", "--providers=devin")
    assert sorted(panel.records()) == ["hearthwire-claude.json", "hearthwire-devin.json"]
    panel.usage_run("--json", "--providers=claude")
    assert panel.records()["hearthwire-devin.json"] == expected("devin")


RETENTION_MUTATIONS = {
    "P-R deleted": ("        _remove_records(folder, [*written, *untouched], temporaries=False)",
                    "        _remove_records(folder, written, temporaries=False)"),
    "P-S kept": ("        untouched = [provider_id for provider_id in wanted if provider_id not in run]",
                 "        untouched = list(wanted)"),
    "R ignored on write": ('                  if provider["provider_id"] in wanted and provider["provider_id"] in run]',
                           '                  if provider["provider_id"] in wanted]'),
}


@pytest.mark.parametrize("name", sorted(RETENTION_MUTATIONS))
def test_proof_the_retention_rules_catch(panel, name):
    if name == "R ignored on write":
        # The snapshot holds a provider outside R (cursor): it must not get a record.
        panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "cursor")
        panel.usage_run("--json", "--providers=claude", module=mutant(agentspanel, *RETENTION_MUTATIONS[name]))
        assert panel.records() != {}
        return
    assert retention_problems(panel, mutant(agentspanel, *RETENTION_MUTATIONS[name]))


def test_a_provider_outside_this_run_is_never_written(panel):
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "cursor")
    panel.usage_run("--json", "--providers=claude")  # The fixture snapshot still holds cursor.
    assert panel.records() == {}


@pytest.mark.parametrize("plan, tier", [
    ("Max 20x", "Max"), ("Max", "Max"), ("Pro 5x", "Pro"), ("Pro 20x", "Pro"), ("Pro", "Pro"),
    ("  pro   ", "Pro"), ("Individual Pro", "Pro"), ("Free", "Free"), ("Plus", "Plus"), ("Go", "Go"),
    ("Team", "Team"), ("Teams", "Team"), ("Business", "Business"), ("Enterprise", "Enterprise"),
    ("Edu", "Edu"), ("Ultra", "Ultra"), ("SuperGrok", "SuperGrok"),
    ("Acme Corp", "Other"), ("Team Acme Corp", "Other"), ("Pro & Co", "Other"), ("x" * 200, "Other"),
    ("", ""), ("   ", ""), (None, ""), (7, ""),
])
def test_tier_label_is_a_fixed_tier_or_other(plan, tier):
    provider = {"provider_id": "claude", "display_name": "Claude Code", "status": "ok", "plan": plan}
    assert agentspanel.record(provider, NOW)["tierLabel"] == tier



# --- task 030 item 7: what Omarchy 4.6.1 does with a record (lab VM, vm-omarchy-panel.md) -------------------


def _one_record(panel, provider):
    panel.snapshot = {**panel.snapshot, "providers": [provider]}
    panel.monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", provider["provider_id"])
    panel.run("--json", f"--providers={provider['provider_id']}")
    return panel.records()[f"hearthwire-{provider['provider_id']}.json"]


def _ok(provider_id="claude", minutes_old=1, captions=("Session · 5h", "Weekly · 7d")):
    fetched = NOW - timedelta(minutes=minutes_old)
    return {
        "provider_id": provider_id, "display_name": "Claude Code", "plan": "max", "status": "ok",
        "failure_kind": None, "error_message": None, "retry_at": None, "last_updated": fetched.isoformat(),
        "windows": [{"caption": caption, "kind": "k", "used_percent": 10.0, "resets_at": None}
                    for caption in captions],
    }


def test_real_window_captions_read_as_session_and_weekly_in_omarchy(panel):
    # Omarchy's windowTitle() calls a label with "session" or an "N-hour" span Session, and one with
    # "week" or "7-day" Weekly; "Session · 5h" used to fail the charset and became "Limit".
    record = _one_record(panel, _ok())
    assert [limit["label"] for limit in record["limits"]] == ["Session (5-hour)", "Weekly (7-day)"]


def test_other_captions_keep_their_plain_text_or_fall_back(panel):
    record = _one_record(panel, _ok(captions=("Sonnet", "Spark · 12x", "Fable · 5h <b>")))
    assert [limit["label"] for limit in record["limits"]] == ["Sonnet", "Limit", "Limit"]


@pytest.mark.parametrize("kind", ["transient", "rate_limited", "invalid_response", "storage", "authentication"])
def test_retry_is_never_advised(panel, kind):
    # retryAdvised true made Omarchy start its update script every 30 s for our id, which has no collector.
    provider = {**_ok(), "status": "rate_limited" if kind == "rate_limited" else "error",
                "failure_kind": kind, "windows": [], "last_updated": None}
    assert _one_record(panel, provider)["retryAdvised"] is False


def test_a_current_reading_has_no_help_text_and_is_not_stale(panel):
    record = _one_record(panel, _ok(minutes_old=20))
    assert record["limitsStale"] is False
    assert record["authHelpText"] == ""


def test_an_old_reading_is_marked_stale_with_its_own_help_text(panel):
    # Omarchy shows its "not current" mark only with a non-empty authHelpText, and uses it as hover text.
    record = _one_record(panel, _ok(minutes_old=21))
    assert record["limitsStale"] is True
    assert record["authHelpText"] == STALE
    assert record["ready"] is True


def test_a_sign_in_problem_keeps_the_sign_in_help(panel):
    provider = {**_ok(), "status": "unauthenticated", "failure_kind": "authentication", "windows": [],
                "last_updated": None}
    record = _one_record(panel, provider)
    assert record["authHelpText"] == AUTH
    assert record["limitsStale"] is False


def test_a_paced_claude_reading_is_never_called_stale():
    # Claude is read at most every 15 minutes on purpose (task 030 item 2); such a reading is current.
    from hearthwire.providers.claude import READ_INTERVAL

    assert agentspanel.STALE_AFTER > READ_INTERVAL
