"""Task 015 A5a: the Omarchy bar file ``<state>/hearthwire/bar/usage.json`` after the app's usage run.

Same harness as test_agents_panel.py (cli.main, tmp HOME, the sanitized
snapshot fixture, a fixed clock). Expected contents are written out by hand
from the plan's "Bar file" section.
"""

import json
import os

import pytest

from hearthwire.core import agentspanel
from test_agents_panel import Panel, SNAPSHOT, mode
from test_frontend import mutant

# Hand-worked from tests/fixtures/omarchy_usage_snapshot.json: Weekly 88.5 -> 89, Codex 130 -> 100 (its
# caption has markup: "limit"), Copilot's name has markup (its id), Devin -5 -> 0 and 59.5 -> 60 (newline: "limit").
FIXTURE_BAR = {
    "format": "hearthwire-bar", "version": 1, "updatedAt": "2026-11-30T12:34:56Z", "text": "100%",
    "tooltip": "Claude Code: Session (5-hour) 42%, Weekly (7-day) 89%\nCodex: limit 100%\nCursor: Waiting for auth\n"
               "copilot: Sign-in expired\nDevin: Daily 0%, limit 60%",
    "class": "critical",
}


@pytest.fixture
def panel(tmp_path, monkeypatch, capsys):
    result = Panel(tmp_path, monkeypatch, capsys)
    result.bar = result.state / "hearthwire" / "bar" / "usage.json"
    return result


def bar(panel):
    return json.loads(panel.bar.read_bytes())


def one(caption="Weekly", used=50.0, **provider):
    return {"provider_id": "claude", "display_name": "Claude Code", "status": "ok", "failure_kind": None,
            "windows": [{"caption": caption, "used_percent": used, "resets_at": None}], **provider}


def test_the_bar_file_from_the_fixture(panel, monkeypatch):
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    panel.usage_run()
    assert bar(panel) == FIXTURE_BAR
    assert mode(panel.bar) == 0o600
    assert mode(panel.bar.parent) == 0o700 and mode(panel.bar.parent.parent) == 0o700
    data = panel.bar.read_bytes()
    for word in (b"SENTINEL", b"@", b"<", b"&", b"Forged", b"Max", b"12.5"):
        assert word not in data
    assert panel.records() == {}  # The bar is not tied to the Agents-panel switches.


@pytest.mark.parametrize("used,text,band", [(84.4, "84%", "warn"), (84.5, "85%", "critical"), (59.4, "59%", "normal"),
                                            (59.5, "60%", "warn"), (0, "0%", "normal"), (100, "100%", "critical"),
                                            (250, "100%", "critical"), (-3, "0%", "normal")])
def test_the_bands(panel, monkeypatch, used, text, band):
    panel.snapshot["providers"] = [one(used=used)]
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    panel.usage_run()
    assert (bar(panel)["text"], bar(panel)["class"]) == (text, band)
    assert bar(panel)["tooltip"] == f"Claude Code: Weekly {text}"


@pytest.mark.parametrize("providers,tooltip", [
    ([], "Hearthwire: no usage yet"),
    ([one(windows=[])], "Claude Code: no usage yet"),
    ([one(windows=[], status="error", failure_kind="invalid_response")], "Claude Code: Usage limits unavailable"),
    ([one(windows=[{"caption": "Weekly", "used_percent": "50", "resets_at": None}])], "Claude Code: no usage yet"),
])
def test_no_data(panel, monkeypatch, providers, tooltip):
    panel.snapshot["providers"] = providers
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    panel.usage_run()
    assert bar(panel) == {"format": "hearthwire-bar", "version": 1, "updatedAt": "2026-11-30T12:34:56Z", "text": "",
                          "tooltip": tooltip, "class": "none"}


BAD = ["<i>x</i>", "a&b", 'say "hi"', "it's", "back\\slash", "tab\there", "line\nbreak", "bell\x07", "café",
       "x" * 65, "", None, 5]


def charset_problems(panel, module):
    problems = []
    panel.monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    for value in BAD:
        for field in ("caption", "display_name"):
            provider = one(caption=value) if field == "caption" else one(display_name=value)
            panel.snapshot["providers"] = [provider]
            panel.bar.unlink(missing_ok=True)
            panel.usage_run(module=module)
            want = "Claude Code: limit 50%" if field == "caption" else "claude: Weekly 50%"
            found = bar(panel)["tooltip"] if panel.bar.exists() else None
            if found != want:
                problems.append(f"{field} {value!r}: {found!r}")
    return problems


def test_strings_outside_the_charset_are_replaced(panel):
    assert charset_problems(panel, agentspanel) == []


BAR_MUTATIONS = {
    "labels unchecked": ("parts.append(f\"{_plain(_label(window.get('caption')), RECORD_CHARSET, 'limit')} {whole}%\")",
                         "parts.append(f\"{window.get('caption')} {whole}%\")"),
    "names unchecked": ('        name = _plain(provider.get("display_name"), RECORD_CHARSET, str(provider["provider_id"]))',
                        '        name = str(provider.get("display_name"))'),
    "newlines in parts": ('        name = _plain(provider.get("display_name"), RECORD_CHARSET, str(provider["provider_id"]))',
                          '        name = _plain(provider.get("display_name"), BAR_CHARSET, str(provider["provider_id"]))'),
}


@pytest.mark.parametrize("name", sorted(BAR_MUTATIONS))
def test_proof_the_charset_rules_catch(panel, name):
    assert charset_problems(panel, mutant(agentspanel, *BAR_MUTATIONS[name]))


def cap_problems(panel, module):
    """Seven providers with 16 long windows each: the file stays within 4 KiB (tooltip lines dropped from the end)."""
    caption = "W" * 64
    panel.snapshot["providers"] = [
        {**one(), "provider_id": provider, "display_name": "N" * 64,
         "windows": [{"caption": caption, "used_percent": 10.0 * index, "resets_at": None} for index in range(16)]}
        for provider in ("claude", "codex", "cursor", "antigravity", "copilot", "devin", "grok")]
    panel.monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    panel.usage_run(module=module)
    if not panel.bar.exists():
        return ["no file"]
    data = panel.bar.read_bytes()
    content = json.loads(data)
    problems = [] if len(data) <= 4096 else [f"{len(data)} bytes"]
    if content["text"] != "100%" or not content["tooltip"].startswith("N" * 64 + ": "):
        problems.append(f"content {content['text']} {content['tooltip'][:80]!r}")
    return problems


def test_the_bar_file_stays_within_4_kib(panel):
    assert cap_problems(panel, agentspanel) == []


def test_proof_the_cap_catches(panel):
    copy = mutant(agentspanel, "MAX_BAR_BYTES = 4 * 1024\n", "MAX_BAR_BYTES = 64 * 1024\n")
    assert cap_problems(panel, copy)


@pytest.mark.parametrize("name,value", [("plasma mode", "1"), ("value true", "true"), ("value 0", "0"),
                                        ("value empty", ""), ("value 1 space", "1 "), ("no --providers", "1")])
def test_the_bar_file_needs_app_mode_the_exact_value_and_the_usage_run(panel, monkeypatch, name, value):
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", value)
    if name == "plasma mode":
        monkeypatch.delenv("HEARTHWIRE_FRONTEND")
    panel.usage_run(*(("--json",) if name == "no --providers" else ()))
    assert not (panel.state / "hearthwire").exists()


def test_the_bar_file_with_the_panel_off(panel, monkeypatch):
    monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "none")
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    panel.usage_run()
    assert bar(panel) == FIXTURE_BAR


def test_an_open_state_folder_is_made_private(panel, monkeypatch):
    (panel.state / "hearthwire" / "bar").mkdir(parents=True)
    (panel.state / "hearthwire").chmod(0o755)
    (panel.state / "hearthwire" / "bar").chmod(0o777)
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    panel.usage_run()
    assert mode(panel.state / "hearthwire") == 0o700 and mode(panel.bar.parent) == 0o700
    assert bar(panel) == FIXTURE_BAR


@pytest.mark.parametrize("linked", ["hearthwire", "bar", "usage.json"])
def test_a_link_on_the_way_is_never_followed(panel, monkeypatch, linked):
    elsewhere = panel.tmp / "elsewhere"
    elsewhere.mkdir()
    folder = panel.state / "hearthwire"
    if linked == "hearthwire":
        folder.symlink_to(elsewhere)
    else:
        folder.mkdir(mode=0o700)
        if linked == "bar":
            (folder / "bar").symlink_to(elsewhere)
        else:
            (folder / "bar").mkdir(mode=0o700)
            (folder / "bar" / "usage.json").symlink_to(elsewhere / "target.json")
            (elsewhere / "target.json").write_text("keep")
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    plain = panel.usage_run()
    assert plain[0] == 0 and plain[2] == ""
    assert sorted(os.listdir(elsewhere)) == ([] if linked != "usage.json" else ["target.json"])
    if linked == "usage.json":
        assert (elsewhere / "target.json").read_text() == "keep"
        assert bar(panel) == FIXTURE_BAR and not panel.bar.is_symlink()


def test_a_bar_temporary_left_behind_is_cleared(panel, monkeypatch):
    folder = panel.state / "hearthwire" / "bar"
    folder.mkdir(parents=True, mode=0o700)
    (folder / ".usage.json.0123456789abcdef.tmp").write_text("{")
    (folder / "notes.txt").write_text("mine")
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    panel.usage_run()
    assert sorted(os.listdir(folder)) == ["notes.txt", "usage.json"]


def test_the_fixture_snapshot_is_unchanged_by_the_run(panel, monkeypatch):
    monkeypatch.setenv("HEARTHWIRE_OMARCHY_BAR", "1")
    monkeypatch.setenv("HEARTHWIRE_AGENTS_PANEL", "claude,codex,cursor,copilot,devin")
    code, out, err = panel.usage_run()
    assert (code, err) == (0, "") and json.loads(out) == SNAPSHOT
