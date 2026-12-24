//! Grok (1.x `providers/grok.py`).
//!
//! - Sign-in: `~/.grok/auth.json`, an object of account entries (`"<user>::<client>"`),
//!   each with `key` (the access token), `refresh_token` (or `refresh`), `expires_at` (or
//!   `expires`) and an optional `oidc_client_id`. Entries are tried in file order.
//! - Usage: `GET https://cli-chat-proxy.grok.com/v1/billing?format=credits`, then the plan
//!   from `GET .../v1/settings`. One window, Weekly (028 B2: a weekly period without
//!   `creditUsagePercent` is a changed response, never "0 % used").
//! - Read-only by default (plan Q4, 037 decisions 3 and 5): a token within 5 minutes of its
//!   expiry is still used while it has not expired; an expired or refused token is
//!   `paused` with no refresh. With `--refresh=grok`: the Grok CLI has no known lock of its
//!   own, so a refresh runs only under Omarchy's account lock `<home>.lock` (037c lists
//!   the homes); otherwise it is skipped (fail closed) and the read-only rule applies, as
//!   for Codex. Under the lock: the 1.x refresh (re-read, one POST per refresh token,
//!   compare-before-write through `hw_core::foreign::replace`, `refresh.rs` rules).

use std::path::{Path, PathBuf};

use hw_contract::catalog::{MetricId, ProviderId};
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
    add_micros, jwt_expiration, micros, non_empty, number, object_keys_in_order, provider_datetime,
    retry_datetime, seconds_to_micros,
};
use crate::refresh::{self, LockFail, Posted};

pub const USAGE_URL: &str = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";
pub const SETTINGS_URL: &str = "https://cli-chat-proxy.grok.com/v1/settings";
pub const REFRESH_URL: &str = "https://auth.x.ai/oauth2/token";
pub const DEFAULT_CLIENT_ID: &str = "b1a00492-073a-47ea-816f-4c329264a828";
/// The sign-in file in the Grok home.
pub const AUTH_FILE: &str = "auth.json";
const WEEKLY_PERIOD: &str = "USAGE_PERIOD_TYPE_WEEKLY";
const REFRESH_WINDOW_US: i64 = 300 * 1_000_000;

pub const HOSTS: HostSet = HostSet {
    owner: "grok",
    hosts: &["cli-chat-proxy.grok.com", "auth.x.ai"],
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
const SESSION_EXPIRED: &str = "Grok session expired. Run `grok login`.";
const UNREADABLE_SIGN_IN: &str = "Grok sign-in data could not be read.";
const RATE_LIMITED: &str = "Grok is rate limited. Try again later.";
const NO_WEEKLY: &str = "Grok weekly quota is unavailable for this account.";
const COULD_NOT_REFRESH: &str = "Grok could not refresh its session.";
const NOT_UPDATED: &str = "Grok credentials could not be updated.";
const BEING_REFRESHED: &str = "Grok is being refreshed by another process. Try again shortly.";

/// The file exists but cannot be read or decoded (1.x `GrokCredentialsUnreadable`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable;

/// One usable account entry of `auth.json` (1.x `GrokCredentials`); `Debug` shows no
/// token and no entry name.
pub struct Creds {
    entry_key: String,
    token: Secret<String>,
    /// Empty when the entry has none.
    refresh: Secret<String>,
    expiry: Option<Timestamp>,
    client_id: String,
    path: PathBuf,
    /// The file as read (compare-before-write).
    raw: Secret<Vec<u8>>,
}

impl std::fmt::Debug for Creds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Creds")
            .field("expiry", &self.expiry)
            .field("has_refresh", &!self.refresh.expose().is_empty())
            .finish_non_exhaustive()
    }
}

/// 1.x `GrokAuthStore.expiration`: the JWT's `exp`, else `expires_at`, else `expires`.
fn expiration(token: &str, entry: &Map<String, Value>) -> Option<Timestamp> {
    jwt_expiration(token)
        .or_else(|| entry.get("expires_at").and_then(provider_datetime))
        .or_else(|| entry.get("expires").and_then(provider_datetime))
}

/// 1.x `GrokAuthStore.client_id`: `oidc_client_id`, else the entry name after its last
/// `::`, else the CLI's default.
fn client_id(entry_key: &str, entry: &Map<String, Value>) -> String {
    if let Some(id) = non_empty(entry.get("oidc_client_id")) {
        return id.to_owned();
    }
    let suffix = entry_key.rsplit("::").next().unwrap_or("").trim();
    if suffix.is_empty() {
        DEFAULT_CLIENT_ID.to_owned()
    } else {
        suffix.to_owned()
    }
}

impl Creds {
    fn from_entry(
        entry_key: &str,
        entry: &Map<String, Value>,
        path: &Path,
        raw: &[u8],
    ) -> Option<Self> {
        let token = non_empty(entry.get("key"))?;
        let refresh = non_empty(entry.get("refresh_token"))
            .or_else(|| non_empty(entry.get("refresh")))
            .unwrap_or("");
        Some(Self {
            entry_key: entry_key.to_owned(),
            token: Secret::new(token.to_owned()),
            refresh: Secret::new(refresh.to_owned()),
            expiry: expiration(token, entry),
            client_id: client_id(entry_key, entry),
            path: path.to_path_buf(),
            raw: Secret::new(raw.to_vec()),
        })
    }

    /// 1.x `needs_refresh`: within 5 minutes of a known expiry.
    pub fn needs_refresh(&self, now: Timestamp) -> bool {
        self.expiry
            .is_some_and(|e| micros(e) - micros(now) <= REFRESH_WINDOW_US)
    }

    /// 1.x `is_expired`: a known expiry has passed.
    pub fn is_expired(&self, now: Timestamp) -> bool {
        self.expiry.is_some_and(|e| now >= e)
    }

    fn adopt(&mut self, live: Self) {
        *self = live;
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
            Some(Value::Object(entry)) => Creds::from_entry(k, entry, path, raw.expose()),
            _ => None,
        })
        .collect())
}

/// 1.x `reload`: the same entry from the same file; `None` when it is gone.
fn reload(c: &Creds, ctx: &Context<'_>) -> Result<Option<Creds>, Unreadable> {
    Ok(load(&c.path, ctx)?
        .into_iter()
        .find(|x| x.entry_key == c.entry_key))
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

/// 1.x `fetch`: each entry in order; the first answer that is not a sign-in problem wins.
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
    let refresh_on = ctx.refresh_on(ProviderId::Grok);
    let mut saw_expired = false;
    let mut saw_paused = false;
    let mut last_failure: Option<Reading> = None;
    for mut c in candidates {
        if c.needs_refresh(ctx.now) {
            let outcome = if refresh_on {
                refresh(ctx, home, &mut c, false)
            } else {
                Outcome::Skipped
            };
            match outcome {
                Outcome::Refreshed => {}
                Outcome::Gone => {
                    saw_expired = true;
                    continue;
                }
                // Refresh off, or skipped: the read-only rule (037 decision 5).
                Outcome::Skipped => {
                    if c.is_expired(ctx.now) {
                        saw_paused = true;
                        continue;
                    }
                }
                Outcome::Failed(failure) => {
                    let storage = failure
                        .as_ref()
                        .is_some_and(|f| f.failure_kind == Some(FailureKind::Storage));
                    if storage || c.is_expired(ctx.now) {
                        match failure {
                            Some(f) => return *f,
                            None => {
                                saw_expired = true;
                                continue;
                            }
                        }
                    }
                    // The access token is still valid: an early refresh that failed (or
                    // is blocked by another process) is not fatal.
                }
            }
        }
        let mut reply = match send(ctx, &c, USAGE_URL) {
            Ok(r) => r,
            Err(r) => {
                last_failure = Some(r);
                continue;
            }
        };
        if rejected(reply.status) {
            let outcome = if refresh_on {
                refresh(ctx, home, &mut c, true)
            } else {
                Outcome::Skipped
            };
            match outcome {
                Outcome::Refreshed => {}
                // The token was refused and is not refreshed: paused, as refresh off.
                Outcome::Skipped => {
                    saw_paused = true;
                    continue;
                }
                Outcome::Gone | Outcome::Failed(None) => {
                    saw_expired = true;
                    continue;
                }
                Outcome::Failed(Some(f)) => return *f,
            }
            reply = match send(ctx, &c, USAGE_URL) {
                Ok(r) => r,
                Err(r) => {
                    last_failure = Some(r);
                    continue;
                }
            };
        }
        if rejected(reply.status) {
            saw_expired = true;
            continue;
        }
        if classify_status(reply.status) != StatusClass::Success {
            // Includes 429: no second request to a throttled API.
            return map(&reply, None, ctx.now);
        }
        let plan = send(ctx, &c, SETTINGS_URL).ok();
        return map(&reply, plan.as_ref(), ctx.now);
    }
    if saw_expired {
        return Reading::unauthenticated(SESSION_EXPIRED);
    }
    if saw_paused {
        return Reading::paused();
    }
    last_failure.unwrap_or_else(|| Reading::errored(WORDS.unreachable, FailureKind::Transient))
}

/// What a refresh gave (1.x `RefreshOutcome` with its failure).
#[derive(Debug)]
enum Outcome {
    /// New tokens (or ones rotated by another process) are in the caller's `Creds`.
    Refreshed,
    /// Skipped before anything was sent or written (no safe lock): the read-only rule.
    Skipped,
    /// The file was deleted or emptied, or the entry is gone (1.x `SOURCE_GONE`).
    Gone,
    /// Not refreshed, with the failure to show (`None`: the grant was refused, there is
    /// no refresh token, or this run already sent it).
    Failed(Option<Box<Reading>>),
}

fn failed(r: Reading) -> Outcome {
    Outcome::Failed(Some(Box::new(r)))
}

/// 1.x `_refresh`: the tool's lock (Omarchy's, `refresh.rs` rule 1), then the locked part.
fn refresh(ctx: &Context<'_>, home: &AccountHome, c: &mut Creds, rejected: bool) -> Outcome {
    let held = match refresh::take(ctx, home) {
        Ok(h) => h,
        Err(LockFail::Busy) => {
            return failed(Reading::errored(BEING_REFRESHED, FailureKind::Transient));
        }
        Err(LockFail::Unsafe) => return Outcome::Skipped,
    };
    refresh_locked(ctx, c, rejected, &held)
}

/// 1.x `GrokAuthStore.save`: `json.dumps(indent=2, sort_keys=True, ensure_ascii=False)`
/// of the document with the entry's new fields (serde_json's map is sorted as
/// `sort_keys`).
fn saved_bytes(
    old_raw: &[u8],
    entry_key: &str,
    fields: &[(&str, String)],
) -> Option<Secret<Vec<u8>>> {
    let mut doc = hw_core::json::parse_object(old_raw, Limits::DEFAULT).ok()?;
    let entry = doc.get_mut(entry_key)?.as_object_mut()?;
    for (k, v) in fields {
        entry.insert((*k).to_owned(), Value::String(v.clone()));
    }
    let bytes = serde_json::to_vec_pretty(&Value::Object(std::mem::take(&mut doc))).ok()?;
    Some(Secret::new(bytes))
}

/// 1.x `_refresh_locked` under `held`.
fn refresh_locked(
    ctx: &Context<'_>,
    c: &mut Creds,
    rejected: bool,
    held: &refresh::Held,
) -> Outcome {
    // Another process may have rotated the tokens while we waited.
    let live = match reload(c, ctx) {
        // Nothing could be written back safely, so keep the token unspent.
        Err(Unreadable) => return failed(storage_failure()),
        Ok(None) => return Outcome::Gone,
        Ok(Some(l)) => l,
    };
    let token_changed = live.token.expose() != c.token.expose();
    let changed = token_changed || live.refresh.expose() != c.refresh.expose();
    c.adopt(live);
    if changed {
        if !rejected && !c.needs_refresh(ctx.now) {
            return Outcome::Refreshed;
        }
        if rejected && token_changed {
            return Outcome::Refreshed;
        }
    }
    let token = Secret::new(c.refresh.expose().clone());
    if token.expose().is_empty() || ctx.memo.check_and_note(token.expose()) {
        return Outcome::Failed(None);
    }
    let body = Secret::new(refresh::form(&[
        ("grant_type", "refresh_token"),
        ("client_id", &c.client_id),
        ("refresh_token", token.expose()),
    ]));
    let headers = vec![
        (
            "Content-Type",
            Secret::new("application/x-www-form-urlencoded".to_owned()),
        ),
        ("Accept", Secret::new("application/json".to_owned())),
    ];
    let reply =
        match refresh::post_keeping(ctx, &HOSTS, REFRESH_URL, body, headers, &["retry-after"]) {
            Posted::Reply(r) => r,
            // It may have spent the token (refresh.rs rule 4): new tokens in the file are
            // used, else the 1.x failure; the token is never sent again.
            Posted::MaybeUsed => {
                return match reload(c, ctx) {
                    Ok(Some(after))
                        if after.token.expose() != c.token.expose()
                            || after.refresh.expose() != c.refresh.expose() =>
                    {
                        c.adopt(after);
                        Outcome::Refreshed
                    }
                    _ => failed(Reading::errored(COULD_NOT_REFRESH, FailureKind::Transient)),
                };
            }
            Posted::NotSent(_) => {
                return failed(Reading::errored(COULD_NOT_REFRESH, FailureKind::Transient));
            }
        };
    match classify_status(reply.status) {
        StatusClass::RateLimited => {
            let at = retry_datetime(reply.header("retry-after"), ctx.now);
            return failed(Reading::rate_limited(RATE_LIMITED, at));
        }
        StatusClass::Server => {
            return failed(Reading::errored(COULD_NOT_REFRESH, FailureKind::Transient));
        }
        StatusClass::Success => {}
        // The grant itself was refused (a 3xx too: never followed).
        _ => return Outcome::Failed(None),
    }
    let body = json_object(&reply);
    let Some(access) = body.as_ref().and_then(|b| non_empty(b.get("access_token"))) else {
        return Outcome::Failed(None);
    };
    let access = access.to_owned();
    let mut fields = vec![("key", access.clone())];
    if let Some(t) = body
        .as_ref()
        .and_then(|b| non_empty(b.get("refresh_token")))
    {
        fields.push(("refresh_token", t.to_owned()));
    }
    if let Some(t) = body.as_ref().and_then(|b| non_empty(b.get("id_token"))) {
        fields.push(("id_token", t.to_owned()));
    }
    // 1.x: now + expires_in, else the JWT's exp. A value out of range (R5) counts as
    // missing (1.x raised OverflowError).
    let expires = body
        .as_ref()
        .and_then(|b| b.get("expires_in"))
        .and_then(number)
        .and_then(seconds_to_micros)
        .and_then(|us| add_micros(ctx.now, us))
        .or_else(|| jwt_expiration(&access));
    if let Some(at) = expires {
        fields.push(("expires_at", at.to_python_iso()));
    }
    let Some(bytes) = saved_bytes(c.raw.expose(), &c.entry_key, &fields) else {
        return failed(Reading::errored(NOT_UPDATED, FailureKind::Storage));
    };
    if !held.still_held()
        || foreign::replace(&c.path, bytes.expose(), c.raw.expose(), ctx.owner).is_err()
    {
        // The old refresh token is spent: a storage failure, never a sign-out.
        return failed(Reading::errored(NOT_UPDATED, FailureKind::Storage));
    }
    let saved = hw_core::json::parse_object(bytes.expose(), Limits::DEFAULT)
        .ok()
        .and_then(|doc| match doc.get(&c.entry_key) {
            Some(Value::Object(e)) => Creds::from_entry(&c.entry_key, e, &c.path, bytes.expose()),
            _ => None,
        });
    match saved {
        Some(s) => {
            c.adopt(s);
            Outcome::Refreshed
        }
        None => failed(Reading::errored(NOT_UPDATED, FailureKind::Storage)),
    }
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
