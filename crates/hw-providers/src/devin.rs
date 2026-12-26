//! Devin (1.x `providers/devin.py`), read-only in every mode: 1.x never refreshed a Devin
//! sign-in (an API key), so there is nothing to refresh and nothing is ever written.
//!
//! - Sign-ins, in 1.x order: the CLI's `<data>/devin/credentials.toml`
//!   (`windsurf_api_key`, optional `api_server_url`), then the editor's `state.vscdb`
//!   (`<config>/Devin/...`, then `<config>/devin/...`; the `windsurfAuthStatus` item's
//!   `apiKey`), the second only when it differs. The file is read through
//!   `hw_core::foreign::read` (a regular file of the session user, a link followed as
//!   1.x); the database through `cursor::read_items`, with every rule of Cursor's
//!   read-only open (`mode=ro&immutable=1`, the checked name, `NOFOLLOW`, `query_only`)
//!   and of its read (037 audit M1: `ItemTable` must be a plain table, the hardened
//!   connection, the 2 s deadline, the 1 MiB value cap).
//! - The key goes in the body of one POST to `GetUserStatus` (1.x). The server is
//!   `https://server.codeium.com` unless the file names another one: plan §2.5 restricts
//!   that to the vendor's hosts (`HOSTS`). A server outside them is never sent the key:
//!   that sign-in is refused like a configuration refusal ("Devin could not be
//!   reached.", no failure kind) and the next one is tried. A value that is not an https
//!   URL is no server, so the default one is used (1.x).
//! - 1.x failure rules: a request that fails goes on to the next sign-in; 401/403 too,
//!   and when every sign-in was refused it is "Devin session expired" (an API key has no
//!   refresh, so not `paused`, as Copilot's GitHub token).

use std::path::Path;

use hw_contract::catalog::MetricId;
use hw_contract::time::Timestamp;
use hw_contract::vocab::FailureKind;
use hw_core::foreign;
use hw_core::json::Limits;
use hw_core::secret::Secret;
use hw_core::transport::{HostSet, Method, NetError, Reply, Request, Target};
use hw_core::url::{Scheme, Url};
use serde_json::{Map, Value};

use crate::base::{
    NetWords, Reading, StatusClass, classify_status, json_object, net_failure, status_failure,
    window,
};
use crate::ctx::{AccountHome, Context};
use crate::parse::{non_empty, number, provider_datetime, retry_datetime};

pub const DEFAULT_SERVER: &str = "https://server.codeium.com";
/// The usage call below a server (1.x `f"{server}/{SERVICE}/GetUserStatus"`).
pub const SERVICE_PATH: &str = "/exa.seat_management_pb.SeatManagementService/GetUserStatus";
/// The usage URL on the default server.
pub const USAGE_URL: &str =
    "https://server.codeium.com/exa.seat_management_pb.SeatManagementService/GetUserStatus";

/// The vendor's hosts (plan §2.5): the only servers a Devin key is ever sent to.
pub const HOSTS: HostSet = HostSet {
    owner: "devin",
    hosts: &["server.codeium.com"],
};

/// The CLI's sign-in file (in `<data>/devin/`).
pub const CREDENTIALS_FILE: &str = "credentials.toml";
/// The editor's `ItemTable` key.
pub const STATE_KEY: &str = "windsurfAuthStatus";
/// 1.x `VERSION` (the editor version Devin's server expects).
pub const VERSION: &str = "1.108.2";

const WORDS: NetWords = NetWords {
    who: "Devin",
    unreachable: "Devin could not be reached.",
    unreadable: "Devin returned unreadable usage data.",
};
const NOT_LOGGED_IN: &str = "Not logged in. Run `devin auth login`.";
const SESSION_EXPIRED: &str = "Devin session expired. Run `devin auth login`.";
const RATE_LIMITED: &str = "Devin is rate limited. Try again later.";
const CHANGED: &str = "Devin quota response changed.";
const UNAVAILABLE: &str = "Devin quota data is unavailable.";

/// Where a sign-in's key goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Server {
    /// The default server (none named, or a value that is no https URL: 1.x).
    Default,
    /// A vendor host the file names: its base URL (no trailing `/`).
    Vendor(String),
    /// A host outside `HOSTS`: the key is never sent (plan §2.5).
    Refused,
}

/// One sign-in (1.x `DevinCredentials`); `Debug` shows no key.
pub struct Creds {
    api_key: Secret<String>,
    pub server: Server,
}

impl std::fmt::Debug for Creds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Creds")
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Creds {
    /// 1.x de-duplicates the sign-ins by value (key and server).
    fn eq(&self, other: &Self) -> bool {
        self.api_key.expose() == other.api_key.expose() && self.server == other.server
    }
}

/// 1.x `read_toml_string`: the first line `key = value`; a quoted value up to its closing
/// quote (stripped), else the text before a `#`; empty is none.
pub fn read_toml_string(text: &str, key: &str) -> Option<String> {
    for raw in text.lines() {
        let Some((k, v)) = raw.split_once('=') else {
            continue;
        };
        if k.trim() != key {
            continue;
        }
        let value = v.trim();
        let first = value.chars().next()?;
        let value = if first == '"' || first == '\'' {
            let end = value[1..].find(first)? + 1;
            value[1..end].trim()
        } else {
            value.split('#').next().unwrap_or("").trim()
        };
        return (!value.is_empty()).then(|| value.to_owned());
    }
    None
}

/// 1.x `clean_server_url`, with the 2.0 vendor-host rule (module docs).
pub fn server_of(value: Option<&str>) -> Server {
    let Some(text) = value.map(str::trim) else {
        return Server::Default;
    };
    let base = text.trim_end_matches('/');
    let Ok(url) = Url::parse(base) else {
        return Server::Default;
    };
    if url.scheme != Scheme::Https {
        return Server::Default;
    }
    if url.query.is_some() || !HOSTS.allows(&url.host.to_string(), url.effective_port()) {
        return Server::Refused;
    }
    let canonical = url.request_string();
    Server::Vendor(canonical.trim_end_matches('/').to_owned())
}

/// 1.x `load_file`: the CLI's `credentials.toml`.
fn load_file(path: &Path, ctx: &Context<'_>) -> Option<Creds> {
    let raw = foreign::read(path, ctx.owner).ok()??;
    let text = std::str::from_utf8(raw.expose()).ok()?;
    let key = read_toml_string(text, "windsurf_api_key")?;
    let server = server_of(read_toml_string(text, "api_server_url").as_deref());
    Some(Creds {
        api_key: Secret::new(key),
        server,
    })
}

/// 1.x `load_app`: the first editor database whose `windsurfAuthStatus` has an `apiKey`.
fn load_app(paths: &[&std::path::PathBuf], ctx: &Context<'_>) -> Option<Creds> {
    for path in paths {
        let Some([Some(raw)]) = crate::cursor::read_items(path, ctx.owner, [STATE_KEY]) else {
            continue;
        };
        let Ok(doc) = hw_core::json::parse_object(raw.expose().as_bytes(), Limits::DEFAULT) else {
            continue;
        };
        if let Some(key) = non_empty(doc.get("apiKey")) {
            return Some(Creds {
                api_key: Secret::new(key.to_owned()),
                server: Server::Default,
            });
        }
    }
    None
}

/// 1.x `load_candidates`: the file's sign-in, then the editor's when it differs.
pub fn candidates(ctx: &Context<'_>, home: &AccountHome) -> Vec<Creds> {
    let (files, dbs): (Vec<&std::path::PathBuf>, Vec<&std::path::PathBuf>) = home
        .files
        .iter()
        .partition(|p| p.file_name().is_some_and(|n| n == CREDENTIALS_FILE));
    let mut out = Vec::new();
    if let Some(c) = files.first().and_then(|p| load_file(p, ctx)) {
        out.push(c);
    }
    if let Some(c) = load_app(&dbs, ctx)
        && !out.contains(&c)
    {
        out.push(c);
    }
    out
}

/// The 1.x request body, keys in 1.x order (`json.dumps` with `(",", ":")`), written
/// straight into the secret buffer (no plain copy of the key is left).
fn body(api_key: &str) -> Secret<Vec<u8>> {
    // Room for the worst escaping (`\u00XX` per byte): the buffer never moves.
    let mut out = Secret::new(Vec::with_capacity(160 + 6 * api_key.len()));
    let buf = out.expose_mut();
    buf.extend_from_slice(b"{\"metadata\":{\"apiKey\":");
    // A `&str` is written as a JSON string; it cannot fail on a Vec.
    let _ = serde_json::to_writer(&mut *buf, api_key);
    let v = format!("\"{VERSION}\"");
    buf.extend_from_slice(b",\"ideName\":\"devin\",\"ideVersion\":");
    buf.extend_from_slice(v.as_bytes());
    buf.extend_from_slice(b",\"extensionName\":\"devin\",\"extensionVersion\":");
    buf.extend_from_slice(v.as_bytes());
    buf.extend_from_slice(b",\"locale\":\"en\"}}");
    out
}

fn post(ctx: &Context<'_>, url: String, c: &Creds) -> Result<Reply, NetError> {
    let mut req = Request::get(Target::Declared(url));
    req.method = Method::Post;
    req.body = Some(body(c.api_key.expose()));
    req.headers = vec![
        ("Content-Type", Secret::new("application/json".to_owned())),
        ("Connect-Protocol-Version", Secret::new("1".to_owned())),
    ];
    req.keep_headers = &["retry-after"];
    ctx.transport.send(&HOSTS, &req)
}

/// 1.x `fetch`, read-only (module docs).
pub fn fetch(ctx: &Context<'_>, home: &AccountHome) -> Reading {
    let candidates = candidates(ctx, home);
    if candidates.is_empty() {
        return Reading::unauthenticated(NOT_LOGGED_IN);
    }
    let mut saw_authentication = false;
    let mut failure: Option<Reading> = None;
    for c in &candidates {
        let url = match &c.server {
            Server::Default => USAGE_URL.to_owned(),
            Server::Vendor(base) => format!("{base}{SERVICE_PATH}"),
            Server::Refused => {
                // Never sent (plan §2.5): a configuration refusal, no failure kind.
                failure.get_or_insert_with(|| net_failure(WORDS, NetError::HostNotAllowed));
                continue;
            }
        };
        let reply = match post(ctx, url, c) {
            Ok(r) => r,
            Err(e) => {
                failure.get_or_insert_with(|| net_failure(WORDS, e));
                continue;
            }
        };
        if classify_status(reply.status) == StatusClass::Rejected {
            saw_authentication = true;
            continue;
        }
        return map(&reply, ctx.now);
    }
    if saw_authentication {
        return Reading::unauthenticated(SESSION_EXPIRED);
    }
    failure.unwrap_or_else(|| Reading::errored(WORDS.unreachable, FailureKind::Transient))
}

/// 1.x `_remaining_percent`: proto3 JSON leaves out a zero, so a quota with a reset time
/// and no share has none left (fully used; upstream #4).
fn remaining(status: &Map<String, Value>, share: &str, reset: &str) -> Option<f64> {
    match status.get(share).filter(|v| !v.is_null()) {
        None => status.get(reset).and_then(provider_datetime).map(|_| 0.0),
        Some(v) => number(v),
    }
}

/// 1.x `DevinProvider.map`.
pub fn map(reply: &Reply, now: Timestamp) -> Reading {
    match classify_status(reply.status) {
        StatusClass::RateLimited => {
            return Reading::rate_limited(
                RATE_LIMITED,
                retry_datetime(reply.header("retry-after"), now),
            );
        }
        StatusClass::Success => {}
        _ => return status_failure(WORDS, reply.status),
    }
    let body = json_object(reply);
    let Some(status) = body
        .as_ref()
        .and_then(|b| b.get("userStatus"))
        .and_then(Value::as_object)
    else {
        return Reading::errored(CHANGED, FailureKind::InvalidResponse);
    };
    let empty = Map::new();
    let plan_status = status
        .get("planStatus")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let plan_info = plan_status
        .get("planInfo")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let hides_daily = plan_info.get("hideDailyQuota") == Some(&Value::Bool(true));
    let daily = remaining(
        plan_status,
        "dailyQuotaRemainingPercent",
        "dailyQuotaResetAtUnix",
    );
    let weekly = remaining(
        plan_status,
        "weeklyQuotaRemainingPercent",
        "weeklyQuotaResetAtUnix",
    );
    let at = |k: &str| plan_status.get(k).and_then(provider_datetime);
    let mut windows = Vec::new();
    if !hides_daily && let Some(d) = daily {
        windows.extend(window(
            MetricId::Daily,
            "Daily",
            100.0 - d,
            at("dailyQuotaResetAtUnix"),
        ));
    }
    if let Some(w) = weekly {
        windows.extend(window(
            MetricId::Weekly,
            "Weekly",
            100.0 - w,
            at("weeklyQuotaResetAtUnix"),
        ));
    } else if hides_daily && let Some(d) = daily {
        windows.extend(window(
            MetricId::Weekly,
            "Weekly",
            100.0 - d,
            at("weeklyQuotaResetAtUnix"),
        ));
    }
    if windows.is_empty() {
        return Reading::errored(UNAVAILABLE, FailureKind::InvalidResponse);
    }
    let plan = non_empty(plan_info.get("planName")).map(str::to_owned);
    Reading::ok_usage(plan, windows, None, now)
}

#[cfg(test)]
#[path = "devin_tests.rs"]
mod tests;
