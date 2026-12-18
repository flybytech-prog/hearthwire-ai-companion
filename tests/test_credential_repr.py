"""Task 028 R2: credential objects never show a secret in repr, str or an f-string.

A future log line or a failing assertion diff would otherwise print tokens.
"""

from datetime import datetime, timezone
from pathlib import Path

import pytest

from hearthwire.core.auth import ClaudeCredentials, CodexCredentials, FileCredentialSource
from hearthwire.providers.antigravity import AntigravityCredentials, AntigravityOAuthClient
from hearthwire.providers.cursor import CursorCredentialSource, CursorCredentials
from hearthwire.providers.devin import DevinCredentials
from hearthwire.providers.grok import GrokCredentials


SECRET = "SENTINEL-not-for-output"


def _credentials():
    return [
        ClaudeCredentials(
            access_token=SECRET + "-access",
            refresh_token=SECRET + "-refresh",
            expires_at_ms=1.0,
            subscription_type="max",
            rate_limit_tier="default",
        ),
        CodexCredentials(
            access_token=SECRET + "-access",
            refresh_token=SECRET + "-refresh",
            id_token=SECRET + "-id",
            account_id=SECRET + "-account",
            api_key=SECRET + "-key",
            source=FileCredentialSource(Path("/nonexistent/auth.json")),
        ),
        CursorCredentials(
            SECRET + "-access",
            SECRET + "-refresh",
            CursorCredentialSource("secret_service", expected_access_token=SECRET + "-expected"),
        ),
        GrokCredentials(
            document={"user::id": {"key": SECRET + "-doc"}},
            entry_key="user::id",
            entry={"key": SECRET + "-entry", "refresh_token": SECRET + "-refresh"},
            token=SECRET + "-token",
            path=Path("/nonexistent/auth.json"),
            raw_text=SECRET + "-raw",
        ),
        DevinCredentials(SECRET + "-key", "https://example.test"),
        AntigravityCredentials(
            SECRET + "-access",
            SECRET + "-refresh",
            datetime(2027, 1, 15, tzinfo=timezone.utc),
        ),
        AntigravityOAuthClient("123-example.apps.googleusercontent.com", SECRET + "-client"),
    ]


@pytest.mark.parametrize("credentials", _credentials(), ids=lambda item: type(item).__name__)
def test_credentials_render_without_secrets(credentials):
    for text in (repr(credentials), str(credentials), f"{credentials}", f"{credentials!r}"):
        assert "SENTINEL" not in text
    assert type(credentials).__name__ in repr(credentials)


def test_hidden_fields_still_compare():
    # Devin de-duplicates candidates by equality; repr=False must keep compare.
    assert DevinCredentials("a") != DevinCredentials("b")
    assert DevinCredentials("a") == DevinCredentials("a")


def test_http_response_repr_hides_body_and_headers():
    from hearthwire.core.http import HttpResponse

    response = HttpResponse(
        status=200,
        body=('{"access_token":"' + SECRET + '-body"}').encode(),
        headers={"set-cookie": "sid=" + SECRET + "-cookie"},
    )
    for text in (repr(response), str(response), f"{response}", f"{response!r}"):
        assert "SENTINEL" not in text
        assert "200" in text
