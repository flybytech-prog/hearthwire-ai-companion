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
                                    and hardens the askpass target: -z now
                                    and RELRO, _FORTIFY_SOURCE=3 on it and
                                    its module (optimized builds only), the
                                    QML debugger pinned OFF and QT_QML_DEBUG
                                    nowhere (review-4-security Info 4/5)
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
                                    GNU_RELRO segment; --stage with --readelf
                                    checks the staged askpass binary too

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


ASKPASS_FORTIFY_LOOP = re.compile(r"foreach\s*\(\s*(\w+)\s+hwaskpass\s+hearthwire-askpass\s*\)(.*?)endforeach\s*\(\s*\)", re.S)
ASKPASS_FORTIFY_BODY = (
    "target_compile_options(${%s} PRIVATE $<$<CONFIG:Release,RelWithDebInfo,MinSizeRel>:-U_FORTIFY_SOURCE> "
    "$<$<CONFIG:Release,RelWithDebInfo,MinSizeRel>:-D_FORTIFY_SOURCE=3>)"
)
ASKPASS_LINK = re.compile(r"target_link_options\s*\(\s*hearthwire-askpass\b([^)]*)\)")
ASKPASS_QML_DEBUG = re.compile(r"set_property\s*\(\s*TARGET\s+hearthwire-askpass\s+PROPERTY\s+QT_ENABLE_QML_DEBUG\s+OFF\s*\)")


def hardening_problems(text):
    """The askpass target's hardening (text: app/CMakeLists.txt without comments)."""
    problems = []
    loops = ASKPASS_FORTIFY_LOOP.findall(text)
    if len(loops) != 1 or " ".join(loops[0][1].split()) != ASKPASS_FORTIFY_BODY % loops[0][0]:
        problems.append("hwaskpass and hearthwire-askpass must get -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=3 in optimized builds, by one loop")
    links = ASKPASS_LINK.findall(text)
    if len(links) != 1 or links[0].split() != ["PRIVATE", "-Wl,-z,relro", "-Wl,-z,now"]:
        problems.append("hearthwire-askpass must link with exactly PRIVATE -Wl,-z,relro -Wl,-z,now")
    if len(ASKPASS_QML_DEBUG.findall(text)) != 1:
        problems.append("QT_ENABLE_QML_DEBUG is not pinned OFF on hearthwire-askpass")
    if len(re.findall(r"\bQT_ENABLE_QML_DEBUG\b", text)) != 1:
        problems.append("QT_ENABLE_QML_DEBUG is set somewhere else too")
    if re.search(r"\bQT_QML_DEBUG\b|qmljsdebugger|_FORTIFY_SOURCE=[012]\b|-z,lazy|-z,norelro", text):
        problems.append("a QML debugger switch, a weaker _FORTIFY_SOURCE or lazy binding appears in the file")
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
    parser.add_argument("--readelf")
    args = parser.parse_args()
    if (args.runpath or args.bindnow) and not args.readelf:
        parser.error("--runpath and --bindnow need --readelf")
    if args.stage:
        problems = check_stage(args.stage)
        if args.readelf:
            for rel in ("usr/bin/" + APP_ID, ASKPASS):
                if os.path.isfile(os.path.join(args.stage, rel)):
                    problems += check_runpath(args.readelf, os.path.join(args.stage, rel))
            if os.path.isfile(os.path.join(args.stage, ASKPASS)):
                problems += check_bindnow(args.readelf, os.path.join(args.stage, ASKPASS))
    elif args.runpath:
        problems = []
        for path in args.runpath:
            problems += check_runpath(args.readelf, path)
    elif args.bindnow:
        problems = []
        for path in args.bindnow:
            problems += check_bindnow(args.readelf, path)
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
