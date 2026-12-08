"""Task 014 (013 review-4 M2, round 2): no ``HEARTHWIRE_*`` variable reaches any helper child.

The app sets ``HEARTHWIRE_FRONTEND=app`` (and ``HEARTHWIRE_RUN``/``_APPLET``)
in the helper's environment; the widget may set them too. Every external
program the helper starts gets its environment from ``childenv.child_environment``,
which drops all of them, in both modes:

- vault.py: gocryptfs and what it runs (the dialog, the ``-passwd`` relay and
  its dialog, kwallet-query or secret-tool as extpass), fusermount3, and the
  new-passphrase dialog;
- secretkey.py: secret-tool, busctl, openssl;
- walletkey.py: kwallet-query, qdbus6, openssl, cmp;
- promptstore.py: kdialog, or hearthwire-askpass in app mode (task 015 A4);
- omarchysetup.py: hyprctl (task 015 A2); auth.py: secret-tool; environment.py: the login shell.

None of them is the helper itself: the relay (``extpass_relay.py``) reads
nothing from the environment, and the worker is a fork, not a new program.

Every stub is wrapped in a probe that logs the names of the ``HEARTHWIRE_*``
variables it got (never a value), then execs the stub. auth.py and
environment.py take an injected runner (the system boundary), whose ``env``
is checked instead. A static scan proves no spawn in src/hearthwire/ bypasses
the shared environment.
"""

import ast
import json
import os
import sys
from pathlib import Path

import pytest

from hearthwire import cli
from hearthwire.core import auth, childenv, environment, omarchysetup, promptstore, secretkey, vault, walletkey
from test_frontend import mutant
from test_omarchy_setup import Setup
from test_prompt_askpass import Askpass
from test_promptstore import Library
from test_secretkey import install_keyring_stubs
from test_vault import Stubs
from test_vault_app_mode import AppStubs, _copy

SRC = Path(childenv.__file__).resolve().parents[2]

PROBE = r'''#!{python}
import json, os, sys
with open(os.environ["PROBE_LOG"], "a") as handle:
    handle.write(json.dumps({{"tool": os.path.basename(sys.argv[0]), "argv": sys.argv[1:2], "ppid": os.getppid(),
                             "hearthwire": sorted(key for key in os.environ if key.startswith("HEARTHWIRE_"))}}) + "\n")
os.execv({real!r}, [{real!r}, *sys.argv[1:]])
'''
# A cmp stand-in for walletkey.entries_equal: reads both inherited pipes, 0 when equal.
CMP = r'''#!{python}
import sys
first, second = (open(path, "rb").read() for path in sys.argv[2:4])
sys.exit(0 if first == second else 1)
'''

# Helper-side variables as the app (ProcessRunner.cpp) and the widget set them.
APP_VARIABLES = {"HEARTHWIRE_FRONTEND": "app", "HEARTHWIRE_RUN": "7", "HEARTHWIRE_APPLET": "2147483648"}
PLASMA_VARIABLES = {"HEARTHWIRE_FRONTEND": "plasma", "HEARTHWIRE_RUN": "7", "HEARTHWIRE_APPLET": "3"}
LEAK = " got ['HEARTHWIRE_APPLET', 'HEARTHWIRE_FRONTEND', 'HEARTHWIRE_RUN']"


class Probe:
    """Wraps programs in place; ``records()`` is what each child saw."""

    def __init__(self, root, monkeypatch, *programs):
        self.log = root / "probe.log"
        self.log.write_text("")
        self.real = root / "real"
        self.real.mkdir(exist_ok=True)
        monkeypatch.setenv("PROBE_LOG", str(self.log))
        for program in programs:
            self.wrap(program)

    def wrap(self, program):
        folder = self.real / str(len(list(self.real.iterdir())))
        folder.mkdir()
        real = folder / program.name
        os.rename(program, real)
        program.write_text(PROBE.format(python=sys.executable, real=str(real)))
        program.chmod(0o755)

    def records(self):
        return [json.loads(line) for line in self.log.read_text().splitlines() if line]


def probe_all(root, monkeypatch, variables, *folders, extra=()):
    for key, value in variables.items():
        monkeypatch.setenv(key, value)
    programs = [program for folder in folders for program in folder.iterdir()]
    return Probe(root, monkeypatch, *programs, *extra)


def leaks(probe, expected):
    """A child that got a HEARTHWIRE_* name, or an expected (tool, started by the helper) that never ran."""
    records = probe.records()
    problems = [f"{record['tool']} {record['argv']} got {record['hearthwire']}"
                for record in records if record["hearthwire"]]
    seen = {(record["tool"], record["ppid"] == os.getpid()) for record in records}
    problems += [f"{tool} ({'direct' if direct else 'under another child'}) never ran"
                 for tool, direct in expected if (tool, direct) not in seen]
    return problems


def run_all(module, operations):
    problems = []
    for operation, method in operations:
        result = module.run(operation, method=method) if method else module.run(operation)
        if result != {"ok": True}:
            problems.append(f"{operation}: {result}")
    return problems


def add_cmp(folder):
    path = folder / walletkey.COMPARE_TOOL
    path.write_text(CMP.format(python=sys.executable))
    path.chmod(0o755)


# --- flows, each through one module's public functions ---------------------------------------------------

PASSPHRASE_FLOW = [("create", None), ("lock", None), ("unlock", None), ("lock", None), ("change-passphrase", None)]


def app_problems(module, stubs, monkeypatch):
    """vault in app mode: gocryptfs, fusermount3, askpass (direct, as extpass, under the relay)."""
    probe = probe_all(stubs.root, monkeypatch, APP_VARIABLES, stubs.bin, extra=[stubs.askpass])
    stubs.env(STUB_RUN_EXTPASS=1)
    problems = run_all(module, PASSPHRASE_FLOW)
    return problems + leaks(probe, [("gocryptfs", True), ("fusermount3", True), ("hearthwire-askpass", True),
                                    ("hearthwire-askpass", False)])


def plasma_problems(module, stubs, monkeypatch):
    """vault in Plasma mode with kdialog, then the KDE Wallet slot (set up and used)."""
    probe = probe_all(stubs.root, monkeypatch, PLASMA_VARIABLES, stubs.bin)
    stubs.env(STUB_RUN_EXTPASS=1)
    problems = run_all(module, [*PASSPHRASE_FLOW, ("lock", None), ("add-key", "wallet"), ("unlock", "wallet")])
    return problems + leaks(probe, [("gocryptfs", True), ("fusermount3", True), ("kdialog", True),
                                    ("kdialog", False), ("kwallet-query", False), ("kwallet-query", True),
                                    ("qdbus6", True), ("openssl", True)])


def keyring_problems(module, stubs, monkeypatch):
    """vault in app mode with the Secret Service slot (set up and used)."""
    install_keyring_stubs(stubs.bin)
    monkeypatch.setenv("STUB_KEYRING", str(stubs.root / "keyring.json"))
    os.makedirs(os.path.realpath(stubs.data), exist_ok=True)
    stubs.make_locked()
    probe = probe_all(stubs.root, monkeypatch, APP_VARIABLES, stubs.bin, extra=[stubs.askpass])
    problems = run_all(module, [("add-key", "wallet"), ("unlock", "wallet"), ("lock", None)])
    return problems + leaks(probe, [("gocryptfs", True), ("fusermount3", True), ("secret-tool", False),
                                    ("secret-tool", True), ("busctl", True), ("openssl", True)])


def secretkey_problems(module, stubs, monkeypatch):
    """secretkey on its own: store (openssl | secret-tool), search (busctl), lookup, clear."""
    install_keyring_stubs(stubs.bin)
    monkeypatch.setenv("STUB_KEYRING", str(stubs.root / "keyring.json"))
    probe = probe_all(stubs.root, monkeypatch, APP_VARIABLES, stubs.bin)
    tools, _ = module.find_tools()
    module.store_new_key(tools, module.ITEM_NEW)
    problems = [] if module.item_paths(tools[module.BUSCTL], module.ITEM_NEW) else ["the stored item is not found"]
    os.close(module.lookup_into_pipe(tools[module.TOOL], module.ITEM_NEW))
    module.clear_item(tools, module.ITEM_NEW)
    return problems + leaks(probe, [("secret-tool", True), ("busctl", True), ("openssl", True)])


def walletkey_problems(module, stubs, monkeypatch):
    """walletkey on its own: preflight (qdbus6), store (openssl | kwallet-query), compare (cmp)."""
    add_cmp(stubs.bin)
    probe = probe_all(stubs.root, monkeypatch, PLASMA_VARIABLES, stubs.bin)
    tools, _ = module.find_tools()
    wallet = module.preflight(tools)
    module.write_new_key(tools, wallet)
    problems = [] if module.entries_equal(tools, wallet, module.FOLDER, module.FOLDER) else ["cmp said different"]
    return problems + leaks(probe, [("kwallet-query", True), ("qdbus6", True), ("openssl", True), ("cmp", True)])


def promptstore_problems(module, lib, monkeypatch):
    """The prompt library's kdialog text box (Plasma mode)."""
    lib.mount()
    probe = probe_all(lib.tmp, monkeypatch, PLASMA_VARIABLES, lib.bin)
    lib.answer("a prompt")
    reply = module.add("prompt")
    problems = [] if reply.get("ok") else [f"add: {reply}"]
    return problems + leaks(probe, [("kdialog", True)])


def promptstore_app_problems(module, lib, monkeypatch):
    """The prompt library's text box in app mode: hearthwire-askpass at its fixed path."""
    lib.mount()
    askpass = Askpass(lib, monkeypatch)
    probe = probe_all(lib.tmp, monkeypatch, APP_VARIABLES, extra=[askpass.path])
    lib.answer("a prompt")
    reply = module.add("prompt")
    problems = [] if reply.get("ok") else [f"add: {reply}"]
    return problems + leaks(probe, [("hearthwire-askpass", True)])


def omarchysetup_problems(module, setup, monkeypatch):
    """--omarchy-setup add and remove of the keybind: every hyprctl run (binds, configerrors, reload)."""
    probe = probe_all(setup.tmp, monkeypatch, APP_VARIABLES, setup.bin)
    monkeypatch.setattr(module, "ERROR_CHECK_DELAYS", (0.0, 0.0, 0.0))
    monkeypatch.setattr(module, "WRITE_GAP", 0.0)
    problems = []
    for operation, key in (("add", "SUPER+SHIFT+U"), ("remove", None)):
        reply = module.run(operation, item="keybind", key=key)
        if reply.get("ok") is not True:
            problems.append(f"{operation}: {reply}")
    return problems + leaks(probe, [("hyprctl", True)])


class Runner:
    """The injected runner of auth.SecretToolStore / environment.LoginShellEnvironment: records ``env``."""

    def __init__(self, stdout=""):
        self.envs = []
        self.stdout = stdout

    def __call__(self, args, **kwargs):
        self.envs.append(kwargs.get("env"))
        return type("Completed", (), {"returncode": 0, "stdout": self.stdout})()


def auth_problems(module, monkeypatch):
    """auth.SecretToolStore: lookup and store each pass an env without HEARTHWIRE_* (and with PATH)."""
    for key, value in APP_VARIABLES.items():
        monkeypatch.setenv(key, value)
    monkeypatch.setenv("PATH", "/stub/bin")
    runner = Runner("value")
    store = module.SecretToolStore(executable="/stub/bin/secret-tool", runner=runner)
    store.lookup("service", "user")
    store.store("service", "user", "<REDACTED>")
    problems = [] if len(runner.envs) == 2 else [f"{len(runner.envs)} runs"]
    for index, env in enumerate(runner.envs):
        if env is None:
            problems.append(f"run {index}: no env, the child inherits HEARTHWIRE_*")
        elif any(key.startswith("HEARTHWIRE_") for key in env) or env.get("PATH") != "/stub/bin":
            problems.append(f"run {index}: env {sorted(env)}")
    return problems


# --- the rule holds --------------------------------------------------------------------------------------


@pytest.fixture
def app_stubs(tmp_path, monkeypatch, _private_runtime_dir):
    return AppStubs(tmp_path, monkeypatch, _private_runtime_dir)


@pytest.fixture
def plasma_stubs(tmp_path, monkeypatch, _private_runtime_dir):
    result = Stubs(tmp_path, monkeypatch, _private_runtime_dir)
    monkeypatch.setattr(walletkey, "QUERY_TIMEOUT", 5.0)
    return result


@pytest.fixture
def library(tmp_path, monkeypatch, _private_runtime_dir):
    return Library(tmp_path, monkeypatch, _private_runtime_dir)


@pytest.fixture
def omarchy(tmp_path, monkeypatch, capsys):
    return Setup(tmp_path, monkeypatch, capsys)


def test_vault_app_mode_children_get_no_hearthwire_variable(app_stubs, monkeypatch):
    assert app_problems(vault, app_stubs, monkeypatch) == []


def test_vault_plasma_mode_children_get_no_hearthwire_variable(plasma_stubs, monkeypatch):
    assert plasma_problems(vault, plasma_stubs, monkeypatch) == []


def test_vault_secret_service_children_get_no_hearthwire_variable(app_stubs, monkeypatch):
    assert keyring_problems(vault, app_stubs, monkeypatch) == []


def test_secretkey_children_get_no_hearthwire_variable(app_stubs, monkeypatch):
    assert secretkey_problems(secretkey, app_stubs, monkeypatch) == []


def test_walletkey_children_get_no_hearthwire_variable(plasma_stubs, monkeypatch):
    assert walletkey_problems(walletkey, plasma_stubs, monkeypatch) == []


def test_the_prompt_dialog_gets_no_hearthwire_variable(library, monkeypatch):
    assert promptstore_problems(promptstore, library, monkeypatch) == []


def test_the_app_prompt_text_box_gets_no_hearthwire_variable(library, monkeypatch):
    assert promptstore_app_problems(promptstore, library, monkeypatch) == []


def test_hyprctl_gets_no_hearthwire_variable(omarchy, monkeypatch):
    assert omarchysetup_problems(omarchysetup, omarchy, monkeypatch) == []


def test_auth_secret_tool_gets_no_hearthwire_variable(monkeypatch):
    assert auth_problems(auth, monkeypatch) == []


def test_the_login_shell_gets_no_hearthwire_variable():
    """The allow-list removes HEARTHWIRE_* before the runner is called, so none reaches it.

    The strip inside the default runner is proved separately, with a real child, below.
    """
    runner = Runner()
    environment.LoginShellEnvironment({**APP_VARIABLES, "HOME": "/h", "SHELL": "/bin/sh"}, runner=runner).value("PATH")
    assert runner.envs and not any(key.startswith("HEARTHWIRE_") for env in runner.envs for key in env)


SEE_SCRIPT = ("import os; print('seen:', *sorted(key for key in os.environ if key.startswith('HEARTHWIRE_')))")


def child_sees(module):
    """The HEARTHWIRE_* names a real local child gets from ``module._run_process`` (never the values)."""
    result = module._run_process([sys.executable, "-I", "-c", SEE_SCRIPT],
                                 env={**APP_VARIABLES, "PATH": os.environ.get("PATH", "")}, timeout=30)
    assert result.returncode == 0 and result.stdout.startswith("seen:"), "the child did not run"
    return result.stdout.split()[1:]


def test_the_default_process_runner_gets_no_hearthwire_variable():
    assert child_sees(environment) == []


def test_proof_the_default_process_runner_strip_is_tested():
    copy = mutant(environment, "env=child_environment(env),", "env=dict(env),")
    assert child_sees(copy) == sorted(APP_VARIABLES)


def test_the_helper_keeps_its_own_variables(app_stubs, monkeypatch):
    """Only the children's copy is cleaned: the helper still knows its front end afterwards."""
    probe_all(app_stubs.root, monkeypatch, APP_VARIABLES, app_stubs.bin, extra=[app_stubs.askpass])
    app_stubs.env(STUB_RUN_EXTPASS=1)
    assert run_all(vault, [("create", None)]) == []
    assert {key: os.environ.get(key) for key in APP_VARIABLES} == APP_VARIABLES


STRIP_CASES = {"HEARTHWIRE_FRONTEND": "app", "HEARTHWIRE_": "x", "HEARTHWIRE_RUN": "1", "PATH": "/bin",
               "HEARTHWIRE": "kept", "XHEARTHWIRE_A": "kept", "hearthwire_run": "kept", "PYTHONPATH": "/p"}
STRIPPED = {"PATH": "/bin", "HEARTHWIRE": "kept", "XHEARTHWIRE_A": "kept", "hearthwire_run": "kept", "PYTHONPATH": "/p"}


def test_child_environment_drops_only_hearthwire_names():
    assert childenv.child_environment(STRIP_CASES) == STRIPPED
    assert vault.child_environment is childenv.child_environment


def test_child_environment_defaults_to_this_process(monkeypatch):
    monkeypatch.setenv("HEARTHWIRE_RUN", "1")
    monkeypatch.setenv("PROBE_MARK", "1")
    values = childenv.child_environment()
    assert "HEARTHWIRE_RUN" not in values and values["PROBE_MARK"] == "1"
    assert os.environ["HEARTHWIRE_RUN"] == "1"


# --- no spawn bypasses the shared environment (static) ------------------------------------------------------

# subprocess calls that start a program: each needs env=child_environment(...).
SUBPROCESS_STARTS = {"Popen", "run", "call", "check_call", "check_output"}
# Starts that cannot take that env (or a shell): never, except where listed.
FORBIDDEN = {("subprocess", name) for name in ("getoutput", "getstatusoutput")} | {
    ("os", name) for name in ("system", "popen", "spawnv", "spawnve", "spawnvp", "spawnvpe", "spawnl", "spawnle",
                              "spawnlp", "spawnlpe", "execv", "execve", "execvp", "execvpe", "execl", "execle",
                              "execlp", "execlpe", "posix_spawn", "posix_spawnp", "fork", "forkpty")} | {
    ("pty", "spawn"), ("pty", "fork"), ("asyncio", "create_subprocess_exec"), ("asyncio", "create_subprocess_shell")}
ALLOWED = {
    # Runs as a plain script under gocryptfs, imports only os and sys; its environment is the one
    # vault gave gocryptfs (already stripped), which the vault flows above prove for its dialog.
    ("hearthwire/core/extpass_relay.py", "os.spawnv"),
    # A fork of the helper itself (no exec): it must keep the helper's own environment.
    ("hearthwire/core/worker.py", "os.fork"),
    # An alias only: the package uses it to read the environment and never starts a program.
    ("hearthwire/__init__.py", "import os as _os"),
}
# Modules whose import alone is a way to start programs (or processes) around the shared environment.
SPAWN_MODULES = {"subprocess", "pty", "multiprocessing", "asyncio.subprocess"}
ASYNC_STARTS = {"create_subprocess_exec", "create_subprocess_shell", "subprocess"}
LOOP_STARTS = {"subprocess_exec", "subprocess_shell"}
OS_STARTS = {name for module, name in FORBIDDEN if module == "os"}


def _dotted(node):
    if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name):
        return node.value.id, node.attr
    return None


def _is_runner(func):
    """A call to a name or attribute that ends in ``runner`` (an injected process runner)."""
    name = func.attr if isinstance(func, ast.Attribute) else getattr(func, "id", "")
    return name.lower().endswith("runner")


def _getattr_spawn(call):
    """``getattr(subprocess|pty, ...)``, or ``getattr(os, ...)`` for a start name or a name not spelled out."""
    if not (isinstance(call.func, ast.Name) and call.func.id == "getattr" and len(call.args) >= 2
            and isinstance(call.args[0], ast.Name)):
        return False
    module, name = call.args[0].id, call.args[1]
    if module in {"subprocess", "pty"}:
        return True
    return module == "os" and not (isinstance(name, ast.Constant) and name.value not in OS_STARTS)


def _import_problems(relative, node):
    """Imports that hide a spawn (aliased or by name) or bring in another way to start processes."""
    found = []
    if isinstance(node, ast.Import):
        for alias in node.names:
            root = alias.name.split(".")[0]
            spawn = alias.name in SPAWN_MODULES or root in SPAWN_MODULES
            if (spawn and (alias.asname or alias.name != "subprocess")) or (alias.asname and root in {"os", "subprocess"}):
                found.append(f"import {alias.name}" + (f" as {alias.asname}" if alias.asname else ""))
    elif isinstance(node, ast.ImportFrom) and node.module and node.level == 0:
        module = node.module
        names = {alias.name for alias in node.names}
        if (module.split(".")[0] in SPAWN_MODULES or module in SPAWN_MODULES
                or (module == "asyncio" and names & ASYNC_STARTS) or (module == "os" and names & OS_STARTS)):
            found.append(f"from {module} import {', '.join(sorted(names))}")
    return [f"{relative}:{node.lineno} {text} hides a spawn from the scan" for text in found
            if (relative, text.split(" hides")[0]) not in ALLOWED]


def _stripped_env(call):
    for keyword in call.keywords:
        if keyword.arg == "env":
            value = keyword.value
            return isinstance(value, ast.Call) and (
                getattr(value.func, "attr", None) or getattr(value.func, "id", None)) == "child_environment"
    return False


def spawn_problems(relative, source):
    """Every program start in ``source`` (path ``relative`` under src/) gets env=child_environment(...)."""
    tree = ast.parse(source)
    annotations, called, runner_defaults = set(), set(), set()
    for node in ast.walk(tree):
        for annotation in (getattr(node, "annotation", None), getattr(node, "returns", None)):
            if annotation is not None:
                annotations.update(id(inner) for inner in ast.walk(annotation))
        if isinstance(node, ast.arguments):
            positional = node.posonlyargs + node.args
            pairs = list(zip(positional[len(positional) - len(node.defaults):], node.defaults))
            pairs += [(arg, default) for arg, default in zip(node.kwonlyargs, node.kw_defaults) if default is not None]
            runner_defaults.update(id(default) for arg, default in pairs if arg.arg == "runner")
    problems = []
    for node in ast.walk(tree):
        problems += _import_problems(relative, node)
        if not isinstance(node, ast.Call):
            continue
        dotted = _dotted(node.func)
        is_runner = _is_runner(node.func)
        if isinstance(node.func, ast.Attribute) and node.func.attr in LOOP_STARTS:
            problems.append(f"{relative}:{node.lineno} .{node.func.attr} cannot take the shared env")
        if _getattr_spawn(node):
            problems.append(f"{relative}:{node.lineno} getattr({node.args[0].id}, ...) hides a spawn from the scan")
        if dotted is not None:
            called.add(id(node.func))
        if (dotted is not None and dotted[0] == "subprocess" and dotted[1] in SUBPROCESS_STARTS) or is_runner:
            if not _stripped_env(node):
                label = ast.unparse(node.func) if is_runner else ".".join(dotted)
                problems.append(f"{relative}:{node.lineno} {label} without env=child_environment(...)")
        elif dotted in FORBIDDEN and (relative, ".".join(dotted)) not in ALLOWED:
            problems.append(f"{relative}:{node.lineno} {'.'.join(dotted)} cannot take the shared env")
    for node in ast.walk(tree):
        dotted = _dotted(node)
        if (dotted is not None and id(node) not in called and id(node) not in annotations
                and (dotted[0] == "subprocess" and dotted[1] in SUBPROCESS_STARTS or dotted in FORBIDDEN)
                and id(node) not in runner_defaults):
            problems.append(f"{relative}:{node.lineno} {'.'.join(dotted)} passed around (its calls are not checked)")
    return problems


def sources():
    for path in sorted((SRC / "hearthwire").rglob("*.py")):
        yield path.relative_to(SRC).as_posix(), path.read_text(encoding="utf-8")


def test_no_spawn_in_the_helper_bypasses_the_shared_environment():
    problems = [problem for relative, source in sources() for problem in spawn_problems(relative, source)]
    assert problems == []


def test_the_stripped_call_sites_are_pinned():
    """Counts the ``env=child_environment(...)`` calls per file, so adding or removing a site is a deliberate edit.

    It proves no recognition by the scan (SCAN_MUTATIONS does); it is a tripwire on the call sites the flows exercise.
    """
    counted = {}
    for relative, source in sources():
        for node in ast.walk(ast.parse(source)):
            if isinstance(node, ast.Call) and _stripped_env(node):
                counted[relative] = counted.get(relative, 0) + 1
    assert counted == {"hearthwire/core/auth.py": 2, "hearthwire/core/environment.py": 2,
                       "hearthwire/core/omarchysetup.py": 1, "hearthwire/core/promptstore.py": 1,
                       "hearthwire/core/secretkey.py": 2,
                       "hearthwire/core/vault.py": 2, "hearthwire/core/walletkey.py": 3}


W = "hearthwire/core/walletkey.py"
SCAN_MUTATIONS = {
    "a Popen without env": ("hearthwire/core/secretkey.py",
                            "            env=child_environment(),  # Task 014: no HEARTHWIRE_* (childenv.py).\n", ""),
    "a run with the plain env": ("hearthwire/core/environment.py", "env=child_environment(env),", "env=dict(env),"),
    "a runner call without env": ("hearthwire/core/auth.py",
                                  '                env=child_environment(),  # Task 014: no HEARTHWIRE_* (childenv.py).\n'
                                  '                check=False,\n                capture_output=True,\n'
                                  '                text=True,\n                timeout=self._timeout,\n            )\n'
                                  '        except (OSError, subprocess.SubprocessError, UnicodeDecodeError):',
                                  '                check=False,\n                capture_output=True,\n'
                                  '                text=True,\n                timeout=self._timeout,\n            )\n'
                                  '        except (OSError, subprocess.SubprocessError, UnicodeDecodeError):'),
    "os.system": ("hearthwire/core/walletkey.py", "def find_qdbus()", "os.system('true')\n\n\ndef find_qdbus()"),
    "subprocess.getoutput": ("hearthwire/core/walletkey.py", "def find_qdbus()",
                             "subprocess.getoutput('true')\n\n\ndef find_qdbus()"),
    "os.execv outside the list": ("hearthwire/core/promptstore.py", "def _same_directory(",
                                  "def _again():\n    os.execv('/bin/true', ['true'])\n\n\ndef _same_directory("),
    "a Popen handed over": ("hearthwire/core/walletkey.py", "def find_qdbus()",
                            "_START = subprocess.Popen\n\n\ndef find_qdbus()"),
    "a fork outside the worker": ("hearthwire/core/vault.py", "def _stop(", "def _split():\n    os.fork()\n\n\ndef _stop("),
    "from subprocess import run": (W, "def find_qdbus()", "from subprocess import run\n\n\ndef find_qdbus()"),
    "from subprocess import Popen as alias": (W, "def find_qdbus()",
                                              "from subprocess import Popen as _P\n\n\ndef find_qdbus()"),
    "import subprocess as alias": (W, "import subprocess\n", "import subprocess as sp\n"),
    "import pty": (W, "import subprocess\n", "import subprocess\nimport pty\n"),
    "import multiprocessing": (W, "import subprocess\n", "import subprocess\nimport multiprocessing\n"),
    "import asyncio.subprocess": (W, "import subprocess\n", "import subprocess\nimport asyncio.subprocess\n"),
    "from asyncio import subprocess": (W, "import subprocess\n", "import subprocess\nfrom asyncio import subprocess as _a\n"),
    "from os import system": (W, "def find_qdbus()", "from os import system\n\n\ndef find_qdbus()"),
    "import os as alias": (W, "import subprocess\n", "import subprocess\nimport os as _o\n"),
    "a loop subprocess_exec": (W, "def find_qdbus()", "async def _go(loop):\n    await loop.subprocess_exec(None, 'true')\n\n\ndef find_qdbus()"),
    "a loop subprocess_shell": (W, "def find_qdbus()", "async def _go(loop):\n    await loop.subprocess_shell(None, 'true')\n\n\ndef find_qdbus()"),
    "getattr(os, 'system')": (W, "def find_qdbus()", "_GO = getattr(os, 'system')\n\n\ndef find_qdbus()"),
    "getattr(subprocess, ...)": (W, "def find_qdbus()", "_GO = getattr(subprocess, 'Popen')\n\n\ndef find_qdbus()"),
    "a bare runner call": (W, "def find_qdbus()", "def _go(runner):\n    runner(['true'])\n\n\ndef find_qdbus()"),
    "an attribute runner call": (W, "def find_qdbus()", "def _go(self):\n    self.run_runner(['true'])\n\n\ndef find_qdbus()"),
}


@pytest.mark.parametrize("name", sorted(SCAN_MUTATIONS))
def test_proof_the_spawn_scan_catches(name):
    relative, old, new = SCAN_MUTATIONS[name]
    source = (SRC / relative).read_text(encoding="utf-8")
    assert old in source, f"proof fixture out of date: {old!r}"
    assert spawn_problems(relative, source.replace(old, new, 1))


# --- mutation proofs: each call site's strip removed in turn ----------------------------------------------

ENV_LINE = "            env=child_environment(),  # Task 014: no HEARTHWIRE_* (childenv.py).\n"
CALL_SITE_MUTATIONS = {
    # name: (module, old, new, flows that must go red)
    "vault _run": (vault, "            close_fds=True,\n            env=child_environment(),\n            process_group=0,\n",
                   "            close_fds=True,\n            process_group=0,\n", ("app", "plasma", "secret service")),
    "vault _spawn": (vault, "            env=child_environment(env),\n", "            env=None if env is None else dict(env),\n",
                     ("app", "plasma")),
    "secretkey _query": (secretkey, "            stdout=subprocess.PIPE,\n            stderr=subprocess.DEVNULL,\n"
                         "            close_fds=True,\n" + ENV_LINE,
                         "            stdout=subprocess.PIPE,\n            stderr=subprocess.DEVNULL,\n"
                         "            close_fds=True,\n", ("secretkey",)),
    "secretkey _spawn": (secretkey, "            stdout=stdout,\n            stderr=subprocess.DEVNULL,\n"
                         "            close_fds=True,\n" + ENV_LINE,
                         "            stdout=stdout,\n            stderr=subprocess.DEVNULL,\n"
                         "            close_fds=True,\n", ("secretkey",)),
    "walletkey _query": (walletkey, "            close_fds=True,\n            env=child_environment(),  # Task 014: no "
                         "HEARTHWIRE_* (childenv.py).\n            timeout=QUERY_TIMEOUT if",
                         "            close_fds=True,\n            timeout=QUERY_TIMEOUT if", ("walletkey",)),
    "walletkey _spawn": (walletkey, "            stdout=stdout,\n            stderr=subprocess.DEVNULL,\n"
                         "            close_fds=True,\n" + ENV_LINE,
                         "            stdout=stdout,\n            stderr=subprocess.DEVNULL,\n"
                         "            close_fds=True,\n", ("walletkey",)),
    "walletkey cmp": (walletkey, "            pass_fds=(first, second),\n" + ENV_LINE,
                      "            pass_fds=(first, second),\n", ("walletkey",)),
    "promptstore kdialog": (promptstore, ENV_LINE, "", ("promptstore", "promptstore app")),
    "omarchysetup hyprctl": (omarchysetup, "            env=child_environment(environment),  # Task 014: no HEARTHWIRE_* "
                             "(childenv.py).\n", "", ("omarchysetup",)),
    "auth lookup": (auth, '"lookup", *attributes],\n                env=child_environment(),',
                    '"lookup", *attributes],', ("auth",)),
    "auth store": (auth, "                input=value,\n                env=child_environment(),",
                   "                input=value,", ("auth",)),
}
FLOWS = {"app": (app_problems, "app_stubs"), "plasma": (plasma_problems, "plasma_stubs"),
         "secret service": (keyring_problems, "app_stubs"), "secretkey": (secretkey_problems, "app_stubs"),
         "walletkey": (walletkey_problems, "plasma_stubs"), "promptstore": (promptstore_problems, "library"),
         "promptstore app": (promptstore_app_problems, "library"), "omarchysetup": (omarchysetup_problems, "omarchy")}


def _mutant_copy(module, old, new):
    copy = mutant(module, old, new)
    return _copy(copy) if module is vault else copy


@pytest.mark.parametrize("name,flow", [(name, flow) for name in sorted(CALL_SITE_MUTATIONS)
                                       for flow in CALL_SITE_MUTATIONS[name][3]])
def test_proof_the_call_site_strip_catches(request, monkeypatch, name, flow):
    module, old, new, _ = CALL_SITE_MUTATIONS[name]
    if flow == "auth":
        found = auth_problems(mutant(module, old, new), monkeypatch)
        assert found and all("no env" in line for line in found)
        return
    problems, fixture = FLOWS[flow]
    stubs = request.getfixturevalue(fixture)  # First: _copy takes what the stubs patched on vault.
    found = problems(_mutant_copy(module, old, new), stubs, monkeypatch)
    # Red through a leak only: every step still succeeded and every expected child ran.
    assert found and all(LEAK in line for line in found)


def test_proof_the_strip_itself_is_tested():
    copy = mutant(childenv, "if not key.startswith(PREFIX)}", "}")
    assert copy.child_environment(STRIP_CASES) != STRIPPED
