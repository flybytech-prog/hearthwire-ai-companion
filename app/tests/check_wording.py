#!/usr/bin/env python3
"""ctest: the app's wording catalog (app/wording/hyprland.json) is complete and well formed.

Task 015 B4 (ledger row 32). The app runs the plasmoid's QML unchanged, so
its i18n() texts still speak of Plasma, KDE, System Settings, widgets and
panels. LocalizedContext (app/src) looks every source text up in the
catalog first. This check reads the synced plasmoid (the files the app
runs) and the catalog, and reports a problem for:
- a source text of an i18n(), i18nc(), i18np(), i18ncp(), i18nd() or
  i18ndc() call that matches WORDS (case-insensitive) and is neither in
  "strings" (an override) nor in "keep" (reviewed: stays as it is);
- an i18n-family call whose text is not one plain string literal (so it
  can't be checked; a concatenation or a variable);
- a catalog entry ("strings" key or "keep" item) that is no source text of
  the plasmoid any more (stale), a text in both, or a duplicate in "keep";
- an override whose placeholders %1..%9 (counted) differ from its source's,
  an empty override, or one with a control character other than LF/TAB;
- a catalog that is not exactly {"format":"hearthwire-wording","version":1,
  "strings":{str: str}, "keep":[str]} (no duplicate JSON keys).
Stdlib only; reads, never writes (--self-test writes only in its own
temporary folder and removes it).
Usage: check_wording.py --catalog <hyprland.json> --source <synced folder> | --self-test
"""

import json
import re
import sys
import tempfile
from pathlib import Path

WORDS = re.compile(r"Plasma|KDE|System Settings|widget|panel", re.IGNORECASE)
CALL = re.compile(r"\b(i18n|i18nc|i18np|i18ncp|i18nd|i18ndc)\s*\(")
# Which arguments are source texts (the rest are context or domain).
TEXT_ARGS = {"i18n": (0,), "i18nc": (1,), "i18np": (0, 1), "i18ncp": (1, 2), "i18nd": (1,), "i18ndc": (2,)}
LITERAL = re.compile(r"""\s*("(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*')\s*([,)])""")
PLACEHOLDER = re.compile(r"%([1-9])")
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "b": "\b", "f": "\f", "v": "\v", "0": "\0",
           "'": "'", '"': '"', "\\": "\\"}
SUFFIXES = (".qml", ".js")
FORMAT = "hearthwire-wording"


def decode(literal):
    """The value of a JS string literal (quotes included in `literal`)."""
    body = literal[1:-1]
    out = []
    i = 0
    while i < len(body):
        char = body[i]
        if char != "\\":
            out.append(char)
            i += 1
            continue
        nxt = body[i + 1]
        if nxt == "u" and body[i + 2:i + 3] == "{":
            end = body.index("}", i)
            out.append(chr(int(body[i + 3:end], 16)))
            i = end + 1
        elif nxt == "u":
            out.append(chr(int(body[i + 2:i + 6], 16)))
            i += 6
        elif nxt == "x":
            out.append(chr(int(body[i + 2:i + 4], 16)))
            i += 4
        else:
            out.append(ESCAPES.get(nxt, nxt))
            i += 2
    return "".join(out)


def source_texts(folder):
    """{text: [file:line, ...]} of every i18n-family source text, and the calls that aren't literals."""
    texts = {}
    unchecked = []
    for path in sorted(Path(folder).rglob("*")):
        if path.suffix not in SUFFIXES or not path.is_file() or path.is_symlink():
            continue
        content = path.read_text(encoding="utf-8")
        for call in CALL.finditer(content):
            where = f"{path.name}:{content.count(chr(10), 0, call.start()) + 1}"
            args = []
            at = call.end()
            while True:
                match = LITERAL.match(content, at)
                if not match:
                    break
                args.append(decode(match.group(1)))
                at = match.end()
                if match.group(2) == ")":
                    break
            wanted = TEXT_ARGS[call.group(1)]
            if len(args) <= max(wanted):
                unchecked.append(f"{where}: {call.group(1)}() without a plain string literal text")
                continue
            for index in wanted:
                texts.setdefault(args[index], []).append(where)
    return texts, unchecked


def _no_duplicate_keys(pairs):
    seen = {}
    for key, value in pairs:
        if key in seen:
            raise ValueError(f"duplicate key {key!r}")
        seen[key] = value
    return seen


def load_catalog(path):
    """(strings, keep, problems)."""
    try:
        root = json.loads(Path(path).read_text(encoding="utf-8"), object_pairs_hook=_no_duplicate_keys)
    except (OSError, ValueError) as error:
        return {}, [], [f"catalog: not readable JSON ({error})"]
    if not isinstance(root, dict) or sorted(root) != ["format", "keep", "strings", "version"]:
        return {}, [], ["catalog: needs exactly the keys format, version, strings, keep"]
    problems = []
    if root["format"] != FORMAT:
        problems.append(f"catalog: format is not {FORMAT!r}")
    if type(root["version"]) is not int or root["version"] != 1:
        problems.append("catalog: version is not the integer 1")
    strings, keep = root["strings"], root["keep"]
    if not isinstance(strings, dict) or not all(isinstance(v, str) for v in strings.values()):
        problems.append("catalog: strings is not an object of strings")
        strings = {}
    if not isinstance(keep, list) or not all(isinstance(v, str) for v in keep):
        problems.append("catalog: keep is not a list of strings")
        keep = []
    return strings, keep, problems


def placeholders(text):
    return sorted(PLACEHOLDER.findall(text))


def check(catalog_path, folder):
    texts, problems = source_texts(folder)
    strings, keep, catalog_problems = load_catalog(catalog_path)
    problems += catalog_problems
    if not texts:
        problems.append(f"{folder}: no i18n text found (wrong folder?)")
    for text in sorted({t for t in keep if keep.count(t) > 1}):
        problems.append(f"keep: {text!r} is listed twice")
    for text in sorted(set(keep) & set(strings)):
        problems.append(f"{text!r} is in both strings and keep")
    for text in sorted(set(strings) | set(keep)):
        if text not in texts:
            problems.append(f"stale entry: {text!r} is no i18n text of the plasmoid")
    for text, override in sorted(strings.items()):
        if not override.strip():
            problems.append(f"strings: {text!r} has an empty override")
        if placeholders(override) != placeholders(text):
            problems.append(f"strings: {text!r} -> {override!r}: placeholders differ")
        if any(ord(c) < 0x20 and c not in "\n\t" for c in override):
            problems.append(f"strings: {text!r}: control character in the override")
    for text, where in sorted(texts.items()):
        if WORDS.search(text) and text not in strings and text not in keep:
            problems.append(f"{where[0]}: {text!r} names {WORDS.search(text).group(0)!r} and is not in the catalog")
    return problems


def self_test():
    """Every rule finds its problem; a clean control passes."""
    failures = []
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        src = root / "synced"
        src.mkdir()

        def run(qml, catalog):
            (src / "a.qml").write_text(qml, encoding="utf-8")
            path = root / "c.json"
            path.write_text(catalog if isinstance(catalog, str) else json.dumps(catalog), encoding="utf-8")
            return check(path, src)

        def cat(strings=None, keep=None, **extra):
            doc = {"format": FORMAT, "version": 1, "strings": strings or {}, "keep": keep or []}
            doc.update(extra)
            return doc

        clean_qml = ('Text { text: i18n("Open KDE Wallet") }\n'
                     'Text { text: i18nc("ctx", "Add to the %1 panel", x) }\n'
                     "Text { text: i18np('%1 widget', \"%1 widgets\", n) }\n"
                     'Text { text: i18n("Nothing to see") }\n'
                     'Text { text: i18n("Say \\"KDE\\"") }\n')
        clean = cat({"Open KDE Wallet": "Open the keyring", "Add to the %1 panel": "Show in %1"},
                    ["%1 widget", "%1 widgets", 'Say "KDE"'])
        cases = [
            ("clean", clean_qml, clean, None),
            ("missing", clean_qml, cat({"Open KDE Wallet": "x"}, ["%1 widget", "%1 widgets", 'Say "KDE"']),
             "not in the catalog"),
            ("plural form missing", clean_qml, cat(clean["strings"], ["%1 widget", 'Say "KDE"']), "not in the catalog"),
            ("escaped quote text", clean_qml, cat(clean["strings"], ["%1 widget", "%1 widgets"]), "not in the catalog"),
            ("stale", clean_qml, cat(clean["strings"], clean["keep"] + ["Gone KDE text"]), "stale entry"),
            ("both", clean_qml, cat(clean["strings"], clean["keep"] + ["Open KDE Wallet"]), "both strings and keep"),
            ("duplicate keep", clean_qml, cat(clean["strings"], clean["keep"] + ["%1 widget"]), "listed twice"),
            ("placeholders", clean_qml, cat({"Open KDE Wallet": "x", "Add to the %1 panel": "Show"}, clean["keep"]),
             "placeholders differ"),
            ("empty override", clean_qml, cat({"Open KDE Wallet": " ", "Add to the %1 panel": "Show in %1"}, clean["keep"]),
             "empty override"),
            ("control", clean_qml, cat({"Open KDE Wallet": "a\x1bb", "Add to the %1 panel": "Show in %1"}, clean["keep"]),
             "control character"),
            ("not literal", clean_qml + 'Text { text: i18n(label) }\n', clean, "without a plain string literal"),
            ("concatenation", clean_qml + 'Text { text: i18n("KDE " + "x") }\n', clean, "without a plain string literal"),
            ("lower case word", clean_qml + 'Text { text: i18n("plasma desktop") }\n', clean, "not in the catalog"),
            ("format", clean_qml, dict(clean, format="other"), "format is not"),
            ("version", clean_qml, dict(clean, version="1"), "version is not"),
            ("extra key", clean_qml, dict(clean, extra=1), "exactly the keys"),
            ("strings type", clean_qml, dict(clean, strings={"Open KDE Wallet": 1}), "not an object of strings"),
            ("keep type", clean_qml, dict(clean, keep=[1]), "not a list of strings"),
            ("duplicate JSON key", clean_qml,
             '{"format":"hearthwire-wording","version":1,"strings":{},"strings":{},"keep":[]}', "duplicate key"),
            ("bad JSON", clean_qml, "{", "not readable JSON"),
        ]
        for name, qml, catalog, expected in cases:
            found = run(qml, catalog)
            if expected is None and found:
                failures.append(f"{name}: clean control reported {found}")
            elif expected is not None and not any(expected in problem for problem in found):
                failures.append(f"{name}: expected a problem with {expected!r}, got {found}")
    for failure in failures:
        print(f"FAIL {failure}")
    print(f"check_wording self-test: {len(cases) - len(failures)}/{len(cases)} rows pass")
    return 1 if failures else 0


def main(argv):
    if argv == ["--self-test"]:
        return self_test()
    if len(argv) != 4 or argv[0] != "--catalog" or argv[2] != "--source":
        print(__doc__.strip().splitlines()[-1], file=sys.stderr)
        return 2
    problems = check(argv[1], argv[3])
    for problem in problems:
        print(f"FAIL {problem}")
    texts, _ = source_texts(argv[3])
    print(f"check_wording: {len(texts)} i18n texts, {sum(1 for t in texts if WORDS.search(t))} name a KDE term; "
          f"{len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
