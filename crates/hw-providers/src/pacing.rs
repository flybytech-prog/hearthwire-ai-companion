//! Usage-read pacing that every helper run shares (1.x `core/readpacing.py`, task 030;
//! from burakgon/ai-usage-kde-widget #5, MIT). Used by Claude, and by Antigravity for its
//! 5-minute floor (037 decision 18).
//!
//! - One small private file per provider account in `$XDG_RUNTIME_DIR/hearthwire/`
//!   (`<provider>-<key>-pacing.json`, 0600 in a 0700 folder, `PrivateDir` rules), and one
//!   read lock (`<provider>-<key>.read.lock`, a `FileLock`) held while a run decides and
//!   reads. Without a private runtime folder there is no pacing (1.x: no lock folder, the
//!   read runs).
//! - After a good read the next read waits `interval`; until then each run gets that
//!   reading back as it was (its `fetched_at` unchanged), unless one of its windows has
//!   reset since.
//! - After a rate limit the wait is the provider's (capped) retry time or the backoff,
//!   whichever is later: `first_backoff` doubling with each consecutive limit up to
//!   `max_backoff`. Until then each run gets the same rate-limited reply.
//! - Any other outcome starts no wait (a strike count is kept), unless the rules say
//!   `every_outcome` (037d, Antigravity's 5-minute floor): then every outcome is given
//!   back until `interval` ends.
//! - A changed sign-in (another file stamp) ends any wait.
//! - The file holds the reading field by field, the wait end, the strike count and the
//!   login stamp (inode:mtime:size). Never a token, a raw response, a path or a name.
//!   An unreadable, foreign or implausible file never blocks a read.
//! - 2.0 change: a link planted at the file's name is refused (no pacing this run), not
//!   replaced as 1.x did (`PrivateDir` never writes through or over a link).

use std::time::Duration;

use hw_contract::catalog::ProviderId;
use hw_contract::model::AccountKey;
use hw_contract::time::{IsoZ, Timestamp};
use hw_contract::vocab::{FailureKind, Status};
use hw_core::lock::{FileLock, LockError};
use hw_core::storage::{APP_DIR, Access, Dirs, Expect, Owner, PrivateDir};
use serde::{Deserialize, Serialize};

use crate::base::Reading;
use crate::cache::StoredReading;
use crate::parse::{DEFAULT_RETRY_DELAY_US, add_micros, micros};

const VERSION: u8 = 1;
const MAX_BYTES: u64 = 64 * 1024;
const MAX_STRIKES: u32 = 64;

/// The pacing rules of one provider.
#[derive(Debug, Clone, Copy)]
pub struct Rules {
    pub interval_us: i64,
    pub first_backoff_us: i64,
    pub max_backoff_us: i64,
    /// Every outcome starts the wait, not only a good read or a rate limit (037d,
    /// Antigravity's 5-minute floor: each `agy` run writes into the user's agy folder,
    /// whatever it gives). Claude: `false` (1.x).
    pub every_outcome: bool,
}

impl Rules {
    fn backoff(self, strikes: u32) -> i64 {
        let doublings = strikes.saturating_sub(1).min(16);
        self.first_backoff_us
            .saturating_mul(1 << doublings)
            .min(self.max_backoff_us)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u8,
    provider: ProviderId,
    key: AccountKey,
    login: Option<String>,
    strikes: u32,
    wait_until: Option<IsoZ>,
    reply: Option<StoredReading>,
}

/// One run's turn: the read lock is held until it drops.
#[derive(Debug)]
pub struct Turn {
    dir: PrivateDir,
    _lock: FileLock,
    provider: ProviderId,
    key: AccountKey,
    rules: Rules,
    now: Timestamp,
    stamp: Option<String>,
    strikes: u32,
    paced: Option<Reading>,
}

/// Why a turn could not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnError {
    /// Another run held the read lock too long (1.x `CredentialLockTimeout`).
    Busy,
}

fn names(provider: ProviderId, key: &AccountKey) -> (String, String) {
    (
        format!("{}-{}-pacing.json", provider.as_str(), key.as_str()),
        format!("{}-{}.read.lock", provider.as_str(), key.as_str()),
    )
}

/// Starts a turn. `Ok(None)`: no pacing this run (no private runtime folder, or the lock
/// could not be made safely), read as usual.
pub fn turn(
    dirs: &dyn Dirs,
    owner: Owner,
    (provider, key): (ProviderId, &AccountKey),
    rules: Rules,
    timeout: Duration,
    login: impl Fn() -> Option<String>,
    now: Timestamp,
) -> Result<Option<Turn>, TurnError> {
    let Ok(base) = dirs.runtime_dir() else {
        return Ok(None);
    };
    let Ok(Some(dir)) = PrivateDir::open(&base, &[APP_DIR], Access::Write, owner) else {
        return Ok(None);
    };
    let (file, lock) = names(provider, key);
    let lock = match FileLock::acquire_in(&dir, &lock, timeout) {
        Ok(l) => l,
        Err(LockError::Timeout) => return Err(TurnError::Busy),
        Err(_) => return Ok(None),
    };
    let stamp = login();
    let mut t = Turn {
        dir,
        _lock: lock,
        provider,
        key: key.clone(),
        rules,
        now,
        stamp,
        strikes: 0,
        paced: None,
    };
    t.load(&file);
    Ok(Some(t))
}

fn has_reset(r: &Reading, now: Timestamp) -> bool {
    r.windows
        .iter()
        .any(|w| w.resets_at.is_some_and(|t| t <= now))
}

impl Turn {
    fn load(&mut self, file: &str) {
        let Ok(Some(bytes)) = self.dir.read(file, MAX_BYTES) else {
            return;
        };
        let Ok(value) = hw_core::json::parse(
            &bytes,
            hw_core::json::Limits {
                max_bytes: 64 * 1024,
                max_depth: 8,
            },
            hw_core::json::Top::Object,
        ) else {
            return;
        };
        let Ok(state) = serde_json::from_value::<State>(value) else {
            return;
        };
        if state.version != VERSION
            || state.provider != self.provider
            || state.key != self.key
            || state.login != self.stamp
            || state.strikes > MAX_STRIKES
        {
            return;
        }
        self.strikes = state.strikes;
        let longest = self.rules.interval_us.max(self.rules.max_backoff_us);
        let (Some(until), Some(reply)) = (
            state.wait_until.map(|t| t.0),
            state.reply.and_then(|r| r.reading(self.provider)),
        ) else {
            return;
        };
        if !self.rules.every_outcome && !matches!(reply.status, Status::Ok | Status::RateLimited) {
            return;
        }
        let latest = add_micros(self.now, longest);
        if self.now < until && latest.is_some_and(|l| until <= l) && !has_reset(&reply, self.now) {
            self.paced = Some(reply);
        }
    }

    /// The reply to give without reading, when the wait is still on.
    pub fn paced(&self) -> Option<&Reading> {
        self.paced.as_ref()
    }

    fn save(&self, stamp: Option<String>, strikes: u32, wait: Option<(Timestamp, &Reading)>) {
        let state = State {
            version: VERSION,
            provider: self.provider,
            key: self.key.clone(),
            login: stamp,
            strikes,
            wait_until: wait.map(|(t, _)| IsoZ(t)),
            reply: wait.map(|(_, r)| StoredReading::of(r)),
        };
        if let Ok(mut bytes) = serde_json::to_vec(&state) {
            bytes.push(b'\n');
            let (file, _) = names(self.provider, &self.key);
            let _ = self.dir.write(&file, &bytes, Expect::Any);
        }
    }

    /// Records a read's outcome; returns the reply to give (a rate limit gets its wait
    /// stretched to the backoff). `rotated`: the run read with a sign-in it refreshed or
    /// reloaded itself, so the file is stamped again (else the stamp from the start of
    /// the turn is kept, 1.x `settle`).
    pub fn settle(
        &self,
        reading: Reading,
        rotated: bool,
        login: impl Fn() -> Option<String>,
    ) -> Reading {
        let now = self.now;
        let stamp = if rotated { login() } else { self.stamp.clone() };
        if reading.status == Status::Ok {
            if let Some(until) = add_micros(now, self.rules.interval_us) {
                self.save(stamp, 0, Some((until, &reading)));
            }
            return reading;
        }
        if reading.failure_kind == Some(FailureKind::RateLimited) {
            let strikes = (self.strikes + 1).min(MAX_STRIKES);
            let asked = reading
                .retry_at
                .or_else(|| add_micros(now, DEFAULT_RETRY_DELAY_US))
                .unwrap_or(now);
            let floor = add_micros(now, self.rules.backoff(strikes)).unwrap_or(now);
            let cap = add_micros(now, self.rules.max_backoff_us).unwrap_or(now);
            let until = asked.max(floor).min(cap);
            let limited = Reading {
                retry_at: Some(until),
                ..reading
            };
            self.save(stamp, strikes, Some((until, &limited)));
            return limited;
        }
        if self.rules.every_outcome {
            if let Some(until) = add_micros(now, self.rules.interval_us) {
                self.save(stamp, self.strikes, Some((until, &reading)));
            }
            return reading;
        }
        if self.strikes > 0 {
            self.save(stamp, self.strikes, None);
        }
        reading
    }
}

/// Microseconds from `a` to `b` (test helper and the cache's age).
pub fn between(a: Timestamp, b: Timestamp) -> i64 {
    micros(b) - micros(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::window;
    use crate::testkit::{dirs_in, scratch, ts};
    use hw_contract::catalog::MetricId;

    const R: Rules = Rules {
        interval_us: 15 * 60 * 1_000_000,
        first_backoff_us: 5 * 60 * 1_000_000,
        max_backoff_us: 3600 * 1_000_000,
        every_outcome: false,
    };

    fn key() -> AccountKey {
        AccountKey::from_canonical_home(b"/hw-test/.claude").unwrap()
    }

    fn ok(at: &str, reset: Option<&str>) -> Reading {
        Reading::ok_usage(
            Some("Max".into()),
            vec![window(MetricId::Session, "Session · 5h", 42.0, reset.map(ts)).unwrap()],
            None,
            ts(at),
        )
    }

    fn start(d: &hw_core::storage::XdgDirs, at: &str, login: &str) -> Turn {
        let l = login.to_owned();
        turn(
            d,
            Owner::current(),
            (ProviderId::Claude, &key()),
            R,
            Duration::from_secs(1),
            move || Some(l.clone()),
            ts(at),
        )
        .unwrap()
        .unwrap()
    }

    fn limited(now: &str, retry: &str) -> Reading {
        let mut r = Reading::rate_limited("Claude is rate limited. Try again later.", ts(retry));
        r.fetched_at = None;
        let _ = now;
        r
    }

    /// 1.x test_claude_pacing: a good read is given back for 15 min, then read again.
    #[test]
    fn a_good_read_waits_the_interval() {
        let s = scratch("pace-ok");
        let d = dirs_in(&s);
        let t = start(&d, "2027-01-15T00:00:00Z", "a");
        assert!(t.paced().is_none());
        let r = t.settle(ok("2027-01-15T00:00:00Z", None), false, || None);
        drop(t);
        assert_eq!(r.fetched_at, Some(ts("2027-01-15T00:00:00Z")));
        let t = start(&d, "2027-01-15T00:14:59Z", "a");
        assert_eq!(
            t.paced().unwrap().fetched_at,
            Some(ts("2027-01-15T00:00:00Z"))
        );
        drop(t);
        assert!(start(&d, "2027-01-15T00:15:00Z", "a").paced().is_none());
        // Another sign-in ends the wait.
        assert!(start(&d, "2027-01-15T00:01:00Z", "b").paced().is_none());
    }

    #[test]
    fn a_window_reset_ends_the_wait() {
        let s = scratch("pace-reset");
        let d = dirs_in(&s);
        let t = start(&d, "2027-01-15T00:00:00Z", "a");
        t.settle(
            ok("2027-01-15T00:00:00Z", Some("2027-01-15T00:05:00Z")),
            false,
            || None,
        );
        drop(t);
        assert!(start(&d, "2027-01-15T00:04:00Z", "a").paced().is_some());
        assert!(start(&d, "2027-01-15T00:05:00Z", "a").paced().is_none());
    }

    /// Consecutive 429s back off 5 min doubling up to an hour; the provider's later
    /// retry time wins; another outcome keeps the strike count.
    #[test]
    fn rate_limits_back_off() {
        let s = scratch("pace-429");
        let d = dirs_in(&s);
        let mut now = ts("2027-01-15T00:00:00Z");
        let mut waits = Vec::new();
        for _ in 0..6 {
            let at = now.to_iso_z();
            let t = start(&d, &at, "a");
            assert!(t.paced().is_none(), "{at}");
            let r = t.settle(
                limited(&at, &add_micros(now, 120_000_000).unwrap().to_iso_z()),
                false,
                || None,
            );
            let until = r.retry_at.unwrap();
            waits.push(between(now, until) / 60_000_000);
            drop(t);
            // Paced until the wait ends.
            let mid = add_micros(until, -1).unwrap().to_iso_z();
            assert_eq!(start(&d, &mid, "a").paced().unwrap().retry_at, Some(until));
            now = until;
        }
        assert_eq!(waits, [5, 10, 20, 40, 60, 60]);
        // A server error keeps the count: the next limit is still consecutive.
        let at = now.to_iso_z();
        let t = start(&d, &at, "a");
        t.settle(
            Reading::errored("Claude could not be reached.", FailureKind::Transient),
            false,
            || None,
        );
        drop(t);
        let t = start(&d, &at, "a");
        let r = t.settle(limited(&at, &at), false, || None);
        assert_eq!(between(now, r.retry_at.unwrap()), 3600 * 1_000_000);
        drop(t);
        // A good read resets it.
        let later = add_micros(now, 3600 * 1_000_000).unwrap().to_iso_z();
        let t = start(&d, &later, "a");
        t.settle(ok(&later, None), false, || None);
        drop(t);
        let after = add_micros(now, 2 * 3600 * 1_000_000).unwrap().to_iso_z();
        let t = start(&d, &after, "a");
        let r = t.settle(limited(&after, &after), false, || None);
        assert_eq!(between(ts(&after), r.retry_at.unwrap()), 5 * 60 * 1_000_000);
    }

    /// 037d: with `every_outcome` a failed read (here a sign-in prompt) is given back as
    /// it was until the interval ends, as a good one is; another stamp ends the wait. A
    /// rate limit still backs off. Without the flag (Claude) a failure starts no wait.
    #[test]
    fn every_outcome_waits_the_interval_when_asked() {
        let rules = Rules {
            interval_us: 5 * 60 * 1_000_000,
            every_outcome: true,
            ..R
        };
        let s = scratch("pace-every");
        let d = dirs_in(&s);
        let begin = |at: &str, stamp: &str, rules: Rules| {
            let l = stamp.to_owned();
            turn(
                &d,
                Owner::current(),
                (ProviderId::Antigravity, &key()),
                rules,
                Duration::from_secs(1),
                move || Some(l.clone()),
                ts(at),
            )
            .unwrap()
            .unwrap()
        };
        let failed = Reading::unauthenticated("Not logged in. Sign in through Antigravity.");
        let t = begin("2027-01-15T00:00:00Z", "no-bus", rules);
        assert!(t.paced().is_none());
        let r = t.settle(failed.clone(), false, || None);
        assert_eq!(r, failed);
        drop(t);
        let t = begin("2027-01-15T00:04:59Z", "no-bus", rules);
        assert_eq!(t.paced(), Some(&failed));
        drop(t);
        assert!(
            begin("2027-01-15T00:05:00Z", "no-bus", rules)
                .paced()
                .is_none()
        );
        assert!(
            begin("2027-01-15T00:01:00Z", "bus", rules)
                .paced()
                .is_none()
        );
        // Without the flag a failure is read again at once.
        let plain = Rules {
            interval_us: 5 * 60 * 1_000_000,
            ..R
        };
        let t = begin("2027-01-15T01:00:00Z", "no-bus", plain);
        t.settle(failed, false, || None);
        drop(t);
        assert!(
            begin("2027-01-15T01:01:00Z", "no-bus", plain)
                .paced()
                .is_none()
        );
        assert!(
            begin("2027-01-15T01:01:00Z", "no-bus", rules)
                .paced()
                .is_none()
        );
    }

    /// The file holds no token, no path, no login text other than the stamp; a bad,
    /// foreign or implausible file never blocks a read; a link is refused.
    #[test]
    fn the_file_is_private_and_a_bad_one_never_blocks() {
        use std::os::unix::fs::PermissionsExt;
        let s = scratch("pace-file");
        let d = dirs_in(&s);
        let t = start(&d, "2027-01-15T00:00:00Z", "1:2:3");
        t.settle(ok("2027-01-15T00:00:00Z", None), false, || None);
        drop(t);
        let f = s
            .join("rt/hearthwire")
            .join(format!("claude-{}-pacing.json", key().as_str()));
        let text = std::fs::read_to_string(&f).unwrap();
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(!text.contains("/hw-test") && !text.contains('@'));
        for bad in [
            text.replacen("\"strikes\":0", "\"strikes\":65", 1),
            text.replacen("2027-01-15T00:15:00Z", "2027-01-15T09:00:00Z", 1),
            text.replacen("\"version\":1", "\"version\":2", 1),
            text.replacen("\"status\":\"ok\"", "\"status\":\"error\"", 1),
            "[]".to_owned(),
        ] {
            std::fs::write(&f, &bad).unwrap();
            assert!(
                start(&d, "2027-01-15T00:01:00Z", "1:2:3").paced().is_none(),
                "{bad}"
            );
        }
        // A link at the name: never read through, never written through.
        std::fs::remove_file(&f).unwrap();
        let outside = s.join("outside.json");
        std::fs::write(&outside, &text).unwrap();
        std::os::unix::fs::symlink(&outside, &f).unwrap();
        let t = start(&d, "2027-01-15T00:01:00Z", "1:2:3");
        assert!(t.paced().is_none());
        t.settle(ok("2027-01-15T00:01:00Z", None), false, || None);
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), text);
        // No runtime folder: no pacing.
        let none = hw_core::storage::XdgDirs::from_vars(
            [(
                std::ffi::OsString::from("HOME"),
                s.join("home").into_os_string(),
            )],
            Owner::current(),
        );
        assert!(
            turn(
                &none,
                Owner::current(),
                (ProviderId::Claude, &key()),
                R,
                Duration::from_secs(1),
                || None,
                ts("2027-01-15T00:00:00Z"),
            )
            .unwrap()
            .is_none()
        );
    }

    /// The 1.x edge cases: test_a_failed_read_that_is_not_a_limit_starts_no_wait,
    /// test_a_retry_after_longer_than_the_backoff_wins,
    /// test_a_long_retry_after_is_honored_for_at_most_an_hour,
    /// test_a_very_long_429_streak_keeps_the_hour_long_backoff and
    /// test_a_sign_in_finishing_during_a_read_is_not_taken_for_the_reading.
    #[test]
    fn the_1x_edge_cases() {
        let at = "2027-01-15T00:00:00Z";
        let now = ts(at);
        let mins = |r: &Reading| between(now, r.retry_at.unwrap()) / 60_000_000;
        // A failure that is not a limit: the next run reads at once.
        let s = scratch("pace-err");
        let d = dirs_in(&s);
        let t = start(&d, at, "a");
        t.settle(
            Reading::errored("Claude could not be reached.", FailureKind::Transient),
            false,
            || None,
        );
        drop(t);
        assert!(start(&d, at, "a").paced().is_none());
        // A retry time later than the first backoff wins; one beyond the hour is capped.
        for (retry, want) in [("2027-01-15T00:30:00Z", 30), ("2027-01-15T03:00:00Z", 60)] {
            let s = scratch("pace-retry");
            let d = dirs_in(&s);
            let t = start(&d, at, "a");
            assert_eq!(mins(&t.settle(limited(at, retry), false, || None)), want);
        }
        // A streak past the strike cap keeps the hour and a plausible file.
        let s = scratch("pace-streak");
        let d = dirs_in(&s);
        let mut t0 = now;
        for _ in 0..(MAX_STRIKES + 6) {
            let a = t0.to_iso_z();
            let t = start(&d, &a, "a");
            assert!(t.paced().is_none(), "{a}");
            let r = t.settle(limited(&a, &a), false, || None);
            t0 = r.retry_at.unwrap();
        }
        let a = t0.to_iso_z();
        let t = start(&d, &a, "a");
        assert!(t.paced().is_none(), "the file stayed plausible");
        let r = t.settle(limited(&a, &a), false, || None);
        assert_eq!(between(t0, r.retry_at.unwrap()), 3600 * 1_000_000);
        drop(t);
        // A sign-in that finishes during the read is not taken for that reading: the
        // stamp from the turn's start is stored, so the new sign-in reads at once.
        let s = scratch("pace-login");
        let d = dirs_in(&s);
        let t = start(&d, at, "a");
        t.settle(ok(at, None), false, || Some("b".to_owned()));
        drop(t);
        assert!(start(&d, "2027-01-15T00:01:00Z", "b").paced().is_none());
        // With a rotation of our own the file is stamped again (1.x `settle`).
        let s = scratch("pace-rotated");
        let d = dirs_in(&s);
        let t = start(&d, at, "a");
        t.settle(ok(at, None), true, || Some("b".to_owned()));
        drop(t);
        assert!(start(&d, "2027-01-15T00:01:00Z", "b").paced().is_some());
    }

    /// The read lock: a second run waits, then gets `Busy`.
    #[test]
    fn a_held_turn_makes_the_next_one_wait() {
        let s = scratch("pace-lock");
        let d = dirs_in(&s);
        let _t = start(&d, "2027-01-15T00:00:00Z", "a");
        let r = turn(
            &d,
            Owner::current(),
            (ProviderId::Claude, &key()),
            R,
            Duration::from_millis(150),
            || None,
            ts("2027-01-15T00:00:00Z"),
        );
        assert_eq!(r.err(), Some(TurnError::Busy));
    }
}
