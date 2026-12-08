"""Reads the variables of a PKGBUILD the way makepkg's .SRCINFO does, without bash.

Only the shapes the packaging/ PKGBUILDs use: ``name=value`` and
``name=( ... )`` at the top level, and the same inside ``package_<name>() {``
for a split package. ``$var`` and ``${var}`` are expanded from the top-level
scalars in double-quoted and bare words, never in single-quoted ones.
Anything else at the top level (a command, a function other than build,
check, prepare or package*) is a ReadError, so a PKGBUILD stays plain data
plus functions. tests/test_packaging.py checks that this reading equals
``makepkg --printsrcinfo`` wherever makepkg can run.
"""

import re


class ReadError(Exception):
    pass


WORD = re.compile(r"""'([^']*)'|"((?:[^"\\]|\\.)*)"|([^\s'"]+)""")
VARIABLE = re.compile(r"\$\{(\w+)\}|\$(\w+)")
ASSIGNMENT = re.compile(r"^(\s*)([a-z_][a-z0-9_]*)=(.*)$")
FUNCTION = re.compile(r"^([a-z_][a-z0-9_-]*)\(\)\s*\{\s*$")
FUNCTIONS = re.compile(r"(prepare|build|check|package|package_[a-z0-9][a-z0-9@._+-]*)")


def _expand(text, scalars):
    def value(match):
        name = match.group(1) or match.group(2)
        if name not in scalars:
            raise ReadError("unknown variable $" + name)
        return scalars[name]
    return VARIABLE.sub(value, text)


def words(text, scalars):
    """The words of ``text`` with quotes removed and variables expanded."""
    found = []
    position = 0
    for match in WORD.finditer(text):
        if text[position:match.start()].strip():
            raise ReadError("can't read: " + text)
        position = match.end()
        single, double, bare = match.groups()
        if single is not None:
            found.append(single)
        elif double is not None:
            found.append(_expand(double, scalars))
        else:
            if any(character in bare for character in "`(){};|&<>*?["):
                raise ReadError("not a plain word: " + bare)
            found.append(_expand(bare, scalars))
    if text[position:].strip():
        raise ReadError("can't read: " + text)
    return found


def _closing(text):
    """Index of the first ``)`` outside quotes in ``text``, None when there is none."""
    quote = None
    for index, character in enumerate(text):
        if quote is not None:
            if character == quote:
                quote = None
        elif character in "'\"":
            quote = character
        elif character == ")":
            return index
    return None


def _strip_comment(line):
    return "" if line.lstrip().startswith("#") else line


def _assignments(lines, scalars, indent):
    """{name: str or list} from ``lines``; other lines are returned as the rest."""
    values, rest, index = {}, [], 0
    while index < len(lines):
        line = _strip_comment(lines[index])
        match = ASSIGNMENT.match(line)
        if match is None or (indent is not None and match.group(1) != indent):
            rest.append(line)
            index += 1
            continue
        name, value = match.group(2), match.group(3)
        if value.startswith("("):
            body = value[1:]
            closing = _closing(body)
            while closing is None:
                index += 1
                if index == len(lines):
                    raise ReadError(name + "=( is not closed")
                body += "\n" + _strip_comment(lines[index])
                closing = _closing(body)
            if body[closing + 1:].strip():
                raise ReadError("text after the closing ) of " + name)
            values[name] = words(body[:closing], scalars)
        else:
            found = words(value, scalars)
            if len(found) != 1:
                raise ReadError(name + "= is not one word")
            values[name] = found[0]
            if indent == "":
                scalars[name] = found[0]
        index += 1
    return values, rest


def read(text):
    """{"variables": top-level values, "functions": {name: body lines}, "packages": {pkgname: values}}."""
    top, functions, current = [], {}, None
    for line in text.splitlines():
        if current is not None:
            if line == "}":
                current = None
            else:
                functions[current].append(line)
            continue
        match = FUNCTION.match(line)
        if match is not None:
            if not FUNCTIONS.fullmatch(match.group(1)) or match.group(1) in functions:
                raise ReadError("unexpected function " + match.group(1))
            current = match.group(1)
            functions[current] = []
            continue
        top.append(line)
    if current is not None:
        raise ReadError("function " + current + " is not closed")
    scalars = {}
    variables, rest = _assignments(top, scalars, "")
    leftover = [line for line in rest if line.strip()]
    if leftover:
        raise ReadError("not an assignment at the top level: " + leftover[0].strip())
    names = variables.get("pkgname")
    names = [names] if isinstance(names, str) else list(names or [])
    packages = {}
    for name in names:
        body = functions.get("package_" + name) if len(names) > 1 else functions.get("package")
        if body is None:
            raise ReadError("no package function for " + name)
        local = dict(scalars, pkgname=name)
        values, _ = _assignments(body, local, "  ")
        packages[name] = values
    return {"variables": variables, "functions": functions, "packages": packages}


# Fields a package function may override; the rest come from the top level.
OVERRIDABLE = ("pkgdesc", "arch", "url", "license", "groups", "depends", "optdepends", "provides",
               "conflicts", "replaces", "backup", "options", "install", "changelog")


def package_field(parsed, name, field):
    """``field`` of package ``name``: its own value, else the top-level one (as makepkg does)."""
    own = parsed["packages"][name]
    if field in own:
        return own[field]
    return parsed["variables"].get(field)
