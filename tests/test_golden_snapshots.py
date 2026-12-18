"""Task 028 R0: byte-exact `--json` snapshots per provider and scenario.

Each scenario drives a real provider (its own auth store reading files under
tmp_path) through `collect_snapshot`, with fake HTTP, a fake `secret-tool`,
and a fixed clock. The output is serialized exactly like `cli.py` prints it
and compared byte for byte with tests/fixtures/golden/<name>.json.

These files are the safety net for the planned core rewrite: a change in
them is a change in the schema v2 contract the widget and the app read.
Regenerate (only for an intended contract change, and say so in review):
HW_UPDATE_GOLDEN=1 pytest tests/test_golden_snapshots.py
"""

import base64
import json
import os
import sqlite3
import subprocess
from datetime import datetime, timedelta, timezone

import pytest

from conftest import fixture
from hearthwire.core import snapshot as snapshot_module
from hearthwire.core.auth import ClaudeAuthStore, CodexAuthStore, SecretToolStore
from hearthwire.core.environment import LoginShellEnvironment
from hearthwire.core.http import HttpResponse
from hearthwire.core.snapshot import collect_snapshot
from hearthwire.providers.antigravity import (
    CLOUD_BASES,
    MODELS_PATH,
    PLAN_PATH,
    REFRESH_URL as ANTIGRAVITY_REFRESH_URL,
    SUMMARY_PATH,
    AntigravityAuthStore,
    AntigravityOAuthClientStore,
    AntigravityProvider,
)
from hearthwire.providers.claude import ClaudeProvider
from hearthwire.providers.codex import CodexProvider
from hearthwire.providers.cursor import (
    ACCESS_KEY,
    MEMBERSHIP_KEY,
    PLAN_URL as CURSOR_PLAN_URL,
    REFRESH_KEY,
    REFRESH_URL as CURSOR_REFRESH_URL,
    CursorAuthStore,
    CursorProvider,
)
from hearthwire.providers.devin import DevinAuthStore, DevinProvider
from hearthwire.providers.grok import SETTINGS_URL, GrokAuthStore, GrokProvider


NOW = datetime(2027, 1, 15, tzinfo=timezone.utc)
GOLDEN = fixture("golden")
DAILY, PROD = CLOUD_BASES


def _reply(body, status=200, headers=None):
    raw = body if isinstance(body, bytes) else json.dumps(body).encode()
    return HttpResponse(
        status=status,
        body=raw,
        headers={key.lower(): value for key, value in (headers or {}).items()},
    )


THROTTLED = _reply({}, 429, {"Retry-After": "120"})
DOWN = _reply({}, 503)
REJECTED = _reply({}, 401)


def _jwt(expires_at):
    def segment(value):
        raw = json.dumps(value, separators=(",", ":")).encode()
        return base64.urlsafe_b64encode(raw).decode().rstrip("=")

    return f"{segment({'alg': 'none'})}.{segment({'exp': int(expires_at.timestamp())})}."


def _environment(**values):
    return LoginShellEnvironment(environ={"PATH": "/usr/bin", **values})


def _replies(sequence):
    """A fake transport that answers each call with the next reply."""
    pending = list(sequence)

    def send(*args, **kwargs):
        reply = pending.pop(0)
        if isinstance(reply, Exception):
            raise reply
        return reply

    return send


def _no_network(*args, **kwargs):
    raise AssertionError("no request may be sent")


# --- Devin -----------------------------------------------------------------

DEVIN_STATUS = {
    "userStatus": {
        "planStatus": {
            "dailyQuotaRemainingPercent": 90,
            "weeklyQuotaRemainingPercent": 55.5,
            "dailyQuotaResetAtUnix": 1_800_000_000,
            "weeklyQuotaResetAtUnix": 1_800_100_000,
            "planInfo": {"planName": "Teams", "hideDailyQuota": False},
        }
    }
}


def _devin(tmp_path, replies):
    data = tmp_path / "data"
    path = data / "devin" / "credentials.toml"
    path.parent.mkdir(parents=True)
    path.write_text('windsurf_api_key = "golden-devin-key"\n', encoding="utf-8")
    store = DevinAuthStore(_environment(
        XDG_DATA_HOME=str(data),
        XDG_CONFIG_HOME=str(tmp_path / "config"),
    ))
    return DevinProvider(auth_store=store, poster=_replies(replies), now=lambda: NOW)


# --- Grok ------------------------------------------------------------------

GROK_USAGE = {
    "config": {
        "currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY", "end": "2027-02-01T00:00:00Z"},
        "creditUsagePercent": 36,
    }
}
GROK_PLAN = {"subscription_tier_display": "SuperGrok"}


def _grok(tmp_path, monkeypatch, usage_replies, refresh_replies=()):
    home = tmp_path / "home"
    (home / ".grok").mkdir(parents=True)
    (home / ".grok" / "auth.json").write_text(json.dumps({
        "user::golden-client": {
            "key": "golden-grok-access",
            "refresh_token": "golden-grok-refresh",
            "expires_at": "2027-01-16T00:00:00+00:00",
        }
    }), encoding="utf-8")
    monkeypatch.setenv("HOME", str(home))
    usage = _replies(usage_replies)

    def getter(url, headers, timeout=15.0):
        if url == SETTINGS_URL:
            return _reply(GROK_PLAN)
        return usage()

    return GrokProvider(
        auth_store=GrokAuthStore(_environment(), now=lambda: NOW),
        getter=getter,
        form_poster=_replies(refresh_replies) if refresh_replies else _no_network,
        now=lambda: NOW,
    )


# --- Cursor ----------------------------------------------------------------

CURSOR_USAGE = {
    "enabled": True,
    "billingCycleEnd": "2027-02-01T00:00:00Z",
    "planUsage": {"totalPercentUsed": 25, "autoPercentUsed": 30.5, "apiPercentUsed": 40},
}


def _cursor(tmp_path, monkeypatch, usage_replies, access=None, refresh_replies=()):
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    path = tmp_path / "config" / "Cursor" / "User" / "globalStorage" / "state.vscdb"
    path.parent.mkdir(parents=True)
    with sqlite3.connect(path) as connection:
        connection.execute("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT)")
        connection.executemany("INSERT INTO ItemTable (key, value) VALUES (?, ?)", [
            (ACCESS_KEY, access or _jwt(NOW + timedelta(days=1))),
            (REFRESH_KEY, "golden-cursor-refresh"),
            (MEMBERSHIP_KEY, "pro"),
        ])
    usage = _replies(usage_replies)
    refresh = _replies(refresh_replies) if refresh_replies else _no_network

    def poster(url, body, headers, timeout=15.0):
        if url == CURSOR_REFRESH_URL:
            return refresh()
        if url == CURSOR_PLAN_URL:
            return _reply({"planInfo": {"planName": "Pro"}})
        return usage()

    store = CursorAuthStore(
        _environment(XDG_CONFIG_HOME=str(tmp_path / "config")),
        secret_store=SecretToolStore(executable=""),
        now=lambda: NOW,
    )
    return CursorProvider(auth_store=store, poster=poster, now=lambda: NOW)


# --- Antigravity -----------------------------------------------------------

ANTIGRAVITY_SUMMARY = {
    "response": {
        "groups": [{
            "buckets": [
                {"bucketId": "gemini-5h", "remainingFraction": 0.7, "resetTime": "2027-01-15T05:00:00Z"},
                {"bucketId": "gemini-weekly", "remainingFraction": 0.81},
                {"bucketId": "3p-5h", "remainingFraction": 0.6},
                {"bucketId": "3p-weekly", "remainingFraction": 0.5},
            ]
        }]
    }
}
ANTIGRAVITY_PLAN = {"paidTier": {"name": "g1-pro-tier"}}


def _fake_secret_tool(value):
    def runner(argv, **kwargs):
        assert argv[1] == "lookup", "the golden tests only read the keyring"
        return subprocess.CompletedProcess(argv, 0, stdout=value, stderr="")

    return SecretToolStore(executable="secret-tool", runner=runner)


def _antigravity(tmp_path, routes, refresh_replies=()):
    """routes maps a full URL to a list of replies, consumed in order."""
    keyring = json.dumps({
        "access_token": "golden-antigravity-access",
        "refresh_token": "golden-antigravity-refresh",
        "expiry": "2027-01-16T00:00:00Z",
    })
    store = AntigravityAuthStore(
        _environment(XDG_CACHE_HOME=str(tmp_path / "cache")),
        secret_store=_fake_secret_tool(keyring),
        now=lambda: NOW,
    )
    bundle = tmp_path / "main.js"
    bundle.write_text(
        'module="platform/cloudCode/common/oauthClient.js";'
        'client="123-golden.apps.googleusercontent.com",secret="golden-public-client-value"',
        encoding="utf-8",
    )
    pending = {url: list(replies) for url, replies in routes.items()}

    def post_json(url, body, headers, timeout=15.0):
        replies = pending.get(url)
        return replies.pop(0) if replies else _reply({}, 404)

    return AntigravityProvider(
        auth_store=store,
        oauth_client_store=AntigravityOAuthClientStore(paths=(bundle,)),
        json_poster=post_json,
        form_poster=_replies(refresh_replies) if refresh_replies else _no_network,
        now=lambda: NOW,
    )


# --- Claude ----------------------------------------------------------------

def _claude(tmp_path, usage_replies, refresh_replies=()):
    config = tmp_path / "claude"
    config.mkdir()
    (config / ".credentials.json").write_text(
        fixture("claude_credentials.json").read_text(encoding="utf-8"), encoding="utf-8",
    )
    store = ClaudeAuthStore(_environment(CLAUDE_CONFIG_DIR=str(config)))
    return ClaudeProvider(
        creds=store.load(),
        auth_store=store,
        getter=_replies(usage_replies),
        json_poster=_replies(refresh_replies) if refresh_replies else _no_network,
        now=lambda: NOW,
    )


def _claude_usage():
    return _reply(json.loads(fixture("claude_usage.json").read_text(encoding="utf-8")))


# --- Codex -----------------------------------------------------------------

def _codex(tmp_path, usage_replies, refresh_replies=()):
    home = tmp_path / "codex"
    home.mkdir()
    document = json.loads(fixture("codex_auth.json").read_text(encoding="utf-8"))
    document["last_refresh"] = "2027-01-14T00:00:00Z"  # recent: no early refresh
    (home / "auth.json").write_text(json.dumps(document), encoding="utf-8")
    store = CodexAuthStore(
        _environment(CODEX_HOME=str(home)),
        secret_store=SecretToolStore(executable=""),
        now=lambda: NOW,
    )
    return CodexProvider(
        creds=store.load_file_candidates(),
        auth_store=store,
        getter=_replies(usage_replies),
        form_poster=_replies(refresh_replies) if refresh_replies else _no_network,
        now=lambda: NOW,
    )


def _codex_usage():
    return _reply(json.loads(fixture("codex_usage.json").read_text(encoding="utf-8")))


SCENARIOS = {
    "devin_ok": lambda t, m: _devin(t, [_reply(DEVIN_STATUS)]),
    "devin_unauthenticated": lambda t, m: _devin(t, [REJECTED]),
    "devin_rate_limited": lambda t, m: _devin(t, [THROTTLED]),
    "devin_server_error": lambda t, m: _devin(t, [DOWN]),
    "devin_schema_changed": lambda t, m: _devin(t, [_reply({"userStatus": "gone"})]),
    "devin_unreachable": lambda t, m: _devin(t, [OSError("offline")]),

    "grok_ok": lambda t, m: _grok(t, m, [_reply(GROK_USAGE)]),
    "grok_refresh_ok": lambda t, m: _grok(
        t, m, [REJECTED, _reply(GROK_USAGE)],
        [_reply({"access_token": "golden-grok-new", "refresh_token": "golden-grok-r2", "expires_in": 3600})],
    ),
    "grok_rate_limited": lambda t, m: _grok(t, m, [THROTTLED]),
    "grok_server_error": lambda t, m: _grok(t, m, [DOWN]),
    "grok_schema_changed": lambda t, m: _grok(t, m, [_reply({"config": {}})]),
    "grok_missing_percent": lambda t, m: _grok(t, m, [_reply({
        "config": {"currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY", "end": "2027-02-01T00:00:00Z"}},
    })]),

    "cursor_ok": lambda t, m: _cursor(t, m, [_reply(CURSOR_USAGE)]),
    "cursor_refresh_ok": lambda t, m: _cursor(
        t, m, [_reply(CURSOR_USAGE)],
        access=_jwt(NOW - timedelta(minutes=1)),
        refresh_replies=[_reply({"access_token": _jwt(NOW + timedelta(days=1))})],
    ),
    "cursor_rate_limited": lambda t, m: _cursor(t, m, [THROTTLED]),
    "cursor_server_error": lambda t, m: _cursor(t, m, [DOWN]),
    "cursor_schema_changed": lambda t, m: _cursor(t, m, [_reply({"enabled": True})]),

    "antigravity_ok": lambda t, m: _antigravity(t, {
        DAILY + SUMMARY_PATH: [_reply(ANTIGRAVITY_SUMMARY)],
        DAILY + PLAN_PATH: [_reply(ANTIGRAVITY_PLAN)],
    }),
    "antigravity_refresh_ok": lambda t, m: _antigravity(t, {
        DAILY + SUMMARY_PATH: [REJECTED, _reply(ANTIGRAVITY_SUMMARY)],
        DAILY + PLAN_PATH: [_reply(ANTIGRAVITY_PLAN)],
    }, [_reply({"access_token": "golden-antigravity-new", "expires_in": 3600})]),
    "antigravity_rate_limited": lambda t, m: _antigravity(t, {
        DAILY + SUMMARY_PATH: [THROTTLED],
        PROD + SUMMARY_PATH: [THROTTLED],
    }),
    "antigravity_server_error": lambda t, m: _antigravity(t, {
        DAILY + SUMMARY_PATH: [DOWN], PROD + SUMMARY_PATH: [DOWN],
        DAILY + PLAN_PATH: [DOWN], PROD + PLAN_PATH: [DOWN],
        DAILY + MODELS_PATH: [DOWN], PROD + MODELS_PATH: [DOWN],
    }),
    "antigravity_schema_changed": lambda t, m: _antigravity(t, {
        DAILY + SUMMARY_PATH: [_reply({"response": {"groups": []}})],
        DAILY + PLAN_PATH: [_reply(ANTIGRAVITY_PLAN)],
        DAILY + MODELS_PATH: [_reply({"models": []})],
    }),

    "claude_ok": lambda t, m: _claude(t, [_claude_usage()]),
    "claude_refresh_ok": lambda t, m: _claude(
        t, [REJECTED, _claude_usage()],
        [_reply({"access_token": "golden-claude-new", "refresh_token": "golden-claude-r2", "expires_in": 3600})],
    ),
    "claude_rate_limited": lambda t, m: _claude(t, [THROTTLED]),
    "claude_server_error": lambda t, m: _claude(t, [DOWN]),
    "claude_schema_changed": lambda t, m: _claude(t, [_reply([])]),

    "codex_ok": lambda t, m: _codex(t, [_codex_usage()]),
    "codex_refresh_ok": lambda t, m: _codex(
        t, [REJECTED, _codex_usage()],
        [_reply({"access_token": "golden-codex-new", "refresh_token": "golden-codex-r2"})],
    ),
    "codex_rate_limited": lambda t, m: _codex(t, [THROTTLED]),
    "codex_server_error": lambda t, m: _codex(t, [DOWN]),
    "codex_schema_changed": lambda t, m: _codex(t, [_reply(b"not json")]),
}


def _cli_bytes(provider, monkeypatch) -> str:
    """The exact text `python3 -m hearthwire --json` prints for this provider."""
    monkeypatch.setattr(snapshot_module, "_utc_now", lambda: NOW)  # the clock
    payload = collect_snapshot(providers=[provider])
    return json.dumps(payload, ensure_ascii=False, separators=(",", ":")) + "\n"


@pytest.mark.parametrize("name", sorted(SCENARIOS))
def test_snapshot_bytes_match_golden_file(name, tmp_path, monkeypatch):
    provider = SCENARIOS[name](tmp_path, monkeypatch)
    actual = _cli_bytes(provider, monkeypatch)
    path = GOLDEN / f"{name}.json"
    if os.environ.get("HW_UPDATE_GOLDEN") == "1":
        path.parent.mkdir(exist_ok=True)
        path.write_text(actual, encoding="utf-8")
    assert path.read_text(encoding="utf-8") == actual


def test_every_golden_file_has_a_scenario():
    assert sorted(path.stem for path in GOLDEN.glob("*.json")) == sorted(SCENARIOS)


def test_golden_files_hold_no_test_credentials():
    for path in GOLDEN.glob("*.json"):
        text = path.read_text(encoding="utf-8")
        assert "golden-" not in text and "acc-123" not in text and "cx-acc" not in text, path.name
