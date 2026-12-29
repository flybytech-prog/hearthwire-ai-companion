//! Codex (1.x `providers/codex.py`, `core/auth.py` `CodexAuthStore`).
//!
//! - Sign-in: `auth.json` in `$CODEX_HOME`, else `~/.config/codex/auth.json` then
//!   `~/.codex/auth.json` (each tried in order), then the Secret Service item
//!   `service="Codex Auth" username="cli|<sha256(home)[:16]>"` (read only: 2.0 never
//!   writes the keyring).
//! - Usage: `GET https://chatgpt.com/backend-api/wham/usage`.
//! - `credits` is billing only (a balance with an optional USD `value`, plan §2.4); no
//!   `credits` window is ever made here.
//! - Read-only, always (037 decision 14): Codex has no lock of its own and Omarchy takes
//!   none for it (vm-agy Part B 5), so nothing could keep a refresh from racing the
//!   `codex` CLI. `--refresh=codex` is accepted and changes nothing. The read-only rule
//!   (037 decision 5): a token whose JWT expiry has not passed is used; one past it is
//!   `paused` with no request; a refused token is `paused` (with no refresh token at all:
//!   "Token expired"). The refresh token is never sent; the sign-in is never written.

use std::path::Path;

use hw_contract::catalog::MetricId;
use hw_contract::model::{Billing, BillingKind};
use hw_contract::num::Number;
use hw_contract::time::Timestamp;
use hw_contract::vocab::{FailureKind, Status};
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
    add_micros, json_or_hex, jwt_expiration, non_empty, number, number_text, provider_datetime,
    retry_datetime, seconds_to_micros, title_case,
};
use crate::sha256;

pub const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
pub const KEYRING_SERVICE: &str = "Codex Auth";
pub const CREDIT_USD_RATE: f64 = 0.04;

/// The usage host only: Codex is never refreshed (037 decision 14).
pub const HOSTS: HostSet = HostSet {
    owner: "codex",
    hosts: &["chatgpt.com"],
};

const WORDS: NetWords = NetWords {
    who: "Codex",
    unreachable: "Codex could not be reached.",
    unreadable: "Codex returned unreadable usage data.",
};
pub(crate) const NOT_LOGGED_IN: &str = "Not logged in. Run `codex` to authenticate.";
const API_KEY: &str = "Usage not available for API key.";
const TOKEN_EXPIRED: &str = "Token expired. Run `codex` to log in again.";
const RATE_LIMITED: &str = "Codex is rate limited. Try again later.";

/// A Codex sign-in (1.x `CodexCredentials`, the fields a read needs); `Debug` shows no
/// token.
pub struct Creds {
    access: Secret<String>,
    /// Only whether there is one matters: a refused token without one is "expired".
    refresh: Secret<String>,
    account_id: Secret<String>,
    api_key: bool,
}

impl std::fmt::Debug for Creds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Creds")
            .field("api_key", &self.api_key)
            .finish_non_exhaustive()
    }
}

impl Creds {
    /// 1.x `_credentials`.
    pub fn parse(raw: &Secret<Vec<u8>>) -> Option<Self> {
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
            account_id: Secret::new(t("account_id")),
            api_key,
        })
    }

    fn has_access(&self) -> bool {
        !self.access.expose().is_empty()
    }

    fn is_api_key_only(&self) -> bool {
        !self.has_access() && self.api_key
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
    Creds::parse(&foreign::read(path, ctx.owner).ok()??)
}

fn load_keyring(user: &str, ctx: &Context<'_>) -> Option<Creds> {
    let raw = ctx
        .keyring
        .lookup(&[("service", KEYRING_SERVICE), ("username", user)])?;
    Creds::parse(&raw)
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
        let r = probe(ctx, &c);
        if !signed_in_problem(&r) || api_key_only {
            return r;
        }
        last = Some(r);
    }
    let user = keyring_username(&home.home);
    if let Some(c) = load_keyring(&user, ctx) {
        let r = probe(ctx, &c);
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

/// 1.x `_probe`, read-only (module docs).
fn probe(ctx: &Context<'_>, c: &Creds) -> Reading {
    if c.is_api_key_only() {
        return Reading::unauthenticated(API_KEY);
    }
    if !c.has_access() {
        return Reading::unauthenticated(NOT_LOGGED_IN);
    }
    if c.has_expired(ctx.now) {
        return Reading::paused();
    }
    let reply = match send_usage(ctx, c) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match classify_status(reply.status) {
        StatusClass::Rejected if c.refresh.expose().is_empty() => {
            return Reading::unauthenticated(TOKEN_EXPIRED);
        }
        StatusClass::Rejected => return Reading::paused(),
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
