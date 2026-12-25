//! Claude Code (1.x `providers/claude.py`, `core/auth.py` `ClaudeAuthStore`).
//!
//! - Sign-in: `<home>/.credentials.json` (`claudeAiOauth`), read with
//!   `hw_core::foreign::read` (another tool's file: links followed as 1.x, never
//!   chmodded, never written unless a refresh is on).
//! - Usage: `GET https://api.anthropic.com/api/oauth/usage`, the 1.x headers.
//! - Read-only by default (plan Q4): an expired sign-in, or a token the server refuses, is
//!   `paused` (the vocabulary's `PAUSED` sentence), with no request where the expiry
//!   already passed. With `--refresh=claude`: the 1.x refresh under Claude Code's own
//!   lock (`refresh.rs`), fail closed; a skipped refresh (no safe lock) falls back to the
//!   read-only rule (037 decision 5).
//! - Read pacing (task 030): at most one read per 15 minutes per account for all runs,
//!   consecutive 429s back off 5 minutes doubling up to an hour.
//! - The 1.3.1 fixes kept: the organisation block (a 403 naming
//!   `oauth_not_allowed_for_organization` spends no refresh token), the usage scope check,
//!   one clamp rule (B7), never sending a refresh token twice, the storage failure after a
//!   spent token, the strict "invalid refreshed token" checks (non-finite expiry).

use hw_contract::catalog::{MetricId, ProviderId};
use hw_contract::time::Timestamp;
use hw_contract::vocab::{FailureKind, Message};
use hw_core::foreign;
use hw_core::secret::Secret;
use hw_core::transport::{HostSet, Reply, Request, Target};
use serde_json::{Map, Value};

use crate::base::{
    NetWords, Reading, StatusClass, classify_status, json_object, net_failure, spend,
    status_failure, window,
};
use crate::ctx::{AccountHome, Context, Plan, SignIn};
use crate::ojson;
use crate::pacing;
use crate::parse::{
    cents_to_dollars, json_or_hex, micros, non_empty, number, provider_datetime, retry_datetime,
    title_case,
};
use crate::refresh::{self, LockFail, Posted, Stop};

pub const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
pub const REFRESH_URL: &str = "https://platform.claude.com/v1/oauth/token";
pub const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
pub const REQUIRED_USAGE_SCOPE: &str = "user:profile";
pub const REFRESH_SCOPES: &str =
    "user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";
pub const CLAUDE_CODE_VERSION: &str = "2.1.69";
pub const CREDENTIALS_FILE: &str = ".credentials.json";
const ORGANIZATION_BLOCK_CODE: &str = "oauth_not_allowed_for_organization";
const FIVE_MIN_MS: f64 = 5.0 * 60.0 * 1000.0;

pub const HOSTS: HostSet = HostSet {
    owner: "claude",
    hosts: &["api.anthropic.com", "platform.claude.com"],
};

const WORDS: NetWords = NetWords {
    who: "Claude",
    unreachable: "Claude could not be reached.",
    unreadable: "Claude returned unreadable usage data.",
};
const NOT_LOGGED_IN: &str = "Not logged in. Run `claude` to authenticate.";
const RELOGIN: &str = "Re-login for live usage. Run `claude` and sign in again.";
const TOKEN_EXPIRED: &str = "Token expired. Run `claude` to log in again.";
const SESSION_EXPIRED: &str = "Session expired. Run `claude` to log in again.";
const RATE_LIMITED: &str = "Claude is rate limited. Try again later.";
const INVALID_TOKEN: &str = "Claude returned an invalid refreshed token.";
const NOT_UPDATED: &str = "Claude Code credentials could not be updated.";
const BEING_READ: &str = "Claude Code is being read by another process. Try again shortly.";
const BEING_REFRESHED: &str =
    "Claude Code is being refreshed by another process. Try again shortly.";
const ORG_BLOCK: &str = "Your Claude organization doesn't allow OAuth sign-ins, so its usage can't be read. Signing in again won't change this.";

/// Task 030 pacing: 15 min between reads, 5 min first backoff, at most an hour.
pub const PACING: pacing::Rules = pacing::Rules {
    interval_us: 15 * 60 * 1_000_000,
    first_backoff_us: 5 * 60 * 1_000_000,
    max_backoff_us: crate::parse::MAX_RETRY_DELAY_US,
    every_outcome: false,
};

/// A Claude Code sign-in (1.x `ClaudeCredentials`). Tokens and the file bytes are
/// secrets; `Debug` shows neither.
pub struct Creds {
    access: Secret<String>,
    refresh: Secret<String>,
    expires_at_ms: Option<f64>,
    subscription_type: String,
    rate_limit_tier: String,
    scopes: Option<Vec<String>>,
    /// The file as read (compare-before-write).
    raw: Secret<Vec<u8>>,
}

impl std::fmt::Debug for Creds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Creds")
            .field("expires_at_ms", &self.expires_at_ms)
            .field("subscription_type", &self.subscription_type)
            .finish_non_exhaustive()
    }
}

/// Python `float(value)` for `expiresAt` (a number, a numeric string, a bool; NaN and
/// infinities kept: a NaN expiry never expires, as 1.x compares).
fn py_float(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = s.trim();
            if t.contains('_') {
                return None;
            }
            t.parse().ok()
        }
        _ => None,
    }
}

impl Creds {
    /// 1.x `ClaudeAuthStore.load` on file bytes.
    pub fn parse(raw: Secret<Vec<u8>>) -> Option<Self> {
        std::str::from_utf8(raw.expose()).ok()?;
        let doc = json_or_hex(raw.expose())?;
        let oauth = doc.get("claudeAiOauth")?.as_object()?;
        let access = non_empty(oauth.get("accessToken"))?.to_owned();
        let scopes = oauth.get("scopes").and_then(Value::as_array).map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        });
        let expires_at_ms = match oauth.get("expiresAt") {
            None | Some(Value::Null) => None,
            Some(v) => py_float(v),
        };
        let text = |k: &str| non_empty(oauth.get(k)).unwrap_or("").to_owned();
        Some(Self {
            access: Secret::new(access),
            refresh: Secret::new(text("refreshToken")),
            expires_at_ms,
            subscription_type: text("subscriptionType"),
            rate_limit_tier: text("rateLimitTier"),
            scopes,
            raw,
        })
    }

    /// 1.x `is_expired`: within five minutes of the expiry.
    pub fn is_expired(&self, now: Timestamp) -> bool {
        self.expires_at_ms
            .is_some_and(|e| now_ms(now) >= e - FIVE_MIN_MS)
    }

    /// The expiry itself has passed (read-only: no request at all).
    fn has_expired(&self, now: Timestamp) -> bool {
        self.expires_at_ms.is_some_and(|e| now_ms(now) >= e)
    }

    /// 1.x `has_usage_scope`.
    pub fn has_usage_scope(&self) -> bool {
        match &self.scopes {
            None => true,
            Some(s) if s.is_empty() => true,
            Some(s) => s.iter().any(|x| x == REQUIRED_USAGE_SCOPE),
        }
    }

    fn same_tokens(&self, other: &Self) -> bool {
        self.access.expose() == other.access.expose()
            && self.refresh.expose() == other.refresh.expose()
    }

    /// 1.x `_plan_label`: the subscription in title case plus the tier's `\d+x`.
    pub fn plan(&self) -> Option<String> {
        let raw = self.subscription_type.trim();
        if raw.is_empty() {
            return None;
        }
        let base = title_case(raw);
        Some(match tier_multiplier(&self.rate_limit_tier) {
            Some(m) => format!("{base} {m}"),
            None => base,
        })
    }
}

/// The leftmost `\d+x` of `tier`.
fn tier_multiplier(tier: &str) -> Option<&str> {
    let b = tier.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if b.get(i) == Some(&b'x') {
                return tier.get(start..=i);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// 1.x `int(now.timestamp() * 1000)`.
#[allow(clippy::cast_precision_loss)]
fn now_ms(now: Timestamp) -> f64 {
    (micros(now) / 1000) as f64
}

/// Loads the sign-in at `path`: `None` when missing, unreadable or without a login (1.x
/// `load` returns None for all three).
pub fn load(path: &std::path::Path, ctx: &Context<'_>) -> Option<Creds> {
    Creds::parse(foreign::read(path, ctx.owner).ok()??)
}

/// The sign-in at `path` as it is now, for `Plan::ReadAhead` (037 decision 22: read while
/// Omarchy's registry lock is held, `run::accounts_for_run`): its bytes and its stamp.
pub fn read_ahead(path: &std::path::Path, owner: hw_core::storage::Owner) -> SignIn {
    SignIn {
        raw: foreign::read(path, owner)
            .ok()
            .flatten()
            .map(std::sync::Arc::new),
        stamp: foreign::stamp(path),
    }
}

/// The sign-in a fetch uses (037 decision 22): the one read ahead under Omarchy's
/// registry lock, with its stamp, when there is one; else the file as it is now (its
/// stamp is then taken in the turn, as before).
fn sign_in(
    path: &std::path::Path,
    home: &AccountHome,
    ctx: &Context<'_>,
) -> (Option<Creds>, Option<Option<String>>) {
    match &home.plan {
        Plan::ReadAhead(s) => (
            s.raw
                .as_ref()
                .and_then(|r| Creds::parse(Secret::new(r.expose().clone()))),
            Some(s.stamp.clone()),
        ),
        Plan::Fetch | Plan::CachedOnly => (load(path, ctx), None),
    }
}

/// 1.x `signed_out_file`: gone, or readable JSON that holds no login.
fn signed_out(path: &std::path::Path, ctx: &Context<'_>) -> bool {
    match foreign::read(path, ctx.owner) {
        Ok(None) => true,
        Err(_) => false,
        Ok(Some(raw)) => {
            std::str::from_utf8(raw.expose()).is_ok() && json_or_hex(raw.expose()).is_some()
        }
    }
}

/// The document's JSON text (the file itself, or its hex form decoded).
fn json_text(raw: &[u8]) -> Option<Vec<u8>> {
    if hw_core::json::parse_object(raw, hw_core::json::Limits::DEFAULT).is_ok() {
        return Some(raw.to_vec());
    }
    let doc = json_or_hex(raw)?;
    // Hex: decode again to keep the key order of the encoded text.
    let text = std::str::from_utf8(raw).ok()?.trim();
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect::<Option<_>>()?;
    drop(doc);
    Some(bytes)
}

/// 1.x `ClaudeAuthStore.save`'s bytes: the document with the new tokens and expiry, key
/// order kept, compact (`separators=(",", ":")`, `ensure_ascii=False`). `None` when the
/// expiry is not a finite whole number of milliseconds in range (1.x refused non-finite).
fn saved_bytes(
    old_raw: &[u8],
    access: &str,
    refresh: &str,
    expires_at_ms: Option<f64>,
) -> Option<Secret<Vec<u8>>> {
    let text = Secret::new(json_text(old_raw)?);
    let mut doc = Secret::new(ojson::parse(text.expose())?);
    let oauth = doc.expose_mut().get_mut("claudeAiOauth")?;
    oauth.set("accessToken", ojson::Node::Str(access.to_owned()));
    oauth.set("refreshToken", ojson::Node::Str(refresh.to_owned()));
    if let Some(e) = expires_at_ms {
        if !e.is_finite() || e.abs() >= 9.0e15 {
            return None;
        }
        #[allow(clippy::cast_possible_truncation)]
        let whole = e.trunc() as i64;
        oauth.set("expiresAt", ojson::Node::Num(whole.to_string()));
    }
    let mut out = Vec::with_capacity(old_raw.len() + 64);
    doc.expose().write_compact(&mut out);
    Some(Secret::new(out))
}

/// The organisation block: a 403 naming the organisation's own setting (B: upstream #4).
fn organization_block(reply: &Reply) -> Option<Reading> {
    if reply.status != 403 {
        return None;
    }
    let body = json_object(reply)?;
    let code = body
        .get("error")?
        .as_object()?
        .get("details")?
        .as_object()?
        .get("error_code")?;
    (code.as_str() == Some(ORGANIZATION_BLOCK_CODE)).then(|| Reading::unauthenticated(ORG_BLOCK))
}

// The error is the reading shown for the account, moved once per run (no boxing).
#[allow(clippy::result_large_err)]
fn send_usage(ctx: &Context<'_>, access: &str) -> Result<Reply, Reading> {
    let mut req = Request::get(Target::Declared(USAGE_URL.to_owned()));
    req.headers = vec![
        (
            "Authorization",
            Secret::new(format!("Bearer {}", access.trim())),
        ),
        ("Accept", Secret::new("application/json".to_owned())),
        ("Content-Type", Secret::new("application/json".to_owned())),
        ("anthropic-beta", Secret::new("oauth-2025-04-20".to_owned())),
        (
            "User-Agent",
            Secret::new(format!("claude-code/{CLAUDE_CODE_VERSION}")),
        ),
    ];
    req.keep_headers = &["retry-after"];
    ctx.transport
        .send(&HOSTS, &req)
        .map_err(|e| net_failure(WORDS, e))
}

/// One Claude account's reading.
pub fn fetch(ctx: &Context<'_>, home: &AccountHome) -> Reading {
    let Some(path) = home.files.first() else {
        return Reading::unauthenticated(NOT_LOGGED_IN);
    };
    let (creds, read_stamp) = sign_in(path, home, ctx);
    let Some(creds) = creds else {
        return Reading::unauthenticated(NOT_LOGGED_IN);
    };
    if !creds.has_usage_scope() {
        return Reading::unauthenticated(RELOGIN);
    }
    // The turn compares the stamp of the sign-in that is used; after a rotation of our
    // own the file is stamped again (`settle`).
    let stamp = || foreign::stamp(path);
    let turn = match pacing::turn(
        ctx.dirs,
        ctx.owner,
        (ProviderId::Claude, &home.account.key),
        PACING,
        ctx.read_lock_timeout,
        || read_stamp.clone().unwrap_or_else(|| foreign::stamp(path)),
        ctx.now,
    ) {
        Ok(t) => t,
        Err(pacing::TurnError::Busy) => {
            return Reading::errored(BEING_READ, FailureKind::Transient);
        }
    };
    if let Some(paced) = turn.as_ref().and_then(pacing::Turn::paced) {
        return paced.clone();
    }
    let (reading, rotated) = read(ctx, home, path, creds);
    match &turn {
        Some(t) => t.settle(reading, rotated, stamp),
        None => reading,
    }
}

/// The read itself (1.x `_fetch`): `(reading, rotated)`.
fn read(
    ctx: &Context<'_>,
    home: &AccountHome,
    path: &std::path::Path,
    mut creds: Creds,
) -> (Reading, bool) {
    let refresh_on = ctx.refresh_on(ProviderId::Claude);
    let mut rotated = false;
    if creds.is_expired(ctx.now) {
        // Refresh off, or a skipped refresh: the read-only rule (037 decision 5).
        let read_only = if refresh_on {
            match refresh(ctx, home, path, &creds, false) {
                Ok(c) => {
                    creds = c;
                    rotated = true;
                    false
                }
                Err(Stop::Skipped) => true,
                Err(Stop::Shown(r)) => return (*r, false),
            }
        } else {
            true
        };
        if read_only && creds.has_expired(ctx.now) {
            return (Reading::paused(), false);
        }
    }
    let mut reply = match send_usage(ctx, creds.access.expose()) {
        Ok(r) => r,
        Err(r) => return (r, rotated),
    };
    if let Some(b) = organization_block(&reply) {
        return (b, rotated);
    }
    if classify_status(reply.status) == StatusClass::Rejected {
        if creds.refresh.expose().is_empty() {
            return (Reading::unauthenticated(TOKEN_EXPIRED), rotated);
        }
        if !refresh_on {
            return (Reading::paused(), rotated);
        }
        match refresh(ctx, home, path, &creds, true) {
            Ok(c) => {
                creds = c;
                rotated = true;
            }
            // The token was refused and cannot be refreshed: paused, as refresh off.
            Err(Stop::Skipped) => return (Reading::paused(), rotated),
            Err(Stop::Shown(r)) => return (*r, rotated),
        }
        reply = match send_usage(ctx, creds.access.expose()) {
            Ok(r) => r,
            Err(r) => return (r, rotated),
        };
        if let Some(b) = organization_block(&reply) {
            return (b, rotated);
        }
        if classify_status(reply.status) == StatusClass::Rejected {
            return (Reading::unauthenticated(TOKEN_EXPIRED), rotated);
        }
    }
    match classify_status(reply.status) {
        StatusClass::RateLimited => {
            let at = retry_datetime(reply.header("retry-after"), ctx.now);
            return (Reading::rate_limited(RATE_LIMITED, at), rotated);
        }
        StatusClass::Success => {}
        _ => return (status_failure(WORDS, reply.status), rotated),
    }
    let Some(data) = json_object(&reply) else {
        return (
            Reading::errored(WORDS.unreadable, FailureKind::InvalidResponse),
            rotated,
        );
    };
    (map(&data, &creds, ctx.now), rotated)
}

/// 1.x `_refresh` + `_refresh_locked` (module docs of `refresh.rs`): `Stop::Skipped`
/// when no safe lock can be had (nothing sent or written), else the reading shown for the
/// account.
fn refresh(
    ctx: &Context<'_>,
    home: &AccountHome,
    path: &std::path::Path,
    creds: &Creds,
    rejected: bool,
) -> Result<Creds, Stop> {
    let held = match refresh::take(ctx, home) {
        Ok(h) => h,
        Err(LockFail::Busy) => {
            return Err(Stop::shown(Reading::errored(
                BEING_REFRESHED,
                FailureKind::Transient,
            )));
        }
        Err(LockFail::Unsafe) => return Err(Stop::Skipped),
    };
    refresh_locked(ctx, path, creds, rejected, &held).map_err(Stop::shown)
}

/// The refresh under `held` (1.x `_refresh_locked`). The error is the reading shown for
/// the account.
#[allow(clippy::result_large_err)]
fn refresh_locked(
    ctx: &Context<'_>,
    path: &std::path::Path,
    creds: &Creds,
    rejected: bool,
    held: &refresh::Held,
) -> Result<Creds, Reading> {
    // Another process may have rotated the tokens while we waited.
    let Some(live) = load(path, ctx) else {
        return Err(if signed_out(path, ctx) {
            Reading::unauthenticated(NOT_LOGGED_IN)
        } else {
            Reading::errored(NOT_UPDATED, FailureKind::Storage)
        });
    };
    if !live.same_tokens(creds) {
        if !rejected && !live.is_expired(ctx.now) {
            return Ok(live);
        }
        if rejected && live.access.expose() != creds.access.expose() {
            return Ok(live);
        }
    }
    let creds = live;
    let token = creds.refresh.expose().trim().to_owned();
    let token = Secret::new(token);
    if token.expose().is_empty() || ctx.memo.check_and_note(token.expose()) {
        return Err(Reading::unauthenticated(SESSION_EXPIRED));
    }
    let body = serde_json::json!({
        "grant_type": "refresh_token",
        "refresh_token": token.expose(),
        "client_id": CLIENT_ID,
        "scope": REFRESH_SCOPES,
    });
    let body = Secret::new(serde_json::to_vec(&body).unwrap_or_default());
    let headers = vec![
        ("Content-Type", Secret::new("application/json".to_owned())),
        ("Accept", Secret::new("application/json".to_owned())),
    ];
    let reply = match refresh::post(ctx, &HOSTS, REFRESH_URL, body, headers) {
        Posted::Reply(r) => r,
        Posted::MaybeUsed => {
            // The token may be spent: new tokens in the file are used, else stop.
            return match load(path, ctx) {
                Some(after) if !after.same_tokens(&creds) => Ok(after),
                _ => Err(Reading::errored(WORDS.unreachable, FailureKind::Transient)),
            };
        }
        Posted::NotSent(_) => {
            return Err(Reading::errored(WORDS.unreachable, FailureKind::Transient));
        }
    };
    let body = json_object(&reply);
    if matches!(reply.status, 400 | 401) {
        let code = body.as_ref().and_then(|b| {
            non_empty(b.get("error")).or_else(|| non_empty(b.get("error_description")))
        });
        if code == Some("invalid_grant") {
            return Err(Reading::unauthenticated(SESSION_EXPIRED));
        }
        return Err(refresh_failed(reply.status));
    }
    if !(200..300).contains(&reply.status) {
        return Err(refresh_failed(reply.status));
    }
    let Some(body) = body else {
        return Err(Reading::errored(INVALID_TOKEN, FailureKind::Transient));
    };
    let Some(access) = non_empty(body.get("access_token")) else {
        return Err(Reading::errored(INVALID_TOKEN, FailureKind::Transient));
    };
    let expiry = match body.get("expires_in").and_then(number) {
        Some(secs) => Some(now_ms_float(ctx.now) + secs * 1000.0),
        None => creds.expires_at_ms,
    };
    if expiry.is_some_and(|e| !e.is_finite()) {
        return Err(Reading::errored(INVALID_TOKEN, FailureKind::Transient));
    }
    let new_refresh = non_empty(body.get("refresh_token"))
        .map_or_else(|| creds.refresh.expose().clone(), str::to_owned);
    let Some(bytes) = saved_bytes(creds.raw.expose(), access, &new_refresh, expiry) else {
        return Err(Reading::errored(NOT_UPDATED, FailureKind::Storage));
    };
    // Rule 5: the lock is still ours, and the file still holds what was read.
    if !held.still_held()
        || foreign::replace(path, bytes.expose(), creds.raw.expose(), ctx.owner).is_err()
    {
        return Err(Reading::errored(NOT_UPDATED, FailureKind::Storage));
    }
    Ok(Creds {
        access: Secret::new(access.to_owned()),
        refresh: Secret::new(new_refresh),
        expires_at_ms: expiry,
        subscription_type: creds.subscription_type,
        rate_limit_tier: creds.rate_limit_tier,
        scopes: creds.scopes,
        raw: bytes,
    })
}

/// 1.x `self._utc_now().timestamp() * 1000` (a float).
#[allow(clippy::cast_precision_loss)]
fn now_ms_float(now: Timestamp) -> f64 {
    micros(now) as f64 / 1000.0
}

fn refresh_failed(status: u16) -> Reading {
    Reading::errored_with(
        Message::token_refresh_failed("Claude", status),
        Some(FailureKind::Transient),
    )
}

/// 1.x `_map`.
pub fn map(data: &Map<String, Value>, creds: &Creds, now: Timestamp) -> Reading {
    let mut windows = Vec::new();
    let mut add = |v: Option<&Value>, metric, caption| {
        let Some(o) = v.and_then(Value::as_object) else {
            return;
        };
        let Some(used) = o.get("utilization").and_then(number) else {
            return;
        };
        let resets = o.get("resets_at").and_then(provider_datetime);
        windows.extend(window(metric, caption, used, resets));
    };
    add(data.get("five_hour"), MetricId::Session, "Session · 5h");
    add(data.get("seven_day"), MetricId::Weekly, "Weekly · 7d");
    add(data.get("seven_day_sonnet"), MetricId::Sonnet, "Sonnet");
    if let Some(limits) = data.get("limits").and_then(Value::as_array) {
        for l in limits {
            let Some(l) = l.as_object() else { continue };
            if l.get("kind").and_then(Value::as_str) != Some("weekly_scoped") {
                continue;
            }
            let model = l
                .get("scope")
                .and_then(Value::as_object)
                .and_then(|s| s.get("model"))
                .and_then(Value::as_object);
            if model
                .and_then(|m| m.get("display_name"))
                .and_then(Value::as_str)
                != Some("Fable")
            {
                continue;
            }
            if let Some(used) = l.get("percent").and_then(number) {
                let resets = l.get("resets_at").and_then(provider_datetime);
                windows.extend(window(MetricId::Fable, "Fable", used, resets));
            }
            break;
        }
    }
    let mut billing = None;
    if let Some(extra) = data.get("extra_usage").and_then(Value::as_object)
        && extra.get("is_enabled") == Some(&Value::Bool(true))
        && let Some(cents) = extra.get("used_credits").and_then(number)
    {
        let used = cents_to_dollars(cents);
        match extra.get("monthly_limit").and_then(number) {
            Some(limit) if limit > 0.0 => {
                billing = Some(spend(used, Some(cents_to_dollars(limit))));
            }
            _ if used > 0.0 => billing = Some(spend(used, None)),
            _ => {}
        }
    }
    Reading::ok_usage(creds.plan(), windows, billing, now)
}

#[cfg(test)]
#[path = "claude_tests.rs"]
mod tests;
