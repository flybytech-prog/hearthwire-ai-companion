#!/usr/bin/env python3
"""ctest: the Hearthwire Omarchy bar plugin source uses only what it may (task 015, phase P).

The plugin runs unsandboxed inside the user's Omarchy shell (ledger row 29).
It may read exactly one file, Hearthwire's own bar file, and show plain text.
This check reads every file of the plugin folder (app/omarchy-bar/hearthwire-usage)
and reports a problem for any construct that could do more:
  process, exec        Process, SplitParser, StdioCollector, execDetached, Quickshell.exec
  io-type              a Quickshell.Io type other than FileView; any QML type outside a fixed list
  network              XMLHttpRequest, WebSocket, fetch(, Socket, DBus, Qt.openUrlExternally
  dynamic-code         Qt.include, Qt.createQmlObject, Qt.createComponent, eval(, Function(,
                       setTimeout/setInterval with a string, a backtick template, Loader, source:,
                       sourceComponent, `.import` in a JS file
  url-literal          a http:, https:, file:, ftp:, ws:, wss: text anywhere in a string
  path-literal         a string that looks like a path, other than the bar file's two parts;
                       Quickshell.env() with a name other than HOME / XDG_STATE_HOME
  file-write           setText(, writeAdapter, atomicWrites, JsonAdapter, adapter:
  text-format          a textFormat other than Text.PlainText; a Text block without it;
                       Label, TextEdit, TextInput and other text types
  import               an import other than QtQuick, Quickshell, Quickshell.Io, "BarLogic.js"
                       (qs.* and every other one refused); an import with `as` except BarLogic
  quickshell-member    a Quickshell.* member other than Quickshell.env
  qt-member            any Qt.* member (the plugin needs none)
  bar-member           a bar.* member other than foreground, background, urgent, fontFamily,
                       barSize, showTooltip, hideTooltip; any bar.run / .run( call;
                       bar.requestPopout / releasePopout
  click                MouseArea, TapHandler, DragHandler, Shortcut, Keys, onClicked and
                       other press/tap/wheel handlers (the widget has no click action)
  pragma               BarLogic.js without `.pragma library`
  manifest             manifest.json keys, values or types other than the fixed set (id hearthwire.usage,
                       kinds ["bar-widget"], entryPoints.barWidget names an existing .qml file,
                       barWidget {displayName, description, category "Status", allowMultiple false,
                       defaultSection "right"}); manifest.json missing
  files                a file type other than .qml, .js, manifest.json, README.md; an executable file
  syntax               an unterminated string or comment
Allow-list layer (review P, the deny rules above stay as a second net):
  identifier           every name in the sources must be in ALLOWED_IDS (so no Qt, eval, Function,
                       constructor, globalThis, this, Component, DesktopEntries ...)
  regex                any `/` that is not a comment: no regex literals, no division (BarLogic has none)
  index                computed member access except keys[i] / KEYS[i]; optional chaining `?.`
  bar-usage            `bar` only inside the pinned statements (BAR_SNIPPETS): no alias, no other member,
                       showTooltip(root, root.view.tooltip) and hideTooltip(root) exactly
  pin                  exactly one FileView, one `path: root.barPath`, barPath declared exactly as
                       BarLogic.barFilePath(Quickshell.env("HOME"), Quickshell.env("XDG_STATE_HOME")),
                       the Timer calls file.reload()
  literal              every string in the widget QML and BarLogic.js is within the bar charset
                       (short LITERAL_EXCEPTIONS list for escapes and colour codes)
  pin (round 5)       exactly one Item, Text, Timer, HoverHandler, FileView; `parent` only in
                       `anchors.centerIn: parent`; `settings` only in its declaration
Comments are ignored (they are blanked first); string contents are blanked for the
code rules and checked separately. Stdlib only; reads, never writes (--self-test
writes only in its own temporary folder and removes it).
Usage: check_omarchy_bar.py --source <plugin folder> | --self-test --source <plugin folder>
"""

import json
import os
import re
import shutil
import sys
import tempfile
from pathlib import Path

ALLOWED_IMPORTS = {"QtQuick", "Quickshell", "Quickshell.Io"}
ALLOWED_TYPES = {"Item", "Text", "Timer", "HoverHandler", "FileView"}
IO_TYPES = {"Process", "Socket", "SocketServer", "SplitParser", "StdioCollector", "DataStreamParser",
            "JsonAdapter", "JsonObject", "IpcHandler", "FileViewAdapter"}
BAR_MEMBERS = {"foreground", "background", "urgent", "fontFamily", "barSize", "showTooltip", "hideTooltip"}
ALLOWED_PATH_STRINGS = {"/", "/.local/state", "/hearthwire/bar/usage.json"}
ALLOWED_ENV = {"HOME", "XDG_STATE_HOME"}
ALLOWED_SUFFIXES = {".qml", ".js"}
ALLOWED_NAMES = {"manifest.json", "README.md"}

# Every identifier the plugin sources may use (free names, members, QML property names).
# Anything else is refused: a new name needs a review of this list.
ALLOWED_IDS = set("""
Array Date JSON Object isNaN BarLogic FileView HoverHandler Item Text Timer Quickshell
CHARSET_EXTRA CLASSES DASH FORMAT FUTURE_SLACK_MS KEYS MAX_BYTES MAX_TEXT NO_USAGE_TOOLTIP
FAST_RELOAD_MS SLOW_RELOAD_MS reloadInterval STALE_AFTER_MS STAMP_SHAPE VERSION WARN_COLOR
age at bar barFilePath base c catch charAt charCodeAt class clock cls colorFor content d e else evaluate
false fg for foreground format function getHours getMinutes home i if indexOf isArray isPlainString isStamp
keys length library ms n new noUsage nowMs null obj ok opacityFor pad2 parse pragma return role roleFor
s slice sort state text toISOString tooltip true try typeof updatedAt urgent utf8Length v var version
while xdgState
PlainText anchors barPath barSize centerIn color double env family file font fontFamily hideTooltip hover
hovered id implicitHeight implicitWidth interval label moduleName now onFileChanged onHoveredChanged
onLoadFailed onLoaded onTriggered opacity parent path pixelSize printErrors property readonly reload
repeat root running settings showTooltip string textFormat view watchChanges opacityFor
""".split())
KEYWORDS_BEFORE_ARRAY = {"return", "typeof", "in", "else", "of", "new", "case"}
INDEXABLE = {"keys", "KEYS"}
BAR_SNIPPETS = [
    "property var bar: null",
    "root.bar ? root.bar.barSize : 26",
    'root.bar ? root.bar.fontFamily : ""',
    "BarLogic.colorFor(root.view.role, root.bar)",
    "if (!root.bar) return",
    "root.bar.showTooltip(root, root.view.tooltip)",
    "root.bar.hideTooltip(root)",
    "function colorFor(role, bar)",
    '(bar && bar.foreground) ? bar.foreground : "#######"',
    '(bar && bar.urgent) ? bar.urgent : "#######"',
]
BARPATH_DECL = re.compile(
    r'readonly\s+property\s+string\s+barPath\s*:\s*BarLogic\s*\.\s*barFilePath\s*\(\s*'
    r'Quickshell\s*\.\s*env\s*\(\s*"HOME"\s*\)\s*,\s*Quickshell\s*\.\s*env\s*\(\s*"XDG_STATE_HOME"\s*\)\s*\)')
LITERAL_OK = re.compile(r"[A-Za-z0-9 %:.,()/+\n-]*")
# Raw (still escaped) string values BarLogic.js really needs beyond the charset: the en dash
# escape, the charset constant and the "\n" test (backslash escapes), and three colour codes.
LITERAL_EXCEPTIONS = {"\\u2013", " %:.,()/+\\n-", "\\n", "#cccccc", "#f7768e", "#e0af68"}


def snippet_re(snippet):
    out = []
    for part in re.split(r"(\s+)", snippet):
        out.append(r"\s+" if part.isspace() else re.escape(part).replace(r"\#\#\#\#\#\#\#", "#+"))
    return "".join(out)


def check_allowlist(name, nocomment, code, strings, is_js):
    """The allow-list layer: only known names, no regex literals, no computed member access,
    `bar`, Quickshell, FileView.path and the tooltip arguments only in their pinned forms."""
    out = []

    def add(pos, rule, msg):
        out.append((name, line_of(code, pos), rule, msg))

    for m in re.finditer(r"/", code):
        add(m.start(), "regex", "a regular expression or division sign (the plugin source uses neither)")
    for m in re.finditer(r"[^\x09\x0a\x20-\x7e]|\\", code):
        add(m.start(), "syntax", "a backslash or non-ASCII character outside a string")
    for m in re.finditer(r"\?\s*\.(?!\d)", code):
        add(m.start(), "index", "optional chaining")
    scrubbed = re.sub(r"^[ \t]*import\b.*$", lambda mm: " " * len(mm.group(0)), code, flags=re.MULTILINE)
    for m in re.finditer(r"(?<![\w$])[A-Za-z_$][\w$]*", scrubbed):
        if m.group(0) not in ALLOWED_IDS:
            add(m.start(), "identifier", f"name not in the allow-list: {m.group(0)}")
    for m in re.finditer(r"\[", scrubbed):
        before = scrubbed[:m.start()].rstrip()
        tok = re.search(r"[\w$]+$", before)
        indexing = bool(tok and tok.group(0) not in KEYWORDS_BEFORE_ARRAY) or before.endswith((")", "]"))
        if not indexing:
            continue
        end = scrubbed.find("]", m.end())
        inner = scrubbed[m.end():end] if end >= 0 else ""
        if not (tok and tok.group(0) in INDEXABLE and re.fullmatch(r"\s*\w+\s*", inner)):
            add(m.start(), "index", "computed member access (only keys[i] and KEYS[i] are allowed)")

    # `bar`: only in the pinned statements.
    masked = scrubbed
    for snip in BAR_SNIPPETS:
        masked = re.sub(snippet_re(snip), lambda mm: " " * len(mm.group(0)), masked)
    for m in re.finditer(r"(?<![\w$])bar(?![\w$])", masked):
        add(m.start(), "bar-usage", "bar used outside the pinned statements")
    # Quickshell: only the two env calls (names checked above on the raw text).
    envs = re.sub(r'\bQuickshell\s*\.\s*env\s*\(\s*"#{4}"\s*\)|\bQuickshell\s*\.\s*env\s*\(\s*"#{14}"\s*\)',
                  lambda mm: " " * len(mm.group(0)), scrubbed)
    for m in re.finditer(r"(?<![\w$])Quickshell(?![\w$])", envs):
        add(m.start(), "quickshell-member", "Quickshell used other than as Quickshell.env(\"HOME\" or \"XDG_STATE_HOME\")")
    for ln, value in strings:
        if value in LITERAL_EXCEPTIONS or (not is_js and value == "XDG_STATE_HOME"):
            continue
        if not LITERAL_OK.fullmatch(value):
            out.append((name, ln, "literal", f"string outside the bar charset: {value[:40]!r}"))
    if is_js:
        for const, value in (("FAST_RELOAD_MS", 5000), ("SLOW_RELOAD_MS", 60000)):
            if len(re.findall(r"(?<![\w$])%s(?![\w$])" % const, scrubbed)) != 2 or \
                    len(re.findall(r"^var %s = %d[ \t]*$" % (const, value), scrubbed, re.MULTILINE)) != 1:
                out.append((name, 0, "pin", f"{const} must be defined once as `var {const} = {value}` and used once"))
        if not re.search(r"function reloadInterval\(state\) \{\s*return \(state === \"#{2}\" \|\| state === \"#{5}\"\) "
                         r"\? SLOW_RELOAD_MS : FAST_RELOAD_MS\s*\}", scrubbed):
            out.append((name, 0, "pin", "reloadInterval is not the pinned function"))
        return out
    if len(re.findall(r"(?<![\w$])interval(?![\w$])", scrubbed)) != 1 or not re.search(
            r"(?<![\w$.])interval\s*:\s*BarLogic\s*\.\s*reloadInterval\s*\(\s*root\s*\.\s*view\s*\.\s*state\s*\)[ \t]*\n",
            scrubbed):
        out.append((name, 0, "pin", "the Timer interval must be exactly BarLogic.reloadInterval(root.view.state)"))

    # Widget-only pins: one FileView, one path binding, one barPath expression.
    if len(re.findall(r"\bFileView\b", scrubbed)) != 1:
        out.append((name, 0, "pin", "exactly one FileView is allowed"))
    paths = [m.start() for m in re.finditer(r"(?<![\w$])path(?![\w$])", scrubbed)]
    pinned = [m.start() for m in re.finditer(r"(?<![\w$.])path\s*:\s*root\s*\.\s*barPath(?=[ \t]*\n)", scrubbed)]
    if len(paths) != 1 or len(pinned) != 1:
        out.append((name, 0, "pin", "the only `path` allowed is one FileView binding `path: root.barPath`"))
    for tname in sorted(ALLOWED_TYPES):
        found = len(re.findall(r"(?<![\w$.])%s\s*\{" % tname, scrubbed))
        if found != 1:
            out.append((name, 0, "pin", f"exactly one {tname} element is allowed (found {found})"))
    if len(re.findall(r"(?<![\w$])parent(?![\w$])", scrubbed)) != 1 or \
            len(re.findall(r"(?<![\w$.])anchors\s*\.\s*centerIn\s*:\s*parent[ \t]*\n", scrubbed)) != 1:
        out.append((name, 0, "pin", "`parent` is allowed only once, as `anchors.centerIn: parent`"))
    if len(re.findall(r"(?<![\w$])settings(?![\w$])", scrubbed)) != 1 or \
            len(re.findall(r"^[ \t]*property\s+var\s+settings\s*:\s*null[ \t]*$", scrubbed, re.MULTILINE)) != 1:
        out.append((name, 0, "pin", "`settings` is allowed only in its declaration `property var settings: null`"))
    timer = re.search(r"(?<![\w$.])Timer\s*\{", scrubbed)
    if not timer or not re.search(r"\bfile\s*\.\s*reload\s*\(\s*\)", block_after(scrubbed, timer.end() - 1)):
        out.append((name, 0, "pin", "the Timer must call file.reload() (watch fallback)"))
    bar_paths = len(re.findall(r"(?<![\w$])barPath(?![\w$])", scrubbed))
    decls = BARPATH_DECL.findall(nocomment)
    if len(decls) != 1 or bar_paths != 2:
        out.append((name, 0, "pin", "barPath must be declared exactly once as "
                    "BarLogic.barFilePath(Quickshell.env(\"HOME\"), Quickshell.env(\"XDG_STATE_HOME\")) and used once"))
    return out


RULES = ["regex", "identifier", "index", "bar-usage", "pin", "literal", "process", "exec", "io-type", "network", "dynamic-code", "url-literal", "path-literal",
         "file-write", "text-format", "import", "quickshell-member", "qt-member", "bar-member",
         "click", "pragma", "manifest", "files", "syntax"]


def strip(text):
    """Return (nocomment, code, strings, problems): comments blanked; in `code` string
    contents are blanked too; strings is a list of (line, value)."""
    nocomment, code, strings, problems = [], [], [], []
    i, n, line = 0, len(text), 1
    while i < n:
        c = text[i]
        two = text[i:i + 2]
        if two == "//":
            while i < n and text[i] != "\n":
                if ord(text[i]) > 127:
                    problems.append((line, "syntax", "non-ASCII character in a comment"))
                nocomment.append(" ")
                code.append(" ")
                i += 1
        elif two == "/*":
            end = text.find("*/", i + 2)
            if end < 0:
                problems.append((line, "syntax", "unterminated comment"))
                end = n - 2
            for ch in text[i:end + 2]:
                if ord(ch) > 127:
                    problems.append((line, "syntax", "non-ASCII character in a comment"))
                keep = "\n" if ch == "\n" else " "
                line += ch == "\n"
                nocomment.append(keep)
                code.append(keep)
            i = end + 2
        elif c in "\"'`":
            j, buf = i + 1, []
            while j < n and text[j] != c and text[j] != "\n":
                if text[j] == "\\" and j + 1 < n:
                    buf.append(text[j:j + 2])
                    j += 2
                else:
                    buf.append(text[j])
                    j += 1
            if j >= n or text[j] != c:
                problems.append((line, "syntax", "unterminated string"))
                j = min(j, n - 1)
            raw = "".join(buf)
            strings.append((line, raw))
            nocomment.append(text[i:j + 1])
            code.append(c + "#" * len(raw) + c)
            if c == "`":
                problems.append((line, "dynamic-code", "template literal"))
            i = j + 1
        else:
            line += c == "\n"
            nocomment.append(c)
            code.append(c)
            i += 1
    return "".join(nocomment), "".join(code), strings, problems


def line_of(text, pos):
    return text.count("\n", 0, pos) + 1


def block_after(code, brace):
    depth = 0
    for k in range(brace, len(code)):
        if code[k] == "{":
            depth += 1
        elif code[k] == "}":
            depth -= 1
            if depth == 0:
                return code[brace:k + 1]
    return code[brace:]


SIMPLE = [
    ("process", r"\b(Process|SplitParser|StdioCollector)\b", "Process type"),
    ("exec", r"\bexecDetached\b|\bQuickshell\s*\.\s*exec\b|\bexecute\s*\(", "exec call"),
    ("network", r"\b(XMLHttpRequest|WebSocket|WebSocketServer|Socket|SocketServer|DBus\w*)\b|\bfetch\s*\(|"
                r"\bopenUrlExternally\b", "network or D-Bus use"),
    ("dynamic-code", r"\bQt\s*\.\s*(include|createQmlObject|createComponent)\b|\beval\s*\(|\bFunction\s*\(|"
                     r"\bLoader\b|\bsource\s*:|\bsourceComponent\b|\bsetTimeout\s*\(|\bsetInterval\s*\(|"
                     r"^\s*\.import\b", "dynamic code"),
    ("file-write", r"\bsetText\s*\(|\bwriteAdapter\b|\batomicWrites\b|\bJsonAdapter\b|\badapter\s*:", "file write"),
    ("click", r"\b(MouseArea|TapHandler|DragHandler|PointHandler|WheelHandler|Shortcut|PinchHandler)\b|\bKeys\s*\.|"
              r"\bon(Clicked|Pressed|Released|Tapped|PressAndHold|DoubleClicked|Wheel|PressedChanged|"
              r"Canceled)\b|\bTooltip\b", "click or input handler"),
    ("text-format", r"\b(Label|TextEdit|TextInput|TextArea|TextField|StyledText)\b|\bText\s*\.\s*"
                    r"(RichText|StyledText|AutoText|MarkdownText)\b", "other text type or format"),
    ("quickshell-member", r"\bQuickshell\s*\.\s*(?!env\b)\w+", "Quickshell member other than env"),
    ("qt-member", r"\bQt\s*\.\s*(?!include\b|createQmlObject\b|createComponent\b|openUrlExternally\b)\w+", "Qt member"),
    ("url-literal", None, ""),
]


def check_file(name, text, is_js):
    problems = []
    # Raw scan first: the QML/JS engines end a `//` comment at U+2028, U+2029 and a lone CR,
    # which the tokenizer below does not, so such a character could hide code from every rule.
    for m in re.finditer(r"[\u2028\u2029\r\x00-\x08\x0b\x0c\x0e-\x1f\x7f]", text):
        problems.append((name, line_of(text, m.start()), "syntax",
                         f"line separator or control character U+{ord(m.group(0)):04X}"))
    nocomment, code, strings, syntax = strip(text)
    problems += [(name, ln, rule, msg) for ln, rule, msg in syntax]
    # Import lines are judged by the import rule only.
    code = re.sub(r"^[ \t]*import\b.*$", lambda m: " " * len(m.group(0)), code, flags=re.MULTILINE)

    for rule, pattern, msg in SIMPLE:
        if pattern is None:
            continue
        for m in re.finditer(pattern, code, re.MULTILINE):
            problems.append((name, line_of(code, m.start()), rule, f"{msg}: {m.group(0).strip()}"))

    # Imports (QML) and .import (JS).
    for m in re.finditer(r"^\s*import\s+(.*)$", nocomment, re.MULTILINE):
        rest = m.group(1).strip()
        ln = line_of(nocomment, m.start())
        mod = re.fullmatch(r"([A-Za-z_][\w.]*)(\s+\d+(\.\d+)?)?(\s+as\s+(\w+))?", rest)
        js = re.fullmatch(r'"BarLogic\.js"\s+as\s+BarLogic', rest)
        if js:
            continue
        if not mod or mod.group(1) not in ALLOWED_IMPORTS or mod.group(4):
            problems.append((name, ln, "import", f"import not allowed: {rest}"))

    # Types that start a block: Name {   (not after a dot).
    for m in re.finditer(r"(?<![\w.])([A-Z]\w*(?:\.[A-Z]\w*)*)\s*\{", code):
        tname = m.group(1)
        ln = line_of(code, m.start())
        if tname in IO_TYPES:
            problems.append((name, ln, "io-type", f"Quickshell.Io type other than FileView: {tname}"))
        elif tname not in ALLOWED_TYPES:
            problems.append((name, ln, "io-type", f"QML type not in the allowed list: {tname}"))
        if tname == "Text":
            block = block_after(code, m.end() - 1)
            if not re.search(r"\btextFormat\s*:\s*Text\.PlainText\b", block):
                problems.append((name, ln, "text-format", "Text block without textFormat: Text.PlainText"))
    for m in re.finditer(r"\btextFormat\s*([:=])\s*([^\n;}]*)", code):
        if m.group(2).strip() != "Text.PlainText":
            problems.append((name, line_of(code, m.start()), "text-format", f"textFormat is {m.group(2).strip()!r}"))

    # bar.* members and run calls.
    for m in re.finditer(r"\bbar\s*\.\s*(\w+)", code):
        member = m.group(1)
        if member not in BAR_MEMBERS:
            problems.append((name, line_of(code, m.start()), "bar-member", f"bar.{member} is not allowed"))
    for m in re.finditer(r"\.\s*run\s*\(|\b(requestPopout|releasePopout)\b", code):
        problems.append((name, line_of(code, m.start()), "bar-member", f"call not allowed: {m.group(0)}"))

    # Quickshell.env(...) takes one of two names.
    for m in re.finditer(r"\bQuickshell\s*\.\s*env\s*\(\s*(.*?)\s*\)", nocomment):
        if not re.fullmatch(r"\"(%s)\"" % "|".join(ALLOWED_ENV), m.group(1)):
            problems.append((name, line_of(nocomment, m.start()), "path-literal",
                             f"Quickshell.env argument not allowed: {m.group(1)}"))

    # String literals.
    for ln, value in strings:
        if re.search(r"(?i)(?<![A-Za-z0-9_])(https?|file|ftp|wss?|data|qrc|qs|image)\s*:", value) and \
                re.search(r"(?i)(?<![A-Za-z0-9_])(https?|file|ftp|wss?):", value):
            problems.append((name, ln, "url-literal", f"URL scheme in a string: {value[:40]!r}"))
        looks_path = (value.startswith(("/", "~", ".", "$")) or "/." in value or ".config" in value
                      or ".local" in value or "../" in value or "$HOME" in value or "${" in value)
        if looks_path and value not in ALLOWED_PATH_STRINGS and not (name.endswith(".qml") and value == "BarLogic.js"):
            problems.append((name, ln, "path-literal", f"path-like string not allowed: {value[:40]!r}"))

    problems += check_allowlist(name, nocomment, code, strings, is_js)
    if is_js and not re.search(r"^\s*\.pragma\s+library\s*$", nocomment, re.MULTILINE) and name == "BarLogic.js":
        problems.append((name, 1, "pragma", "BarLogic.js has no .pragma library"))
    return problems


MANIFEST_TOP = {"schemaVersion": int, "id": str, "name": str, "version": str, "author": str,
                "license": str, "description": str, "kinds": list, "entryPoints": dict, "barWidget": dict}
MANIFEST_BAR = {"displayName": str, "description": str, "category": str, "allowMultiple": bool,
                "defaultSection": str}
PLAIN = re.compile(r"[A-Za-z0-9 .,()/+-]{1,200}")


def _no_dupes(pairs):
    keys = [k for k, _ in pairs]
    if len(keys) != len(set(keys)):
        raise ValueError("duplicate key")
    return dict(pairs)


def check_manifest(folder):
    def bad(msg):
        return [("manifest.json", 0, "manifest", msg)]

    path = folder / "manifest.json"
    if not path.is_file():
        return bad("manifest.json missing")
    try:
        data = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=_no_dupes)
    except (OSError, ValueError) as exc:
        return bad(f"not valid JSON: {exc}")
    if not isinstance(data, dict):
        return bad("not an object")
    out = []
    for table, spec, where in ((data, MANIFEST_TOP, ""), (data.get("barWidget"), MANIFEST_BAR, "barWidget.")):
        if not isinstance(table, dict):
            out += bad(f"{where or 'top level'} is not an object")
            continue
        if set(table) != set(spec):
            out += bad(f"{where}keys differ: extra {sorted(set(table) - set(spec))}, missing {sorted(set(spec) - set(table))}")
        for key, typ in spec.items():
            val = table.get(key)
            if key in table and (type(val) is not typ):
                out += bad(f"{where}{key} has the wrong type")
            elif typ is str and key in table and not PLAIN.fullmatch(val):
                out += bad(f"{where}{key} is not plain text")
    if data.get("schemaVersion") != 1:
        out += bad("schemaVersion must be 1")
    if data.get("id") != "hearthwire.usage":
        out += bad("id must be hearthwire.usage")
    if data.get("kinds") != ["bar-widget"]:
        out += bad('kinds must be ["bar-widget"]')
    entry = data.get("entryPoints")
    if not (isinstance(entry, dict) and set(entry) == {"barWidget"} and isinstance(entry["barWidget"], str)
            and re.fullmatch(r"[A-Za-z0-9_]+\.qml", entry["barWidget"]) and (folder / entry["barWidget"]).is_file()):
        out += bad("entryPoints must be exactly {barWidget: <an existing .qml file in the folder>}")
    bar = data.get("barWidget")
    if isinstance(bar, dict):
        if bar.get("category") != "Status":
            out += bad('barWidget.category must be "Status"')
        if bar.get("allowMultiple") is not False:
            out += bad("barWidget.allowMultiple must be false")
        if bar.get("defaultSection") != "right":
            out += bad('barWidget.defaultSection must be "right"')
    return out


def check(folder):
    folder = Path(folder)
    problems = []
    if not folder.is_dir():
        return [("", 0, "files", f"not a folder: {folder}")]
    seen = 0
    for path in sorted(folder.rglob("*")):
        rel = str(path.relative_to(folder))
        if path.is_symlink():
            problems.append((rel, 0, "files", "symbolic link"))
            continue
        if path.is_dir():
            continue
        if path.stat().st_mode & 0o111:
            problems.append((rel, 0, "files", "executable file"))
        if path.name in ALLOWED_NAMES:
            continue
        if path.suffix not in ALLOWED_SUFFIXES:
            problems.append((rel, 0, "files", f"file type not allowed: {path.suffix or path.name}"))
            continue
        seen += 1
        try:
            text = path.read_bytes().decode("utf-8")
        except (OSError, UnicodeDecodeError) as exc:
            problems.append((rel, 0, "files", f"unreadable: {exc}"))
            continue
        problems += check_file(rel, text, path.suffix == ".js")
    problems += check_manifest(folder)
    if not (folder / "BarLogic.js").is_file():
        problems.append(("", 0, "files", "BarLogic.js missing"))
    if not any(p.suffix == ".qml" for p in folder.rglob("*")):
        problems.append(("", 0, "files", "no widget QML found"))
    return problems


def report(problems):
    for name, ln, rule, msg in problems:
        print(f"{name}:{ln}: [{rule}] {msg}")


# --- self-test: one mutation per forbidden construct -----------------------------------

def widget_add(snippet):
    """Add a line inside the root Item of BarWidget.qml (after `Item {`)."""
    return ("BarWidget.qml", lambda t: t.replace("Item {\n    id: root\n", "Item {\n    id: root\n" + snippet + "\n", 1))


def widget_after(old, new):
    return ("BarWidget.qml", lambda t: t.replace(old, new, 1))


def logic_add(snippet):
    return ("BarLogic.js", lambda t: t + "\n" + snippet + "\n")


MUTATIONS = [
    # (rule, label, (file, transform))
    ("process", "Process type", widget_add("    Process { command: [\"true\"] }")),
    ("process", "Process in the logic file", logic_add("var p = Process")),
    ("exec", "execDetached", widget_add("    Component.onCompleted: Quickshell.execDetached([\"true\"])")),
    ("exec", "execDetached in the logic file", logic_add("execDetached(['x'])")),
    ("io-type", "Socket type", widget_add("    Socket { path: \"x\" }")),
    ("io-type", "SplitParser type", widget_add("    SplitParser { }")),
    ("io-type", "type outside the list (Image)", widget_add("    Image { }")),
    ("io-type", "type outside the list (Loader-free Rectangle)", widget_add("    Rectangle { }")),
    ("network", "XMLHttpRequest in QML", widget_add("    Component.onCompleted: { var x = new XMLHttpRequest() }")),
    ("network", "XMLHttpRequest in the logic file", logic_add("var x = new XMLHttpRequest()")),
    ("network", "WebSocket", widget_add("    Component.onCompleted: { var w = WebSocket }")),
    ("network", "Qt.openUrlExternally", widget_add("    Component.onCompleted: Qt.openUrlExternally(\"x\")")),
    ("network", "DBus", widget_add("    Component.onCompleted: { var d = DBusInterface }")),
    ("network", "fetch(", logic_add("fetch('x')")),
    ("dynamic-code", "Qt.include", logic_add("Qt.include('x.js')")),
    ("dynamic-code", "Qt.createQmlObject", widget_add("    Component.onCompleted: Qt.createQmlObject('import QtQuick; Item {}', root)")),
    ("dynamic-code", "eval", logic_add("eval('1')")),
    ("dynamic-code", "Function(", logic_add("var f = new Function('return 1')")),
    ("dynamic-code", "Loader with source", widget_add("    Loader { source: Qt.resolvedUrl(\"x.qml\") }")),
    ("dynamic-code", "source: property", widget_add("    property var s: Item { source: \"x\" }")),
    ("dynamic-code", "template literal", logic_add("var t = `x`")),
    ("dynamic-code", "setTimeout with a string", logic_add("setTimeout('x', 1)")),
    ("dynamic-code", ".import in the logic file", logic_add(".import \"Other.js\" as Other")),
    ("url-literal", "https literal", logic_add("var u = \"https://example.com\"")),
    ("url-literal", "http literal", logic_add("var u = 'http://example.com'")),
    ("url-literal", "file literal", widget_add("    property string u: \"file:///etc/passwd\"")),
    ("path-literal", "other absolute path", logic_add("var p = \"/etc/passwd\"")),
    ("path-literal", "other path in QML", widget_add("    property string p: \"/users/x/.config/omarchy/shell.json\"")),
    ("path-literal", "dotted path", logic_add("var p = '../x'")),
    ("path-literal", "tilde path", logic_add("var p = '~/x'")),
    ("path-literal", "Quickshell.env other name", widget_after("Quickshell.env(\"HOME\")", "Quickshell.env(\"OMARCHY_PATH\")")),
    ("path-literal", "Quickshell.env computed name", widget_after("Quickshell.env(\"HOME\")", "Quickshell.env(root.moduleName)")),
    ("file-write", "setText", widget_after("onFileChanged: reload()", "onFileChanged: file.setText(\"x\")")),
    ("file-write", "atomicWrites", widget_after("watchChanges: true", "watchChanges: true\n        atomicWrites: true")),
    ("file-write", "JsonAdapter", widget_after("watchChanges: true", "watchChanges: true\n        adapter: JsonAdapter { }")),
    ("text-format", "RichText", widget_after("textFormat: Text.PlainText", "textFormat: Text.RichText")),
    ("text-format", "StyledText", widget_after("textFormat: Text.PlainText", "textFormat: Text.StyledText")),
    ("text-format", "AutoText", widget_after("textFormat: Text.PlainText", "textFormat: Text.AutoText")),
    ("text-format", "textFormat missing", widget_after("        textFormat: Text.PlainText\n", "")),
    ("text-format", "textFormat computed", widget_after("textFormat: Text.PlainText", "textFormat: root.fmt")),
    ("text-format", "textFormat assigned in code", widget_add("    Component.onCompleted: label.textFormat = Text.RichText")),
    ("text-format", "second Text without textFormat", widget_add("    Text { text: \"x\" }")),
    ("text-format", "Label type", widget_add("    Label { text: \"x\" }")),
    ("import", "qs import", ("BarWidget.qml", lambda t: "import qs.Commons\n" + t)),
    ("import", "qs import with alias", ("BarWidget.qml", lambda t: "import qs.Commons as Commons\n" + t)),
    ("import", "Quickshell.Services", ("BarWidget.qml", lambda t: "import Quickshell.Services.SystemTray\n" + t)),
    ("import", "Quickshell.Hyprland", ("BarWidget.qml", lambda t: "import Quickshell.Hyprland\n" + t)),
    ("import", "QtQuick.Controls", ("BarWidget.qml", lambda t: "import QtQuick.Controls\n" + t)),
    ("import", "Quickshell alias", widget_after("import Quickshell\n", "import Quickshell as Q\n")),
    ("import", "another JS file", widget_after("import \"BarLogic.js\" as BarLogic", "import \"Other.js\" as Other\nimport \"BarLogic.js\" as BarLogic")),
    ("quickshell-member", "Quickshell.execDetached-free member (Quickshell.screens)", widget_add("    property var s: Quickshell.screens")),
    ("quickshell-member", "Quickshell.shellDir", widget_add("    property var s: Quickshell.shellDir")),
    ("qt-member", "Qt.application", widget_add("    property var s: Qt.application")),
    ("qt-member", "Qt.quit", logic_add("Qt.quit()")),
    ("bar-member", "bar.run", widget_add("    Component.onCompleted: root.bar.run(\"x\")")),
    ("bar-member", ".run( on another object", widget_add("    Component.onCompleted: other.run(\"x\")")),
    ("bar-member", "bar.requestPopout", widget_add("    Component.onCompleted: bar.requestPopout(root)")),
    ("bar-member", "bar.position (not in the list)", widget_add("    property var p: bar.position")),
    ("click", "MouseArea", widget_add("    MouseArea { anchors.fill: parent }")),
    ("click", "MouseArea with onClicked", widget_add("    MouseArea { anchors.fill: parent; onClicked: {} }")),
    ("click", "TapHandler", widget_add("    TapHandler { }")),
    ("click", "onClicked handler", widget_add("    onClicked: {}")),
    ("click", "Shortcut", widget_add("    Shortcut { }")),
    ("manifest", "id changed", ("manifest.json", lambda t: t.replace("hearthwire.usage", "hearthwire.other"))),
    ("manifest", "extra key (a command)", ("manifest.json", lambda t: t.replace('"kinds"', '"exec": "x", "kinds"', 1))),
    ("manifest", "missing key", ("manifest.json", lambda t: t.replace('"license": "MIT",', ""))),
    ("manifest", "second kind", ("manifest.json", lambda t: t.replace('["bar-widget"]', '["bar-widget", "panel"]'))),
    ("manifest", "entry point missing file", ("manifest.json", lambda t: t.replace("BarWidget.qml", "Other.qml"))),
    ("manifest", "entry point with a path", ("manifest.json", lambda t: t.replace('"BarWidget.qml"', '"../BarWidget.qml"'))),
    ("manifest", "allowMultiple true", ("manifest.json", lambda t: t.replace("false", "true"))),
    ("manifest", "category changed", ("manifest.json", lambda t: t.replace('"Status"', '"System"'))),
    ("manifest", "markup in description", ("manifest.json", lambda t: t.replace("Shows the", "Shows <b>the</b>"))),
    ("manifest", "wrong type", ("manifest.json", lambda t: t.replace('"schemaVersion": 1', '"schemaVersion": "1"'))),
    ("manifest", "not JSON", ("manifest.json", lambda t: "{")),
    ("manifest", "duplicate key", ("manifest.json", lambda t: t.replace('"name"', '"id": "x", "name"', 1))),
    # --- allow-list layer: the bypass classes of review P (H1, H2, M1, M2, L2) ---
    ("identifier", "H1 constructor reaches Function", logic_add('var f = (function(){}).constructor("return 1")()')),
    ("identifier", "H1 indirect eval", logic_add('var f = (0, eval)("1")')),
    ("identifier", "H1 Qt with a computed member", widget_add('    Component.onCompleted: Qt["createQmlObject"]("import QtQuick; Item{}", this)')),
    ("index", "H1 Qt with a computed member (index rule)", widget_add('    Component.onCompleted: Qt["createQmlObject"]("import QtQuick; Item{}", this)')),
    ("identifier", "H1 Qt alias and a built member name", widget_add('    Component.onCompleted: { var q = Qt; q["create" + "QmlObject"]("import QtQuick; Item{}", root) }')),
    ("index", "H1 string-built member name", logic_add('var q = KEYS; var z = q["a" + "b"]')),
    ("index", "H1 optional chaining", logic_add('var q = Qt?.createQmlObject')),
    ("bar-usage", "H1 bar alias then a call", widget_add('    Component.onCompleted: { var b = root.bar; b.exec("x") }')),
    ("bar-usage", "H1 computed bar member", widget_add('    Component.onCompleted: root.bar["run"]("x")')),
    ("index", "H1 computed bar member (index rule)", widget_add('    Component.onCompleted: root.bar["run"]("x")')),
    ("bar-usage", "bar aliased in the logic file", logic_add("function alias(bar) { var b = bar; return b }")),
    ("identifier", "H1 globalThis with a built name", logic_add('var x = globalThis["XMLHttp" + "Request"]')),
    ("identifier", "H1 service singleton member call", widget_add('    Component.onCompleted: DesktopEntries.byId("x")["execute"]()')),
    ("identifier", "this with a computed member", logic_add('var t = this["x"]')),
    ("identifier", "new name (a new member needs review)", logic_add("var t = [1].map")),
    ("regex", "H2 two quotes in regex literals hide code",
     logic_add('var a = "x".replace(/[\']/g, ""), b = Qt.createQmlObject("import Quickshell.Io; Process{}", this), c = "y".replace(/[\']/g, "")')),
    ("regex", "H2 /* inside a regex literal opens a fake comment", logic_add('var r = /[/*]/; var h = 1; var z = /[*/]/')),
    ("regex", "regex literal at all", logic_add("var r = /^a$/")),
    ("regex", "division sign", logic_add("var h = 4 / 2")),
    ("syntax", "backslash escape in an identifier", logic_add("var \\u0065val = 1")),
    ("pin", "M1 FileView path built from fragments", widget_add('    FileView { path: "/" + "etc" + "/" + "passwd" }')),
    ("pin", "M1 FileView path with an addition", widget_after("path: root.barPath", 'path: root.barPath + "x"')),
    ("pin", "M1 second path assignment", widget_add('    Component.onCompleted: file.path = "x"')),
    ("pin", "M1 second FileView", widget_add("    FileView { id: second }")),
    ("pin", "M1 barPath expression changed", widget_after('BarLogic.barFilePath(Quickshell.env("HOME"), Quickshell.env("XDG_STATE_HOME"))', 'BarLogic.barFilePath("HOME", "XDG_STATE_HOME")')),
    ("pin", "M1 barPath assigned from elsewhere", widget_after("path: root.barPath", "path: root.content")),
    ("bar-usage", "M2 showTooltip with a literal", widget_after("showTooltip(root, root.view.tooltip)", 'showTooltip(root, "<b>x</b>")')),
    ("literal", "M2 literal with markup in the widget", widget_add('    property string t: "<i>x</i>"')),
    ("bar-usage", "M2 showTooltip with another value", widget_after("showTooltip(root, root.view.tooltip)", "showTooltip(root, root.content)")),
    ("pin", "L2 Timer without file.reload()", widget_after("            file.reload()\n", "")),
    # --- N1: line separators and control characters (review P re-review 1) ---
    ("syntax", "N1 U+2028 in a // comment of the logic file", logic_add("// note \u2028 var h = 1")),
    ("syntax", "N1 U+2029 in a // comment of the logic file", logic_add("// note \u2029 var h = 1")),
    ("syntax", "N1 U+2028 in a // comment of the widget", widget_add("    // note \u2028 property int h: 1")),
    ("syntax", "N1 U+2029 in a // comment of the widget", widget_add("    // note \u2029 property int h: 1")),
    ("syntax", "N1 U+2028 in a /* */ comment", logic_add("/* note \u2028 var h = 1 */")),
    ("syntax", "N1 U+2028 inside a string", logic_add('var h = "a\u2028b"')),
    ("syntax", "N1 lone CR ends a // comment", logic_add("// note \r var h = 1")),
    ("syntax", "N1 NUL character", logic_add("var h = 1\x00")),
    ("syntax", "N1 form feed", logic_add("var h = 1\x0c")),
    ("syntax", "N1 non-ASCII letter in a // comment", logic_add("// caf\u00e9")),
    ("syntax", "N1 non-ASCII in a /* */ comment", logic_add("/* caf\u00e9 */")),
    ("syntax", "N1 non-ASCII outside a string (identifier)", logic_add("var caf\u00e9 = 1")),
    # --- round 4: the Timer interval is pinned ---
    ("pin", "interval literal in the widget", widget_after("interval: BarLogic.reloadInterval(root.view.state)", "interval: 1")),
    ("pin", "interval from another state", widget_after("reloadInterval(root.view.state)", "reloadInterval(\"ok\")")),
    ("pin", "interval slowed to a fixed value", widget_after("interval: BarLogic.reloadInterval(root.view.state)", "interval: 60000")),
    ("pin", "second interval assignment", widget_add("    Component.onCompleted: tick.interval = 1")),
    ("pin", "fast constant changed", ("BarLogic.js", lambda t: t.replace("FAST_RELOAD_MS = 5000", "FAST_RELOAD_MS = 50"))),
    ("pin", "slow constant changed", ("BarLogic.js", lambda t: t.replace("SLOW_RELOAD_MS = 60000", "SLOW_RELOAD_MS = 600"))),
    ("pin", "reloadInterval always fast", ("BarLogic.js", lambda t: t.replace("? SLOW_RELOAD_MS : FAST_RELOAD_MS", "? FAST_RELOAD_MS : FAST_RELOAD_MS"))),
    # --- round 5 (final review S1, S4, L4) ---
    ("pin", "S1 second repeating Timer", widget_add("    Timer { running: true; repeat: true; onTriggered: file.reload() }")),
    ("pin", "S1 second Timer nested in an Item", widget_add("    Item { Timer { running: true; onTriggered: file.reload() } }")),
    ("pin", "S1 root.parent.parent.state assigned", widget_after("            file.reload()\n", "            file.reload()\n            root.parent.parent.state = \"x\"\n")),
    ("pin", "S1 running = false via parent", widget_after("            file.reload()\n", "            file.reload()\n            root.parent.running = false\n")),
    ("pin", "S1 root.settings.text assigned", widget_after("            file.reload()\n", "            file.reload()\n            root.settings.text = \"x\"\n")),
    ("pin", "S1 second Text element", widget_add("    Text { textFormat: Text.PlainText }")),
    ("pin", "S1 second HoverHandler", widget_add("    HoverHandler { }")),
    ("literal", "S4 tooltip constant with markup in the logic file", ("BarLogic.js", lambda t: t.replace('"Hearthwire: no usage yet"', '"<img src=x>Hearthwire"'))),
    ("literal", "S4 ampersand in a logic string", logic_add('var q = "a&amp;b"')),
    ("literal", "S4 quote escape in a logic string", logic_add('var q = "a\\"b"')),
    ("pragma", ".pragma library removed", ("BarLogic.js", lambda t: t.replace(".pragma library", "// none", 1))),
    ("files", "shell script added", ("run.sh", lambda t: "#!/bin/sh\n")),
    ("files", "python file added", ("x.py", lambda t: "print(1)\n")),
    ("files", "native plugin added", ("plugin.so", lambda t: "x")),
    ("syntax", "unterminated string", logic_add("var s = \"abc")),
    ("syntax", "unterminated comment", logic_add("/* x")),
]


PLASMOID_CONFIG = Path(__file__).resolve().parents[2] / "plasmoid" / "contents" / "ui" / "configGeneral.qml"
STALE_MARGIN_S = 5 * 60


def stale_tie(logic_text, config_path=PLASMOID_CONFIG):
    """Problems if STALE_AFTER_MS does not exceed the longest selectable refresh interval
    by two intervals plus a margin (one missed refresh must not blank the bar; task 017 H1 M1)."""
    try:
        config = Path(config_path).read_text(encoding="utf-8")
    except OSError:
        return [f"cannot read {config_path} to tie the stale limit to the refresh list"]
    block = re.search(r"refreshChoices:\s*\[(.*?)\]", config, re.S)
    values = [int(v) for v in re.findall(r"value:\s*(\d+)", block.group(1))] if block else []
    if not values:
        return ["refreshChoices not found in configGeneral.qml"]
    m = re.search(r"STALE_AFTER_MS\s*=\s*(\d+)\s*\*\s*60\s*\*\s*1000", logic_text)
    if not m:
        return ["STALE_AFTER_MS is not written as N * 60 * 1000"]
    need = 2 * max(values) + STALE_MARGIN_S
    if int(m.group(1)) * 60 < need:
        return [f"STALE_AFTER_MS ({m.group(1)} min) is below 2 x the longest refresh ({max(values)} s) + 5 min"]
    return []


def self_test(source):
    source = Path(source)
    base = check(source)
    failures = []
    if base:
        failures.append("the real plugin source does not pass:")
        report(base)
    logic = (source / "BarLogic.js").read_text(encoding="utf-8")
    if stale_tie(logic):
        failures.append("the real stale limit is not tied to the refresh list: " + "; ".join(stale_tie(logic)))
    low = logic.replace("125 * 60 * 1000", "30 * 60 * 1000")
    if low == logic or not stale_tie(low):
        failures.append("mutation 'stale limit back to 30 min' was not caught by the tie")
    else:
        print("  [ok] stale limit back to 30 min: caught by the refresh tie")
    covered = {rule for rule, _, _ in MUTATIONS}
    for rule in RULES:
        if rule not in covered:
            failures.append(f"rule '{rule}' has no mutation")
    # Comments are ignored: a forbidden word in a comment must pass.
    commented = ("BarLogic.js", lambda t: t + "\n// Process XMLHttpRequest eval( https://x /etc/passwd\n/* Qt.include */\n")
    cases = [("comment-only mention passes", None, commented)] + [(label, rule, m) for rule, label, m in MUTATIONS]
    tmp = tempfile.mkdtemp(prefix="hw-check-bar-")
    try:
        for label, rule, (fname, transform) in cases:
            work = Path(tmp) / "case"
            if work.exists():
                shutil.rmtree(work)
            shutil.copytree(source, work)
            target = work / fname
            old = target.read_text(encoding="utf-8") if target.exists() else ""
            new = transform(old)
            if rule is not None and new == old and fname in {"BarWidget.qml", "BarLogic.js", "manifest.json"}:
                failures.append(f"mutation '{label}' changed nothing (the anchor is gone)")
                continue
            target.write_text(new, encoding="utf-8")
            found = check(work)
            hit = sorted({r for _, _, r, _ in found})
            if rule is None:
                ok = not found
            else:
                ok = rule in hit
            print(f"  [{'ok' if ok else 'FAIL'}] {label}: {'passes' if rule is None else 'caught by ' + rule}"
                  + ("" if ok else f" (got {hit or 'nothing'})"))
            if not ok:
                failures.append(label)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    total = len(cases) + 1
    print(f"check_omarchy_bar self-test: {total - len(failures)}/{total} rows pass "
          f"({len(MUTATIONS)} mutations over {len(covered)} rules)")
    for f in failures:
        print("FAIL:", f)
    return 1 if failures else 0


def main(argv):
    args = list(argv)
    selftest = "--self-test" in args
    if selftest:
        args.remove("--self-test")
    if len(args) != 2 or args[0] != "--source":
        print(__doc__.split("Usage:")[1].strip(), file=sys.stderr)
        return 2
    if selftest:
        return self_test(args[1])
    problems = check(args[1])
    report(problems)
    tie = stale_tie((Path(args[1]) / "BarLogic.js").read_text(encoding="utf-8"))
    for t in tie:
        print("stale-tie:", t)
    problems = problems + tie
    print(f"check_omarchy_bar: {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
