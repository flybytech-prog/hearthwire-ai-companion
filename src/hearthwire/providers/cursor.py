from __future__ import annotations

from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Callable, Optional

from ..core.auth import SecretToolStore
from ..core.environment import LoginShellEnvironment
from ..core.http import HttpResponse, http_post_json
from ..core.model import FailureKind, ProviderStatus, ProviderUsage, UsageWindow
from ..core.parsing import jwt_expiration, jwt_payload, non_empty, number, provider_datetime, retry_datetime
from ..core.sqlite_store import SQLiteStateStore
from .base import errored, rate_limited, unauthenticated


PROVIDER_ID = "cursor"
DISPLAY = "Cursor"
ICON = "provider-cursor.svg"
USAGE_URL = "https://api2.cursor.sh/aiserver.v1.DashboardService/GetCurrentPeriodUsage"
PLAN_URL = "https://api2.cursor.sh/aiserver.v1.DashboardService/GetPlanInfo"
REFRESH_URL = "https://api2.cursor.sh/oauth/token"
CLIENT_ID = "KbZUR41cY7W6zRSdpSUJ7I7mLYBKOCmB"

ACCESS_KEY = "cursorAuth/accessToken"
REFRESH_KEY = "cursorAuth/refreshToken"
MEMBERSHIP_KEY = "cursorAuth/stripeMembershipType"
ACCESS_SERVICE = "cursor-access-token"
REFRESH_SERVICE = "cursor-refresh-token"

# Cursor 3.27 and later store the editor's tokens as `cursor-safe-storage:v1:`
# followed by ciphertext from Electron's safe storage, whose key belongs to
# Cursor alone. A sealed value is a sign-in that can't be read, not a token,
# so it is never sent anywhere (no Bearer, no refresh). From
# burakgon/ai-usage-kde-widget #4 (MIT).
SEALED_VALUE_PREFIX = "cursor-safe-storage:"
SEALED_MESSAGE = (
    "Cursor's editor sign-in is encrypted and can't be read. "
    "Signing in to the Cursor CLI (`agent login`) may help."
)


def is_sealed(value: Optional[str]) -> bool:
    return bool(value) and value.startswith(SEALED_VALUE_PREFIX)


@dataclass(frozen=True)
class SealedLogin:
    """Cursor is signed in, but only with sealed values and no readable login."""


@dataclass(frozen=True)
class CursorCredentialSource:
    kind: str
    path: Optional[Path] = None
    expected_access_token: Optional[str] = field(default=None, repr=False)


@dataclass
class CursorCredentials:
    access_token: Optional[str] = field(repr=False)
    refresh_token: Optional[str] = field(repr=False)
    source: CursorCredentialSource


class CursorAuthStore:
    def __init__(
        self,
        environment: Optional[LoginShellEnvironment] = None,
        sqlite_store: Optional[SQLiteStateStore] = None,
        secret_store: Optional[SecretToolStore] = None,
        now: Optional[Callable[[], datetime]] = None,
    ):
        self.environment = environment or LoginShellEnvironment()
        self.sqlite = sqlite_store or SQLiteStateStore()
        self.secrets = secret_store or SecretToolStore()
        self._now = now or (lambda: datetime.now(timezone.utc))

    def database_paths(self) -> list[Path]:
        configured = self.environment.value("XDG_CONFIG_HOME")
        config = Path(configured).expanduser() if configured else Path.home() / ".config"
        return [
            config / "Cursor" / "User" / "globalStorage" / "state.vscdb",
            Path.home() / ".cursor" / "User" / "globalStorage" / "state.vscdb",
        ]

    def load(self) -> CursorCredentials | SealedLogin | None:
        keychain_access = non_empty(self.secrets.lookup(ACCESS_SERVICE))
        keychain_refresh = non_empty(self.secrets.lookup(REFRESH_SERVICE))
        # One sealed value seals the whole login: the other is not used alone,
        # or a refreshed token would be written back unsealed beside it.
        sealed = is_sealed(keychain_access) or is_sealed(keychain_refresh)
        if sealed:
            keychain_access = keychain_refresh = None
        for path in self.database_paths():
            sqlite_access = non_empty(self.sqlite.read(path, ACCESS_KEY))
            sqlite_refresh = non_empty(self.sqlite.read(path, REFRESH_KEY))
            if sqlite_access is None and sqlite_refresh is None:
                continue
            if is_sealed(sqlite_access) or is_sealed(sqlite_refresh):
                # The editor's sign-in; a readable keychain (CLI) login wins.
                sealed = True
                break
            membership = (self.sqlite.read(path, MEMBERSHIP_KEY) or "").lower()
            sqlite_subject = self._subject(sqlite_access)
            keychain_subject = self._subject(keychain_access)
            if (
                membership == "free"
                and sqlite_subject
                and keychain_subject
                and sqlite_subject != keychain_subject
                and (keychain_access or keychain_refresh)
            ):
                return CursorCredentials(
                    keychain_access,
                    keychain_refresh,
                    CursorCredentialSource(
                        "secret_service",
                        expected_access_token=keychain_access,
                    ),
                )
            return CursorCredentials(
                sqlite_access,
                sqlite_refresh,
                CursorCredentialSource("sqlite", path, sqlite_access),
            )
        if keychain_access or keychain_refresh:
            return CursorCredentials(
                keychain_access,
                keychain_refresh,
                CursorCredentialSource(
                    "secret_service",
                    expected_access_token=keychain_access,
                ),
            )
        return SealedLogin() if sealed else None

    def needs_refresh(self, access_token: Optional[str]) -> bool:
        expiration = jwt_expiration(access_token or "")
        return expiration is None or (expiration - self._utc_now()).total_seconds() <= 300

    def is_expired(self, access_token: Optional[str]) -> bool:
        """True unless the token is a JWT whose expiry is still in the future."""
        expiration = jwt_expiration(access_token or "")
        return expiration is None or self._utc_now() >= expiration

    def save_access_token(self, credentials: CursorCredentials, token: str) -> bool:
        source = credentials.source
        if source.kind == "sqlite" and source.path is not None:
            return self.sqlite.compare_and_swap(
                source.path,
                ACCESS_KEY,
                expected=source.expected_access_token,
                value=token,
            )
        if source.kind == "secret_service":
            current = non_empty(self.secrets.lookup(ACCESS_SERVICE))
            return (
                current == source.expected_access_token
                and self.secrets.store(
                    ACCESS_SERVICE,
                    None,
                    token,
                    label="Cursor access token",
                )
            )
        return False

    @staticmethod
    def _subject(token: Optional[str]) -> Optional[str]:
        body = jwt_payload(token or "")
        return non_empty(body.get("sub")) if body else None

    def _utc_now(self) -> datetime:
        value = self._now()
        return (
            value.replace(tzinfo=timezone.utc)
            if value.tzinfo is None
            else value.astimezone(timezone.utc)
        )


class CursorProvider:
    id = PROVIDER_ID
    display_name = DISPLAY

    def __init__(
        self,
        auth_store: Optional[CursorAuthStore] = None,
        poster: Callable[..., HttpResponse] = http_post_json,
        now: Optional[Callable[[], datetime]] = None,
    ):
        self._now = now or (lambda: datetime.now(timezone.utc))
        self._auth = auth_store or CursorAuthStore(now=self._now)
        self._post = poster
        # Refresh tokens this instance already sent, mapped to the failure that
        # send produced (None on success). Memory only; never sent twice.
        self._sent_refresh_tokens: dict[str, Optional[ProviderUsage]] = {}

    def is_configured(self) -> bool:
        return isinstance(self._auth.load(), CursorCredentials)

    def fetch(self) -> ProviderUsage:
        credentials = self._auth.load()
        if isinstance(credentials, SealedLogin):
            return unauthenticated(PROVIDER_ID, DISPLAY, ICON, SEALED_MESSAGE)
        if credentials is None:
            return unauthenticated(
                PROVIDER_ID, DISPLAY, ICON,
                "Not logged in. Sign in through Cursor.",
            )
        if self._auth.needs_refresh(credentials.access_token):
            failure = self._refresh(credentials)
            if failure is not None and (
                failure.failure_kind == FailureKind.STORAGE
                or self._auth.is_expired(credentials.access_token)
            ):
                return failure
            # Otherwise the access token is still valid: an early refresh that
            # failed (outage, throttle, or refused grant) is not fatal. A
            # rejected usage request then reports the memoized failure.
        token = non_empty(credentials.access_token)
        if token is None:
            return unauthenticated(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor session expired. Sign in again.",
            )
        response = self._request(USAGE_URL, token)
        if isinstance(response, ProviderUsage):
            return response
        if response.status in (401, 403):
            failure = self._refresh(credentials)
            if failure is not None:
                return failure
            token = credentials.access_token or ""
            response = self._request(USAGE_URL, token)
            if isinstance(response, ProviderUsage):
                return response
        if response.status in (401, 403):
            return unauthenticated(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor session expired. Sign in again.",
            )
        if response.status == 429:
            return rate_limited(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor is rate limited. Try again later.",
                retry_datetime(response.header("retry-after"), self._utc_now()),
            )
        plan = self._request(PLAN_URL, token)
        plan_response = plan if isinstance(plan, HttpResponse) else None
        return self.map(response, plan_response, self._utc_now())

    def _request(self, url: str, token: str) -> HttpResponse | ProviderUsage:
        try:
            return self._post(
                url,
                {},
                {
                    "Authorization": f"Bearer {token}",
                    "Connect-Protocol-Version": "1",
                },
            )
        except Exception:
            return errored(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor could not be reached.",
                FailureKind.TRANSIENT,
            )

    def _refresh(self, credentials: CursorCredentials) -> Optional[ProviderUsage]:
        refresh_token = non_empty(credentials.refresh_token)
        if refresh_token is None:
            return unauthenticated(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor session expired. Sign in again.",
            )
        if refresh_token in self._sent_refresh_tokens:
            return self._sent_refresh_tokens[refresh_token]
        failure = self._send_refresh(credentials, refresh_token)
        self._sent_refresh_tokens[refresh_token] = failure
        return failure

    def _send_refresh(
        self,
        credentials: CursorCredentials,
        refresh_token: str,
    ) -> Optional[ProviderUsage]:
        try:
            response = self._post(
                REFRESH_URL,
                {
                    "grant_type": "refresh_token",
                    "client_id": CLIENT_ID,
                    "refresh_token": refresh_token,
                },
                {},
            )
        except Exception:
            return errored(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor could not refresh its session.",
                FailureKind.TRANSIENT,
            )
        # An outage or throttle at the token endpoint says nothing about the
        # session itself, so it must not be reported as a sign-out.
        if response.status == 429:
            return rate_limited(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor is rate limited. Try again later.",
                retry_datetime(response.header("retry-after"), self._utc_now()),
            )
        if response.status >= 500:
            return errored(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor could not refresh its session.",
                FailureKind.TRANSIENT,
            )
        try:
            body = response.json()
        except (ValueError, UnicodeDecodeError):
            body = None
        token = non_empty(body.get("access_token")) if isinstance(body, dict) else None
        if (
            not 200 <= response.status < 300
            or not token
            or (isinstance(body, dict) and body.get("shouldLogout") is True)
        ):
            return unauthenticated(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor session expired. Sign in again.",
            )
        if not self._auth.save_access_token(credentials, token):
            return errored(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor session could not be saved.",
                FailureKind.STORAGE,
            )
        credentials.access_token = token
        credentials.source = CursorCredentialSource(
            credentials.source.kind,
            credentials.source.path,
            token,
        )
        return None

    @staticmethod
    def map(
        usage: HttpResponse,
        plan_response: Optional[HttpResponse],
        now: datetime,
    ) -> ProviderUsage:
        if not 200 <= usage.status < 300:
            return errored(
                PROVIDER_ID, DISPLAY, ICON,
                f"Cursor usage request failed ({usage.status}).",
                FailureKind.TRANSIENT if usage.status >= 500 else FailureKind.INVALID_RESPONSE,
            )
        try:
            body = usage.json()
        except (ValueError, UnicodeDecodeError):
            body = None
        plan_usage = body.get("planUsage") if isinstance(body, dict) else None
        if isinstance(body, dict) and body.get("enabled") is False:
            return unauthenticated(
                PROVIDER_ID, DISPLAY, ICON,
                "No active Cursor subscription.",
            )
        if not isinstance(plan_usage, dict):
            return errored(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor quota response changed.",
                FailureKind.INVALID_RESPONSE,
            )
        reset = provider_datetime(body.get("billingCycleEnd"))
        values: list[tuple[str, str, Optional[float]]] = [
            ("total_usage", "Total Usage", number(plan_usage.get("totalPercentUsed"))),
            ("auto_usage", "Auto Usage", number(plan_usage.get("autoPercentUsed"))),
            ("api_usage", "API Usage", number(plan_usage.get("apiPercentUsed"))),
        ]
        if values[0][2] is None:
            limit = number(plan_usage.get("limit"))
            if limit is not None and limit > 0:
                spent = number(plan_usage.get("totalSpend"))
                if spent is None:
                    remaining = number(plan_usage.get("remaining"))
                    spent = limit - (remaining if remaining is not None else limit)
                values[0] = ("total_usage", "Total Usage", spent / limit * 100)
        windows = [
            UsageWindow(caption, kind, min(max(value, 0), 100), reset)
            for kind, caption, value in values
            if value is not None
        ]
        if not windows:
            return errored(
                PROVIDER_ID, DISPLAY, ICON,
                "Cursor quota response changed.",
                FailureKind.INVALID_RESPONSE,
            )
        plan = None
        if plan_response is not None and 200 <= plan_response.status < 300:
            try:
                plan_body = plan_response.json()
                info = plan_body.get("planInfo") if isinstance(plan_body, dict) else None
                plan = non_empty(info.get("planName")) if isinstance(info, dict) else None
            except (ValueError, UnicodeDecodeError):
                pass
        return ProviderUsage(
            provider_id=PROVIDER_ID,
            display_name=DISPLAY,
            icon=ICON,
            plan=plan,
            status=ProviderStatus.OK,
            error_message=None,
            windows=windows,
            last_updated=now,
        )

    def _utc_now(self) -> datetime:
        value = self._now()
        return (
            value.replace(tzinfo=timezone.utc)
            if value.tzinfo is None
            else value.astimezone(timezone.utc)
        )
