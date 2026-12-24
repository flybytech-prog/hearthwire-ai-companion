//! Antigravity, only through its official CLI `agy` (plan Q5, 037c). 1.x scraped an OAuth
//! client secret out of the installed editor and sent the user's refresh token to
//! Google's internal endpoints; all of that is gone. Hearthwire reads no Antigravity
//! token, keeps no token cache and sends nothing itself: `agy` reads its own sign-in.
//!
//! The run (`hw_core::program`):
//! - `agy` is the first executable `agy` on the user's search path (`ctx.search_path`,
//!   absolute folders only). Without it: "Install Antigravity's CLI." (`error`, no
//!   failure kind: nothing failed, there is nothing to read).
//! - The account folder is `agy`'s own `~/.gemini/antigravity-cli` (a registry account:
//!   its `home`; PROVISIONAL until the lab VM look at Omarchy's own scripts, `run.rs`
//!   module docs, review M4). It must be a folder of the session user; otherwise "Not
//!   logged in".
//! - A new private scratch folder (`program::Scratch`, `$XDG_RUNTIME_DIR/hearthwire/
//!   agy-<pid>-<n>/`, 0700) is the child's HOME. Its only link is
//!   `home/.gemini/antigravity-cli` -> the account folder (canonical path): `agy` reads
//!   its sign-in through it, as it does in the user's own HOME (it may renew its own
//!   files there, as it does in normal use); Hearthwire never opens, reads or copies a
//!   file in it. The scratch folder (with the link, never its target) is removed after
//!   the run.
//! - argv `agy -p /usage --output-format json --log-file /dev/null` (no shell).
//! - The whole environment (nothing else is inherited): `HOME`, `TMPDIR` and the four
//!   `XDG_*_HOME` inside the scratch folder; `PATH` = the scratch `bin/` (an `xdg-open`
//!   stub that does nothing) and then the search path's absolute folders; `BROWSER` =
//!   that stub; `DBUS_SESSION_BUS_ADDRESS=disabled:` (no session bus, so no keyring and
//!   no portal). No `DISPLAY`, `WAYLAND_DISPLAY`, `XDG_RUNTIME_DIR` or `SSH_AUTH_SOCK`.
//! - stdin /dev/null, stderr dropped, a new session (no terminal), 30 s, then the whole
//!   process group is killed; stdout up to 1 MiB, never printed or stored. After agy's
//!   exit only what is in the pipe is read (200 ms), and what agy left behind outside
//!   its group (a detached helper or server) is killed and reaped (`hw_core::program`,
//!   review M1).
//! - At most `MAX_PARALLEL` (2) agy runs at once (review L6), the others wait for a slot.
//!   Two, because each agy is a whole JavaScript runtime that may start helpers of its
//!   own: 17 accounts (16 registry ones and the default) would otherwise start 17 at
//!   once, for up to 30 s each. One would make a run with a hanging agy take 30 s per
//!   account; two keeps the usual one to three accounts within one or two rounds.
//! - 1.x's token cache is removed by every usage run (`run::reports`, review L5).
//!
//! The answer (the 1.x mappers, unchanged): the JSON object (or its `response`, an object
//! or a JSON text) with `groups[].buckets[]` (1.x `retrieveUserQuotaSummary`), else
//! `models` (1.x `fetchAvailableModels`); the plan from `paidTier`/`currentTier`
//! (1.x `loadCodeAssist`). A Google error object (`error.code`/`error.status`) is a
//! refused sign-in (401/403, `UNAUTHENTICATED`, `PERMISSION_DENIED`), a rate limit (429,
//! `RESOURCE_EXHAUSTED`, with its `retryDelay`) or "could not be reached". The exact
//! output of a signed-in `agy` is not known yet (build-c.md open question): the mapping
//! follows the API answers `agy` is a client of.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_contract::catalog::MetricId;
use hw_contract::time::Timestamp;
use hw_contract::vocab::{FailureKind, INSTALL_AGY};
use hw_core::json::Limits;
use hw_core::program::{self, Ran, Scratch};
use serde_json::{Map, Value};

use crate::base::{NetWords, Reading, window};
use crate::ctx::{AccountHome, Context};
use crate::parse::{non_empty, number, provider_datetime, retry_datetime, title_case};
use crate::run::AGY_FOLDER;

/// The program's name on the search path.
pub const PROGRAM: &str = "agy";
/// The argv after the program (plan Q5, Omarchy's `omarchy-agent-usage-agy`).
pub const ARGS: [&str; 6] = [
    "-p",
    "/usage",
    "--output-format",
    "json",
    "--log-file",
    "/dev/null",
];
/// The longest run.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// The most output read.
pub const MAX_BYTES: usize = 1024 * 1024;
/// The stub that stands in for every "open this URL" program.
pub const OPENER: &str = "xdg-open";
/// The most agy runs at once (module docs).
pub const MAX_PARALLEL: usize = 2;
static RUNS: program::Slots = program::Slots::new(MAX_PARALLEL);

const WORDS: NetWords = NetWords {
    who: "Antigravity",
    unreachable: "Antigravity could not be reached.",
    unreadable: "Antigravity returned unreadable usage data.",
};
const NOT_LOGGED_IN: &str = "Not logged in. Sign in through Antigravity.";
const SESSION_EXPIRED: &str = "Antigravity session expired. Sign in again.";
const RATE_LIMITED: &str = "Antigravity is rate limited. Try again later.";
const CHANGED: &str = "Antigravity quota response changed.";
const NO_SCRATCH: &str = "Antigravity sign-in data could not be read.";

/// The account folder, when it is a folder of the session user (canonical path).
fn account_folder(home: &AccountHome, owner: hw_core::storage::Owner) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let canon = std::fs::canonicalize(&home.home).ok()?;
    let m = std::fs::symlink_metadata(&canon).ok()?;
    (m.is_dir() && m.uid() == owner.0).then_some(canon)
}

/// The child's whole environment (module docs).
pub fn child_env(scratch: &Scratch, search_path: &str) -> Vec<(OsString, OsString)> {
    let home = scratch.home();
    let bin = scratch.bin();
    let mut path = bin.clone().into_os_string();
    for d in program::search_dirs(search_path) {
        path.push(":");
        path.push(d);
    }
    let os = |s: &str| OsString::from(s);
    vec![
        (os("HOME"), home.clone().into_os_string()),
        (os("PATH"), path),
        (os("TMPDIR"), scratch.tmp().into_os_string()),
        (os("XDG_CONFIG_HOME"), home.join(".config").into_os_string()),
        (os("XDG_CACHE_HOME"), home.join(".cache").into_os_string()),
        (
            os("XDG_DATA_HOME"),
            home.join(".local/share").into_os_string(),
        ),
        (
            os("XDG_STATE_HOME"),
            home.join(".local/state").into_os_string(),
        ),
        (os("BROWSER"), bin.join(OPENER).into_os_string()),
        (os("DBUS_SESSION_BUS_ADDRESS"), os("disabled:")),
    ]
}

/// Reads one Antigravity account through `agy` (module docs).
pub fn fetch(ctx: &Context<'_>, home: &AccountHome) -> Reading {
    fetch_with(ctx, home, TIMEOUT)
}

/// `fetch` with another deadline (tests).
pub(crate) fn fetch_with(ctx: &Context<'_>, home: &AccountHome, timeout: Duration) -> Reading {
    let Some(agy) = program::find(PROGRAM, &ctx.search_path) else {
        return Reading::errored_with(crate::base::msg(INSTALL_AGY), None);
    };
    let Some(folder) = account_folder(home, ctx.owner) else {
        return Reading::unauthenticated(NOT_LOGGED_IN);
    };
    let _slot = RUNS.take();
    let Ok(scratch) = Scratch::create(ctx.dirs, ctx.owner, "agy") else {
        return Reading::errored(NO_SCRATCH, FailureKind::Storage);
    };
    let (parents, name) = AGY_FOLDER
        .rsplit_once('/')
        .unwrap_or_else(|| unreachable!("a fixed path"));
    let parents: Vec<&str> = parents.split('/').collect();
    if scratch.link(&parents, name, &folder).is_err() || scratch.stub(OPENER).is_err() {
        return Reading::errored(NO_SCRATCH, FailureKind::Storage);
    }
    let env = child_env(&scratch, &ctx.search_path);
    let ran = program::run(&agy, &ARGS, &env, &scratch.home(), timeout, MAX_BYTES);
    drop(scratch);
    outcome(ran, ctx.now)
}

/// What a run gave, as a reading (module docs).
pub fn outcome(ran: Ran, now: Timestamp) -> Reading {
    let (success, out) = match ran {
        Ran::TimedOut | Ran::NotStarted => {
            return Reading::errored(WORDS.unreachable, FailureKind::Transient);
        }
        Ran::Exited { over_cap: true, .. } => {
            return Reading::errored(WORDS.unreadable, FailureKind::InvalidResponse);
        }
        Ran::Exited { success, out, .. } => (success, out),
    };
    let Ok(root) = hw_core::json::parse_object(out.expose(), Limits::DEFAULT) else {
        return if success {
            Reading::errored(WORDS.unreadable, FailureKind::InvalidResponse)
        } else {
            Reading::errored(WORDS.unreachable, FailureKind::Transient)
        };
    };
    if let Some(e) = root.get("error").and_then(Value::as_object) {
        return error_reading(e, now);
    }
    if !success {
        return Reading::errored(WORDS.unreachable, FailureKind::Transient);
    }
    map(&root, now)
}

/// A Google API error object (`{"code", "status", "details": [{"retryDelay"}]}`).
fn error_reading(e: &Map<String, Value>, now: Timestamp) -> Reading {
    let code = e.get("code").and_then(Value::as_u64);
    let status = e.get("status").and_then(Value::as_str).unwrap_or("");
    if matches!(code, Some(401 | 403)) || matches!(status, "UNAUTHENTICATED" | "PERMISSION_DENIED")
    {
        return Reading::unauthenticated(SESSION_EXPIRED);
    }
    if code == Some(429) || status == "RESOURCE_EXHAUSTED" {
        let delay = e
            .get("details")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find_map(|d| d.get("retryDelay").and_then(Value::as_str))
            .and_then(|d| d.trim().strip_suffix('s'));
        return Reading::rate_limited(RATE_LIMITED, retry_datetime(delay, now));
    }
    Reading::errored(WORDS.unreachable, FailureKind::Transient)
}

/// The answer's usage object: `response` (an object, or a JSON text of one), else the
/// root (1.x `_map_summary`).
fn container(root: &Map<String, Value>) -> Option<Map<String, Value>> {
    match root.get("response") {
        Some(Value::Object(o)) => Some(o.clone()),
        Some(Value::String(s)) => hw_core::json::parse_object(s.as_bytes(), Limits::DEFAULT).ok(),
        _ => Some(root.clone()),
    }
}

/// 1.x `round(min(max((1 - remaining) * 100, 0), 100))`: Python rounds half to even.
fn used_of(remaining: f64) -> f64 {
    ((1.0 - remaining) * 100.0)
        .clamp(0.0, 100.0)
        .round_ties_even()
}

fn int_window(
    metric: MetricId,
    caption: &'static str,
    remaining: f64,
    resets_at: Option<Timestamp>,
) -> Option<hw_contract::model::Window> {
    let mut w = window(metric, caption, used_of(remaining), resets_at)?;
    // 1.x printed `round()`'s int.
    w.used_percent = hw_contract::num::Number::Int(used_of(remaining) as i64);
    Some(w)
}

/// 1.x `_map_summary`: the four known buckets, the first of each kind, in fixed order.
fn map_summary(c: &Map<String, Value>) -> Vec<hw_contract::model::Window> {
    let Some(groups) = c.get("groups").and_then(Value::as_array) else {
        return Vec::new();
    };
    let kinds: [(&str, MetricId, &'static str); 4] = [
        ("gemini-5h", MetricId::Session, "Session"),
        ("gemini-weekly", MetricId::Weekly, "Weekly"),
        ("3p-5h", MetricId::ClaudePool, "Claude"),
        ("3p-weekly", MetricId::ClaudePoolWeekly, "Claude Weekly"),
    ];
    let mut found: [Option<hw_contract::model::Window>; 4] = [None, None, None, None];
    let buckets = groups
        .iter()
        .filter_map(|g| g.get("buckets").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_object);
    for b in buckets {
        let id = non_empty(b.get("bucketId")).unwrap_or("");
        let Some(i) = kinds.iter().position(|k| k.0 == id) else {
            continue;
        };
        let Some(remaining) = b.get("remainingFraction").and_then(number) else {
            continue;
        };
        if found[i].is_none() {
            found[i] = int_window(
                kinds[i].1,
                kinds[i].2,
                remaining,
                b.get("resetTime").and_then(provider_datetime),
            );
        }
    }
    found.into_iter().flatten().collect()
}

/// 1.x `_map_legacy`: the worst remaining share of the Gemini and the other models.
fn map_legacy(c: &Map<String, Value>) -> Vec<hw_contract::model::Window> {
    let Some(models) = c.get("models").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut worst: [Option<(f64, Option<Timestamp>)>; 2] = [None, None];
    for raw in models.values().filter_map(Value::as_object) {
        if raw.get("isInternal") == Some(&Value::Bool(true)) {
            continue;
        }
        let label = non_empty(raw.get("displayName")).or_else(|| non_empty(raw.get("label")));
        let (Some(label), Some(quota)) = (label, raw.get("quotaInfo").and_then(Value::as_object))
        else {
            continue;
        };
        let i = usize::from(!label.to_lowercase().contains("gemini"));
        let remaining = quota
            .get("remainingFraction")
            .and_then(number)
            .unwrap_or(0.0);
        if worst[i].is_none_or(|(r, _)| remaining < r) {
            worst[i] = Some((
                remaining,
                quota.get("resetTime").and_then(provider_datetime),
            ));
        }
    }
    let [session, pool] = worst;
    let mut out = Vec::new();
    if let Some((r, at)) = session {
        out.extend(int_window(MetricId::Session, "Session", r, at));
    }
    if let Some((r, at)) = pool {
        out.extend(int_window(MetricId::ClaudePool, "Claude", r, at));
    }
    out
}

/// 1.x `_plan`: a paid tier names the plan, else the current tier.
fn plan_of(c: &Map<String, Value>) -> Option<String> {
    let tier = match c.get("paidTier") {
        Some(Value::Object(t)) => Some(t),
        _ => c.get("currentTier").and_then(Value::as_object),
    }?;
    let raw = non_empty(tier.get("name"))?;
    for name in ["Ultra", "Pro", "Free"] {
        if raw.to_lowercase().contains(&name.to_lowercase()) {
            return Some(name.to_owned());
        }
    }
    Some(title_case(raw))
}

/// The usage answer (module docs).
pub fn map(root: &Map<String, Value>, now: Timestamp) -> Reading {
    let Some(c) = container(root) else {
        return Reading::errored(CHANGED, FailureKind::InvalidResponse);
    };
    let mut windows = map_summary(&c);
    if windows.is_empty() {
        windows = map_legacy(&c);
    }
    if windows.is_empty() {
        return Reading::errored(CHANGED, FailureKind::InvalidResponse);
    }
    let plan = plan_of(&c).or_else(|| plan_of(root));
    Reading::ok_usage(plan, windows, None, now)
}

/// The account folder below a HOME (tests and the golden runner).
pub fn folder_in(home: &Path) -> PathBuf {
    home.join(AGY_FOLDER)
}

#[cfg(test)]
#[path = "antigravity_tests.rs"]
mod tests;
