"""The widget's install hints name the packages the packaging files suggest.

ChatStorage.js ``TOOL_PACKAGES`` maps each tool the Chat tab can report
missing (``MISSING_TOOLS`` for Stay signed in, ``WALLET_TOOLS`` for Unlock
with KDE Wallet) to a package per distro family. Those names must be exactly
the optional packages of packaging/arch/PKGBUILD (the one hearthwire
package, the helper inside since task 027),
packaging/fedora/hearthwire.spec (Suggests) and packaging/debian/control
(Suggests), apart from the ones for features the widget never reports as a
missing tool. A difference in either direction fails.

The app's packaging/arch-hyprland/PKGBUILD (the helper inside since task
025, the widget's files too since task 027) may suggest only packages an
Arch hint names, a non-hint one or one the widget package depends on (for
the widget it carries), must suggest every one the widget package suggests
(apart from what the app depends on), and its package name is the one the
askpass hint gives for Arch.
"""

import json
import re
from pathlib import Path

import pytest

from pkgbuild_reader import package_field, read as read_pkgbuild


ROOT = Path(__file__).resolve().parent.parent
CHAT_STORAGE_JS = ROOT / "plasmoid" / "contents" / "ui" / "ChatStorage.js"
PKGBUILD = ROOT / "packaging" / "arch" / "PKGBUILD"
APP_PKGBUILD = ROOT / "packaging" / "arch-hyprland" / "PKGBUILD"
SPEC = ROOT / "packaging" / "fedora" / "hearthwire.spec"
CONTROL = ROOT / "packaging" / "debian" / "control"
FAMILIES = ("arch", "fedora", "debian")
# Optional packages for features that are not a missing-tool hint: the Chat
# tab's Qt WebEngine and Ollama. (libsecret is the app's keyring tool,
# secret-tool, so it is a hint now.) Each must really be suggested, so a
# stale entry here fails too.
NOT_TOOL_HINTS = {
    "arch": {"qt6-webengine", "ollama"},
    "fedora": {"ollama"},
    "debian": set(),
}
# Tools the app (hearthwire-hyprland) provides, not the widget's packages:
# the widget's packaging files must NOT suggest them, so they are left out of
# the packaging comparison. Each must really be in ChatStorage.js with exactly
# these package names, so the exception can't go stale.
APP_ONLY_HINTS = {
    "hearthwire-askpass": {"arch": "hearthwire-hyprland", "fedora": "hearthwire-askpass",
                           "debian": "hearthwire-askpass", "other": "hearthwire-askpass"},
}


def _js_literal(text, name, opener):
    """The JSON-compatible literal of ``var name = ...`` (strings in double quotes, no comments)."""
    match = re.search(rf"(?m)^var {name} = (?={re.escape(opener)})", text)
    assert match, f"var {name} not found in ChatStorage.js"
    closer = {"{": "}", "[": "]"}[opener]
    depth = 0
    for index in range(match.end(), len(text)):
        if text[index] == opener:
            depth += 1
        elif text[index] == closer:
            depth -= 1
            if depth == 0:
                return json.loads(text[match.end():index + 1])
    raise AssertionError(f"var {name} is not closed")


def widget_tables(text):
    tools = _js_literal(text, "MISSING_TOOLS", "[") + _js_literal(text, "WALLET_TOOLS", "[")
    return tools, _js_literal(text, "TOOL_PACKAGES", "{")


def arch_optional(text, packages=None):
    """The optdepends names of ``packages`` (every package of the PKGBUILD when None), together."""
    parsed = read_pkgbuild(text)
    names = []
    for package in packages or parsed["packages"]:
        for entry in package_field(parsed, package, "optdepends") or []:
            match = re.fullmatch(r"([a-z0-9][a-z0-9.+_-]*): \S.*", entry)
            assert match, f"unexpected optdepends entry {entry!r}"
            names.append(match.group(1))
    assert names, "optdepends not found in PKGBUILD"
    return names


def app_problems(storage, app_pkgbuild, pkgbuild):
    """The app suggests only what an Arch hint names (or a non-hint package) and is the askpass hint's package."""
    tools, tables = widget_tables(storage)
    parsed = read_pkgbuild(app_pkgbuild)
    problems = []
    if [parsed["variables"].get("pkgname")] != [APP_ONLY_HINTS["hearthwire-askpass"]["arch"]]:
        problems.append(f"the app package is {parsed['variables'].get('pkgname')!r}, the askpass hint names "
                        f"{APP_ONLY_HINTS['hearthwire-askpass']['arch']!r}")
    hinted = {package for tool, package in tables.get("arch", {}).items() if tool in tools}
    widget = read_pkgbuild(pkgbuild)
    widget_depends = {re.split(r"[<>=]", entry, maxsplit=1)[0] for entry in widget["variables"].get("depends") or []}
    app_depends = {re.split(r"[<>=]", entry, maxsplit=1)[0] for entry in parsed["variables"].get("depends") or []}
    extra = set(arch_optional(app_pkgbuild)) - hinted - NOT_TOOL_HINTS["arch"] - (widget_depends - app_depends)
    if extra:
        problems.append(f"arch-hyprland suggests {sorted(extra)}, which no widget hint names")
    missing = set(arch_optional(pkgbuild)) - set(arch_optional(app_pkgbuild)) - app_depends
    if missing:
        problems.append(f"arch-hyprland does not suggest the widget package's {sorted(missing)}")
    return problems


def fedora_optional(text):
    return re.findall(r"(?m)^Suggests:[ \t]+(\S+)[ \t]*$", text)


def debian_optional(text):
    field = re.search(r"(?m)^Suggests:[ \t]*\n((?:[ \t]+\S.*\n?)+)", text)
    assert field, "Suggests not found in debian/control"
    names = [item.strip() for item in field.group(1).replace("\n", " ").split(",") if item.strip()]
    for name in names:
        assert re.fullmatch(r"[a-z0-9][a-z0-9.+-]*", name), f"unexpected Suggests entry {name!r}"
    return names


def sync_problems(storage, pkgbuild, spec, control):
    tools, tables = widget_tables(storage)
    problems = []
    if sorted(tables) != sorted(FAMILIES + ("other",)):
        problems.append(f"TOOL_PACKAGES families must be {sorted(FAMILIES + ('other',))}, got {sorted(tables)}")
    for family, table in tables.items():
        if sorted(table) != sorted(tools):
            problems.append(f"TOOL_PACKAGES.{family} must have exactly the tools {sorted(tools)}, got {sorted(table)}")
    for tool, packages in APP_ONLY_HINTS.items():
        if tool not in tools:
            problems.append(f"app-only hint {tool} is not a tool the widget reports")
        for family, package in packages.items():
            if tables.get(family, {}).get(tool) != package:
                problems.append(f"TOOL_PACKAGES.{family}.{tool} must be {package!r}")
    suggested = {"arch": arch_optional(pkgbuild), "fedora": fedora_optional(spec), "debian": debian_optional(control)}
    for family in FAMILIES:
        packaged = set(suggested[family])
        stale = NOT_TOOL_HINTS[family] - packaged
        if stale:
            problems.append(f"{family}: {sorted(stale)} are listed as non-hint packages but not suggested")
        hinted = {package for tool, package in tables.get(family, {}).items() if tool in tools and tool not in APP_ONLY_HINTS}
        expected = packaged - NOT_TOOL_HINTS[family]
        if hinted - expected:
            problems.append(f"{family}: the widget names {sorted(hinted - expected)}, which the package doesn't suggest")
        if expected - hinted:
            problems.append(f"{family}: the package suggests {sorted(expected - hinted)}, which no widget hint names")
    return problems


def _texts():
    return tuple(path.read_text(encoding="utf-8") for path in (CHAT_STORAGE_JS, PKGBUILD, SPEC, CONTROL))


def test_tool_packages_match_the_packaging_files():
    assert sync_problems(*_texts()) == []


def test_the_app_package_suggests_only_hinted_packages():
    storage, pkgbuild = _texts()[:2]
    assert app_problems(storage, APP_PKGBUILD.read_text(encoding="utf-8"), pkgbuild) == []


@pytest.mark.parametrize(("old", "new"), [
    ("  'ollama: ", "  'zenity: prompts'\n  'ollama: "),
    ("  'fuse3: Stay signed in (encrypted chat sign-ins)'\n", ""),
    ("pkgname=hearthwire-hyprland", "pkgname=hearthwire-app"),
    # The widget's tools and Plasma depends, for the widget files the app carries (task 027).
    ("  'kwallet: the Plasma widget: Unlock with KDE Wallet (kwallet-query)'\n", ""),
    ("  'qt6-tools: the Plasma widget: Unlock with KDE Wallet (qdbus6)'\n", ""),
    ("  'kdialog: the Plasma widget: Stay signed in (passphrase prompts)'\n", ""),
    ("  'kirigami: the Plasma widget'\n", "  'kirigami: the Plasma widget'\n  'plasma-desktop: the Plasma widget'\n"),
])
def test_proof_an_app_package_off_the_hints_fails(old, new):
    storage, pkgbuild = _texts()[:2]
    app = APP_PKGBUILD.read_text(encoding="utf-8")
    assert app.count(old) == 1, f"proof fixture out of date: {old!r}"
    assert app_problems(storage, app.replace(old, new), pkgbuild)


def test_the_tables_cover_every_tool_the_widget_reports():
    tools, tables = widget_tables(CHAT_STORAGE_JS.read_text(encoding="utf-8"))
    assert tools == ["gocryptfs", "gocryptfs-v2", "kdialog", "hearthwire-askpass", "fusermount3", "kwallet-query", "qdbus6", "openssl", "secret-tool"]
    assert all(set(table) == set(tools) for table in tables.values())


MUTATIONS = [
    # An unknown extra tool (not app-only) without packaging; an app-only hint
    # with a changed package name or removed from the tools.
    (0, '        "secret-tool": "libsecret"\n    },\n    "fedora"',
     '        "secret-tool": "libsecret",\n        "hearthwire-extra": "hearthwire-extra"\n    },\n    "fedora"'),
    (0, '"hearthwire-askpass": "hearthwire-hyprland"', '"hearthwire-askpass": "hearthwire-askpass"'),
    (0, 'var MISSING_TOOLS = ["gocryptfs", "gocryptfs-v2", "kdialog", "hearthwire-askpass", "fusermount3"]',
     'var MISSING_TOOLS = ["gocryptfs", "gocryptfs-v2", "kdialog", "fusermount3"]'),
    # The widget names a package the packaging doesn't suggest.
    (0, '"kwallet-query": "kwallet",', '"kwallet-query": "kwallet6",'),
    (0, '"qdbus6": "qt6-qttools",', '"qdbus6": "qdbus-qt6",'),
    (0, '"qdbus6": "qdbus-qt6",', '"qdbus6": "qt6-tools",'),
    # A tool without a package, or an extra entry.
    (0, '        "secret-tool": "libsecret"\n    },\n    "fedora"', '        "x": "libsecret"\n    },\n    "fedora"'),
    (0, '"fusermount3": "fuse3",\n        "kwallet-query": "kwallet6"',
     '"fusermount3": "fuse3",\n        "zenity": "zenity",\n        "kwallet-query": "kwallet6"'),
    (0, 'var WALLET_TOOLS = ["kwallet-query", "qdbus6", "openssl", "secret-tool"]',
     'var WALLET_TOOLS = ["kwallet-query", "qdbus6", "openssl", "secret-tool", "zenity"]'),
    # The keyring tool's package names must be the packaging's.
    (0, '"secret-tool": "libsecret-tools"', '"secret-tool": "libsecret"'),
    (0, '"secret-tool": "libsecret"\n    },\n    "fedora"', '"secret-tool": "libsecret-tools"\n    },\n    "fedora"'),
    (0, 'var WALLET_TOOLS = ["kwallet-query", "qdbus6", "openssl", "secret-tool"]',
     'var WALLET_TOOLS = ["kwallet-query", "qdbus6", "openssl"]'),
    (0, '    "debian": {', '    "ubuntu": {'),
    # The packaging suggests a tool package no hint names, or drops one a hint names.
    (1, "  'openssl: setting up Unlock with KDE Wallet or the keyring'\n", ""),
    (1, "  'qt6-tools: Unlock with KDE Wallet (qdbus6)'", "  'qt6-qttools: Unlock with KDE Wallet (qdbus6)'"),
    (1, "  'kdialog: Stay signed in (passphrase prompts)'\n",
     "  'kdialog: Stay signed in (passphrase prompts)'\n  'zenity: Stay signed in (passphrase prompts)'\n"),
    (1, "  'ollama: built-in Ollama chat (or ollama-cuda / ollama-rocm)'\n", ""),
    # The helper's libsecret, the widget's kwallet: one package suggests both.
    (1, "  'libsecret: providers that keep their sign-in in Secret Service, and the keyring unlock (secret-tool)'\n", ""),
    (1, "  'kwallet: Unlock with KDE Wallet (kwallet-query)'\n", ""),
    (2, "Suggests:       fuse3\n", ""),
    (2, "Suggests:       kf6-kwallet\n", "Suggests:       kf6-kwallet\nSuggests:       kwalletmanager\n"),
    (2, "Suggests:       libsecret\n", ""),
    (3, " qdbus-qt6,\n", ""),
    (3, " kwallet6,\n libsecret-tools,", " kwallet6,\n qt6-tools-dev-tools,\n libsecret-tools,"),
    (3, " libsecret-tools,\n", ""),
]


@pytest.mark.parametrize(("index", "old", "new"), MUTATIONS, ids=[f"{index}:{n}" for n, (index, _, _) in enumerate(MUTATIONS)])
def test_proof_a_mismatch_in_either_direction_fails(index, old, new):
    texts = list(_texts())
    assert texts[index].count(old) == 1, f"proof fixture out of date: {old!r}"
    texts[index] = texts[index].replace(old, new)
    assert sync_problems(*texts)
