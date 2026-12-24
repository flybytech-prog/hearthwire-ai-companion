//! The per-credential last-good cache (plan §2.5, §7 Omarchy `LimitsCache`).
//!
//! - One file per provider account: `$XDG_CACHE_HOME/hearthwire/limits/<provider>-<key>.json`
//!   (0700 folders, a 0600 file, `PrivateDir` rules: never through a link, owner
//!   checked). It holds the numbers of the last good reading only: plan, windows, billing
//!   and `fetched_at`. Never a token, a token hash, a path or an account name (the `key`
//!   is the account key, a hash of the folder path).
//! - 15 s probe reuse: a good reading measured less than 15 s ago is given again without
//!   a request.
//! - Kept past a failure (v3 only; the v2 output stays as 1.x printed it): a failed check
//!   (`error`, `rate_limited`, `paused`) keeps the last good numbers with `stale: true`
//!   and their `fetched_at`. A sign-in that is gone (`unauthenticated`) shows none.
//! - A 429 within 15 min of the last good reading: those numbers are still current
//!   (`stale: false`).
//! - Elapsed windows come back at 0 with no reset time.
//! - Written only when newer (`only_if_newer`). A file that is unreadable, foreign, of
//!   another account, or breaks any rule below is ignored.

use hw_contract::catalog::{MetricId, ProviderId};
use hw_contract::model::{AccountKey, Billing, BillingKind, Label, Window};
use hw_contract::num::Number;
use hw_contract::time::{IsoZ, Timestamp};
use hw_contract::vocab::{FailureKind, Message, Status};
use hw_core::storage::{APP_DIR, Access, Dirs, Expect, Owner, PrivateDir};
use serde::{Deserialize, Serialize};

use crate::base::Reading;
use crate::parse::{add_micros, micros};

/// The cache folder below `$XDG_CACHE_HOME/hearthwire`.
pub const LIMITS_DIR: &str = "limits";
/// The probe reuse window (Omarchy `LimitsCache`).
pub const PROBE_REUSE_US: i64 = 15 * 1_000_000;
/// How long after a good reading a 429 leaves it current.
pub const STILL_CURRENT_US: i64 = 15 * 60 * 1_000_000;
/// The largest stored file read.
pub const MAX_BYTES: u64 = 64 * 1024;
const MAX_WINDOWS: usize = 16;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredWindow {
    metric: MetricId,
    label: Label,
    used_percent: Number,
    resets_at: Option<IsoZ>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredBilling {
    kind: BillingKind,
    used_amount: Option<Number>,
    limit_amount: Option<Number>,
    currency_code: Option<String>,
    remaining_credits: Option<Number>,
    usd_value: Option<Number>,
}

/// A reading field by field (the cache and the Claude pacing file).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredReading {
    status: Status,
    failure_kind: Option<FailureKind>,
    message: Option<Message>,
    retry_at: Option<IsoZ>,
    fetched_at: Option<IsoZ>,
    plan: Option<String>,
    windows: Vec<StoredWindow>,
    billing: Option<StoredBilling>,
}

fn plan_ok(p: &str) -> bool {
    let n = p.chars().count();
    (1..=64).contains(&n) && !p.chars().any(char::is_control) && !p.contains('@')
}

impl StoredReading {
    pub(crate) fn of(r: &Reading) -> Self {
        Self {
            status: r.status,
            failure_kind: r.failure_kind,
            message: r.message.clone(),
            retry_at: r.retry_at.map(IsoZ),
            fetched_at: r.fetched_at.map(IsoZ),
            plan: r.plan.clone(),
            windows: r
                .windows
                .iter()
                .map(|w| StoredWindow {
                    metric: w.metric,
                    label: w.label.clone(),
                    used_percent: w.used_percent,
                    resets_at: w.resets_at.map(IsoZ),
                })
                .collect(),
            billing: r.billing.as_ref().map(|b| StoredBilling {
                kind: b.kind,
                used_amount: b.used_amount,
                limit_amount: b.limit_amount,
                currency_code: b.currency_code.clone(),
                remaining_credits: b.remaining_credits,
                usd_value: b.usd_value,
            }),
        }
    }

    /// The reading, when every field is one a provider of `provider` could have made.
    pub(crate) fn reading(&self, provider: ProviderId) -> Option<Reading> {
        let entry = provider.entry();
        if self.windows.len() > MAX_WINDOWS || self.plan.as_deref().is_some_and(|p| !plan_ok(p)) {
            return None;
        }
        let mut windows = Vec::new();
        for w in &self.windows {
            let v = w.used_percent.as_f64();
            if !entry.has_metric(w.metric)
                || w.metric.metric().window.is_none()
                || !(0.0..=100.0).contains(&v)
            {
                return None;
            }
            windows.push(Window {
                metric: w.metric,
                label: w.label.clone(),
                used_percent: w.used_percent,
                resets_at: w.resets_at.as_ref().map(|t| t.0),
            });
        }
        let billing = match &self.billing {
            None => None,
            Some(b) => {
                let metric = match b.kind {
                    BillingKind::FlexCreditBalance => MetricId::Credits,
                    _ => MetricId::ExtraUsage,
                };
                if !entry.has_metric(metric)
                    || b.currency_code
                        .as_deref()
                        .is_some_and(|c| c.len() != 3 || !c.bytes().all(|x| x.is_ascii_uppercase()))
                {
                    return None;
                }
                Some(Billing {
                    kind: b.kind,
                    used_amount: b.used_amount,
                    limit_amount: b.limit_amount,
                    currency_code: b.currency_code.clone(),
                    remaining_credits: b.remaining_credits,
                    usd_value: b.usd_value,
                })
            }
        };
        Some(Reading {
            status: self.status,
            failure_kind: self.failure_kind,
            message: self.message.clone(),
            retry_at: self.retry_at.as_ref().map(|t| t.0),
            fetched_at: self.fetched_at.as_ref().map(|t| t.0),
            stale: false,
            plan: self.plan.clone(),
            windows,
            billing,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheFile {
    v: u8,
    provider: ProviderId,
    key: AccountKey,
    reading: StoredReading,
}

fn file_name(provider: ProviderId, key: &AccountKey) -> String {
    format!("{}-{}.json", provider.as_str(), key.as_str())
}

fn dir(dirs: &dyn Dirs, access: Access, owner: Owner) -> Option<PrivateDir> {
    let base = dirs.cache_home().ok()?;
    PrivateDir::open(&base, &[APP_DIR, LIMITS_DIR], access, owner)
        .ok()
        .flatten()
}

/// 1.x Antigravity's own token cache (`legacy.py` `CACHE_FILE`), in `<cache>/hearthwire/`.
pub const LEGACY_AGY_CACHE: &str = "antigravity-auth.json";

/// 1.x's temporary name of that cache (`legacy.py` `CACHE_TEMPORARY`:
/// `.antigravity-auth.json.<32 lowercase hex>.tmp`).
pub fn is_legacy_agy_temp(name: &str) -> bool {
    name.strip_prefix(".antigravity-auth.json.")
        .and_then(|r| r.strip_suffix(".tmp"))
        .is_some_and(|hex| {
            hex.len() == 32
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

/// Plan §2.5 / Q5: 1.x Antigravity's token cache and its temporary files are removed on
/// a run that reads Antigravity through `agy`, by 036's own-file rules: only in our own
/// `<cache>/hearthwire/` (opened `PrivateDir`, never through a link, of the session user,
/// never created), only those exact names, each removed as itself (a link as a link,
/// never followed; a file of another user or a folder is left). Nothing else is
/// touched. The names removed (tests).
pub fn remove_legacy_antigravity(dirs: &dyn Dirs, owner: Owner) -> Vec<String> {
    let Ok(base) = dirs.cache_home() else {
        return Vec::new();
    };
    let Ok(Some(app)) = PrivateDir::open(&base, &[APP_DIR], Access::Read, owner) else {
        return Vec::new();
    };
    let mut names = app.names().unwrap_or_default();
    names.retain(|n| n == LEGACY_AGY_CACHE || is_legacy_agy_temp(n));
    names.retain(|n| app.remove(n).is_ok());
    names
}

/// The stored last good reading of an account (`None` when there is none or it breaks a
/// rule).
pub fn load(
    dirs: &dyn Dirs,
    owner: Owner,
    provider: ProviderId,
    key: &AccountKey,
) -> Option<Reading> {
    let bytes = dir(dirs, Access::Read, owner)?
        .read(&file_name(provider, key), MAX_BYTES)
        .ok()??;
    let value = hw_core::json::parse(
        &bytes,
        hw_core::json::Limits {
            max_bytes: usize::try_from(MAX_BYTES).ok()?,
            max_depth: 8,
        },
        hw_core::json::Top::Object,
    )
    .ok()?;
    let file: CacheFile = serde_json::from_value(value).ok()?;
    if file.v != 1 || file.provider != provider || &file.key != key {
        return None;
    }
    let r = file.reading.reading(provider)?;
    (r.status == Status::Ok && r.failure_kind.is_none() && r.message.is_none())
        .then_some(r)
        .filter(|r| r.fetched_at.is_some())
}

/// Stores a good reading when it is newer than the stored one (`only_if_newer`).
/// A refusal (a link, a foreign file) only means: no cache this time.
pub fn store(dirs: &dyn Dirs, owner: Owner, provider: ProviderId, key: &AccountKey, r: &Reading) {
    let Some(at) = r.fetched_at.filter(|_| r.is_ok()) else {
        return;
    };
    if load(dirs, owner, provider, key)
        .and_then(|old| old.fetched_at)
        .is_some_and(|old| old >= at)
    {
        return;
    }
    let Some(d) = dir(dirs, Access::Write, owner) else {
        return;
    };
    let file = CacheFile {
        v: 1,
        provider,
        key: key.clone(),
        reading: StoredReading::of(r),
    };
    if let Ok(mut bytes) = serde_json::to_vec(&file) {
        bytes.push(b'\n');
        let _ = d.write(&file_name(provider, key), &bytes, Expect::Any);
    }
}

/// Elapsed windows return at 0 with no reset time.
pub fn zero_elapsed(windows: &mut [Window], now: Timestamp) {
    for w in windows {
        if w.resets_at.is_some_and(|t| t <= now) {
            w.used_percent = Number::Int(0);
            w.resets_at = None;
        }
    }
}

/// The 15 s probe reuse: the stored good reading when it was measured less than 15 s
/// before `now` (and not in the future).
pub fn reuse(
    dirs: &dyn Dirs,
    owner: Owner,
    provider: ProviderId,
    key: &AccountKey,
    now: Timestamp,
) -> Option<Reading> {
    let mut r = load(dirs, owner, provider, key)?;
    let at = r.fetched_at?;
    let age = micros(now) - micros(at);
    if !(0..PROBE_REUSE_US).contains(&age) {
        return None;
    }
    zero_elapsed(&mut r.windows, now);
    Some(r)
}

/// A failed check with the last good numbers kept (module docs). `reading` unchanged
/// when it is good, a sign-in that is gone, or there is nothing stored.
pub fn merge(reading: Reading, last: Option<Reading>, now: Timestamp) -> Reading {
    let keeps = matches!(
        reading.status,
        Status::Error | Status::RateLimited | Status::Paused
    );
    let Some(last) = last.filter(|_| keeps) else {
        return reading;
    };
    let Some(at) = last.fetched_at else {
        return reading;
    };
    let current = reading.status == Status::RateLimited
        && add_micros(at, STILL_CURRENT_US).is_some_and(|until| now <= until)
        && at <= now;
    let mut windows = last.windows;
    zero_elapsed(&mut windows, now);
    Reading {
        fetched_at: Some(at),
        stale: !current,
        plan: last.plan,
        windows,
        billing: last.billing,
        ..reading
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::{spend, window};
    use crate::testkit::{dirs_in, scratch, ts};
    use std::os::unix::fs::PermissionsExt;

    fn key() -> AccountKey {
        AccountKey::from_canonical_home(b"/hw-test/.claude").unwrap()
    }

    fn good(at: &str) -> Reading {
        Reading::ok_usage(
            Some("Max 20x".into()),
            vec![
                window(
                    MetricId::Session,
                    "Session · 5h",
                    42.0,
                    Some(ts("2027-01-15T05:00:00Z")),
                )
                .unwrap(),
                window(MetricId::Weekly, "Weekly · 7d", 18.0, None).unwrap(),
            ],
            Some(spend(5.0, Some(10.0))),
            ts(at),
        )
    }

    #[test]
    fn stores_only_numbers_privately_and_only_when_newer() {
        let s = scratch("cache-store");
        let d = dirs_in(&s);
        let me = Owner::current();
        let p = ProviderId::Claude;
        store(&d, me, p, &key(), &good("2027-01-15T00:00:00Z"));
        let f = s
            .join("cache/hearthwire/limits")
            .join(format!("claude-{}.json", key().as_str()));
        let text = std::fs::read_to_string(&f).unwrap();
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(f.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        for bad in ["token", "Bearer", "/hw-test", "@"] {
            assert!(!text.contains(bad), "{bad} in {text}");
        }
        assert_eq!(load(&d, me, p, &key()), Some(good("2027-01-15T00:00:00Z")));
        // An older reading never replaces a newer one.
        store(&d, me, p, &key(), &good("2027-01-14T00:00:00Z"));
        assert_eq!(
            load(&d, me, p, &key()).unwrap().fetched_at,
            Some(ts("2027-01-15T00:00:00Z"))
        );
        // A failed reading is never stored: the file stays as it was, and a first failed
        // reading of another account writes no file at all.
        let kept = std::fs::read(&f).unwrap();
        let failed = Reading {
            fetched_at: Some(ts("2027-01-16T00:00:00Z")),
            ..Reading::errored("Claude could not be reached.", FailureKind::Transient)
        };
        store(&d, me, p, &key(), &failed);
        assert_eq!(std::fs::read(&f).unwrap(), kept);
        let fresh = AccountKey::from_canonical_home(b"/hw-test/.fresh").unwrap();
        store(&d, me, p, &fresh, &failed);
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1);
        // Another provider or account reads nothing.
        assert!(load(&d, me, ProviderId::Codex, &key()).is_none());
        let other = AccountKey::from_canonical_home(b"/hw-test/.other").unwrap();
        assert!(load(&d, me, p, &other).is_none());
        // A file planted at another account's name with our reading inside is refused:
        // the key inside must be the file's own.
        let planted = f.with_file_name(format!("claude-{}.json", other.as_str()));
        std::fs::copy(&f, &planted).unwrap();
        assert!(load(&d, me, p, &other).is_none());
        let as_codex = f.with_file_name(format!("codex-{}.json", key().as_str()));
        std::fs::copy(&f, &as_codex).unwrap();
        assert!(load(&d, me, ProviderId::Codex, &key()).is_none());
    }

    #[test]
    fn a_bad_or_planted_file_is_ignored() {
        let s = scratch("cache-bad");
        let d = dirs_in(&s);
        let me = Owner::current();
        let p = ProviderId::Claude;
        store(&d, me, p, &key(), &good("2027-01-15T00:00:00Z"));
        let f = s
            .join("cache/hearthwire/limits")
            .join(format!("claude-{}.json", key().as_str()));
        let text = std::fs::read_to_string(&f).unwrap();
        for bad in [
            text.replacen("42.0", "420.0", 1),
            text.replacen("\"session\"", "\"spark\"", 1),
            text.replacen("\"v\":1", "\"v\":2", 1),
            text.replacen("\"v\":1", "\"v\":1,\"v\":1", 1),
            text.replacen("\"plan\":\"Max 20x\"", "\"plan\":\"me@example\"", 1),
            "{not json".to_owned(),
        ] {
            std::fs::write(&f, &bad).unwrap();
            assert!(load(&d, me, p, &key()).is_none(), "{bad}");
        }
        // A link at the file: never read through.
        std::fs::remove_file(&f).unwrap();
        let elsewhere = s.join("elsewhere.json");
        std::fs::write(&elsewhere, &text).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &f).unwrap();
        assert!(load(&d, me, p, &key()).is_none());
    }

    #[test]
    fn probe_reuse_is_15_seconds_and_zeroes_elapsed_windows() {
        let s = scratch("cache-reuse");
        let d = dirs_in(&s);
        let me = Owner::current();
        let p = ProviderId::Claude;
        store(&d, me, p, &key(), &good("2027-01-15T04:59:50Z"));
        let r = reuse(&d, me, p, &key(), ts("2027-01-15T05:00:04Z")).unwrap();
        assert_eq!(r.fetched_at, Some(ts("2027-01-15T04:59:50Z")));
        assert_eq!(r.windows[0].used_percent, Number::Int(0));
        assert_eq!(r.windows[0].resets_at, None);
        assert_eq!(r.windows[1].used_percent, Number::Float(18.0));
        assert!(reuse(&d, me, p, &key(), ts("2027-01-15T05:00:05Z")).is_none());
        assert!(reuse(&d, me, p, &key(), ts("2027-01-15T04:59:49Z")).is_none());
    }

    #[test]
    fn a_failure_keeps_the_last_good_numbers_as_stale() {
        let last = good("2027-01-15T00:00:00Z");
        let now = ts("2027-01-15T00:10:00Z");
        let down = Reading::errored("Claude could not be reached.", FailureKind::Transient);
        let m = merge(down.clone(), Some(last.clone()), now);
        assert!(m.stale);
        assert_eq!(m.status, Status::Error);
        assert_eq!(m.fetched_at, last.fetched_at);
        assert_eq!(m.windows.len(), 2);
        assert_eq!(m.plan.as_deref(), Some("Max 20x"));
        // A 429 within 15 min: still current.
        let limited = Reading::rate_limited("Claude is rate limited. Try again later.", now);
        let m = merge(limited.clone(), Some(last.clone()), now);
        assert!(!m.stale);
        assert_eq!(m.retry_at, Some(now));
        let m = merge(limited, Some(last.clone()), ts("2027-01-15T00:15:01Z"));
        assert!(m.stale);
        // Paused keeps them too; a sign-in that is gone shows none.
        let paused = Reading::paused();
        assert!(merge(paused, Some(last.clone()), now).stale);
        let gone = Reading::unauthenticated("Not logged in. Run `claude` to authenticate.");
        assert_eq!(merge(gone.clone(), Some(last.clone()), now), gone);
        // Good and nothing stored: unchanged.
        let fresh = good("2027-01-15T00:10:00Z");
        assert_eq!(merge(fresh.clone(), Some(last), now), fresh);
        assert_eq!(merge(down.clone(), None, now), down);
        // Elapsed windows are zeroed in the kept numbers.
        let m = merge(
            down,
            Some(good("2027-01-15T00:00:00Z")),
            ts("2027-01-15T06:00:00Z"),
        );
        assert_eq!(m.windows[0].used_percent, Number::Int(0));
    }

    /// Plan §2.5: the 1.x token cache and its exact temporary names are removed, each as
    /// itself: a link as a link (its target stays), never a folder, never another name;
    /// nothing through a linked `hearthwire/` and nothing created when it is missing.
    #[test]
    fn the_1x_antigravity_cache_is_removed_by_its_own_names_only() {
        use std::os::unix::fs::symlink;
        let s = scratch("agy-legacy");
        let d = dirs_in(&s);
        let me = Owner::current();
        // Nothing there: nothing created.
        assert!(remove_legacy_antigravity(&d, me).is_empty());
        assert!(!s.join("cache").join(APP_DIR).exists());
        let app = s.join("cache").join(APP_DIR);
        std::fs::create_dir_all(&app).unwrap();
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o700)).unwrap();
        let tmp = ".antigravity-auth.json.0123456789abcdef0123456789abcdef.tmp";
        let target = s.join("target.json");
        std::fs::write(&target, b"keep").unwrap();
        std::fs::write(app.join(LEGACY_AGY_CACHE), b"{}").unwrap();
        symlink(&target, app.join(tmp)).unwrap();
        let keep = [
            ".antigravity-auth.json.0123456789ABCDEF0123456789abcdef.tmp",
            ".antigravity-auth.json.0123.tmp",
            "antigravity-auth.json.bak",
            "pacing.json",
        ];
        for k in keep {
            std::fs::write(app.join(k), b"x").unwrap();
        }
        std::fs::create_dir(
            app.join(".antigravity-auth.json.ffffffffffffffffffffffffffffffff.tmp"),
        )
        .unwrap();
        let mut gone = remove_legacy_antigravity(&d, me);
        gone.sort();
        assert_eq!(gone, [tmp, LEGACY_AGY_CACHE]);
        assert!(!app.join(LEGACY_AGY_CACHE).exists());
        assert!(std::fs::symlink_metadata(app.join(tmp)).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        for k in keep {
            assert!(app.join(k).exists(), "{k}");
        }
        assert!(
            app.join(".antigravity-auth.json.ffffffffffffffffffffffffffffffff.tmp")
                .is_dir()
        );
        // Another user's folder (by the owner check): nothing removed.
        std::fs::write(app.join(LEGACY_AGY_CACHE), b"{}").unwrap();
        assert!(remove_legacy_antigravity(&d, Owner(me.0.wrapping_add(1))).is_empty());
        assert!(app.join(LEGACY_AGY_CACHE).exists());
        // A linked hearthwire/ folder is never entered.
        let elsewhere = s.join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(elsewhere.join(LEGACY_AGY_CACHE), b"{}").unwrap();
        std::fs::remove_dir_all(&app).unwrap();
        symlink(&elsewhere, &app).unwrap();
        assert!(remove_legacy_antigravity(&d, me).is_empty());
        assert!(elsewhere.join(LEGACY_AGY_CACHE).exists());
    }
}
