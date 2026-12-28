//! `--usage-history` (1.x core/usagehistory.py, plan D70): the opt-in usage history of one
//! widget, for the Usage tab's sparklines.
//!
//! ```text
//! <data>/hearthwire/usage-history/   0700
//!     applet-<N>.json   0600  {"history_version":1,"series":[...]}, one per widget
//!     history.lock      0600, empty; only its flock matters
//! ```
//!
//! A sample is the percent used per catalog (provider, metric) pair in an hour bucket;
//! nothing else is stored: no names, plans, amounts, accounts or other times. Seven days
//! are kept. The shared `history.json` of early builds is never read; a clear deletes it.

use std::collections::BTreeMap;

use hw_contract::catalog::{MetricId, ProviderId};
use hw_core::storage::{APP_DIR, Access, PrivateDir};

use crate::base::{self, Env, Fail, Res, SHORT_LOCK, Sys, refuse};
use crate::frontend::{self, MAX_INT_ARGUMENT, Mode};
use crate::json::{self, J, Repeats};

const HISTORY_DIR: &str = "usage-history";
const FORMER_FILE: &str = "history.json";
const LOCK: &str = "history.lock";
const VERSION: i64 = 1;
const BUCKET_SECONDS: i64 = 3600;
/// Seven days of hour buckets behind the current one: at most 169 points.
const KEEP_BUCKETS: i64 = 7 * 24;
const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_PAIRS: usize = 64;
/// document > series > entry > points > point is 5; one more leaves room.
const MAX_DEPTH: usize = 6;

const ERRORS: &[&str] = &[
    "bad-sample",
    "symlink",
    "not-directory",
    "not-owned",
    "busy",
    "legacy-data",
    "applet-not-found",
    "bad-frontend",
    "os-error",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Read(u64),
    Record(u64, String),
    Clear(u64),
    ClearAll,
}

/// A catalog pair's place in catalog order: (provider, metric) indexes.
type Pair = (usize, usize);
/// Percent used per hour bucket, per pair.
type History = BTreeMap<Pair, BTreeMap<i64, i64>>;

fn metrics(provider: usize) -> &'static [MetricId] {
    ProviderId::ALL[provider].entry().metrics
}

/// The pair of these ids when the catalog tracks a percentage for it (`extra_usage` is
/// money, so it is never recorded).
fn pair(provider: &str, metric: &str) -> Option<Pair> {
    let p = ProviderId::ALL
        .iter()
        .position(|x| x.as_str() == provider)?;
    let m = metrics(p)
        .iter()
        .position(|m| *m != MetricId::ExtraUsage && m.as_str() == metric)?;
    Some((p, m))
}

/// `provider.metric=N,...`: N 0..=100 without sign or leading zero, at most 64 pairs, each
/// a catalog pair, none twice.
fn parse_sample(text: &str) -> Option<BTreeMap<Pair, i64>> {
    let items: Vec<&str> = text.split(',').collect();
    if items.len() > MAX_PAIRS {
        return None;
    }
    let mut out = BTreeMap::new();
    for item in items {
        let (name, used) = item.split_once('=')?;
        let (provider, metric) = name.split_once('.')?;
        let used = i64::try_from(base::plain_int(used, 100)?).ok()?;
        if out.insert(pair(provider, metric)?, used).is_some() {
            return None;
        }
    }
    Some(out)
}

fn file_name(applet: u64) -> Res<String> {
    if (1..=MAX_INT_ARGUMENT).contains(&applet) {
        Ok(format!("applet-{applet}.json"))
    } else {
        refuse("applet-not-found")
    }
}

/// A leftover temporary of any widget's file, or of an early build's.
fn is_stale(name: &str) -> bool {
    let tail = name.strip_prefix(FORMER_FILE).or_else(|| {
        let rest = name.strip_prefix("applet-")?;
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (id, rest) = rest.split_at(digits);
        base::plain_int(id, u64::MAX).filter(|n| *n > 0)?;
        rest.strip_prefix(".json")
    });
    tail.is_some_and(base::is_temp_tail)
}

fn bucket_of(now: i64) -> i64 {
    now - now.rem_euclid(BUCKET_SECONDS)
}

/// Only the last seven days up to the current bucket.
fn pruned(mut history: History, now: i64) -> History {
    let newest = bucket_of(now);
    let oldest = newest - KEEP_BUCKETS * BUCKET_SECONDS;
    for points in history.values_mut() {
        points.retain(|t, _| (oldest..=newest).contains(t));
    }
    history.retain(|_, points| !points.is_empty());
    history
}

fn series(history: &History) -> J {
    let entry = |(&(p, m), points): (&Pair, &BTreeMap<i64, i64>)| {
        let point = |(t, u): (&i64, &i64)| J::Arr(vec![J::Int(*t), J::Int(*u)]);
        J::obj([
            ("provider_id", J::str(ProviderId::ALL[p].as_str())),
            ("metric_id", J::str(metrics(p)[m].as_str())),
            ("points", J::Arr(points.iter().map(point).collect())),
        ])
    };
    J::Arr(history.iter().map(entry).collect())
}

fn encode(history: &History) -> Vec<u8> {
    J::obj([
        ("history_version", J::Int(VERSION)),
        ("series", series(history)),
    ])
    .ascii()
    .into_bytes()
}

/// The stored history; a corrupt or wrong-version file is empty, and series the catalog
/// does not track and odd points are skipped.
fn decode(data: &[u8]) -> History {
    let mut out = History::new();
    let doc = json::parse(data, MAX_DEPTH, Repeats::Refuse)
        .filter(|d| d.has_exactly(&["history_version", "series"]))
        .filter(|d| d.get("history_version").and_then(J::as_int) == Some(VERSION));
    let entries = doc
        .as_ref()
        .and_then(|d| d.get("series"))
        .and_then(J::as_arr);
    for e in entries.unwrap_or_default() {
        let word = |k| e.get(k).and_then(J::as_str).unwrap_or_default();
        let Some(pair) = pair(word("provider_id"), word("metric_id")) else {
            continue;
        };
        for p in e.get("points").and_then(J::as_arr).unwrap_or_default() {
            let Some([J::Int(t), J::Int(used)]) = p.as_arr() else {
                continue;
            };
            if *t >= 0 && t % BUCKET_SECONDS == 0 && (0..=100).contains(used) {
                out.entry(pair).or_default().insert(*t, *used);
            }
        }
    }
    out
}

fn folder(env: &Env, create: bool) -> Res<Option<PrivateDir>> {
    if create {
        base::refuse_former_data(env)?;
    }
    env.open(&env.data()?, &[APP_DIR, HISTORY_DIR], create)
}

fn read_file(dir: &PrivateDir, name: &str) -> Res<Option<Vec<u8>>> {
    base::read_or_empty(dir, name, MAX_FILE_BYTES, false)
}

fn reply(history: &History, now: i64) -> J {
    J::obj([
        ("ok", J::Bool(true)),
        ("history_version", J::Int(VERSION)),
        ("bucket_seconds", J::Int(BUCKET_SECONDS)),
        ("now", J::Int(now)),
        ("series", series(history)),
    ])
}

/// Whether the file holds exactly `history` (or is rightly missing).
fn is_stored(history: &History, data: Option<&[u8]>) -> bool {
    if history.is_empty() {
        data.is_none()
    } else {
        data == Some(&encode(history))
    }
}

/// Under the lock: the file pruned to `now`, changed by `change`, written when that made
/// a difference, deleted when nothing is left.
fn update(
    dir: &PrivateDir,
    name: &str,
    now: i64,
    change: impl FnOnce(&mut History),
) -> Res<History> {
    base::sweep(dir, is_stale);
    let data = read_file(dir, name)?;
    let mut history = pruned(decode(data.as_deref().unwrap_or_default()), now);
    change(&mut history);
    if !is_stored(&history, data.as_deref()) {
        if history.is_empty() {
            base::delete(dir, name)?;
        } else {
            base::replace(dir, name, &base::temp_name(name)?, &encode(&history))?;
        }
    }
    Ok(history)
}

/// The last seven days. Makes nothing; a file with older or odd points is pruned under the
/// lock, and a lock held too long only puts that off.
fn read(env: &Env, sys: &dyn Sys, applet: u64) -> Res<J> {
    let name = file_name(applet)?;
    let dir = folder(env, false)?;
    let data = match &dir {
        Some(d) => read_file(d, &name)?,
        None => None,
    };
    let now = sys.unix();
    let history = pruned(decode(data.as_deref().unwrap_or_default()), now);
    let Some(dir) = dir.filter(|_| !is_stored(&history, data.as_deref())) else {
        return Ok(reply(&history, now));
    };
    match base::lock(&dir, LOCK, SHORT_LOCK, sys) {
        Ok(_held) => {
            let now = sys.unix();
            Ok(reply(&update(&dir, &name, now, |_| {})?, now))
        }
        Err(Fail::Code("busy")) => Ok(reply(&history, now)),
        Err(e) => Err(e),
    }
}

/// One sample into the current hour's bucket (the last one wins).
fn record(env: &Env, sys: &dyn Sys, applet: u64, sample: &str) -> Res<J> {
    let name = file_name(applet)?;
    let sample = parse_sample(sample).ok_or(Fail::Code("bad-sample"))?;
    let dir = folder(env, true)?.ok_or(base::OS_ERROR)?;
    let _held = base::lock(&dir, LOCK, SHORT_LOCK, sys)?;
    let now = sys.unix();
    let history = update(&dir, &name, now, |h| {
        for (pair, used) in sample {
            h.entry(pair).or_default().insert(bucket_of(now), used);
        }
    })?;
    Ok(reply(&history, now))
}

/// One widget's history, or (`None`) the whole folder. The folder goes too once only the
/// lock is left.
fn clear(env: &Env, sys: &dyn Sys, applet: Option<u64>) -> Res<J> {
    let done = J::obj([("ok", J::Bool(true))]);
    let name = applet.map(file_name).transpose()?;
    let Some(app) = env.open(&env.data()?, &[APP_DIR], false)? else {
        return Ok(done);
    };
    let Some(dir) = app.child(HISTORY_DIR, Access::Read)? else {
        return Ok(done);
    };
    let _held = base::lock(&dir, LOCK, SHORT_LOCK, sys)?;
    if let Some(name) = name {
        base::delete(&dir, &name)?;
        base::delete(&dir, FORMER_FILE)?;
        base::sweep(&dir, is_stale);
        if base::os(dir.entries())?.iter().any(|e| e.name != LOCK) {
            return Ok(done);
        }
    }
    app.remove_tree(HISTORY_DIR.as_ref())?;
    Ok(done)
}

/// The reply. The applet must be this front end's; the app never clears every widget's.
pub fn run(operation: &Operation, env: &Env, sys: &dyn Sys) -> Res<J> {
    let done = || match operation {
        Operation::ClearAll if frontend::mode(env)? == Mode::App => refuse("applet-not-found"),
        Operation::ClearAll => clear(env, sys, None),
        Operation::Read(n) => {
            frontend::check_applet(*n, env)?;
            read(env, sys, *n)
        }
        Operation::Record(n, sample) => {
            frontend::check_applet(*n, env)?;
            record(env, sys, *n, sample)
        }
        Operation::Clear(n) => {
            frontend::check_applet(*n, env)?;
            clear(env, sys, Some(*n))
        }
    };
    base::reply(done(), ERRORS)
}

#[cfg(test)]
#[path = "usagehistory_tests.rs"]
mod tests;
