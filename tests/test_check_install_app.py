"""packaging/check-install-app.sh: the installed hearthwire-hyprland, as the release checks it (task 017 A).

The script runs against a staged tree here (``--root``), the way it runs
against / in a fresh Arch container. The two binaries are real ELF files
compiled per case with the system C compiler, so the hardening checks read
what a linker really wrote: each case leaves out one flag and the script
must fail on it. Two system boundaries are stood in for, on PATH: ``stat``
reports the owner as root (the tree belongs to the test user), except for
the paths a case names, and ``pacman`` answers from lists (which packages
are installed, which names they provide, their -Qi fields, which files the
app package owns).

Task 025: the helper is inside hearthwire-hyprland, which provides
hearthwire-helper of exactly its own version and conflicts with the
separate package; the file list holds the helper's Python package too.

Task 027: one package per computer. The app also carries the Plasma widget
package's files (the plasmoid, its settings icons, the alert events), so it
provides hearthwire-helper of its own version, conflicts with hearthwire and
hearthwire-helper and replaces hearthwire-helper. It never provides
hearthwire: pacman would then drop the widget package from a transaction
with both and install the app alone instead of refusing the pair
(diagnose-coinstall). The plasmoid's file list comes from the source tree
next to the script, as the package was built from it.
"""

import os
import platform
import shutil
import subprocess
from pathlib import Path

import pytest


ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "packaging" / "check-install-app.sh"
BAR = ROOT / "app" / "omarchy-bar" / "hearthwire-usage"
PLASMOID = ROOT / "plasmoid"
PLUGIN = "io.github.flybytechprog.hearthwire"
VERSION = "1.2.2"
APP = "usr/bin/hearthwire-hyprland"
ASKPASS = "usr/lib/hearthwire-hyprland/hearthwire-askpass"

PROGRAM = r"""
#include <stdio.h>
#include <string.h>
int main(int argc, char **argv)
{
    char line[64];
    /* A size the compiler can't prove: fortified as __snprintf_chk. */
    snprintf(line, sizeof line, "%s %s", NAME, argc > 2 ? argv[2] : VERSION);
    if (argc > 1 && strcmp(argv[1], "--version") == 0) {
        puts(line);
        return 0;
    }
    return 3;
}
"""
X86_64 = platform.machine() == "x86_64"
# The app's hardening (task 017 B); CET only on x86-64, as app/CMakeLists.txt does.
HARDENED = ["-O2", "-U_FORTIFY_SOURCE", "-D_FORTIFY_SOURCE=3", "-fstack-protector-strong", "-fstack-clash-protection",
            "-fPIE", "-pie", "-Wl,-z,relro", "-Wl,-z,now"] + (["-fcf-protection"] if X86_64 else [])
# One hardening defect each, as the linker or compiler leaves it.
VARIANTS = {
    "hardened": HARDENED,
    # Only check_install.py --hardened (security-f I1) reads these three.
    "execstack": HARDENED + ["-Wl,-z,execstack"],
    "nossp": [flag for flag in HARDENED if flag != "-fstack-protector-strong"] + ["-fno-stack-protector"],
    "nocet": [flag for flag in HARDENED if flag != "-fcf-protection"] + ["-fcf-protection=none"],
    "lazy": [flag for flag in HARDENED if flag != "-Wl,-z,now"] + ["-Wl,-z,lazy"],
    "norelro": [flag for flag in HARDENED if flag != "-Wl,-z,relro"] + ["-Wl,-z,norelro"],
    "nopie": [flag for flag in HARDENED if flag not in ("-fPIE", "-pie")] + ["-fno-PIE", "-no-pie"],
    "rpath": HARDENED + ["-Wl,-rpath,/opt/hw", "-Wl,--disable-new-dtags"],
    "runpath": HARDENED + ["-Wl,-rpath,/opt/hw", "-Wl,--enable-new-dtags"],
    "unfortified": [flag for flag in HARDENED if "FORTIFY" not in flag and flag != "-O2"]
    + ["-O0", "-U_FORTIFY_SOURCE"],
}

EXPECTED_LIST = """/usr/
/usr/bin/
/usr/bin/hearthwire
/usr/bin/hearthwire-hyprland
/usr/lib/
/usr/lib/hearthwire-hyprland/
/usr/lib/hearthwire-hyprland/hearthwire-askpass
/usr/share/
/usr/share/applications/
/usr/share/applications/hearthwire-hyprland.desktop
/usr/share/doc/
/usr/share/doc/hearthwire-hyprland/
/usr/share/doc/hearthwire-hyprland/README.md
/usr/share/hearthwire-hyprland/
/usr/share/hearthwire-hyprland/omarchy-bar/
/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/
/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/BarLogic.js
/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/BarWidget.qml
/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/manifest.json
/usr/share/icons/
/usr/share/icons/hicolor/
/usr/share/icons/hicolor/scalable/
/usr/share/icons/hicolor/scalable/apps/
/usr/share/icons/hicolor/scalable/apps/hearthwire-settings-ai.svg
/usr/share/icons/hicolor/scalable/apps/hearthwire-settings-chat.svg
/usr/share/icons/hicolor/scalable/apps/hearthwire-settings-general.svg
/usr/share/icons/hicolor/scalable/apps/hearthwire.svg
/usr/share/knotifications6/
/usr/share/knotifications6/hearthwire.notifyrc
/usr/share/licenses/
/usr/share/licenses/hearthwire-hyprland/
/usr/share/licenses/hearthwire-hyprland/LICENSE
/usr/share/plasma/
/usr/share/plasma/plasmoids/
"""
# The plasmoid as the package installs it (cp -r plasmoid/.): every folder and file of plasmoid/.
PLASMOID_PREFIX = f"/usr/share/plasma/plasmoids/{PLUGIN}/"


def _plasmoid_list():
    lines = [PLASMOID_PREFIX]
    for folder, folders, files in os.walk(PLASMOID):
        relative = os.path.relpath(folder, PLASMOID)
        base = PLASMOID_PREFIX if relative == "." else f"{PLASMOID_PREFIX}{relative}/"
        lines += [f"{base}{name}/" for name in folders] + [f"{base}{name}" for name in files]
    return "".join(line + "\n" for line in sorted(lines))


PLASMOID_LIST = _plasmoid_list()
# The helper's Python package, as python -m installer lays it out (a sample of its modules).
PYTHON = "/usr/lib/python3.14/"
PYTHON_LIST = "".join(PYTHON + line + "\n" for line in (
    "", "site-packages/", "site-packages/hearthwire/", "site-packages/hearthwire/__init__.py",
    "site-packages/hearthwire/__main__.py", "site-packages/hearthwire/cli.py", "site-packages/hearthwire/core/",
    "site-packages/hearthwire/core/__init__.py", "site-packages/hearthwire/__pycache__/",
    "site-packages/hearthwire/__pycache__/cli.cpython-314.pyc", f"site-packages/hearthwire-{VERSION}.dist-info/",
    f"site-packages/hearthwire-{VERSION}.dist-info/METADATA", f"site-packages/hearthwire-{VERSION}.dist-info/RECORD",
    f"site-packages/hearthwire-{VERSION}.dist-info/entry_points.txt"))
INSTALLED = f"hearthwire-hyprland {VERSION}-1\n"
PROVIDES = "hearthwire-helper hearthwire-hyprland\n"
INFO = f"""Name            : hearthwire-hyprland
Version         : {VERSION}-1
Provides        : hearthwire-helper={VERSION}-1
Depends On      : python>=3.14  hicolor-icon-theme  qt6-base>=6.12  qt6-declarative>=6.12  qt6-wayland>=6.12  qt6-svg>=6.12  qt6-webengine>=6.12
Conflicts With  : hearthwire  hearthwire-helper
Replaces        : hearthwire-helper
"""

STAT_STAND_IN = """#!/bin/sh
# Test stand-in: the real stat, with the owner shown as root (0) unless the
# last argument is a line of $HW_TEST_NOT_ROOT.
for last in "$@"; do :; done
out=$(/usr/bin/stat "$@") || exit $?
if printf '%s\\n' "$HW_TEST_NOT_ROOT" | /usr/bin/grep -Fqx -- "$last"; then
    printf '%s\\n' "$out"
else
    printf '%s\\n' "$out" | /usr/bin/sed 's/^[0-9]*/0/'
fi
"""
PACMAN_STAND_IN = """#!/bin/sh
# Test stand-in for pacman's queries: -Q NAME, -Qq NAME, -Qi NAME and -Qlq NAME.
# As pacman does, a name no package has answers with the package providing it.
line() {
    /usr/bin/grep "^$1 " "$HW_TEST_PACKAGES" && return 0
    provider=$(/usr/bin/sed -n "s/^$1 //p" "$HW_TEST_PROVIDES")
    [ -n "$provider" ] && /usr/bin/grep "^$provider " "$HW_TEST_PACKAGES"
}
case "$1" in
    -Q | -Qq)
        found=$(line "$2") || {
            echo "error: package '$2' was not found" >&2
            exit 1
        }
        if [ "$1" = -Qq ]; then printf '%s\\n' "${found%% *}"; else printf '%s\\n' "$found"; fi
        ;;
    -Qi)
        [ "$2" = hearthwire-hyprland ] && line "$2" >/dev/null || exit 1
        /usr/bin/cat "$HW_TEST_INFO"
        ;;
    -Qlq)
        [ "$2" = hearthwire-hyprland ] || exit 1
        /usr/bin/cat "$HW_TEST_FILELIST"
        ;;
    *) exit 2 ;;
esac
"""


@pytest.fixture(scope="module")
def binaries(tmp_path_factory):
    compiler = shutil.which("cc", path="/usr/bin:/bin") or shutil.which("gcc", path="/usr/bin:/bin")
    readelf = shutil.which("readelf", path="/usr/bin:/bin")
    if compiler is None or readelf is None:
        pytest.skip("no C compiler or readelf")
    folder = tmp_path_factory.mktemp("elf")
    source = folder / "program.c"
    source.write_text(PROGRAM, encoding="utf-8")
    return _Binaries(compiler, source, folder)


class _Binaries:
    """binaries[variant, program]: the compiled file, built on first use (each xdist worker builds only its own)."""

    def __init__(self, compiler, source, folder):
        self.compiler, self.source, self.folder, self.built = compiler, source, folder, {}

    def __getitem__(self, key):
        if key not in self.built:
            name, program = key
            output = self.folder / f"{name}-{program}"
            subprocess.run([self.compiler, *VARIANTS[name], f'-DNAME="{program}"', f'-DVERSION="{VERSION}"', "-o",
                            str(output), str(self.source)], check=True, capture_output=True, timeout=120,
                           env={"PATH": "/usr/bin:/bin", "LANG": "C"})
            self.built[key] = output
        return self.built[key]


def _file(root, relative, mode, data=b"x\n", source=None):
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    if source is not None:
        shutil.copyfile(source, path)
    else:
        path.write_bytes(data)
    path.chmod(mode)
    return path


@pytest.fixture
def system(tmp_path, binaries):
    """A staged install that passes, and a run() that checks it."""
    root = tmp_path / "root"
    root.mkdir(mode=0o755)
    _file(root, APP, 0o755, source=binaries["hardened", "hearthwire-hyprland"])
    _file(root, ASKPASS, 0o755, source=binaries["hardened", "hearthwire-askpass"])
    _file(root, "usr/share/applications/hearthwire-hyprland.desktop", 0o644)
    for path in sorted(BAR.iterdir()):
        _file(root, f"usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/{path.name}", 0o644)
    _file(root, "usr/share/licenses/hearthwire-hyprland/LICENSE", 0o644)
    _file(root, "usr/share/doc/hearthwire-hyprland/README.md", 0o644)
    _file(root, "usr/share/icons/hicolor/scalable/apps/hearthwire.svg", 0o644)
    _file(root, "usr/bin/hearthwire", 0o755)
    # The widget package's files the app carries (task 027).
    for page in ("general", "ai", "chat"):
        _file(root, f"usr/share/icons/hicolor/scalable/apps/hearthwire-settings-{page}.svg", 0o644)
    _file(root, "usr/share/knotifications6/hearthwire.notifyrc", 0o644)
    shutil.copytree(PLASMOID, root / PLASMOID_PREFIX.strip("/"))
    for path in (root / PLASMOID_PREFIX.strip("/")).rglob("*"):
        path.chmod(0o755 if path.is_dir() else 0o644)
    for folder in [root, *root.rglob("*")]:
        if folder.is_dir():
            folder.chmod(0o755)
    bin_folder = tmp_path / "stand-ins"
    bin_folder.mkdir()
    for name, text in (("stat", STAT_STAND_IN), ("pacman", PACMAN_STAND_IN)):
        (bin_folder / name).write_text(text, encoding="utf-8")
        (bin_folder / name).chmod(0o755)
    packages = tmp_path / "packages"
    packages.write_text(INSTALLED, encoding="utf-8")
    provides = tmp_path / "provides"
    provides.write_text(PROVIDES, encoding="utf-8")
    info = tmp_path / "info"
    info.write_text(INFO, encoding="utf-8")
    filelist = tmp_path / "filelist"
    filelist.write_text(EXPECTED_LIST + PLASMOID_LIST + PYTHON_LIST, encoding="utf-8")

    def run(not_root=()):
        env = {"PATH": f"{bin_folder}:/usr/bin:/bin", "LANG": "C.UTF-8", "HOME": str(tmp_path), "TMPDIR": str(tmp_path),
               "HW_TEST_PACKAGES": str(packages), "HW_TEST_FILELIST": str(filelist),
               "HW_TEST_PROVIDES": str(provides), "HW_TEST_INFO": str(info),
               "HW_TEST_NOT_ROOT": "\n".join(str(root / relative) if relative else str(root)
                                             for relative in not_root)}
        return subprocess.run(["sh", str(SCRIPT), "--root", str(root), VERSION], capture_output=True, text=True,
                              timeout=120, env=env, check=False)

    return root, packages, filelist, run


def _failures(completed):
    return [line for line in completed.stderr.splitlines() if line.startswith("FAIL: ")]


def test_a_good_install_passes(system):
    completed = system[3]()
    assert completed.returncode == 0, completed.stderr
    assert _failures(completed) == []
    assert f"hearthwire-hyprland {VERSION} is installed correctly." in completed.stdout


def test_the_bar_files_the_script_expects_are_the_apps():
    text = SCRIPT.read_text(encoding="utf-8")
    listed = sorted(line.rsplit("/", 1)[1] for line in EXPECTED_LIST.splitlines()
                    if "/hearthwire-usage/" in line and not line.endswith("/"))
    assert listed == sorted(path.name for path in BAR.iterdir())
    # The script's own list is the one these tests feed its pacman.
    block = text.split('    expected="', 1)[1].split('"', 1)[0]
    assert block + "\n" == EXPECTED_LIST


# --- must-fail proofs (security rows) ------------------------------------------------------------


@pytest.mark.parametrize(("relative", "mode", "expected"), [
    (ASKPASS, 0o775, "/usr/lib/hearthwire-hyprland/hearthwire-askpass: mode 775"),
    (ASKPASS, 0o4755, "/usr/lib/hearthwire-hyprland/hearthwire-askpass: mode 4755"),
    (ASKPASS, 0o700, "/usr/lib/hearthwire-hyprland/hearthwire-askpass: mode 700"),
    ("usr/lib/hearthwire-hyprland", 0o775, "/usr/lib/hearthwire-hyprland: mode 775"),
    ("usr/lib", 0o757, "/usr/lib: writable by group or others"),
    ("usr", 0o775, "/usr: writable by group or others"),
    ("", 0o777, "/: writable by group or others"),
    (APP, 0o775, "/usr/bin/hearthwire-hyprland: mode 775"),
    ("usr/share/applications/hearthwire-hyprland.desktop", 0o664, "hearthwire-hyprland.desktop: mode 664"),
    ("usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/BarWidget.qml", 0o666, "BarWidget.qml: mode 666"),
    ("usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage", 0o775, "hearthwire-usage: mode 775"),
])
def test_a_wrong_mode_fails(system, relative, mode, expected):
    root, _, _, run = system
    (root / relative).chmod(mode)
    completed = run()
    assert completed.returncode == 1
    assert any(expected in line for line in _failures(completed)), completed.stderr


@pytest.mark.parametrize(("relative", "expected"), [
    (ASKPASS, "/usr/lib/hearthwire-hyprland/hearthwire-askpass: owner 1"),
    ("usr/lib/hearthwire-hyprland", "/usr/lib/hearthwire-hyprland: owner 1"),
    ("usr/lib", "/usr/lib: owner 1"),
    ("usr", "/usr: owner 1"),
    ("", "/: owner 1"),
    (APP, "/usr/bin/hearthwire-hyprland: owner 1"),
])
def test_an_owner_other_than_root_fails(system, relative, expected):
    if os.geteuid() == 0:
        pytest.skip("running as root: every staged file is root's")
    completed = system[3](not_root=[relative])
    assert completed.returncode == 1
    # "owner 1..." : the test user's uid, whatever it is, never 0.
    assert any(expected in line for line in _failures(completed)), completed.stderr


def test_a_symlinked_askpass_fails(system, binaries):
    root, _, _, run = system
    askpass = root / ASKPASS
    real = root / "usr" / "lib" / "hearthwire-hyprland" / "real-askpass"
    askpass.rename(real)
    askpass.symlink_to(real)
    completed = run()
    assert completed.returncode == 1
    assert any("hearthwire-askpass: a symbolic link, expected a regular file" in line
               for line in _failures(completed)), completed.stderr


def test_a_missing_askpass_fails(system):
    root, _, _, run = system
    (root / ASKPASS).unlink()
    completed = run()
    assert completed.returncode == 1
    assert any("missing /usr/lib/hearthwire-hyprland/hearthwire-askpass" in line for line in _failures(completed))


@pytest.mark.parametrize(("variant", "expected"), [
    ("lazy", "no immediate binding (FLAGS_1 NOW)"),
    ("norelro", "no GNU_RELRO segment"),
    ("nopie", "not a PIE"),
    ("rpath", "has an RPATH or RUNPATH"),
    ("runpath", "has an RPATH or RUNPATH"),
    ("unfortified", "no fortified __*_chk import"),
])
@pytest.mark.parametrize("program", ["hearthwire-hyprland", "hearthwire-askpass"])
def test_each_missing_hardening_fails(system, binaries, variant, expected, program):
    root, _, _, run = system
    relative = APP if program == "hearthwire-hyprland" else ASKPASS
    shutil.copyfile(binaries[variant, program], root / relative)
    (root / relative).chmod(0o755)
    completed = run()
    assert completed.returncode == 1
    assert any(f"/{relative}: {expected}" in line for line in _failures(completed)), completed.stderr


def test_a_good_install_passes_the_apps_own_hardening_check(system):
    completed = system[3]()
    assert "ok: check_install.py --hardened: both binaries" in completed.stdout, completed.stdout + completed.stderr


# Security-f I1: the defects only app/tests/check_install.py --hardened reads (its messages name the file).
FULL_CHECK = [
    ("execstack", "no GNU_STACK segment, or the stack is executable"),
    ("nossp", "no __stack_chk_fail import (no stack protector)"),
    ("lazy", "not linked with immediate binding"),
    ("unfortified", "no fortified __*_chk import (no _FORTIFY_SOURCE)"),
]
if X86_64:
    FULL_CHECK.append(("nocet", "no IBT and SHSTK property (-fcf-protection)"))


@pytest.mark.parametrize(("variant", "expected"), FULL_CHECK, ids=[variant for variant, _ in FULL_CHECK])
@pytest.mark.parametrize("program", ["hearthwire-hyprland", "hearthwire-askpass"])
def test_the_apps_own_hardening_check_runs_on_both_binaries(system, binaries, variant, expected, program):
    root, _, _, run = system
    relative = APP if program == "hearthwire-hyprland" else ASKPASS
    shutil.copyfile(binaries[variant, program], root / relative)
    (root / relative).chmod(0o755)
    completed = run()
    assert completed.returncode == 1
    assert any(line.startswith(f"FAIL: check_install.py --hardened: {program}: {expected}")
               for line in _failures(completed)), completed.stderr


def test_a_missing_hardening_checker_fails(tmp_path, system):
    # The script finds check_install.py next to itself in the source tree; a copy without it must fail.
    root, packages, filelist, run = system
    copy = tmp_path / "tree" / "packaging"
    copy.mkdir(parents=True)
    shutil.copyfile(SCRIPT, copy / SCRIPT.name)
    env = {"PATH": f"{tmp_path / 'stand-ins'}:/usr/bin:/bin", "LANG": "C.UTF-8", "HOME": str(tmp_path),
           "TMPDIR": str(tmp_path), "HW_TEST_PACKAGES": str(packages), "HW_TEST_FILELIST": str(filelist),
           "HW_TEST_PROVIDES": str(tmp_path / "provides"), "HW_TEST_INFO": str(tmp_path / "info"),
           "HW_TEST_NOT_ROOT": ""}
    completed = subprocess.run(["sh", str(copy / SCRIPT.name), "--root", str(root), VERSION], capture_output=True,
                               text=True, timeout=120, env=env, check=False)
    assert completed.returncode == 1
    assert "FAIL: app/tests/check_install.py not found next to this script" in completed.stderr.splitlines()


@pytest.mark.parametrize("package", ["plasma-workspace", "libplasma", "kirigami"])
def test_a_plasma_package_alongside_fails(system, package):
    _, packages, _, run = system
    packages.write_text(INSTALLED + f"{package} 6.6.0-1\n", encoding="utf-8")
    completed = run()
    assert completed.returncode == 1
    assert any(f"{package} is installed" in line for line in _failures(completed))


@pytest.mark.parametrize(("installed", "expected"), [
    # A separate helper package next to the app (the conflict should never allow it).
    ("hearthwire-hyprland 1.2.2-1\nhearthwire-helper 1.2.2-1\n",
     "hearthwire-helper is 'hearthwire-helper', expected hearthwire-hyprland"),
    ("hearthwire-hyprland 1.1.0-1\n", "hearthwire-hyprland is 'hearthwire-hyprland 1.1.0-1'"),
    ("hearthwire-helper 1.2.2-1\n", "hearthwire-hyprland is not installed"),
])
def test_the_packages_must_be_this_version(system, installed, expected):
    _, packages, _, run = system
    packages.write_text(installed, encoding="utf-8")
    completed = run()
    assert completed.returncode == 1
    assert any(expected in line for line in _failures(completed)), completed.stderr


@pytest.mark.parametrize(("change", "expected"), [
    (lambda text: text + "/usr/lib/hearthwire-hyprland/tst_askpass\n", "+/usr/lib/hearthwire-hyprland/tst_askpass"),
    (lambda text: text + "/usr/share/hearthwire-hyprland/planted/\n", "+/usr/share/hearthwire-hyprland/planted/"),
    (lambda text: text.replace("/usr/share/doc/hearthwire-hyprland/README.md\n", ""),
     "-/usr/share/doc/hearthwire-hyprland/README.md"),
])
def test_a_file_list_other_than_the_contract_fails(system, change, expected):
    _, _, filelist, run = system
    filelist.write_text(change(EXPECTED_LIST + PLASMOID_LIST + PYTHON_LIST), encoding="utf-8")
    completed = run()
    assert completed.returncode == 1
    assert any(expected in line for line in _failures(completed)), completed.stderr


# --- task 025: the helper inside the app package ---------------------------------------------------


@pytest.mark.parametrize(("field", "value", "expected"), [
    # Never hearthwire (diagnose-coinstall).
    ("Provides", "hearthwire=1.2.2-1  hearthwire-helper=1.2.2-1", "Provides is 'hearthwire=1.2.2-1  "
     "hearthwire-helper=1.2.2-1', expected 'hearthwire-helper=1.2.2-1'"),
    ("Provides", "hearthwire-helper=1.2.2-1  hearthwire", "Provides is 'hearthwire-helper=1.2.2-1  hearthwire', expected"),
    ("Provides", "hearthwire-helper", "Provides is 'hearthwire-helper', expected"),
    ("Provides", "hearthwire-helper=1.2.2", "Provides is 'hearthwire-helper=1.2.2', expected"),
    ("Provides", "hearthwire-helper=1.2.1-1", "Provides is 'hearthwire-helper=1.2.1-1', expected"),
    ("Provides", "None", "Provides is 'None', expected"),
    ("Conflicts With", "None", "Conflicts With is 'None', expected 'hearthwire  hearthwire-helper'"),
    ("Conflicts With", "hearthwire-helper", "Conflicts With is 'hearthwire-helper', expected"),
    ("Conflicts With", "hearthwire", "Conflicts With is 'hearthwire', expected"),
    ("Replaces", "None", "Replaces is 'None', expected 'hearthwire-helper'"),
    ("Replaces", "hearthwire  hearthwire-helper", "Replaces is 'hearthwire  hearthwire-helper', expected"),
])
def test_the_relations_must_be_exactly_the_widgets_and_the_helpers(system, tmp_path, field, value, expected):
    run = system[3]
    lines = [f"{field:<16}: {value}" if line.startswith(field + " ") else line for line in INFO.splitlines()]
    (tmp_path / "info").write_text("\n".join(lines) + "\n", encoding="utf-8")
    completed = run()
    assert completed.returncode == 1
    assert any(expected in line for line in _failures(completed)), completed.stderr


def test_the_helper_name_must_resolve_to_the_app(system, tmp_path):
    # pacman finds no package of that name and no provider.
    (tmp_path / "provides").write_text("", encoding="utf-8")
    completed = system[3]()
    assert completed.returncode == 1
    assert any("hearthwire-helper is '', expected hearthwire-hyprland" in line
               for line in _failures(completed)), completed.stderr


def test_the_widget_name_must_not_resolve_to_the_app(system, tmp_path):
    # The app providing hearthwire: pacman answers the name with the app (diagnose-coinstall).
    (tmp_path / "provides").write_text(PROVIDES + "hearthwire hearthwire-hyprland\n", encoding="utf-8")
    completed = system[3]()
    assert completed.returncode == 1
    assert any("hearthwire is 'hearthwire-hyprland', expected no package (one package per computer)" in line
               for line in _failures(completed)), completed.stderr


def test_a_separate_widget_package_next_to_the_app_fails(system):
    # The conflict should never allow it: pacman then answers the name with the widget package itself.
    _, packages, _, run = system
    packages.write_text(INSTALLED + f"hearthwire {VERSION}-1\n", encoding="utf-8")
    completed = run()
    assert completed.returncode == 1
    assert any("hearthwire is 'hearthwire', expected no package (one package per computer)" in line
               for line in _failures(completed)), completed.stderr


# --- task 027: the widget package's files inside the app package ------------------------------------


@pytest.mark.parametrize(("change", "expected"), [
    (lambda text: text.replace(PLASMOID_PREFIX + "metadata.json\n", ""), f"-{PLASMOID_PREFIX}metadata.json"),
    (lambda text: text.replace(PLASMOID_PREFIX + "contents/ui/main.qml\n", ""),
     f"-{PLASMOID_PREFIX}contents/ui/main.qml"),
    (lambda text: text + PLASMOID_PREFIX + "contents/ui/planted.qml\n", f"+{PLASMOID_PREFIX}contents/ui/planted.qml"),
    (lambda text: text.replace("/usr/share/knotifications6/hearthwire.notifyrc\n", ""),
     "-/usr/share/knotifications6/hearthwire.notifyrc"),
    (lambda text: text.replace("/usr/share/icons/hicolor/scalable/apps/hearthwire-settings-chat.svg\n", ""),
     "-/usr/share/icons/hicolor/scalable/apps/hearthwire-settings-chat.svg"),
    (lambda text: text + "/usr/share/plasma/plasmoids/io.github.flybytechprog.other/\n",
     "+/usr/share/plasma/plasmoids/io.github.flybytechprog.other/"),
])
def test_a_widget_file_list_other_than_the_source_trees_fails(system, change, expected):
    _, _, filelist, run = system
    text = change(EXPECTED_LIST + PLASMOID_LIST + PYTHON_LIST)
    assert text != EXPECTED_LIST + PLASMOID_LIST + PYTHON_LIST
    filelist.write_text(text, encoding="utf-8")
    completed = run()
    assert completed.returncode == 1
    assert any(expected in line for line in _failures(completed)), completed.stderr


@pytest.mark.parametrize(("relative", "mode", "expected"), [
    (PLASMOID_PREFIX.strip("/") + "/metadata.json", 0o664, "metadata.json: mode 664"),
    (PLASMOID_PREFIX.strip("/") + "/contents/ui/main.qml", 0o666, "main.qml: mode 666"),
    (PLASMOID_PREFIX.strip("/") + "/contents/ui", 0o775, "contents/ui: mode 775"),
    (PLASMOID_PREFIX.strip("/"), 0o777, f"{PLUGIN}: mode 777"),
    ("usr/share/knotifications6/hearthwire.notifyrc", 0o664, "hearthwire.notifyrc: mode 664"),
    ("usr/share/icons/hicolor/scalable/apps/hearthwire-settings-ai.svg", 0o666, "hearthwire-settings-ai.svg: mode 666"),
])
def test_a_wrong_widget_file_mode_fails(system, relative, mode, expected):
    root, _, _, run = system
    (root / relative).chmod(mode)
    completed = run()
    assert completed.returncode == 1
    assert any(expected in line for line in _failures(completed)), completed.stderr


def test_a_missing_plasmoid_file_fails(system):
    root, _, _, run = system
    (root / PLASMOID_PREFIX.strip("/") / "contents" / "config" / "main.xml").unlink()
    completed = run()
    assert completed.returncode == 1
    assert any(f"missing {PLASMOID_PREFIX}contents/config/main.xml" == line.removeprefix("FAIL: ")
               for line in _failures(completed)), completed.stderr


def test_a_missing_plasmoid_source_fails(tmp_path, system):
    # The plasmoid's file list comes from the source tree next to the script; a copy without it must fail.
    root, packages, filelist, run = system
    tree = tmp_path / "tree"
    (tree / "packaging").mkdir(parents=True)
    shutil.copyfile(SCRIPT, tree / "packaging" / SCRIPT.name)
    shutil.copytree(ROOT / "app" / "tests", tree / "app" / "tests")
    env = {"PATH": f"{tmp_path / 'stand-ins'}:/usr/bin:/bin", "LANG": "C.UTF-8", "HOME": str(tmp_path),
           "TMPDIR": str(tmp_path), "HW_TEST_PACKAGES": str(packages), "HW_TEST_FILELIST": str(filelist),
           "HW_TEST_PROVIDES": str(tmp_path / "provides"), "HW_TEST_INFO": str(tmp_path / "info"),
           "HW_TEST_NOT_ROOT": ""}
    completed = subprocess.run(["sh", str(tree / "packaging" / SCRIPT.name), "--root", str(root), VERSION],
                               capture_output=True, text=True, timeout=120, env=env, check=False)
    assert completed.returncode == 1
    assert "FAIL: plasmoid/ not found next to this script" in completed.stderr.splitlines()


@pytest.mark.parametrize(("change", "expected"), [
    # Something next to the helper in site-packages, or a file outside it in the Python folder.
    (lambda text: text + PYTHON + "site-packages/evil.pth\n", "+/usr/lib/python3.14/site-packages/evil.pth"),
    (lambda text: text + PYTHON + "site-packages/hearthwire_extra/x.py\n",
     "+/usr/lib/python3.14/site-packages/hearthwire_extra/x.py"),
    (lambda text: text + PYTHON + "x.py\n", "+/usr/lib/python3.14/x.py"),
    # The dist-info of another version.
    (lambda text: text.replace(f"hearthwire-{VERSION}.dist-info", "hearthwire-1.2.1.dist-info"),
     "+/usr/lib/python3.14/site-packages/hearthwire-1.2.1.dist-info/"),
    # The modules the helper can't run without.
    (lambda text: text.replace(PYTHON + "site-packages/hearthwire/__init__.py\n", ""),
     "-/usr/lib/python3.14/site-packages/hearthwire/__init__.py"),
    (lambda text: text.replace(PYTHON + "site-packages/hearthwire/__main__.py\n", ""),
     "-/usr/lib/python3.14/site-packages/hearthwire/__main__.py"),
    (lambda text: text.replace(PYTHON_LIST, ""), "no helper Python package in the file list"),
    (lambda text: text + PYTHON_LIST.replace("python3.14", "python3.13"), "more than one Python folder"),
    # The helper's command or the icon left out of the package.
    (lambda text: text.replace("/usr/bin/hearthwire\n", ""), "-/usr/bin/hearthwire"),
    (lambda text: text.replace("/usr/share/icons/hicolor/scalable/apps/hearthwire.svg\n", ""),
     "-/usr/share/icons/hicolor/scalable/apps/hearthwire.svg"),
])
def test_a_helper_file_list_other_than_the_contract_fails(system, change, expected):
    _, _, filelist, run = system
    text = change(EXPECTED_LIST + PLASMOID_LIST + PYTHON_LIST)
    assert text != EXPECTED_LIST + PLASMOID_LIST + PYTHON_LIST
    filelist.write_text(text, encoding="utf-8")
    completed = run()
    assert completed.returncode == 1
    assert any(expected in line for line in _failures(completed)), completed.stderr


@pytest.mark.parametrize(("relative", "mode", "expected"), [
    ("usr/bin/hearthwire", 0o775, "/usr/bin/hearthwire: mode 775"),
    ("usr/share/icons/hicolor/scalable/apps/hearthwire.svg", 0o666, "hearthwire.svg: mode 666"),
])
def test_a_wrong_helper_mode_fails(system, relative, mode, expected):
    root, _, _, run = system
    (root / relative).chmod(mode)
    completed = run()
    assert completed.returncode == 1
    assert any(expected in line for line in _failures(completed)), completed.stderr


def test_a_missing_helper_command_fails(system):
    root, _, _, run = system
    (root / "usr/bin/hearthwire").unlink()
    completed = run()
    assert completed.returncode == 1
    assert any("missing /usr/bin/hearthwire" == line.removeprefix("FAIL: ") for line in _failures(completed))


def test_a_wrong_version_answer_fails(system, binaries, tmp_path):
    root, _, _, run = system
    # The same hardened program, answering another version.
    compiler = shutil.which("cc", path="/usr/bin:/bin") or shutil.which("gcc", path="/usr/bin:/bin")
    source = tmp_path / "old.c"
    source.write_text(PROGRAM, encoding="utf-8")
    subprocess.run([compiler, *HARDENED, '-DNAME="hearthwire-hyprland"', '-DVERSION="1.1.0"', "-o",
                    str(root / APP), str(source)], check=True, capture_output=True, timeout=120,
                   env={"PATH": "/usr/bin:/bin", "LANG": "C"})
    completed = run()
    assert completed.returncode == 1
    assert any("--version said 'hearthwire-hyprland 1.1.0'" in line for line in _failures(completed)), completed.stderr


def test_the_helpers_icon_must_be_there(system):
    root, _, _, run = system
    (root / "usr/share/icons/hicolor/scalable/apps/hearthwire.svg").unlink()
    completed = run()
    assert completed.returncode == 1
    assert any("hearthwire.svg" in line for line in _failures(completed))


def test_usage_errors_exit_2():
    for arguments in ([], ["--root"], ["1.2.1", "extra"], ["--root", "/x"]):
        completed = subprocess.run(["sh", str(SCRIPT), *arguments], capture_output=True, text=True, timeout=30,
                                   env={"PATH": "/usr/bin:/bin"}, check=False)
        assert completed.returncode == 2, arguments
