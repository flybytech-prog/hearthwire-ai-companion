"""The helper never dumps core (task 017 H2 round 2, security L2).

A run the widget starts inherits plasmashell's RLIMIT_CORE; the helper
lowers it to 0/0 first thing, in every mode, before argparse reads anything.
"""

import os
import resource
import subprocess
import sys
from pathlib import Path

import pytest

from hearthwire import cli

SRC = Path(cli.__file__).resolve().parents[1]
# Runs one command with its output discarded, then reports the limit the kernel holds.
PROGRAM = (
    "import contextlib, io, sys\n"
    "from hearthwire import cli\n"
    "with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):\n"
    "    try:\n"
    "        cli.main(sys.argv[1:])\n"
    "    except SystemExit:\n"
    "        pass\n"
    "for line in open('/proc/self/limits'):\n"
    "    if line.startswith('Max core file size'):\n"
    "        print(line.split()[4:6])\n"
)


def _inherit_a_core_limit() -> None:
    resource.setrlimit(resource.RLIMIT_CORE, (1 << 20, 1 << 20))


def _can_inherit_a_core_limit() -> bool:
    """False where the hard limit is already below what the test hands down (a container with 0)."""
    hard = resource.getrlimit(resource.RLIMIT_CORE)[1]
    return hard == resource.RLIM_INFINITY or hard >= 1 << 20


@pytest.mark.skipif(not os.path.exists("/proc/self/limits") or not _can_inherit_a_core_limit(),
                    reason="needs /proc and a core hard limit of at least 1 MiB to lower")
@pytest.mark.parametrize("argv", [["--catalog"], ["--chat-http-warned", "list"], ["--no-such-option"]])
def test_the_helper_lowers_an_inherited_core_limit_to_zero_in_every_mode(argv, tmp_path):
    environment = {"PATH": os.environ.get("PATH", ""), "PYTHONPATH": str(SRC), "HOME": str(tmp_path),
                   "XDG_DATA_HOME": str(tmp_path / "data")}
    completed = subprocess.run([sys.executable, "-P", "-c", PROGRAM, *argv], env=environment, cwd=tmp_path,
                               preexec_fn=_inherit_a_core_limit, capture_output=True, text=True, timeout=60,
                               check=False)
    assert completed.returncode == 0, completed.stderr
    assert completed.stdout.strip() == "['0', '0']"


def test_main_asks_the_kernel_for_zero_zero_before_anything_else(monkeypatch):
    """The seam the lab gate can always run (its own hard limit is already 0): the exact call, and that
    parsing starts only after it."""
    calls = []
    monkeypatch.setattr(resource, "setrlimit", lambda *args: calls.append(args))
    monkeypatch.setattr(cli, "parser", lambda: calls.append("parser") or (_ for _ in ()).throw(SystemExit(2)))
    with pytest.raises(SystemExit):
        cli.main(["--catalog"])
    assert calls == [(resource.RLIMIT_CORE, (0, 0)), "parser"]


@pytest.mark.parametrize("error", [OSError(1, "no"), ValueError("bad")])
def test_a_failing_setrlimit_does_not_stop_the_helper(monkeypatch, capsys, error):
    def refuse(*args):
        raise error

    monkeypatch.setattr(resource, "setrlimit", refuse)
    assert cli.main(["--catalog"]) == 0
    captured = capsys.readouterr()
    assert captured.err == "" and captured.out.startswith("{")
