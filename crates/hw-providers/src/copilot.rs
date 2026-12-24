//! GitHub Copilot (1.x `providers/copilot.py`).
//!
//! - Sign-in, in 1.x order, all read only: `<config>/github-copilot/apps.json`, then
//!   `hosts.json` (the `oauth_token` of the first `github.com` or `github.com:*` entry, in
//!   file order), then the GitHub CLI's `<config>/gh/hosts.yml` (the `oauth_token` of the
//!   `github.com:` block), then the keyring item `service="gh:github.com"` (a
//!   `go-keyring-base64:` value decoded). This module runs no program (never `gh` or
//!   another CLI that could prompt); the keyring lookup is 036's, which runs the
//!   read-only `secret-tool lookup` (as 1.x did). Nothing is ever written.
//! - Usage: `GET https://api.github.com/copilot_internal/user`. Windows Credits
//!   (premium interactions, a monthly window, valid for Copilot in v3), Chat and
//!   Completions; unlimited and zero-entitlement buckets are not shown.
//! - Rate limits (030 item 4): a `429`, or a `403` with `x-ratelimit-remaining: 0` or a
//!   `Retry-After`, is `rate_limited` (the wait: `Retry-After`, else `x-ratelimit-reset`,
//!   else 5 minutes, at most an hour); any other `401`/`403` is "GitHub token expired".
//!   There is no refresh (a GitHub token is renewed by its own tool).

use std::path::Path;

use hw_contract::catalog::MetricId;
use hw_contract::model::Window;
use hw_contract::time::Timestamp;
use hw_contract::vocab::FailureKind;
use hw_core::foreign;
use hw_core::json::Limits;
use hw_core::secret::Secret;
use hw_core::transport::{HostSet, Reply, Request, Target};
use serde_json::{Map, Value};

use crate::base::{
    NetWords, Reading, StatusClass, classify_status, json_object, net_failure, status_failure,
    window,
};
use crate::ctx::{AccountHome, Context};
use crate::parse::{
    non_empty, number, object_keys_in_order, provider_datetime, reset_epoch_datetime,
    retry_datetime, title_case, unwrap_go_keyring,
};

pub const USAGE_URL: &str = "https://api.github.com/copilot_internal/user";
pub const KEYRING_SERVICE: &str = "gh:github.com";

pub const HOSTS: HostSet = HostSet {
    owner: "copilot",
    hosts: &["api.github.com"],
};

const CHANGED: &str = "Copilot usage response changed.";
/// 037c (decision 11): an answer refused by the transport (over the size cap, or not a
/// readable reply) has its own sentence; 037b used the changed-response one meanwhile.
const WORDS: NetWords = NetWords {
    who: "Copilot",
    unreachable: "GitHub Copilot could not be reached.",
    unreadable: "Copilot returned unreadable usage data.",
};
const NOT_LOGGED_IN: &str = "Not logged in. Sign in to GitHub Copilot or run `gh auth login`.";
const RATE_LIMITED: &str = "GitHub Copilot is rate limited. Try again later.";
const TOKEN_EXPIRED: &str = "GitHub token expired. Run `gh auth login` again.";
const UNAVAILABLE: &str = "Copilot usage data is unavailable for this account.";

/// The file text of `path` as UTF-8, or `None` (missing, unreadable, not ours, not UTF-8:
/// the next source, as 1.x skipped an `OSError` or a `UnicodeDecodeError`).
fn text_of(path: &Path, ctx: &Context<'_>) -> Option<Secret<Vec<u8>>> {
    let raw = foreign::read(path, ctx.owner).ok()??;
    std::str::from_utf8(raw.expose()).ok()?;
    Some(raw)
}

/// 1.x `oauth_token`: the first `github.com` (or `github.com:<port>`) entry's
/// `oauth_token`, in file order.
pub fn oauth_token(raw: &[u8]) -> Option<Secret<String>> {
    let root = hw_core::json::parse_object(raw, Limits::DEFAULT).ok()?;
    let order = object_keys_in_order(raw).unwrap_or_else(|| root.keys().cloned().collect());
    order.iter().find_map(|host| {
        if host != "github.com" && !host.starts_with("github.com:") {
            return None;
        }
        let entry = root.get(host)?.as_object()?;
        non_empty(entry.get("oauth_token")).map(|t| Secret::new(t.to_owned()))
    })
}

/// 1.x `yaml_value(text, "oauth_token")`: the value in the `github.com:` block (a line
/// without leading white space starts a block), quotes stripped from both ends.
pub fn yaml_oauth_token(text: &str) -> Option<Secret<String>> {
    const PREFIX: &str = "oauth_token:";
    let mut in_host = false;
    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.chars().next().is_some_and(|c| !c.is_whitespace()) {
            in_host = line.trim().starts_with("github.com:");
            continue;
        }
        if !in_host {
            continue;
        }
        if let Some(rest) = line.trim().strip_prefix(PREFIX) {
            let v = rest.trim().trim_matches(['"', '\'']).trim();
            return (!v.is_empty()).then(|| Secret::new(v.to_owned()));
        }
    }
    None
}

/// 1.x `CopilotAuthStore.load_token`: the sources in order (module docs).
pub fn load_token(ctx: &Context<'_>, home: &AccountHome) -> Option<Secret<String>> {
    let mut files = home.files.iter();
    for path in files.by_ref().take(2) {
        if let Some(t) = text_of(path, ctx).and_then(|raw| oauth_token(raw.expose())) {
            return Some(t);
        }
    }
    if let Some(yml) = files.next()
        && let Some(raw) = text_of(yml, ctx)
        && let Some(t) = std::str::from_utf8(raw.expose())
            .ok()
            .and_then(yaml_oauth_token)
    {
        return Some(t);
    }
    let raw = ctx.keyring.lookup(&[("service", KEYRING_SERVICE)])?;
    unwrap_go_keyring(raw.expose())
}

// The error is the reading shown for the account, moved once per run (no boxing).
#[allow(clippy::result_large_err)]
fn send(ctx: &Context<'_>, token: &str) -> Result<Reply, Reading> {
    let mut req = Request::get(Target::Declared(USAGE_URL.to_owned()));
    req.headers = vec![
        ("Authorization", Secret::new(format!("token {token}"))),
        ("Accept", Secret::new("application/json".to_owned())),
        ("Editor-Version", Secret::new("vscode/1.96.2".to_owned())),
        (
            "Editor-Plugin-Version",
            Secret::new("copilot-chat/0.26.7".to_owned()),
        ),
        (
            "User-Agent",
            Secret::new("GitHubCopilotChat/0.26.7".to_owned()),
        ),
        ("X-Github-Api-Version", Secret::new("2025-04-01".to_owned())),
    ];
    req.keep_headers = &["retry-after", "x-ratelimit-remaining", "x-ratelimit-reset"];
    ctx.transport
        .send(&HOSTS, &req)
        .map_err(|e| net_failure(WORDS, e))
}

/// 1.x `_is_rate_limited` (from burakgon/ai-usage-kde-widget #4, MIT).
fn is_rate_limited(reply: &Reply) -> bool {
    reply.status == 429
        || (reply.status == 403
            && (reply.header("x-ratelimit-remaining").map(str::trim) == Some("0")
                || reply.header("retry-after").is_some()))
}

/// 1.x `_retry_at`: `Retry-After`, else `x-ratelimit-reset`, else 5 minutes.
fn retry_at(reply: &Reply, now: Timestamp) -> Timestamp {
    let retry_after = reply.header("retry-after");
    match (retry_after, reply.header("x-ratelimit-reset")) {
        (None, Some(reset)) => reset_epoch_datetime(Some(reset), now),
        _ => retry_datetime(retry_after, now),
    }
}

/// 1.x `fetch`.
pub fn fetch(ctx: &Context<'_>, home: &AccountHome) -> Reading {
    let Some(token) = load_token(ctx, home) else {
        return Reading::unauthenticated(NOT_LOGGED_IN);
    };
    let reply = match send(ctx, token.expose()) {
        Ok(r) => r,
        Err(r) => return r,
    };
    if is_rate_limited(&reply) {
        return Reading::rate_limited(RATE_LIMITED, retry_at(&reply, ctx.now));
    }
    if classify_status(reply.status) == StatusClass::Rejected {
        return Reading::unauthenticated(TOKEN_EXPIRED);
    }
    map(&reply, ctx.now)
}

/// 1.x `_quota_window`.
fn quota_window(
    v: Option<&Value>,
    metric: MetricId,
    caption: &'static str,
    reset: Option<Timestamp>,
) -> Option<Window> {
    let v = v?.as_object()?;
    let entitlement = v.get("entitlement").and_then(number);
    let remaining = v.get("remaining").and_then(number);
    if v.get("unlimited") == Some(&Value::Bool(true))
        || matches!(entitlement, Some(e) if e == -1.0 || e == 0.0)
        || remaining == Some(-1.0)
    {
        return None;
    }
    let used = match (
        v.get("percent_remaining").and_then(number),
        entitlement,
        remaining,
    ) {
        (Some(p), _, _) => 100.0 - p,
        (None, Some(e), Some(r)) if e > 0.0 => 100.0 - (r / e) * 100.0,
        _ => return None,
    };
    window(metric, caption, used, reset)
}

/// 1.x `CopilotProvider.map`.
pub fn map(reply: &Reply, now: Timestamp) -> Reading {
    if classify_status(reply.status) != StatusClass::Success {
        return status_failure(WORDS, reply.status);
    }
    let Some(body) = json_object(reply) else {
        return Reading::errored(CHANGED, FailureKind::InvalidResponse);
    };
    let reset = body
        .get("quota_reset_date")
        .and_then(provider_datetime)
        .or_else(|| {
            body.get("limited_user_reset_date")
                .and_then(provider_datetime)
        });
    let empty = Map::new();
    let snapshots = body
        .get("quota_snapshots")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut windows: Vec<Window> = [
        ("premium_interactions", MetricId::Credits, "Credits"),
        ("chat", MetricId::Chat, "Chat"),
        ("completions", MetricId::Completions, "Completions"),
    ]
    .into_iter()
    .filter_map(|(k, m, c)| quota_window(snapshots.get(k), m, c, reset))
    .collect();
    if windows.is_empty() {
        let limited = body
            .get("limited_user_quotas")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let monthly = body
            .get("monthly_quotas")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        for (k, m, c) in [
            ("chat", MetricId::Chat, "Chat"),
            ("completions", MetricId::Completions, "Completions"),
        ] {
            let total = monthly.get(k).and_then(number);
            let remaining = limited.get(k).and_then(number);
            if let (Some(t), Some(r)) = (total, remaining)
                && t > 0.0
            {
                windows.extend(window(m, c, ((t - r) / t) * 100.0, reset));
            }
        }
    }
    if windows.is_empty() && body.get("token_based_billing") != Some(&Value::Bool(true)) {
        return Reading::errored(UNAVAILABLE, FailureKind::InvalidResponse);
    }
    let plan = non_empty(body.get("copilot_plan")).map(title_case);
    Reading::ok_usage(plan, windows, None, now)
}

#[cfg(test)]
#[path = "copilot_tests.rs"]
mod tests;
