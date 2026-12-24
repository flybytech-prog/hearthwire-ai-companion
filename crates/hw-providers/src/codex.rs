//! Codex (1.x `providers/codex.py`, `core/auth.py` `CodexAuthStore`).
//!
//! - Sign-in: `auth.json` in `$CODEX_HOME`, else `~/.config/codex/auth.json` then
//!   `~/.codex/auth.json` (each tried in order), then the Secret Service item
//!   `service="Codex Auth" username="cli|<sha256(home)[:16]>"` (read only: 2.0 never
//!   writes the keyring).
//! - Usage: `GET https://chatgpt.com/backend-api/wham/usage`.
//! - `credits` is billing only (a balance with an optional USD `value`, plan §2.4); no
//!   `credits` window is ever made here.
//! - Read-only by default (plan Q4): a token past its JWT expiry is `paused` with no
//!   request; a refused token is `paused`. With `--refresh=codex`: Codex has no lock of
//!   its own, so a refresh runs only under Omarchy's account lock (037c lists the homes);
//!   otherwise it fails closed (`refresh.rs` rule 1). A keyring sign-in is never
//!   refreshed (its new tokens could not be stored). A skipped refresh falls back to the
//!   read-only rule (037 decision 5): a token whose expiry has not passed is still used.

use std::path::{Path, PathBuf};

use hw_contract::catalog::{MetricId, ProviderId};
use hw_contract::model::{Billing, BillingKind};
use hw_contract::num::Number;
use hw_contract::time::Timestamp;
use hw_contract::vocab::{FailureKind, Message, Status};
use hw_core::foreign;
use hw_core::secret::Secret;
use hw_core::transport::{HostSet, Reply, Request, Target};
use serde_json::{Map, Value};

use crate::base::{
    NetWords, Reading, StatusClass, classify_status, json_object, net_failure, status_failure,
    window,
};
use crate::ctx::{AccountHome, Context};
use crate::parse::{
    add_micros, json_or_hex, jwt_expiration, micros, non_empty, number, number_text,
    provider_datetime, retry_datetime, seconds_to_micros, title_case,
};
use crate::refresh::{self, LockFail, Posted, Stop};
use crate::sha256;

pub const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
pub const REFRESH_URL: &str = "https://auth.openai.com/oauth/token";
pub const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
pub const KEYRING_SERVICE: &str = "Codex Auth";
pub const CREDIT_USD_RATE: f64 = 0.04;
const REFRESH_WINDOW_US: i64 = 5 * 60 * 1_000_000;
const LAST_REFRESH_MAX_AGE_US: i64 = 8 * 24 * 3600 * 1_000_000;

pub const HOSTS: HostSet = HostSet {
    owner: "codex",
    hosts: &["chatgpt.com", "auth.openai.com"],
};

const WORDS: NetWords = NetWords {
    who: "Codex",
    unreachable: "Codex could not be reached.",
    unreadable: "Codex returned unreadable usage data.",
};
const NOT_LOGGED_IN: &str = "Not logged in. Run `codex` to authenticate.";
const API_KEY: &str = "Usage not available for API key.";
const TOKEN_EXPIRED: &str = "Token expired. Run `codex` to log in again.";
const RATE_LIMITED: &str = "Codex is rate limited. Try again later.";
const NOT_UPDATED: &str = "Codex credentials could not be updated.";
const BEING_REFRESHED: &str = "Codex is being refreshed by another process. Try again shortly.";
const SESSION_EXPIRED: &str = "Session expired. Run `codex` to log in again.";
const TOKEN_CONFLICT: &str = "Token conflict. Run `codex` to log in again.";
const TOKEN_REVOKED: &str = "Token revoked. Run `codex` to log in again.";

/// Where a sign-in came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    Keyring(String),
}

/// A Codex sign-in (1.x `CodexCredentials`); `Debug` shows no token.
pub struct Creds {
    access: Secret<String>,
    refresh: Secret<String>,
    id_token: Secret<String>,
    account_id: Secret<String>,
    last_refresh: Option<String>,
    api_key: bool,
    source: Source,
    raw: Secret<Vec<u8>>,
}

impl std::fmt::Debug for Creds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Creds")
            .field("last_refresh", &self.last_refresh)
            .field("api_key", &self.api_key)
            .finish_non_exhaustive()
    }
}

impl Creds {
    /// 1.x `_credentials`.
    pub fn parse(raw: Secret<Vec<u8>>, source: Source) -> Option<Self> {
        std::str::from_utf8(raw.expose()).ok()?;
        let doc = json_or_hex(raw.expose())?;
        let empty = Map::new();
        let tokens = doc
            .get("tokens")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let t = |k: &str| non_empty(tokens.get(k)).unwrap_or("").to_owned();
        let access = t("access_token");
        let api_key = non_empty(doc.get("OPENAI_API_KEY")).is_some();
        if access.is_empty() && !api_key {
            return None;
        }
        Some(Self {
            access: Secret::new(access),
            refresh: Secret::new(t("refresh_token")),
            id_token: Secret::new(t("id_token")),
            account_id: Secret::new(t("account_id")),
            last_refresh: non_empty(doc.get("last_refresh")).map(str::to_owned),
            api_key,
            source,
            raw,
        })
    }

    fn has_access(&self) -> bool {
        !self.access.expose().is_empty()
    }

    fn is_api_key_only(&self) -> bool {
        !self.has_access() && self.api_key
    }

    fn same_tokens(&self, other: &Self) -> bool {
        self.access.expose() == other.access.expose()
            && self.refresh.expose() == other.refresh.expose()
    }

    /// 1.x `needs_refresh`.
    pub fn needs_refresh(&self, now: Timestamp) -> bool {
        if let Some(exp) = jwt_expiration(self.access.expose()) {
            return micros(exp) - micros(now) <= REFRESH_WINDOW_US;
        }
        let Some(at) = self
            .last_refresh
            .as_deref()
            .and_then(|t| provider_datetime(&Value::String(t.to_owned())))
        else {
            return false;
        };
        micros(now) - micros(at) > LAST_REFRESH_MAX_AGE_US
    }

    /// The JWT expiry has passed (read-only: no request).
    fn has_expired(&self, now: Timestamp) -> bool {
        jwt_expiration(self.access.expose()).is_some_and(|e| e <= now)
    }
}

/// The keyring user name (1.x `keyring_username`): over the resolved Codex home.
pub fn keyring_username(codex_home: &Path) -> String {
    let p = std::fs::canonicalize(codex_home).unwrap_or_else(|_| codex_home.to_path_buf());
    let digest = sha256::hex(&sha256::digest(p.as_os_str().as_encoded_bytes()));
    format!("cli|{}", &digest[..16])
}

fn load_file(path: &Path, ctx: &Context<'_>) -> Option<Creds> {
    Creds::parse(
        foreign::read(path, ctx.owner).ok()??,
        Source::File(path.to_path_buf()),
    )
}

fn load_keyring(user: &str, ctx: &Context<'_>) -> Option<Creds> {
    let raw = ctx
        .keyring
        .lookup(&[("service", KEYRING_SERVICE), ("username", user)])?;
    Creds::parse(raw, Source::Keyring(user.to_owned()))
}

fn reload(c: &Creds, ctx: &Context<'_>) -> Option<Creds> {
    match &c.source {
        Source::File(p) => load_file(p, ctx),
        Source::Keyring(u) => load_keyring(u, ctx),
    }
}

/// 1.x `fetch`: each file sign-in in order, then the keyring; the first answer that is
/// not a sign-in problem wins.
pub fn fetch(ctx: &Context<'_>, home: &AccountHome) -> Reading {
    let mut last: Option<Reading> = None;
    for path in &home.files {
        let Some(c) = load_file(path, ctx) else {
            continue;
        };
        let api_key_only = c.is_api_key_only();
        let r = probe(ctx, home, c);
        if !signed_in_problem(&r) || api_key_only {
            return r;
        }
        last = Some(r);
    }
    let user = keyring_username(&home.home);
    if let Some(c) = load_keyring(&user, ctx) {
        let r = probe(ctx, home, c);
        if !signed_in_problem(&r) {
            return r;
        }
        last = Some(r);
    }
    last.unwrap_or_else(|| Reading::unauthenticated(NOT_LOGGED_IN))
}

/// 1.x `status != UNAUTHENTICATED`, with 2.0's `paused` counted as a sign-in problem
/// too (the next sign-in is tried).
fn signed_in_problem(r: &Reading) -> bool {
    matches!(r.status, Status::Unauthenticated | Status::Paused)
}

// The error is the reading shown for the account, moved once per run (no boxing).
#[allow(clippy::result_large_err)]
fn send_usage(ctx: &Context<'_>, c: &Creds) -> Result<Reply, Reading> {
    let mut req = Request::get(Target::Declared(USAGE_URL.to_owned()));
    req.headers = vec![
        (
            "Authorization",
            Secret::new(format!("Bearer {}", c.access.expose())),
        ),
        ("Accept", Secret::new("application/json".to_owned())),
        (
            "User-Agent",
            Secret::new(format!("Hearthwire/{}", ctx.version)),
        ),
    ];
    if !c.account_id.expose().is_empty() {
        req.headers.push((
            "ChatGPT-Account-Id",
            Secret::new(c.account_id.expose().clone()),
        ));
    }
    req.keep_headers = &[
        "retry-after",
        "x-codex-primary-used-percent",
        "x-codex-secondary-used-percent",
        "x-codex-credits-balance",
    ];
    ctx.transport
        .send(&HOSTS, &req)
        .map_err(|e| net_failure(WORDS, e))
}

/// 1.x `_probe`.
fn probe(ctx: &Context<'_>, home: &AccountHome, c: Creds) -> Reading {
    if c.is_api_key_only() {
        return Reading::unauthenticated(API_KEY);
    }
    if !c.has_access() {
        return Reading::unauthenticated(NOT_LOGGED_IN);
    }
    let refresh_on = ctx.refresh_on(ProviderId::Codex);
    let mut state = c;
    if state.needs_refresh(ctx.now) {
        // Refresh off, or a skipped refresh: the read-only rule (037 decision 5).
        let read_only = if refresh_on {
            match refresh(ctx, home, &state, false) {
                Ok(s) => {
                    state = s;
                    false
                }
                Err(Stop::Skipped) => true,
                Err(Stop::Shown(r)) => return *r,
            }
        } else {
            true
        };
        if read_only && state.has_expired(ctx.now) {
            return Reading::paused();
        }
    }
    let mut reply = match send_usage(ctx, &state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    if classify_status(reply.status) == StatusClass::Rejected {
        if state.refresh.expose().is_empty() {
            return Reading::unauthenticated(TOKEN_EXPIRED);
        }
        if !refresh_on {
            return Reading::paused();
        }
        match refresh(ctx, home, &state, true) {
            Ok(s) => state = s,
            // The token was refused and cannot be refreshed: paused, as refresh off.
            Err(Stop::Skipped) => return Reading::paused(),
            Err(Stop::Shown(r)) => return *r,
        }
        reply = match send_usage(ctx, &state) {
            Ok(r) => r,
            Err(r) => return r,
        };
        if classify_status(reply.status) == StatusClass::Rejected {
            return Reading::unauthenticated(TOKEN_EXPIRED);
        }
    }
    match classify_status(reply.status) {
        StatusClass::RateLimited => {
            let at = retry_datetime(reply.header("retry-after"), ctx.now);
            return Reading::rate_limited(RATE_LIMITED, at);
        }
        StatusClass::Success => {}
        _ => return status_failure(WORDS, reply.status),
    }
    let Some(data) = json_object(&reply) else {
        return Reading::errored(WORDS.unreadable, FailureKind::InvalidResponse);
    };
    map(&reply, &data, ctx.now)
}

/// 1.x `_refresh_error_code`.
fn refresh_error_code(body: Option<&Map<String, Value>>) -> Option<&str> {
    let body = body?;
    match body.get("error") {
        Some(Value::Object(e)) => non_empty(e.get("code")).or_else(|| non_empty(e.get("error"))),
        e => non_empty(e).or_else(|| non_empty(body.get("code"))),
    }
}

/// 1.x `CodexAuthStore.save` for a file: `json.dumps(indent=2, sort_keys=True,
/// ensure_ascii=False)` of the document with the new tokens and `last_refresh`.
fn saved_bytes(old_raw: &[u8], new: &Creds) -> Option<Secret<Vec<u8>>> {
    let mut doc = json_or_hex(old_raw)?;
    let tokens = doc
        .entry("tokens")
        .or_insert_with(|| Value::Object(Map::new()));
    let tokens = tokens.as_object_mut()?;
    for (k, v) in [
        ("access_token", &new.access),
        ("refresh_token", &new.refresh),
        ("id_token", &new.id_token),
        ("account_id", &new.account_id),
    ] {
        tokens.insert(k.to_owned(), Value::String(v.expose().clone()));
    }
    if let Some(at) = &new.last_refresh {
        doc.insert("last_refresh".to_owned(), Value::String(at.clone()));
    }
    let bytes = serde_json::to_vec_pretty(&Value::Object(std::mem::take(&mut doc))).ok()?;
    Some(Secret::new(bytes))
}

/// 1.x `_refresh` + `_refresh_locked` (rules in `refresh.rs`): `Stop::Skipped` for a
/// keyring sign-in and when no safe lock can be had (nothing sent or written), else the
/// reading shown for the account.
fn refresh(
    ctx: &Context<'_>,
    home: &AccountHome,
    creds: &Creds,
    rejected: bool,
) -> Result<Creds, Stop> {
    // A keyring sign-in is never refreshed: 2.0 does not write the keyring, and a spent
    // token that cannot be stored would sign the user out.
    let Source::File(path) = creds.source.clone() else {
        return Err(Stop::Skipped);
    };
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
    refresh_locked(ctx, &path, creds, rejected, &held).map_err(Stop::shown)
}

/// The refresh under `held` (1.x `_refresh_locked`). The error is the reading shown for
/// the account.
#[allow(clippy::result_large_err)]
fn refresh_locked(
    ctx: &Context<'_>,
    path: &Path,
    creds: &Creds,
    rejected: bool,
    held: &refresh::Held,
) -> Result<Creds, Reading> {
    let Some(live) = reload(creds, ctx) else {
        let gone = match foreign::read(path, ctx.owner) {
            Ok(None) => true,
            Err(_) => false,
            Ok(Some(raw)) => {
                std::str::from_utf8(raw.expose()).is_ok() && json_or_hex(raw.expose()).is_some()
            }
        };
        return Err(if gone {
            Reading::unauthenticated(NOT_LOGGED_IN)
        } else {
            Reading::errored(NOT_UPDATED, FailureKind::Storage)
        });
    };
    if !live.has_access() {
        return Err(Reading::unauthenticated(API_KEY));
    }
    if !live.same_tokens(creds) {
        if !rejected && !live.needs_refresh(ctx.now) {
            return Ok(live);
        }
        if rejected && live.access.expose() != creds.access.expose() {
            return Ok(live);
        }
    }
    let creds = live;
    let token = Secret::new(creds.refresh.expose().trim().to_owned());
    if token.expose().is_empty() && !rejected {
        return Ok(creds);
    }
    if token.expose().is_empty() || ctx.memo.check_and_note(token.expose()) {
        return Err(Reading::unauthenticated(TOKEN_EXPIRED));
    }
    let body = Secret::new(refresh::form(&[
        ("grant_type", "refresh_token"),
        ("client_id", CLIENT_ID),
        ("refresh_token", token.expose()),
    ]));
    let headers = vec![
        (
            "Content-Type",
            Secret::new("application/x-www-form-urlencoded".to_owned()),
        ),
        ("Accept", Secret::new("application/json".to_owned())),
    ];
    let reply = match refresh::post(ctx, &HOSTS, REFRESH_URL, body, headers) {
        Posted::Reply(r) => r,
        Posted::MaybeUsed => {
            return match reload(&creds, ctx) {
                Some(after) if after.has_access() && !after.same_tokens(&creds) => Ok(after),
                _ => Err(Reading::errored(WORDS.unreachable, FailureKind::Transient)),
            };
        }
        Posted::NotSent(_) => {
            return Err(Reading::errored(WORDS.unreachable, FailureKind::Transient));
        }
    };
    let body = json_object(&reply);
    if matches!(reply.status, 400 | 401) {
        let sentence = match refresh_error_code(body.as_ref()) {
            Some("refresh_token_expired") => Some(SESSION_EXPIRED),
            Some("refresh_token_reused") => Some(TOKEN_CONFLICT),
            Some("refresh_token_invalidated") => Some(TOKEN_REVOKED),
            _ => None,
        };
        return Err(match sentence {
            Some(s) => Reading::unauthenticated(s),
            None => refresh_failed(reply.status),
        });
    }
    if !(200..300).contains(&reply.status) {
        return Err(refresh_failed(reply.status));
    }
    let Some(access) = body.as_ref().and_then(|b| non_empty(b.get("access_token"))) else {
        return Err(Reading::unauthenticated(TOKEN_EXPIRED));
    };
    let pick = |k: &str, old: &Secret<String>| {
        body.as_ref()
            .and_then(|b| non_empty(b.get(k)))
            .map_or_else(|| old.expose().clone(), str::to_owned)
    };
    let updated = Creds {
        access: Secret::new(access.to_owned()),
        refresh: Secret::new(pick("refresh_token", &creds.refresh)),
        id_token: Secret::new(pick("id_token", &creds.id_token)),
        account_id: Secret::new(creds.account_id.expose().clone()),
        last_refresh: Some(ctx.now.to_python_iso().replace("+00:00", "Z")),
        api_key: creds.api_key,
        source: creds.source.clone(),
        raw: Secret::new(Vec::new()),
    };
    let Some(bytes) = saved_bytes(creds.raw.expose(), &updated) else {
        return Err(Reading::errored(NOT_UPDATED, FailureKind::Storage));
    };
    if !held.still_held()
        || foreign::replace(path, bytes.expose(), creds.raw.expose(), ctx.owner).is_err()
    {
        return Err(Reading::errored(NOT_UPDATED, FailureKind::Storage));
    }
    Ok(Creds {
        raw: bytes,
        ..updated
    })
}

fn refresh_failed(status: u16) -> Reading {
    Reading::errored_with(
        Message::token_refresh_failed("Codex", status),
        Some(FailureKind::Transient),
    )
}

/// 1.x `_plan_label`.
fn plan_label(v: Option<&Value>) -> Option<String> {
    let raw = non_empty(v)?;
    Some(match raw.to_lowercase().as_str() {
        "prolite" => "Pro 5x".to_owned(),
        "pro" => "Pro 20x".to_owned(),
        _ => title_case(raw),
    })
}

/// 1.x `_exact_kind`.
fn exact_kind(w: &Map<String, Value>) -> Option<MetricId> {
    let secs = w.get("limit_window_seconds").and_then(number)?;
    let rounded = secs.round_ties_even();
    if rounded == 18_000.0 {
        Some(MetricId::Session)
    } else if rounded == 604_800.0 {
        Some(MetricId::Weekly)
    } else {
        None
    }
}

fn reset_date(w: &Map<String, Value>, now: Timestamp) -> Option<Timestamp> {
    if w.get("reset_at").and_then(number).is_some() {
        return w.get("reset_at").and_then(provider_datetime);
    }
    let after = w.get("reset_after_seconds").and_then(number)?;
    add_micros(now, seconds_to_micros(after)?)
}

/// 1.x `_classify`: the session and weekly windows of one `rate_limit` object (an exact
/// `limit_window_seconds` wins over the slot's position).
fn classify(
    rate_limit: Option<&Value>,
    out: [(MetricId, &'static str); 2],
    header_percents: [Option<f64>; 2],
    now: Timestamp,
) -> Vec<hw_contract::model::Window> {
    let empty = Map::new();
    let root = rate_limit.and_then(Value::as_object).unwrap_or(&empty);
    let mut candidates: Vec<(Map<String, Value>, Option<f64>, MetricId)> = Vec::new();
    for (slot, header, fallback) in [
        ("primary_window", header_percents[0], MetricId::Session),
        ("secondary_window", header_percents[1], MetricId::Weekly),
    ] {
        let obj = match root.get(slot) {
            Some(Value::Object(o)) => o.clone(),
            _ if header.is_some() => Map::new(),
            _ => continue,
        };
        let body = obj.get("used_percent").and_then(number);
        candidates.push((obj, body.or(header), fallback));
    }
    let mut windows = Vec::new();
    for (wanted, (metric, caption)) in [MetricId::Session, MetricId::Weekly].into_iter().zip(out) {
        let exact = candidates.iter().find(|c| exact_kind(&c.0) == Some(wanted));
        let fallback = candidates
            .iter()
            .find(|c| exact_kind(&c.0).is_none() && c.2 == wanted);
        let Some((obj, Some(used), _)) = exact.or(fallback) else {
            continue;
        };
        windows.extend(window(metric, caption, *used, reset_date(obj, now)));
    }
    windows
}

fn is_spark(e: &Map<String, Value>) -> bool {
    ["limit_name", "metered_feature"]
        .iter()
        .filter_map(|k| non_empty(e.get(*k)))
        .any(|v| v.to_lowercase().contains("spark"))
}

/// 1.x `_billing_usage`: the credit balance (whole credits, at least 0) and its USD value.
fn billing(reply: &Reply, data: &Map<String, Value>) -> Option<Billing> {
    let mut remaining = None;
    if let Some(c) = data.get("credits").and_then(Value::as_object) {
        remaining = c.get("balance").and_then(number);
        if remaining.is_none() && c.get("has_credits") == Some(&Value::Bool(false)) {
            remaining = Some(0.0);
        }
    }
    let remaining = remaining.or_else(|| {
        reply
            .header("x-codex-credits-balance")
            .and_then(number_text)
    })?;
    #[allow(clippy::cast_possible_truncation)]
    let credits = (remaining.floor() as i64).max(0);
    #[allow(clippy::cast_precision_loss)]
    let usd = credits as f64 * CREDIT_USD_RATE;
    Some(Billing {
        kind: BillingKind::FlexCreditBalance,
        used_amount: None,
        limit_amount: None,
        currency_code: None,
        remaining_credits: Some(Number::Int(credits)),
        usd_value: Number::float(usd),
    })
}

/// 1.x `_map`.
pub fn map(reply: &Reply, data: &Map<String, Value>, now: Timestamp) -> Reading {
    let header = |n: &str| reply.header(n).and_then(number_text);
    let mut windows = classify(
        data.get("rate_limit"),
        [
            (MetricId::Session, "Session · 5h"),
            (MetricId::Weekly, "Weekly · 7d"),
        ],
        [
            header("x-codex-primary-used-percent"),
            header("x-codex-secondary-used-percent"),
        ],
        now,
    );
    if let Some(extra) = data.get("additional_rate_limits").and_then(Value::as_array) {
        for e in extra {
            let Some(e) = e.as_object() else { continue };
            if !is_spark(e) {
                continue;
            }
            windows.extend(classify(
                e.get("rate_limit"),
                [
                    (MetricId::Spark, "Spark"),
                    (MetricId::SparkWeekly, "Spark Weekly"),
                ],
                [None, None],
                now,
            ));
            break;
        }
    }
    Reading::ok_usage(
        plan_label(data.get("plan_type")),
        windows,
        billing(reply, data),
        now,
    )
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
