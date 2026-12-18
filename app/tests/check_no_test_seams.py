#!/usr/bin/env python3
"""ctest: the app binary has no test seam (task 026 audit-1 M1).

ProcessRunner::setHelperProgram/helperProgram and
TextScale::setFallbackProgram/fallbackProgram change the program the app
starts. They are compiled only with HW_TEST_SEAMS, which only test targets
set (app/tests/CMakeLists.txt). This reads each binary's symbol table with
readelf -sW (mangled names, no demangler needed):
- --app binaries: none of the seam symbols, and both classes' meta-objects
  (the control: a stripped binary or another build would prove nothing);
- --seamed binaries (tests built with the seam): every seam symbol of a
  class whose meta-object is there, at least one (the check sees them).
Stdlib only; reads, never writes.
Usage: check_no_test_seams.py --readelf <readelf> --app <binary>... [--seamed <binary>...] | --self-test
"""

import subprocess
import sys

# Itanium-mangled pieces: <length><name> after the class's <length><name>.
SEAMS = {
    "TextScale": ["9TextScale18setFallbackProgram", "9TextScale15fallbackProgram"],
    "ProcessRunner": ["13ProcessRunner16setHelperProgram", "13ProcessRunner13helperProgram"],
}
CONTROLS = {
    "TextScale": "9TextScale16staticMetaObjectE",
    "ProcessRunner": "13ProcessRunner16staticMetaObjectE",
}


def app_problems(symbols, where):
    """Problems for an app binary, from its readelf -sW text."""
    found = []
    for name, control in CONTROLS.items():
        if control not in symbols:
            found.append("%s: no %s meta-object in the symbol table (nothing to check)" % (where, name))
    for pieces in SEAMS.values():
        for piece in pieces:
            if piece in symbols:
                found.append("%s: has the test seam %s" % (where, piece))
    return found


def seamed_problems(symbols, where):
    """Problems for a test binary built with the seam: it must have the seam symbols."""
    found = []
    classes = [name for name, control in CONTROLS.items() if control in symbols]
    if not classes:
        found.append("%s: neither class is in it" % where)
    for name in classes:
        for piece in SEAMS[name]:
            if piece not in symbols:
                found.append("%s: no %s (built without the seam?)" % (where, piece))
    return found


def symbols_of(readelf, binary):
    result = subprocess.run([readelf, "-sW", binary], capture_output=True, text=True, check=False)
    if result.returncode != 0:
        return None
    return result.stdout


def self_test():
    failures = []
    base = "  1: 0 0 OBJECT GLOBAL DEFAULT 1 _ZN9TextScale16staticMetaObjectE\n" \
           "  2: 0 0 OBJECT GLOBAL DEFAULT 1 _ZN13ProcessRunner16staticMetaObjectE\n" \
           "  3: 0 0 OBJECT LOCAL DEFAULT 1 _ZN12_GLOBAL__N_117s_fallbackProgramE\n" \
           "  4: 0 0 FUNC GLOBAL DEFAULT 1 _ZN9TextScale13startFallbackEv\n"
    if app_problems(base, "clean"):
        failures.append("clean app flagged: " + "; ".join(app_problems(base, "clean")))
    rows = [
        ("setFallbackProgram", "_ZN9TextScale18setFallbackProgramERK7QString"),
        ("fallbackProgram", "_ZN9TextScale15fallbackProgramEv"),
        ("setHelperProgram", "_ZN13ProcessRunner16setHelperProgramERK7QString"),
        ("helperProgram", "_ZN13ProcessRunner13helperProgramEv"),
    ]
    for name, symbol in rows:
        if not app_problems(base + "  9: 0 0 FUNC GLOBAL DEFAULT 1 " + symbol + "\n", "row"):
            failures.append("not caught in the app: " + name)
    if not app_problems("", "stripped"):
        failures.append("not caught: no symbol table")
    if not app_problems(base.replace("_ZN9TextScale16staticMetaObjectE", ""), "no TextScale"):
        failures.append("not caught: no TextScale meta-object")
    seamed = base + "".join("  9: 0 0 FUNC GLOBAL DEFAULT 1 %s\n" % symbol for _, symbol in rows)
    if seamed_problems(seamed, "seamed"):
        failures.append("seamed binary flagged: " + "; ".join(seamed_problems(seamed, "seamed")))
    if not seamed_problems(base, "unseamed"):
        failures.append("not caught: a seamed test without the seam")
    if not seamed_problems("", "empty"):
        failures.append("not caught: a seamed test without either class")
    for line in failures:
        print(line)
    print("self-test: %d row(s), %d failure(s)" % (len(rows) + 6, len(failures)))
    return 1 if failures else 0


def main(argv):
    if argv[1:] == ["--self-test"]:
        return self_test()
    readelf, apps, seamed, current = None, [], [], None
    args = iter(argv[1:])
    for arg in args:
        if arg == "--readelf":
            readelf = next(args, None)
        elif arg == "--app":
            current = apps
        elif arg == "--seamed":
            current = seamed
        elif current is not None:
            current.append(arg)
        else:
            current = None
            break
    if not readelf or not apps or current is None:
        print(__doc__.splitlines()[-1], file=sys.stderr)
        return 2
    found = []
    for binaries, check in ((apps, app_problems), (seamed, seamed_problems)):
        for binary in binaries:
            symbols = symbols_of(readelf, binary)
            if symbols is None:
                found.append("%s: readelf failed" % binary)
                continue
            found += check(symbols, binary)
    for line in found:
        print(line)
    print("%d problem(s)" % len(found))
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
