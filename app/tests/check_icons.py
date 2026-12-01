#!/usr/bin/env python3
"""Every icon name the app's QML uses has a bundled SVG (task 016 item 9).

Scans the app's own QML (app/qml) and the synced plasmoid QML/JS the app runs
for icon names in icon contexts (icon.name, iconName, icon:, fallbackName,
fallback:, placeholder:, source: of a Kirigami.Icon and IconChoice, a
`return "<name>"` in a function whose name has "Icon"), ternaries over
several lines included. Each name must be an SVG in app/icons/ (the bundle,
used when the icon theme lacks the name; Hearthwire's own come from assets/)
or in ALLOWED (with its reason). Names built at run time are not seen; the
QML uses literal names only.

  check_icons.py --icons DIR [--icons DIR] --source DIR [--source DIR ...]
  check_icons.py --self-test
Exit 0 clean, 1 with one line per problem.
"""
import argparse
import os
import re
import sys
import tempfile

NAME = re.compile(r'"([a-z][a-z0-9]*(?:-[a-z0-9]+)*)"')
CONTEXT = re.compile(
    r'(\bicon\.name\s*:|\biconName\s*:|\bicon\s*:|\bfallbackName\s*:|\bfallback\s*:|\bplaceholder\s*:'
    r'|\bsource\s*:)')
ICON_FUNCTION = re.compile(r'function\s+\w*[Ii]con\w*\s*\(')
OPERATOR_END = re.compile(r'(\?|:|\|\||&&|\(|,)\s*$')

# Names that are not theme icons, or never shown in the app.
ALLOWED = {
    # Kirigami.Icon's own defaults (the stand-in's fallback/placeholder are
    # never looked up: an empty source shows nothing).
    "unknown": "Kirigami.Icon default fallback, not looked up by the stand-in",
    "image-png": "Kirigami.Icon default placeholder, not looked up by the stand-in",
    # Values of view states that share a ternary line with icon names.
    "install": "a storage-card view state, not an icon",
    "damaged": "a storage-card view state, not an icon",
    "normal": "a usage level, not an icon",
    "warning": "a usage level, not an icon",
    "critical": "a usage level, not an icon",
}


def names_in(text):
    """Icon names in one QML/JS text, with their line numbers."""
    found = []
    lines = text.splitlines()
    in_icon_block = 0
    in_icon_function = False
    depth_at_function = None
    depth = 0
    for number, line in enumerate(lines, 1):
        code = line.split("//", 1)[0]
        stripped = code.strip()
        if re.search(r'\b(Kirigami\.)?Icon\s*\{|\bIconChoice\s*\{', code):
            in_icon_block = depth + 1
        if ICON_FUNCTION.search(code):
            in_icon_function = True
            depth_at_function = depth
        tails = []
        for match in CONTEXT.finditer(code):
            key = match.group(1)
            # source: counts only inside an Icon block.
            if key.startswith("source") and not (in_icon_block and depth >= in_icon_block - 1):
                continue
            # Only the value after the key (an object literal's other keys
            # are not icons).
            tails.append(re.split(r"[,}]", code[match.end():], maxsplit=1)[0])
        if in_icon_function and re.search(r'\breturn\b|^\s*[?:]', code):
            tails.append(code)
        if tails:
            span = [" ".join(tails)]
            index = number
            # A ternary over several lines.
            while index < len(lines) and (OPERATOR_END.search(span[-1]) or lines[index].strip().startswith(("?", ":"))):
                span.append(lines[index].split("//", 1)[0])
                index += 1
            for part in span:
                for name in NAME.findall(part):
                    found.append((number, name))
        depth += code.count("{") - code.count("}")
        if in_icon_block and depth < in_icon_block:
            in_icon_block = 0
        if in_icon_function and depth <= depth_at_function and "}" in code:
            in_icon_function = False
    return found


def scan(sources):
    names = {}
    for source in sources:
        for root, _dirs, files in os.walk(source):
            for file in sorted(files):
                if not file.endswith((".qml", ".js")):
                    continue
                path = os.path.join(root, file)
                with open(path, encoding="utf-8") as handle:
                    for number, name in names_in(handle.read()):
                        names.setdefault(name, []).append("%s:%d" % (os.path.relpath(path, source), number))
    return names


def problems(icons, sources):
    bundled = set()
    for folder in icons:
        bundled |= {f[:-4] for f in os.listdir(folder) if f.endswith(".svg")}
    out = []
    for name, places in sorted(scan(sources).items()):
        if name in bundled or name in ALLOWED:
            continue
        out.append("%s: no bundled icon (%s)" % (name, ", ".join(places[:3])))
    return out


def self_test():
    cases = [
        ('icon.name: "edit-copy"', {"edit-copy"}),
        ('icon.name: busy ? "media-playback-stop"\n    : "document-send"', {"media-playback-stop", "document-send"}),
        ('Kirigami.Icon {\n    source: "dialog-password"\n}', {"dialog-password"}),
        ('Loader {\n    source: "Other.qml"\n}', set()),
        ('readonly property string iconName: error ? "dialog-error"\n        : "dialog-information"',
         {"dialog-error", "dialog-information"}),
        ('function providerIconSource(id) {\n    return known ? url : "speedometer"\n}', {"speedometer"}),
        ('function other() {\n    return "not-an-icon"\n}', set()),
        ('text: "plain-text"', set()),
    ]
    failed = 0
    for text, expected in cases:
        got = {name for _n, name in names_in(text)}
        if got != expected:
            print("FAIL self-test: %r -> %s, expected %s" % (text, sorted(got), sorted(expected)))
            failed += 1
    with tempfile.TemporaryDirectory() as tmp:
        icons = os.path.join(tmp, "icons")
        qml = os.path.join(tmp, "qml")
        os.mkdir(icons)
        os.mkdir(qml)
        with open(os.path.join(icons, "edit-copy.svg"), "w", encoding="utf-8") as handle:
            handle.write("<svg/>")
        with open(os.path.join(qml, "A.qml"), "w", encoding="utf-8") as handle:
            handle.write('Item {\n    icon.name: "edit-copy"\n    iconName: "edit-cut"\n}\n')
        got = problems([icons], [qml])
        if len(got) != 1 or not got[0].startswith("edit-cut:"):
            print("FAIL self-test: problems() -> %s" % got)
            failed += 1
    print("self-test: %s" % ("FAIL" if failed else "ok"))
    return 1 if failed else 0


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--icons", action="append", default=[])
    parser.add_argument("--source", action="append", default=[])
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--list", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if args.list:
        for name, places in sorted(scan(args.source).items()):
            print(name, places[0])
        return 0
    found = problems(args.icons, args.source)
    for line in found:
        print(line)
    print("check_icons: %d problem(s)" % len(found))
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
