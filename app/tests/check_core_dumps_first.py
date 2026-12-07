#!/usr/bin/env python3
"""ctest: main() turns core dumps off first, and fails closed (task 017 H2 round 2, review F2).

tst_coredumps' real-binary rows skip where the core hard limit is already 0
(the gate's container), so deleting the call from main() would pass there.
This static check reads app/src/main.cpp and requires that the FIRST
statement of main() is

    if (!hwDisableCoreDumps()) { ... return 1; }

(comments and string contents are blanked first, so a mention in a comment
or a string does not count; the `return 1` must be inside that block, before
qInstallMessageHandler, QApplication or anything else).
Stdlib only; reads, never writes.
Usage: check_core_dumps_first.py <main.cpp> | --self-test
"""

import re
import sys


def blank(src):
    """Comments and string/char literal contents replaced by spaces (newlines kept)."""
    out = []
    i, n = 0, len(src)
    while i < n:
        two = src[i:i + 2]
        c = src[i]
        if two == "//":
            while i < n and src[i] != "\n":
                out.append(" ")
                i += 1
        elif two == "/*":
            end = src.find("*/", i + 2)
            end = n if end < 0 else end + 2
            out.append("".join(ch if ch == "\n" else " " for ch in src[i:end]))
            i = end
        elif c in "\"'":
            out.append(c)
            i += 1
            while i < n and src[i] != c:
                if src[i] == "\\":
                    out.append(" ")
                    i += 1
                out.append(" " if src[i] != "\n" else "\n")
                i += 1
            out.append(c)
            i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


MAIN = re.compile(r"\bint\s+main\s*\([^)]*\)\s*\{")
FIRST = re.compile(
    r"\s*if\s*\(\s*!\s*hwDisableCoreDumps\s*\(\s*\)\s*\)\s*\{[^{}]*?\breturn\s+1\s*;[^{}]*\}")


def problems(src):
    code = blank(src)
    found = MAIN.search(code)
    if not found:
        return ["no `int main(...) {` found"]
    if not FIRST.match(code, found.end()):
        return ["main()'s first statement is not `if (!hwDisableCoreDumps()) { ... return 1; }`"]
    return []


GOOD = """// c
int main(int argc, char *argv[])
{
    // hwDisableCoreDumps() first
    if (!hwDisableCoreDumps()) {
        std::fprintf(stderr, "x\\n");
        return 1;
    }
    qInstallMessageHandler(h);
}
"""

ROWS = [
    ("call removed", GOOD.replace("hwDisableCoreDumps()", "other()")),
    ("only in a comment", "int main(int c, char **v)\n{\n    // if (!hwDisableCoreDumps()) { return 1; }\n    qInstallMessageHandler(h);\n}\n"),
    ("only in a string", 'int main(int c, char **v)\n{\n    f("if (!hwDisableCoreDumps()) { return 1; }");\n}\n'),
    ("moved after another statement", GOOD.replace("    // hwDisableCoreDumps() first\n", "    qInstallMessageHandler(h);\n")),
    ("fails open (no return)", GOOD.replace("        return 1;\n", "")),
    ("returns 0", GOOD.replace("return 1;", "return 0;")),
    ("result ignored", GOOD.replace("if (!hwDisableCoreDumps())", "hwDisableCoreDumps(); if (false)")),
    ("no main", "int other() { return 0; }\n"),
]


def self_test():
    failures = []
    if problems(GOOD):
        failures.append("control: the good main() was refused: %s" % problems(GOOD))
    for name, src in ROWS:
        if not problems(src):
            failures.append("%s: not found" % name)
    for line in failures:
        print("FAIL " + line)
    print("self-test: %d row(s), %d failure(s)" % (len(ROWS) + 1, len(failures)))
    return 1 if failures else 0


def main(argv):
    if len(argv) == 2 and argv[1] == "--self-test":
        return self_test()
    if len(argv) != 2:
        print(__doc__)
        return 2
    with open(argv[1], encoding="utf-8") as handle:
        found = problems(handle.read())
    for line in found:
        print("FAIL " + line)
    print("core dumps first: %s" % ("FAIL" if found else "ok"))
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
