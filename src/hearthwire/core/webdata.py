"""Private folders for the Chat tab's opt-in saved sign-ins.

The plasmoid passes only an applet id, a profile generation and checked chat
site ids. The helper creates or deletes the generation folder
``web/applet-<N>-g<G>/`` inside the verified gocryptfs mount (store
``encrypted``, see ``vault.py``). The generation folder is only a container:
each chat site keeps its own profile in ``site-<id>/`` inside it, so no two
sites share cookies or storage. There is no unencrypted store: Qt
WebEngine keeps cookies and site storage in plaintext, so a saved sign-in may
only ever live inside the encrypted folder. Every directory is opened one
component at a time relative to its parent's descriptor with ``O_NOFOLLOW``,
so a symlink planted anywhere in our part of the tree is refused rather than
followed. Results are short error codes only: never paths, names or counts.
"""

from __future__ import annotations

import errno
import os
import re
import shutil
import stat
import time
from collections.abc import Iterator, Mapping
from contextlib import contextmanager
from pathlib import Path
from typing import Optional

# Only "encrypted"; --store stays so the CLI contract can grow later.
STORES = ("encrypted",)
APP_DIR = "hearthwire"
WEB_DIR = "web"
PRIVATE_MODE = 0o700

# The chat site id grammar (task 002 plan-v3-delta): exactly the built-in web
# sites (settingsbackup.WEB_SITE_IDS, ChatSites.js) or an added site's
# ``user-`` plus 8 lowercase hex digits. "ollama" is never a web site. The
# grammar is prefix-free, so ``site-<id>`` folders never collide.
BUILTIN_SITE_IDS = ("claude", "chatgpt", "grok", "gemini", "copilot", "mscopilot", "local")
_USER_SITE_ID = re.compile(r"user-[0-9a-f]{8}")
SITE_PREFIX = "site-"
# Most ids one command may name: the built-ins plus 200 added sites.
MAX_SITE_IDS = 207

_DIR_FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC


class HelperError(Exception):
    """A failure reported to the plasmoid as ``{"ok":false,"error":code}``."""

    def __init__(self, code: str):
        super().__init__(code)
        self.code = code


def profile_name(applet: int, generation: int) -> str:
    return f"applet-{applet}-g{generation}"


def valid_site_id(value: object) -> bool:
    """True only for a built-in site id or ``user-`` plus 8 lowercase hex digits."""
    if not isinstance(value, str):
        return False
    return value in BUILTIN_SITE_IDS or _USER_SITE_ID.fullmatch(value) is not None


def site_ids(text: str) -> tuple[str, ...]:
    """Parse a comma-separated id list: 1 to MAX_SITE_IDS valid ids, no duplicates.

    Nothing is trimmed or skipped; any other text raises ValueError.
    """
    ids = tuple(text.split(","))
    _check_site_ids(ids)
    return ids


def _check_site_ids(ids: tuple[str, ...]) -> None:
    if not 1 <= len(ids) <= MAX_SITE_IDS:
        raise ValueError("Expected 1 to 207 site ids.")
    if not all(valid_site_id(value) for value in ids):
        raise ValueError("Unsupported site id.")
    if len(set(ids)) != len(ids):
        raise ValueError("Duplicate site id.")


def site_folder(site: str) -> str:
    if not valid_site_id(site):
        raise ValueError("Unsupported site id.")
    return SITE_PREFIX + site


def _profile_pattern(applet: int) -> re.Pattern[str]:
    # Only names this helper creates: no leading zeros, nothing around them.
    return re.compile(rf"applet-{applet}-g(0|[1-9][0-9]*)")


def data_base(environ: Optional[Mapping[str, str]] = None) -> str:
    """``$XDG_DATA_HOME`` when it is absolute, else ``~/.local/share``."""
    values = os.environ if environ is None else environ
    configured = values.get("XDG_DATA_HOME") or ""
    if configured and os.path.isabs(configured):
        return configured
    return str(Path.home() / ".local" / "share")


def _close(descriptor: Optional[int]) -> None:
    if descriptor is not None and descriptor >= 0:
        try:
            os.close(descriptor)
        except OSError:
            pass


def _open_error(error: OSError) -> HelperError:
    if error.errno == errno.ELOOP:
        return HelperError("symlink")
    if error.errno == errno.ENOTDIR:
        return HelperError("not-directory")
    return HelperError("os-error")


def open_base(base: str, *, create: bool) -> Optional[int]:
    """Open the user's data base directory, or None when it does not exist.

    The base itself is the user's own choice (it may be a symlink, e.g. on
    image-based systems), so it is followed; it must still be ours.
    """
    try:
        if create:
            os.makedirs(base, PRIVATE_MODE, exist_ok=True)
        descriptor = os.open(base, os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
    except FileNotFoundError:
        if create:
            raise HelperError("os-error") from None
        return None
    except OSError as error:
        raise _open_error(error) from None
    try:
        info = os.fstat(descriptor)
    except OSError:
        _close(descriptor)
        raise HelperError("os-error") from None
    if info.st_uid != os.getuid():
        _close(descriptor)
        raise HelperError("not-owned")
    return descriptor


def open_child_dir(
    parent: int,
    name: str,
    *,
    create: bool,
    mode: int = PRIVATE_MODE,
) -> Optional[int]:
    """Open ``name`` below ``parent`` without following links.

    With ``create`` the directory is made (``mode``) when missing and an
    existing one is reset to ``mode``. Without it a missing directory gives
    None and nothing is changed. Symlinks, non-directories and directories
    owned by someone else are refused.
    """
    if create:
        try:
            os.mkdir(name, mode, dir_fd=parent)
        except FileExistsError:
            pass
        except OSError:
            raise HelperError("os-error") from None
    try:
        info = os.stat(name, dir_fd=parent, follow_symlinks=False)
    except FileNotFoundError:
        if create:
            raise HelperError("os-error") from None
        return None
    except OSError:
        raise HelperError("os-error") from None
    if stat.S_ISLNK(info.st_mode):
        raise HelperError("symlink")
    if not stat.S_ISDIR(info.st_mode):
        raise HelperError("not-directory")
    if info.st_uid != os.getuid():
        raise HelperError("not-owned")
    try:
        descriptor = os.open(name, _DIR_FLAGS, dir_fd=parent)
    except OSError as error:
        raise _open_error(error) from None
    try:
        opened = os.fstat(descriptor)
        if (opened.st_dev, opened.st_ino) != (info.st_dev, info.st_ino):
            # Swapped between the check and the open.
            raise HelperError("symlink")
        if opened.st_uid != os.getuid():
            raise HelperError("not-owned")
        if create and stat.S_IMODE(opened.st_mode) != mode:
            os.fchmod(descriptor, mode)
    except HelperError:
        _close(descriptor)
        raise
    except OSError:
        _close(descriptor)
        raise HelperError("os-error") from None
    return descriptor


@contextmanager
def _descriptors() -> Iterator[list[int]]:
    opened: list[int] = []
    try:
        yield opened
    finally:
        for descriptor in reversed(opened):
            _close(descriptor)


def _require_safe_rmtree() -> None:
    if not getattr(shutil.rmtree, "avoids_symlink_attacks", False):
        raise HelperError("os-error")


# How often remove_entry starts over when something vanished under it.
MAX_REMOVE_TRIES = 5


def _entry_info(parent: int, name: str) -> Optional[os.stat_result]:
    try:
        return os.stat(name, dir_fd=parent, follow_symlinks=False)
    except FileNotFoundError:
        return None
    except OSError:
        raise HelperError("os-error") from None


def remove_entry(parent: int, name: str) -> None:
    """Delete ``name`` below ``parent``; a symlink is unlinked, never followed.

    Returns only when the entry is gone. Before Python 3.13 ``rmtree`` stops with
    FileNotFoundError at the first file somebody else deleted, and leaves the
    rest: so look again and start over, at most MAX_REMOVE_TRIES times in all,
    then os-error. Every try checks anew what the entry is and whose.
    """
    _require_safe_rmtree()
    for _ in range(MAX_REMOVE_TRIES):
        info = _entry_info(parent, name)
        if info is None:
            return
        try:
            if stat.S_ISDIR(info.st_mode):
                if info.st_uid != os.getuid():
                    raise HelperError("not-owned")
                shutil.rmtree(name, dir_fd=parent)
            else:
                os.unlink(name, dir_fd=parent)
            return
        except FileNotFoundError:
            continue
        except OSError:
            raise HelperError("os-error") from None
    if _entry_info(parent, name) is not None:
        raise HelperError("os-error")


def _remove_profiles(web: int, applet: int, keep: Optional[int]) -> None:
    pattern = _profile_pattern(applet)
    try:
        names = os.listdir(web)
    except OSError:
        raise HelperError("os-error") from None
    for name in sorted(names):
        match = pattern.fullmatch(name)
        if match is None:
            continue
        if keep is not None and int(match.group(1)) == keep:
            continue
        remove_entry(web, name)


# --- store "encrypted": <verified gocryptfs mount>/web ---------------------------------


def _is_site_folder_name(name: str) -> bool:
    return name.startswith(SITE_PREFIX) and valid_site_id(name[len(SITE_PREFIX):])


def _list(directory: int) -> list[str]:
    try:
        return sorted(os.listdir(directory))
    except OSError:
        raise HelperError("os-error") from None


def _clear_after_rollback(container: int, names: list[str]) -> bool:
    """Empty the container when its root holds anything but site folders.

    Since every site has its own profile, nothing this version makes lives
    at the container root; anything there was written by an older version
    that opened the container as its one shared profile, i.e. after a
    downgrade. The site folders from before that downgrade then hold
    sign-ins the user may have changed or left there, so every one goes too:
    after a re-upgrade each site starts signed out (REV-M1). Site folders are
    deleted first, the root leftovers last, so a failed delete keeps the
    evidence and the next run tries again. True when it emptied the container.
    """
    if all(_is_site_folder_name(name) for name in names):
        return False
    for name in sorted(names, key=lambda entry: not _is_site_folder_name(entry)):
        remove_entry(container, name)
    return True


def _prepare_encrypted(
    applet: int,
    generation: int,
    sites: tuple[str, ...],
    environ: Optional[Mapping[str, str]],
) -> None:
    from . import vault

    with vault.verified_mount(environ) as root, _descriptors() as opened:
        parent = root
        for name in (WEB_DIR, profile_name(applet, generation)):
            parent = open_child_dir(parent, name, create=True)
            opened.append(parent)
        # Before any site folder is handed out: never an old one after a rollback.
        _clear_after_rollback(parent, _list(parent))
        for site in sites:
            opened.append(open_child_dir(parent, site_folder(site), create=True))


def _remove_encrypted(applet: int, keep: Optional[int], environ: Optional[Mapping[str, str]]) -> None:
    from . import vault

    _require_safe_rmtree()
    with vault.verified_mount(environ) as root, _descriptors() as opened:
        web = open_child_dir(root, WEB_DIR, create=False)
        if web is None:
            return
        opened.append(web)
        _remove_profiles(web, applet, keep)


@contextmanager
def _existing_container(
    applet: int,
    generation: int,
    environ: Optional[Mapping[str, str]],
) -> Iterator[Optional[int]]:
    """The generation folder inside the verified mount, or None when it does not exist."""
    from . import vault

    _require_safe_rmtree()
    with vault.verified_mount(environ) as root, _descriptors() as opened:
        parent: Optional[int] = root
        for name in (WEB_DIR, profile_name(applet, generation)):
            parent = open_child_dir(parent, name, create=False)
            if parent is None:
                break
            opened.append(parent)
        yield parent


def _is_real_directory(parent: int, name: str) -> bool:
    try:
        info = os.stat(name, dir_fd=parent, follow_symlinks=False)
    except FileNotFoundError:
        return False
    except OSError:
        raise HelperError("os-error") from None
    return stat.S_ISDIR(info.st_mode)


def _prune_encrypted(
    applet: int,
    generation: int,
    known: tuple[str, ...],
    environ: Optional[Mapping[str, str]],
) -> None:
    keep = {site_folder(site) for site in known}
    with _existing_container(applet, generation, environ) as container:
        if container is None:
            return
        names = _list(container)
        if _clear_after_rollback(container, names):
            return
        for name in names:
            # A known name that is a symlink or a file is never a site's
            # profile (prepare would refuse it), so it goes too.
            if name in keep and _is_real_directory(container, name):
                continue
            remove_entry(container, name)


# --- remove-site: refuse while a process still has a file open in the site folder (L2-r) ----

# Injectable for tests: a fake tree of <pid>/fd/<n> links and <pid>/maps files.
PROC_ROOT = "/proc"
# The kernel appends this to the link or maps path of a file that was unlinked.
_DELETED_SUFFIX = " (deleted)"


def _is_below(path: str, folder: str) -> bool:
    """``folder`` itself or anything below it; ``site-claude2`` is not below ``site-claude``."""
    return path == folder or path.startswith(folder + os.sep)


def _names_folder(path: str, folder: str) -> bool:
    if _is_below(path, folder):
        return True
    # An open file whose entry is gone (rmtree raced it, or Chromium replaced
    # it) reads "<path> (deleted)". Stripped once: a file whose own name ends
    # in " (deleted)" already matched above.
    return path.endswith(_DELETED_SUFFIX) and _is_below(path[: -len(_DELETED_SUFFIX)], folder)


# A process that exited mid-scan: skip it (or that one fd).
_VANISHED = (errno.ENOENT, errno.ESRCH)


def _process_owner(process: str) -> Optional[int]:
    """The process's uid from ``/proc/<pid>/status``, or None.

    Only when all four ``Uid:`` fields (real, effective, saved, fs) are the
    same uid. A process running as root through sudo or a setuid program
    (real uid ours, others 0) is not ours: root can read the vault anyway,
    so it is outside the threat model, and counting it while unreadable
    would block Clear <site> whenever a terminal has sudo open. None too when
    the process is gone or its status can't be read or parsed: it is skipped
    like another user's. Not the owner of the ``/proc/<pid>`` folder, which
    the kernel shows as root's for a non-dumpable process (review-3 L2).
    """
    try:
        with open(os.path.join(process, "status"), "rb") as status:
            for line in status:
                if line.startswith(b"Uid:"):
                    fields = line.split()[1:]
                    if len(fields) != 4 or not all(field.isdigit() for field in fields):
                        return None
                    return int(fields[0]) if len(set(fields)) == 1 else None
    except OSError:
        return None
    return None


def _device(path: str) -> Optional[int]:
    try:
        return os.stat(path).st_dev
    except OSError:
        return None


def _fd_paths(process: str, device: Optional[int]) -> Iterator[Optional[str]]:
    """The fd link targets; nothing for an fd folder or link that can't be read.

    Except a target too long for the kernel to give (a page, so 4095 bytes): site
    folders can be that deep. That is None, "may be anywhere", unless the open
    file is on another device than ``device``. ``maps`` has no such limit.
    """
    fd_dir = os.path.join(process, "fd")
    try:
        entries = os.listdir(fd_dir)
    except OSError:
        return
    for entry in entries:
        link = os.path.join(fd_dir, entry)
        try:
            yield os.readlink(link)
        except OSError as error:
            if error.errno == errno.ENAMETOOLONG and (device is None or _device(link) in (None, device)):
                yield None


def _mapped_paths(process: str) -> Iterator[str]:
    """The mapped file paths; nothing for a maps file that can't be read."""
    try:
        with open(os.path.join(process, "maps"), "rb") as maps:
            for line in maps:
                # address perms offset dev inode [path]; the path may hold spaces.
                fields = line.rstrip(b"\n").split(None, 5)
                if len(fields) == 6 and fields[5].startswith(b"/"):
                    yield os.fsdecode(fields[5])
    except OSError:
        return


def site_folder_in_use(folder: str, *, proc_root: Optional[str] = None, uid: Optional[int] = None) -> bool:
    """True when a process of ``uid`` (default: ours) has a file under ``folder`` open or mapped.

    ``folder`` must be the resolved path; the kernel's fd links and maps
    paths are resolved too. A process counts as ``uid``'s only when its
    real, effective, saved and fs uids all are ``uid``; any other process is
    skipped. So is a process whose fd folder, fd links or maps can't be read
    (vanished, non-dumpable, with file capabilities such as kwin_wayland's
    cap_sys_nice, or in a user namespace we can't inspect): on a normal
    Plasma desktop several always are, so counting them as busy would make
    every remove-site busy (review-4 H1). Such a hidden process is covered by
    the LevelDB lock probe (site_locks_held), which sees locks from any
    process. An open file whose path is too long to read counts when it is on
    the folder's device, or when that can't be told. When ``proc_root`` itself
    can't be listed nothing can be known, so that fails as os-error.
    """
    root = PROC_ROOT if proc_root is None else proc_root
    owner = os.getuid() if uid is None else uid
    try:
        pids = [name for name in os.listdir(root) if name.isdigit()]
    except OSError:
        raise HelperError("os-error") from None
    device = _device(folder)
    for pid in pids:
        process = os.path.join(root, pid)
        if _process_owner(process) != owner:
            continue
        for path in _fd_paths(process, device):
            if path is None or _names_folder(path, folder):
                return True
        for path in _mapped_paths(process):
            if _names_folder(path, folder):
                return True
    return False


# The LevelDB lock probe: Chromium's LevelDB (third_party/leveldatabase,
# env_chromium.cc) locks <db>/LOCK with base::File::Lock, which on POSIX is
# fcntl(F_SETLK) with F_WRLCK on the whole file, held while the database is
# open (from Chromium's sources as known to us; not re-read from this Qt
# WebEngine build). That lock is visible to any process, whatever /proc lets
# us read. An open file description lock (F_OFD_SETLK) conflicts with it
# too; a flock() lock is separate, so it is probed as well.
LOCK_NAME = "LOCK"
# Bounds of the walk; beyond them nothing is deleted (os-error). The site's page
# decides how much there is, so they are far above any real profile; the time
# is what ends the walk of a slow or endless folder. The front ends must wait
# longer than MAX_LOCK_SECONDS plus the delete (the app: 180 s; Plasma: no limit).
MAX_LOCK_DEPTH = 511
MAX_LOCK_ENTRIES = 2_000_000
MAX_LOCK_SECONDS = 30
# Injectable for tests.
_monotonic = time.monotonic
_LOCK_FLAGS = os.O_RDWR | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK | getattr(os, "O_NOCTTY", 0)


def _lock_is_held(directory: int, name: str) -> bool:
    """Probe one ``LOCK`` file without waiting; True when held or not probeable.

    Opened without creating it, never following a link; a non-regular file
    swapped in counts as held. Any open or lock failure other than "gone"
    counts as held as well (fail closed: busy deletes nothing and the widget
    tries again, while a wrong "free" would delete a store in use). The
    probe's own lock is released at once, and closing drops it in any case.
    """
    import fcntl

    try:
        descriptor = os.open(name, _LOCK_FLAGS, dir_fd=directory)
    except FileNotFoundError:
        return False
    except OSError:
        return True
    try:
        if not stat.S_ISREG(os.fstat(descriptor).st_mode):
            return True
        try:
            fcntl.lockf(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            # EAGAIN / EACCES: another process holds it; anything else: unknown.
            return True
        fcntl.lockf(descriptor, fcntl.LOCK_UN)
        try:
            fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            return True
        fcntl.flock(descriptor, fcntl.LOCK_UN)
        return False
    except OSError:
        return True
    finally:
        _close(descriptor)


def _identity(directory: int) -> tuple[int, int]:
    info = os.fstat(directory)
    return info.st_dev, info.st_ino


def _go_to(directory: int, name: str) -> None:
    """Make the descriptor ``directory`` the folder ``name`` below it (or ``..``); no link is followed."""
    target = os.open(name, _DIR_FLAGS, dir_fd=directory)
    try:
        os.dup2(target, directory, inheritable=False)
    finally:
        _close(target)


def site_locks_held(site: int) -> bool:
    """True when a ``LOCK`` entry below the open ``site`` folder is locked or odd.

    Every entry named ``LOCK`` is checked without following links. A regular
    file is probed (_lock_is_held). Anything else named ``LOCK`` counts as
    held: a FIFO, directory, socket or device, and a symlink too (never
    followed or probed). Chromium never makes one, and a symlinked LOCK
    would put LevelDB's lock on its target, out of our sight, so "held" is
    the safe answer; only one of our own processes can plant one in the
    0700 folder, and Clear chat data (``remove``, no probe) still deletes it.
    Walks with directory fds only (``O_NOFOLLOW``), at most MAX_LOCK_DEPTH
    levels, MAX_LOCK_ENTRIES entries and MAX_LOCK_SECONDS (beyond that:
    os-error). A folder that can't be read counts as held; one that vanished
    before it was opened is skipped.

    Entries are read one by one, with one open listing per level. Python
    can't open a name relative to a listing, so one more descriptor is the
    current folder. It goes back up through ``..``, which must be the folder
    it came from: else a folder was moved meanwhile, and that counts as held.
    """
    until = _monotonic() + MAX_LOCK_SECONDS
    seen = 0
    # One number for whatever folder is current: a DirEntry of unknown type
    # looks its name up in the descriptor number its listing was made from.
    directory = os.dup(site)
    # The listing and identity of the current folder and of those above it.
    levels: list[tuple[Iterator[os.DirEntry[str]], tuple[int, int]]] = []
    try:
        levels.append((os.scandir(directory), _identity(directory)))
        while True:
            entry = next(levels[-1][0], None)
            if entry is None:
                levels.pop()[0].close()
                if not levels:
                    return False
                _go_to(directory, "..")
                if _identity(directory) != levels[-1][1]:
                    return True
                continue
            seen += 1
            if seen > MAX_LOCK_ENTRIES or _monotonic() > until:
                raise HelperError("os-error")
            if entry.name == LOCK_NAME:
                if not entry.is_file(follow_symlinks=False) or _lock_is_held(directory, entry.name):
                    return True
            elif entry.is_dir(follow_symlinks=False):
                if len(levels) > MAX_LOCK_DEPTH:
                    raise HelperError("os-error")
                try:
                    _go_to(directory, entry.name)
                except FileNotFoundError:
                    continue
                levels.append((os.scandir(directory), _identity(directory)))
    except OSError:
        return True
    finally:
        for listing, _folder in levels:
            listing.close()
        _close(directory)


def _container_path(
    applet: int,
    generation: int,
    container: int,
    environ: Optional[Mapping[str, str]],
) -> str:
    """The resolved path of the open generation folder, checked against its fd."""
    from . import vault

    path = os.path.join(
        vault.context(environ, find_tools=False).mountpoint, WEB_DIR, profile_name(applet, generation),
    )
    try:
        by_path = os.stat(path)
        by_fd = os.fstat(container)
    except OSError:
        raise HelperError("os-error") from None
    if (by_path.st_dev, by_path.st_ino) != (by_fd.st_dev, by_fd.st_ino):
        raise HelperError("os-error")
    return os.path.realpath(path)


def _remove_site_encrypted(
    applet: int,
    generation: int,
    site: str,
    environ: Optional[Mapping[str, str]],
) -> None:
    name = site_folder(site)
    with _existing_container(applet, generation, environ) as container:
        if container is None:
            return
        if _is_real_directory(container, name):
            # The site's profile object can be gone while its storage still
            # has files open (heavy IndexedDB writes kept LevelDB files open
            # ~20 s, review L2-r). Deleting then would leave the old store
            # writing into "(deleted)" files, or into the re-created folder.
            # So: refuse with "busy" and delete nothing; the widget retries.
            # Remaining race: up to MAX_LOCK_SECONDS (the lock walk) lie between
            # the scan and the delete, and a process may still open a file in
            # between (the vault lock does not bind Chromium). The widget asks
            # only after the site's views and profile are destroyed, so nothing
            # should open new files.
            folder = os.path.join(_container_path(applet, generation, container, environ), name)
            if site_folder_in_use(folder):
                raise HelperError("busy")
            # Then, as close to the delete as possible, the LevelDB locks:
            # they show a store still open even in a process /proc hides.
            site_fd = open_child_dir(container, name, create=False)
            if site_fd is not None:
                try:
                    if site_locks_held(site_fd):
                        raise HelperError("busy")
                finally:
                    _close(site_fd)
        remove_entry(container, name)


def prepare(
    store: str,
    applet: int,
    generation: int,
    environ: Optional[Mapping[str, str]] = None,
    sites: tuple[str, ...] = (),
) -> None:
    """Create the private generation folder and a ``site-<id>`` folder per listed site."""
    if store != "encrypted":
        raise ValueError("Unsupported web data store.")
    sites = tuple(sites)
    if sites:
        _check_site_ids(sites)
    _prepare_encrypted(applet, generation, sites, environ)


def prune(
    store: str,
    applet: int,
    generation: int,
    known: tuple[str, ...],
    environ: Optional[Mapping[str, str]] = None,
) -> None:
    """Inside one generation folder, delete every entry but the ``known`` site folders.

    Other generations and other applets are never touched. A missing folder
    counts as success; the encrypted folder must still be unlocked and verified.
    """
    if store != "encrypted":
        raise ValueError("Unsupported web data store.")
    known = tuple(known)
    _check_site_ids(known)
    _prune_encrypted(applet, generation, known, environ)


def remove_site(
    store: str,
    applet: int,
    generation: int,
    site: str,
    environ: Optional[Mapping[str, str]] = None,
) -> None:
    """Delete one site's folder inside one generation folder; missing is success.

    Refused with ``busy`` (nothing deleted) while a process of this user has
    a file under that folder open or mapped (processes /proc won't show are
    skipped), or while a LevelDB ``LOCK`` entry below it is locked or not a
    regular file.
    """
    if store != "encrypted":
        raise ValueError("Unsupported web data store.")
    _remove_site_encrypted(applet, generation, site, environ)


def remove(
    store: str,
    applet: int,
    keep: Optional[int] = None,
    environ: Optional[Mapping[str, str]] = None,
) -> None:
    """Delete one applet's profile folders except generation ``keep``.

    A missing tree counts as success; the folder must still be unlocked and
    verified.
    """
    if store != "encrypted":
        raise ValueError("Unsupported web data store.")
    _remove_encrypted(applet, keep, environ)


OPERATIONS = ("prepare", "prune", "remove-site", "remove")


def run(
    operation: str,
    store: str,
    applet: int,
    generation: Optional[int] = None,
    keep: Optional[int] = None,
    environ: Optional[Mapping[str, str]] = None,
    sites: Optional[tuple[str, ...]] = None,
    known: Optional[tuple[str, ...]] = None,
    site: Optional[str] = None,
) -> dict[str, object]:
    """CLI entry: a reply object that never contains a path or name.

    Task 011, checked here too (not only in cli.py): ``applet`` must be the
    current front end's, else ``applet-not-found`` before anything is touched.
    """
    from .frontend import check_applet  # Imported here: frontend builds on this module.

    try:
        check_applet(applet, environ)
        if operation == "remove":
            remove(store, applet, keep, environ)
        elif operation not in OPERATIONS:
            raise ValueError("Unsupported web data operation.")
        elif generation is None:
            raise ValueError(f"{operation} needs a generation.")
        elif operation == "prepare":
            prepare(store, applet, generation, environ, sites or ())
        elif operation == "prune":
            if known is None:
                raise ValueError("prune needs the known site ids.")
            prune(store, applet, generation, known, environ)
        else:
            if site is None:
                raise ValueError("remove-site needs a site id.")
            remove_site(store, applet, generation, site, environ)
    except HelperError as error:
        return {"ok": False, "error": error.code}
    except OSError:
        return {"ok": False, "error": "os-error"}
    return {"ok": True}
