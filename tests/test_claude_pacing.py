"""Task 030 item 2: Claude read pacing, kept by the helper across runs.

Anthropic answers frequent usage reads with long runs of 429s, so Claude is
read at most once per 15 minutes (a manual refresh too: every refresh is a
helper run), a Retry-After is honored for at most an hour, and consecutive
429s back off 5 min, 10, 20, 40, then 60. Ported from
burakgon/ai-usage-kde-widget #5 (MIT; there it lives in the widget).

Each ClaudeProvider here stands for one helper run (the widget's, the app's
or a manual refresh), so the pacing they share can only come from the
private state file under the per-test $XDG_RUNTIME_DIR (conftest).
"""

import fcntl
import json
import os
import stat
import threading
from datetime import datetime, timedelta, timezone

from conftest import fixture
from hearthwire.core.auth import ClaudeAuthStore
from hearthwire.core.environment import LoginShellEnvironment
from hearthwire.core.http import HttpResponse
from hearthwire.core.locking import lock_directory
from hearthwire.core.model import FailureKind, ProviderStatus
from hearthwire.providers.claude import ClaudeProvider


T0 = datetime(2027, 1, 15, tzinfo=timezone.utc)


def _usage_reply(status=200, body=None, headers=None):
    value = (
        json.loads(fixture("claude_usage.json").read_text(encoding="utf-8"))
        if body is None
        else body
    )
    return HttpResponse(
        status=status,
        body=json.dumps(value).encode(),
        headers={key.lower(): item for key, item in (headers or {}).items()},
    )


THROTTLED = _usage_reply(429, {})


def _credentials_file(tmp_path, access="sanitized-pacing-access"):
    path = tmp_path / "claude" / ".credentials.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    document = json.loads(fixture("claude_credentials.json").read_text(encoding="utf-8"))
    document["claudeAiOauth"].update({
        "accessToken": access,
        "refreshToken": "sanitized-pacing-refresh",
        "expiresAt": int((T0 + timedelta(days=30)).timestamp() * 1000),
    })
    path.write_text(json.dumps(document), encoding="utf-8")
    return path


class Server:
    """The usage endpoint: answers each GET with the next reply, counts them."""

    def __init__(self, *replies):
        self.replies = list(replies)
        self.calls = 0

    def __call__(self, url, headers=None, timeout=15.0):
        self.calls += 1
        return self.replies.pop(0)


def _run(path, server, at, lock_timeout=30.0):
    """One helper run at time `at`: load the sign-in, fetch Claude."""
    store = ClaudeAuthStore(LoginShellEnvironment(
        environ={"PATH": "/usr/bin", "CLAUDE_CONFIG_DIR": str(path.parent)},
    ))

    def no_refresh(*args, **kwargs):
        raise AssertionError("no refresh expected")

    return ClaudeProvider(
        creds=store.load(),
        auth_store=store,
        getter=server,
        json_poster=no_refresh,
        now=lambda: at,
        lock_timeout=lock_timeout,
    ).fetch()


def _state_file():
    return lock_directory() / "claude-pacing.json"


# --- at most one read per 15 minutes ----------------------------------------

def test_a_second_run_within_15_minutes_shows_the_last_reading_without_a_read(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply())

    first = _run(path, server, T0)
    second = _run(path, server, T0 + timedelta(minutes=14, seconds=59))

    assert server.calls == 1
    assert first.status == ProviderStatus.OK
    assert second.status == ProviderStatus.OK
    assert second.failure_kind is None
    assert second.last_updated == T0
    assert second.plan == first.plan == "Max 20x"
    assert [(w.kind, w.used_percent, w.resets_at) for w in second.windows] == [
        (w.kind, w.used_percent, w.resets_at) for w in first.windows
    ]
    assert first.billing_usage is not None
    assert second.billing_usage == first.billing_usage


def test_claude_is_read_again_once_15_minutes_have_passed(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply(), _usage_reply())

    _run(path, server, T0)
    later = _run(path, server, T0 + timedelta(minutes=15))

    assert server.calls == 2
    assert later.last_updated == T0 + timedelta(minutes=15)


def test_a_failed_read_that_is_not_a_limit_starts_no_wait(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply(503, {}), _usage_reply())

    down = _run(path, server, T0)
    again = _run(path, server, T0 + timedelta(seconds=1))

    assert down.failure_kind == FailureKind.TRANSIENT
    assert again.status == ProviderStatus.OK
    assert server.calls == 2


def test_a_new_sign_in_ends_the_wait(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply(), _usage_reply())
    _run(path, server, T0)

    _credentials_file(tmp_path, access="sanitized-other-account")
    os.utime(path, ns=(1_900_000_000_000_000_000, 1_900_000_000_000_000_000))
    after = _run(path, server, T0 + timedelta(minutes=1))

    assert server.calls == 2
    assert after.last_updated == T0 + timedelta(minutes=1)


# --- 429: Retry-After capped at an hour, backoff 5 min doubling to 1 h --------

def test_a_429_waits_at_least_five_minutes_and_sends_nothing_meanwhile(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply(429, {}, {"Retry-After": "120"}))

    limited = _run(path, server, T0)
    waiting = _run(path, server, T0 + timedelta(minutes=4, seconds=59))

    assert server.calls == 1
    assert limited.status == ProviderStatus.RATE_LIMITED
    assert limited.retry_at == datetime(2027, 1, 15, 0, 5, tzinfo=timezone.utc)
    assert waiting.status == ProviderStatus.RATE_LIMITED
    assert waiting.failure_kind == FailureKind.RATE_LIMITED
    assert waiting.retry_at == datetime(2027, 1, 15, 0, 5, tzinfo=timezone.utc)
    assert waiting.error_message == "Claude is rate limited. Try again later."


def test_consecutive_429s_back_off_5_10_20_40_then_60_minutes(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(*([THROTTLED] * 6))
    at = T0
    waits = []
    for _ in range(6):
        usage = _run(path, server, at)
        waits.append(usage.retry_at - at)
        at = usage.retry_at

    assert server.calls == 6
    assert waits == [timedelta(minutes=minutes) for minutes in (5, 10, 20, 40, 60, 60)]


def test_a_long_retry_after_is_honored_for_at_most_an_hour(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply(429, {}, {"Retry-After": "7200"}))

    usage = _run(path, server, T0)

    assert usage.retry_at == datetime(2027, 1, 15, 1, 0, tzinfo=timezone.utc)


def test_a_retry_after_longer_than_the_backoff_wins(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply(429, {}, {"Retry-After": "1800"}))

    usage = _run(path, server, T0)

    assert usage.retry_at == datetime(2027, 1, 15, 0, 30, tzinfo=timezone.utc)


def test_a_good_read_resets_the_backoff(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(THROTTLED, THROTTLED, _usage_reply(), THROTTLED)

    _run(path, server, T0)                                        # +5
    _run(path, server, T0 + timedelta(minutes=5))                 # +10
    _run(path, server, T0 + timedelta(minutes=15))                # ok, +15
    usage = _run(path, server, T0 + timedelta(minutes=30))        # 429 again

    assert server.calls == 4
    assert usage.retry_at == T0 + timedelta(minutes=35)


# --- the state file ------------------------------------------------------------

def test_the_pacing_file_is_private_and_holds_no_secret(tmp_path):
    path = _credentials_file(tmp_path)
    _run(path, Server(_usage_reply()), T0)

    state = _state_file()
    assert stat.S_IMODE(os.stat(state).st_mode) == 0o600
    assert stat.S_IMODE(os.stat(state.parent).st_mode) == 0o700
    text = state.read_text(encoding="utf-8")
    assert "sanitized-pacing" not in text
    assert "Bearer" not in text
    assert str(path) not in text


def test_an_unreadable_pacing_file_never_blocks_a_read(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply(), _usage_reply())
    _run(path, server, T0)

    _state_file().write_text("{not json", encoding="utf-8")
    usage = _run(path, server, T0 + timedelta(minutes=1))

    assert server.calls == 2
    assert usage.status == ProviderStatus.OK


def test_a_wait_beyond_any_rule_is_ignored(tmp_path):
    # A clock set back, or a file edited by hand: no rule ever waits more
    # than an hour, so a longer wait is not honored.
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply(), _usage_reply())
    _run(path, server, T0 + timedelta(days=1))

    usage = _run(path, server, T0)

    assert server.calls == 2
    assert usage.last_updated == T0


def test_a_run_that_cannot_get_its_turn_sends_nothing(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply())
    _run(path, Server(_usage_reply(503, {})), T0)  # creates the lock directory
    holder = os.open(lock_directory() / "claude.read.lock", os.O_RDWR | os.O_CREAT, 0o600)
    fcntl.flock(holder, fcntl.LOCK_EX)
    try:
        usage = _run(path, server, T0, lock_timeout=0.2)
    finally:
        os.close(holder)

    assert server.calls == 0
    assert usage.failure_kind == FailureKind.TRANSIENT
    assert usage.error_message == "Claude Code is being read by another process. Try again shortly."


def test_a_very_long_429_streak_keeps_the_hour_long_backoff(tmp_path):
    path = _credentials_file(tmp_path)
    server = Server(*([THROTTLED] * 70))
    at = T0
    waits = []
    for _ in range(70):
        usage = _run(path, server, at)
        waits.append(usage.retry_at - at)
        at = usage.retry_at

    assert server.calls == 70
    assert waits[4:] == [timedelta(minutes=60)] * 66


# --- round 2 (review-1) ----------------------------------------------------------

def test_a_sign_in_finishing_during_a_read_is_not_taken_for_the_reading(tmp_path):
    # Review-1 L1 (reviewer's reproduction): `claude /login` to another
    # account completes while this run's GET is in flight. The reading
    # belongs to the old sign-in, so the new one must be read at once.
    path = _credentials_file(tmp_path)

    class Switching(Server):
        def __call__(self, url, headers=None, timeout=15.0):
            if self.calls == 0:
                _credentials_file(tmp_path, access="sanitized-other-account")
                os.utime(path, ns=(1_900_000_000_000_000_000,) * 2)
            return super().__call__(url, headers, timeout)

    server = Switching(_usage_reply(), _usage_reply())
    _run(path, server, T0)
    _run(path, server, T0 + timedelta(minutes=1))

    assert server.calls == 2


def _usage_with_session_reset(resets_at):
    body = json.loads(fixture("claude_usage.json").read_text(encoding="utf-8"))
    body["five_hour"]["resets_at"] = resets_at
    return _usage_reply(body=body)


def test_a_window_that_has_reset_ends_the_wait(tmp_path):
    # Review-1 L2: a reading whose Session window has reset since is out of
    # date, so the 15-minute pace gives way to a real read.
    path = _credentials_file(tmp_path)
    server = Server(
        _usage_with_session_reset("2027-01-15T00:02:00Z"),
        _usage_with_session_reset("2027-01-15T05:02:00Z"),
    )

    _run(path, server, T0)
    still = _run(path, server, T0 + timedelta(minutes=1, seconds=59))
    after = _run(path, server, T0 + timedelta(minutes=2))

    assert server.calls == 2
    assert still.last_updated == T0
    assert after.last_updated == T0 + timedelta(minutes=2)
    assert after.windows[0].resets_at == datetime(2027, 1, 15, 5, 2, tzinfo=timezone.utc)



# --- round 3 (audit-1) -----------------------------------------------------------

def test_a_link_at_the_pacing_path_is_replaced_never_written_through(tmp_path):
    # Audit-1 L1: a symlink planted at the state path (say, to a sign-in
    # file) must be replaced by the state file; its target stays as it was.
    path = _credentials_file(tmp_path)
    stand_in = tmp_path / "stand-in.json"
    stand_in.write_text('{"sanitized": "stand-in"}', encoding="utf-8")
    stand_in.chmod(0o600)
    before = stand_in.read_bytes()
    _run(path, Server(_usage_reply(503, {})), T0)  # creates the lock directory
    _state_file().symlink_to(stand_in)

    _run(path, Server(_usage_reply()), T0)

    assert stand_in.read_bytes() == before
    assert not _state_file().is_symlink()
    assert stat.S_IMODE(os.lstat(_state_file()).st_mode) == 0o600


def test_a_fifo_at_the_pacing_path_never_blocks_a_read(tmp_path):
    # Audit-1 L2: opening a FIFO without O_NONBLOCK waits for a writer, while
    # holding the read lock. It must be refused at once.
    path = _credentials_file(tmp_path)
    _run(path, Server(_usage_reply(503, {})), T0)
    os.mkfifo(_state_file(), 0o600)
    server = Server(_usage_reply())
    results = []
    run = threading.Thread(target=lambda: results.append(_run(path, server, T0)), daemon=True)

    run.start()
    run.join(5)
    blocked = run.is_alive()
    if blocked:  # Red: release the blocked open so the run can end.
        os.close(os.open(_state_file(), os.O_WRONLY | os.O_NONBLOCK))
        run.join(5)

    assert not blocked
    assert results and results[0].status == ProviderStatus.OK
    assert server.calls == 1


def test_a_rewrite_that_keeps_inode_and_time_but_not_size_is_a_new_sign_in(tmp_path):
    # Audit-1 optional: the size joins the login stamp (as upstream).
    path = _credentials_file(tmp_path)
    server = Server(_usage_reply(), _usage_reply())
    _run(path, server, T0)
    info = os.stat(path)

    _credentials_file(tmp_path, access="sanitized-a-longer-other-account")
    os.utime(path, ns=(info.st_atime_ns, info.st_mtime_ns))
    assert os.stat(path).st_ino == info.st_ino
    _run(path, server, T0 + timedelta(minutes=1))

    assert server.calls == 2
