"""Usage-read pacing that every helper run shares (task 030).

Anthropic answers frequent usage reads with long runs of 429s. The widget,
the Hyprland app and each manual refresh start their own helper run, so a
limit kept in one front end's memory still lets the others read. The pace
is therefore kept here, in one small private file per provider under the
lock directory (usually ``$XDG_RUNTIME_DIR/hearthwire/``, cleared at
log-out; mode 0700; the file is 0600, written as a new file that replaces
whatever is at its name and never through a link):

- after a good read, the next read waits ``interval``; until then each run
  gets that reading back, as it was (its ``last_updated`` unchanged),
  unless one of its windows has reset since, which ends the wait;
- after a rate limit, the wait is the provider's (already capped) retry time
  or the backoff, whichever is later: ``first_backoff`` doubling with each
  consecutive limit up to ``max_backoff``. Until then each run gets the same
  rate-limited reply, so the front ends keep their last good reading;
- any other outcome starts no wait;
- a changed sign-in (another ``login`` stamp) ends any wait, so a new
  account never sees the previous one's numbers.

The file holds the reading field by field (windows, plan, billing), the wait
end, the count of consecutive limits and the login stamp. Never a token, a
raw response, a path or an account name. An unreadable, foreign or
implausible file (a wait longer than any rule allows) never blocks a read.

From burakgon/ai-usage-kde-widget #5 (MIT), where the same rules live in
the widget.
"""

from __future__ import annotations

import json
import os
import stat
from contextlib import contextmanager
from dataclasses import replace
from datetime import datetime, timedelta
from pathlib import Path
from typing import Any, Callable, Iterator, Mapping, Optional

from .jsondepth import check_depth
from .locking import private_state_directory, read_lock
from .model import BillingUsage, FailureKind, ProviderStatus, ProviderUsage, UsageWindow
from .parsing import DEFAULT_RETRY_DELAY, number
from .storage import atomic_write_private


_VERSION = 1
_MAX_BYTES = 64 * 1024
_MAX_DEPTH = 8
_MAX_STRIKES = 64  # Far past the longest backoff; a larger stored count is foreign.
_BILLING_FIELDS = ("used_amount", "limit_amount", "currency_code", "remaining_credits", "usd_value")


class ReadPacing:
    """Decides whether a provider may be read now, and remembers the outcome."""

    def __init__(
        self,
        provider_id: str,
        *,
        interval: timedelta,
        first_backoff: timedelta,
        max_backoff: timedelta,
        lock_timeout: float = 30.0,
        environ: Optional[Mapping[str, str]] = None,
    ):
        self.provider_id = provider_id
        self.interval = interval
        self.first_backoff = first_backoff
        self.max_backoff = max_backoff
        self._lock_timeout = lock_timeout
        self._environ = environ

    @contextmanager
    def turn(self, login: Callable[[], Optional[str]], now: datetime) -> Iterator["Turn"]:
        """Hold this provider's read lock while one run decides and reads.

        ``login`` stamps the current sign-in. It is asked under the lock, so
        the previous run's token refresh is not mistaken for a new sign-in,
        and again after a read that rotated the token itself (see
        ``Turn.settle``). Raises ``CredentialLockTimeout`` when another run
        holds the lock too long.
        """
        with read_lock(self.provider_id, timeout=self._lock_timeout, environ=self._environ):
            stamp = login()
            yield Turn(self, self._load(stamp, now), login, stamp, now)

    # --- the state file ---------------------------------------------------

    def _path(self) -> Optional[Path]:
        directory = private_state_directory(self._environ)
        return directory / f"{self.provider_id}-pacing.json" if directory else None

    def _load(self, login: Optional[str], now: datetime) -> dict[str, Any]:
        path = self._path()
        text = _read_private(path) if path else None
        try:
            if text is None:
                return {}
            check_depth(text, _MAX_DEPTH)
            state = json.loads(text)
        except (ValueError, RecursionError):
            return {}
        if (
            not isinstance(state, dict)
            or state.get("version") != _VERSION
            or state.get("provider_id") != self.provider_id
            or state.get("login") != login
        ):
            return {}
        strikes = state.get("strikes")
        if isinstance(strikes, bool) or not isinstance(strikes, int) or not 0 <= strikes <= _MAX_STRIKES:
            return {}
        result: dict[str, Any] = {"strikes": strikes}
        wait_until = _moment(state.get("wait_until"))
        longest = max(self.interval, self.max_backoff)
        reply = _usage_from(state.get("reply"), self.provider_id)
        if (
            wait_until is not None
            and reply is not None
            and now < wait_until <= now + longest
            and not _has_reset(reply, now)
        ):
            result["wait_until"] = wait_until
            result["reply"] = reply
        return result

    def _save(self, state: dict[str, Any]) -> None:
        path = self._path()
        if path is None:
            return
        reply = state.get("reply")
        document = {
            "version": _VERSION,
            "provider_id": self.provider_id,
            "login": state.get("login"),
            "strikes": state.get("strikes", 0),
            "wait_until": _iso(state.get("wait_until")),
            "reply": _usage_dict(reply) if isinstance(reply, ProviderUsage) else None,
        }
        # Never through a link planted at the path (audit-1 L1).
        atomic_write_private(
            path,
            json.dumps(document, separators=(",", ":")) + "\n",
            follow_symlinks=False,
        )

    def _backoff(self, strikes: int) -> timedelta:
        doublings = min(max(strikes - 1, 0), 16)
        return min(self.first_backoff * (2 ** doublings), self.max_backoff)


class Turn:
    """One run's view: ``paced`` is the reply to give without reading, or None."""

    def __init__(
        self,
        pacing: ReadPacing,
        state: dict[str, Any],
        login: Callable[[], Optional[str]],
        stamp: Optional[str],
        now: datetime,
    ):
        self._pacing = pacing
        self._state = state
        self._login = login
        self._stamp = stamp
        self._now = now

    @property
    def paced(self) -> Optional[ProviderUsage]:
        return self._state.get("reply")

    def settle(self, usage: ProviderUsage, *, rotated: bool = False) -> ProviderUsage:
        """Record a read's outcome; returns the reply to give (a rate limit
        gets its wait stretched to the backoff).

        ``rotated``: this run read with a sign-in it refreshed or reloaded
        itself, so the file now holds that sign-in and is stamped again.
        Otherwise the stamp from the start of the turn is kept: a file that
        changed during the read (``claude /login`` to another account) is
        another sign-in than the one the reading belongs to, and its next
        run must read at once.
        """
        pacing = self._pacing
        now = self._now
        stamp = self._login() if rotated else self._stamp
        strikes = self._state.get("strikes", 0)
        if usage.status == ProviderStatus.OK:
            pacing._save({"login": stamp, "strikes": 0, "wait_until": now + pacing.interval, "reply": usage})
            return usage
        if usage.failure_kind == FailureKind.RATE_LIMITED:
            strikes = min(strikes + 1, _MAX_STRIKES)
            asked = usage.retry_at or now + DEFAULT_RETRY_DELAY
            wait_until = min(max(asked, now + pacing._backoff(strikes)), now + pacing.max_backoff)
            limited = replace(usage, retry_at=wait_until)
            pacing._save({"login": stamp, "strikes": strikes, "wait_until": wait_until, "reply": limited})
            return limited
        if strikes:
            # Not a limit and not a good read: no wait, but the next limit
            # still counts as consecutive.
            pacing._save({"login": stamp, "strikes": strikes})
        return usage


def _has_reset(reply: ProviderUsage, now: datetime) -> bool:
    """A stored reading with a window that has reset since is out of date, so
    the wait gives way to a real read (one extra read per reset; review-1 L2)."""
    return any(
        window.resets_at is not None and window.resets_at <= now
        for window in reply.windows
    )


def file_login_stamp(path: Optional[Path]) -> Optional[str]:
    """Which sign-in a credential file holds, without reading it: its inode,
    modification time and size. A new sign-in rewrites the file, which ends
    any wait."""
    if path is None:
        return None
    try:
        info = os.stat(path)
    except OSError:
        return None
    return f"{info.st_ino}:{info.st_mtime_ns}:{info.st_size}"


def _read_private(path: Path) -> Optional[str]:
    # O_NONBLOCK: a FIFO at the path is refused by the S_ISREG check below
    # instead of waiting for a writer under the read lock (audit-1 L2).
    flags = os.O_RDONLY | os.O_NONBLOCK | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0)
    try:
        descriptor = os.open(path, flags)
    except OSError:
        return None
    try:
        info = os.fstat(descriptor)
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_size > _MAX_BYTES:
            return None
        with os.fdopen(descriptor, "rb") as handle:
            descriptor = -1
            data = handle.read(_MAX_BYTES + 1)
    except OSError:
        return None
    finally:
        if descriptor >= 0:
            os.close(descriptor)
    if len(data) > _MAX_BYTES:
        return None
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return None


# --- a reply, field by field ---------------------------------------------------

def _iso(value: Optional[datetime]) -> Optional[str]:
    return value.isoformat() if isinstance(value, datetime) else None


def _moment(value: Any) -> Optional[datetime]:
    if not isinstance(value, str):
        return None
    try:
        parsed = datetime.fromisoformat(value)
    except ValueError:
        return None
    return parsed if parsed.tzinfo is not None else None


def _usage_dict(usage: ProviderUsage) -> dict[str, Any]:
    billing = usage.billing_usage
    return {
        "provider_id": usage.provider_id,
        "display_name": usage.display_name,
        "icon": usage.icon,
        "plan": usage.plan,
        "status": usage.status.value,
        "failure_kind": usage.failure_kind.value if usage.failure_kind else None,
        "error_message": usage.error_message,
        "retry_at": _iso(usage.retry_at),
        "last_updated": _iso(usage.last_updated),
        "windows": [
            {
                "caption": window.caption,
                "kind": window.kind,
                "used_percent": window.used_percent,
                "resets_at": _iso(window.resets_at),
            }
            for window in usage.windows
        ],
        "billing_usage": (
            {"kind": billing.kind, **{name: getattr(billing, name) for name in _BILLING_FIELDS}}
            if billing is not None
            else None
        ),
    }


def _text(value: Any) -> Optional[str]:
    return value if isinstance(value, str) else None


def _usage_from(value: Any, provider_id: str) -> Optional[ProviderUsage]:
    """Rebuild a stored reply; None when any field is not what was written."""
    if not isinstance(value, dict) or value.get("provider_id") != provider_id:
        return None
    try:
        status = ProviderStatus(value.get("status"))
        kind = value.get("failure_kind")
        failure_kind = FailureKind(kind) if kind is not None else None
    except ValueError:
        return None
    if status not in (ProviderStatus.OK, ProviderStatus.RATE_LIMITED):
        return None
    windows = []
    raw_windows = value.get("windows")
    if not isinstance(raw_windows, list):
        return None
    for raw in raw_windows:
        if not isinstance(raw, dict):
            return None
        caption, kind_id = _text(raw.get("caption")), _text(raw.get("kind"))
        used = number(raw.get("used_percent"))
        if caption is None or kind_id is None or used is None:
            return None
        windows.append(UsageWindow(caption, kind_id, used, _moment(raw.get("resets_at"))))
    billing = None
    raw_billing = value.get("billing_usage")
    if raw_billing is not None:
        if not isinstance(raw_billing, dict) or _text(raw_billing.get("kind")) is None:
            return None
        billing = BillingUsage(
            kind=raw_billing["kind"],
            used_amount=number(raw_billing.get("used_amount")),
            limit_amount=number(raw_billing.get("limit_amount")),
            currency_code=_text(raw_billing.get("currency_code")),
            remaining_credits=_whole(raw_billing.get("remaining_credits")),
            usd_value=number(raw_billing.get("usd_value")),
        )
    display_name, icon = _text(value.get("display_name")), _text(value.get("icon"))
    if display_name is None or icon is None:
        return None
    return ProviderUsage(
        provider_id=provider_id,
        display_name=display_name,
        icon=icon,
        plan=_text(value.get("plan")),
        status=status,
        error_message=_text(value.get("error_message")),
        failure_kind=failure_kind,
        windows=windows,
        billing_usage=billing,
        last_updated=_moment(value.get("last_updated")),
        retry_at=_moment(value.get("retry_at")),
    )


def _whole(value: Any) -> Optional[int]:
    return value if isinstance(value, int) and not isinstance(value, bool) else None
