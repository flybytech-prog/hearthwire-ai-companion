"""Checks the app's install layout and .desktop file (task 012 R3.3).

  check_install.py --stage DIR      DIR (a DESTDIR staging of
                                    `cmake --install --prefix /usr`) holds
                                    exactly usr/bin/hearthwire-hyprland (0755),
                                    usr/lib/hearthwire-hyprland/
                                    hearthwire-askpass (0755) and
                                    usr/share/applications/
                                    hearthwire-hyprland.desktop (0644), and
                                    every folder it made is 0755 (the helper
                                    refuses a group/other-writable folder
                                    above the askpass binary)
  check_install.py --cmakelists FILE
                                    app/CMakeLists.txt installs
                                    hearthwire-askpass by exactly one rule,
                                    to the literal lib/hearthwire-hyprland
                                    (never CMAKE_INSTALL_LIBDIR, which is
                                    lib64 on some systems), 0755 (task 013 P2),
                                    and hardens everything it builds before
                                    the first target (task 017 B): PIE
                                    (checked), -U/-D_FORTIFY_SOURCE=3
                                    (optimized builds only), stack protector,
                                    stack clash protection, -fcf-protection
                                    on x86, -z relro -z now; the QML debugger
                                    pinned OFF on both binaries and
                                    QT_QML_DEBUG nowhere (review-4-security
                                    Info 4/5)
  check_install.py --self-test-cmakelists FILE
                                    FILE passes --cmakelists, and each of
                                    its mutations (one per hardening flag)
                                    fails it (the must-fail proof)
  check_install.py --desktop FILE   the .desktop file's keys (the fallback
                                    when desktop-file-validate is missing)
  check_install.py --readelf READELF --runpath FILE...
                                    no RPATH/RUNPATH entry of the ELF files
                                    is empty, relative or uses $ORIGIN (or
                                    any other $ token); --stage with
                                    --readelf checks the staged binary too
                                    (review-6-security LOW-1)
  check_install.py --readelf READELF --bindnow FILE...
                                    the ELF files are linked with immediate
                                    binding (BIND_NOW or FLAGS_1 NOW) and a
                                    GNU_RELRO segment
  check_install.py --readelf READELF --hardened [--no-fortify] FILE...
                                    the ELF files are PIEs, bound at start
                                    with RELRO, have no executable stack,
                                    import __stack_chk_fail and (unless
                                    --no-fortify, for builds without the
                                    optimizer) a fortified __*_chk call, and
                                    on x86-64 carry IBT and SHSTK; --stage
                                    with --readelf checks both staged
                                    binaries this way, --no-fortify implied

Run with python3 -I; stdlib only. Exit 0 = good, 1 = a problem (printed).
"""

import argparse
import os
import re
import stat
import subprocess
import sys

APP_ID = "hearthwire-hyprland"
ASKPASS = "usr/lib/hearthwire-hyprland/hearthwire-askpass"
EXPECTED_FILES = {
    "usr/bin/" + APP_ID: 0o755,
    ASKPASS: 0o755,
    "usr/share/applications/" + APP_ID + ".desktop": 0o644,
    # The Omarchy bar plugin (task 015 phase P), copied by the helper into the user's plugin folder.
    "usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/BarLogic.js": 0o644,
    "usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/BarWidget.qml": 0o644,
    "usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/manifest.json": 0o644,
}
EXPECTED_KEYS = {
    "Type": "Application",
    "Name": "Hearthwire",
    "GenericName": "AI usage and chat",
    "Comment": "AI subscription usage and chat sites",
    "Exec": APP_ID,
    "Icon": "hearthwire",
    "Terminal": "false",
    "Categories": "Utility;",
    "StartupNotify": "true",
    "StartupWMClass": APP_ID,
    "SingleMainWindow": "true",
}


RUNPATH_LINE = re.compile(r"\((RPATH|RUNPATH)\)\s+Library (?:rpath|runpath): \[(.*)\]$")


def runpath_problems(entries, kind, name):
    """Problems of one RPATH/RUNPATH value, split on ':'."""
    problems = []
    parts = entries.split(":")
    empty = parts.count("")
    if empty:
        problems.append("%s: %s has %d empty entr%s (the current folder)" % (name, kind, empty, "y" if empty == 1 else "ies"))
    for entry in parts:
        if entry == "":
            continue
        if "$" in entry:
            problems.append("%s: %s entry %r uses a $ token" % (name, kind, entry))
        elif not entry.startswith("/"):
            problems.append("%s: %s entry %r is relative" % (name, kind, entry))
    return problems


def check_runpath(readelf, path):
    name = os.path.basename(path)
    if not os.path.isabs(readelf):
        return ["readelf must be an absolute path"]
    try:
        result = subprocess.run(
            [readelf, "-d", "-W", path],
            stdin=subprocess.DEVNULL,
            capture_output=True,
            env={"LC_ALL": "C", "PATH": "/usr/bin:/bin"},
            timeout=30,
            check=False,
        )
    except (OSError, subprocess.SubprocessError) as error:
        return ["%s: readelf did not run (%s)" % (name, type(error).__name__)]
    output = result.stdout.decode("utf-8", "replace")
    if result.returncode != 0 or "Dynamic section at offset" not in output:
        return ["%s: readelf found no dynamic section (exit %d)" % (name, result.returncode)]
    problems = []
    for line in output.splitlines():
        match = RUNPATH_LINE.search(line.strip())
        if match:
            problems += runpath_problems(match.group(2), match.group(1), name)
        elif "(RPATH)" in line or "(RUNPATH)" in line:
            problems.append("%s: unreadable %s line" % (name, "RPATH/RUNPATH"))
    return problems


def readelf_output(readelf, args, path):
    """readelf's output, or None when it did not run."""
    try:
        result = subprocess.run(
            [readelf] + args + [path],
            stdin=subprocess.DEVNULL,
            capture_output=True,
            env={"LC_ALL": "C", "PATH": "/usr/bin:/bin"},
            timeout=30,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if result.returncode != 0:
        return None
    return result.stdout.decode("utf-8", "replace")


BIND_NOW = re.compile(r"\((?:FLAGS)\)\s+.*\bBIND_NOW\b|\((?:FLAGS_1)\)\s+Flags:.*\bNOW\b")


def check_bindnow(readelf, path):
    """Immediate binding and a RELRO segment (askpass, -Wl,-z,now -Wl,-z,relro)."""
    name = os.path.basename(path)
    if not os.path.isabs(readelf):
        return ["readelf must be an absolute path"]
    dynamic = readelf_output(readelf, ["-d", "-W"], path)
    segments = readelf_output(readelf, ["-l", "-W"], path)
    if dynamic is None or segments is None or "Dynamic section at offset" not in dynamic:
        return ["%s: readelf found no dynamic section" % name]
    problems = []
    if not any(BIND_NOW.search(line.strip()) for line in dynamic.splitlines()):
        problems.append("%s: not linked with immediate binding (no BIND_NOW / FLAGS_1 NOW)" % name)
    if not any(line.split()[:1] == ["GNU_RELRO"] for line in segments.splitlines()):
        problems.append("%s: no GNU_RELRO segment" % name)
    return problems


def check_hardened(readelf, path, fortify=True):
    """The task 017 B hardening, as the linker left it in the ELF file."""
    name = os.path.basename(path)
    if not os.path.isabs(readelf):
        return ["readelf must be an absolute path"]
    header = readelf_output(readelf, ["-h", "-W"], path)
    symbols = readelf_output(readelf, ["--dyn-syms", "-W"], path)
    notes = readelf_output(readelf, ["-n", "-W"], path)
    segments = readelf_output(readelf, ["-l", "-W"], path)
    if header is None or symbols is None or notes is None or segments is None:
        return ["%s: readelf did not run" % name]
    problems = check_bindnow(readelf, path)
    if not re.search(r"^\s*Type:\s+DYN\b", header, re.M):
        problems.append("%s: not a PIE (ELF type is not DYN)" % name)
    stacks = [line.split() for line in segments.splitlines() if line.split()[:1] == ["GNU_STACK"]]
    if len(stacks) != 1 or "E" in "".join(stacks[0][6:-1]):
        problems.append("%s: no GNU_STACK segment, or the stack is executable" % name)
    imports = set(re.findall(r"\bUND\s+(__\w+_chk|__stack_chk_fail)(?=@|\s|$)", symbols, re.M))
    if "__stack_chk_fail" not in imports:
        problems.append("%s: no __stack_chk_fail import (no stack protector)" % name)
    if fortify and not imports - {"__stack_chk_fail"}:
        problems.append("%s: no fortified __*_chk import (no _FORTIFY_SOURCE)" % name)
    if re.search(r"^\s*Machine:\s+Advanced Micro Devices X86-64\s*$", header, re.M):
        features = re.search(r"x86 feature: ([A-Z, ]+)", notes)
        found = set(features.group(1).replace(",", " ").split()) if features else set()
        if not {"IBT", "SHSTK"} <= found:
            problems.append("%s: no IBT and SHSTK property (-fcf-protection), found %s" % (name, sorted(found)))
    return problems


def check_stage(root):
    problems = []
    found = {}
    for folder, dirs, files in os.walk(root):
        for name in files + [d for d in dirs if os.path.islink(os.path.join(folder, d))]:
            path = os.path.join(folder, name)
            info = os.lstat(path)
            found[os.path.relpath(path, root)] = info
        for name in dirs:
            path = os.path.join(folder, name)
            info = os.lstat(path)
            if stat.S_ISDIR(info.st_mode) and stat.S_IMODE(info.st_mode) != 0o755:
                problems.append("folder %s has mode %o, expected 755" % (os.path.relpath(path, root), stat.S_IMODE(info.st_mode)))
    if sorted(found) != sorted(EXPECTED_FILES):
        problems.append("installed files: %s, expected %s" % (sorted(found), sorted(EXPECTED_FILES)))
    for rel, mode in EXPECTED_FILES.items():
        info = found.get(rel)
        if info is None:
            continue
        if not stat.S_ISREG(info.st_mode):
            problems.append("%s is not a regular file" % rel)
        if stat.S_IMODE(info.st_mode) != mode:
            problems.append("%s has mode %o, expected %o" % (rel, stat.S_IMODE(info.st_mode), mode))
    desktop = os.path.join(root, "usr/share/applications/" + APP_ID + ".desktop")
    if os.path.isfile(desktop):
        problems += check_desktop(desktop)
    return problems


ASKPASS_RULE = re.compile(r"install\s*\(\s*TARGETS\s+hearthwire-askpass\b([^)]*)\)")
ASKPASS_RULE_BODY = (
    "RUNTIME DESTINATION lib/hearthwire-hyprland PERMISSIONS OWNER_READ OWNER_WRITE OWNER_EXECUTE "
    "GROUP_READ GROUP_EXECUTE WORLD_READ WORLD_EXECUTE"
)


def check_cmakelists(path):
    """The askpass install rule: one, literal lib/hearthwire-hyprland, 0755."""
    with open(path, encoding="utf-8") as handle:
        lines = [line for line in handle.read().splitlines() if not line.lstrip().startswith("#")]
    text = "\n".join(lines)
    problems = []
    rules = ASKPASS_RULE.findall(text)
    if len(rules) != 1:
        return ["%d install rules for hearthwire-askpass, expected 1" % len(rules)]
    body = " ".join(rules[0].split())
    if body != ASKPASS_RULE_BODY:
        problems.append("hearthwire-askpass install rule is %r, expected %r" % (body, ASKPASS_RULE_BODY))
    if "CMAKE_INSTALL_DEFAULT_DIRECTORY_PERMISSIONS" not in text:
        problems.append("CMAKE_INSTALL_DEFAULT_DIRECTORY_PERMISSIONS is not set (folders would follow the umask)")
    return problems + hardening_problems(text)


OPTIMIZED = "$<$<CONFIG:Release,RelWithDebInfo,MinSizeRel>:%s>"
HARDENING_LINES = [
    # (what, the exact command, its arguments as tokens); each at the top level
    # (column 0), once, before the first target is made.
    ("the PIE check", "check_pie_supported", "OUTPUT_VARIABLE hw_pie_output LANGUAGES CXX"),
    ("PIE", "set", "CMAKE_POSITION_INDEPENDENT_CODE ON"),
    ("the compile flags", "add_compile_options", " ".join([
        OPTIMIZED % "-U_FORTIFY_SOURCE", OPTIMIZED % "-D_FORTIFY_SOURCE=3",
        "-fstack-protector-strong", "-fstack-clash-protection"])),
    ("-z relro -z now", "add_link_options", "-Wl,-z,relro -Wl,-z,now"),
]
PIE_GUARD = re.compile(
    r'^if\(NOT CMAKE_CXX_LINK_PIE_SUPPORTED\)\n\s+message\(FATAL_ERROR "[^"\n]*"\)\nendif\(\)$', re.M)
CF_PROTECTION = re.compile(
    r'^if\(CMAKE_SYSTEM_PROCESSOR MATCHES "\^\(x86_64\|AMD64\|i\[3-6\]86\)\$"\)\n'
    r"\s+add_compile_options\(-fcf-protection\)\nendif\(\)$", re.M)
QML_DEBUG_OFF = re.compile(
    r"^set_property\(TARGET hearthwire-hyprland hearthwire-askpass PROPERTY QT_ENABLE_QML_DEBUG OFF\)$", re.M)
FIRST_TARGET = re.compile(r"^\s*(?:qt_add_executable|qt_add_library|qt_add_qml_module|add_executable|add_library)\s*\(", re.M)
WEAKER = re.compile(
    r"\bQT_QML_DEBUG\b|qmljsdebugger|_FORTIFY_SOURCE=[012]\b|-z,lazy|-z,norelro|-z,execstack|-no-pie\b|-fno-PIE"
    r"|-fno-pie\b|-fno-stack-protector|-fno-stack-clash-protection|-fcf-protection=(?:none|return|branch)"
    r"|POSITION_INDEPENDENT_CODE\s+(?:OFF|FALSE|NO|0|N)\b", re.I)


def hardening_problems(text):
    """The task 017 B hardening block (text: app/CMakeLists.txt without comments)."""
    problems = []
    first = FIRST_TARGET.search(text)
    first_target = first.start() if first else len(text)
    for what, command, arguments in HARDENING_LINES:
        calls = list(re.finditer(r"^(\s*)%s\s*\(([^)]*)\)" % re.escape(command), text, re.M))
        matching = [c for c in calls if " ".join(c.group(2).split()) == arguments]
        if len(matching) != 1:
            problems.append("%s: need exactly one %s(%s)" % (what, command, arguments))
            continue
        if matching[0].group(1) != "":
            problems.append("%s: %s(...) is indented (inside an if or a function?)" % (what, command))
        if matching[0].start() > first_target:
            problems.append("%s: %s(...) comes after the first target, which would miss it" % (what, command))
    guard = PIE_GUARD.search(text)
    if guard is None or guard.start() > first_target:
        problems.append("no FATAL_ERROR when the linker can't make a PIE, before the first target")
    cf = CF_PROTECTION.search(text)
    if cf is None or cf.start() > first_target or len(re.findall(r"-fcf-protection\b", text)) != 1:
        problems.append("-fcf-protection must be added once on x86, before the first target")
    if len(QML_DEBUG_OFF.findall(text)) != 1:
        problems.append("QT_ENABLE_QML_DEBUG is not pinned OFF on hearthwire-hyprland and hearthwire-askpass")
    if len(re.findall(r"\bQT_ENABLE_QML_DEBUG\b", text)) != 1:
        problems.append("QT_ENABLE_QML_DEBUG is set somewhere else too")
    for line in text.splitlines():
        if WEAKER.search(line):
            problems.append("a weaker setting or a QML debugger switch: %s" % line.strip())
    return problems


def _drop(needle):
    def mutate(text):
        return text.replace(needle, "", 1) if needle in text else None
    return mutate


def _swap(old, new):
    def mutate(text):
        return text.replace(old, new, 1) if old in text else None
    return mutate


def _move_to_end(start, stop):
    def mutate(text):
        if start not in text:
            return None
        begin = text.index(start)
        end = text.index(stop, begin) + len(stop)
        return text[:begin] + text[end:] + "\n" + text[begin:end] + "\n"
    return mutate


def _wrap(needle):
    return _swap(needle, "if(HW_HARDEN)\n    %s\nendif()" % needle)


# One mutation per hardening flag; each must make --cmakelists fail.
CMAKELISTS_MUTATIONS = [
    ("-D_FORTIFY_SOURCE=3 dropped", _drop("$<$<CONFIG:Release,RelWithDebInfo,MinSizeRel>:-D_FORTIFY_SOURCE=3>")),
    ("_FORTIFY_SOURCE=2", _swap("-D_FORTIFY_SOURCE=3>", "-D_FORTIFY_SOURCE=2>")),
    ("-U_FORTIFY_SOURCE dropped", _drop("$<$<CONFIG:Release,RelWithDebInfo,MinSizeRel>:-U_FORTIFY_SOURCE>")),
    ("fortify for every config", _swap("$<$<CONFIG:Release,RelWithDebInfo,MinSizeRel>:-D_FORTIFY_SOURCE=3>", "-D_FORTIFY_SOURCE=3")),
    ("-fstack-protector-strong dropped", _drop("-fstack-protector-strong")),
    ("-fstack-protector instead of -strong", _swap("-fstack-protector-strong", "-fstack-protector")),
    ("-fstack-clash-protection dropped", _drop("-fstack-clash-protection")),
    ("-fcf-protection dropped", _drop("add_compile_options(-fcf-protection)")),
    ("-fcf-protection=none", _swap("add_compile_options(-fcf-protection)", "add_compile_options(-fcf-protection=none)")),
    ("PIE off", _swap("set(CMAKE_POSITION_INDEPENDENT_CODE ON)", "set(CMAKE_POSITION_INDEPENDENT_CODE OFF)")),
    ("PIE dropped", _drop("set(CMAKE_POSITION_INDEPENDENT_CODE ON)")),
    ("PIE check dropped", _drop("check_pie_supported(OUTPUT_VARIABLE hw_pie_output LANGUAGES CXX)")),
    ("PIE check only warns", _swap("if(NOT CMAKE_CXX_LINK_PIE_SUPPORTED)\n    message(FATAL_ERROR", "if(NOT CMAKE_CXX_LINK_PIE_SUPPORTED)\n    message(WARNING")),
    ("a target opts out of PIE", _swap("set(CMAKE_INSTALL_DEFAULT_DIRECTORY_PERMISSIONS",
                                       "set_property(TARGET hearthwire-hyprland PROPERTY POSITION_INDEPENDENT_CODE OFF)\nset(CMAKE_INSTALL_DEFAULT_DIRECTORY_PERMISSIONS")),
    ("-z relro dropped", _swap("add_link_options(-Wl,-z,relro -Wl,-z,now)", "add_link_options(-Wl,-z,now)")),
    ("-z now dropped", _swap("add_link_options(-Wl,-z,relro -Wl,-z,now)", "add_link_options(-Wl,-z,relro)")),
    ("-z lazy added", _swap("set(CMAKE_INSTALL_DEFAULT_DIRECTORY_PERMISSIONS",
                            "target_link_options(hearthwire-hyprland PRIVATE -Wl,-z,lazy)\nset(CMAKE_INSTALL_DEFAULT_DIRECTORY_PERMISSIONS")),
    ("link options behind an if", _wrap("add_link_options(-Wl,-z,relro -Wl,-z,now)")),
    ("compile options after the targets", _move_to_end("add_compile_options(\n", "-fstack-clash-protection)")),
    ("QML debug only on askpass", _swap("TARGET hearthwire-hyprland hearthwire-askpass PROPERTY QT_ENABLE_QML_DEBUG",
                                        "TARGET hearthwire-askpass PROPERTY QT_ENABLE_QML_DEBUG")),
    ("QML debug ON", _swap("PROPERTY QT_ENABLE_QML_DEBUG OFF)", "PROPERTY QT_ENABLE_QML_DEBUG ON)")),
    ("QT_QML_DEBUG defined", _swap("set(CMAKE_INSTALL_DEFAULT_DIRECTORY_PERMISSIONS",
                                   "target_compile_definitions(hearthwire-hyprland PRIVATE QT_QML_DEBUG)\nset(CMAKE_INSTALL_DEFAULT_DIRECTORY_PERMISSIONS")),
]


def self_test_cmakelists(path):
    """FILE passes; each mutation applies to it and fails (task 017 B must-fail proof)."""
    with open(path, encoding="utf-8") as handle:
        original = handle.read()

    def problems_of(text):
        lines = [line for line in text.splitlines() if not line.lstrip().startswith("#")]
        return hardening_problems("\n".join(lines))

    problems = ["unmutated: " + p for p in problems_of(original)]
    for name, mutate in CMAKELISTS_MUTATIONS:
        mutated = mutate(original)
        if mutated is None or mutated == original:
            problems.append("mutation %r does not apply to %s" % (name, os.path.basename(path)))
        elif not problems_of(mutated):
            problems.append("mutation %r still passes --cmakelists" % name)
    if not problems:
        print("self-test: the file passes, %d of %d mutations fail it" % (len(CMAKELISTS_MUTATIONS), len(CMAKELISTS_MUTATIONS)))
    return problems


def check_desktop(path):
    problems = []
    if os.path.basename(path) != APP_ID + ".desktop":
        problems.append("the file name must be %s.desktop (the app id and desktop-entry hint)" % APP_ID)
    with open(path, encoding="utf-8") as handle:
        lines = handle.read().splitlines()
    if not lines or lines[0] != "[Desktop Entry]":
        problems.append("the first line must be [Desktop Entry]")
    keys = {}
    for line in lines[1:]:
        if not line or line.startswith("#"):
            continue
        if line.startswith("["):
            problems.append("only one group is allowed (no Actions): %s" % line)
            continue
        key, sep, value = line.partition("=")
        if not sep:
            problems.append("not a key=value line: %r" % line)
            continue
        if key in keys:
            problems.append("key twice: %s" % key)
        keys[key] = value
    if keys != EXPECTED_KEYS:
        problems.append("keys %r, expected %r" % (keys, EXPECTED_KEYS))
    return problems


def main():
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--stage")
    group.add_argument("--desktop")
    group.add_argument("--runpath", nargs="+")
    group.add_argument("--cmakelists")
    group.add_argument("--bindnow", nargs="+")
    group.add_argument("--hardened", nargs="+")
    group.add_argument("--self-test-cmakelists")
    parser.add_argument("--readelf")
    parser.add_argument("--no-fortify", action="store_true")
    args = parser.parse_args()
    if (args.runpath or args.bindnow or args.hardened) and not args.readelf:
        parser.error("--runpath, --bindnow and --hardened need --readelf")
    if args.stage:
        problems = check_stage(args.stage)
        if args.readelf:
            for rel in ("usr/bin/" + APP_ID, ASKPASS):
                if os.path.isfile(os.path.join(args.stage, rel)):
                    problems += check_runpath(args.readelf, os.path.join(args.stage, rel))
            for rel in ("usr/bin/" + APP_ID, ASKPASS):
                if os.path.isfile(os.path.join(args.stage, rel)):
                    problems += check_hardened(args.readelf, os.path.join(args.stage, rel), fortify=False)
    elif args.runpath:
        problems = []
        for path in args.runpath:
            problems += check_runpath(args.readelf, path)
    elif args.bindnow:
        problems = []
        for path in args.bindnow:
            problems += check_bindnow(args.readelf, path)
    elif args.hardened:
        problems = []
        for path in args.hardened:
            problems += check_hardened(args.readelf, path, fortify=not args.no_fortify)
    elif args.self_test_cmakelists:
        problems = self_test_cmakelists(args.self_test_cmakelists)
    elif args.cmakelists:
        problems = check_cmakelists(args.cmakelists)
    else:
        problems = check_desktop(args.desktop)
    for problem in problems:
        print("FAIL: " + problem)
    if not problems:
        print("OK")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
