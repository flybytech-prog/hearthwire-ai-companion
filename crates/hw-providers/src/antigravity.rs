//! Antigravity, only through its official CLI `agy` (plan Q5, 037c; the facts of a real
//! `agy` 1.6.0 in a lab VM, vm-agy.md, 037d). 1.x scraped an OAuth client secret out of
//! the installed editor and sent the user's refresh token to Google's internal endpoints;
//! all of that is gone. Hearthwire reads no Antigravity token, keeps no token cache and
//! sends nothing itself: `agy` reads its own sign-in.
//!
//! The run (`hw_core::program`):
//! - `agy` is the first executable `agy` on the user's search path (`ctx.search_path`,
//!   absolute folders only). Without it: "Install Antigravity's CLI." (`error`, no
//!   failure kind: nothing failed, there is nothing to read).
//! - The account folder is `agy`'s own `~/.gemini/antigravity-cli`, the only one (Omarchy
//!   keeps no agy accounts, vm-agy.md Part B; `$AGY_DIR` is not read, 037c). It must be a
//!   folder of the session user; otherwise "Not logged in" and nothing runs.
//! - A new private scratch folder (`program::Scratch`, `$XDG_RUNTIME_DIR/hearthwire/
//!   agy-<pid>-<n>/`, 0700) is the child's HOME. Its link
//!   `home/.gemini/antigravity-cli` -> the account folder (canonical path): `agy` reads
//!   its sign-in through it, as it does in the user's own HOME, and writes there as in
//!   normal use (vm-agy A11: one ~270 B `implicit/<uuid>.pb` per run, its conversation
//!   database). Hearthwire never opens, reads or copies a file in it. The scratch folder
//!   (with its links, never their targets) is removed after the run.
//! - argv `agy -p /usage --output-format json --log-file /dev/null` (no shell; 037
//!   decision 20: no `--no-server`).
//! - The whole environment (nothing else is inherited): `HOME`, `TMPDIR` and the four
//!   `XDG_*_HOME` inside the scratch folder; `PATH` = the scratch `bin/` (do-nothing
//!   stubs of every opener in `OPENERS`: `xdg-open`, `gio`, `kde-open`, `kde-open5`,
//!   `sensible-browser`, `x-www-browser`, `www-browser`; 037 audit I1 and its fix-check)
//!   and then the search path's absolute folders; `BROWSER` = the `xdg-open` stub;
//!   `DBUS_SESSION_BUS_ADDRESS=disabled:` (no session bus, so no keyring and no portal).
//!   No `DISPLAY`, `WAYLAND_DISPLAY`, `XDG_RUNTIME_DIR` or `SSH_AUTH_SOCK`.
//! - The session bus, opt-in (037 decision 19, `--session-bus=antigravity`, the setting
//!   `AGY_BUS_SETTING`; off by default). A sign-in made on a desktop lives in the keyring
//!   (Secret Service `service=gemini`), which `agy` reads only over the session bus and
//!   only with agy's marker `~/.gemini/antigravity-unified-session` in its HOME (vm-agy
//!   "Signed-in run"). With the opt-in, and only then: `DBUS_SESSION_BUS_ADDRESS` is the
//!   helper's own, when `hw_core::program::session_bus` accepts it (a `unix:path=` socket
//!   of the session user below `$XDG_RUNTIME_DIR`, else refused: the run is as without
//!   the opt-in), and, when the user's marker is a regular file of the session user
//!   (looked at with `lstat` only: a link, a folder or a missing marker gives none),
//!   `home/.gemini/antigravity-unified-session` is a new empty 0600 stand-in file of ours
//!   (037 decision 21; `Scratch::empty_file`, `O_EXCL`, never through a link). The marker
//!   is 0 bytes (vm-agy "Signed-in run"); the user's own file is never opened, linked or
//!   written, so what `agy` writes there goes into the stand-in and is removed with the
//!   scratch folder. `agy` can then talk to desktop services on the bus.
//! - stdin /dev/null, a new session (no terminal), 30 s, then the whole process group
//!   is killed; stdout up to 1 MiB, never printed or stored; stderr into its own capped
//!   buffer, only looked at (`program::run`). After agy's exit only what is in the pipes
//!   is read (200 ms), and what agy left behind outside its group (a detached helper or
//!   server) is killed and reaped (`hw_core::program`, review M1).
//! - Not signed in, `agy` writes "Authentication required" on stderr and waits 60 s for a
//!   pasted code (vm-agy A13). That text (`SIGN_IN_PROMPT`, any case, either stream) ends
//!   the run at once (`Ran::Stopped`): "Not logged in", with the keyring hint
//!   (`AGY_KEYRING_HINT`, which names the opt-in) when the opt-in is off (review-d L2:
//!   by the setting, not by whether the address was accepted). Opted in, it is the plain
//!   "Not logged in"; opted in but with the helper's address refused or missing, it is
//!   `AGY_BUS_REFUSED` (038 decision 2: the hint would name a setting that is already on).
//! - At most `MAX_PARALLEL` (2) agy runs at once (review L6), the others wait for a slot.
//!   Two, because each agy is a whole JavaScript runtime that may start helpers of its
//!   own; one would make a run with a hanging agy take 30 s per account.
//! - At most one agy run per account every 5 minutes (037 decision 18, `PACING`), whatever
//!   the widget's interval: each run writes into the user's agy folder. In between, every
//!   helper run gets the last run's reading back as it was (the numbers of a good one
//!   with their `fetched_at`; a failure as it was, and v3 keeps the last good numbers
//!   past it as stale, `run::read_account`). The pacing file is Claude's (`pacing.rs`,
//!   `every_outcome`); its stamp is the opt-in, whether agy had the bus and, with the
//!   bus, whether the user has the keyring marker (`no-bus`, `bus+marker`,
//!   `bus-nomarker`, `bus-refused`). So turning the opt-in on or off ends the wait, and
//!   so does a sign-in or sign-out with the bus (vm-agy signed-in run 2, P1). The marker
//!   is looked at once per helper run (`lstat`), and the stamp and the run use that one
//!   answer. Without the bus agy never gets the marker's stand-in, so the marker is not
//!   part of that stamp.
//! - 1.x's token cache is removed by every usage run (`run::reports`, review L5).
//!
//! The answer (vm-agy "Signed-in run", recorded with a throwaway account): one JSON object
//! on stdout, `{"status": "SUCCESS", "command": {"name": "usage", "data": {"groups":
//! [{"name", "buckets": [{"id", "name", "window", "remaining_fraction", "reset_time"}]}]}},
//! "response": <plain text>, ...}`.
//! - `status` other than `SUCCESS`, a nonzero exit, or an `error` key: a failure. An
//!   `error` object in Google's API shape (`code`, `status`, `details[].retryDelay`) is a
//!   refused sign-in (401/403, `UNAUTHENTICATED`, `PERMISSION_DENIED`), a rate limit (429,
//!   `RESOURCE_EXHAUSTED`) or "could not be reached"; any other failure is "could not be
//!   reached". No failure answer was recorded (the throwaway account had none): the
//!   Google shape is the one `agy` is a client of.
//! - No `status` at all, or no usable bucket: "quota response changed".
//! - Each bucket: used = 1 - `remaining_fraction` (as 1.x: percent, clamped, rounded half
//!   to even), `window` `5h` or `weekly`, `reset_time` (RFC 3339). A group whose `name`
//!   holds "Gemini" (any case) is the Gemini pool (Session, Weekly); any other group is
//!   the partner models' pool (1.x's "Claude", "Claude Weekly"). The first bucket of each
//!   of the four kinds wins, in 1.x's fixed order. Other windows are skipped.
//! - No plan: the recorded answer names none (1.x read it from `loadCodeAssist`).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_contract::catalog::{MetricId, ProviderId};
use hw_contract::time::Timestamp;
use hw_contract::vocab::{AGY_BUS_REFUSED, AGY_KEYRING_HINT, FailureKind, INSTALL_AGY};
use hw_core::json::Limits;
use hw_core::program::{self, Ran, Scratch};
use serde_json::{Map, Value};

use crate::base::{NetWords, Reading, window};
use crate::ctx::{AccountHome, Context};
use crate::pacing;
use crate::parse::{number, provider_datetime, retry_datetime};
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
/// The stub that `BROWSER` names.
pub const OPENER: &str = "xdg-open";
/// Every "open this URL" program a not-signed-in `agy` (or a library of it) could start
/// from `PATH`, each the do-nothing stub (037 audit I1; agy 1.6.0 ran only `xdg-open`,
/// vm-agy A7).
pub const OPENERS: [&str; 7] = [
    OPENER,
    "gio",
    "kde-open",
    "kde-open5",
    "sensible-browser",
    "x-www-browser",
    "www-browser",
];
/// The most agy runs at once (module docs).
pub const MAX_PARALLEL: usize = 2;
static RUNS: program::Slots = program::Slots::new(MAX_PARALLEL);
/// What a not-signed-in `agy` writes before it waits (vm-agy A13; Omarchy looks for the
/// same text, in any case).
pub const SIGN_IN_PROMPT: &[u8] = b"authentication required";
/// `agy`'s marker of a keyring sign-in, next to its folder (`~/.gemini/`).
pub const UNIFIED_SESSION: &str = "antigravity-unified-session";
/// 037 decision 18: one agy run per account every 5 minutes, whatever it gives.
pub const PACING: pacing::Rules = pacing::Rules {
    interval_us: 5 * 60 * 1_000_000,
    first_backoff_us: 5 * 60 * 1_000_000,
    max_backoff_us: crate::parse::MAX_RETRY_DELAY_US,
    every_outcome: true,
};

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

/// The session bus `agy` gets (module docs): `None` unless the user opted in and the
/// helper's own address is accepted.
fn session_bus(ctx: &Context<'_>) -> Option<OsString> {
    if !ctx.session_bus_on(ProviderId::Antigravity) {
        return None;
    }
    let address = ctx.bus_address.as_deref()?;
    let runtime = ctx.dirs.runtime_dir().ok()?;
    program::session_bus(address, &runtime, ctx.owner)
}

/// Whether agy's keyring marker `~/.gemini/antigravity-unified-session` (next to the
/// account folder as given) is a regular file of the session user. Only `lstat`: the
/// marker is never opened or followed (a link there is refused), its folder is looked at
/// through its canonical path.
fn has_unified_session(home: &AccountHome, owner: hw_core::storage::Owner) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(gemini) = home
        .home
        .parent()
        .and_then(|p| std::fs::canonicalize(p).ok())
    else {
        return false;
    };
    let Ok(d) = std::fs::symlink_metadata(&gemini) else {
        return false;
    };
    if !of_ours(d.is_dir(), d.uid(), owner) {
        return false;
    }
    std::fs::symlink_metadata(gemini.join(UNIFIED_SESSION))
        .is_ok_and(|m| of_ours(m.file_type().is_file(), m.uid(), owner))
}

/// An entry of the wanted kind (as `lstat` saw it) that belongs to the session user.
fn of_ours(kind: bool, uid: u32, owner: hw_core::storage::Owner) -> bool {
    kind && uid == owner.0
}

/// The child's whole environment (module docs); `bus` is the accepted session bus, else
/// `disabled:`.
pub fn child_env(
    scratch: &Scratch,
    search_path: &str,
    bus: Option<&OsStr>,
) -> Vec<(OsString, OsString)> {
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
        (
            os("DBUS_SESSION_BUS_ADDRESS"),
            bus.map_or_else(|| os("disabled:"), OsStr::to_os_string),
        ),
    ]
}

/// What the user's opt-in came to for one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    /// Not opted in (the default): agy runs without the session bus.
    Off,
    /// Opted in, and the helper's address was accepted.
    Used,
    /// Opted in, but the address was refused or missing: agy runs without the bus.
    Refused,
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
    let bus = session_bus(ctx);
    let opt_in = match (ctx.session_bus_on(ProviderId::Antigravity), bus.is_some()) {
        (false, _) => Bus::Off,
        (true, true) => Bus::Used,
        (true, false) => Bus::Refused,
    };
    // The keyring marker's stand-in goes in only with the bus, and only when the user has
    // the marker (module docs, 037 decision 21). Looked at once: the stamp and the run
    // use the same answer.
    let marker = bus.is_some() && has_unified_session(home, ctx.owner);
    let stamp = || {
        Some(
            match (opt_in, marker) {
                (Bus::Off, _) => "no-bus",
                (Bus::Used, true) => "bus+marker",
                (Bus::Used, false) => "bus-nomarker",
                (Bus::Refused, _) => "bus-refused",
            }
            .to_owned(),
        )
    };
    // 037 decision 18: at most one run every 5 minutes, whatever it gave.
    let turn = match pacing::turn(
        ctx.dirs,
        ctx.owner,
        (ProviderId::Antigravity, &home.account.key),
        PACING,
        ctx.read_lock_timeout,
        stamp,
        ctx.now,
    ) {
        Ok(t) => t,
        Err(pacing::TurnError::Busy) => {
            return Reading::errored(WORDS.unreachable, FailureKind::Transient);
        }
    };
    if let Some(paced) = turn.as_ref().and_then(pacing::Turn::paced) {
        return paced.clone();
    }
    let reading = run_agy(ctx, &agy, &folder, bus.as_deref(), marker, opt_in, timeout);
    match &turn {
        Some(t) => t.settle(reading, false, stamp),
        None => reading,
    }
}

/// One isolated `agy` run (module docs). `marker`: the stand-in for the user's keyring
/// marker goes in (only ever with the bus, `fetch_with`).
fn run_agy(
    ctx: &Context<'_>,
    agy: &Path,
    folder: &Path,
    bus: Option<&OsStr>,
    marker: bool,
    opt_in: Bus,
    timeout: Duration,
) -> Reading {
    let _slot = RUNS.take();
    let Ok(scratch) = Scratch::create(ctx.dirs, ctx.owner, "agy") else {
        return Reading::errored(NO_SCRATCH, FailureKind::Storage);
    };
    let (parents, name) = AGY_FOLDER
        .rsplit_once('/')
        .unwrap_or_else(|| unreachable!("a fixed path"));
    let parents: Vec<&str> = parents.split('/').collect();
    if scratch.link(&parents, name, folder).is_err() {
        return Reading::errored(NO_SCRATCH, FailureKind::Storage);
    }
    for opener in OPENERS {
        if scratch.stub(opener).is_err() {
            return Reading::errored(NO_SCRATCH, FailureKind::Storage);
        }
    }
    // The keyring marker's empty stand-in (`marker`: with the bus, and the user has it).
    if marker && scratch.empty_file(&parents, UNIFIED_SESSION).is_err() {
        return Reading::errored(NO_SCRATCH, FailureKind::Storage);
    }
    let env = child_env(&scratch, &ctx.search_path, bus);
    let ran = program::run(
        agy,
        &ARGS,
        &env,
        &scratch.home(),
        timeout,
        MAX_BYTES,
        SIGN_IN_PROMPT,
    );
    drop(scratch);
    outcome(ran, opt_in, ctx.now)
}

/// What a run gave, as a reading (module docs). `opt_in`: the setting and what came of it.
pub fn outcome(ran: Ran, opt_in: Bus, now: Timestamp) -> Reading {
    let (success, out) = match ran {
        Ran::Stopped => {
            return Reading::unauthenticated(match opt_in {
                Bus::Off => AGY_KEYRING_HINT,
                Bus::Used => NOT_LOGGED_IN,
                Bus::Refused => AGY_BUS_REFUSED,
            });
        }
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
    match root.get("error") {
        None | Some(Value::Null) => {}
        Some(Value::Object(e)) => return error_reading(e, now),
        Some(_) => return Reading::errored(WORDS.unreachable, FailureKind::Transient),
    }
    match root.get("status") {
        Some(Value::String(s)) if s == "SUCCESS" && success => map(&root, now),
        None if success => Reading::errored(CHANGED, FailureKind::InvalidResponse),
        _ => Reading::errored(WORDS.unreachable, FailureKind::Transient),
    }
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

/// The kind of a bucket (module docs): its pool (Gemini's group or another) and its
/// `window`; the index in 1.x's fixed order.
fn kind_of(gemini: bool, window: &str) -> Option<(usize, MetricId, &'static str)> {
    match (gemini, window) {
        (true, "5h") => Some((0, MetricId::Session, "Session")),
        (true, "weekly") => Some((1, MetricId::Weekly, "Weekly")),
        (false, "5h") => Some((2, MetricId::ClaudePool, "Claude")),
        (false, "weekly") => Some((3, MetricId::ClaudePoolWeekly, "Claude Weekly")),
        _ => None,
    }
}

/// The windows of `command.data.groups[].buckets[]` (module docs).
fn windows_of(data: &Map<String, Value>) -> Vec<hw_contract::model::Window> {
    let Some(groups) = data.get("groups").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut found: [Option<hw_contract::model::Window>; 4] = [None, None, None, None];
    for g in groups.iter().filter_map(Value::as_object) {
        let gemini = g
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| n.to_ascii_lowercase().contains("gemini"));
        let buckets = g.get("buckets").and_then(Value::as_array);
        for b in buckets.into_iter().flatten().filter_map(Value::as_object) {
            let Some((i, metric, caption)) = b
                .get("window")
                .and_then(Value::as_str)
                .and_then(|w| kind_of(gemini, w))
            else {
                continue;
            };
            let Some(remaining) = b.get("remaining_fraction").and_then(number) else {
                continue;
            };
            if found[i].is_none() {
                found[i] = int_window(
                    metric,
                    caption,
                    remaining,
                    b.get("reset_time").and_then(provider_datetime),
                );
            }
        }
    }
    found.into_iter().flatten().collect()
}

/// The usage answer of a `SUCCESS` (module docs).
pub fn map(root: &Map<String, Value>, now: Timestamp) -> Reading {
    let windows = root
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(Value::as_object)
        .map(windows_of)
        .unwrap_or_default();
    if windows.is_empty() {
        return Reading::errored(CHANGED, FailureKind::InvalidResponse);
    }
    Reading::ok_usage(None, windows, None, now)
}

/// The account folder below a HOME (tests and the golden runner).
pub fn folder_in(home: &Path) -> PathBuf {
    home.join(AGY_FOLDER)
}

#[cfg(test)]
#[path = "antigravity_tests.rs"]
mod tests;
