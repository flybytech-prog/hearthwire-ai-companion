"""The Chat tab's "http is not secure" confirmations, kept private by the helper (task 017 H2c).

Before an ``http://`` page opens in the browser, the widget warns once per
site. The sites the user confirmed are a piece of browsing history, so they
no longer live in Plasma's rc file (``chatHttpWarnedSites``, readable by
every local user when the home folder is) but here, below ``$XDG_DATA_HOME``
(when absolute, else ``~/.local/share``)::

    hearthwire/                  0700
        chat-http-warned/        0700
            sites.json           0600, {"format":"hearthwire-http-warned","version":1,"origins":[...]}
            sites.lock           0600, empty; only its flock matters

An origin is exactly what ChatSites.js ``httpWarnOrigin`` makes and
``cleanWarnedSites`` keeps: ``http://`` plus a lowercase DNS name or IPv4
(``[a-z0-9.-]``, not starting with a dot, no ``..``) or ``[::1]``, then
``:`` and the port 1..65535 without a leading zero, nothing else, at most
300 characters. ``add`` refuses anything else (``bad-origin``); a stored
entry that isn't one is skipped. The list holds no repeats and at most
``MAX_ORIGINS``, the newest; an origin already there keeps its place.

``import --applet N`` (Plasma mode only) is the one-time move out of widget
N's rc entry: the helper reads it itself (core/appletconfig.py), so the
origins never pass through argv; the widget clears its key after an ``ok``.

Every folder is opened through ``webdata.open_base`` / ``open_child_dir`` (no
symlinks, owner checked), the file is replaced atomically under the lock
(``O_EXCL|O_NOFOLLOW`` temporary, fsync, rename, fsync of the folder), and a
group or other bit on the folder or the file is taken away. The origins are
printed on stdout in the reply only: never in an error, on stderr or in a
log.
"""

from __future__ import annotations

import errno
import fcntl
import json
import os
import re
import stat
import time
from collections.abc import Iterable, Iterator, Mapping
from contextlib import contextmanager
from typing import Callable, Optional

from .appletconfig import UNREADABLE, applied_settings
from .frontend import check_applet, is_app
from .jsondepth import check_depth
from .webdata import APP_DIR, PRIVATE_MODE, HelperError, _close, _descriptors, data_base, open_base, \
    open_child_dir, remove_entry

OPERATIONS = ("list", "add", "import", "clear")
STORE_DIR = "chat-http-warned"
STORE_FILE = "sites.json"
LOCK_FILE = "sites.lock"
FORMAT = "hearthwire-http-warned"
VERSION = 1
FILE_MODE = 0o600
# ChatSites.js MAX_WARNED_SITES and the item length cleanWarnedSites accepts.
MAX_ORIGINS = 200
MAX_ORIGIN_CHARS = 300
# 200 origins of 300 characters, quoted and comma-joined, plus the frame.
MAX_FILE_BYTES = 64 * 1024
# document > origins.
MAX_JSON_DEPTH = 3
LOCK_WAIT_SECONDS = 2.0
# The rc key the widget kept them in before (main.xml, a StringList).
RC_KEY = "chatHttpWarnedSites"

# Codes the widget knows for --chat-http-warned; anything else is os-error.
ERRORS = frozenset({
    "bad-origin", "symlink", "not-directory", "not-owned", "busy", "legacy-data", "applet-not-found",
    "settings-unreadable", "os-error",
})

_ORIGIN = re.compile(r"http://(\[::1\]|[a-z0-9.\-]+):([1-9][0-9]{0,4})", re.ASCII)
_TEMPORARY_NAME = re.compile(re.escape(STORE_FILE) + r"\.[0-9a-f]{16}\.tmp")
_POLL_INTERVAL = 0.05
_WOULD_BLOCK = {errno.EAGAIN, errno.EWOULDBLOCK, errno.EACCES}
_READ_FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC | os.O_NOCTTY
_CREATE_FLAGS = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC


def valid_origin(value: object) -> bool:
    """True only for a canonical ``http://host:port`` as ChatSites.js httpWarnOrigin writes it."""
    if not isinstance(value, str) or len(value) > MAX_ORIGIN_CHARS:
        return False
    match = _ORIGIN.fullmatch(value)
    if match is None:
        return False
    host = match.group(1)
    if host.startswith(".") or ".." in host:
        return False
    return int(match.group(2)) <= 65535


def cleaned(items: Iterable[object]) -> list[str]:
    """ChatSites.js cleanWarnedSites: valid origins only, the first of repeats, the newest MAX_ORIGINS."""
    result: list[str] = []
    seen: set[str] = set()
    for item in items:
        if valid_origin(item) and item not in seen:
            seen.add(item)  # type: ignore[arg-type]
            result.append(item)  # type: ignore[arg-type]
    return result[-MAX_ORIGINS:]


def encode(origins: list[str]) -> bytes:
    document = {"format": FORMAT, "version": VERSION, "origins": origins}
    return json.dumps(document, ensure_ascii=True, separators=(",", ":")).encode("ascii")


def _no_duplicates(items: list[tuple[str, object]]) -> dict[str, object]:
    result: dict[str, object] = {}
    for key, value in items:
        if key in result:
            raise ValueError("duplicate key")
        result[key] = value
    return result


def _no_constant(name: str) -> object:
    raise ValueError("non-finite number")


def decode(data: bytes) -> list[str]:
    """The stored origins, cleaned; a corrupt, oversized or wrong-format file is empty."""
    if len(data) > MAX_FILE_BYTES:
        return []
    try:
        text = data.decode("utf-8")
        check_depth(text, MAX_JSON_DEPTH)
        document = json.loads(text, object_pairs_hook=_no_duplicates, parse_constant=_no_constant)
    except (UnicodeDecodeError, ValueError, RecursionError):
        return []
    if not isinstance(document, dict) or set(document) != {"format", "version", "origins"}:
        return []
    if document["format"] != FORMAT or type(document["version"]) is not int or document["version"] != VERSION:
        return []
    if not isinstance(document["origins"], list):
        return []
    return cleaned(document["origins"])


# --- the folder ---------------------------------------------------------------------------------------


def _tighten(descriptor: int, allowed: int) -> os.stat_result:
    """fstat of ``descriptor`` (ours, else not-owned), with any permission bit beyond ``allowed`` taken away."""
    info = os.fstat(descriptor)
    if info.st_uid != os.getuid():
        raise HelperError("not-owned")
    if stat.S_IMODE(info.st_mode) & ~allowed:
        os.fchmod(descriptor, stat.S_IMODE(info.st_mode) & allowed)
    return info


def _store_directory(environ: Optional[Mapping[str, str]], opened: list[int], *, create: bool) -> Optional[int]:
    """``<data>/hearthwire/chat-http-warned``, 0700; None when a part is missing and not ``create``.

    Never created while the previous version's data waits for the installer.
    """
    if create:
        from .legacy import refuse_legacy_data  # Imported here: legacy itself builds on webdata.

        refuse_legacy_data(environ)
    parent = open_base(data_base(environ), create=create)
    if parent is None:
        return None
    opened.append(parent)
    for name in (APP_DIR, STORE_DIR):
        parent = open_child_dir(parent, name, create=create)
        if parent is None:
            return None
        opened.append(parent)
    try:
        _tighten(parent, PRIVATE_MODE)
    except OSError:
        raise HelperError("os-error") from None
    return parent


def _file_error(error: OSError) -> HelperError:
    return HelperError("symlink" if error.errno == errno.ELOOP else "os-error")


@contextmanager
def _locked(
    directory: int,
    *,
    monotonic: Callable[[], float],
    sleep: Callable[[float], None],
) -> Iterator[None]:
    """Hold ``sites.lock`` (created 0600 when missing); ``busy`` after two seconds."""
    try:
        descriptor = os.open(LOCK_FILE, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NOCTTY,
                             FILE_MODE, dir_fd=directory)
    except OSError as error:
        raise _file_error(error) from None
    try:
        if not stat.S_ISREG(_tighten(descriptor, FILE_MODE).st_mode):
            raise HelperError("os-error")
        deadline = monotonic() + LOCK_WAIT_SECONDS
        while True:
            try:
                fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except OSError as error:
                if error.errno not in _WOULD_BLOCK:
                    raise HelperError("os-error") from None
            if monotonic() >= deadline:
                raise HelperError("busy")
            sleep(_POLL_INTERVAL)
        yield
    except OSError:
        raise HelperError("os-error") from None
    finally:
        _close(descriptor)  # Closing releases the flock.


def _read_file(directory: int) -> Optional[bytes]:
    """The file's bytes, None when missing; an oversized file reads as empty."""
    try:
        descriptor = os.open(STORE_FILE, _READ_FLAGS, dir_fd=directory)
    except FileNotFoundError:
        return None
    except OSError as error:
        raise _file_error(error) from None
    try:
        info = _tighten(descriptor, FILE_MODE)
        if not stat.S_ISREG(info.st_mode):
            raise HelperError("os-error")
        if info.st_size > MAX_FILE_BYTES:
            return b""
        data = b""
        while len(data) <= MAX_FILE_BYTES:
            chunk = os.pread(descriptor, MAX_FILE_BYTES + 1 - len(data), len(data))
            if not chunk:
                break
            data += chunk
        return b"" if len(data) > MAX_FILE_BYTES else data
    except OSError:
        raise HelperError("os-error") from None
    finally:
        _close(descriptor)


def _unlink(directory: int, name: str) -> None:
    try:
        os.unlink(name, dir_fd=directory)
    except OSError:
        pass


def _clear_stale_temporaries(directory: int) -> None:
    """Delete temporaries a crashed writer left; called under the lock."""
    try:
        names = os.listdir(directory)
    except OSError:
        return
    for name in names:
        if _TEMPORARY_NAME.fullmatch(name):
            _unlink(directory, name)


def _write_file(directory: int, data: bytes) -> None:
    """Replace the file atomically: O_EXCL temporary (0600), fsync, rename, fsync of the folder."""
    temporary = f"{STORE_FILE}.{os.urandom(8).hex()}.tmp"
    try:
        descriptor = os.open(temporary, _CREATE_FLAGS, FILE_MODE, dir_fd=directory)
    except OSError as error:
        raise _file_error(error) from None
    try:
        os.fchmod(descriptor, FILE_MODE)
        view = memoryview(data)
        while view:
            view = view[os.write(descriptor, view):]
        os.fsync(descriptor)
        os.replace(temporary, STORE_FILE, src_dir_fd=directory, dst_dir_fd=directory)
        os.fsync(directory)
    except OSError:
        _unlink(directory, temporary)
        raise HelperError("os-error") from None
    finally:
        _close(descriptor)


# --- operations ---------------------------------------------------------------------------------------


def _reply(origins: list[str]) -> dict[str, object]:
    return {"ok": True, "origins": origins}


def read(environ: Optional[Mapping[str, str]] = None) -> dict[str, object]:
    """The stored origins; creates nothing."""
    with _descriptors() as opened:
        directory = _store_directory(environ, opened, create=False)
        data = None if directory is None else _read_file(directory)
    return _reply(decode(data or b""))


def merge(
    first: Iterable[object],
    environ: Optional[Mapping[str, str]] = None,
    *,
    last: Iterable[object] = (),
    monotonic: Callable[[], float] = time.monotonic,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, object]:
    """Store ``cleaned(first + stored + last)`` under the lock and reply with it.

    ``add`` passes its origin as ``last`` (newest); ``import`` passes the rc
    list as ``first`` (older than anything stored here), so running it twice
    changes nothing. Nothing is written when the bytes would not change.
    """
    first, last = list(first), list(last)
    with _descriptors() as opened:
        directory = _store_directory(environ, opened, create=True)
        if directory is None:
            raise HelperError("os-error")
        with _locked(directory, monotonic=monotonic, sleep=sleep):
            _clear_stale_temporaries(directory)
            data = _read_file(directory)
            origins = cleaned([*first, *decode(data or b""), *last])
            encoded = encode(origins)
            if encoded != data:
                _write_file(directory, encoded)
    return _reply(origins)


def add(origin: object, environ: Optional[Mapping[str, str]] = None, **kwargs) -> dict[str, object]:
    """Store one confirmed origin (an origin already there keeps its place); ``bad-origin`` otherwise."""
    if not valid_origin(origin):
        raise HelperError("bad-origin")
    return merge((), environ, last=(origin,), **kwargs)


def import_applet(applet: int, environ: Optional[Mapping[str, str]] = None, **kwargs) -> dict[str, object]:
    """Merge widget ``applet``'s rc list (read by the helper itself) in front of the stored origins.

    Plasma mode only. An rc value KConfig would not hand over as a list is
    ``settings-unreadable`` (nothing is stored), so the widget keeps its key;
    odd entries inside a good list are skipped, as cleanWarnedSites skips them.
    """
    from .settingsbackup import config_base  # Imported here: settingsbackup is the larger module.

    if is_app(environ):
        raise HelperError("applet-not-found")
    value = applied_settings(applet, (RC_KEY,), config_base(environ))[RC_KEY]
    if value is UNREADABLE:
        raise HelperError("settings-unreadable")
    return merge(value, environ, **kwargs)  # type: ignore[arg-type]


def clear(
    environ: Optional[Mapping[str, str]] = None,
    *,
    monotonic: Callable[[], float] = time.monotonic,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, object]:
    """Delete the folder and everything in it, under the lock; nothing there is success."""
    with _descriptors() as opened:
        parent = open_base(data_base(environ), create=False)
        if parent is None:
            return _reply([])
        opened.append(parent)
        app = open_child_dir(parent, APP_DIR, create=False)
        if app is None:
            return _reply([])
        opened.append(app)
        directory = open_child_dir(app, STORE_DIR, create=False)
        if directory is None:
            return _reply([])
        opened.append(directory)
        with _locked(directory, monotonic=monotonic, sleep=sleep):
            # A writer that was waiting finds its folder gone and fails.
            remove_entry(app, STORE_DIR)
    return _reply([])


def run(
    operation: str,
    *,
    origin: Optional[str] = None,
    applet: Optional[int] = None,
    environ: Optional[Mapping[str, str]] = None,
) -> dict[str, object]:
    """CLI entry: ``{"ok":true,"origins":[...]}`` or a code; never a path."""
    try:
        if operation == "list":
            return read(environ)
        if operation == "add":
            return add(origin, environ)
        if operation == "import":
            if applet is None:
                raise ValueError("import needs an applet id.")
            check_applet(applet, environ)
            return import_applet(applet, environ)
        if operation == "clear":
            return clear(environ)
        raise ValueError("Unsupported http-warned operation.")
    except HelperError as error:
        return {"ok": False, "error": error.code if error.code in ERRORS else "os-error"}
    except OSError:
        return {"ok": False, "error": "os-error"}


__all__ = ["FORMAT", "MAX_ORIGINS", "OPERATIONS", "VERSION", "cleaned", "run", "valid_origin"]
