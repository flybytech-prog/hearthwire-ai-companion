"""Task 015 A4 (ledger row 49): the prompt library's text box in app mode is hearthwire-askpass.

App mode (``HEARTHWIRE_FRONTEND=app``) runs ``hearthwire-askpass --title
Hearthwire --textinputbox LABEL`` at its one fixed path (``frontend.ASKPASS_PATH``),
and only while ``frontend.askpass_path()`` trusts it (root's file in root's
folders); otherwise add and replace are ``missing-tool``. kdialog is never
looked up in app mode, an askpass on PATH is never used, and Plasma mode never
runs the askpass. Cancel (exit 1), the one-newline strip, the limits and the
``O_EXCL`` pending file are the kdialog flow's (tests/test_promptstore.py).

The askpass stub is test_promptstore's kdialog stub logging to its own file;
it lives outside PATH and passes the real root-owner check through a fake
lstat (test_vault_app_mode.root_owned).
"""

import json
import os
import re
import subprocess
import sys
import types

import pytest

from hearthwire.core import frontend, promptstore
from hearthwire.core.webdata import HelperError
from test_frontend import mutant
from test_promptstore import KDIALOG, Library, prompts
from test_vault_app_mode import REAL_ASKPASS_PATH, root_owned


class Askpass:
    """A hearthwire-askpass stub at a fake fixed path, next to the Library's kdialog stub on PATH."""

    def __init__(self, lib, monkeypatch):
        self.lib = lib
        self.monkeypatch = monkeypatch
        folder = lib.tmp / "usr" / "lib" / "hearthwire-hyprland"
        folder.mkdir(parents=True)
        self.path = folder / "hearthwire-askpass"
        script = KDIALOG.replace("PYTHON", sys.executable, 1)
        self.path.write_text(script.replace('env["STUB_LOG"]', 'env["STUB_ASKPASS_LOG"]'))
        self.path.chmod(0o755)
        self.log = lib.tmp / "askpass.log"
        self.log.write_text("")
        monkeypatch.setenv("STUB_ASKPASS_LOG", str(self.log))
        monkeypatch.setattr(frontend, "ASKPASS_PATH", str(self.path))
        self.trust(True)
        monkeypatch.setenv("HEARTHWIRE_FRONTEND", "app")

    def trust(self, trusted):
        lstat = root_owned(self.path) if trusted else None
        self.monkeypatch.setattr(frontend, "askpass_path", lambda lstat_=None: REAL_ASKPASS_PATH(lstat))

    def dialogs(self):
        return [json.loads(line) for line in self.log.read_text().splitlines() if line]


@pytest.fixture
def lib(tmp_path, monkeypatch, _private_runtime_dir):
    return Library(tmp_path, monkeypatch, _private_runtime_dir)


@pytest.fixture
def askpass(lib, monkeypatch):
    lib.mount()
    return Askpass(lib, monkeypatch)


def kdialog_looked_up(monkeypatch):
    seen = []
    real = promptstore.shutil.which
    monkeypatch.setattr(promptstore.shutil, "which", lambda name, *a, **k: seen.append(name) or real(name, *a, **k))
    return seen


def add(capsys, lib, text, kind="prompt"):
    lib.answer(text)
    return prompts(capsys, "add", "--kind", kind)


# --- the text box ------------------------------------------------------------------------------------


def test_app_add_runs_only_the_fixed_askpass_with_fixed_words(askpass, capsys, monkeypatch):
    seen = kdialog_looked_up(monkeypatch)
    lib = askpass.lib
    assert add(capsys, lib, "Summarise this:\nplease\n") == {"ok": True, "id": 1}
    (dialog,) = askpass.dialogs()
    assert dialog["argv"] == ["--title", "Hearthwire", "--textinputbox",
                              "Type or paste the prompt to save in the Hearthwire library."]
    assert dialog["fds"][0] == "/dev/null" and dialog["fds"][2] == "/dev/null"
    assert re.fullmatch(re.escape(str(lib.folder)) + r"/pending-[0-9]+-[0-9a-f]{16}\.tmp", dialog["fds"][1])
    assert dialog["lock_free"] is True
    assert lib.dialogs() == [] and "kdialog" not in seen
    assert sorted(os.listdir(lib.folder)) == ["prompt-1.txt"]
    assert prompts(capsys, "list")["items"] == [{"id": 1, "kind": "prompt", "text": "Summarise this:\nplease"}]


def test_app_persona_and_replace_use_the_askpass(askpass, capsys):
    lib = askpass.lib
    assert add(capsys, lib, "You are terse.\n", "persona") == {"ok": True, "id": 1}
    lib.answer("You are kind.\n")
    assert prompts(capsys, "replace", "--id", "1") == {"ok": True, "id": 1}
    labels = [dialog["argv"][-1] for dialog in askpass.dialogs()]
    assert labels == ["Type or paste the personality (system prompt) to save in the Hearthwire library."] * 2
    assert prompts(capsys, "list")["items"] == [{"id": 1, "kind": "persona", "text": "You are kind."}]
    assert lib.dialogs() == []


@pytest.mark.parametrize(("code", "error"), [(1, "cancelled"), (2, "os-error"), (3, "os-error")])
def test_app_cancel_and_errors_save_nothing(askpass, capsys, code, error):
    lib = askpass.lib
    lib.answer("typed", code=code)
    assert prompts(capsys, "add", "--kind", "prompt") == {"ok": False, "error": error}
    assert len(askpass.dialogs()) == 1
    assert os.listdir(lib.folder) == []


@pytest.mark.parametrize(("kind", "text", "reply"), [
    ("prompt", "x" * 32000 + "\n", {"ok": True, "id": 1}),
    ("prompt", "x" * 32001 + "\n", {"ok": False, "error": "too-long"}),
    ("persona", "x" * 8000, {"ok": True, "id": 1}),
    ("persona", "x" * 8001, {"ok": False, "error": "too-long"}),
    ("prompt", "\n", {"ok": False, "error": "cancelled"}),
    ("prompt", b"\xff\xfe", {"ok": False, "error": "not-text"}),
])
def test_app_answers_keep_the_library_limits(askpass, capsys, kind, text, reply):
    assert add(capsys, askpass.lib, text, kind) == reply
    assert os.listdir(askpass.lib.folder) == (["%s-1.txt" % kind] if reply["ok"] else [])


# --- which program may run -------------------------------------------------------------------------------


def no_text_box_problems(module, askpass, monkeypatch):
    """App mode with an untrusted fixed askpass and another askpass on PATH: missing-tool, nothing runs."""
    lib = askpass.lib
    on_path = lib.bin / "hearthwire-askpass"
    on_path.write_text(askpass.path.read_text())
    on_path.chmod(0o755)
    askpass.trust(False)  # The real check: the stub is the test user's, not root's.
    seen = kdialog_looked_up(monkeypatch)
    lib.answer("typed")
    problems = []
    for operation, options in (("add", {"kind": "prompt"}), ("add", {"kind": "persona"})):
        result = module.run(operation, **options)
        if result != {"ok": False, "error": "missing-tool"}:
            problems.append(f"{operation}: {result}")
    if askpass.dialogs():
        problems.append("an untrusted or PATH askpass ran")
    if lib.dialogs() or "kdialog" in seen:
        problems.append("kdialog was used in app mode")
    if lib.folder.exists() and os.listdir(lib.folder):
        problems.append("the library changed")
    return problems


def test_an_untrusted_or_path_askpass_never_runs(askpass, monkeypatch):
    assert no_text_box_problems(promptstore, askpass, monkeypatch) == []


ASKPASS_LOOKUP = "        askpass = frontend.askpass_path()\n"
FIXED_PATH_CHECK = "        if argv[0] != frontend.ASKPASS_PATH:\n"
NO_TEXT_BOX_MUTATIONS = {
    # Each layer alone is red at the seam (a wrong reply), and the run is refused before the start.
    "the PATH askpass as fallback": [(ASKPASS_LOOKUP, "        askpass = frontend.askpass_path() or "
                                      "shutil.which(frontend.ASKPASS_NAME)\n")],
    "the trust check skipped": [(ASKPASS_LOOKUP, "        askpass = frontend.ASKPASS_PATH\n")],
    # With the lookup loosened, only the last check stands between the stub and a start.
    "the PATH askpass and any askpass name": [
        (ASKPASS_LOOKUP, "        askpass = frontend.askpass_path() or shutil.which(frontend.ASKPASS_NAME)\n"),
        (FIXED_PATH_CHECK, "        if os.path.basename(argv[0]) != frontend.ASKPASS_NAME:\n")],
}


def mutant_many(module, changes):
    """``test_frontend.mutant`` with several changes at once (each must still be in the source)."""
    source = open(module.__file__, encoding="utf-8").read()
    for old, new in changes:
        assert old in source, f"proof fixture out of date: {old!r}"
        source = source.replace(old, new, 1)
    copy = types.ModuleType(module.__name__ + "_mutant")
    copy.__file__ = module.__file__
    copy.__package__ = module.__package__
    sys.modules[copy.__name__] = copy
    try:
        exec(compile(source, module.__file__, "exec"), copy.__dict__)
    finally:
        del sys.modules[copy.__name__]
    return copy


@pytest.mark.parametrize("name", sorted(NO_TEXT_BOX_MUTATIONS))
def test_proof_the_askpass_rules_catch(askpass, monkeypatch, name):
    assert no_text_box_problems(mutant_many(promptstore, NO_TEXT_BOX_MUTATIONS[name]), askpass, monkeypatch)


def last_check_problems(module, askpass, monkeypatch):
    """Before any start, in app mode: only the fixed askpass path with fixed words; never kdialog."""
    started = []

    def popen(argv, *args, **kwargs):
        started.append(argv[0])
        raise OSError("not started")

    monkeypatch.setattr(subprocess, "Popen", popen)
    label = module.LABELS["prompt"]
    refused = []
    calls = [[program, "--title", "Hearthwire", "--textinputbox", label]
             for program in (str(askpass.lib.kdialog), str(askpass.lib.bin / "hearthwire-askpass"),
                             "hearthwire-askpass", str(askpass.path) + "/", "/usr/bin/kdialog")]
    calls += [[str(askpass.path), *extra] for extra in (
        ["--title", "Other", "--textinputbox", label], ["--title", "Hearthwire", "--password", label],
        ["--title", "Hearthwire", "--textinputbox", label, "--x"])]
    for argv in calls:
        try:
            module._run_dialog(argv, subprocess.DEVNULL)
        except HelperError as error:
            refused.append(error.code)
    problems = [f"started {program}" for program in started]
    if refused != ["os-error"] * (len(calls) - len(started)):
        problems.append(f"replies {refused}")
    return problems


def test_the_last_check_refuses_any_other_program_in_app_mode(askpass, monkeypatch):
    assert last_check_problems(promptstore, askpass, monkeypatch) == []


def test_proof_the_last_check_is_tested(askpass, monkeypatch):
    assert last_check_problems(mutant(promptstore, FIXED_PATH_CHECK, "        if False:\n"), askpass, monkeypatch)


def test_plasma_mode_never_runs_the_askpass(askpass, capsys, monkeypatch):
    monkeypatch.delenv("HEARTHWIRE_FRONTEND")
    assert add(capsys, askpass.lib, "plasma text") == {"ok": True, "id": 1}
    assert askpass.dialogs() == [] and len(askpass.lib.dialogs()) == 1


def test_plasma_mode_refuses_the_askpass_at_the_last_check(askpass, monkeypatch):
    monkeypatch.delenv("HEARTHWIRE_FRONTEND")
    monkeypatch.setattr(subprocess, "Popen", lambda *a, **k: pytest.fail("started"))
    with pytest.raises(HelperError):
        promptstore._run_dialog(promptstore.dialog_argv(str(askpass.path), "prompt"), subprocess.DEVNULL)
