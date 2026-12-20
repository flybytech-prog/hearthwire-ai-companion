"""Omarchy's Agents panel records and the Omarchy bar file, written after a usage run (task 015 A1, A5a).

The hearthwire-hyprland app adds two variables to the environment of its
usage run (``--json --providers=<ids>``), never to the command string:

    HEARTHWIRE_AGENTS_PANEL=<list>   ``none`` or catalog ids, comma-joined, each once
    HEARTHWIRE_OMARCHY_BAR=1

``publish`` honours them only in app mode and only with a value that matches
exactly; cli.main calls it after it printed the snapshot, so stdout, stderr
and the exit status are the same with or without them. Every failure is
swallowed and nothing is printed. No second fetch: the records and the bar
file are made from the snapshot dict cli.py already holds (only tracked and
installed providers are in it).

Records: ``<state>/omarchy/agents/usage/hearthwire-<id>.json`` (``<state>`` =
``$XDG_STATE_HOME`` when absolute, else ``~/.local/state``; each folder below
``$HOME`` or ``$XDG_STATE_HOME`` opened without following links, ours and not
writable by group or others; Omarchy makes the last one, we never do). One
record per listed provider in the snapshot; every other ``hearthwire-<id>.json``
is deleted (``none``: all of ours). Omarchy's own ``<agent>.json`` are never
touched. A record is built field by field from a fixed list (R0b results):
never ``error_message``, an account, a token, a raw response or an amount.

Bar file: ``<state>/hearthwire/bar/usage.json`` (folders 0700, made when
missing), read by our Omarchy bar plugin: the highest used percent over every
provider in the snapshot, a class for its band and a tooltip line per provider.

Every string in a record or the bar file is checked against a plain charset
(no ``<``, ``>``, ``&``, quotes or backslash: the Omarchy shell's text may
render markup, ledger row 29). Files are 0600, written to an O_EXCL temporary
that is renamed over the old one.

``--agents-panel clear [--keep-providers=<list>]`` deletes our records (and
temporaries a killed run left), keeping the listed ones.
"""

from __future__ import annotations

import json
import math
import os
import re
import sys
from collections.abc import Iterable, Mapping
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Optional

from . import frontend
from .catalog import CATALOG_BY_ID, PROVIDER_IDS
from .omarchysetup import BAR_STATE_DIR, BAR_STATE_FILE, STATE_DIR, _open_folder, _unlink, _write_new, state_base
from .webdata import HelperError, _descriptors, open_base, open_child_dir

OPERATIONS = ("clear",)
AGENTS_VARIABLE = "HEARTHWIRE_AGENTS_PANEL"
BAR_VARIABLE = "HEARTHWIRE_OMARCHY_BAR"
NONE = "none"

_ID = "|".join(re.escape(provider) for provider in PROVIDER_IDS)
_LIST = re.compile(rf"(?:{_ID})(?:,(?:{_ID}))*")

RECORDS_DIRS = ("omarchy", "agents", "usage")
RECORD_PREFIX = "hearthwire-"
_RECORD_TEMPORARY = re.compile(r"\.hearthwire-[a-z]+\.json\.[0-9a-f]{16}\.tmp")
MAX_RECORD_BYTES = 16 * 1024
MAX_LIMITS = 16
MAX_TEXT = 64
RECORD_SCHEMA = 1
# R0b: the panel's own records are made the same way; it shows this when a provider needs a sign-in.
AUTH_HELP = "Sign in with the provider CLI, then Hearthwire shows its limits here."
# Task 030 item 7: Omarchy marks a record "not current" only when authHelpText is non-empty, and uses
# that text as the mark's hover text (Panel.qml usageNote), so a stale reading carries its own.
STALE_HELP = "These numbers may be out of date: Hearthwire hasn't refreshed them recently."
# A reading older than this when its record is written is stale. A record is written right after the
# usage run, so a good reading is normally seconds old; by design it can be up to Claude's 15-minute
# read pace (providers/claude.py READ_INTERVAL), plus a 5-minute margin for a slow run.
STALE_AFTER = timedelta(minutes=20)

BAR_DIRS = (STATE_DIR, BAR_STATE_DIR)  # The same names --omarchy-setup remove --bar deletes.
BAR_NAME = BAR_STATE_FILE
_BAR_TEMPORARY = re.compile(r"\.usage\.json\.[0-9a-f]{16}\.tmp")
BAR_FORMAT = "hearthwire-bar"
BAR_VERSION = 1
MAX_BAR_BYTES = 4 * 1024
MAX_BAR_LIMITS = 8
BAR_EMPTY = "Hearthwire: no usage yet"
# model.threshold_color's bands, on the whole percent the bar shows.
CRITICAL, WARN = 85, 60

# Plan "Bar file": the only characters a string may hold. Records: no newline either.
BAR_CHARSET = re.compile(r"[A-Za-z0-9 %:.,()/+\n-]*")
RECORD_CHARSET = re.compile(r"[A-Za-z0-9 %:.,()/+-]*")
_PRIVATE = 0o077


def parse_list(value: object) -> Optional[tuple[str, ...]]:
    """The ids of ``none`` or ``ID(,ID)*`` (catalog ids, each once); None for anything else."""
    if not isinstance(value, str):
        return None
    if value == NONE:
        return ()
    if _LIST.fullmatch(value) is None:
        return None
    ids = tuple(value.split(","))
    return ids if len(set(ids)) == len(ids) else None


def _now() -> datetime:
    return datetime.now(timezone.utc)


def _iso_z(value: datetime) -> str:
    return value.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _moment(value: object) -> Optional[datetime]:
    """A snapshot time (ISO with offset) as an aware datetime from 1970 on; None otherwise."""
    if not isinstance(value, str) or len(value) > MAX_TEXT:
        return None
    try:
        moment = datetime.fromisoformat(value)
        if moment.tzinfo is None or moment.utcoffset() is None:
            return None
        moment = moment.astimezone(timezone.utc)
        if not 1970 <= moment.year <= 9999:
            return None
        moment.timestamp()
    except (ValueError, OverflowError):  # Review A2 F1: 9999-12-31T23:00-05:00 overflows on the way to UTC.
        return None
    return moment


def _plain(value: object, charset: re.Pattern[str], fallback: str) -> str:
    """``value`` when it is a non-empty string of at most MAX_TEXT characters of ``charset``, else ``fallback``."""
    if isinstance(value, str) and value and len(value) <= MAX_TEXT and charset.fullmatch(value):
        return value
    return fallback


# Plan names the providers send (claude subscriptionType + "20x"; codex free/go/plus/pro/prolite/team/
# business/enterprise/edu; copilot individual_pro etc.; cursor and devin planName; grok SuperGrok),
# lower case, a trailing "5x"/"20x" removed. Anything else is "Other" (task 017 S6).
_TIERS = {
    "free": "Free", "hobby": "Free", "go": "Go", "plus": "Plus", "pro": "Pro", "prolite": "Pro",
    "pro+": "Pro", "individual": "Individual", "individual pro": "Pro", "max": "Max", "ultra": "Ultra",
    "team": "Team", "teams": "Team", "business": "Business", "enterprise": "Enterprise", "edu": "Edu",
    "supergrok": "SuperGrok", "supergrok heavy": "SuperGrok",
}
_MULTIPLIER = re.compile(r" \d{1,3}x$")


def _tier(value: object) -> str:
    """A short fixed tier label for the provider's plan: ``""`` when empty, ``Other`` when unknown."""
    if not isinstance(value, str) or not value.strip():
        return ""
    plan = _MULTIPLIER.sub("", " ".join(value.replace("_", " ").lower().split()))
    return _TIERS.get(plan, "Other")


def _used(value: object) -> Optional[float]:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        number = float(value)
    except OverflowError:  # Review A2 F1: an int such as 10**400.
        return None
    return number if math.isfinite(number) else None


def _providers(payload: object) -> list[Mapping[str, object]]:
    """The snapshot's provider dicts with a catalog id, each id once, in snapshot order."""
    if not isinstance(payload, Mapping) or not isinstance(payload.get("providers"), list):
        return []
    found: dict[str, Mapping[str, object]] = {}
    for provider in payload["providers"]:
        if isinstance(provider, Mapping) and provider.get("provider_id") in PROVIDER_IDS:
            found.setdefault(str(provider["provider_id"]), provider)
    return list(found.values())


def _windows(provider: Mapping[str, object]) -> list[Mapping[str, object]]:
    windows = provider.get("windows")
    return [window for window in windows if isinstance(window, Mapping)] if isinstance(windows, list) else []


# Task 030 item 7: Omarchy's windowTitle() calls a label Session when it says "session" or an "N-hour"
# span, and Weekly when it says "week" or "7-day". Our captions "Session · 5h" / "Weekly · 7d" hold a
# "·" the charset refuses, so they are spelled the way Omarchy's own Claude records are.
_SPAN_CAPTION = re.compile(r"([A-Za-z][A-Za-z ]*) · (\d{1,3})([hd])")


def _label(caption: object) -> object:
    """``Session · 5h`` -> ``Session (5-hour)``, ``Weekly · 7d`` -> ``Weekly (7-day)``; anything else as given."""
    if isinstance(caption, str) and (match := _SPAN_CAPTION.fullmatch(caption)):
        unit = "hour" if match[3] == "h" else "day"
        return f"{match[1]} ({match[2]}-{unit})"
    return caption


def _help_text(provider: Mapping[str, object], stale: bool) -> str:
    """The sign-in line for a sign-in problem, the stale line for an old reading, else empty."""
    if provider.get("status") == "unauthenticated" or provider.get("failure_kind") == "authentication":
        return AUTH_HELP
    return STALE_HELP if stale else ""


def _status_text(provider: Mapping[str, object], name: str) -> str:
    """The panel's usageStatusText: a fixed sentence per state (never the provider's message)."""
    status = provider.get("status")
    if status == "ok":
        return ""
    if status == "unauthenticated":
        return "Waiting for auth"
    if provider.get("failure_kind") == "authentication":
        return "Sign-in expired"
    return f"{name} limits unavailable"


# --- records (A1) ----------------------------------------------------------------------------------------


def record(provider: Mapping[str, object], now: datetime) -> dict[str, object]:
    """One Agents-panel record, field by field (R0b results); every string checked."""
    provider_id = str(provider["provider_id"])
    catalog_name = CATALOG_BY_ID[provider_id].display_name
    display = _plain(provider.get("display_name"), RECORD_CHARSET, catalog_name)
    limits = []
    for window in _windows(provider)[:MAX_LIMITS]:
        used = _used(window.get("used_percent"))
        if used is None:
            continue
        resets = _moment(window.get("resets_at"))
        limits.append({
            "label": _plain(_label(window.get("caption")), RECORD_CHARSET, "Limit"),
            "percent": round(min(max(used / 100, 0.0), 1.0), 4),
            "resetsAt": _iso_z(resets) if resets else "",
        })
    fetched = _moment(provider.get("last_updated"))
    ready = provider.get("status") == "ok"
    stale = ready and fetched is not None and now - fetched > STALE_AFTER
    return {
        "schemaVersion": RECORD_SCHEMA,
        "id": RECORD_PREFIX + provider_id,
        "name": f"{display} (Hearthwire)",
        "updatedAt": _iso_z(now),
        "ready": ready,
        "tierLabel": _tier(provider.get("plan")),
        "limits": limits,
        "limitsStale": stale,
        "limitsFetchedAt": int(fetched.timestamp() * 1000) if fetched else 0,
        # Always false (task 030 item 7): Omarchy honors true by starting its update script for our id
        # every 30 s, and that script has no collector for it. The app's own refresh does the retry.
        "retryAdvised": False,
        "usageStatusText": _status_text(provider, display),
        "authHelpText": _help_text(provider, stale),
        "hasLocalStats": False,
        "hasPromptStats": False,
    }


def _records_folder(environ: Optional[Mapping[str, str]], opened: list[int]) -> Optional[int]:
    """Omarchy's records folder, walked below ``$XDG_STATE_HOME`` (absolute) or ``$HOME``; None when missing."""
    values = os.environ if environ is None else environ
    configured = values.get("XDG_STATE_HOME") or ""
    if configured and os.path.isabs(configured):
        return _open_folder(configured, RECORDS_DIRS, opened)
    return _open_folder(str(Path.home()), (".local", "state", *RECORDS_DIRS), opened)


def _write_atomic(folder: int, name: str, data: bytes) -> None:
    """``.<name>.<16 hex>.tmp`` (O_EXCL, 0600, no link followed, fsync), renamed over ``name``, folder fsync."""
    temporary = f".{name}.{os.urandom(8).hex()}.tmp"
    _write_new(folder, temporary, data)
    try:
        os.rename(temporary, name, src_dir_fd=folder, dst_dir_fd=folder)
        os.fsync(folder)
    except Exception:  # noqa: BLE001 - never leave a temporary behind
        _unlink(folder, temporary)
        raise HelperError("os-error") from None


def _remove_records(folder: int, keep: Iterable[str], *, temporaries: bool) -> int:
    """Delete ``hearthwire-<id>.json`` for every catalog id not in ``keep``; the number deleted."""
    kept = set(keep)
    removed = 0
    for provider_id in PROVIDER_IDS:
        if provider_id in kept:
            continue
        try:
            os.unlink(f"{RECORD_PREFIX}{provider_id}.json", dir_fd=folder)
            removed += 1
        except OSError:
            pass
    if temporaries:
        try:
            names = os.listdir(folder)
        except OSError:
            raise HelperError("os-error") from None
        for name in names:
            if _RECORD_TEMPORARY.fullmatch(name):
                _unlink(folder, name)
    return removed


def _encoded(value: Mapping[str, object]) -> bytes:
    return json.dumps(value, ensure_ascii=True, separators=(",", ":")).encode("ascii")


def write_records(providers: list[Mapping[str, object]], wanted: tuple[str, ...],
                  environ: Optional[Mapping[str, str]] = None, now: Optional[datetime] = None,
                  requested: Optional[Iterable[str]] = None) -> None:
    """The records for P = ``wanted`` (the panel list), R = ``requested`` (this run's --providers) and
    S = the snapshot's providers (manager decision after review-b2 N1):

    - P ∩ R ∩ S: written;
    - catalog ids not in P, and P ∩ R − S (asked for, not in the snapshot): our record goes;
    - P − R: left as it is (another run, with other --providers, keeps it current).

    A record that can't be written goes too. No folder: nothing.
    """
    run = set(PROVIDER_IDS if requested is None else requested)
    moment = now or _now()
    with _descriptors() as opened:
        folder = _records_folder(environ, opened)
        if folder is None:
            return
        listed = [provider for provider in providers
                  if provider["provider_id"] in wanted and provider["provider_id"] in run]
        written = []
        for provider in listed:
            # Review A2 F1: one provider that can't be written never stops the others or the cleanup;
            # its old record goes too (stale data is not shown as current).
            try:
                data = _encoded(record(provider, moment))
                if len(data) > MAX_RECORD_BYTES:
                    continue
                _write_atomic(folder, f"{RECORD_PREFIX}{provider['provider_id']}.json", data)
            except Exception:  # noqa: BLE001
                continue
            written.append(str(provider["provider_id"]))
        untouched = [provider_id for provider_id in wanted if provider_id not in run]
        _remove_records(folder, [*written, *untouched], temporaries=False)


def clear(keep: tuple[str, ...] = (), environ: Optional[Mapping[str, str]] = None) -> dict[str, object]:
    """``--agents-panel clear``: our records but the kept ones, and our temporaries. No folder: removed 0."""
    try:
        with _descriptors() as opened:
            folder = _records_folder(environ, opened)
            removed = 0 if folder is None else _remove_records(folder, keep, temporaries=True)
    except HelperError as error:
        return {"ok": False, "error": error.code if error.code in ("unsafe-file", "os-error") else "os-error"}
    except OSError:
        return {"ok": False, "error": "os-error"}
    return {"ok": True, "removed": removed}


# --- the bar file (A5a) ------------------------------------------------------------------------------------


def _whole(used: float) -> int:
    """The whole percent shown, 0-100, half up."""
    return int(math.floor(min(max(used, 0.0), 100.0) + 0.5))


def bar_content(providers: list[Mapping[str, object]], now: datetime) -> dict[str, object]:
    """The bar file: the highest whole used percent, its band, one tooltip line per provider."""
    highest: Optional[int] = None
    lines = []
    for provider in providers:
        # Names and labels: no newline either, so no part can add a tooltip line of its own.
        name = _plain(provider.get("display_name"), RECORD_CHARSET, str(provider["provider_id"]))
        parts = []
        for window in _windows(provider):
            used = _used(window.get("used_percent"))
            if used is None:
                continue
            whole = _whole(used)
            highest = whole if highest is None else max(highest, whole)
            if len(parts) < MAX_BAR_LIMITS:
                parts.append(f"{_plain(_label(window.get('caption')), RECORD_CHARSET, 'limit')} {whole}%")
        if parts:
            lines.append(f"{name}: {', '.join(parts)}")
        else:
            lines.append(f"{name}: {_status_text(provider, 'Usage') or 'no usage yet'}")
    content = {
        "format": BAR_FORMAT,
        "version": BAR_VERSION,
        "updatedAt": _iso_z(now),
        "text": "" if highest is None else f"{highest}%",
        "tooltip": "\n".join(lines) or BAR_EMPTY,
        "class": "none" if highest is None else "critical" if highest >= CRITICAL else "warn" if highest >= WARN
        else "normal",
    }
    while len(_encoded(content)) > MAX_BAR_BYTES and "\n" in str(content["tooltip"]):
        content["tooltip"] = str(content["tooltip"]).rsplit("\n", 1)[0]
    if any(isinstance(value, str) and not BAR_CHARSET.fullmatch(value) for value in content.values()):
        raise HelperError("os-error")  # Unreachable: every part was checked; never written.
    return content


def _bar_folder(environ: Optional[Mapping[str, str]], opened: list[int]) -> int:
    """``<state>/hearthwire/bar``: made 0700 when missing (an existing one is set to 0700), never through a link."""
    try:
        parent = open_base(state_base(environ), create=True)
        assert parent is not None
        opened.append(parent)
        for name in BAR_DIRS:
            child = open_child_dir(parent, name, create=True)
            assert child is not None
            opened.append(child)
            parent = child
        info = os.fstat(parent)
    except HelperError as error:
        raise HelperError("unsafe-file" if error.code in ("symlink", "not-owned", "not-directory") else "os-error") \
            from None
    except OSError:
        raise HelperError("os-error") from None
    if info.st_uid != os.getuid() or info.st_mode & _PRIVATE:
        raise HelperError("unsafe-file")
    return parent


def write_bar(providers: list[Mapping[str, object]], environ: Optional[Mapping[str, str]] = None,
              now: Optional[datetime] = None) -> None:
    data = _encoded(bar_content(providers, now or _now()))
    if len(data) > MAX_BAR_BYTES:
        return
    with _descriptors() as opened:
        folder = _bar_folder(environ, opened)
        try:
            names = os.listdir(folder)
        except OSError:
            names = []
        for name in names:
            if _BAR_TEMPORARY.fullmatch(name):
                _unlink(folder, name)
        _write_atomic(folder, BAR_NAME, data)


# --- after the usage run -----------------------------------------------------------------------------------


def publish(payload: object, environ: Optional[Mapping[str, str]] = None,
            requested: Optional[Iterable[str]] = None) -> None:
    """After cli.main printed a ``--providers`` snapshot: the records and the bar file the app asked for.

    App mode only, each variable only with its exact value. Never raises, never prints.
    """
    values = os.environ if environ is None else environ
    try:
        sys.stdout.flush()  # Review A2 F2: cli's one reply is out before any file work.
    except Exception:  # noqa: BLE001
        pass
    try:
        if frontend.mode(values) != frontend.APP:
            return
        providers = _providers(payload)
        now = _now()
    except Exception:  # noqa: BLE001 - writing these files never changes the run
        return
    wanted = parse_list(values.get(AGENTS_VARIABLE))
    if wanted is not None:
        try:
            write_records(providers, wanted, environ, now, requested)
        except Exception:  # noqa: BLE001
            pass
    if values.get(BAR_VARIABLE) == "1":
        try:
            write_bar(providers, environ, now)
        except Exception:  # noqa: BLE001
            pass


__all__ = ["AGENTS_VARIABLE", "BAR_CHARSET", "BAR_VARIABLE", "OPERATIONS", "RECORD_CHARSET", "bar_content", "clear",
           "parse_list", "publish", "record", "write_bar", "write_records"]
