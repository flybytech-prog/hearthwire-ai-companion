//! Grok (1.x `providers/grok.py`).
//!
//! - Sign-in: `~/.grok/auth.json`, an object of account entries (`"<user>::<client>"`),
//!   each with `key` (the access token), `refresh_token` (or `refresh`), `expires_at` (or
//!   `expires`) and an optional `oidc_client_id`. Entries are tried in file order.
//! - Usage: `GET https://cli-chat-proxy.grok.com/v1/billing?format=credits`, then the plan
//!   from `GET .../v1/settings`. One window, Weekly (028 B2: a weekly period without
//!   `creditUsagePercent` is a changed response, never "0 % used").
//! - Read-only, always (037 decision 14): the Grok CLI has no known lock of its own and
//!   Omarchy takes none for it (vm-agy Part B 5), so nothing could keep a refresh from
//!   racing the CLI. `--refresh=grok` is accepted and changes nothing. The read-only rule
//!   (037 decision 5): a token whose expiry has not passed is used (also inside 1.x's
//!   5-minute refresh window); an expired or refused token is `paused` and the next entry
//!   is tried. The refresh token is never read or sent; the sign-in is never written.

use std::path::Path;

use hw_contract::catalog::MetricId;
use hw_contract::time::Timestamp;
use hw_contract::vocab::FailureKind;
use hw_core::foreign;
use hw_core::json::{Limits, Top};
use hw_core::secret::Secret;
use hw_core::transport::{HostSet, Reply, Request, Target};
use serde_json::{Map, Value};

use crate::base::{
    NetWords, Reading, StatusClass, classify_status, json_object, net_failure, status_failure,
    window,
};
use crate::ctx::{AccountHome, Context};
use crate::parse::{
    jwt_expiration, non_empty, number, object_keys_in_order, provider_datetime, retry_datetime,
};

pub const USAGE_URL: &str = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";
pub const SETTINGS_URL: &str = "https://cli-chat-proxy.grok.com/v1/settings";
/// The sign-in file in the Grok home.
pub const AUTH_FILE: &str = "auth.json";
const WEEKLY_PERIOD: &str = "USAGE_PERIOD_TYPE_WEEKLY";

/// The usage host only: Grok is never refreshed (037 decision 14).
pub const HOSTS: HostSet = HostSet {
    owner: "grok",
    hosts: &["cli-chat-proxy.grok.com"],
};

const QUOTA_CHANGED: &str = "Grok quota response changed.";
/// 037c (decision 11): an answer refused by the transport (over the size cap, or not a
/// readable reply) has its own sentence; 037b used the changed-response one meanwhile.
const WORDS: NetWords = NetWords {
    who: "Grok",
    unreachable: "Grok could not be reached.",
    unreadable: "Grok returned unreadable usage data.",
};
const NOT_LOGGED_IN: &str = "Not logged in. Run `grok login`.";
const UNREADABLE_SIGN_IN: &str = "Grok sign-in data could not be read.";
const RATE_LIMITED: &str = "Grok is rate limited. Try again later.";
const NO_WEEKLY: &str = "Grok weekly quota is unavailable for this account.";

/// The file exists but cannot be read or decoded (1.x `GrokCredentialsUnreadable`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable;

/// One usable account entry of `auth.json` (1.x `GrokCredentials`, the fields a read
/// needs); `Debug` shows no token and no entry name.
pub struct Creds {
    token: Secret<String>,
    expiry: Option<Timestamp>,
}

impl std::fmt::Debug for Creds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Creds")
            .field("expiry", &self.expiry)
            .finish_non_exhaustive()
    }
}

/// 1.x `GrokAuthStore.expiration`: the JWT's `exp`, else `expires_at`, else `expires`.
fn expiration(token: &str, entry: &Map<String, Value>) -> Option<Timestamp> {
    jwt_expiration(token)
        .or_else(|| entry.get("expires_at").and_then(provider_datetime))
        .or_else(|| entry.get("expires").and_then(provider_datetime))
}

impl Creds {
    fn from_entry(entry: &Map<String, Value>) -> Option<Self> {
        let token = non_empty(entry.get("key"))?;
        Some(Self {
            token: Secret::new(token.to_owned()),
            expiry: expiration(token, entry),
        })
    }

    /// 1.x `is_expired`: a known expiry has passed.
    pub fn is_expired(&self, now: Timestamp) -> bool {
        self.expiry.is_some_and(|e| now >= e)
    }
}

/// 1.x `_load_path`: the usable entries of `path` in file order; empty when signed out
/// (no file, an empty or blank file, no object, no entry with a `key`).
pub fn load(path: &Path, ctx: &Context<'_>) -> Result<Vec<Creds>, Unreadable> {
    let raw = match foreign::read(path, ctx.owner) {
        Ok(None) => return Ok(Vec::new()),
        Ok(Some(r)) => r,
        Err(_) => return Err(Unreadable),
    };
    let Ok(text) = std::str::from_utf8(raw.expose()) else {
        return Err(Unreadable);
    };
    if text.trim().is_empty() {
        // An emptied file is a logout, not damage.
        return Ok(Vec::new());
    }
    let Ok(root) = hw_core::json::parse(raw.expose(), Limits::DEFAULT, Top::Any) else {
        return Err(Unreadable);
    };
    let Value::Object(map) = root else {
        return Ok(Vec::new());
    };
    let order = object_keys_in_order(raw.expose()).unwrap_or_else(|| map.keys().cloned().collect());
    Ok(order
        .iter()
        .filter_map(|k| match map.get(k) {
            Some(Value::Object(entry)) => Creds::from_entry(entry),
            _ => None,
        })
        .collect())
}

fn storage_failure() -> Reading {
    Reading::errored(UNREADABLE_SIGN_IN, FailureKind::Storage)
}

fn rejected(status: u16) -> bool {
    classify_status(status) == StatusClass::Rejected
}

// The error is the reading shown for the account, moved once per run (no boxing).
#[allow(clippy::result_large_err)]
fn send(ctx: &Context<'_>, c: &Creds, url: &str) -> Result<Reply, Reading> {
    let mut req = Request::get(Target::Declared(url.to_owned()));
    req.headers = vec![
        (
            "Authorization",
            Secret::new(format!("Bearer {}", c.token.expose())),
        ),
        ("X-XAI-Token-Auth", Secret::new("xai-grok-cli".to_owned())),
        ("Accept", Secret::new("application/json".to_owned())),
        (
            "User-Agent",
            Secret::new(format!("Hearthwire/{}", ctx.version)),
        ),
    ];
    req.keep_headers = &["retry-after"];
    ctx.transport
        .send(&HOSTS, &req)
        .map_err(|e| net_failure(WORDS, e))
}

/// 1.x `fetch`, read-only (module docs): each entry in order; the first answer that is
/// not a sign-in problem wins.
pub fn fetch(ctx: &Context<'_>, home: &AccountHome) -> Reading {
    let Some(path) = home.files.first() else {
        return Reading::unauthenticated(NOT_LOGGED_IN);
    };
    let candidates = match load(path, ctx) {
        Ok(c) => c,
        Err(Unreadable) => return storage_failure(),
    };
    if candidates.is_empty() {
        return Reading::unauthenticated(NOT_LOGGED_IN);
    }
    let mut saw_paused = false;
    let mut last_failure: Option<Reading> = None;
    for c in candidates {
        if c.is_expired(ctx.now) {
            saw_paused = true;
            continue;
        }
        let reply = match send(ctx, &c, USAGE_URL) {
            Ok(r) => r,
            Err(r) => {
                last_failure = Some(r);
                continue;
            }
        };
        if rejected(reply.status) {
            saw_paused = true;
            continue;
        }
        if classify_status(reply.status) != StatusClass::Success {
            // Includes 429: no second request to a throttled API.
            return map(&reply, None, ctx.now);
        }
        let plan = send(ctx, &c, SETTINGS_URL).ok();
        return map(&reply, plan.as_ref(), ctx.now);
    }
    if saw_paused {
        return Reading::paused();
    }
    last_failure.unwrap_or_else(|| Reading::errored(WORDS.unreachable, FailureKind::Transient))
}

/// 1.x `GrokProvider.map`.
pub fn map(reply: &Reply, plan: Option<&Reply>, now: Timestamp) -> Reading {
    match classify_status(reply.status) {
        StatusClass::RateLimited => {
            let at = retry_datetime(reply.header("retry-after"), now);
            return Reading::rate_limited(RATE_LIMITED, at);
        }
        StatusClass::Success => {}
        _ => return status_failure(WORDS, reply.status),
    }
    let changed = || Reading::errored(QUOTA_CHANGED, FailureKind::InvalidResponse);
    let body = json_object(reply);
    let Some(config) = body
        .as_ref()
        .and_then(|b| b.get("config"))
        .and_then(Value::as_object)
    else {
        return changed();
    };
    let period = config.get("currentPeriod").and_then(Value::as_object);
    let period_type = period.and_then(|p| non_empty(p.get("type")));
    let reset = period
        .and_then(|p| p.get("end"))
        .and_then(provider_datetime);
    let (Some(period_type), Some(reset)) = (period_type, reset) else {
        return changed();
    };
    let mut windows = Vec::new();
    if period_type == WEEKLY_PERIOD {
        // Not "0 % used": a missing reading keeps the last good one (028 B2).
        let Some(used) = config.get("creditUsagePercent").and_then(number) else {
            return changed();
        };
        windows.extend(window(MetricId::Weekly, "Weekly", used, Some(reset)));
    }
    if windows.is_empty() {
        return Reading::errored(NO_WEEKLY, FailureKind::InvalidResponse);
    }
    let plan = plan
        .filter(|p| classify_status(p.status) == StatusClass::Success)
        .and_then(json_object)
        .and_then(|b| non_empty(b.get("subscription_tier_display")).map(str::to_owned));
    Reading::ok_usage(plan, windows, None, now)
}

#[cfg(test)]
#[path = "grok_tests.rs"]
mod tests;
