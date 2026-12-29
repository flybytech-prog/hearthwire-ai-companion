//! Omarchy's Agents-panel records and the Omarchy bar file, written after a usage run
//! (1.x core/agentspanel.py).
//!
//! The hearthwire-hyprland app adds two variables to the environment of its usage run, never
//! to the command string:
//!
//! ```text
//! HEARTHWIRE_AGENTS_PANEL=<list>   `none` or catalog ids, comma-joined, each once
//! HEARTHWIRE_OMARCHY_BAR=1
//! ```
//!
//! `publish` honours them only in app mode and only with an exact value. The caller has
//! printed and flushed its reply by then; every failure is swallowed, nothing is printed.
//! There is no second fetch: both files come from the snapshot the run holds.
//!
//! Records: `<state>/omarchy/agents/usage/hearthwire-<id>.json`. Omarchy makes the folder,
//! we never do; every folder below `$HOME` or `$XDG_STATE_HOME` must be real, ours and
//! written by nobody else. Omarchy's own `<agent>.json` are never touched. A record is built
//! field by field from a fixed list: never a message, a token, an account's name, a raw
//! answer or an amount.
//!
//! Bar file: `<state>/hearthwire/bar/usage.json` (folders 0700), read by our bar plugin.
//!
//! New in 2.0 (plan §7): a limit's `title`, the "Limits paused" status, `stale` from the
//! helper's own cache, `accounts` when a provider has two or more, and `stale`, which marks
//! our records when the app quits.
//!
//! Every string that is not a fixed text of ours is checked against a plain charset (no `<`,
//! `>`, `&`, quote or backslash): the Omarchy shell's text may render markup. The fixed texts
//! need no check. `STALE_HELP`, 1.x's sentence, has an apostrophe the charset refuses, which
//! is no markup.

use hw_contract::catalog::{ProviderId, WindowKind};
use hw_contract::model::{Report, Snapshot, Window};
use hw_contract::time::Timestamp;
use hw_contract::vocab::{FailureKind, Status};
use hw_core::storage::{Dirs, FILE_MODE, PrivateDir};

use crate::base::{
    self, Env, OS_ERROR, Res, hidden_temp_name, is_temp_tail, open_shared, os, read_strict,
    replace, replace_expected, sweep,
};
use crate::frontend::{self, Mode};
use crate::json::{J, Repeats, parse};

pub const AGENTS_VARIABLE: &str = "HEARTHWIRE_AGENTS_PANEL";
pub const BAR_VARIABLE: &str = "HEARTHWIRE_OMARCHY_BAR";

const RECORDS_DIRS: [&str; 3] = ["omarchy", "agents", "usage"];
const RECORD_PREFIX: &str = "hearthwire-";
const MAX_RECORD_BYTES: u64 = 16 * 1024;
const MAX_RECORD_DEPTH: usize = 8;
const MAX_LIMITS: usize = 16;
const MAX_TEXT: usize = 64;
const RECORD_SCHEMA: i64 = 1;
/// The keys of a record, in order; `accounts` comes after them.
const RECORD_KEYS: [&str; 14] = [
    "schemaVersion",
    "id",
    "name",
    "updatedAt",
    "ready",
    "tierLabel",
    "limits",
    "limitsStale",
    "limitsFetchedAt",
    "retryAdvised",
    "usageStatusText",
    "authHelpText",
    "hasLocalStats",
    "hasPromptStats",
];
const AUTH_HELP: &str = "Sign in with the provider CLI, then Hearthwire shows its limits here.";
/// Omarchy marks a record "not current" only with a help text, and shows that text.
const STALE_HELP: &str =
    "These numbers may be out of date: Hearthwire hasn't refreshed them recently.";
/// A reading older than this when it is written is stale: Claude's 15-minute read pace plus
/// a margin for a slow run.
const STALE_AFTER_SECONDS: i64 = 20 * 60;

/// `<state>/hearthwire/bar/usage.json`; `--omarchy-setup remove --bar` deletes it.
pub const STATE_DIR: &str = "hearthwire";
pub const BAR_DIR: &str = "bar";
pub const BAR_FILE: &str = "usage.json";
const BAR_FORMAT: &str = "hearthwire-bar";
const MAX_BAR_BYTES: usize = 4 * 1024;
const MAX_BAR_LIMITS: usize = 8;
const BAR_EMPTY: &str = "Hearthwire: no usage yet";
/// The Omarchy bands, on the whole percent shown. The one definition of them.
pub const CRITICAL: i64 = 85;
pub const WARN: i64 = 60;

/// The ids of `none` or `ID(,ID)*` (catalog ids, each once); `None` for anything else.
pub fn parse_list(text: &str) -> Option<Vec<ProviderId>> {
    if text == "none" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for part in text.split(',') {
        let id = ProviderId::parse(part)?;
        if out.contains(&id) {
            return None;
        }
        out.push(id);
    }
    Some(out)
}

// --- small rules -------------------------------------------------------------------------

/// Whole seconds, UTC.
fn iso(t: Timestamp) -> String {
    Timestamp::from_unix(t.unix_seconds(), 0).map_or_else(String::new, Timestamp::to_iso_z)
}

fn is_plain(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" %:.,()/+-".contains(&b))
}

/// `text` when it is 1 to 64 plain characters, else `fallback`.
fn plain<'a>(text: &'a str, fallback: &'a str) -> &'a str {
    if !text.is_empty() && text.len() <= MAX_TEXT && is_plain(text) {
        text
    } else {
        fallback
    }
}

/// `Session · 5h` as `Session (5-hour)`, `Weekly · 7d` as `Weekly (7-day)`: the way Omarchy
/// spells them; anything else as given.
fn caption(label: &str) -> String {
    let spelled = || {
        let (name, span) = label.split_once(" · ")?;
        let digits = span.get(..span.len().checked_sub(1)?)?;
        let unit = match span.as_bytes().last()? {
            b'h' => "hour",
            b'd' => "day",
            _ => return None,
        };
        let named = name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.bytes().all(|b| b.is_ascii_alphabetic() || b == b' ');
        let counted = (1..=3).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
        (named && counted).then(|| format!("{name} ({digits}-{unit})"))
    };
    spelled().unwrap_or_else(|| label.to_owned())
}

/// A short fixed tier for the provider's plan: `""` without one, `Other` for one we do not
/// know (a plan name can hold a company's name).
fn tier(plan: Option<&str>) -> &'static str {
    let lower = plan.unwrap_or("").replace('_', " ").to_lowercase();
    let mut words: Vec<&str> = lower.split_whitespace().collect();
    if words.is_empty() {
        return "";
    }
    let is_multiplier = |w: &str| {
        w.strip_suffix('x')
            .is_some_and(|d| (1..=3).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()))
    };
    if words.len() > 1 && words.last().is_some_and(|w| is_multiplier(w)) {
        words.pop();
    }
    match words.join(" ").as_str() {
        "free" | "hobby" => "Free",
        "go" => "Go",
        "plus" => "Plus",
        "pro" | "prolite" | "pro+" | "individual pro" => "Pro",
        "individual" => "Individual",
        "max" => "Max",
        "ultra" => "Ultra",
        "team" | "teams" => "Team",
        "business" => "Business",
        "enterprise" => "Enterprise",
        "edu" => "Edu",
        "supergrok" | "supergrok heavy" => "SuperGrok",
        _ => "Other",
    }
}

/// What the numbers' state says: the panel's `usageStatusText`, never the message.
fn status_text(r: &Report, name: &str) -> String {
    match r.status {
        Status::Ok => String::new(),
        Status::Paused => "Limits paused".to_owned(),
        Status::Unauthenticated => "Sign-in expired".to_owned(),
        _ if r.failure_kind == Some(FailureKind::Authentication) => "Sign-in expired".to_owned(),
        _ => format!("{name} limits unavailable"),
    }
}

/// The sign-in line for a sign-in problem, the stale line for old numbers, else empty.
fn help_text(r: &Report, stale: bool) -> &'static str {
    let sign_in = matches!(r.status, Status::Paused | Status::Unauthenticated)
        || r.failure_kind == Some(FailureKind::Authentication);
    if sign_in {
        AUTH_HELP
    } else if stale {
        STALE_HELP
    } else {
        ""
    }
}

/// Numbers kept past a failed check, or a good reading that is old by now.
fn is_stale(r: &Report, now: Timestamp) -> bool {
    let old = r.fetched_at.is_some_and(|f| {
        let age = now.unix_seconds() - f.unix_seconds();
        age > STALE_AFTER_SECONDS || (age == STALE_AFTER_SECONDS && now.micros() > f.micros())
    });
    r.stale || (r.status == Status::Ok && old)
}

fn fetched_ms(r: &Report) -> J {
    J::Int(r.fetched_at.map_or(0, |f| {
        f.unix_seconds() * 1000 + i64::from(f.micros() / 1000)
    }))
}

/// The panel's fixed names for a window; the others keep only their label.
fn title(w: &Window) -> Option<&'static str> {
    match w.metric.metric().window?.0 {
        WindowKind::Session => Some("Session"),
        WindowKind::Weekly => Some("Weekly"),
        WindowKind::Monthly => Some("Monthly"),
        WindowKind::Daily | WindowKind::Scoped => None,
    }
}

/// `value` with four decimals (Python's `round(value, 4)`: the exact value, ties to even).
fn four_decimals(value: f64) -> f64 {
    format!("{value:.4}").parse().unwrap_or(0.0)
}

fn limits(r: &Report) -> J {
    let one = |w: &Window| {
        let label = caption(w.label.as_str());
        let used = (w.used_percent.as_f64() / 100.0).clamp(0.0, 1.0);
        let mut o = vec![
            ("label", J::str(plain(&label, "Limit"))),
            // `+ 0.0`: a negative zero is written as zero.
            ("percent", J::Float(four_decimals(used) + 0.0)),
            (
                "resetsAt",
                J::str(w.resets_at.map_or_else(String::new, iso)),
            ),
        ];
        if let Some(t) = title(w) {
            o.push(("title", J::str(t)));
        }
        J::obj(o)
    };
    J::Arr(r.windows.iter().take(MAX_LIMITS).map(one).collect())
}

/// A provider's reports, its primary account first in line for the record itself.
fn primary<'a>(reports: &[&'a Report]) -> Option<&'a Report> {
    let first = reports.iter().find(|r| r.account.primary);
    first.or(reports.first()).copied()
}

// --- records -----------------------------------------------------------------------------

/// One record for a provider's reports (one per account, at least one).
fn record(id: ProviderId, reports: &[&Report], now: Timestamp) -> Option<J> {
    let r = primary(reports)?;
    let name = id.entry().display_name;
    let stale = is_stale(r, now);
    let values = [
        J::Int(RECORD_SCHEMA),
        J::str(format!("{RECORD_PREFIX}{}", id.as_str())),
        J::str(format!("{name} (Hearthwire)")),
        J::str(iso(now)),
        J::Bool(r.status == Status::Ok),
        J::str(tier(r.plan.as_deref())),
        limits(r),
        J::Bool(stale),
        fetched_ms(r),
        // Always false: true makes Omarchy run its update script for our id every 30 s, and
        // that script has no collector for it. The app's own refresh does the retry.
        J::Bool(false),
        J::str(status_text(r, name)),
        J::str(help_text(r, stale)),
        J::Bool(false),
        J::Bool(false),
    ];
    let mut out: Vec<(&str, J)> = RECORD_KEYS.into_iter().zip(values).collect();
    if reports.len() > 1 {
        let one = |(i, r): (usize, &&Report)| {
            let stale = is_stale(r, now);
            J::obj([
                // A number, not the account's own label: a record names no account.
                ("label", J::str(format!("Account {}", i + 1))),
                ("limits", limits(r)),
                ("stale", J::Bool(stale)),
                ("fetchedAt", fetched_ms(r)),
                ("usageStatusText", J::str(status_text(r, name))),
                ("authHelpText", J::str(help_text(r, stale))),
            ])
        };
        out.push((
            "accounts",
            J::Arr(reports.iter().enumerate().map(one).collect()),
        ));
    }
    Some(J::obj(out))
}

fn record_name(id: ProviderId) -> String {
    format!("{RECORD_PREFIX}{}.json", id.as_str())
}

/// A temporary a killed run left: `.hearthwire-<letters>.json.<16 hex>.tmp`.
fn is_record_temporary(name: &str) -> bool {
    name.strip_prefix(".hearthwire-")
        .and_then(|n| n.split_once(".json"))
        .is_some_and(|(id, rest)| {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase()) && is_temp_tail(rest)
        })
}

/// Omarchy's folder: checked from `$XDG_STATE_HOME` (absolute) or from `$HOME` down.
fn records_folder(env: &Env) -> Res<Option<PrivateDir>> {
    let absolute = env
        .var("XDG_STATE_HOME")
        .map(std::path::Path::new)
        .filter(|p| p.is_absolute());
    if let Some(state) = absolute {
        return open_shared(env, state, &RECORDS_DIRS, false);
    }
    let [a, b, c] = RECORDS_DIRS;
    open_shared(env, &env.dirs.home()?, &[".local", "state", a, b, c], false)
}

/// Deletes our record of every provider not in `keep`; the number deleted.
fn remove_records(dir: &PrivateDir, keep: &[ProviderId]) -> i64 {
    let gone = |id: &ProviderId| !keep.contains(id) && dir.unlink_at(&record_name(*id)).is_ok();
    let n = ProviderId::ALL.iter().filter(|id| gone(id)).count();
    i64::try_from(n).unwrap_or(0)
}

/// With P = `wanted` (the panel list), R = `requested` (this run's `--providers`) and S =
/// the snapshot's providers: P∩R∩S is written; ids not in P, and P∩R−S, lose their record;
/// P−R is left alone (another run keeps it current). A record that can't be written goes
/// too, so old numbers never look current, and never stops the others.
fn write_records(
    env: &Env,
    snapshot: &Snapshot,
    wanted: &[ProviderId],
    requested: &[ProviderId],
    now: Timestamp,
) -> Res<()> {
    let Some(dir) = records_folder(env)? else {
        return Ok(());
    };
    let mut keep: Vec<ProviderId> = Vec::new();
    for id in wanted {
        let current = || {
            let own: Vec<&Report> = snapshot
                .reports
                .iter()
                .filter(|r| r.provider == *id)
                .collect();
            let data = record(*id, &own, now)?.ascii().into_bytes();
            let name = record_name(*id);
            let fits = data.len() as u64 <= MAX_RECORD_BYTES;
            let temporary = hidden_temp_name(&name).ok().filter(|_| fits)?;
            replace(&dir, &name, &temporary, &data).ok()
        };
        if !requested.contains(id) || current().is_some() {
            keep.push(*id);
        }
    }
    remove_records(&dir, &keep);
    Ok(())
}

const ERRORS: [&str; 2] = ["unsafe-file", "os-error"];

/// `--agents-panel clear`: our records but the kept ones, and our temporaries.
pub fn clear(keep: &[ProviderId], env: &Env) -> Res<J> {
    let done = || {
        let mut removed = 0;
        if let Some(dir) = records_folder(env)? {
            removed = remove_records(&dir, keep);
            os(dir.entries())?;
            sweep(&dir, is_record_temporary);
        }
        Ok(J::obj([
            ("ok", J::Bool(true)),
            ("removed", J::Int(removed)),
        ]))
    };
    base::reply(done(), &ERRORS)
}

/// `--agents-panel stale` (the app's quit): our records say that nobody refreshes their
/// numbers any more. The numbers, their times and the status stay. A record without numbers
/// has nothing to mark; a file that is not a record of ours, whatever its name, is left.
pub fn stale(env: &Env) -> Res<J> {
    let done = || {
        let mut marked = 0;
        if let Some(dir) = records_folder(env)? {
            let hit = |id: &&ProviderId| mark(&dir, **id).unwrap_or(false);
            marked = ProviderId::ALL.iter().filter(hit).count();
        }
        let marked = J::Int(i64::try_from(marked).unwrap_or(0));
        Ok(J::obj([("ok", J::Bool(true)), ("marked", marked)]))
    };
    base::reply(done(), &ERRORS)
}

/// Whether the record of `id` was rewritten as stale.
fn mark(dir: &PrivateDir, id: ProviderId) -> Res<bool> {
    let name = record_name(id);
    let Some(old) = read_strict(dir, &name, MAX_RECORD_BYTES)? else {
        return Ok(false);
    };
    let Some(record) = parse(&old, MAX_RECORD_DEPTH, Repeats::Refuse) else {
        return Ok(false);
    };
    let with_accounts: Vec<&str> = RECORD_KEYS.into_iter().chain(["accounts"]).collect();
    let ours = (record.has_exactly(&RECORD_KEYS) || record.has_exactly(&with_accounts))
        && record.get("schemaVersion") == Some(&J::Int(RECORD_SCHEMA))
        && record.get("id").and_then(J::as_str)
            == Some(format!("{RECORD_PREFIX}{}", id.as_str()).as_str());
    if !ours {
        return Ok(false);
    }
    let new = marked(&record, "limitsStale").ascii().into_bytes();
    if new == old || new.len() as u64 > MAX_RECORD_BYTES {
        return Ok(false);
    }
    let temporary = hidden_temp_name(&name)?;
    // Compare before write: a usage run's newer record wins.
    let cap = MAX_RECORD_BYTES;
    replace_expected(dir, &name, &temporary, &new, FILE_MODE, Some(&old), cap)?;
    Ok(true)
}

/// A record or one of its accounts with `flag` set and a help text, if it has limits.
fn marked(part: &J, flag: &str) -> J {
    let Some(members) = part.as_obj() else {
        return part.clone();
    };
    let limits = part.get("limits").and_then(J::as_arr);
    let numbers = limits.is_some_and(|l| !l.is_empty());
    let new = |(k, v): &(String, J)| {
        let v = match k.as_str() {
            k if k == flag && numbers => J::Bool(true),
            "authHelpText" if numbers && v.as_str() == Some("") => J::str(STALE_HELP),
            "accounts" => J::Arr(
                v.as_arr()
                    .unwrap_or_default()
                    .iter()
                    .map(|a| marked(a, "stale"))
                    .collect(),
            ),
            _ => v.clone(),
        };
        (k.clone(), v)
    };
    J::obj(members.iter().map(new))
}

// --- the bar file ------------------------------------------------------------------------

/// The whole percent shown, 0 to 100, half up.
fn whole(used: f64) -> i64 {
    // In 0..=100 after the clamp (not a number: 0), so the cast is exact.
    #[allow(clippy::cast_possible_truncation)]
    let n = (used.clamp(0.0, 100.0) + 0.5).floor() as i64;
    n
}

/// The highest whole percent, its band, one tooltip line per provider (its primary account,
/// as in the records).
fn bar_content(snapshot: &Snapshot, now: Timestamp) -> Res<J> {
    let mut highest: Option<i64> = None;
    let mut lines: Vec<String> = Vec::new();
    let mut seen: Vec<ProviderId> = Vec::new();
    for id in snapshot.reports.iter().map(|r| r.provider) {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let own: Vec<&Report> = snapshot
            .reports
            .iter()
            .filter(|r| r.provider == id)
            .collect();
        let Some(r) = primary(&own) else { continue };
        let mut parts = Vec::new();
        for w in &r.windows {
            let n = whole(w.used_percent.as_f64());
            highest = highest.max(Some(n));
            if parts.len() < MAX_BAR_LIMITS {
                // No newline either: no part can add a tooltip line of its own.
                parts.push(format!(
                    "{} {n}%",
                    plain(&caption(w.label.as_str()), "limit")
                ));
            }
        }
        let said = if parts.is_empty() {
            let status = status_text(r, "Usage");
            if status.is_empty() {
                "no usage yet".to_owned()
            } else {
                status
            }
        } else {
            parts.join(", ")
        };
        lines.push(format!("{}: {said}", id.entry().display_name));
    }
    let class = match highest {
        None => "none",
        Some(n) if n >= CRITICAL => "critical",
        Some(n) if n >= WARN => "warn",
        Some(_) => "normal",
    };
    loop {
        let tooltip = if lines.is_empty() {
            BAR_EMPTY.to_owned()
        } else {
            lines.join("\n")
        };
        if !tooltip.split('\n').all(is_plain) {
            return Err(OS_ERROR); // Unreachable: every part was checked; never written.
        }
        let content = J::obj([
            ("format", J::str(BAR_FORMAT)),
            ("version", J::Int(1)),
            ("updatedAt", J::str(iso(now))),
            (
                "text",
                J::str(highest.map_or_else(String::new, |n| format!("{n}%"))),
            ),
            ("tooltip", J::str(tooltip)),
            ("class", J::str(class)),
        ]);
        if content.ascii().len() <= MAX_BAR_BYTES {
            return Ok(content);
        }
        if lines.len() <= 1 {
            return Err(OS_ERROR);
        }
        lines.pop();
    }
}

/// A temporary of the bar file.
pub fn is_bar_temporary(name: &str) -> bool {
    name.strip_prefix(".usage.json").is_some_and(is_temp_tail)
}

/// Into `<state>/hearthwire/bar`, which `open` makes ours and 0700.
fn write_bar(env: &Env, snapshot: &Snapshot, now: Timestamp) -> Res<()> {
    let data = bar_content(snapshot, now)?.ascii().into_bytes();
    let dir = env
        .open(&env.state()?, &[STATE_DIR, BAR_DIR], true)?
        .ok_or(OS_ERROR)?;
    sweep(&dir, is_bar_temporary);
    replace(&dir, BAR_FILE, &hidden_temp_name(BAR_FILE)?, &data)
}

// --- after the usage run -----------------------------------------------------------------

/// The files the app asked for, after the reply of a `--providers` run was printed and
/// flushed. App mode only, each variable only with its exact value. Never fails, never
/// prints: these files never change the run.
pub fn publish(env: &Env, snapshot: &Snapshot, requested: &[ProviderId], now: Timestamp) {
    if frontend::mode(env) != Ok(Mode::App) {
        return;
    }
    let text = |name| env.var(name).and_then(|v| v.to_str());
    if let Some(wanted) = text(AGENTS_VARIABLE).and_then(parse_list) {
        let _ = write_records(env, snapshot, &wanted, requested, now);
    }
    if text(BAR_VARIABLE) == Some("1") {
        let _ = write_bar(env, snapshot, now);
    }
}

#[cfg(test)]
#[path = "agentspanel_tests.rs"]
mod tests;
