"""Task 015 round 3: one deadline per ``--omarchy-setup`` run, so the helper replies inside the app's limits.

Through cli.main with the test_omarchy_setup / test_omarchy_bar_setup harnesses
(tmp HOME, fake hyprctl, menu and Omarchy tools on PATH). Two kinds of check:

- a fake clock (``Clock``, the module's ``time``) jumps past the deadline at an
  exact system call, so "the deadline ran out in the middle of a change" is
  deterministic;
- fake tools that are slow but answer inside their own (scaled down) limits,
  with the deadline scaled down too: the run ends by its deadline plus the
  undo's bound, never at the sum of the tools' limits.
"""

import json
import os
import re
import time
from pathlib import Path

import pytest

from hearthwire import cli
from hearthwire.core import omarchysetup
from test_frontend import mutant
from test_omarchy_bar_setup import DISABLE, ENABLE, Bar, configure
from test_omarchy_setup import BLOCK, DEFAULT_MODULE, STOCK, Setup, add_menu, installed


class Clock:
    """The module's ``time``: real, plus ``jump`` seconds on ``monotonic`` once a jump was asked for."""

    def __init__(self):
        self.jump = 0.0

    def monotonic(self):
        return time.monotonic() + self.jump

    def __getattr__(self, name):
        return getattr(time, name)


def jump_at(setup, module, name, what):
    """A fake clock for ``module`` that jumps 1000 s right after the first ``what`` ("rename", "create",
    "unlink") of ``name``: from then on every deadline has passed."""
    clock = Clock()
    setup.monkeypatch.setattr(module, "time", clock)
    real = {"rename": os.rename, "create": os.open, "unlink": os.unlink}[what]

    def spy(path, *args, **kwargs):
        result = real(path, *args, **kwargs)
        target = args[0] if what == "rename" else path
        creating = what != "create" or args[0] & os.O_CREAT
        if target == name and creating and not clock.jump:
            clock.jump = 1000.0
        return result

    setup.monkeypatch.setattr(os, {"rename": "rename", "create": "open", "unlink": "unlink"}[what], spy)
    return clock


@pytest.fixture
def setup(tmp_path, monkeypatch, capsys):
    return Setup(tmp_path, monkeypatch, capsys)


@pytest.fixture
def bar(tmp_path, monkeypatch, capsys):
    return Bar(tmp_path, monkeypatch, capsys)


# --- an expired deadline in the middle of a change ------------------------------------------------------------


def expired_add_problems(setup, module):
    """The deadline passes right after our block is written (auto-reload off, so our reload is the check's
    first call): the same undo as a stop signal (old bytes back, the undo's own reload), reply os-error."""
    setup.autoreload(False)
    jump_at(setup, module, "hyprland.lua", "rename")
    reply = setup.add(module=module)
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"reply {reply}"]
    if setup.config_file.read_bytes() != STOCK or setup.module.exists():
        problems.append("not undone")
    if setup.calls()[-1:] != [["reload"]]:
        problems.append(f"the undo sent no reload of its own: {setup.calls()[-3:]}")
    if setup.state_file.exists() and setup.state()["keybind"] is not None:
        problems.append("recorded")
    return problems


def test_an_add_whose_deadline_passes_is_undone(setup):
    assert expired_add_problems(setup, omarchysetup) == []


def test_proof_the_undo_keeps_its_own_limit(setup):
    """The undo's reload cut by the passed deadline like any other call: the undo sends none."""
    copy = mutant(omarchysetup, "    if not undo:\n        timeout = _DEADLINE.cap(timeout)\n",
                  "    if True:\n        timeout = _DEADLINE.cap(timeout)\n")
    assert expired_add_problems(setup, copy)


def test_a_change_whose_deadline_passes_is_undone(setup):
    """The key change swaps our module; the deadline passes right after: the old module comes back."""
    setup.add()
    setup.autoreload(False)
    jump_at(setup, omarchysetup, "hearthwire.lua", "rename")
    setup.clear_calls()
    assert setup.add("SUPER+CTRL+U") == {"ok": False, "error": "os-error"}
    assert setup.module.read_bytes() == DEFAULT_MODULE and setup.config_file.read_bytes() == STOCK + BLOCK
    assert setup.calls()[-1:] == [["reload"]]
    assert setup.state()["keybind"]["key"] == "SUPER+SHIFT+U"


def test_a_remove_whose_deadline_passes_during_its_check_is_done(setup):
    """Remove has nothing to undo: the files are gone and recorded so; a check cut short by the deadline is
    no Hyprland to ask (as a hyprctl that does not answer), so the reply is the status."""
    setup.add()
    setup.hyprland_loads("never")  # Our bind would stay shown: only the deadline ends the check.
    jump_at(setup, omarchysetup, "hearthwire.lua", "unlink")
    reply = setup.run("remove", "--keybind")
    assert reply["ok"] is True and reply["keybind"] is False
    assert setup.config_file.read_bytes() == STOCK and not setup.module.exists()
    assert setup.state()["keybind"] is None


def test_a_bar_add_whose_deadline_passes_is_undone(bar):
    """The deadline passes right after our manifest is written: no catalog wait, our new folder goes."""
    jump_at(bar, omarchysetup, "manifest.json", "rename")
    assert bar.run("add", "--bar") == {"ok": False, "error": "os-error"}
    assert not bar.ours.exists() and ENABLE not in bar.commands()
    assert not bar.state_file.exists() or bar.state()["bar"] is None


def check_wait_problems(setup, module, capsys):
    """The check's waits (one second each live) end at the deadline too: here 2 s each, the deadline passes
    right after our block is written, and the undo starts at once."""
    setup.monkeypatch.setattr(module, "ERROR_CHECK_DELAYS", (2.0, 2.0, 2.0))
    setup.monkeypatch.setattr(module, "WRITE_GAP", 0.0)
    setup.monkeypatch.setattr(cli, "omarchysetup", module)
    jump_at(setup, module, "hyprland.lua", "rename")
    started = time.monotonic()
    code = cli.main(["--omarchy-setup", "add", "--keybind", "--key", "SUPER+SHIFT+U"])
    elapsed = time.monotonic() - started
    reply = json.loads(capsys.readouterr().out)
    problems = [] if (code, reply) == (0, {"ok": False, "error": "os-error"}) else [f"{code} {reply}"]
    if elapsed > 1.5:
        problems.append(f"took {elapsed:.2f} s")
    if setup.config_file.read_bytes() != STOCK or setup.module.exists():
        problems.append("not undone")
    return problems


def test_the_check_waits_end_at_the_deadline(setup, capsys):
    assert check_wait_problems(setup, omarchysetup, capsys) == []


def test_proof_the_check_wait_check_catches(setup, capsys):
    copy = mutant(omarchysetup, "            termination.sleep(_DEADLINE.cap(delay))", "            termination.sleep(delay)")
    assert check_wait_problems(setup, copy, capsys)


# --- a change starts only with time left to check it -----------------------------------------------------------


def minimum_problems(setup, module, operation):
    """CHANGE_MINIMUM above the whole deadline: add, change and remove are os-error and change nothing."""
    if operation != "add":
        setup.add()
    setup.monkeypatch.setattr(module, "CHANGE_MINIMUM", 1000.0)
    before = setup.snapshot()
    if operation == "remove":
        reply = setup.run("remove", "--keybind", module=module)
    else:
        reply = setup.add("SUPER+CTRL+U" if operation == "change" else "SUPER+SHIFT+U", module=module)
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"reply {reply}"]
    if not setup.unchanged(before):
        problems.append("changed")
    return problems


@pytest.mark.parametrize("operation", ["add", "change", "remove"])
def test_a_change_with_too_little_time_left_is_never_started(setup, operation):
    assert omarchysetup.CHANGE_MINIMUM == 8.0
    assert minimum_problems(setup, omarchysetup, operation) == []


MINIMUM_MUTANTS = {
    "add": "    _DEADLINE.require(CHANGE_MINIMUM)  # Round 3",
    "change": "    _DEADLINE.require(CHANGE_MINIMUM)\n    _backup(hypr.folder, MODULE_NAME, old_module)",
    "remove": "                _DEADLINE.require(CHANGE_MINIMUM)\n",
}


@pytest.mark.parametrize("operation", sorted(MINIMUM_MUTANTS))
def test_proof_the_minimum_check_catches(setup, operation):
    old = MINIMUM_MUTANTS[operation]
    copy = mutant(omarchysetup, old, old.replace("_DEADLINE.require(CHANGE_MINIMUM)", "pass"))
    assert minimum_problems(setup, copy, operation)



# --- the slowest cases end by their deadline --------------------------------------------------------------------
#
# Scaled down: tools that answer just inside their (shorter) limits, a deadline of a few seconds. Each bound is
# the deadline, one WRITE_GAP already started, a hung call's stop (0.3 s) and the undo's own bound, plus SLACK
# for the fakes' start-up on a loaded test machine. Without the deadline each case takes well over its bound.

STOP = 0.3
SLACK = 1.0
GAP = 0.2
UNDO_RELOAD = 0.5
UNDO = 3 * GAP + UNDO_RELOAD + STOP  # Three spaced writes, then the undo's own reload, cut and stopped.


def scale(h, module, **values):
    for name, value in values.items():
        h.monkeypatch.setattr(module, name, value)


def timed(h, module, *argv):
    started = time.monotonic()
    reply = h.run(*argv, module=module)
    return reply, time.monotonic() - started


def expect(reply, wanted, elapsed, bound):
    problems = [] if reply == wanted else [f"reply {reply}"]
    if elapsed > bound + SLACK:
        problems.append(f"took {elapsed:.2f} s, bound {bound:.2f} s")
    return problems


def slow_hyprland(h, module, deadline):
    """Every hyprctl call answers after 0.5 s (its limit 0.8 s), auto-reload off and Hyprland never loads a
    change (so the check also tries a second time): about 8 s for an add without the deadline."""
    h.autoreload(False)
    h.hyprland_loads("never")
    h.gap = GAP
    scale(h, module, HYPRCTL_TIMEOUT=0.8, UNDO_RELOAD_TIMEOUT=UNDO_RELOAD, CHANGE_MINIMUM=0.5,
          CHANGE_DEADLINE=deadline)
    for command in ("binds", "configerrors", "getoption", "reload"):
        h.fake_file("sleep." + command, "0.5")


def slow_menu(h, module):
    """Our installed key is in the menu (a conflict), which answers after 3 s (its limit 5 s); binds after 0.5 s."""
    add_menu(h)
    scale(h, module, MENU_TIMEOUT=5.0)
    h.fake_file("menu.sleep", "3")
    h.fake_file("sleep.binds", "0.5")


def hung_add(h, module):
    """Hyprland hung: binds -j would take its whole 5 s; the deadline (1 s) ends it, nothing changed."""
    scale(h, module, HYPRCTL_TIMEOUT=5.0, CHANGE_DEADLINE=1.0)
    h.fake_file("sleep.binds", "5")
    before = h.snapshot()
    reply, elapsed = timed(h, module, "add", "--keybind", "--key", "SUPER+SHIFT+U")
    problems = expect(reply, {"ok": False, "error": "os-error"}, elapsed, 1.0 + STOP)
    return problems + ([] if h.unchanged(before) else ["changed"])


def slow_add(h, module):
    """The deadline (3.5 s) passes in the check: undone byte for byte, the undo's own reload last."""
    slow_hyprland(h, module, 3.5)
    reply, elapsed = timed(h, module, "add", "--keybind", "--key", "SUPER+SHIFT+U")
    problems = expect(reply, {"ok": False, "error": "os-error"}, elapsed, 3.5 + GAP + STOP + UNDO)
    if h.config_file.read_bytes() != STOCK or h.module.exists():
        problems.append("not undone")
    if h.calls()[-1:] != [["reload"]]:
        problems.append("no undo reload")
    return problems


def slow_change(h, module):
    h.add()
    slow_hyprland(h, module, 3.5)
    reply, elapsed = timed(h, module, "add", "--keybind", "--key", "SUPER+CTRL+U")
    problems = expect(reply, {"ok": False, "error": "os-error"}, elapsed, 3.5 + GAP + STOP + UNDO)
    if h.module.read_bytes() != DEFAULT_MODULE or h.config_file.read_bytes() != STOCK + BLOCK:
        problems.append("not undone")
    return problems


def slow_remove(h, module):
    """Our bind stays shown, so the check would end os-error after its second look; the deadline (2 s) ends
    it first: removed, ok (nothing to undo)."""
    h.add()
    slow_hyprland(h, module, 2.0)
    reply, elapsed = timed(h, module, "remove", "--keybind")
    problems = expect(reply, {**installed(), "keybind": False, "key": None, "keyConflict": None},
                      elapsed, 2.0 + GAP + STOP)
    if h.config_file.read_bytes() != STOCK or h.module.exists():
        problems.append("not removed")
    return problems


def slow_status(h, module):
    """binds 0.5 s, the menu cut by the deadline (1.2 s): keyConflict null (can't tell), not false."""
    h.add()
    slow_menu(h, module)
    scale(h, module, STATUS_DEADLINE=1.2)
    reply, elapsed = timed(h, module, "status")
    return expect(reply, installed(conflict=None), elapsed, 1.2 + STOP)


def slow_bar_add(h, module):
    """A successful bar add with an installed keybind whose status calls are slow (review L3)."""
    h.add()
    slow_menu(h, module)
    scale(h, module, ADD_BAR_DEADLINE=2.5)
    reply, elapsed = timed(h, module, "add", "--bar")
    return expect(reply, {**installed(conflict=None), "bar": True}, elapsed, 2.5 + STOP)


def slow_bar_remove(h, module):
    """The disable answers after 0.9 s, then the slow status: cut at the deadline (2 s)."""
    h.add()
    h.run("add", "--bar")
    slow_menu(h, module)
    scale(h, module, REMOVE_BAR_DEADLINE=2.0)
    h.fake_file("sleep.omarchy", "0.9")
    reply, elapsed = timed(h, module, "remove", "--bar")
    problems = expect(reply, installed(conflict=None), elapsed, 2.0 + STOP)
    return problems + (["not removed"] if h.ours.exists() or DISABLE not in h.commands() else [])


def bar_never_listed(h, module):
    """The catalog never lists us: the polls (3 s twice) end at the deadline (1 s); undone."""
    h.fake_file("catalog-never", "1")
    scale(h, module, BAR_WAIT=3.0, ADD_BAR_DEADLINE=1.0)
    reply, elapsed = timed(h, module, "add", "--bar")
    problems = expect(reply, {"ok": False, "error": "os-error"}, elapsed, 1.0 + STOP)
    return problems + (["not undone"] if h.ours.exists() else [])


def bar_undo_problems(h):
    """Undone as the undo promises: our folder gone, and a disable last exactly when an enable was tried.
    How far a run got before its deadline depends on the machine's speed (task 027), never this check. So
    "tried" is what the helper did, not what the fake logged (task 058): the deadline may kill an enable
    before its log line, or pass between the catalog's answer and the enable, which is then refused unstarted
    (the helper disables there too)."""
    tried = ENABLE in h.asked
    last = (h.started()[-1:] == [DISABLE], h.commands()[-1:] == [DISABLE])  # Started, and it ran.
    if h.ours.exists() or last != (tried, tried):
        return [f"not undone: folder {h.ours.exists()}, asked {h.asked}, started {h.started()}, ran {h.commands()}"]
    return []


def bar_enable_fails(h, module):
    """enable keeps failing: its retries (5 s) end at the deadline (2 s, room for the writes and the catalog
    before the first enable on a loaded machine); the undo disables, then undone."""
    h.fake_file("enable-from", "1000")
    scale(h, module, BAR_WAIT=5.0, ADD_BAR_DEADLINE=2.0)
    reply, elapsed = timed(h, module, "add", "--bar")
    problems = expect(reply, {"ok": False, "error": "os-error"}, elapsed, 2.0 + STOP + STOP)
    return problems + bar_undo_problems(h)


def bar_catalog_slow(h, module):
    """The catalog answers only after the deadline (1 s), as a loaded test machine can make it (CI flake,
    task 027): cut there, os-error. Nothing was enabled, so the undo sends no disable; our folder goes."""
    h.fake_file("sleep.omarchy-plugin-catalog", "1.5")
    scale(h, module, BAR_WAIT=4.0, ADD_BAR_DEADLINE=1.0)
    reply, elapsed = timed(h, module, "add", "--bar")
    problems = expect(reply, {"ok": False, "error": "os-error"}, elapsed, 1.0 + STOP)
    return problems + bar_undo_problems(h) + ([] if ENABLE not in h.asked else ["enabled"])


def busy_lock(h, module):
    """Another setup run holds the lock: the lock wait (4 s here, 20 s live) ends at the deadline (1 s)."""
    import fcntl

    h.state_dir.mkdir(parents=True, mode=0o700)
    holder = os.open(h.state_dir / "omarchy-setup.lock", os.O_RDWR | os.O_CREAT, 0o600)
    try:
        fcntl.flock(holder, fcntl.LOCK_EX)
        scale(h, module, LOCK_WAIT_SECONDS=4.0, CHANGE_DEADLINE=1.0)
        reply, elapsed = timed(h, module, "add", "--autostart")
    finally:
        os.close(holder)
    problems = expect(reply, {"ok": False, "error": "os-error"}, elapsed, 1.0)
    return problems + (["changed"] if h.desktop.exists() else [])


SLOWEST = {"hung add": hung_add, "slow add": slow_add, "slow change": slow_change, "slow remove": slow_remove,
           "slow status": slow_status, "slow bar add": slow_bar_add, "slow bar remove": slow_bar_remove,
           "bar never listed": bar_never_listed, "bar enable fails": bar_enable_fails,
           "bar catalog slow": bar_catalog_slow, "busy lock": busy_lock}


@pytest.mark.parametrize("case", sorted(SLOWEST))
def test_the_slowest_case_ends_by_its_deadline(bar, case):
    assert SLOWEST[case](bar, omarchysetup) == []


DEADLINE_MUTANTS = {
    "no deadline for a run": ("hung add", "        with _within(_deadline_seconds(operation, item)):",
                              "        with _within(float(\"inf\")):"),
    "a call not cut": ("hung add", "        timeout = _DEADLINE.cap(timeout)\n", "        _DEADLINE.cap(timeout)\n"),
    "a cut status says false": ("slow status", "    if _DEADLINE.ended():\n        return None",
                                "    if False:\n        return None"),
    "status gets the change deadline": ("slow status", "        return STATUS_DEADLINE\n",
                                        "        return CHANGE_DEADLINE\n"),
    "bar remove gets the add deadline": ("slow bar remove",
                                         'ADD_BAR_DEADLINE if operation == "add" else REMOVE_BAR_DEADLINE',
                                         "ADD_BAR_DEADLINE"),
    "catalog polls past the deadline": ("bar never listed",
                                        "        deadline = _DEADLINE.until(BAR_WAIT)\n        while True:\n",
                                        "        deadline = time.monotonic() + BAR_WAIT\n        while True:\n"),
    "enable retries past the deadline": ("bar enable fails",
                                         "    deadline = _DEADLINE.until(BAR_WAIT)\n    while True:\n",
                                         "    deadline = time.monotonic() + BAR_WAIT\n    while True:\n"),
    "lock waits past the deadline": ("busy lock", "        deadline = _DEADLINE.until(LOCK_WAIT_SECONDS)",
                                     "        deadline = time.monotonic() + LOCK_WAIT_SECONDS"),
}


@pytest.mark.parametrize("name", sorted(DEADLINE_MUTANTS))
def test_proof_the_deadline_checks_catch(bar, name):
    case, old, new = DEADLINE_MUTANTS[name]
    assert SLOWEST[case](bar, configure(bar, mutant(omarchysetup, old, new)))


# --- the deadline at an exact moment of a bar add ----------------------------------------------------------------


class ClockUntil(Clock):
    """Jumps past every deadline as soon as ``reached()``."""

    def __init__(self, reached):
        super().__init__()
        self.reached = reached

    def monotonic(self):
        if not self.jump and self.reached():
            self.jump = 1000.0
        return super().monotonic()


# The moment: where the fake tool stalls until the deadline kills it (None: right after the catalog listed us),
# whether an enable was tried, and whether it was started.
MOMENTS = {
    "in a catalog call": ("omarchy-plugin-catalog: start", False, False),
    "between the catalog and the enable": (None, True, False),
    "in an enable before its log line": ("omarchy plugin enable hearthwire.usage: start", True, True),
    "in an enable's counter write": ("omarchy plugin enable hearthwire.usage: put count.omarchy", True, True),
}


def moment_problems(bar, module, moment):
    """The deadline passes at ``moment``, before an enable logs anything; the add is undone."""
    stall, tried, started = MOMENTS[moment]
    if stall is None:
        clock = ClockUntil(lambda: any(child.returncode == 0 for _, child in bar.children))
    else:
        bar.fake_file("stall", stall)
        clock = ClockUntil((bar.fake / "stalled").exists)
    bar.monkeypatch.setattr(module, "time", clock)
    reply = bar.run("add", "--bar", module=module)
    assert clock.jump and ENABLE not in bar.commands()
    assert (ENABLE in bar.asked, ENABLE in bar.started()) == (tried, started)
    problems = [] if reply == {"ok": False, "error": "os-error"} else [f"reply {reply}"]
    return problems + bar_undo_problems(bar)


@pytest.mark.parametrize("moment", sorted(MOMENTS))
def test_a_bar_add_cut_at_any_moment_is_undone(bar, moment):
    assert moment_problems(bar, omarchysetup, moment) == []


NO_UNDO = ("            undo()\n            raise\n", "            raise\n")
NO_DISABLE = ("            if enabling:\n", "            if False:\n")
MOMENT_MUTANTS = {
    "no undo, nothing enabled": ("in a catalog call", *NO_UNDO),
    "no undo after an enable": ("in an enable before its log line", *NO_UNDO),
    "no disable after an enable never logged": ("in an enable before its log line", *NO_DISABLE),
    "no disable after an enable cut in its write": ("in an enable's counter write", *NO_DISABLE),
    "a disable with nothing enabled": ("in a catalog call", "        enabling = False\n", "        enabling = True\n"),
}


@pytest.mark.parametrize("name", sorted(MOMENT_MUTANTS))
def test_proof_the_undo_check_catches(bar, name):
    moment, old, new = MOMENT_MUTANTS[name]
    (problem,) = moment_problems(bar, configure(bar, mutant(omarchysetup, old, new)), moment)
    assert problem.startswith("not undone")


def test_proof_the_fakes_must_replace_their_files_whole(bar):
    """A fake that empties its counter and then writes it: killed in between, the undo's disable crashes on the
    empty file and the helper keeps the folder (the second cause of the task 058 flake)."""
    tool = bar.bin / "omarchy"
    source = tool.read_text()
    whole = '    stall("put " + name)\n    os.replace(part, path)\n'
    assert source.count(whole) == 1
    tool.write_text(source.replace(whole, '    with open(path, "wb") as handle:\n        stall("put " + name)\n'
                                          '        handle.write(data)\n'))
    (problem,) = moment_problems(bar, omarchysetup, "in an enable's counter write")
    assert problem.startswith("not undone: folder True") and bar.state()["bar"]["pending"] == "cleanup"


# --- the numbers -----------------------------------------------------------------------------------------------


def app_limits():
    """OmarchySetup.js timeoutMs, in seconds: add bar, remove bar, status/clear, the rest."""
    source = (Path(__file__).resolve().parent.parent / "app" / "qml" / "Hearthwire" / "App"
              / "OmarchySetup.js").read_text()
    body = source[source.index("function timeoutMs(op, item) {"):]
    return [int(value) / 1000 for value in re.findall(r"return ([0-9]+)$", body[:body.index("\n}\n")], re.M)]


def test_the_deadlines_fit_the_app_limits():
    """Hand-worked (docs/provider-contracts.md "Time bounds"): deadline + one WRITE_GAP already started +
    the undo (keybind 3 x 1 s gaps + 1 s reload + 0.3 s stop = 4.3 s; bar 4 s disable + 0.3 s stop) + 5 s
    margin stays at or under the app's limit."""
    assert app_limits() == [75.0, 60.0, 20.0, 65.0]
    module = omarchysetup
    assert (module.ADD_BAR_DEADLINE, module.REMOVE_BAR_DEADLINE, module.STATUS_DEADLINE, module.CHANGE_DEADLINE) \
        == (64.0, 54.0, 14.0, 53.0)
    assert (module.WRITE_GAP, module.UNDO_RELOAD_TIMEOUT, module.UNDO_TIMEOUT) == (1.0, 1.0, 4.0)
    assert 64.0 + 4.3 + 5 <= 75.0
    assert 54.0 + 0.3 + 5 <= 60.0
    assert 14.0 + 0.3 + 5 <= 20.0
    assert 53.0 + 1.0 + 4.3 + 5 <= 65.0

