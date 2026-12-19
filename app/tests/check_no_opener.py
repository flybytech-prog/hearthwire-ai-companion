#!/usr/bin/env python3
"""ctest: nothing in the app's own code or QML can open a URL or start a program.

decision-1 Q2 (task 012 R4): the About page's links are copy-only, and the
app starts only the helper, only through ProcessRunner. Task 013 (user
decision Q1 = B) amends it by exactly one file: the synced LinkOut.js, the
plasmoid's one Qt.openUrlExternally (a chat link the user confirmed), is
allowed as long as it is exactly the reviewed bytes (LINK_OUT_SHA256) and
sits directly in the folder given as --synced. Anything else that opens a
URL (another file, LinkOut.js anywhere else or under another name, or a
LinkOut.js with any other bytes) is still found; a changed LinkOut.js in
the synced folder is a problem even when it opens nothing.
This scans every regular file under the folders given (app/src, app/qml,
the synced plasmoid), whatever its suffix (.mjs, .cc, .in, ... included),
for the ways out:
- URL openers: Qt.openUrlExternally and any other "openUrl" (also
  QPlatformServices::openUrl), QDesktopServices, QPlatformServices or
  platformIntegration(), KIO's OpenUrlJob and launcher jobs;
- names put together at run time: a quoted piece ending in "Externally",
  "UrlExternally", bracket access on the Qt object (Qt["..."]) and Qt handed
  to a variable or a call (an alias for bracket access later);
- the desktop portal and file manager over D-Bus: org.freedesktop.portal
  (also split as "portal.Desktop" or "freedesktop/portal"), OpenURI, a
  quoted "OpenFile", org.freedesktop.FileManager1;
- programs: xdg-open, kde-open, gio open/launch, gtk-launch, exo-open,
  kioclient, startDetached, system(), popen(), wordexp(), fork(), vfork(),
  clone(), every exec*() (execl/lp/le/v/ve/vp/vpe/veat, fexecve) and
  posix_spawn/posix_spawnp, and QProcess or KProcess anywhere but the one
  runner, matched by exact path: app/src/ProcessRunner.cpp and its header
  (QProcess is part of the runner's declaration).
- one portal read (task 026, user decision 2026-12-18: the text scaling
  factor follows the portal live): in exactly app/src/TextScale.cpp and its
  header, by exact path, the names of the XDG Settings portal
  (org.freedesktop.portal.Desktop, org.freedesktop.portal.Settings and the
  object /org/freedesktop/portal/desktop) are not counted. Any other portal
  name there (org.freedesktop.portal.OpenURI, a split name, ...) and every
  other word above still count, in those files too.
- one program start besides the helper (task 026 decision-1 Q1, amending
  task 012 decision-1 Q2): the gsettings fallback, in exactly
  app/src/TextScale.cpp (by exact path; never its header). There QProcess
  may appear only as `#include <QProcess>`, the one line
  `auto *process = new QProcess(this);` (a second one is a problem), a
  QProcess::<name> from a short list of enum values and signals (never
  execute(), startDetached(), ...) and `qobject_cast<QProcess *>`. Every
  setProgram/setArguments/start/startCommand/open call there must be one of
  the pinned lines (the program from QFileInfo program(s_fallbackProgram),
  refused unless absolute; argv `get org.gnome.desktop.interface
  text-scaling-factor`), those lines must each be there once, and
  TextScale.h must pin GsettingsProgram to "/usr/bin/gsettings"; any quoted
  string naming gsettings in either file must be exactly that path.
- the test seams (task 026 audit-1 M1): ProcessRunner::setHelperProgram/
  helperProgram and TextScale::setFallbackProgram/fallbackProgram exist only
  inside `#ifdef HW_TEST_SEAMS` blocks of those four files; the programs'
  variables (s_program, s_fallbackProgram) only on pinned lines (const
  outside the test block); TextScale's startFallback() is called once;
  HW_TEST_SEAMS appears in the app's code only as `#ifdef HW_TEST_SEAMS`
  (never defined), main.cpp's block holds only an #error, app/CMakeLists.txt
  never names it and app/tests/CMakeLists.txt sets it only as
  `target_compile_definitions(<seamed test> PRIVATE HW_TEST_SEAMS ...)`.
  The binary check is app_no_test_seams (check_no_test_seams.py).
- syscall() and the SYS_/__NR_ numbers of execve, execveat, fork, vfork,
  clone and clone3 (audit-1 L1).
- task 028 (026 audit-2 L3 and info E), beyond plain text matching:
  every check reads the text with backslash-newlines joined (C++ phase 2;
  a CMake quoted argument too). In the app's C/C++ files: no token pasting
  (## or %:%:), the program variables never named outside their own file,
  #include only of a plain <name> or "name". In the four seam files: only
  #include, #pragma once and the seam blocks' directives (ProcessRunner.cpp
  keeps its pinned HW_HELPER_PYTHON default), found with comments taken out
  and %: read as #; no const_cast, reinterpret_cast or QString pointer
  cast; each HW_TEST_SEAMS block (here and in main.cpp) is exactly its
  pinned text. A quoted #include is resolved as the compiler does (the
  file's folder, then app/src): `..`, an absolute or an unknown name is a
  problem, and a target outside the scanned folders is scanned with these
  rules too (and what it includes). The two CMakeLists.txt files are read
  as CMake calls: per-source/target properties and set_property only from
  short lists, definitions and -D options only with a written-out name,
  compile options without a variable or a forced -include, include() only
  of a CMake module by name, add_subdirectory() only of tests; no
  COMPILE_DEFINITIONS/OPTIONS/FLAGS, CMAKE_*_FLAGS, module path,
  cmake_language() or precompiled header; and no piece of HW_TEST_SEAMS
  (SEAM, a bare HW_TEST or HW_TEST_) outside the seamed tests' definitions.
- a file that is not UTF-8 text, or a symlink, is a problem too (not
  scanned, so not trusted).
Whole-line // comments count too (a commented-out call is still a reason to
look).

This is a tripwire, not a guarantee (review-7 I5): it is lexical, so a
name built from single characters, a C++ alias of QProcess's base class or
a call through a library it doesn't know would pass (so would a write
to a program variable through memory the casts above don't name, e.g.
memcpy or std::bit_cast). Review stays the real
control; this only catches the plain and the usual split forms early.
Stdlib only; reads, never writes (--self-test writes only in its own
temporary folder and removes it).
Usage: check_no_opener.py <folder>... [--synced <synced plasmoid folder>] | --self-test
"""

import hashlib
import re
import sys
import tempfile
from pathlib import Path

BANNED = re.compile(
    r"openUrl|UrlExternally|[\"'`][A-Za-z_]*Externally[\"'`]"
    r"|QDesktopServices|QPlatformServices|platformIntegration|QGuiApplicationPrivate"
    r"|OpenUrlJob|ApplicationLauncherJob|CommandLauncherJob"
    r"|\bQt\s*\[|[=(,:]\s*Qt\s*(?:[;,)\]}]|$)"
    r"|org\.freedesktop\.portal|portal\.Desktop|freedesktop/portal|\bOpenURI\b|[\"'`]OpenFile[\"'`]"
    r"|FileManager1"
    r"|xdg-open|kde-open|gio\s+(?:open|launch)|gtk-launch|exo-open|kioclient|startDetached"
    r"|\b(?:execl|execlp|execle|execv|execve|execvp|execvpe|execveat|fexecve|fork|vfork|clone|clone3"
    r"|posix_spawn|posix_spawnp|popen|wordexp)\s*\("
    r"|(?<!QRandomGenerator::)\bsystem\s*\("
    # task 026 audit-1 L1: the raw system call and its process numbers
    r"|\bsyscall\s*\(|\b(?:SYS|__NR)_(?:execve|execveat|fork|vfork|clone3?)\b")
# The way to LinkOut.js (task 013 F1): the opener's name, the two ChatWebView
# functions that reach it and any assignment to its pending address. Only
# the synced ChatWebView.qml and LinkOut.js (directly in --synced, by exact
# name) may hold them; a caller of acceptExternal() is also the synced
# ChatView.qml (the prompt's Open button).
GATE = re.compile(
    r"\bLinkOut\b|\bopenHttps\s*\(|\bacceptExternal\s*\("
    r"|\bexternalUrl\s*(?:<<|>>|[-+*/|&^%])?=(?!=)"
    # a QML binding (start of a statement or block, with or without "property <type>"),
    # not the "? x.externalUrl : y" of a condition
    r"|(?:^|[{;])\s*(?:(?:readonly\s+|required\s+)?property\s+[\w.<>]+\s+)?externalUrl\s*:(?!:)")
GATE_FILES = {"ChatWebView.qml", "LinkOut.js"}
GATE_ACCEPT_FILES = GATE_FILES | {"ChatView.qml"}
ACCEPT = re.compile(r"\bacceptExternal\s*\(")
PROCESS = re.compile(r"\b[QK]Process\b")
# The one place that starts a process (the helper, task 008 contract), by
# exact path: this script is app/tests/check_no_opener.py.
APP_SRC = Path(__file__).resolve().parent.parent / "src"
RUNNER = {APP_SRC / "ProcessRunner.cpp", APP_SRC / "ProcessRunner.h"}


# The one opener allowed (task 013 decision Q1 = B): the synced
# plasmoid's LinkOut.js, by exact place (directly in --synced) and exact
# bytes. Pinned here on its own, apart from sync_plasmoid.py's
# PLASMA_LINK_OUT (tests/test_app_sync.py checks the two agree).
LINK_OUT = "LinkOut.js"
LINK_OUT_SHA256 = "6d788c93ae5e207d7a8bcc466ff7b57fd6a8290f602ba011d4a916374d2f8d11"


def exempt(path):
    return path.resolve() in RUNNER


# Task 026: the one portal reader (TextScale reads text-scaling-factor), by
# exact path, and the only portal names it may hold. They are taken out of
# its lines before the BANNED search, so anything else on the line counts.
SETTINGS_READER = {APP_SRC / "TextScale.cpp", APP_SRC / "TextScale.h"}
SETTINGS_NAMES = re.compile(
    r"org\.freedesktop\.portal\.(?:Desktop|Settings)(?![\w.])|/org/freedesktop/portal/desktop(?![\w/])")


def settings_reader(path):
    return path.resolve() in SETTINGS_READER


# Task 026 decision-1 Q1: the one gsettings read (see the docstring).
GSETTINGS_CPP = APP_SRC / "TextScale.cpp"
GSETTINGS_HEADER = APP_SRC / "TextScale.h"
GSETTINGS_PATH = "/usr/bin/gsettings"
GSETTINGS_CONSTANT = 'static constexpr char GsettingsProgram[] = "/usr/bin/gsettings";'
GSETTINGS_NEW = "auto *process = new QProcess(this);"
GSETTINGS_MEMBERS = re.compile(
    r"::(?:nullDevice|UnixProcessParameters|UnixProcessFlag|finished|readyReadStandardOutput|errorOccurred"
    r"|ExitStatus|NormalExit|ProcessError|FailedToStart|NotRunning|StandardOutput|stateChanged|ProcessState)\b")
GSETTINGS_CALLS = re.compile(r"(?:->|\.)\s*(?:setProgram|setArguments|start|startCommand|open)\s*\(")
# The only lines that may make such a call; the first five must each be there once.
GSETTINGS_REQUIRED = [
    "const QString s_fallbackProgram = QString::fromLatin1(TextScale::GsettingsProgram);",
    "const QFileInfo program(s_fallbackProgram);",
    "if (m_fallback || !program.isAbsolute() || !program.isFile() || !program.isExecutable())",
    "process->setProgram(program.absoluteFilePath());",
    'process->setArguments({QStringLiteral("get"), QString::fromLatin1(Namespace), QString::fromLatin1(Key)});',
    "process->start(QIODevice::ReadOnly);",
]
GSETTINGS_CALL_LINES = set(GSETTINGS_REQUIRED[3:]) | {"timer->start();"}
QUOTED = re.compile(r'"((?:[^"\\]|\\.)*)"')


def flat(line):
    return " ".join(line.split())


# Task 028 (026 audit-2 L3): the compiler joins a backslash-newline before
# anything else (C++ phase 2; CMake in a quoted argument too), so every check
# reads the joined text. The joined line stays at its first line's number;
# the lines it took in become empty, so later numbers do not move.
def joined(text):
    lines = text.split("\n")
    out = []
    index = 0
    while index < len(lines):
        line = lines[index]
        taken = 0
        while line.rstrip("\r").endswith("\\") and index + taken + 1 < len(lines):
            taken += 1
            line = line.rstrip("\r")[:-1] + lines[index + taken]
        out.append(line)
        out.extend([""] * taken)
        index += taken + 1
    return "\n".join(out)


def gsettings_literals(text, where):
    """Quoted strings naming gsettings that are not exactly its absolute path."""
    found = []
    for number, line in enumerate(text.splitlines(), 1):
        for literal in QUOTED.findall(line):
            if "gsettings" in literal.lower() and literal != GSETTINGS_PATH:
                found.append("%s:%d: gsettings only as %s" % (where, number, GSETTINGS_PATH))
    return found


# Task 026 audit-1 M1: the test seams (see the docstring), by exact path.
SEAM_MACRO = "HW_TEST_SEAMS"
SEAM_OPEN = "#ifdef HW_TEST_SEAMS"
SEAM_KINDS = {APP_SRC / name: name for name in
              ("TextScale.cpp", "TextScale.h", "ProcessRunner.cpp", "ProcessRunner.h", "main.cpp")}
SEAM_HOLDERS = {"TextScale.cpp", "TextScale.h", "ProcessRunner.cpp", "ProcessRunner.h"}
SEAM_NAMES = re.compile(r"\b(?:setFallbackProgram|fallbackProgram|setHelperProgram|helperProgram)\b")
# The programs' variables: each pinned line once, True: only in the test block.
PROGRAM_VARIABLES = {
    "TextScale.cpp": ("s_fallbackProgram", {
        "QString s_fallbackProgram = QString::fromLatin1(TextScale::GsettingsProgram);": True,
        "s_fallbackProgram = absolutePath;": True,
        "return s_fallbackProgram;": True,
        "const QString s_fallbackProgram = QString::fromLatin1(TextScale::GsettingsProgram);": False,
        "const QFileInfo program(s_fallbackProgram);": False,
    }),
    "ProcessRunner.cpp": ("s_program", {
        "QString s_program = QStringLiteral(HW_HELPER_PYTHON);": True,
        "s_program = absolutePath;": True,
        "return s_program;": True,
        "const QString s_program = QStringLiteral(HW_HELPER_PYTHON);": False,
        "const QFileInfo program(s_program);": False,
    }),
}
# The one fallback start: its declaration, definition and one call.
START_FALLBACK = re.compile(r"\bstartFallback\b")
START_FALLBACK_LINES = {
    "TextScale.h": ["void startFallback();"],
    "TextScale.cpp": ["void TextScale::startFallback()", "startFallback();"],
}
SEAM_TARGETS = {"tst_processrunner", "tst_textscaleportal", "tst_textscale_gsettings"}
SEAM_TEST_DEFINITION = re.compile(r"target_compile_definitions\((\w+) PRIVATE HW_TEST_SEAMS(?: [^()]*)?\)")
APP_CMAKE = APP_SRC.parent / "CMakeLists.txt"
TESTS_CMAKE = APP_SRC.parent / "tests" / "CMakeLists.txt"


def seam_lines(lines):
    """For each line: whether it is compiled only with HW_TEST_SEAMS (the
    #if branch of an exact `#ifdef HW_TEST_SEAMS`, at any depth)."""
    stack, inside = [], []
    for line in lines:
        whole = flat(line)
        directive = re.match(r"#\s*(\w+)", whole)
        word = directive.group(1) if directive else ""
        inside.append("seam" in stack)
        if word in ("if", "ifdef", "ifndef"):
            stack.append("seam" if whole == SEAM_OPEN else "other")
        elif word in ("else", "elif") and stack:
            stack[-1] = "else"
        elif word == "endif" and stack:
            stack.pop()
    return inside


def seam_problems(text, kind, where):
    """Test-seam problems in one file's text; kind: its SEAM_KINDS name, or None for any other file."""
    found = []
    lines = joined(text).splitlines()
    pins = PROGRAM_VARIABLES.get(kind)
    seen = {}
    starts = []
    for number, (line, seam) in enumerate(zip(lines, seam_lines(lines)), 1):
        at = "%s:%d" % (where, number)
        whole = flat(line)
        if SEAM_MACRO in line and (kind is None or whole != SEAM_OPEN):
            found.append(at + ": HW_TEST_SEAMS only as `#ifdef HW_TEST_SEAMS` in the seam files (never defined here)")
        if SEAM_NAMES.search(line) and (kind not in SEAM_HOLDERS or not seam):
            found.append(at + ": a test seam outside an `#ifdef HW_TEST_SEAMS` block of its own file")
        if kind == "main.cpp" and seam and not re.match(r"#\s*(?:error|else|elif|endif)\b", whole):
            found.append(at + ": only an #error in main.cpp's HW_TEST_SEAMS block")
        if pins and re.search(r"\b%s\b" % pins[0], line):
            if whole not in pins[1]:
                found.append(at + ": %s only on its pinned lines" % pins[0])
            else:
                seen[whole] = seen.get(whole, 0) + 1
                if pins[1][whole] != seam:
                    found.append(at + ": %s in the wrong block (test-only or not)" % pins[0])
        if START_FALLBACK.search(line):
            starts.append(whole)
            if kind not in START_FALLBACK_LINES:
                found.append(at + ": startFallback outside TextScale")
    if pins:
        for required in pins[1]:
            if seen.get(required, 0) != 1:
                found.append("%s: not exactly once: %s" % (where, required))
    if kind in START_FALLBACK_LINES and sorted(starts) != sorted(START_FALLBACK_LINES[kind]):
        found.append("%s: startFallback only declared, defined and called once (from start())" % where)
    if kind is not None:
        found += hardening_problems(text, kind, where)
    return found


def seam_kind(path):
    return SEAM_KINDS.get(path.resolve())


def cmake_problems(app_text, tests_text):
    """HW_TEST_SEAMS: never in app/CMakeLists.txt; in app/tests/CMakeLists.txt only on a seamed test."""
    found = []
    for number, line in enumerate(joined(app_text).splitlines(), 1):
        if SEAM_MACRO in line:
            found.append("app/CMakeLists.txt:%d: HW_TEST_SEAMS (test targets only)" % number)
    for number, line in enumerate(joined(tests_text).splitlines(), 1):
        whole = flat(line)
        if SEAM_MACRO not in line or whole.startswith("#"):
            continue
        match = SEAM_TEST_DEFINITION.fullmatch(whole)
        if not match or match.group(1) not in SEAM_TARGETS:
            found.append("app/tests/CMakeLists.txt:%d: HW_TEST_SEAMS only as target_compile_definitions(<seamed test> PRIVATE HW_TEST_SEAMS ...)" % number)
    found += cmake_call_problems(cmake_calls(app_text), "app/CMakeLists.txt", False)
    found += cmake_call_problems(cmake_calls(tests_text), "app/tests/CMakeLists.txt", True)
    return found


# --- Task 028 (026 audit-2 L3 and info E): the seam guards beyond plain text.
# C++ text with its comments made spaces (newlines kept), string and
# character literals kept: what the preprocessor sees as directives.
RAW_STRING = re.compile(r'(?:u8|u|U|L)?R"([^()\\\s]{0,16})\(')


def uncommented(text):
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if text.startswith("//", i):
            end = text.find("\n", i)
            end = n if end < 0 else end
            out.append(" ")
            i = end
            continue
        if text.startswith("/*", i):
            end = text.find("*/", i + 2)
            end = n if end < 0 else end + 2
            out.append(" " + "\n" * text.count("\n", i, end))
            i = end
            continue
        raw = RAW_STRING.match(text, i)
        if raw and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            close = ")" + raw.group(1) + '"'
            end = text.find(close, raw.end())
            end = n if end < 0 else end + len(close)
            out.append(text[i:end])
            i = end
            continue
        if c == '"' or (c == "'" and not (i and text[i - 1].isalnum())):
            j = i + 1
            while j < n and text[j] != c and text[j] != "\n":
                j += 2 if text[j] == "\\" else 1
            out.append(text[i:j + 1])
            i = j + 1
            continue
        out.append(c)
        i += 1
    return "".join(out)


DIRECTIVE = re.compile(r"\s*(?:#|%:)\s*(\w*)(.*)$")


def directives(text):
    """(number, word, rest) of each preprocessor line (joined, comments taken out; %: is #)."""
    for number, line in enumerate(uncommented(joined(text)).split("\n"), 1):
        match = DIRECTIVE.match(line)
        if match:
            yield number, match.group(1), flat(match.group(2))


# In the four seam files only these directives (an #include of a plain
# name, #pragma once and the seam blocks); ProcessRunner.cpp keeps its
# reviewed default for the helper's python3. No other #define, #if or
# #undef, so no macro can build or reach a seam or a program variable.
SEAM_DIRECTIVES = {"#pragma once", SEAM_OPEN, "#else", "#endif"}
SEAM_DIRECTIVES_EXTRA = {
    "ProcessRunner.cpp": {"#ifndef HW_HELPER_PYTHON", '#define HW_HELPER_PYTHON "/usr/bin/python3"'},
}
INCLUDE_FORM = re.compile(r'#include (?:<[\w./+-]+>|"[\w./+-]+")')
# Token pasting anywhere in the app's C++ (no name built from pieces), and
# in the seam files no cast that could write a const program variable.
PASTE = re.compile(r"##|%:%:")
SEAM_CASTS = re.compile(r"\bconst_cast\b|\breinterpret_cast\b|\(\s*(?:const\s+)?QString\s*[*&]+\s*\)")
# The exact text of every HW_TEST_SEAMS block (flat lines, `#ifdef` to its
# `#endif`), in file order: only the setter/getter, nothing nested.
SEAM_BLOCKS = {
    "TextScale.cpp": [
        [SEAM_OPEN, "QString s_fallbackProgram = QString::fromLatin1(TextScale::GsettingsProgram);", "#else",
         "const QString s_fallbackProgram = QString::fromLatin1(TextScale::GsettingsProgram);", "#endif"],
        [SEAM_OPEN, "void TextScale::setFallbackProgram(const QString &absolutePath)", "{",
         "s_fallbackProgram = absolutePath;", "}", "", "QString TextScale::fallbackProgram()", "{",
         "return s_fallbackProgram;", "}", "#endif"],
    ],
    "TextScale.h": [
        [SEAM_OPEN, "// Test seam, only in test builds (audit-1 M1): the fallback's program",
         "// for every TextScale from now on. Must be an absolute path to an",
         "// executable file, else nothing is started.",
         "static void setFallbackProgram(const QString &absolutePath);", "static QString fallbackProgram();", "#endif"],
    ],
    "ProcessRunner.cpp": [
        [SEAM_OPEN, "QString s_program = QStringLiteral(HW_HELPER_PYTHON);", "#else",
         "const QString s_program = QStringLiteral(HW_HELPER_PYTHON);", "#endif"],
        [SEAM_OPEN, "void ProcessRunner::setHelperProgram(const QString &absolutePath)", "{",
         "s_program = absolutePath;", "}", "", "QString ProcessRunner::helperProgram()", "{",
         "return s_program;", "}", "#endif"],
    ],
    "ProcessRunner.h": [
        [SEAM_OPEN, "// Test seam, only in test builds (task 026 audit-1 M1): the python3 the",
         "// helper runs with (absolute; tests point it at a fake).",
         "static void setHelperProgram(const QString &absolutePath);", "static QString helperProgram();", "#endif"],
    ],
    "main.cpp": [
        [SEAM_OPEN, '#error "test seams are for test targets only (app/tests/CMakeLists.txt)"', "#endif"],
    ],
}
# The programs' variables, never named outside their own file.
PROGRAM_NAMES = re.compile(r"\b(?:s_fallbackProgram|s_program)\b")
PROGRAM_HOMES = {"s_fallbackProgram": "TextScale.cpp", "s_program": "ProcessRunner.cpp"}


def seam_blocks(text):
    """The flat lines of each `#ifdef HW_TEST_SEAMS` block of the joined text, to its matching #endif."""
    lines = joined(text).split("\n")
    words = {number: word for number, word, _ in directives(text)}
    blocks = []
    index = 0
    while index < len(lines):
        if flat(lines[index]) == SEAM_OPEN:
            depth, block, end = 0, [], index
            while end < len(lines):
                word = words.get(end + 1, None)
                depth += 1 if word in ("if", "ifdef", "ifndef") else -1 if word == "endif" else 0
                block.append(flat(lines[end]))
                if depth == 0:
                    break
                end += 1
            blocks.append(block)
            index = end
        index += 1
    return blocks


def hardening_problems(text, kind, where):
    """The audit-2 L3 rules for one C/C++ file; kind: its SEAM_KINDS name, or None."""
    found = []
    clean = uncommented(joined(text)).split("\n")
    for number, line in enumerate(clean, 1):
        if PASTE.search(line):
            found.append("%s:%d: token pasting (## or %%:%%:) in the app's code" % (where, number))
        for name in PROGRAM_NAMES.findall(line):
            if kind != PROGRAM_HOMES[name]:
                found.append("%s:%d: %s outside %s" % (where, number, name, PROGRAM_HOMES[name]))
        if kind in SEAM_HOLDERS and SEAM_CASTS.search(line):
            found.append("%s:%d: a cast in a seam file (const_cast, reinterpret_cast, a QString pointer cast)" % (where, number))
    for number, word, rest in directives(text):
        written = "#" + word + (" " + rest if rest else "")
        if word in ("include", "include_next", "import") and not INCLUDE_FORM.fullmatch("#include " + rest):
            found.append("%s:%d: an #include of something that is not a plain <name> or \"name\"" % (where, number))
        elif kind in SEAM_HOLDERS and written not in SEAM_DIRECTIVES | SEAM_DIRECTIVES_EXTRA.get(kind, set()) \
                and not (word == "include" and INCLUDE_FORM.fullmatch(written)):
            found.append("%s:%d: a directive the seam files may not have: %s" % (where, number, written[:60]))
    if kind in SEAM_BLOCKS and seam_blocks(text) != SEAM_BLOCKS[kind]:
        found.append("%s: the HW_TEST_SEAMS blocks are not exactly the pinned text" % where)
    return found


# Quoted #include targets (info E): an include is resolved as the compiler
# does for "name" (the including file's folder, then app/src); a target
# outside the folders being scanned is scanned too (and what it includes).
# `..` or an absolute name is a problem in itself; so is a name the check
# can't find, except the files the build makes.
GENERATED_INCLUDES = {"AboutInfo.h"}
INCLUDE_NAME = re.compile(r'"([^"]+)"$')
NOT_C = {".qml", ".js", ".mjs", ".cjs", ".json", ".svg", ".png", ".xml", ".md", ".txt", ".conf"}


def is_c(path):
    return path.suffix.lower() not in NOT_C and path.name != "qmldir"


def includes(path, text):
    """(number, name, target or None) of each quoted #include."""
    for number, word, rest in directives(text):
        if word not in ("include", "include_next", "import"):
            continue
        match = INCLUDE_NAME.match(rest)
        if not match:
            continue
        name = match.group(1)
        target = None
        for candidate in ((Path(name),) if Path(name).is_absolute() else (path.parent / name, APP_SRC / name)):
            if candidate.is_symlink() or candidate.is_file():
                target = candidate
                break
        yield number, name, target


# CMake, read as CMake does (audit-2 L3 D): command calls over any number
# of lines, quoted and bracket arguments, comments left out.
CMAKE_NAME = re.compile(r"[A-Za-z_]\w*")
CMAKE_BRACKET = re.compile(r"\[(=*)\[")


def _cmake_skip_comment(text, i):
    """The index after the comment at text[i] ('#')."""
    bracket = CMAKE_BRACKET.match(text, i + 1)
    if bracket:
        close = "]" + bracket.group(1) + "]"
        end = text.find(close, bracket.end())
        return len(text) if end < 0 else end + len(close)
    end = text.find("\n", i)
    return len(text) if end < 0 else end


def _cmake_quoted(text, i):
    """(value, index after) of the quoted argument starting at text[i] ('"')."""
    j = i + 1
    while j < len(text) and text[j] != '"':
        j += 2 if text[j] == "\\" else 1
    return text[i + 1:j], j + 1


def cmake_calls(text):
    """(line, command in lower case, [arguments]) of each command call; quotes taken off."""
    text = joined(text)
    calls = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c == "#":
            i = _cmake_skip_comment(text, i)
            continue
        name = CMAKE_NAME.match(text, i)
        if not name or (i and (text[i - 1].isalnum() or text[i - 1] == "_")):
            i += 1
            continue
        j = name.end()
        while j < n and text[j] in " \t":
            j += 1
        if j >= n or text[j] != "(":
            i = name.end()
            continue
        line = text.count("\n", 0, i) + 1
        args, depth, j = [], 0, j + 1
        while j < n:
            c = text[j]
            if c == "#":
                j = _cmake_skip_comment(text, j)
            elif c == '"':
                value, j = _cmake_quoted(text, j)
                args.append(value)
            elif c == "[" and CMAKE_BRACKET.match(text, j):
                bracket = CMAKE_BRACKET.match(text, j)
                close = "]" + bracket.group(1) + "]"
                end = text.find(close, bracket.end())
                end = n if end < 0 else end
                args.append(text[bracket.end():end])
                j = end + len(close)
            elif c == "(":
                depth += 1
                j += 1
            elif c == ")":
                j += 1
                if depth == 0:
                    break
                depth -= 1
            elif c.isspace():
                j += 1
            else:
                start = j
                while j < n and not text[j].isspace() and text[j] not in "()#":
                    if text[j] == '"':
                        _, j = _cmake_quoted(text, j)
                    else:
                        j += 2 if text[j] == "\\" else 1
                args.append(text[start:j])
        calls.append((line, name.group(0).lower(), args))
        i = j
    return calls


# What the app's CMake files may use (task 028): per-source and per-target
# properties only from these lists, definitions only with a literal name,
# include() only of a CMake module by name, compile options without a
# variable. No COMPILE_DEFINITIONS/OPTIONS/FLAGS, CMAKE_*_FLAGS or module
# path anywhere, no cmake_language() or precompiled header, and no piece
# of HW_TEST_SEAMS outside the seamed tests' definitions.
SOURCE_PROPERTIES = {"QT_RESOURCE_ALIAS", "QT_QML_SINGLETON_TYPE"}
TARGET_PROPERTIES = {"QT_QML_MODULE_NO_IMPORT_SCAN", "AUTOMOC", "LIBRARY_OUTPUT_DIRECTORY", "OUTPUT_NAME"}
SET_PROPERTIES = {"CMAKE_CONFIGURE_DEPENDS", "QT_ENABLE_QML_DEBUG"}
DEFINITION_COMMANDS = {"target_compile_definitions", "add_compile_definitions", "add_definitions"}
OPTION_COMMANDS = {"add_compile_options", "target_compile_options"}
CMAKE_BANNED_COMMANDS = {"cmake_language", "target_precompile_headers", "variable_watch"}
CMAKE_BANNED_WORDS = re.compile(
    r"COMPILE_DEFINITIONS|COMPILE_FLAGS|COMPILE_OPTIONS|CMAKE_MODULE_PATH|CMAKE_PROJECT_\w*INCLUDE"
    r"|CMAKE_\w*_FLAGS|PRECOMPILE_HEADERS", re.I)
SEAM_PIECE = re.compile(r"SEAM|HW_TEST(?![A-Za-z0-9]|_[A-Za-z0-9])|HW_TEST_(?![A-Za-z0-9])")
SCOPES = {"PRIVATE", "PUBLIC", "INTERFACE"}
IDENTIFIER = re.compile(r"[A-Za-z_]\w*")


def _properties(args, after):
    """The property names of a `... PROPERTIES name value ...` call (None: no PROPERTIES)."""
    if after not in args:
        return None
    rest = args[args.index(after) + 1:]
    return rest[0::2]


def cmake_call_problems(calls, where, tests):
    """The task 028 rules for one CMake file's calls; tests: it is app/tests/CMakeLists.txt."""
    found = []
    for line, command, args in calls:
        at = "%s:%d: " % (where, line)
        seamed = False
        if command in CMAKE_BANNED_COMMANDS:
            found.append(at + command + "() (not in the app's build)")
        if command == "include" and (not args or not re.fullmatch(r"[A-Za-z0-9_]+", args[0])):
            found.append(at + "include() only of a CMake module by name")
        if command == "add_subdirectory" and args[:1] != ["tests"]:
            found.append(at + "add_subdirectory() only of tests")
        if command == "set_source_files_properties":
            names = _properties(args, "PROPERTIES")
            if names is None or any(name not in SOURCE_PROPERTIES for name in names):
                found.append(at + "set_source_files_properties() only with %s" % ", ".join(sorted(SOURCE_PROPERTIES)))
        if command in ("set_target_properties", "set_directory_properties"):
            names = _properties(args, "PROPERTIES")
            if names is None or any(name not in TARGET_PROPERTIES for name in names):
                found.append(at + "%s() only with %s" % (command, ", ".join(sorted(TARGET_PROPERTIES))))
        if command == "set_property":
            names = _properties(args, "PROPERTY")
            if not names or names[0] not in SET_PROPERTIES or "SOURCE" in args:
                found.append(at + "set_property() only of %s" % ", ".join(sorted(SET_PROPERTIES)))
        if command in DEFINITION_COMMANDS:
            values = args[1:] if command == "target_compile_definitions" else args
            for value in values:
                if value in SCOPES:
                    continue
                if command == "add_definitions":
                    if not value.startswith("-D"):
                        found.append(at + "add_definitions() only of -D<name>")
                        continue
                    value = value[2:]
                name = value.split("=", 1)[0]
                if not IDENTIFIER.fullmatch(name):
                    found.append(at + "a definition whose name is not written out: " + name[:40])
                elif name == SEAM_MACRO:
                    seamed = True
                    if not (tests and command == "target_compile_definitions" and args[0] in SEAM_TARGETS
                            and args[1:2] == ["PRIVATE"]):
                        found.append(at + "HW_TEST_SEAMS only on a seamed test target")
        if command in OPTION_COMMANDS:
            for value in args:
                if "${" in value or re.search(r"(?:^|[:>])-(?:include|imacros)\b|--include", value):
                    found.append(at + "a compile option from a variable, or a forced include: " + value[:40])
                for name in re.findall(r"(?:^|[:>])[-/]D([^=>]*)", value):
                    if not IDENTIFIER.fullmatch(name) or name == SEAM_MACRO:
                        found.append(at + "a -D option that is not a plain, allowed name: " + name[:40])
        for value in args:
            if CMAKE_BANNED_WORDS.search(value):
                found.append(at + "a compile setting the app's build does not use: " + CMAKE_BANNED_WORDS.search(value).group(0))
            pieces = SEAM_PIECE.findall(value)
            if pieces and not (seamed and value == SEAM_MACRO):
                found.append(at + "a piece of HW_TEST_SEAMS: " + value[:40])
    return found


def read_text(path):
    if path.is_symlink() or not path.is_file():
        return None
    return path.read_text(encoding="utf-8", errors="replace")


def gsettings_problems(cpp, header, where="TextScale.cpp"):
    """Problems in the one gsettings reader's text (cpp) and its header's text."""
    found = []
    made = 0
    cpp, header = joined(cpp), joined(header)
    lines = cpp.splitlines()
    for number, line in enumerate(lines, 1):
        at = "%s:%d" % (where, number)
        whole = flat(line)
        for match in PROCESS.finditer(line):
            rest, before = line[match.end():], line[:match.start()]
            if match.group(0) != "QProcess":
                pass
            elif whole == "#include <QProcess>" or GSETTINGS_MEMBERS.match(rest):
                continue
            elif re.search(r"qobject_cast\s*<\s*$", before) and re.match(r"\s*\*\s*>", rest):
                continue
            elif whole == GSETTINGS_NEW:
                made += 1
                if made == 1:
                    continue
                found.append(at + ": a second QProcess (only the one gsettings read)")
                continue
            found.append(at + ": QProcess/KProcess outside ProcessRunner and the one gsettings read")
        if GSETTINGS_CALLS.search(line) and whole not in GSETTINGS_CALL_LINES:
            found.append(at + ": a program start that is not the pinned gsettings read")
    found += gsettings_literals(cpp, where)
    found += gsettings_literals(header, where.replace(".cpp", ".h"))
    found += seam_problems(cpp, "TextScale.cpp", where)
    found += seam_problems(header, "TextScale.h", where.replace(".cpp", ".h"))
    if made:
        flats = [flat(line) for line in lines]
        for required in GSETTINGS_REQUIRED:
            if flats.count(required) != 1:
                found.append("%s: not exactly once: %s" % (where, required))
        if [flat(line) for line in header.splitlines()].count(GSETTINGS_CONSTANT) != 1:
            found.append("%s: TextScale.h does not pin %s" % (where, GSETTINGS_CONSTANT))
    return found


def gsettings_reader(path):
    return path.resolve() == GSETTINGS_CPP


def read_header():
    """The real TextScale.h's text (empty if missing or a symlink)."""
    if GSETTINGS_HEADER.is_symlink() or not GSETTINGS_HEADER.is_file():
        return ""
    return GSETTINGS_HEADER.read_text(encoding="utf-8", errors="replace")


def banned(line, reader=False):
    """The first BANNED word of line; reader: the Settings portal's names are not counted."""
    return BANNED.search(SETTINGS_NAMES.sub(" ", line) if reader else line)


def reviewed_link_out(data):
    return hashlib.sha256(data).hexdigest() == LINK_OUT_SHA256


def problems(folder, synced=False, roots=()):
    """Problems under folder; synced: it is the synced plasmoid, where the one LinkOut.js may open a URL.
    roots: every folder being scanned (an #include target outside them is scanned here)."""
    found = []
    link_out = (folder / LINK_OUT).resolve() if synced else None
    followed = set()

    def gate_allowed(path, text):
        """Whether the GATE words are fine in this file (exact name, directly in the synced folder)."""
        if not synced or path.parent.resolve() != folder.resolve():
            return False
        if path.name in GATE_FILES:
            return True
        return path.name in GATE_ACCEPT_FILES and not GATE.search(ACCEPT.sub("", text))

    for path in sorted(folder.rglob("*")):
        if path.is_symlink():
            found.append("%s: a symlink (not followed)" % path)
            continue
        if not path.is_file():
            continue
        data = path.read_bytes()
        if link_out is not None and path.resolve() == link_out:
            if reviewed_link_out(data):
                continue
            found.append("%s: not the reviewed LinkOut.js (only its exact bytes may open a URL)" % path)
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError:
            found.append("%s: not UTF-8 text (not scanned)" % path)
            continue
        gated = not gate_allowed(path, text)
        reader = settings_reader(path)
        found += file_problems(path, text, gated, reader)
        if is_c(path):
            found += include_problems(path, text, list(roots) or [folder.resolve()], followed)
    return found


def file_problems(path, text, gated=True, reader=False):
    """One file's problems (its text joined first, as the compiler reads it)."""
    found = []
    text = joined(text)
    for number, line in enumerate(text.splitlines(), 1):
        where = "%s:%d" % (path, number)
        match = GATE.search(line) if gated else None
        if match:
            found.append(where + ": " + match.group(0).strip() + " (only the synced ChatWebView.qml and LinkOut.js)")
        match = banned(line, reader)
        if match:
            found.append(where + ": " + match.group(0).strip())
        if PROCESS.search(line) and not exempt(path) and not gsettings_reader(path):
            found.append(where + ": QProcess/KProcess outside ProcessRunner")
    if gsettings_reader(path):
        found += gsettings_problems(text, read_header(), str(path))
    elif seam_kind(path) != "TextScale.h":
        found += seam_problems(text, seam_kind(path), str(path))
    if seam_kind(path) is None and is_c(path):
        found += hardening_problems(text, None, str(path))
    return found


def include_problems(path, text, roots, followed):
    """Problems of path's quoted #include targets: `..`, absolute or unknown names, and a target
    outside roots scanned as the app's code (and what it includes, once each)."""
    found = []
    for number, name, target in includes(path, text):
        at = "%s:%d: " % (path, number)
        if Path(name).is_absolute() or ".." in Path(name).parts:
            found.append(at + "an #include outside its folder: " + name)
        if target is None:
            if Path(name).name not in GENERATED_INCLUDES and not name.endswith(".moc") \
                    and not Path(name).name.startswith(("moc_", "ui_")):
                found.append(at + "an #include the check can't find (not scanned): " + name)
            continue
        if target.is_symlink():
            found.append(at + "an #include of a symlink (not followed): " + name)
            continue
        resolved = target.resolve()
        if resolved in followed or any(resolved.is_relative_to(root) for root in roots):
            continue
        followed.add(resolved)
        try:
            included = resolved.read_bytes().decode("utf-8")
        except (OSError, UnicodeDecodeError):
            found.append(at + "an #include that is not UTF-8 text (not scanned): " + name)
            continue
        found += file_problems(resolved, included)
        found += include_problems(resolved, included, roots, followed)
    return found


def scan(folders, synced=None):
    """Problems in folders and (with the LinkOut.js exception) in the synced folder."""
    found = []
    targets = [(folder, False) for folder in folders]
    if synced is not None:
        targets.append((synced, True))
    roots = [Path(folder).resolve() for folder, _ in targets if Path(folder).is_dir()]
    for folder, is_synced in targets:
        path = Path(folder)
        if path.is_symlink() or not path.is_dir():
            found.append(folder + ": not a folder")
            continue
        found += problems(path, is_synced, roots)
    return found


# --self-test: each row is a file that must be found; CLEAN must not be.
ROWS = [
    ("mjs module", "c.mjs", "export function go(u) { Qt.openUrlExternally(u) }\n"),
    ("cjs script", "c.cjs", "Qt.openUrlExternally(u)\n"),
    ("unknown suffix", "c.weird", "Qt.openUrlExternally(u)\n"),
    ("split name, openUrl piece", "a.qml", "Item { function go(u) { Qt[\"openUrl\" + \"Externally\"](u) } }\n"),
    ("split name, UrlExternally piece", "a.js", "var f = \"open\" + \"UrlExternally\"\n"),
    ("split name, quoted Externally piece", "a.js", "var f = \"openU\"; f += 'rlExternally'\n"),
    ("split name, openUrl and two more pieces", "a.js", "var f = \"openUrl\" + \"Ext\" + \"ernally\"\n"),
    ("openUrl alone", "s.cpp", "services->openUrl(u);\n"),
    ("bracket access on Qt", "a.js", "var f = Qt [name]\n"),
    ("Qt aliased", "a.js", "var q = Qt;\n"),
    ("Qt handed to a call", "a.js", "run(Qt, name)\n"),
    ("QPlatformServices", "s.cpp", "QGuiApplicationPrivate::platformIntegration()->services()->openUrl(u);\n"),
    ("QPlatformServices by name", "s.h", "#include <qpa/qplatformservices.h>\nQPlatformServices *s;\n"),
    ("QDesktopServices", "e.cpp", "QDesktopServices::openUrl(u);\n"),
    ("KIO OpenUrlJob", "k.cpp", "auto *job = new KIO::OpenUrlJob(u);\n"),
    ("fork", "f.cpp", "pid_t pid = fork();\n"),
    ("vfork", "f.cpp", "pid_t pid = ::vfork ();\n"),
    ("clone", "f.cpp", "clone(fn, stack, flags, arg);\n"),
    ("execvpe", "x.cpp", "execvpe(\"prog\", argv, envp);\n"),
    ("execle", "x.cpp", "execle(\"/bin/prog\", \"prog\", nullptr, envp);\n"),
    ("execveat", "x.cpp", "execveat(fd, \"\", argv, envp, AT_EMPTY_PATH);\n"),
    ("fexecve", "x.cpp", "fexecve(fd, argv, envp);\n"),
    ("execv", "x.cc", "execv(path, argv);\n"),
    ("posix_spawn", "x.cxx", "posix_spawn(&pid, path, nullptr, nullptr, argv, envp);\n"),
    ("posix_spawnp", "x.hpp", "posix_spawnp(&pid, \"prog\", nullptr, nullptr, argv, envp);\n"),
    ("popen", "x.cpp", "FILE *f = popen(\"prog\", \"r\");\n"),
    ("system", "x.cpp", "std::system(\"prog\");\n"),
    ("wordexp", "x.cpp", "wordexp(\"$(prog)\", &w, 0);\n"),
    ("startDetached", "x.cpp", "Runner::startDetached(\"prog\");\n"),
    ("xdg-open", "x.js", "var p = \"xdg-open\"\n"),
    ("kde-open", "x.js", "var p = \"kde-open5\"\n"),
    ("gio open", "x.sh", "gio open \"$1\"\n"),
    ("gtk-launch", "x.sh", "gtk-launch app\n"),
    ("OpenURI portal", "p.cpp",
     "QDBusMessage::createMethodCall(\"org.freedesktop.portal.Desktop\", \"/org/freedesktop/portal/desktop\",\n"
     "    \"org.freedesktop.portal.OpenURI\", \"OpenURI\");\n"),
    ("OpenURI portal, split service", "p.cpp", "QString s = QStringLiteral(\"org.freedesktop.\") + \"portal.Desktop\";\n"),
    ("OpenURI method alone", "p.cpp", "call(\"OpenURI\");\n"),
    ("portal OpenFile", "p.cpp", "call(QStringLiteral(\"OpenFile\"));\n"),
    ("FileManager1", "p.cpp", "QString s = \"org.freedesktop.FileManager1\";\n"),
    ("QProcess", "q.cpp", "QProcess p;\n"),
    ("KProcess", "q.cpp", "KProcess p;\n"),
    ("QProcess in a ProcessRunner.cpp elsewhere", "sub/ProcessRunner.cpp", "QProcess p;\n"),
    ("QProcess in a src/ProcessRunner.cpp elsewhere", "src/ProcessRunner.cpp", "QProcess p;\n"),
    ("LinkOut import", "e.qml", "import \"qrc:/qt/qml/Hearthwire/Plasmoid/LinkOut.js\" as Out\n"),
    ("LinkOut.open call", "e.js", "LinkOut.open(url)\n"),
    ("openHttps call", "e.qml", "Item { function f(w) { w.openHttps(\"https://y.example/\") } }\n"),
    ("acceptExternal call", "e.qml", "Item { function f(w) { w.acceptExternal() } }\n"),
    ("externalUrl assigned", "e.qml", "Item { function f(w) { w.externalUrl = \"https://x.example/\" } }\n"),
    ("externalUrl bound", "e.qml", "Item { externalUrl: \"https://x.example/\" }\n"),
    ("externalUrl bound after a brace", "e.qml", "Item { id: x; externalUrl: \"https://x.example/\" }\n"),
    ("property externalUrl", "e.qml", "Item { property string externalUrl: \"\" }\n"),
    ("externalUrl +=", "e.js", "w.externalUrl += \"x\"\n"),
    ("auditor Evil.qml", "Evil.qml",
     "import QtQuick\nimport \"qrc:/qt/qml/Hearthwire/Plasmoid/LinkOut.js\" as Out\n"
     "Item { Component.onCompleted: Out.open(\"http://127.0.0.1:9/x\") ; function f(w) { "
     "w.externalUrl = \"https://x.example/\"; w.acceptExternal(); w.openHttps(\"https://y.example/\") } }\n"),
    ("commented-out call", "c.qml", "// Qt.openUrlExternally(u)\n"),
    ("in a .in template", "AboutInfo.h.in", "#define X QDesktopServices\n"),
    ("syscall execve (audit-1 L1)", "x.cpp", "::syscall(SYS_execve, \"/bin/true\", nullptr, nullptr);\n"),
    ("syscall with a number", "x.cpp", "long r = syscall (59, p, a, e);\n"),
    ("SYS_clone3 alone", "x.cpp", "long n = SYS_clone3;\n"),
    ("SYS_vfork alone", "x.cpp", "auto n = SYS_vfork;\n"),
    ("__NR_execveat alone", "x.cpp", "long n = __NR_execveat;\n"),
    ("a seam name in another file", "x.cpp", "TextScale::setFallbackProgram(p);\n"),
    ("helperProgram in QML", "x.qml", "Item { property string p: runner.helperProgram() }\n"),
    ("HW_TEST_SEAMS defined in another file", "x.h", "#define HW_TEST_SEAMS\n"),
    ("an HW_TEST_SEAMS block in another file", "x.cpp", "#ifdef HW_TEST_SEAMS\nint x;\n#endif\n"),
    ("startFallback in another file", "x.cpp", "scale->startFallback();\n"),
    # task 028 (026 audit-2 L3 G): token pasting kept in another header,
    # and a program variable named outside its file.
    ("G: a pasting macro in another header", "x.h", "#define HW_CAT(a, b) a##b\n"),
    ("G: a pasting macro as a digraph", "x.h", "%:define HW_CAT(a, b) a%:%:b\n"),
    ("a program variable named in another file", "x.cpp", "extern const QString s_fallbackProgram;\n"),
    ("an #include through a macro", "x.cpp", "#define HW_INC \"evil.inc\"\n#include HW_INC\n"),
    ("an #include of an absolute path", "x.cpp", "#include \"/tmp/evil.inc\"\n"),
    ("a spliced QProcess", "x.cpp", "QPro\\\ncess p;\n"),
    ("a spliced startDetached", "x.cpp", "Runner::start\\\nDetached(\"prog\");\n"),
]
CLEAN = {
    "ok.qml": "Item {\n    readonly property bool canOpenExternally: false\n"
              "    function openExternally() { Qt.callLater(go) }\n    property var t: Qt.rgba(0, 0, 0, 1)\n}\n",
    "ok.js": ".pragma library\nvar isApp = false\nfunction f(a) { return a.qtName }\n",
    "ok.cpp": "#include <QRandomGenerator>\nquint32 r = QRandomGenerator::system()->generate();\n"
              "Qt::AlignmentFlag a = Qt::AlignLeft;\nauto c = Qt::DirectConnection;\n"
              "void forkLater();\nint execCount = 0;\n",
    "ok.mjs": "export const qt = 1\n",
    "ok3.qml": "Item { readonly property string url: web ? web.externalUrl : \"\"\n    visible: web.externalUrl !== \"\" }\n",
    "ok2.qml": "Item { property bool x: chatView.web.externalUrl !== \"\"; property var o: externalUrlText }\n",
    "ok.xml": "<entry name=\"openOnStart\" type=\"Bool\"/>\n",
}


INCLUDE_ROWS = 3


# Task 028 (026 audit-2 info E): a quoted #include of a file outside the
# scanned folders is scanned too, and what that file includes.
def include_rows(base):
    failures = []
    rows = [
        ("E: an included tests/ file starts a program", {"src/x.cpp": '#include "../tests/evil.inc"\n',
                                                         "tests/evil.inc": 'QProcess::startDetached("/tmp/x");\n'},
         "tests/evil.inc", "startDetached"),
        ("E: a file the included one includes", {"src/x.cpp": '#include "../tests/a.h"\n', "tests/a.h": '#include "b.inc"\n',
                                                 "tests/b.inc": "QProcess p;\n"}, "tests/b.inc", "QProcess"),
        ("E: the included file pastes a name", {"src/x.cpp": '#include "../other/a.h"\n',
                                               "other/a.h": "#define HW_CAT(a, b) a##b\n"}, "other/a.h", "token pasting"),
    ]
    for index, (name, files, where, word) in enumerate(rows):
        folder = base / ("include%d" % index)
        for relative, text in files.items():
            (folder / relative).parent.mkdir(parents=True, exist_ok=True)
            (folder / relative).write_text(text, encoding="utf-8")
        # Found in the included file itself (scanned), not only as a `..` include.
        target = str((folder / where).resolve()) + ":"
        found = scan([str(folder / "src")])
        if not any(line.startswith(target) and word in line for line in found):
            failures.append("not caught: " + name)
    return failures


# The plasmoid's own LinkOut.js (the reviewed bytes, when it is unchanged).
PLASMOID_LINK_OUT = APP_SRC.parent.parent / "plasmoid" / "contents" / "ui" / LINK_OUT
LINK_OUT_ROWS = 20


def link_out_rows(base):
    """The LinkOut.js exception both ways: allowed only as the exact bytes, directly in --synced."""
    failures = []
    reviewed = PLASMOID_LINK_OUT.read_bytes() if PLASMOID_LINK_OUT.is_file() else b""
    if not reviewed_link_out(reviewed):
        return ["the plasmoid's LinkOut.js is not the pinned bytes (LINK_OUT_SHA256)"]

    def folder(name, files):
        path = base / name
        for relative, data in files.items():
            (path / relative).parent.mkdir(parents=True, exist_ok=True)
            (path / relative).write_bytes(data)
        return path

    good = folder("lo-good", {LINK_OUT: reviewed, "Page.qml": b"Item {}\n"})
    if scan([], str(good)) != []:
        failures.append("the reviewed LinkOut.js in --synced is flagged: " + "; ".join(scan([], str(good))))
    if main(["check", "--synced", str(good)]) != 0:
        failures.append("main() --synced exit code for the reviewed LinkOut.js")
    # Each of these must be found.
    caught = [
        ("the reviewed bytes, folder not given as --synced", [str(good)], None),
        ("the reviewed bytes below --synced", [], folder("lo-sub", {"sub/" + LINK_OUT: reviewed})),
        ("the reviewed bytes under another name", [], folder("lo-name", {"Opener.js": reviewed})),
        ("a line added", [], folder("lo-added", {LINK_OUT: reviewed + b"function again(u) { Qt.openUrlExternally(u) }\n"})),
        ("a trailing newline", [], folder("lo-newline", {LINK_OUT: reviewed + b"\n"})),
        ("changed to open nothing", [], folder("lo-nothing", {LINK_OUT: reviewed.replace(b"Qt.openUrlExternally(url)", b"")})),
        ("another synced file opens a URL", [], folder("lo-other", {LINK_OUT: reviewed,
                                                                    "ChatWebView.qml": b"Item { function f(u) { Qt.openUrlExternally(u) } }\n"})),
    ]
    for name, folders, synced in caught:
        if not scan(folders, None if synced is None else str(synced)):
            failures.append("not caught: LinkOut.js, " + name)
    other = scan([], str(base / "lo-other"))
    if len(other) != 1 or "ChatWebView.qml:1" not in other[0]:
        failures.append("LinkOut.js exception reaches another file: " + "; ".join(other))
    # The gate words (LinkOut, openHttps, acceptExternal, externalUrl =): fine in
    # the synced ChatWebView.qml and LinkOut.js only, directly in --synced.
    words = b'import "LinkOut.js" as LinkOut\nItem { property string externalUrl: ""; function openHttps(u) { LinkOut.open(u) }\n function acceptExternal() { externalUrl = "" } }\n'
    gate_ok = folder("gate-ok", {LINK_OUT: reviewed, "ChatWebView.qml": words,
                                 "ChatView.qml": b"Item { onClicked: chatView.web.acceptExternal() }\n"})
    if scan([], str(gate_ok)):
        failures.append("the gate words in the synced ChatWebView.qml/ChatView.qml are flagged: " + "; ".join(scan([], str(gate_ok))))
    gate_caught = [
        ("ChatWebView.qml, folder not given as --synced", [str(gate_ok)], None),
        ("ChatWebView.qml below --synced", [], folder("gate-sub", {LINK_OUT: reviewed, "sub/ChatWebView.qml": words})),
        ("another synced file", [], folder("gate-other", {LINK_OUT: reviewed, "Evil.qml": words})),
        ("ChatWebView.qml under a lower-case name", [], folder("gate-case", {LINK_OUT: reviewed, "chatwebview.qml": words})),
        ("ChatView.qml opens through openHttps", [], folder("gate-cv1", {LINK_OUT: reviewed,
                                                                         "ChatView.qml": b"Item { function f(w) { w.openHttps(u) } }\n"})),
        ("ChatView.qml assigns externalUrl", [], folder("gate-cv2", {LINK_OUT: reviewed,
                                                                     "ChatView.qml": b"Item { function f(w) { w.externalUrl = u; w.acceptExternal() } }\n"})),
        ("ChatView.qml imports LinkOut", [], folder("gate-cv3", {LINK_OUT: reviewed,
                                                                 "ChatView.qml": b'import "LinkOut.js" as Out\n'})),
        ("acceptExternal in a synced Other.qml", [], folder("gate-cv4", {LINK_OUT: reviewed,
                                                                         "Other.qml": b"Item { onClicked: w.acceptExternal() }\n"})),
    ]
    for name, folders, synced in gate_caught:
        if not scan(folders, None if synced is None else str(synced)):
            failures.append("not caught: gate words, " + name)
    link = base / "lo-link"
    link.mkdir()
    (link / LINK_OUT).symlink_to(good / LINK_OUT)
    if not scan([], str(link)):
        failures.append("not caught: LinkOut.js, a symlink to the reviewed bytes")
    return failures


# Task 026: the Settings portal reader's exception both ways.
SETTINGS_LINES = [
    'static constexpr char PortalService[] = "org.freedesktop.portal.Desktop";',
    'static constexpr char PortalPath[] = "/org/freedesktop/portal/desktop";',
    'static constexpr char PortalInterface[] = "org.freedesktop.portal.Settings";',
    '//   (org.freedesktop.portal.Settings ReadOne, or Read on a version 1',
]
SETTINGS_CAUGHT = [
    ("OpenURI interface", '"org.freedesktop.portal.OpenURI"'),
    ("OpenURI after the Settings name", '"org.freedesktop.portal.Settings", "OpenURI"'),
    ("a longer name", '"org.freedesktop.portal.SettingsX"'),
    ("a name below Settings", '"org.freedesktop.portal.Settings.OpenURI"'),
    ("a name below Desktop", '"org.freedesktop.portal.Desktop.Foo"'),
    ("another object path", '"/org/freedesktop/portal/desktop/request"'),
    ("the bare prefix", 'QString("org.freedesktop.portal") + x'),
    ("a split service name", '"org.freedesktop." + "portal.Desktop"'),
    ("OpenFile", 'call(QStringLiteral("OpenFile"));'),
    ("FileManager1", '"org.freedesktop.FileManager1"'),
    ("openUrl", 'services->openUrl(u);'),
]
SETTINGS_ROWS = len(SETTINGS_LINES) + len(SETTINGS_CAUGHT) + 4


def settings_reader_rows(base):
    failures = []
    for line in SETTINGS_LINES:
        if banned(line, True):
            failures.append("the Settings reader's own line is flagged: " + line)
        if not banned(line, False):
            failures.append("not caught outside the Settings reader: " + line)
    for name, line in SETTINGS_CAUGHT:
        if not banned(line, True):
            failures.append("not caught in the Settings reader: " + name)
    # The exception is the real files' paths only, and QProcess stays banned there.
    if not settings_reader(APP_SRC / "TextScale.cpp") or not settings_reader(APP_SRC / "TextScale.h"):
        failures.append("the Settings reader's own files are not exempt")
    elsewhere = base / "reader" / "src"
    elsewhere.mkdir(parents=True)
    (elsewhere / "TextScale.cpp").write_text(SETTINGS_LINES[0] + "\n", encoding="utf-8")
    if settings_reader(elsewhere / "TextScale.cpp") or not scan([str(base / "reader")]):
        failures.append("Settings reader exception is not path-exact")
    if exempt(APP_SRC / "TextScale.cpp") or gsettings_reader(APP_SRC / "TextScale.h"):
        failures.append("QProcess is allowed in the Settings reader beyond the one gsettings read")
    if not BANNED.search("org.freedesktop.portal.Settings"):
        failures.append("the portal's names are no longer banned anywhere else")
    return failures


# Task 026 decision-1 Q1: the gsettings exception both ways, on the real
# TextScale.cpp/.h text (read only), mutated in memory.
GSETTINGS_CPP_MUTATIONS = [
    ("a second QProcess, the same line", None, GSETTINGS_NEW),
    ("a second QProcess, another name", None, "auto *other = new QProcess(this);"),
    ("a QProcess on the stack", None, "QProcess p;"),
    ("a make_unique QProcess", None, "auto p = std::make_unique<QProcess>();"),
    ("QProcess::execute", None, 'QProcess::execute(QStringLiteral("/usr/bin/gsettings"), {});'),
    ("KProcess", None, "KProcess p;"),
    ("a program given to start()", None, 'process->start(QStringLiteral("/usr/bin/gsettings"), {});'),
    ("startCommand", None, 'process->startCommand(QStringLiteral("gsettings get x y"));'),
    ("a non-absolute program", "process->setProgram(program.absoluteFilePath());",
     'process->setProgram(QStringLiteral("gsettings"));'),
    ("a non-absolute default", "QString::fromLatin1(TextScale::GsettingsProgram);", 'QStringLiteral("gsettings");'),
    ("the absolute check dropped", "!program.isAbsolute() || ", ""),
    ("other arguments", 'QStringLiteral("get")', 'QStringLiteral("set")'),
]
GSETTINGS_HEADER_MUTATIONS = [
    ("a non-absolute program", '"/usr/bin/gsettings"', '"gsettings"'),
    ("another absolute program", '"/usr/bin/gsettings"', '"/tmp/gsettings"'),
    ("a second gsettings name", None, 'static constexpr char Other[] = "/usr/local/bin/gsettings";'),
]
GSETTINGS_ROWS = 1 + len(GSETTINGS_CPP_MUTATIONS) + len(GSETTINGS_HEADER_MUTATIONS) + 3


def mutated(text, old, new):
    """text with old replaced by new (or new added as a line); None if old is not in text."""
    if old is None:
        return text + new + "\n"
    return text.replace(old, new, 1) if old in text else None


def gsettings_rows(base):
    failures = []
    cpp = GSETTINGS_CPP.read_text(encoding="utf-8")
    header = read_header()
    clean = gsettings_problems(cpp, header)
    if clean:
        failures.append("the real gsettings reader is flagged: " + "; ".join(clean))
    for name, old, new in GSETTINGS_CPP_MUTATIONS:
        text = mutated(cpp, old, new)
        if text is None:
            failures.append("gsettings row out of date (TextScale.cpp has no %r): %s" % (old, name))
        elif not gsettings_problems(text, header):
            failures.append("not caught in TextScale.cpp: " + name)
    for name, old, new in GSETTINGS_HEADER_MUTATIONS:
        text = mutated(header, old, new)
        if text is None:
            failures.append("gsettings row out of date (TextScale.h has no %r): %s" % (old, name))
        elif not gsettings_problems(cpp, text):
            failures.append("not caught in TextScale.h: " + name)
    # Path-exact: the same text anywhere else, or in the header, is a QProcess problem.
    if not gsettings_reader(GSETTINGS_CPP) or gsettings_reader(GSETTINGS_HEADER) or exempt(GSETTINGS_CPP):
        failures.append("the gsettings exception is not exactly TextScale.cpp")
    for relative in ("src/TextScale.cpp", "Other.cpp"):
        folder = base / ("gs-" + relative.replace("/", "-"))
        (folder / relative).parent.mkdir(parents=True)
        (folder / relative).write_text(cpp, encoding="utf-8")
        if not any("QProcess" in line for line in scan([str(folder)])):
            failures.append("not caught: the gsettings reader's text in " + relative)
    return failures


# Task 026 audit-1 M1: the test seams, on the real files' text (read only),
# mutated in memory: (name, file, old, new); old None adds new as a line.
SEAM_MUTATIONS = [
    ("A: main.cpp sets the fallback program from the environment", "main.cpp", None,
     'TextScale::setFallbackProgram(QString::fromLocal8Bit(qgetenv("HW_TS_PROG")));'),
    ("A: main.cpp sets the helper program", "main.cpp", None,
     'ProcessRunner::setHelperProgram(QString::fromLocal8Bit(qgetenv("HW_PY")));'),
    ("A: the setter inside main.cpp's block", "main.cpp", '#error "test seams are for test targets only',
     'TextScale::setFallbackProgram(QStringLiteral("/tmp/x")); //'),
    ("main.cpp defines HW_TEST_SEAMS", "main.cpp", '#include "AppTools.h"',
     '#define HW_TEST_SEAMS\n#include "AppTools.h"'),
    ("B: TextScale.cpp reassigns the program", "TextScale.cpp", None,
     's_fallbackProgram = QStringLiteral("/usr/bin/anything");'),
    ("B: a second startFallback() call", "TextScale.cpp", None, "startFallback();"),
    ("B: both on one line", "TextScale.cpp", None,
     's_fallbackProgram = QStringLiteral("/usr/bin/anything"); startFallback();'),
    ("B: reassigned inside the test block", "TextScale.cpp", "    s_fallbackProgram = absolutePath;",
     '    s_fallbackProgram = QStringLiteral("/usr/bin/anything");'),
    ("startFallback through a pointer", "TextScale.cpp", None,
     "QTimer::singleShot(0, this, &TextScale::startFallback);"),
    ("TextScale.cpp defines HW_TEST_SEAMS", "TextScale.cpp", '#include "TextScale.h"',
     '#define HW_TEST_SEAMS\n#include "TextScale.h"'),
    ("the setter out of the test block (cpp)", "TextScale.cpp",
     "#ifdef HW_TEST_SEAMS\nvoid TextScale::setFallbackProgram", "void TextScale::setFallbackProgram"),
    ("the program variable not const outside the block", "TextScale.cpp",
     "const QString s_fallbackProgram", "QString s_fallbackProgram"),
    ("the setter in the #else branch", "TextScale.cpp",
     "const QString s_fallbackProgram = QString::fromLatin1(TextScale::GsettingsProgram);",
     "const QString s_fallbackProgram = QString::fromLatin1(TextScale::GsettingsProgram);\n"
     "void TextScale::setFallbackProgram(const QString &) {}"),
    ("the setter out of the test block (header)", "TextScale.h", "#ifdef HW_TEST_SEAMS\n", ""),
    ("#ifndef instead of #ifdef (header)", "TextScale.h", "#ifdef HW_TEST_SEAMS", "#ifndef HW_TEST_SEAMS"),
    ("#if defined() instead of #ifdef", "TextScale.h", "#ifdef HW_TEST_SEAMS", "#if defined(HW_TEST_SEAMS)"),
    ("ProcessRunner.cpp reassigns the program", "ProcessRunner.cpp", None,
     's_program = QStringLiteral("/tmp/python3");'),
    ("ProcessRunner.cpp defines HW_TEST_SEAMS", "ProcessRunner.cpp", None, "#define HW_TEST_SEAMS"),
    ("the helper setter out of the test block (header)", "ProcessRunner.h", "#ifdef HW_TEST_SEAMS\n", ""),
    ("the helper setter out of the test block (cpp)", "ProcessRunner.cpp",
     "#ifdef HW_TEST_SEAMS\nvoid ProcessRunner::setHelperProgram", "void ProcessRunner::setHelperProgram"),
    ("#undef HW_TEST_SEAMS", "ProcessRunner.h", None, "#undef HW_TEST_SEAMS"),
]
# Task 028 (026 audit-2 L3): the auditor's bypasses, each a list of
# (old, new) edits of one real seam file (old None adds new at the end).
C_SPLICE = "#ifndef HW_TEST_\\\nSEAMS\n#define HW_TEST_\\\nSEAMS\n#endif\n"
HARDENING_MUTATIONS = [
    ("C: a spliced #define HW_TEST_SEAMS at the top", "TextScale.cpp", [('#include "TextScale.h"', C_SPLICE + '#include "TextScale.h"')]),
    ("C: the spliced define, an assign() in a seam block, the setter in #ifdef QT_TESTLIB_LIB", "TextScale.cpp", [
        ('#include "TextScale.h"', C_SPLICE + '#include "TextScale.h"'),
        ("#ifdef HW_TEST_SEAMS\nvoid TextScale::setFallbackProgram(const QString &absolutePath)\n{\n    s_fallbackProgram = absolutePath;\n}\n",
         "#ifdef HW_TEST_SEAMS\nstatic void assign(const QString &absolutePath)\n{\n    s_fallbackProgram = absolutePath;\n}\n"
         "#ifdef QT_TESTLIB_LIB\nvoid TextScale::setFallbackProgram(const QString &absolutePath)\n{\n    assign(absolutePath);\n}\n"),
        ("    return s_fallbackProgram;\n}\n#endif", "    return s_fallbackProgram;\n}\n#endif\n#endif"),
        (None, '#ifdef HW_TEST_SEAMS\n#ifndef QT_TESTLIB_LIB\nvoid hw() { assign(qEnvironmentVariable("HW_TS_PROG")); }\n#endif\n#endif'),
    ]),
    ("G: ## and const_cast write the const program", "TextScale.cpp", [
        (None, '#define HW_CAT(a, b) a##b\nvoid hw() { const_cast<QString &>(HW_CAT(s_fallback, Program)) = qEnvironmentVariable("HW_TS_PROG"); }')]),
    ("a #define as a digraph", "TextScale.cpp", [(None, "%:define HW_X 1")]),
    ("a #define behind a comment", "ProcessRunner.cpp", [(None, "#/* x */define HW_X 1")]),
    ("a #define after a block comment's line", "ProcessRunner.h", [(None, "/*\n*/ #define HW_X 1")]),
    ("const_cast in a seam file", "ProcessRunner.cpp", [(None, "void hw(const QString &p) { const_cast<QString &>(p).clear(); }")]),
    ("a C cast to a QString pointer in a seam file", "TextScale.cpp", [(None, "void hw(const QString *p) { ((QString *)p)->clear(); }")]),
    ("another #if in a seam file", "ProcessRunner.h", [(None, "#if 1\n#endif")]),
    ("a line added to a seam block", "ProcessRunner.h", [("    static QString helperProgram();\n", "    static QString helperProgram();\n    static void other();\n")]),
    ("a second seam block", "TextScale.h", [(None, "#ifdef HW_TEST_SEAMS\n#endif")]),
    ("main.cpp's block holds more", "main.cpp", [('#error "test seams are for test targets only (app/tests/CMakeLists.txt)"\n',
                                               '#error "test seams are for test targets only (app/tests/CMakeLists.txt)"\n#else\n')]),
]
CMAKE_HARDENING = [
    ("D: a per-file define built with string(APPEND)", "app", None,
     'set(_hw_s "HW_TEST_")\nstring(APPEND _hw_s "SEAMS")\n'
     "set_source_files_properties(src/TextScale.cpp PROPERTIES COMPILE_DEFINITIONS ${_hw_s})"),
    ("D: set_source_files_properties with a property from a variable", "app", None,
     "set_source_files_properties(src/TextScale.cpp PROPERTIES ${_hw_prop} ${_hw_s})"),
    ("D: set_property on a source", "app", None, "set_property(SOURCE src/TextScale.cpp APPEND PROPERTY COMPILE_DEFINITIONS X)"),
    ("F4: a ${} inside the name", "app", None, 'target_compile_definitions(hwcompat_Kirigami PRIVATE "HW_TEST_${_empty}SEAMS")'),
    ("F4: a name from a variable", "tests", None, "target_compile_definitions(hwcompat_Kirigami PRIVATE ${_hw_s})"),
    ("D: string(CONCAT) of the pieces", "tests", None, 'string(CONCAT _hw_s "HW_TEST" "_SEAMS")'),
    ("D: include() of a file outside app/", "app", None, "include(/srv/elsewhere/evil.cmake)"),
    ("D: include() through a variable", "tests", None, "include(${HW_EVIL})"),
    ("a spliced name in a quoted argument", "app", None, 'add_compile_definitions("HW_TEST_\\\nSEAMS")'),
    ("a forced include", "app", None, "add_compile_options(-include ${CMAKE_CURRENT_SOURCE_DIR}/seams.h)"),
    ("compile options from a variable", "app", None, "add_compile_options(${_hw_flags})"),
    ("CMAKE_CXX_FLAGS", "app", None, 'set(CMAKE_CXX_FLAGS "${CMAKE_CXX_FLAGS} ${_hw_flags}")'),
    ("cmake_language", "tests", None, 'cmake_language(EVAL CODE "${_hw_code}")'),
]

CMAKE_MUTATIONS = [
    ("app/CMakeLists.txt sets it on the app's library", "app", None,
     "target_compile_definitions(hwcompat_Kirigami PRIVATE HW_TEST_SEAMS)"),
    ("app/CMakeLists.txt sets it everywhere", "app", None, "add_compile_definitions(HW_TEST_SEAMS)"),
    ("app/CMakeLists.txt in the flags", "app", None, 'string(APPEND CMAKE_CXX_FLAGS " -DHW_TEST_SEAMS")'),
    ("tests set it on the app's library", "tests", None,
     "target_compile_definitions(hwcompat_Kirigami PUBLIC HW_TEST_SEAMS)"),
    ("tests set it on the app", "tests", None, "target_compile_definitions(hearthwire-hyprland PRIVATE HW_TEST_SEAMS)"),
    ("tests set it on another test", "tests", None, "target_compile_definitions(tst_textscale PRIVATE HW_TEST_SEAMS)"),
    ("tests set it for the folder", "tests", None, "add_compile_definitions(HW_TEST_SEAMS)"),
    ("tests set it on a second line", "tests", None, "target_compile_definitions(hwcompat_Kirigami PUBLIC\n    HW_TEST_SEAMS)"),
]
SEAM_ROWS = 2 + len(SEAM_MUTATIONS) + len(CMAKE_MUTATIONS) + len(HARDENING_MUTATIONS) + len(CMAKE_HARDENING)


def seam_rows():
    failures = []
    texts = {name: read_text(APP_SRC / name) for name in SEAM_KINDS.values()}
    if any(text is None for text in texts.values()):
        return ["a seam file is missing: " + ", ".join(name for name, text in texts.items() if text is None)]

    def check(name, text):
        if name == "TextScale.cpp":
            return gsettings_problems(text, texts["TextScale.h"])
        if name == "TextScale.h":
            return gsettings_problems(texts["TextScale.cpp"], text)
        return seam_problems(text, name, name)

    clean = [line for name, text in texts.items() for line in check(name, text)]
    if clean:
        failures.append("the real seam files are flagged: " + "; ".join(clean))
    for name, file, old, new in SEAM_MUTATIONS:
        text = mutated(texts[file], old, new)
        if text is None:
            failures.append("seam row out of date (%s has no %r): %s" % (file, old, name))
        elif not check(file, text):
            failures.append("not caught: " + name)
    cmake = {"app": read_text(APP_CMAKE), "tests": read_text(TESTS_CMAKE)}
    if None in cmake.values():
        return failures + ["the CMakeLists.txt files are missing"]
    if cmake_problems(cmake["app"], cmake["tests"]):
        failures.append("the real CMakeLists.txt files are flagged: " + "; ".join(cmake_problems(cmake["app"], cmake["tests"])))
    for name, file, edits in HARDENING_MUTATIONS:
        text = texts[file]
        for old, new in edits:
            text = mutated(text, old, new) if text is not None else None
        if text is None:
            failures.append("seam row out of date (%s): %s" % (file, name))
        elif not check(file, text):
            failures.append("not caught: " + name)
    for name, which, old, new in CMAKE_MUTATIONS + CMAKE_HARDENING:
        changed = dict(cmake)
        changed[which] = mutated(cmake[which], old, new)
        if not cmake_problems(changed["app"], changed["tests"]):
            failures.append("not caught: " + name)
    return failures


def self_test():
    failures = []
    with tempfile.TemporaryDirectory(prefix="hw-no-opener-") as scratch:
        base = Path(scratch)
        for index, (name, file, text) in enumerate(ROWS):
            folder = base / ("row%02d" % index)
            target = folder / file
            target.parent.mkdir(parents=True)
            target.write_text(text, encoding="utf-8")
            if not scan([str(folder)]):
                failures.append("not caught: " + name)
        # Not text, and a symlink: neither is scanned, both are problems.
        binary = base / "binary"
        binary.mkdir()
        (binary / "x.bin").write_bytes(b"\xff\xfe\x00openUrl")
        if not scan([str(binary)]):
            failures.append("not caught: a file that isn't UTF-8")
        link = base / "link"
        link.mkdir()
        (link / "l.qml").symlink_to(base / "clean")
        if not scan([str(link)]):
            failures.append("not caught: a symlink")
        if scan([str(base / "missing")]) != [str(base / "missing") + ": not a folder"]:
            failures.append("not caught: a missing folder")
        # The control: nothing found, and main() agrees on both sides.
        clean = base / "clean"
        clean.mkdir()
        for file, text in CLEAN.items():
            (clean / file).write_text(text, encoding="utf-8")
        found = scan([str(clean)])
        if found:
            failures.append("clean control flagged: " + "; ".join(found))
        if main(["check", str(clean)]) != 0 or main(["check", str(base / "row00")]) != 1:
            failures.append("main() exit codes")
        # The exemption is the real runner's path only.
        if not exempt(APP_SRC / "ProcessRunner.cpp") or exempt(clean / "ProcessRunner.cpp"):
            failures.append("ProcessRunner exemption is not path-exact")
        failures += include_rows(base)
        failures += settings_reader_rows(base)
        failures += gsettings_rows(base)
        failures += seam_rows()
        failures += link_out_rows(base)
    for line in failures:
        print(line)
    total = len(ROWS) + 5 + INCLUDE_ROWS + LINK_OUT_ROWS + SETTINGS_ROWS + GSETTINGS_ROWS + SEAM_ROWS
    print("self-test: %d row(s), %d failure(s)" % (total, len(failures)))
    return 1 if failures else 0


def main(argv):
    if len(argv) == 2 and argv[1] == "--self-test":
        return self_test()
    folders = list(argv[1:])
    synced = None
    if "--synced" in folders:
        index = folders.index("--synced")
        if index + 1 >= len(folders) or folders.count("--synced") != 1:
            print(__doc__.splitlines()[-1], file=sys.stderr)
            return 2
        synced = folders[index + 1]
        del folders[index:index + 2]
    if not folders and synced is None:
        print(__doc__.splitlines()[-1], file=sys.stderr)
        return 2
    found = scan(folders, synced)
    # The build files are checked on every run (task 026 audit-1 M1).
    app_cmake, tests_cmake = read_text(APP_CMAKE), read_text(TESTS_CMAKE)
    if app_cmake is None or tests_cmake is None:
        found.append("app/CMakeLists.txt or app/tests/CMakeLists.txt missing (or a symlink)")
    else:
        found += cmake_problems(app_cmake, tests_cmake)
    for line in found:
        print(line)
    print("%d problem(s)" % len(found))
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
