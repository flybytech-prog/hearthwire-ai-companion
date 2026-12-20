"""Task 030 (1.3.1): provider fixes adopted from the original app.

Ported behavior from burakgon/ai-usage-kde-widget #5/#6 (MIT) and
burakgon/ai-usage-menubar#45 (by straki). Every reply is a sanitized fixture
or a literal; no test reaches the network or a real sign-in.
"""

import json
import sqlite3
import subprocess
from datetime import datetime, timedelta, timezone

from conftest import fixture
from hearthwire.core.environment import LoginShellEnvironment
from hearthwire.core.http import HttpResponse
from hearthwire.core.model import FailureKind, ProviderStatus
from hearthwire.core.auth import ClaudeAuthStore, SecretToolStore
from hearthwire.providers.claude import ClaudeProvider
from hearthwire.providers.copilot import CopilotAuthStore, CopilotProvider
from hearthwire.providers.cursor import (
    ACCESS_KEY,
    MEMBERSHIP_KEY,
    PLAN_URL as CURSOR_PLAN_URL,
    REFRESH_KEY,
    USAGE_URL as CURSOR_USAGE_URL,
    CursorAuthStore,
    CursorProvider,
)
from hearthwire.providers.devin import DevinAuthStore, DevinProvider


NOW = datetime(2027, 1, 15, tzinfo=timezone.utc)
FIXES = fixture("provider-fixes-030")


def _reply(body, status=200, headers=None):
    raw = body if isinstance(body, bytes) else json.dumps(body).encode()
    return HttpResponse(
        status=status,
        body=raw,
        headers={key.lower(): value for key, value in (headers or {}).items()},
    )


def _fixture_reply(name, status=200, headers=None):
    return _reply((FIXES / name).read_bytes(), status, headers)


def _environment(**values):
    return LoginShellEnvironment(environ={"PATH": "/usr/bin", **values})


# --- Item 5: Devin, a reset time without a share is fully used --------------

def _devin(tmp_path, reply):
    data = tmp_path / "data"
    path = data / "devin" / "credentials.toml"
    path.parent.mkdir(parents=True)
    path.write_text('windsurf_api_key = "sanitized-devin-key"\n', encoding="utf-8")
    store = DevinAuthStore(_environment(
        XDG_DATA_HOME=str(data), XDG_CONFIG_HOME=str(tmp_path / "config"),
    ))
    return DevinProvider(auth_store=store, poster=lambda *a, **k: reply, now=lambda: NOW)


def test_devin_weekly_reset_without_share_is_fully_used(tmp_path):
    usage = _devin(tmp_path, _fixture_reply("devin_weekly_exhausted.json")).fetch()

    assert usage.status == ProviderStatus.OK
    assert [(w.kind, w.used_percent) for w in usage.windows] == [
        ("daily", 60),
        ("weekly", 100),
    ]
    assert usage.windows[1].resets_at == datetime(2027, 1, 16, 11, 46, 40, tzinfo=timezone.utc)


def test_devin_both_quotas_used_up_is_not_a_changed_response(tmp_path):
    usage = _devin(tmp_path, _fixture_reply("devin_both_exhausted.json")).fetch()

    assert usage.status == ProviderStatus.OK
    assert usage.failure_kind is None
    assert [(w.kind, w.used_percent) for w in usage.windows] == [
        ("daily", 100),
        ("weekly", 100),
    ]


def test_devin_share_and_reset_both_missing_still_drops_the_window(tmp_path):
    usage = _devin(tmp_path, _reply({"userStatus": {"planStatus": {
        "dailyQuotaRemainingPercent": 25,
        "dailyQuotaResetAtUnix": 1_800_000_000,
    }}})).fetch()

    assert [(w.kind, w.used_percent) for w in usage.windows] == [("daily", 75)]


def test_devin_hidden_daily_used_up_shows_a_full_weekly_row(tmp_path):
    usage = _devin(tmp_path, _reply({"userStatus": {"planStatus": {
        "dailyQuotaResetAtUnix": 1_800_000_000,
        "planInfo": {"hideDailyQuota": True},
    }}})).fetch()

    assert [(w.kind, w.used_percent) for w in usage.windows] == [("weekly", 100)]


# --- Item 4: Copilot 403 rate limit -----------------------------------------

def _copilot(tmp_path, reply):
    config = tmp_path / "config"
    path = config / "github-copilot" / "apps.json"
    path.parent.mkdir(parents=True)
    path.write_text(json.dumps({"github.com": {"oauth_token": "sanitized-copilot-token"}}))
    store = CopilotAuthStore(
        _environment(XDG_CONFIG_HOME=str(config)), SecretToolStore(executable=""),
    )
    return CopilotProvider(auth_store=store, getter=lambda *a, **k: reply, now=lambda: NOW)


def test_copilot_403_with_exhausted_rate_limit_is_rate_limited(tmp_path):
    reset = int(NOW.timestamp()) + 600
    usage = _copilot(tmp_path, _fixture_reply(
        "copilot_403_rate_limited.json", 403,
        {"X-RateLimit-Remaining": "0", "X-RateLimit-Reset": str(reset)},
    )).fetch()

    assert usage.status == ProviderStatus.RATE_LIMITED
    assert usage.failure_kind == FailureKind.RATE_LIMITED
    assert usage.failure_kind.preserves_last_good
    assert usage.error_message == "GitHub Copilot is rate limited. Try again later."
    assert usage.retry_at == datetime(2027, 1, 15, 0, 10, tzinfo=timezone.utc)


def test_copilot_403_with_retry_after_is_rate_limited(tmp_path):
    usage = _copilot(tmp_path, _fixture_reply(
        "copilot_403_rate_limited.json", 403, {"Retry-After": "90"},
    )).fetch()

    assert usage.status == ProviderStatus.RATE_LIMITED
    assert usage.retry_at == datetime(2027, 1, 15, 0, 1, 30, tzinfo=timezone.utc)


def test_copilot_403_rate_limit_without_reset_waits_five_minutes(tmp_path):
    usage = _copilot(tmp_path, _fixture_reply(
        "copilot_403_rate_limited.json", 403, {"X-RateLimit-Remaining": "0"},
    )).fetch()

    assert usage.status == ProviderStatus.RATE_LIMITED
    assert usage.retry_at == datetime(2027, 1, 15, 0, 5, tzinfo=timezone.utc)


def test_copilot_rate_limit_reset_is_waited_for_at_most_an_hour(tmp_path):
    reset = int(NOW.timestamp()) + 3 * 3600
    usage = _copilot(tmp_path, _fixture_reply(
        "copilot_403_rate_limited.json", 403,
        {"X-RateLimit-Remaining": "0", "X-RateLimit-Reset": str(reset)},
    )).fetch()

    assert usage.retry_at == datetime(2027, 1, 15, 1, 0, tzinfo=timezone.utc)


def test_copilot_plain_403_is_still_a_rejected_token(tmp_path):
    usage = _copilot(tmp_path, _fixture_reply(
        "copilot_403_bad_credentials.json", 403, {"X-RateLimit-Remaining": "4999"},
    )).fetch()

    assert usage.status == ProviderStatus.UNAUTHENTICATED
    assert usage.failure_kind == FailureKind.AUTHENTICATION


# --- Item 3: Claude 403 oauth_not_allowed_for_organization -----------------

def _claude_file(tmp_path, access="sanitized-access", refresh="sanitized-refresh", expires_ms=None):
    path = tmp_path / "claude" / ".credentials.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    document = json.loads(fixture("claude_credentials.json").read_text(encoding="utf-8"))
    document["claudeAiOauth"].update({
        "accessToken": access,
        "refreshToken": refresh,
        "expiresAt": expires_ms if expires_ms is not None else int(NOW.timestamp() * 1000) + 3_600_000,
    })
    path.write_text(json.dumps(document), encoding="utf-8")
    return path


def _claude(path, getter, poster=None, now=lambda: NOW):
    store = ClaudeAuthStore(_environment(CLAUDE_CONFIG_DIR=str(path.parent)))
    return ClaudeProvider(
        creds=store.load(),
        auth_store=store,
        getter=getter,
        json_poster=poster or _no_refresh,
        now=now,
    )


def _no_refresh(*args, **kwargs):
    raise AssertionError("the refresh token must not be spent")


def _replies(sequence, seen=None):
    pending = list(sequence)

    def send(url, headers=None, timeout=15.0):
        if seen is not None:
            seen.append(url)
        return pending.pop(0)

    return send


ORG_MESSAGE = (
    "Your Claude organization doesn't allow OAuth sign-ins, so its usage can't be read. "
    "Signing in again won't change this."
)


def test_claude_org_block_spends_no_refresh_token_and_says_why(tmp_path):
    path = _claude_file(tmp_path)
    before = path.read_bytes()

    usage = _claude(path, _replies([_fixture_reply("claude_403_org_blocked.json", 403)])).fetch()

    assert usage.status == ProviderStatus.UNAUTHENTICATED
    assert usage.error_message == ORG_MESSAGE
    assert "Token expired" not in usage.error_message
    assert path.read_bytes() == before


def test_claude_org_block_after_a_needed_refresh_is_still_the_org_message(tmp_path):
    path = _claude_file(tmp_path)
    posts = []

    def poster(url, data, headers, timeout=15.0):
        posts.append(url)
        return _reply({"access_token": "sanitized-new", "refresh_token": "sanitized-r2", "expires_in": 3600})

    usage = _claude(path, _replies([
        _reply({}, 401),
        _fixture_reply("claude_403_org_blocked.json", 403),
    ]), poster).fetch()

    assert len(posts) == 1
    assert usage.error_message == ORG_MESSAGE


def test_claude_other_403_still_tries_one_refresh(tmp_path):
    path = _claude_file(tmp_path)
    posts = []

    def poster(url, data, headers, timeout=15.0):
        posts.append(url)
        return _reply({"error": "invalid_grant"}, 400)

    usage = _claude(path, _replies([
        _reply({"type": "error", "error": {"type": "permission_error"}}, 403),
    ]), poster).fetch()

    assert len(posts) == 1
    assert usage.status == ProviderStatus.UNAUTHENTICATED
    assert "Session expired" in usage.error_message


# --- Item 1: Cursor 3.27+ sealed editor login -------------------------------

# Cursor 3.27+ stores its editor tokens as `cursor-safe-storage:v1:` plus
# ciphertext only Cursor can open. These are sanitized stand-ins.
SEALED_ACCESS = "cursor-safe-storage:v1:c2FuaXRpemVkLWFjY2Vzcw=="
SEALED_REFRESH = "cursor-safe-storage:v1:c2FuaXRpemVkLXJlZnJlc2g="
# Review-1 M1: the CLI's file login isn't read before 2.0, so the text must
# not promise that `agent login` fixes it.
SEALED_MESSAGE = (
    "Cursor's editor sign-in is encrypted and can't be read. "
    "Signing in to the Cursor CLI (`agent login`) may help."
)


def _jwt(expires_at):
    import base64

    def segment(value):
        raw = json.dumps(value, separators=(",", ":")).encode()
        return base64.urlsafe_b64encode(raw).decode().rstrip("=")

    return f"{segment({'alg': 'none'})}.{segment({'exp': int(expires_at.timestamp())})}."


def _cursor_database(tmp_path, access, refresh):
    path = tmp_path / "config" / "Cursor" / "User" / "globalStorage" / "state.vscdb"
    path.parent.mkdir(parents=True)
    with sqlite3.connect(path) as connection:
        connection.execute("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT)")
        connection.executemany("INSERT INTO ItemTable (key, value) VALUES (?, ?)", [
            (ACCESS_KEY, access),
            (REFRESH_KEY, refresh),
            (MEMBERSHIP_KEY, "pro"),
        ])
    return path


def _fake_secret_tool(entries):
    """A `secret-tool` stand-in: `lookup` answers from entries, `store` is refused."""
    def run(argv, **kwargs):
        if argv[1] == "lookup":
            value = entries.get(argv[3])
            return subprocess.CompletedProcess(argv, 0 if value else 1, value or "", "")
        return subprocess.CompletedProcess(argv, 1, "", "")

    return SecretToolStore(executable="secret-tool", runner=run)


def _cursor(tmp_path, monkeypatch, secrets=None):
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    sent = []

    def poster(url, body, headers, timeout=15.0):
        sent.append((url, json.dumps(body), json.dumps(headers)))
        if url == CURSOR_PLAN_URL:
            return _reply({"planInfo": {"planName": "Pro"}})
        return _reply({
            "enabled": True,
            "billingCycleEnd": "2027-02-01T00:00:00Z",
            "planUsage": {"totalPercentUsed": 25},
        })

    store = CursorAuthStore(
        _environment(XDG_CONFIG_HOME=str(tmp_path / "config")),
        secret_store=_fake_secret_tool(secrets or {}),
        now=lambda: NOW,
    )
    return CursorProvider(auth_store=store, poster=poster, now=lambda: NOW), sent


def test_cursor_sealed_login_is_never_sent_and_names_agent_login(tmp_path, monkeypatch):
    _cursor_database(tmp_path, SEALED_ACCESS, SEALED_REFRESH)
    provider, sent = _cursor(tmp_path, monkeypatch)

    usage = provider.fetch()

    assert sent == []
    assert usage.status == ProviderStatus.UNAUTHENTICATED
    assert usage.error_message == SEALED_MESSAGE


def test_cursor_one_sealed_value_seals_the_whole_editor_login(tmp_path, monkeypatch):
    # A readable access token next to a sealed refresh token is not used
    # alone: a refresh would then be written back unsealed.
    _cursor_database(tmp_path, _jwt(NOW - timedelta(minutes=1)), SEALED_REFRESH)
    provider, sent = _cursor(tmp_path, monkeypatch)

    usage = provider.fetch()

    assert sent == []
    assert usage.error_message == SEALED_MESSAGE


def test_cursor_sealed_editor_login_falls_back_to_the_cli_keyring_login(tmp_path, monkeypatch):
    _cursor_database(tmp_path, SEALED_ACCESS, SEALED_REFRESH)
    cli_access = _jwt(NOW + timedelta(days=1))
    provider, sent = _cursor(tmp_path, monkeypatch, {
        "cursor-access-token": cli_access,
        "cursor-refresh-token": "sanitized-cli-refresh",
    })

    usage = provider.fetch()

    assert usage.status == ProviderStatus.OK
    assert {url for url, _, _ in sent} == {CURSOR_USAGE_URL, CURSOR_PLAN_URL}
    assert all("cursor-safe-storage" not in body + headers for _, body, headers in sent)
    assert all(f"Bearer {cli_access}" in headers for _, _, headers in sent)


def test_cursor_sealed_keyring_values_are_never_sent_either(tmp_path, monkeypatch):
    provider, sent = _cursor(tmp_path, monkeypatch, {
        "cursor-access-token": SEALED_ACCESS,
        "cursor-refresh-token": SEALED_REFRESH,
    })

    usage = provider.fetch()

    assert sent == []
    assert usage.status == ProviderStatus.UNAUTHENTICATED
    assert usage.error_message == SEALED_MESSAGE
