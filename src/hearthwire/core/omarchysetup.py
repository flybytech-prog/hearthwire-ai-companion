"""Omarchy extras for the hearthwire-hyprland app: keybind, autostart, bar plugin, status (task 015 A2, A3, A5b).

``--omarchy-setup status|add|remove`` with exactly one item (``--keybind``,
``--autostart`` or ``--bar``). No network, no credentials. Every
reply is the status below or ``{"ok":false,"error":code}`` with a fixed code.

Files (``<config>`` = ``$XDG_CONFIG_HOME`` when absolute, else ``~/.config``;
``<state>`` = ``$XDG_STATE_HOME`` when absolute, else ``~/.local/state``)::

    <config>/hypr/hyprland.lua      the user's; we append and cut BLOCK only
    <config>/hypr/hearthwire.lua    ours, 0600, MODULE_TEMPLATE with the key
    <config>/hypr/*.hearthwire-backup-<UTC>[.<n>]   0600, our newest 3 of each kind
    <config>/autostart/hearthwire-hyprland.desktop  ours, 0600, DESKTOP
    <config>/omarchy/plugins/hearthwire-usage/      ours, 0700, the packaged bar plugin files (0600)
    <state>/hearthwire/bar/usage.json       the bar file (agentspanel.py); removed with the bar item
    <state>/hearthwire/omarchy-setup.json   0600, what we installed (key, sha256, plugin file sha256s)
    <state>/hearthwire/omarchy-setup.lock   0600, empty; its flock serializes setup runs

The key (``--key``) is accepted only in its canonical form (``valid_key``) and
reaches the module only through the fixed token tables: no input byte is
copied into a file. Every file is opened below a descriptor of its folder
without following links; a link, a file or folder of someone else, a folder
others may write, an oversized ``hyprland.lua`` or a file of ours the user
edited is ``unsafe-file`` and nothing changes. A backup comes before any
change. Hyprland reloads on write and ``hyprctl reload`` says ``ok`` even
for a broken module (R0), so after a change the helper compares
``hyprctl configerrors`` with the lines it printed before (a multiset of the
stripped non-empty lines) three times a second apart; any new line puts the
old bytes back and replies ``config-error-restored``. Our own ``hyprctl reload``
is sent only when ``misc:disable_autoreload`` is set, and two reload triggers
of ours are never closer than WRITE_GAP (F1: Hyprland 0.56.2 deadlocks on two
reloads in quick succession while a config error is shown).

Before writing, a key that clashes (``hyprctl binds -j``, Omarchy's
``omarchy-menu-keybindings --print`` that also lists the Lua binds (R0c), or
reserved: SUPER with a digit, ``OMARCHY_LUA_RESERVED``) is ``key-taken``, except the default
key (K1), which installs anyway. ``status`` then says ``keyConflict``: true
when another bind has our installed key, null when hyprctl can't tell. Add and
change run under the stop-signal handling: a stop during the configerrors
check puts the old bytes back and replies ``interrupted``.

Every run has one deadline (round 3, ``_deadline_seconds``) that the lock
wait and every tool call and wait share, the status after a change too; it
passing in the middle of a change runs the same undo and replies ``os-error``.

``$OMARCHY_PATH`` (absolute) or ``/usr/share/omarchy`` must be a real folder
of root's or the user's that nobody else may write, else ``not-omarchy``.
Nothing below it is ever opened or run: ``collectors`` only ``os.stat``\\ s
``bin/omarchy-agent-usage-<name>`` there (or finds it on PATH).
"""

from __future__ import annotations

import collections
import errno
import fcntl
import hashlib
import json
import os
import re
import select
import shutil
import stat
import subprocess
import time
from collections.abc import Iterator, Mapping
from contextlib import contextmanager
from pathlib import Path
from typing import Optional

from . import termination
from .catalog import PROVIDER_IDS
from .childenv import child_environment
from .jsondepth import check_depth
from .webdata import HelperError, _close, _descriptors, open_base, open_child_dir

OPERATIONS = ("status", "add", "remove")
ITEMS = ("keybind", "autostart", "bar")
ERRORS = frozenset({
    "not-omarchy", "unsafe-file", "key-taken", "bad-key", "config-error-restored", "missing-tool", "os-error",
})

# --- the key (user decision Q1, Q-N5) ------------------------------------------------------------------

# User decision K1: an unusual combination, so a clash is unlikely. A clash of this key only warns
# (status ``keyConflict``); any other key that clashes is refused (``key-taken``).
DEFAULT_KEY = "SUPER+CTRL+ALT+U"
MAX_KEY_LENGTH = 24
# The only accepted form, in this order; no normalization. Plain ASCII ranges, no IGNORECASE.
KEY_PATTERN = re.compile(r"(SUPER\+)?(CTRL\+)?(ALT\+)?(SHIFT\+)?([A-Z]|[0-9]|F[1-9]|F1[0-2])")
# What the module gets: the token of each part, never the input's own bytes.
MODIFIER_TOKENS = {"SUPER": "SUPER", "CTRL": "CTRL", "ALT": "ALT", "SHIFT": "SHIFT"}
KEY_TOKENS = {name: name for name in (
    [chr(code) for code in range(ord("A"), ord("Z") + 1)] + [str(digit) for digit in range(10)]
    + [f"F{number}" for number in range(1, 13)])}
# Hyprland's modifier bits (SUPER+SHIFT = 65 proven in R0).
MODMASK = {"SHIFT": 1, "CTRL": 4, "ALT": 8, "SUPER": 64}
_MODIFIER_ORDER = ("SUPER", "CTRL", "ALT", "SHIFT")
_FUNCTION_KEY = re.compile(r"F(?:[1-9]|1[0-2])")
# R0b: ``hyprctl binds -j`` shows ``key ""`` for every Lua-function bind (59 on stock Omarchy 4.5,
# all holding SUPER; the workspace keys are among them) and keycode 0 for every bind, so those keys
# are invisible to it. R0c: Omarchy's keybinding menu lists them (_menu_binds). K1, kept also when
# the menu is there: any digit while SUPER is held counts as taken (the workspace keys), plus the
# (modmask, key) pairs of this fixed table, pinned to Omarchy 4.5 (P7b found no other key to add).
# Omarchy's Lua files are never read at run time.
_DIGITS = frozenset("0123456789")
OMARCHY_LUA_RESERVED: frozenset[tuple[int, str]] = frozenset()


def parse_key(value: object) -> Optional[tuple[tuple[str, ...], str]]:
    """(modifiers in canonical order, key) for a valid canonical key, else None.

    At least one of SUPER, CTRL and ALT; CTRL with ALT never on F1-F12 (the
    console switch), whatever else is held.
    """
    if not isinstance(value, str) or not value or len(value) > MAX_KEY_LENGTH:
        return None
    match = KEY_PATTERN.fullmatch(value)
    if match is None:
        return None
    modifiers = tuple(name for name, part in zip(_MODIFIER_ORDER, match.groups()[:4]) if part)
    key = match.group(5)
    if not {"SUPER", "CTRL", "ALT"} & set(modifiers):
        return None
    if {"CTRL", "ALT"} <= set(modifiers) and _FUNCTION_KEY.fullmatch(key):
        return None
    return modifiers, key


def valid_key(value: object) -> bool:
    return parse_key(value) is not None


def lua_key(value: str) -> str:
    """``SUPER + SHIFT + U``: the joined tokens; ValueError for a key that is not valid."""
    parsed = parse_key(value)
    if parsed is None:
        raise ValueError("Not a canonical key.")
    modifiers, key = parsed
    return " + ".join([MODIFIER_TOKENS[name] for name in modifiers] + [KEY_TOKENS[key]])


def modmask(value: str) -> int:
    parsed = parse_key(value)
    if parsed is None:
        raise ValueError("Not a canonical key.")
    return sum(MODMASK[name] for name in parsed[0])


# --- fixed bytes ---------------------------------------------------------------------------------------

APP_EXECUTABLE = "/usr/bin/hearthwire-hyprland"
MODULE_NAME = "hearthwire.lua"
CONFIG_NAME = "hyprland.lua"
LEGACY_CONFIG_NAME = "hyprland.conf"
HYPR_DIR = "hypr"
AUTOSTART_DIR = "autostart"
DESKTOP_NAME = "hearthwire-hyprland.desktop"
BLOCK = (b"\n-- >>> hearthwire (remove: hearthwire --omarchy-setup remove --keybind) >>>\n"
         b"require(\"hypr.hearthwire\")\n-- <<< hearthwire <<<\n")
# A marker line without the whole block is an edited block: never guessed at.
MARKERS = (b"-- >>> hearthwire", b"-- <<< hearthwire")
MODULE_TEMPLATE = (
    "-- Managed by Hearthwire; `hearthwire --omarchy-setup remove --keybind` deletes it.\n"
    "hl.bind(\"{key}\", hl.dsp.exec_cmd(\"/usr/bin/hearthwire-hyprland --toggle\"), "
    "{{ description = \"Hearthwire\" }})\n"
    "hl.window_rule({{ name = \"hearthwire-hyprland\", match = {{ class = \"hearthwire-hyprland\" }}, "
    "float = true, center = true }})\n"
    "hl.window_rule({{ name = \"hearthwire-askpass\", match = {{ class = \"hearthwire-askpass\" }}, "
    "float = true, center = true }})\n"
)
DESKTOP = (
    b"[Desktop Entry]\n"
    b"Type=Application\n"
    b"Name=Hearthwire\n"
    b"Exec=/usr/bin/hearthwire-hyprland --background\n"
    b"Icon=hearthwire\n"
    b"X-Hearthwire-Managed=true\n"
)


# Our module's first line: a hearthwire.lua that starts with it is ours, also once edited (review A L2).
MODULE_HEADER = MODULE_TEMPLATE.split("\n", 1)[0].encode("ascii") + b"\n"


def module_bytes(key: str) -> bytes:
    return MODULE_TEMPLATE.format(key=lua_key(key)).encode("ascii")


_MODULE_BIND = re.compile(rb'hl\.bind\("([A-Z0-9 +]{1,40})", ')


def _module_key(module: bytes) -> Optional[str]:
    """The canonical key when ``module`` is exactly what module_bytes makes for it, else None."""
    lines = module.split(b"\n")
    match = _MODULE_BIND.match(lines[1]) if len(lines) > 1 else None
    if match is None:
        return None
    key = match.group(1).decode("ascii").replace(" + ", "+")
    return key if valid_key(key) and module_bytes(key) == module else None


# --- limits, names ---------------------------------------------------------------------------------------

FILE_MODE = 0o600
DIR_MODE = 0o700
MAX_CONFIG_BYTES = 1024 * 1024
MAX_MODULE_BYTES = 64 * 1024
MAX_STATE_BYTES = 16 * 1024
MAX_STATE_DEPTH = 4
# hyprctl output; ``binds -j`` is ~112 KiB on stock Omarchy 4.5 (R0), so it gets more room.
MAX_OUTPUT = 64 * 1024
MAX_BINDS_OUTPUT = 1024 * 1024
HYPRCTL_TIMEOUT = 5.0
# Seconds before each configerrors look after a change (R0: read at 1 s, 2 s and 3 s).
ERROR_CHECK_DELAYS = (1.0, 1.0, 1.0)
# F1 (build-4-f1.md): Hyprland 0.56.2 can deadlock on two config reloads close together while a config
# error is shown. Every write Hyprland may reload on, and every reload of ours, comes this long after the
# last one ended.
WRITE_GAP = 1.0
# L2: the reload at the end of a keybind undo. The undo is at most three spaced triggers (3 x WRITE_GAP) and
# this reload, so with the 0.3 s stop of a hung hyprctl it ends within the app's 6 s SIGTERM grace. A stop
# right after the first install write waits one more gap (the second write), and no other: a reload of ours
# checks the stop before its gap (N1). SIGTERM to exit: at most 4 x WRITE_GAP + this + 0.3 s, about 5.3 s.
UNDO_RELOAD_TIMEOUT = 1.0
LOCK_WAIT_SECONDS = 20.0
KEEP_BACKUPS = 3
STATE_FORMAT = "hearthwire-omarchy-setup"
STATE_VERSION = 1
STATE_DIR = "hearthwire"
STATE_NAME = "omarchy-setup.json"
LOCK_NAME = "omarchy-setup.lock"
DEFAULT_OMARCHY_PATH = "/usr/share/omarchy"
# Our catalog id -> the name of Omarchy's own usage collector for it (Q-N2: antigravity is agy).
COLLECTOR_NAMES = {"claude": "claude", "codex": "codex", "cursor": "cursor", "antigravity": "agy",
                   "copilot": "copilot", "devin": "devin", "grok": "grok"}
COLLECTOR_PREFIX = "omarchy-agent-usage-"

AUTORELOAD_OPTION = "misc:disable_autoreload"
_HYPRCTL_COMMANDS = (["binds", "-j"], ["reload"], ["configerrors"], ["getoption", AUTORELOAD_OPTION, "-j"])
# R0c: Omarchy's keybinding menu prints every bind, the Lua ones too ("SUPER + K    Keybindings").
MENU_TOOL = "omarchy-menu-keybindings"
_MENU_COMMAND = ["--print"]
MENU_TIMEOUT = 15.0
MAX_MENU_OUTPUT = 256 * 1024
# The bar item (A5b, R0c).
PLUGIN_ID = "hearthwire.usage"
PACKAGED_BAR_DIR = "/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage"
BAR_FILES = ("manifest.json", "BarWidget.qml", "BarLogic.js")
# Review A3 L3: Omarchy's registry watches the folder; the manifest comes last, and goes first.
BAR_WRITE_ORDER = ("BarWidget.qml", "BarLogic.js", "manifest.json")
PLUGINS_DIRS = ("omarchy", "plugins")
PLUGIN_DIR = "hearthwire-usage"
SHELL_CONFIG = "shell.json"
MAX_PLUGIN_FILE = 64 * 1024
MAX_SHELL_CONFIG = 1024 * 1024
OMARCHY_TOOL = "omarchy"
CATALOG_TOOL = "omarchy-plugin-catalog"
SHELL_TOOL = "omarchy-shell"
OMARCHY_TIMEOUT = 15.0
MAX_CATALOG_OUTPUT = 1024 * 1024
# R0c: a new plugin folder is picked up in about 5 s; the catalog is polled this long, twice at most.
BAR_WAIT = 10.0
BAR_POLL = 0.5
# Review A3 L2: the undo's disable of a bar Add has UNDO_TIMEOUT of its own (never cut by the deadline).
UNDO_TIMEOUT = 4.0
# Round 3 (time budgets): one deadline per run, counted from its start, shared by the lock wait and every
# tool call and wait (each gets the smaller of its own limit and what is left); an undo keeps its own short
# limits (UNDO_RELOAD_TIMEOUT, UNDO_TIMEOUT). Each is the app's limit for the call (OmarchySetup.js
# timeoutMs) minus about 5 s, the undo and one WRITE_GAP already started (docs/provider-contracts.md
# "Time bounds"). ``--agents-panel clear`` runs no tool and waits for nothing: no deadline.
CHANGE_DEADLINE = 53.0      # keybind and autostart add, change, remove (app: 65 s)
ADD_BAR_DEADLINE = 64.0     # add --bar (app: 75 s)
REMOVE_BAR_DEADLINE = 54.0  # remove --bar (app: 60 s)
STATUS_DEADLINE = 14.0      # status (app: 20 s)
# A keybind change starts writing only with this much left: our writes, the three looks and the binds look
# with tools that answer at once take about 5 s. Less is os-error with nothing changed.
CHANGE_MINIMUM = 8.0
BAR_STATE_DIR = "bar"
BAR_STATE_FILE = "usage.json"
_BAR_TEMPORARY = re.compile(r"\.usage\.json\.[0-9a-f]{16}\.tmp")
_TOOL_COMMANDS = {
    "hyprctl": _HYPRCTL_COMMANDS,
    MENU_TOOL: (_MENU_COMMAND,),
    OMARCHY_TOOL: (["plugin", "enable", PLUGIN_ID], ["plugin", "disable", PLUGIN_ID]),
    CATALOG_TOOL: ([],),
    SHELL_TOOL: (["shell", "rescanPlugins"],),
}
_BACKUP_SUFFIX = re.compile(r"\.hearthwire-backup-([0-9]{8}T[0-9]{6}Z)(?:\.([1-9][0-9]?))?")
MAX_BACKUPS_PER_SECOND = 100
# Temporaries of _replace/_create_exclusive (hypr and autostart folders) and of _write_state.
_TEMPORARY = re.compile(r"\.(?:(?:hyprland\.lua|hearthwire\.lua|hearthwire-hyprland\.desktop|manifest\.json"
                        r"|BarWidget\.qml|BarLogic\.js)\.hearthwire-"
                        r"|omarchy-setup\.json\.)[0-9a-f]{16}\.tmp")
_READ_FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC | os.O_NOCTTY
_CREATE_FLAGS = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NOCTTY
_FOREIGN_WRITE = stat.S_IWGRP | stat.S_IWOTH
_POLL_INTERVAL = 0.05
_WOULD_BLOCK = {errno.EAGAIN, errno.EWOULDBLOCK, errno.EACCES}


def _values(environ: Optional[Mapping[str, str]]) -> Mapping[str, str]:
    return os.environ if environ is None else environ


def _base(environ: Optional[Mapping[str, str]], name: str, *default: str) -> str:
    configured = _values(environ).get(name) or ""
    if configured and os.path.isabs(configured):
        return configured
    return str(Path.home().joinpath(*default))


def config_base(environ: Optional[Mapping[str, str]] = None) -> str:
    return _base(environ, "XDG_CONFIG_HOME", ".config")


def state_base(environ: Optional[Mapping[str, str]] = None) -> str:
    return _base(environ, "XDG_STATE_HOME", ".local", "state")


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# --- Omarchy and its collectors (A3) ------------------------------------------------------------------


def omarchy_path(environ: Optional[Mapping[str, str]] = None, lstat=os.lstat) -> Optional[str]:
    """``$OMARCHY_PATH`` when absolute, else ``/usr/share/omarchy``; None unless it is a real
    folder (not a link) of root's or the user's that group and others may not write."""
    value = _values(environ).get("OMARCHY_PATH") or ""
    path = (value.rstrip("/") or "/") if value.startswith("/") else DEFAULT_OMARCHY_PATH
    if "\x00" in path or os.path.normpath(path) != path or path == "/":
        return None
    try:
        info = lstat(path)
    except (OSError, ValueError):
        return None
    if not stat.S_ISDIR(info.st_mode) or info.st_uid not in (0, os.getuid()) or info.st_mode & _FOREIGN_WRITE:
        return None
    return path


def collectors(environ: Optional[Mapping[str, str]] = None, omarchy: Optional[str] = None) -> list[str]:
    """Our catalog ids, in catalog order, for which Omarchy has a usage collector.

    Found on the inherited PATH or as a regular executable in ``<omarchy>/bin``
    (``os.stat`` only: never opened, never run).
    """
    found = []
    search = _values(environ).get("PATH")
    for provider in PROVIDER_IDS:
        name = COLLECTOR_NAMES.get(provider)
        if name is None:
            continue
        program = COLLECTOR_PREFIX + name
        present = bool(shutil.which(program, path=search)) if search else False
        if not present and omarchy is not None:
            try:
                info = os.stat(os.path.join(omarchy, "bin", program))
                present = stat.S_ISREG(info.st_mode) and bool(info.st_mode & 0o111)
            except OSError:
                present = False
        if present:
            found.append(provider)
    return found


def hyprland_kind(environ: Optional[Mapping[str, str]] = None) -> str:
    """``lua`` (hyprland.lua exists, whatever it is), ``conf`` (only hyprland.conf), else ``none``."""
    folder = os.path.join(config_base(environ), HYPR_DIR)
    if os.path.lexists(os.path.join(folder, CONFIG_NAME)):
        return "lua"
    if os.path.lexists(os.path.join(folder, LEGACY_CONFIG_NAME)):
        return "conf"
    return "none"


# --- folders and files -------------------------------------------------------------------------------


def _unsafe(error: HelperError) -> HelperError:
    if error.code in ("symlink", "not-owned", "not-directory"):
        return HelperError("unsafe-file")
    return error


def _private_folder(descriptor: int) -> None:
    """A folder others may write could have its entries swapped under us: unsafe-file."""
    try:
        info = os.fstat(descriptor)
    except OSError:
        raise HelperError("os-error") from None
    if info.st_uid != os.getuid() or info.st_mode & _FOREIGN_WRITE:
        raise HelperError("unsafe-file")


def _open_folder(base: str, names: tuple[str, ...], opened: list[int], *, create_last: bool = False) -> Optional[int]:
    """``base/names...``: base followed (the user's choice, must be ours), every name below it a
    real folder of ours that nobody else may write. None when one is missing.

    ``create_last`` makes only the last folder (0700) when it is missing; an
    existing one keeps its mode.
    """
    try:
        parent = open_base(base, create=False)
    except HelperError as error:
        raise _unsafe(error) from None
    if parent is None:
        return None
    opened.append(parent)
    for index, name in enumerate(names):
        if create_last and index == len(names) - 1:
            try:
                os.mkdir(name, DIR_MODE, dir_fd=parent)
            except FileExistsError:
                pass
            except OSError:
                raise HelperError("os-error") from None
        try:
            child = open_child_dir(parent, name, create=False)
        except HelperError as error:
            raise _unsafe(error) from None
        if child is None:
            return None
        opened.append(child)
        _private_folder(child)
        parent = child
    return parent


def _read(folder: int, name: str, limit: int) -> Optional[bytes]:
    """A regular file of ours, at most ``limit`` bytes; None when missing. Anything else: unsafe-file."""
    try:
        descriptor = os.open(name, _READ_FLAGS, dir_fd=folder)
    except FileNotFoundError:
        return None
    except OSError as error:
        raise HelperError("unsafe-file" if error.errno in (errno.ELOOP, errno.ENXIO) else "os-error") from None
    try:
        info = os.fstat(descriptor)
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_size > limit:
            raise HelperError("unsafe-file")
        data = b""
        while len(data) <= limit:
            chunk = os.pread(descriptor, limit + 1 - len(data), len(data))
            if not chunk:
                break
            data += chunk
        if len(data) > limit:
            raise HelperError("unsafe-file")
        return data
    except OSError:
        raise HelperError("os-error") from None
    finally:
        _close(descriptor)


def _mode_of(folder: int, name: str) -> int:
    try:
        return stat.S_IMODE(os.stat(name, dir_fd=folder, follow_symlinks=False).st_mode)
    except OSError:
        raise HelperError("os-error") from None


def _exists(folder: int, name: str) -> bool:
    try:
        os.stat(name, dir_fd=folder, follow_symlinks=False)
        return True
    except FileNotFoundError:
        return False
    except OSError:
        raise HelperError("os-error") from None


def _unlink(folder: int, name: str) -> None:
    try:
        os.unlink(name, dir_fd=folder)
    except OSError:
        pass


def _write_new(folder: int, name: str, data: bytes, mode: int = FILE_MODE) -> None:
    """Create ``name`` (O_EXCL, no link followed), write, fsync."""
    try:
        descriptor = os.open(name, _CREATE_FLAGS, FILE_MODE, dir_fd=folder)
    except OSError:
        raise HelperError("os-error") from None
    try:
        if mode != FILE_MODE:
            os.fchmod(descriptor, mode)
        view = memoryview(data)
        while view:
            view = view[os.write(descriptor, view):]
        os.fsync(descriptor)
    except OSError:
        _close(descriptor)
        descriptor = -1
        _unlink(folder, name)
        raise HelperError("os-error") from None
    finally:
        _close(descriptor)


def _replace(folder: int, name: str, data: bytes, mode: int, expected: Optional[bytes]) -> None:
    """Replace ``name`` atomically with ``data`` at ``mode``: a new temporary, then rename.

    ``expected``: compare before write, the bytes ``name`` must still hold
    (None: it must still be missing). A change in between is unsafe-file.
    """
    temporary = f".{name}.hearthwire-{os.urandom(8).hex()}.tmp"
    _write_new(folder, temporary, data, mode)
    try:
        if _read(folder, name, MAX_CONFIG_BYTES) != expected:
            raise HelperError("unsafe-file")
        os.rename(temporary, name, src_dir_fd=folder, dst_dir_fd=folder)
        os.fsync(folder)
    except OSError:
        _unlink(folder, temporary)
        raise HelperError("os-error") from None
    except HelperError:
        _unlink(folder, temporary)
        raise


def _create_exclusive(folder: int, name: str, data: bytes) -> None:
    """A new file ``name`` with all of ``data`` or nothing: a temporary, then a hard link (never replaces)."""
    temporary = f".{name}.hearthwire-{os.urandom(8).hex()}.tmp"
    _write_new(folder, temporary, data)
    try:
        os.link(temporary, name, src_dir_fd=folder, dst_dir_fd=folder, follow_symlinks=False)
        os.fsync(folder)
    except FileExistsError:
        raise HelperError("unsafe-file") from None
    except OSError:
        raise HelperError("os-error") from None
    finally:
        _unlink(folder, temporary)


def _utc_stamp() -> str:
    return time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())


def _backup(folder: int, name: str, data: bytes) -> str:
    """``<name>.hearthwire-backup-<UTC>``, 0600, O_EXCL; a later one in the same second gets
    ``.1``, ``.2``... after the highest there (never a freed lower number, which would sort
    as the oldest). Then only our newest KEEP_BACKUPS of ``name`` stay."""
    stamp = _utc_stamp()
    taken = [order for order, _ in _backups(folder, name) if order[0] == stamp]
    number = max((order[1] + 1 for order in taken), default=0)
    if number >= MAX_BACKUPS_PER_SECOND:
        raise HelperError("os-error")
    backup = f"{name}.hearthwire-backup-{stamp}" + (f".{number}" if number else "")
    _write_new(folder, backup, data)
    for _, entry in sorted(_backups(folder, name))[:-KEEP_BACKUPS]:
        _unlink(folder, entry)
    return backup


def _backups(folder: int, name: str) -> list[tuple[tuple[str, int], str]]:
    """((stamp, number), entry) for each backup of ``name`` that is our regular file."""
    try:
        names = os.listdir(folder)
    except OSError:
        raise HelperError("os-error") from None
    ours = []
    for entry in names:
        if not entry.startswith(name):
            continue
        match = _BACKUP_SUFFIX.fullmatch(entry[len(name):])
        if match is None:
            continue
        try:
            info = os.stat(entry, dir_fd=folder, follow_symlinks=False)
        except OSError:
            continue
        if stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid():
            ours.append(((match.group(1), int(match.group(2) or 0)), entry))
    return ours


def _clear_temporaries(folder: int) -> None:
    """Temporaries a killed run left; called under the setup lock."""
    try:
        names = os.listdir(folder)
    except OSError:
        return
    for name in names:
        if _TEMPORARY.fullmatch(name):
            _unlink(folder, name)


# --- the run's deadline (round 3) ---------------------------------------------------------------------


class _Deadline:
    """The one deadline of a run: the lock wait and every tool call and wait get at most what is left of it."""

    def __init__(self, seconds: float):
        self.at = time.monotonic() + seconds

    def ended(self) -> bool:
        return time.monotonic() >= self.at

    def cap(self, seconds: float) -> float:
        """``seconds``, or less when the deadline comes sooner; os-error once it has passed."""
        left = self.at - time.monotonic()
        if left <= 0:
            raise HelperError("os-error")
        return min(seconds, left)

    def until(self, seconds: float) -> float:
        """A monotonic time ``seconds`` from now, never past the deadline."""
        return min(time.monotonic() + seconds, self.at)

    def require(self, seconds: float) -> None:
        """os-error unless at least ``seconds`` are left: a change that could not finish is never started."""
        if self.at - time.monotonic() < seconds:
            raise HelperError("os-error")


# Outside run() (a direct call): no deadline, each call has its own limit only.
_DEADLINE = _Deadline(float("inf"))


@contextmanager
def _within(seconds: float) -> Iterator[None]:
    global _DEADLINE
    previous, _DEADLINE = _DEADLINE, _Deadline(seconds)
    try:
        yield
    finally:
        _DEADLINE = previous


# --- the state file and the lock ---------------------------------------------------------------------


def _empty_state() -> dict[str, object]:
    return {"format": STATE_FORMAT, "version": STATE_VERSION, "keybind": None, "autostart": None, "bar": None}


def _hash_entry(value: object, *keys: str) -> Optional[dict[str, str]]:
    if not isinstance(value, dict) or set(value) != {"sha256", *keys}:
        return None
    if not isinstance(value["sha256"], str) or re.fullmatch(r"[0-9a-f]{64}", value["sha256"]) is None:
        return None
    if "key" in keys and not valid_key(value["key"]):
        return None
    return {name: value[name] for name in ("sha256", *keys)}


def _bar_entry(value: object) -> Optional[dict[str, object]]:
    """Exactly one of these shapes, else None:

    - installed: ``{"pluginId": PLUGIN_ID, "files": {<each of BAR_FILES>: sha256}}``;
    - a cleanup left to do (review A3 re-review): ``{"pluginId", "files": {<some of BAR_FILES>: sha256},
      "enabled": false|null, "pending": "cleanup"}``: what we wrote and may still be on disk, so a later
      run still knows those bytes as ours after a package upgrade. ``enabled`` null: can't tell.
    """
    if not isinstance(value, dict) or value.get("pluginId") != PLUGIN_ID:
        return None
    pending = set(value) == {"pluginId", "files", "enabled", "pending"}
    if not pending and set(value) != {"pluginId", "files"}:
        return None
    files = value["files"]
    if not isinstance(files, dict):
        return None
    if not (set(files) <= set(BAR_FILES) if pending else set(files) == set(BAR_FILES)):
        return None
    if not all(isinstance(sha, str) and re.fullmatch(r"[0-9a-f]{64}", sha) for sha in files.values()):
        return None
    entry: dict[str, object] = {"pluginId": PLUGIN_ID,
                                "files": {name: files[name] for name in BAR_FILES if name in files}}
    if pending:
        if value["pending"] != "cleanup" or (value["enabled"] is not False and value["enabled"] is not None):
            return None
        entry.update(enabled=value["enabled"], pending="cleanup")
    return entry


def _pending_entry(current: Mapping[str, Optional[bytes]], enabled: Optional[bool]) -> dict[str, object]:
    """The cleanup entry for the files on disk now (``current``)."""
    return {"pluginId": PLUGIN_ID,
            "files": {name: _sha256(data) for name, data in current.items() if data is not None},
            "enabled": enabled, "pending": "cleanup"}


def parse_state(data: Optional[bytes]) -> dict[str, object]:
    """What the state file says we installed; anything odd reads as nothing installed."""
    state = _empty_state()
    if not data:
        return state
    try:
        text = data.decode("utf-8")
        check_depth(text, MAX_STATE_DEPTH)
        value = json.loads(text)
    except (UnicodeDecodeError, ValueError, RecursionError):
        return state
    if not isinstance(value, dict) or value.get("format") != STATE_FORMAT or value.get("version") != STATE_VERSION:
        return state
    state["keybind"] = _hash_entry(value.get("keybind"), "key")
    state["autostart"] = _hash_entry(value.get("autostart"))
    state["bar"] = _bar_entry(value.get("bar"))
    return state


def _write_state(folder: int, state: dict[str, object]) -> None:
    data = json.dumps(state, ensure_ascii=True, separators=(",", ":")).encode("ascii")
    temporary = f".{STATE_NAME}.{os.urandom(8).hex()}.tmp"
    _write_new(folder, temporary, data)
    try:
        os.replace(temporary, STATE_NAME, src_dir_fd=folder, dst_dir_fd=folder)
        os.fsync(folder)
    except OSError:
        _unlink(folder, temporary)
        raise HelperError("os-error") from None


def _state_folder(environ: Optional[Mapping[str, str]], opened: list[int]) -> int:
    """``<state>/hearthwire`` (made 0700 when missing), never through a link."""
    try:
        parent = open_base(state_base(environ), create=True)
        opened.append(parent)
        folder = open_child_dir(parent, STATE_DIR, create=True)
    except HelperError as error:
        raise _unsafe(error) from None
    assert folder is not None
    opened.append(folder)
    return folder


def _read_state(environ: Optional[Mapping[str, str]]) -> dict[str, object]:
    with _descriptors() as opened:
        try:
            parent = open_base(state_base(environ), create=False)
            if parent is None:
                return _empty_state()
            opened.append(parent)
            folder = open_child_dir(parent, STATE_DIR, create=False)
        except HelperError:
            return _empty_state()
        if folder is None:
            return _empty_state()
        opened.append(folder)
        try:
            return parse_state(_read(folder, STATE_NAME, MAX_STATE_BYTES))
        except HelperError:
            return _empty_state()


@contextmanager
def _locked(folder: int) -> Iterator[None]:
    try:
        descriptor = os.open(LOCK_NAME, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NOCTTY,
                             FILE_MODE, dir_fd=folder)
    except OSError:
        raise HelperError("unsafe-file") from None
    try:
        info = os.fstat(descriptor)
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid():
            raise HelperError("unsafe-file")
        deadline = _DEADLINE.until(LOCK_WAIT_SECONDS)
        while True:
            try:
                fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except OSError as error:
                if error.errno not in _WOULD_BLOCK:
                    raise HelperError("os-error") from None
            if time.monotonic() >= deadline:
                raise HelperError("os-error")
            time.sleep(_POLL_INTERVAL)
        yield
    finally:
        _close(descriptor)  # Closing releases the flock.


# --- hyprctl -----------------------------------------------------------------------------------------


def _hyprctl_path() -> str:
    path = shutil.which("hyprctl")
    if not path or not os.path.isabs(path):
        raise HelperError("missing-tool")
    return path


def _hyprctl(tool: str, *arguments: str, limit: int = MAX_OUTPUT, timeout: Optional[float] = None,
             interruptible: bool = False, undo: bool = False) -> bytes:
    """``interruptible``: a stop signal ends the call at once (Stopped), for the calls before and during a
    change's check, so its undo starts at once (L1, L2). ``timeout``: HYPRCTL_TIMEOUT unless shorter.
    ``undo``: see _run."""
    if list(arguments) not in _HYPRCTL_COMMANDS:
        raise HelperError("os-error")
    return _run(tool, list(arguments), limit, HYPRCTL_TIMEOUT if timeout is None else timeout, child_environment(),
                interruptible=interruptible, undo=undo)


def _menu_binds(environ: Optional[Mapping[str, str]] = None) -> list[object]:
    """K1 + R0c: the binds ``omarchy-menu-keybindings --print`` lists, as ``{modmask, key, description}``.

    Found on PATH only (never run from below $OMARCHY_PATH); its environment is
    ours without HEARTHWIRE_* plus the resolved OMARCHY_PATH. Missing, failing
    or not Omarchy: [] (``hyprctl binds -j`` and the reserved rule still count).
    Lines whose modifiers or key aren't plain words are skipped.
    """
    omarchy = omarchy_path(environ)
    tool = shutil.which(MENU_TOOL)
    if omarchy is None or not tool or not os.path.isabs(tool):
        return []
    try:
        output = _run(tool, list(_MENU_COMMAND), MAX_MENU_OUTPUT, MENU_TIMEOUT,
                      {**child_environment(), "OMARCHY_PATH": omarchy})
        text = output.decode("utf-8")
    except (HelperError, UnicodeDecodeError):
        return []
    found: list[object] = []
    for line in text.splitlines():
        # Omarchy 4.6.1 prints "SUPER SHIFT + Y   \u2192 YouTube" (checked in a VM): space separated modifiers, then the
        # text after an arrow (U+2192; "->" and "=>" too). Older/other lines: key part, a tab or 2+ spaces, text.
        arrow = _MENU_ARROW.match(line.strip())
        if arrow:
            parts = [arrow.group(1), arrow.group(2)]
        else:
            parts = re.split(r"\t+| {2,}", line.strip(), maxsplit=1)
        names = [word for chunk in parts[0].split("+") for word in (chunk.split() or [""])]
        if len(names) < 1 or not all(_MENU_WORD.fullmatch(name) for name in names):
            continue
        modifiers, key = [name.upper() for name in names[:-1]], names[-1]
        if not set(modifiers) <= set(MODMASK) or len(set(modifiers)) != len(modifiers):
            continue
        found.append({"modmask": sum(MODMASK[name] for name in modifiers), "key": key,
                      "description": parts[1].strip() if len(parts) > 1 else ""})
    return found


_MENU_WORD = re.compile(r"[A-Za-z0-9_]{1,32}")
_MENU_ARROW = re.compile(r"([\w+]+(?: [\w+]+)*)\s*(?:->|\u2192|=>)\s*(.*)")


def _run(tool: str, argv: list[str], limit: int, timeout: float, environment: Mapping[str, str],
         *, interruptible: bool = False, undo: bool = False) -> bytes:
    """The tool's stdout (at most ``limit`` bytes) after a 0 exit within ``timeout``; else os-error.

    ``timeout`` is cut to what is left of the run's deadline (os-error once it has passed), except for an
    ``undo`` call: an undo runs after the deadline too and has its own short limit (round 3).

    A tool of _TOOL_COMMANDS only, from an absolute path, with an argv list of
    fixed words, no shell, stdin and stderr on /dev/null, its own process
    group, no ``HEARTHWIRE_*`` variable; never echoed. ``interruptible``: a
    stop signal ends the wait at once (Stopped); the ``finally`` stops the
    child's process group either way.
    """
    allowed = _TOOL_COMMANDS.get(os.path.basename(tool), ())
    if not undo:
        timeout = _DEADLINE.cap(timeout)
    if not os.path.isabs(tool) or argv not in allowed or timeout <= 0:
        raise HelperError("os-error")
    if interruptible:
        termination.check()
    argv = [tool, *argv]
    try:
        child = subprocess.Popen(
            argv,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            close_fds=True,
            env=child_environment(environment),  # Task 014: no HEARTHWIRE_* (childenv.py).
            process_group=0,
        )
    except OSError:
        raise HelperError("missing-tool") from None
    try:
        assert child.stdout is not None
        deadline = time.monotonic() + timeout
        output = bytearray()
        descriptor = child.stdout.fileno()
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise HelperError("os-error")
            if interruptible:
                termination.check()
                remaining = min(remaining, termination.POLL_INTERVAL)
            ready, _, _ = select.select([descriptor], [], [], remaining)
            if not ready:
                continue
            chunk = os.read(descriptor, 65536)
            if not chunk:
                break
            output += chunk
            if len(output) > limit:
                raise HelperError("os-error")
        code = termination.wait(child, max(deadline - time.monotonic(), 0.0), interruptible=interruptible)
        if code != 0:
            raise HelperError("os-error")
        return bytes(output)
    except OSError:
        raise HelperError("os-error") from None
    finally:
        if child.stdout is not None:
            child.stdout.close()
        termination.stop(child)


def _binds(tool: str, *, interruptible: bool = False) -> list[object]:
    """``hyprctl binds -j`` as a list; anything else is os-error."""
    try:
        text = _hyprctl(tool, "binds", "-j", limit=MAX_BINDS_OUTPUT, interruptible=interruptible).decode("utf-8")
        check_depth(text, 8)
        binds = json.loads(text)
    except (UnicodeDecodeError, ValueError, RecursionError):
        raise HelperError("os-error") from None
    if not isinstance(binds, list):
        raise HelperError("os-error")
    return binds


def _taken(binds: list[object], key: str, *, installed: bool = False, menu: list[object] = ()) -> bool:
    """Whether ``key`` clashes: reserved (K1), or a bind with its modmask and key name (any case).

    Binds with an empty key (Lua functions), a modmask that is not an int, or
    that are not objects never count. ``installed``: ``key`` is our installed
    one, so one bind described "Hearthwire" with that key is ours and skipped.
    Before an add our bind is never there with the new key: adding the
    installed key again is a no-op before this is asked.
    """
    mask, name = modmask(key), key.split("+")[-1].casefold()
    if (mask & MODMASK["SUPER"] and name in _DIGITS) or (mask, key.split("+")[-1]) in OMARCHY_LUA_RESERVED:
        return True
    return _clash(binds, mask, name, installed) or _clash(list(menu), mask, name, installed)


def _clash(binds: list[object], mask: int, name: str, installed: bool) -> bool:
    own = installed
    for bind in binds:
        if not isinstance(bind, dict):
            continue
        bound_mask, bound_key = bind.get("modmask"), bind.get("key")
        if type(bound_mask) is not int or not isinstance(bound_key, str) or not bound_key:
            continue
        if bound_mask == mask and bound_key.casefold() == name:
            if own and bind.get("description") == "Hearthwire":
                own = False
                continue
            return True
    return False


def _our_bind(binds: list[object], key: Optional[str]) -> bool:
    """Whether ``binds`` hold one described "Hearthwire" at ``key`` (its key name in any case); None: at any key."""
    wanted = None if key is None else (modmask(key), key.split("+")[-1].casefold())
    for bind in binds:
        if not isinstance(bind, dict) or bind.get("description") != "Hearthwire":
            continue
        mask, name = bind.get("modmask"), bind.get("key")
        if wanted is None or (type(mask) is int and isinstance(name, str) and (mask, name.casefold()) == wanted):
            return True
    return False


def _loaded(tool: str, key: str, old: Optional[str]) -> bool:
    """M1: Hyprland's binds show our bind at ``key`` and none at ``old`` (None: no old key, an add)."""
    binds = _binds(tool, interruptible=True)
    return _our_bind(binds, key) and (old is None or not _our_bind(binds, old))


def _error_lines(tool: str, *, interruptible: bool = False) -> collections.Counter[str]:
    text = _hyprctl(tool, "configerrors", interruptible=interruptible).decode("utf-8", errors="replace")
    return collections.Counter(line.strip() for line in text.splitlines() if line.strip())


def _autoreload(tool: str) -> bool:
    """Whether Hyprland reloads by itself when a config file it read changes (``misc:disable_autoreload``
    unset; stock Omarchy, R0 and F1). Older Hyprland replies ``int``, 0.56 ``bool``.

    Anything else (a failure, no such option, another shape) is False: we then reload ourselves. Taken
    for on while it is off, our change would never be loaded and the configerrors check would pass
    without testing it; taken for off while it is on costs one more reload, spaced by WRITE_GAP.
    """
    try:
        text = _hyprctl(tool, "getoption", AUTORELOAD_OPTION, "-j", interruptible=True).decode("utf-8")
        check_depth(text, 4)
        reply = json.loads(text)
    except (HelperError, UnicodeDecodeError, ValueError, RecursionError):
        return False
    if not isinstance(reply, dict) or reply.get("option") != AUTORELOAD_OPTION:
        return False
    value = reply.get("bool", reply.get("int"))
    if type(value) is bool:
        return not value
    if type(value) is int:
        return value == 0
    return False


class _Reloads:
    """Every config reload a change of ours causes (F1).

    A write of hyprland.lua or of our module makes Hyprland reload by itself;
    ``hyprctl reload`` is sent only when that is off. Two of these triggers
    (a write, or our reload) are never closer than WRITE_GAP: Hyprland 0.56.2
    can deadlock on two reloads in quick succession while a config error is
    shown. The wait is a plain sleep (at most WRITE_GAP): a stop signal is
    acted on at the next wait point, never between two writes that belong
    together.

    Auto-reload is read once, before the first write (review L1): Hyprland is idle then, and a stop
    signal during the read changes nothing.
    """

    def __init__(self, tool: Optional[str]):
        self.tool = tool
        self._auto = tool is not None and _autoreload(tool)
        self._last: Optional[float] = None

    def _space(self) -> None:
        if self._last is not None:
            left = self._last + WRITE_GAP - time.monotonic()
            if left > 0:
                time.sleep(left)

    def write(self, action, *arguments) -> None:
        """Run the write ``action(*arguments)`` WRITE_GAP after the last trigger."""
        self._space()
        try:
            action(*arguments)
        finally:
            self._last = time.monotonic()

    def reload(self, *, force: bool = False, undo: bool = False) -> None:
        """``hyprctl reload`` when auto-reload is off, or ``force``: a change Hyprland did not load by itself
        (M1). From then on auto-reload counts as off, so the undo reloads too. Its result is not used (it
        says ok even for a broken module, R0), but a missing hyprctl is. A stop signal ends it at once,
        except in an ``undo``: never interrupted and not cut by the run's deadline, but only
        UNDO_RELOAD_TIMEOUT long (L2, round 3)."""
        if self.tool is None:
            return
        if force:
            self._auto = False
        if self._auto:
            return
        if not undo:
            termination.check()  # N1: a stop goes to the undo now, not after one more gap.
        self._space()
        try:
            _hyprctl(self.tool, "reload", undo=undo, timeout=UNDO_RELOAD_TIMEOUT if undo else None,
                     interruptible=not undo)
        except HelperError as error:
            if error.code == "missing-tool":
                raise
        finally:
            self._last = time.monotonic()

    def settle(self) -> None:
        """After an undo: best effort reload."""
        try:
            self.reload(undo=True)
        except HelperError:
            pass


def _settled(tool: str, baseline: Optional[collections.Counter[str]], reloads: _Reloads, loaded) -> Optional[str]:
    """After a change: None once Hyprland has it, else the error code.

    Hyprland's own reload (or ours, auto-reload off), then configerrors ERROR_CHECK_DELAYS apart: a line not
    in ``baseline`` is config-error-restored (``baseline`` None, a remove: not looked at). Then ``loaded()``
    must say Hyprland's binds show the change (M1/S2); if not, one reload of ours, spaced, and the same
    looks again; still not shown is os-error. An unreadable configerrors or binds is os-error (HelperError),
    and so is the run's deadline passing (round 3): every wait and call here ends at it.
    Every wait and call here ends at once on a stop signal (Stopped); the caller undoes.
    """
    for attempt in range(2):
        reloads.reload(force=attempt > 0)
        for delay in ERROR_CHECK_DELAYS:
            # Review A L4: a stop signal ends the wait; the caller restores. Round 3: so does the deadline.
            termination.sleep(_DEADLINE.cap(delay))
            if baseline is not None and _error_lines(tool, interruptible=True) - baseline:
                return "config-error-restored"
        if loaded():
            return None
    return "os-error"


# --- the keybind item (A2) -------------------------------------------------------------------------------


class _Hypr:
    """The opened ``<config>/hypr`` folder with what it holds right now."""

    def __init__(self, folder: int, config: bytes, config_mode: int, module: Optional[bytes]):
        self.folder = folder
        self.config = config
        self.config_mode = config_mode
        self.module = module


def _open_hypr(environ: Optional[Mapping[str, str]], opened: list[int], *, need_config: bool) -> Optional[_Hypr]:
    folder = _open_folder(config_base(environ), (HYPR_DIR,), opened)
    if folder is None:
        if need_config:
            raise HelperError("not-omarchy")
        return None
    config = _read(folder, CONFIG_NAME, MAX_CONFIG_BYTES)
    if config is None:
        if need_config:
            raise HelperError("not-omarchy")
        config = b""
    config_mode = _mode_of(folder, CONFIG_NAME) if _exists(folder, CONFIG_NAME) else FILE_MODE
    return _Hypr(folder, config, config_mode, _read(folder, MODULE_NAME, MAX_MODULE_BYTES))


def _has_marker(config: bytes) -> bool:
    return any(marker in config for marker in MARKERS)


def _restore_config(hypr: _Hypr, written: bytes, reloads: _Reloads) -> None:
    """Put the user's bytes back: the whole old file while it still holds what we wrote, else only our block out."""
    current = _read(hypr.folder, CONFIG_NAME, MAX_CONFIG_BYTES)
    if current == written:
        reloads.write(_replace, hypr.folder, CONFIG_NAME, hypr.config, hypr.config_mode, written)
    elif current is not None and current.count(BLOCK) == 1:
        reloads.write(_replace, hypr.folder, CONFIG_NAME, current.replace(BLOCK, b"", 1), hypr.config_mode, current)


def _add_keybind(environ: Optional[Mapping[str, str]], folder: int, state: dict[str, object],
                 key: Optional[str]) -> None:
    if omarchy_path(environ) is None or hyprland_kind(environ) != "lua":
        raise HelperError("not-omarchy")
    with _descriptors() as opened:
        hypr = _open_hypr(environ, opened, need_config=True)
        assert hypr is not None
        installed = state["keybind"]
        adopt = False
        if hypr.module is not None:
            generated = _module_key(hypr.module) if hypr.config.count(BLOCK) == 1 else None
            if generated is not None and (not isinstance(installed, dict)
                                          or _sha256(hypr.module) != installed["sha256"]):
                # Review A2 F3: a kill between our writes and the state file left our exact module and
                # block unrecorded; they are ours byte for byte, so the state file is written for them.
                installed = {"key": generated, "sha256": _sha256(hypr.module)}
                _write_state(folder, {**state, "keybind": installed})
                state["keybind"] = installed
            if not isinstance(installed, dict) or _sha256(hypr.module) != installed["sha256"]:
                raise HelperError("unsafe-file")  # Not ours, or edited since: never replaced.
            if hypr.config.count(BLOCK) != 1:
                raise HelperError("unsafe-file")
        elif hypr.config.count(BLOCK) == 1 and not _has_marker(hypr.config.replace(BLOCK, b"", 1)):
            adopt = True  # Review A L3c: our block stayed, our module went; the module is made again.
        elif _has_marker(hypr.config):
            raise HelperError("unsafe-file")
        if key is None or not valid_key(key):
            raise HelperError("bad-key")
        current = installed["key"] if hypr.module is not None and isinstance(installed, dict) else None
        if current == key:
            return
        tool = _hyprctl_path()
        # K1: a clash refuses any key but the default one, which installs and is reported (keyConflict).
        if _taken(_binds(tool), key, menu=_menu_binds(environ)) and key != DEFAULT_KEY:
            raise HelperError("key-taken")
        baseline = _error_lines(tool)
        new_module = module_bytes(key)
        entry = {"key": key, "sha256": _sha256(new_module)}

        def commit() -> None:
            _write_state(folder, {**state, "keybind": entry})
            state["keybind"] = entry

        chosen: str = key
        previous: Optional[str] = None if current is None else str(current)

        def loaded() -> bool:
            return _loaded(tool, chosen, previous)

        if current is None:
            _install_keybind(hypr, tool, baseline, new_module, commit, loaded, adopt=adopt)
        else:
            _change_keybind(hypr, tool, baseline, new_module, commit, loaded)


def _checked(tool: str, baseline: collections.Counter[str], reloads: _Reloads, loaded, commit, undo) -> None:
    """After a change: configerrors and the binds (_settled), then ``commit`` (the state file). A new
    error line, a change Hyprland did not load, a failure or a stop signal runs ``undo`` (review A L3, L4)
    and replies config-error-restored, os-error or (Stopped) interrupted."""
    error = "os-error"
    try:
        found = _settled(tool, baseline, reloads, loaded)
        if found is None:
            commit()
            return
        error = found
    except HelperError:
        pass
    except termination.Stopped:
        undo()
        raise
    undo()
    raise HelperError(error)


def _install_keybind(hypr: _Hypr, tool: str, baseline: collections.Counter[str], new_module: bytes, commit, loaded,
                     *, adopt: bool) -> None:
    """Our module first, the block last (``adopt``: the block is there already); undone on any failure."""
    termination.check()  # Nothing is changed after a stop signal.
    reloads = _Reloads(tool)
    _DEADLINE.require(CHANGE_MINIMUM)  # Round 3: nor with too little time left to check the change.
    if not adopt:
        _backup(hypr.folder, CONFIG_NAME, hypr.config)
    reloads.write(_write_new, hypr.folder, MODULE_NAME, new_module)
    written = hypr.config if adopt else hypr.config + BLOCK
    if not adopt:
        try:
            reloads.write(_replace, hypr.folder, CONFIG_NAME, written, hypr.config_mode, hypr.config)
        except HelperError:
            reloads.write(_unlink, hypr.folder, MODULE_NAME)
            raise

    def undo() -> None:
        # Each step runs even when the one before it fails (review A L3b).
        if not adopt:
            try:
                _restore_config(hypr, written, reloads)
            except HelperError:
                pass
        try:
            if _read(hypr.folder, MODULE_NAME, MAX_MODULE_BYTES) == new_module:
                reloads.write(_unlink, hypr.folder, MODULE_NAME)
        except HelperError:
            pass
        reloads.settle()

    _checked(tool, baseline, reloads, loaded, commit, undo)


def _change_keybind(hypr: _Hypr, tool: str, baseline: collections.Counter[str], new_module: bytes, commit,
                    loaded) -> None:
    """Remove + add in one step: the block stays, our module is swapped; any failure swaps it back."""
    old_module = hypr.module
    assert old_module is not None
    termination.check()
    reloads = _Reloads(tool)
    _DEADLINE.require(CHANGE_MINIMUM)
    _backup(hypr.folder, MODULE_NAME, old_module)
    reloads.write(_replace, hypr.folder, MODULE_NAME, new_module, FILE_MODE, old_module)

    def undo() -> None:
        try:
            if _read(hypr.folder, MODULE_NAME, MAX_MODULE_BYTES) == new_module:
                reloads.write(_replace, hypr.folder, MODULE_NAME, old_module, FILE_MODE, new_module)
        except HelperError:
            pass
        reloads.settle()

    _checked(tool, baseline, reloads, loaded, commit, undo)


def _delete(folder: int, name: str) -> None:
    """Delete ``name`` (already gone is fine); any other failure is os-error, never swallowed."""
    try:
        os.unlink(name, dir_fd=folder)
    except FileNotFoundError:
        pass
    except OSError:
        raise HelperError("os-error") from None


def _remove_keybind(environ: Optional[Mapping[str, str]], folder: int, state: dict[str, object]) -> None:
    """Block out, module deleted, state cleared; then Hyprland's binds must no longer show our bind (M1)."""
    reloads: Optional[_Reloads] = None
    gone: Optional[str] = None
    with _descriptors() as opened:
        hypr = _open_hypr(environ, opened, need_config=False)
        if hypr is not None:
            blocks = hypr.config.count(BLOCK)
            if blocks > 1 or (blocks == 0 and _has_marker(hypr.config)):
                raise HelperError("unsafe-file")
            installed = state["keybind"]
            ours = (hypr.module is not None and isinstance(installed, dict)
                    and _sha256(hypr.module) == installed["sha256"])
            if hypr.module is not None and not ours and not hypr.module.startswith(MODULE_HEADER):
                raise HelperError("unsafe-file")  # Review A L2: the user's own hearthwire.lua stays.
            if blocks == 1 or hypr.module is not None:
                try:
                    tool: Optional[str] = _hyprctl_path()
                except HelperError:
                    tool = None
                termination.check()  # Nothing is changed after a stop signal.
                # Auto-reload read before the first write (L1). The block goes first (nothing requires the
                # module then), the module WRITE_GAP later (F1).
                reloads = _Reloads(tool)
                _DEADLINE.require(CHANGE_MINIMUM)
                # Our recorded key; for a module the user edited, any bind of ours.
                gone = str(installed["key"]) if ours and isinstance(installed, dict) else None
                if blocks == 1:
                    _backup(hypr.folder, CONFIG_NAME, hypr.config)
                    reloads.write(_replace, hypr.folder, CONFIG_NAME, hypr.config.replace(BLOCK, b"", 1),
                                  hypr.config_mode, hypr.config)
                if hypr.module is not None:
                    if not ours:
                        _backup(hypr.folder, MODULE_NAME, hypr.module)  # Our module the user edited: the edits are kept.
                    reloads.write(_delete, hypr.folder, MODULE_NAME)
    if state["keybind"] is not None:
        state["keybind"] = None
        _write_state(folder, state)
    if reloads is not None and reloads.tool is not None:
        # The files are gone and the state says so; a bind Hyprland still shows after one reload of ours is
        # os-error (the next reload of any kind drops it). Nothing is put back: that would undo the remove.
        tool = reloads.tool
        try:
            error = _settled(tool, None, reloads, lambda: not _our_bind(_binds(tool, interruptible=True), gone))
        except HelperError:
            error = None  # No Hyprland to ask (no session, hyprctl gone): Remove works without one, as before.
        if error is not None:
            raise HelperError("os-error")


def _keybind_status(environ: Optional[Mapping[str, str]], state: dict[str, object]) -> Optional[str]:
    """The installed key: the state file names it, our unedited module is there and the block is in once."""
    installed = state["keybind"]
    if not isinstance(installed, dict):
        return None
    try:
        with _descriptors() as opened:
            hypr = _open_hypr(environ, opened, need_config=False)
            if (hypr is None or hypr.module is None or _sha256(hypr.module) != installed["sha256"]
                    or hypr.config.count(BLOCK) != 1):
                return None
    except HelperError:
        return None
    return str(installed["key"])


# --- the autostart item (A3) ---------------------------------------------------------------------------


def _add_autostart(environ: Optional[Mapping[str, str]], folder: int, state: dict[str, object]) -> None:
    with _descriptors() as opened:
        autostart = _open_folder(config_base(environ), (AUTOSTART_DIR,), opened, create_last=True)
        if autostart is None:
            raise HelperError("os-error")
        current = _read(autostart, DESKTOP_NAME, MAX_MODULE_BYTES)
        installed = state["autostart"]
        # Review A L5: the file the state file names (an older Hearthwire's, unedited) is ours too.
        ours = current is not None and isinstance(installed, dict) and _sha256(current) == installed["sha256"]
        if current is not None and current != DESKTOP and not ours:
            raise HelperError("unsafe-file")
        if current is None:
            _create_exclusive(autostart, DESKTOP_NAME, DESKTOP)
        elif current != DESKTOP:
            _replace(autostart, DESKTOP_NAME, DESKTOP, FILE_MODE, current)
        entry = {"sha256": _sha256(DESKTOP)}
        if state["autostart"] != entry:
            state["autostart"] = entry
            _write_state(folder, state)


def _remove_autostart(environ: Optional[Mapping[str, str]], folder: int, state: dict[str, object]) -> None:
    with _descriptors() as opened:
        autostart = _open_folder(config_base(environ), (AUTOSTART_DIR,), opened)
        current = None if autostart is None else _read(autostart, DESKTOP_NAME, MAX_MODULE_BYTES)
        if current is not None:
            installed = state["autostart"]
            if not isinstance(installed, dict) or _sha256(current) != installed["sha256"]:
                raise HelperError("unsafe-file")
            assert autostart is not None
            try:
                os.unlink(DESKTOP_NAME, dir_fd=autostart)
                os.fsync(autostart)
            except FileNotFoundError:
                pass
            except OSError:
                raise HelperError("os-error") from None
        if state["autostart"] is not None:
            state["autostart"] = None
            _write_state(folder, state)


def _autostart_status(environ: Optional[Mapping[str, str]], state: dict[str, object]) -> bool:
    installed = state["autostart"]
    if not isinstance(installed, dict):
        return False
    try:
        with _descriptors() as opened:
            autostart = _open_folder(config_base(environ), (AUTOSTART_DIR,), opened)
            current = None if autostart is None else _read(autostart, DESKTOP_NAME, MAX_MODULE_BYTES)
    except HelperError:
        return False
    return current is not None and _sha256(current) == installed["sha256"]


# --- the bar item (A5b, R0c) ---------------------------------------------------------------------------
#
# Our Omarchy bar plugin, installed as a third-party plugin: the packaged files are copied into
# <config>/omarchy/plugins/hearthwire-usage/ (0700, files 0600, each replaced atomically), then
# Omarchy's own `omarchy plugin enable` places it once `omarchy-plugin-catalog` lists it. Remove runs
# `omarchy plugin disable` FIRST (it restores shell.json byte for byte, R0c) and only then deletes our
# folder: a folder deleted while enabled leaves an id in shell.json that disable no longer removes.
# shell.json is only ever read (status barOrphan), never written by us.


def _which(name: str) -> str:
    """An Omarchy tool from PATH only (never from below $OMARCHY_PATH); else missing-tool."""
    path = shutil.which(name)
    if not path or not os.path.isabs(path):
        raise HelperError("missing-tool")
    return path


def _omarchy_run(tool: str, argv: list[str], omarchy: str, limit: int = MAX_OUTPUT, *,
                 interruptible: bool = False, timeout: float = OMARCHY_TIMEOUT, undo: bool = False) -> bytes:
    """An Omarchy tool with ``child_environment()`` plus the resolved OMARCHY_PATH (its scripts die without it).

    At most what is left of the run's deadline (``undo``: its own ``timeout``, see _run). ``interruptible``
    (bar Add): a stop signal ends the wait at once.
    """
    return _run(tool, argv, limit, timeout, {**child_environment(), "OMARCHY_PATH": omarchy},
                interruptible=interruptible, undo=undo)


def _packaged() -> dict[str, bytes]:
    """The packaged plugin files: a real folder and regular files of root's (or ours), nobody else may
    write; the manifest's id must be ours. A missing folder or file is missing-tool."""
    try:
        directory = os.open(PACKAGED_BAR_DIR, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)
    except OSError:
        raise HelperError("missing-tool") from None
    try:
        files = {}
        for name in (None, *BAR_FILES):
            descriptor = directory if name is None else -1
            try:
                if name is not None:
                    descriptor = os.open(name, _READ_FLAGS, dir_fd=directory)
                info = os.fstat(descriptor)
                if (info.st_uid not in (0, os.getuid()) or info.st_mode & _FOREIGN_WRITE
                        or (name is not None and (not stat.S_ISREG(info.st_mode) or info.st_size > MAX_PLUGIN_FILE))):
                    raise HelperError("unsafe-file")
                if name is not None:
                    data = os.pread(descriptor, MAX_PLUGIN_FILE + 1, 0)
                    if len(data) != info.st_size:
                        raise HelperError("unsafe-file")
                    files[name] = data
            except FileNotFoundError:
                raise HelperError("missing-tool") from None
            except OSError:
                raise HelperError("unsafe-file") from None
            finally:
                if name is not None:
                    _close(descriptor)
    finally:
        _close(directory)
    try:
        manifest = json.loads(files["manifest.json"].decode("utf-8"))
    except (UnicodeDecodeError, ValueError, RecursionError):
        raise HelperError("os-error") from None
    if not isinstance(manifest, dict) or manifest.get("id") != PLUGIN_ID:
        raise HelperError("os-error")
    return files


def _plugins_folder(environ: Optional[Mapping[str, str]], opened: list[int]) -> Optional[int]:
    """Omarchy's ``<config>/omarchy/plugins``: never made by us; None when missing."""
    return _open_folder(config_base(environ), PLUGINS_DIRS, opened)


def _plugin_folder(plugins: int, opened: list[int], *, create: bool) -> Optional[int]:
    if create:
        try:
            os.mkdir(PLUGIN_DIR, DIR_MODE, dir_fd=plugins)
        except FileExistsError:
            pass
        except OSError:
            raise HelperError("os-error") from None
    try:
        child = open_child_dir(plugins, PLUGIN_DIR, create=False)
    except HelperError as error:
        raise _unsafe(error) from None
    if child is None:
        return None
    opened.append(child)
    _private_folder(child)
    return child


def _plugin_files(plugin: Optional[int]) -> dict[str, Optional[bytes]]:
    """Our plugin folder's files (None: missing); any other entry is unsafe-file (never ours to delete)."""
    if plugin is None:
        return {name: None for name in BAR_FILES}
    try:
        names = os.listdir(plugin)
    except OSError:
        raise HelperError("os-error") from None
    if any(name not in BAR_FILES and not _TEMPORARY.fullmatch(name) for name in names):
        raise HelperError("unsafe-file")
    return {name: _read(plugin, name, MAX_PLUGIN_FILE) for name in BAR_FILES}


def _check_ours(current: dict[str, Optional[bytes]], installed: object, packaged: Optional[dict[str, bytes]]) -> None:
    """Every file there is the packaged one or the one the state file names: else unsafe-file."""
    known = installed["files"] if isinstance(installed, dict) else {}
    for name, data in current.items():
        if data is None:
            continue
        if not ((packaged is not None and data == packaged[name]) or _sha256(data) == known.get(name)):
            raise HelperError("unsafe-file")


def _catalog_lists(tool: str, omarchy: str) -> bool:
    try:
        text = _omarchy_run(tool, [], omarchy, MAX_CATALOG_OUTPUT, interruptible=True).decode("utf-8")
        check_depth(text, 16)
        catalog = json.loads(text)
    except (HelperError, UnicodeDecodeError, ValueError, RecursionError):
        return False
    return isinstance(catalog, list) and any(isinstance(item, dict) and item.get("id") == PLUGIN_ID
                                             for item in catalog)


def _await_catalog(tools: dict[str, str], omarchy: str) -> None:
    """R0c: poll the catalog (BAR_WAIT); not listed yet: one rescanPlugins, then poll again. Else os-error.
    Every poll ends at the run's deadline (review A3 L2, round 3)."""
    for attempt in range(2):
        if attempt:
            try:
                _omarchy_run(tools[SHELL_TOOL], ["shell", "rescanPlugins"], omarchy, interruptible=True)
            except HelperError:
                pass
        deadline = _DEADLINE.until(BAR_WAIT)
        while True:
            if _catalog_lists(tools[CATALOG_TOOL], omarchy):
                return
            if time.monotonic() >= deadline:
                break
            termination.sleep(min(BAR_POLL, max(deadline - time.monotonic(), 0.0)))
    raise HelperError("os-error")


def _enable(tools: dict[str, str], omarchy: str) -> None:
    """``omarchy plugin enable``, again for up to BAR_WAIT while the shell has not picked the folder up yet."""
    deadline = _DEADLINE.until(BAR_WAIT)
    while True:
        try:
            _omarchy_run(tools[OMARCHY_TOOL], ["plugin", "enable", PLUGIN_ID], omarchy, interruptible=True)
            return
        except HelperError:
            if time.monotonic() >= deadline:
                raise HelperError("os-error") from None
        termination.sleep(min(BAR_POLL, max(deadline - time.monotonic(), 0.0)))


def _add_bar(environ: Optional[Mapping[str, str]], folder: int, state: dict[str, object]) -> None:
    omarchy = omarchy_path(environ)
    if omarchy is None:
        raise HelperError("not-omarchy")
    packaged = _packaged()
    tools = {name: _which(name) for name in (OMARCHY_TOOL, CATALOG_TOOL, SHELL_TOOL)}
    installed = state["bar"]
    with _descriptors() as opened:
        plugins = _plugins_folder(environ, opened)
        if plugins is None:
            raise HelperError("not-omarchy")
        plugin = _plugin_folder(plugins, opened, create=False)
        made = plugin is None
        current = _plugin_files(plugin)
        _check_ours(current, installed, packaged)
        termination.check()  # Nothing is changed after a stop signal.
        if plugin is None:
            plugin = _plugin_folder(plugins, opened, create=True)
            assert plugin is not None
        written: list[tuple[str, Optional[bytes]]] = []
        enabling = False

        def undo() -> None:
            # Disable first (R0c). Review A3 M1: when that fails after an enable was tried, the id may
            # be in shell.json; deleting our folder then would leave an orphan nobody can clean. So every
            # file stays: the next Add adopts the exact files, Remove disables first. The undo's disable
            # is never interrupted (a stop signal is what started it) and has its own short limit.
            if enabling:
                try:
                    _omarchy_run(tools[OMARCHY_TOOL], ["plugin", "disable", PLUGIN_ID], omarchy, timeout=UNDO_TIMEOUT,
                                 undo=True)
                except HelperError:
                    # Review A3 re-review: the files kept are recorded as a cleanup left to do, so they stay
                    # known as ours after a package upgrade (enabled: can't tell). Best effort.
                    on_disk = {name: packaged[name] if any(name == done for done, _ in written) else current[name]
                               for name in BAR_FILES}
                    try:
                        _write_state(folder, {**state, "bar": _pending_entry(on_disk, None)})
                    except HelperError:
                        pass
                    return
            for name, old in reversed(written):  # manifest.json first (it was written last).
                try:
                    if old is None:
                        os.unlink(name, dir_fd=plugin)
                    else:
                        _replace(plugin, name, old, FILE_MODE, packaged[name])
                except (OSError, HelperError):
                    pass
            if made:
                try:
                    os.rmdir(PLUGIN_DIR, dir_fd=plugins)
                except OSError:
                    pass

        entry = {"pluginId": PLUGIN_ID, "files": {name: _sha256(packaged[name]) for name in BAR_FILES}}
        try:
            for name in BAR_WRITE_ORDER:  # Review A3 L3: manifest.json last.
                if current[name] != packaged[name]:
                    _replace(plugin, name, packaged[name], FILE_MODE, current[name])
                    written.append((name, current[name]))
            # A cleanup left to do (pending) is no installed plugin: the whole catalog + enable path.
            if not isinstance(installed, dict) or installed.get("pending"):
                _await_catalog(tools, omarchy)
                enabling = True
                _enable(tools, omarchy)
            # Installed already: an update, the files replaced in place, no disable/enable (R0c).
            if state["bar"] != entry:
                _write_state(folder, {**state, "bar": entry})
                state["bar"] = entry
        except (HelperError, termination.Stopped):
            undo()
            raise


def _remove_bar_file(folder: int) -> None:
    """Our bar file (and a temporary a killed run left) in ``<state>/hearthwire/bar``; the folder if empty.

    A delete that fails is os-error, as for our module: the file holds usage numbers, and Remove must not
    say ok while they stay. The folder itself is best effort (a file that isn't ours keeps it)."""
    try:
        bar = open_child_dir(folder, BAR_STATE_DIR, create=False)
    except HelperError as error:
        raise _unsafe(error) from None
    if bar is None:
        return
    try:
        for name in os.listdir(bar):
            if name == BAR_STATE_FILE or _BAR_TEMPORARY.fullmatch(name):
                _delete(bar, name)
        os.fsync(bar)
    except OSError:
        raise HelperError("os-error") from None
    finally:
        _close(bar)
    try:
        os.rmdir(BAR_STATE_DIR, dir_fd=folder)
    except OSError:
        pass  # Not empty: a file that isn't ours stays.


def _remove_bar(environ: Optional[Mapping[str, str]], folder: int, state: dict[str, object]) -> None:
    installed = state["bar"]
    try:
        packaged: Optional[dict[str, bytes]] = _packaged()
    except HelperError:
        packaged = None  # The app was uninstalled: the state file's hashes still say what is ours.
    with _descriptors() as opened:
        plugins = _plugins_folder(environ, opened)
        plugin = None if plugins is None else _plugin_folder(plugins, opened, create=False)
        current = _plugin_files(plugin)
        _check_ours(current, installed, packaged)
        present = plugin is not None
        if present or isinstance(installed, dict) or _shell_lists(environ):
            omarchy = omarchy_path(environ)
            if omarchy is None:
                raise HelperError("not-omarchy")
            termination.check()
            # R0c: disable FIRST; a failure leaves every file where it is.
            _omarchy_run(_which(OMARCHY_TOOL), ["plugin", "disable", PLUGIN_ID], omarchy)
        # Review A3 L1 and its re-review: disabled means no longer installed, recorded before any delete
        # as a cleanup left to do with the hashes of what is on disk. If a delete fails, a later run
        # still knows those bytes as ours (also after a package upgrade): Add re-installs, Remove finishes.
        if plugin is not None:
            pending = _pending_entry(current, False)
            if state["bar"] != pending:
                _write_state(folder, {**state, "bar": pending})
                state["bar"] = pending
        if plugin is not None and plugins is not None:
            try:
                names = os.listdir(plugin)  # Only BAR_FILES and our temporaries (_plugin_files).
                for name in sorted(names, key=lambda entry: entry != "manifest.json"):  # L3: manifest first.
                    os.unlink(name, dir_fd=plugin)
                os.fsync(plugin)
                os.rmdir(PLUGIN_DIR, dir_fd=plugins)
                os.fsync(plugins)
            except OSError:
                raise HelperError("os-error") from None
        if state["bar"] is not None:
            _write_state(folder, {**state, "bar": None})
            state["bar"] = None
    _remove_bar_file(folder)


def _shell_lists(environ: Optional[Mapping[str, str]]) -> bool:
    """Whether Omarchy's shell.json (read only) names our plugin id: in a bar section or in plugins[]."""
    try:
        with _descriptors() as opened:
            omarchy_config = _open_folder(config_base(environ), (PLUGINS_DIRS[0],), opened)
            data = None if omarchy_config is None else _read(omarchy_config, SHELL_CONFIG, MAX_SHELL_CONFIG)
        if data is None:
            return False
        text = data.decode("utf-8")
        check_depth(text, 16)
        config = json.loads(text)
    except (HelperError, UnicodeDecodeError, ValueError, RecursionError):
        return False
    entries: list[object] = []
    if isinstance(config, dict):
        layout = config.get("bar", {}).get("layout") if isinstance(config.get("bar"), dict) else None
        if isinstance(layout, dict):
            for section in layout.values():
                entries += section if isinstance(section, list) else []
        entries += config.get("plugins") if isinstance(config.get("plugins"), list) else []
    return any(entry == PLUGIN_ID or (isinstance(entry, dict) and entry.get("id") == PLUGIN_ID)
               for entry in entries)


def _bar_status(environ: Optional[Mapping[str, str]], state: dict[str, object]) -> tuple[Optional[bool], bool, bool]:
    """(bar, barOutdated, barOrphan). bar: true when our files are there as the state file says, false
    when nothing of ours is there, null when it can't tell (edited, partial, unreadable)."""
    installed = state["bar"]
    try:
        with _descriptors() as opened:
            plugins = _plugins_folder(environ, opened)
            plugin = None if plugins is None else _plugin_folder(plugins, opened, create=False)
            current = _plugin_files(plugin)
    except HelperError:
        return None, False, False
    orphan = current["manifest.json"] is None and _shell_lists(environ)
    if not isinstance(installed, dict):
        return (False if all(data is None for data in current.values()) else None), False, orphan
    if installed.get("pending"):
        return None, False, orphan  # A cleanup left to do: Add re-installs, Remove finishes it.
    known = installed["files"]
    bar = all(data is not None and _sha256(data) == known[name] for name, data in current.items())
    try:
        packaged = _packaged()
        outdated = any(_sha256(packaged[name]) != known[name] for name in BAR_FILES)
    except HelperError:
        outdated = False
    return (True if bar else None), bar and outdated, orphan



# --- operations ----------------------------------------------------------------------------------------


def _key_conflict(key: Optional[str], environ: Optional[Mapping[str, str]] = None) -> Optional[bool]:
    """K1, after the bind is installed: whether another bind (or a reserved one) has our key.
    None with no key of ours, when hyprctl can't tell (no Hyprland session, a failure), or when the run's
    deadline has passed by the end of these calls (round 3: the status after a slow change keeps its shape,
    only this field says it can't tell)."""
    if key is None:
        return None
    try:
        binds = _binds(_hyprctl_path())
        menu = _menu_binds(environ)
    except HelperError:
        return None
    if _DEADLINE.ended():
        return None  # Round 3: cut short by the run's deadline (the menu may not have answered): can't tell.
    return _taken(binds, key, installed=True, menu=menu)


def status(environ: Optional[Mapping[str, str]] = None) -> dict[str, object]:
    omarchy = omarchy_path(environ)
    state = _read_state(environ)
    key = _keybind_status(environ, state)
    bar, outdated, orphan = _bar_status(environ, state)
    return {
        "ok": True,
        "omarchy": omarchy is not None,
        "hyprland": hyprland_kind(environ),
        "keybind": key is not None,
        "key": key,
        "keyConflict": _key_conflict(key, environ),
        "autostart": _autostart_status(environ, state),
        "bar": bar,
        "barOutdated": outdated,
        "barOrphan": orphan,
        "collectors": collectors(environ, omarchy),
    }


def change(operation: str, item: str, key: Optional[str] = None,
           environ: Optional[Mapping[str, str]] = None) -> dict[str, object]:
    """``add`` or ``remove`` one item under the setup lock; the status afterwards."""
    if operation not in ("add", "remove") or item not in ITEMS:
        raise ValueError("Unsupported setup operation.")
    with _descriptors() as opened:
        folder = _state_folder(environ, opened)
        with _locked(folder):
            _clear_temporaries(folder)
            state = parse_state(_read(folder, STATE_NAME, MAX_STATE_BYTES))
            for names in ((HYPR_DIR,), (AUTOSTART_DIR,), (*PLUGINS_DIRS, PLUGIN_DIR)):
                try:
                    leftover = _open_folder(config_base(environ), names, opened)
                except HelperError:
                    leftover = None  # Refused below, by the item that needs it.
                if leftover is not None:
                    _clear_temporaries(leftover)
            if item == "keybind":
                if operation == "add":
                    _add_keybind(environ, folder, state, key)
                else:
                    _remove_keybind(environ, folder, state)
            elif item == "bar":
                if operation == "add":
                    _add_bar(environ, folder, state)
                else:
                    _remove_bar(environ, folder, state)
            elif operation == "add":
                _add_autostart(environ, folder, state)
            else:
                _remove_autostart(environ, folder, state)
    return status(environ)


def _deadline_seconds(operation: str, item: Optional[str]) -> float:
    """The run's deadline (round 3); the post-change status shares it."""
    if operation == "status":
        return STATUS_DEADLINE
    if item == "bar":
        return ADD_BAR_DEADLINE if operation == "add" else REMOVE_BAR_DEADLINE
    return CHANGE_DEADLINE


def run(operation: str, *, item: Optional[str] = None, key: Optional[str] = None,
        environ: Optional[Mapping[str, str]] = None) -> dict[str, object]:
    """CLI entry. Replies hold fixed words, booleans and the canonical key only; never a path or file bytes."""
    try:
        with _within(_deadline_seconds(operation, item)):
            if operation == "status":
                return status(environ)
            return change(operation, item or "", key, environ)
    except HelperError as error:
        return {"ok": False, "error": error.code if error.code in ERRORS else "os-error"}
    except OSError:
        return {"ok": False, "error": "os-error"}


__all__ = ["BLOCK", "DEFAULT_KEY", "DESKTOP", "ERRORS", "ITEMS", "MODULE_TEMPLATE", "OPERATIONS", "collectors",
           "lua_key", "modmask", "module_bytes", "omarchy_path", "parse_key", "run", "status", "valid_key"]
