//! Omarchy's account registry (plan M, §7 Omarchy notes; checked against Omarchy's
//! installed scripts in a lab VM, vm-agy.md Part B), read-only:
//! `$XDG_STATE_HOME/omarchy/agents/accounts/<claude|codex|grok>.json` (else
//! `~/.local/state/...`; Omarchy keeps no agy accounts), `{"accounts": [{"id", "label",
//! "email", "plan", "home", "primary", ...}]}`.
//! - `home` is the tool's own folder (what Omarchy passes as `CLAUDE_CONFIG_DIR`,
//!   `CODEX_HOME`, `GROK_HOME`); an empty `home` is the primary account, `~/.claude`,
//!   `~/.codex` or `~/.grok` (Omarchy's `account_home`).
//! - A Claude account also has a `login`: the folder that holds its sign-in now. Logins
//!   move on a switch (`~/.claude` for the seated account, `accounts/claude/.primary` for
//!   an unseated primary, else its own `home`), so its token is read there, not at `home`.
//! - Each registry is read under Omarchy's registry lock next to it,
//!   `accounts/.<claude|codex|grok>.lock` (vm-agy Part B 5), taken as a shared `flock`
//!   (`hw_core::lock::SharedFlock`; 037 decisions 22, 23). Omarchy's Claude collector
//!   takes `.claude.lock` shared the same way (vm-agy.md:134); for Codex and Grok vm-agy
//!   records only that the file is the registry's flock (vm-agy.md:137), not whether
//!   Omarchy's own readers take it. A shared take waits only for a process that holds
//!   the lock exclusively; which Omarchy steps do (an account switch, a registry save) is
//!   not recorded in vm-agy (build-fix2-d open question). The take waits up to
//!   `REGISTRY_LOCK_WAIT`.
//!   - Taken (or no lock file at all: nobody to wait for, read without one): the
//!     `Listing` holds it. For Claude the caller keeps it through the run's local
//!     sign-in reads and drops it before any request (`run::accounts_for_run`).
//!   - Busy past the wait, or unsafe (a lock that is no regular file of the session
//!     user): `Listing::busy`. The registry is then read without the lock for its list
//!     only (homes and labels); none of its accounts is read or fetched that run: each
//!     shows its last good reading, stale (`run`; one without a cached reading is left
//!     out). What a switch moves is only ever read under the lock.
//! - 037 decision 24 (as Omarchy's `registered_accounts`): a registry with fewer than 2
//!   usable accounts is ignored, so a single account shows as the default ("Default").
//!
//! - Read through `hw_core::foreign::read` (a regular file of the session user, a link
//!   followed as 1.x reads other tools' files, 1 MiB cap), strict JSON. Never written.
//! - Only `home`, `label` and (Claude) `login` are taken: never a token, never `email`,
//!   `plan` or anything else. "Tokens never enter it" (Omarchy), and none is read here.
//! - Untrusted values skip the field, not the record: a label that is no valid label (an
//!   `@`, a control character, too long) is dropped (the neutral label is used instead);
//!   an entry whose `home` is neither empty nor absolute is skipped. At most
//!   `MAX_ACCOUNTS` entries.

use std::path::{Path, PathBuf};

use hw_contract::catalog::ProviderId;
use hw_contract::model::Label;
use hw_core::discovery::{EnvValues, expand_home};
use hw_core::foreign;
use hw_core::json::Limits;
use hw_core::storage::Owner;
use serde_json::Value;

/// The most accounts read from one registry file.
pub const MAX_ACCOUNTS: usize = 16;

/// One registry account: where it lives, its label, and (Claude) where its sign-in is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub home: PathBuf,
    pub label: Option<Label>,
    /// Claude only: the folder that holds the account's sign-in now.
    pub login: Option<PathBuf>,
    /// An empty `home`: Omarchy's primary account, `~/.<provider>`.
    pub primary: bool,
}

/// Omarchy's registry lock of Claude's registry, next to it (vm-agy Part B 5).
pub const REGISTRY_LOCK: &str = ".claude.lock";
/// How long a registry read waits for an account switch.
pub const REGISTRY_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// Fewer registry accounts than this: no registry (037 decision 24).
pub const MIN_ACCOUNTS: usize = 2;

/// Omarchy's registry lock of `provider`'s registry, `.<provider>.lock` next to it
/// (vm-agy Part B 5); `None` where Omarchy keeps no registry.
pub fn lock_name(provider: ProviderId) -> Option<&'static str> {
    match provider {
        ProviderId::Claude => Some(REGISTRY_LOCK),
        ProviderId::Codex => Some(".codex.lock"),
        ProviderId::Grok => Some(".grok.lock"),
        _ => None,
    }
}

/// One registry read (module docs): its accounts and, while it lives, Omarchy's shared
/// registry lock when it was taken. Dropping it releases the lock.
#[derive(Debug, Default)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// The lock was busy past the wait, or unsafe: `entries` were read without it, for
    /// the list only; none of them may be read or fetched this run.
    pub busy: bool,
    guard: Option<hw_core::lock::SharedFlock>,
}

impl Listing {
    /// Whether Omarchy's registry lock is held by this listing (tests).
    pub fn holds_lock(&self) -> bool {
        self.guard.is_some()
    }
}

/// The registry's file name of `provider`; `None` for a provider Omarchy keeps no
/// accounts for (all but Claude, Codex and Grok; vm-agy Part B 1: no agy registry).
pub fn file_name(provider: ProviderId) -> Option<&'static str> {
    match provider {
        ProviderId::Claude => Some("claude.json"),
        ProviderId::Codex => Some("codex.json"),
        ProviderId::Grok => Some("grok.json"),
        _ => None,
    }
}

/// The primary account's folder, `~/.<provider>` (Omarchy's `account_home`).
fn primary_folder(provider: ProviderId, home: Option<&Path>) -> Option<PathBuf> {
    let name = match provider {
        ProviderId::Claude => ".claude",
        ProviderId::Codex => ".codex",
        ProviderId::Grok => ".grok",
        _ => return None,
    };
    home.map(|h| h.join(name))
}

/// The registry file of `provider` below the state folder (`XDG_STATE_HOME` when
/// absolute, else `~/.local/state`).
pub fn path(provider: ProviderId, env: &dyn EnvValues, home: Option<&Path>) -> Option<PathBuf> {
    let name = file_name(provider)?;
    let state = env
        .value("XDG_STATE_HOME")
        .and_then(|v| expand_home(&v, home))
        .or_else(|| home.map(|h| h.join(".local/state")))?;
    Some(state.join("omarchy/agents/accounts").join(name))
}

fn absolute(v: Option<&Value>, home: Option<&Path>) -> Option<PathBuf> {
    let text = v?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    expand_home(text, home)
}

/// The accounts of the registry file at `path` (module docs); empty when there is none
/// or it cannot be read.
pub fn entries_at(
    path: &Path,
    owner: Owner,
    home: Option<&Path>,
    provider: ProviderId,
) -> Vec<Entry> {
    let claude = provider == ProviderId::Claude;
    let Ok(Some(raw)) = foreign::read(path, owner) else {
        return Vec::new();
    };
    let Ok(doc) = hw_core::json::parse_object(raw.expose(), Limits::DEFAULT) else {
        return Vec::new();
    };
    let Some(list) = doc.get("accounts").and_then(Value::as_array) else {
        return Vec::new();
    };
    let entries: Vec<Entry> = list
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|a| {
            // An empty `home` is the primary (vm-agy Part B 2); a missing one is no entry.
            let primary = a
                .get("home")
                .and_then(Value::as_str)
                .is_some_and(|h| h.trim().is_empty());
            let folder = if primary {
                primary_folder(provider, home)?
            } else {
                absolute(a.get("home"), home)?
            };
            Some(Entry {
                primary,
                home: folder,
                label: a
                    .get("label")
                    .and_then(Value::as_str)
                    .and_then(|l| Label::new(l.trim()).ok()),
                login: if claude {
                    absolute(a.get("login"), home)
                } else {
                    None
                },
            })
        })
        .take(MAX_ACCOUNTS)
        .collect();
    // 037 decision 24: one account is no registry (Omarchy's `registered_accounts`).
    if entries.len() < MIN_ACCOUNTS {
        return Vec::new();
    }
    entries
}

/// `entries_at` under Omarchy's shared registry lock (module docs). The lock is held by
/// the returned `Listing` until it is dropped.
pub fn listing_at(
    path: &Path,
    owner: Owner,
    home: Option<&Path>,
    provider: ProviderId,
    wait: std::time::Duration,
) -> Listing {
    let Some(lock) = lock_name(provider).and_then(|n| path.parent().map(|d| d.join(n))) else {
        return Listing::default();
    };
    match hw_core::lock::SharedFlock::acquire_foreign(&lock, owner, wait) {
        Ok(guard) => Listing {
            entries: entries_at(path, owner, home, provider),
            busy: false,
            guard,
        },
        // Busy or unsafe: the list only, without the lock; nothing of it is read.
        Err(_) => Listing {
            entries: entries_at(path, owner, home, provider),
            busy: true,
            guard: None,
        },
    }
}

/// The registry of `provider` (module docs), under its lock while the `Listing` lives.
pub fn listing(
    provider: ProviderId,
    env: &dyn EnvValues,
    home: Option<&Path>,
    owner: Owner,
    wait: std::time::Duration,
) -> Listing {
    path(provider, env, home).map_or_else(Listing::default, |p| {
        listing_at(&p, owner, home, provider, wait)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::scratch;
    use std::collections::BTreeMap;

    struct Env(BTreeMap<&'static str, String>);
    impl EnvValues for Env {
        fn value(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
        fn search_path(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn the_registry_path() {
        let h = Path::new("/hw/user");
        let none = Env(BTreeMap::new());
        assert_eq!(
            path(ProviderId::Claude, &none, Some(h)).unwrap(),
            h.join(".local/state/omarchy/agents/accounts/claude.json")
        );
        let env = Env(BTreeMap::from([("XDG_STATE_HOME", "/hw/state".to_owned())]));
        assert_eq!(
            path(ProviderId::Codex, &env, Some(h)).unwrap(),
            Path::new("/hw/state/omarchy/agents/accounts/codex.json")
        );
        let rel = Env(BTreeMap::from([("XDG_STATE_HOME", "state".to_owned())]));
        assert_eq!(
            path(ProviderId::Grok, &rel, Some(h)).unwrap(),
            h.join(".local/state/omarchy/agents/accounts/grok.json")
        );
        // 037d (vm-agy Part B 1): Omarchy keeps no agy accounts.
        for p in [
            ProviderId::Cursor,
            ProviderId::Copilot,
            ProviderId::Devin,
            ProviderId::Antigravity,
        ] {
            assert_eq!(path(p, &none, Some(h)), None);
        }
        assert_eq!(path(ProviderId::Claude, &none, None), None);
    }

    /// Only `home`, `label` and Claude's `login` are taken; an email in a label is
    /// dropped; a bad entry is skipped and the others are kept; another user's file, a
    /// broken file or a missing one gives nothing.
    #[test]
    fn only_homes_labels_and_logins_are_read() {
        let s = scratch("registry");
        let f = s.join("claude.json");
        let doc = serde_json::json!({
            "active": "work",
            "accounts": [
                {"id": "work", "label": "Work", "email": "me@example", "plan": "max",
                 "home": "/hw/accounts/claude/work", "login": "/hw/user/.claude",
                 "primary": false, "accessToken": "fixture-tok-never-read"},
                {"id": "x", "label": "me@example", "home": "~/acct/x"},
                {"id": "no-home", "label": "Lost"},
                {"id": "main", "label": "Main", "home": "", "login": "/hw/st/claude/.primary"},
                {"id": "blank", "label": "Blank", "home": "  ", "login": ""},
                {"id": "rel", "label": "Rel", "home": "relative/dir"},
                "not an object",
                {"id": "ctl", "label": "a\u{7}b", "home": "/hw/accounts/claude/ctl", "login": 5},
            ]
        });
        std::fs::write(&f, doc.to_string()).unwrap();
        let home = Path::new("/hw/user");
        let me = Owner::current();
        let got = entries_at(&f, me, Some(home), ProviderId::Claude);
        assert_eq!(
            got,
            vec![
                Entry {
                    home: "/hw/accounts/claude/work".into(),
                    label: Some(Label::new("Work").unwrap()),
                    login: Some("/hw/user/.claude".into()),
                    primary: false,
                },
                Entry {
                    home: "/hw/user/acct/x".into(),
                    label: None,
                    login: None,
                    primary: false,
                },
                // 037d (vm-agy Part B 2): an empty `home` is the primary, `~/.<provider>`.
                Entry {
                    home: "/hw/user/.claude".into(),
                    label: Some(Label::new("Main").unwrap()),
                    login: Some("/hw/st/claude/.primary".into()),
                    primary: true,
                },
                Entry {
                    home: "/hw/user/.claude".into(),
                    label: Some(Label::new("Blank").unwrap()),
                    login: None,
                    primary: true,
                },
                Entry {
                    home: "/hw/accounts/claude/ctl".into(),
                    label: None,
                    login: None,
                    primary: false,
                },
            ]
        );
        // Not Claude: no login is taken.
        assert!(
            entries_at(&f, me, Some(home), ProviderId::Codex)
                .iter()
                .all(|e| e.login.is_none())
        );
        // Codex's primary is `~/.codex`; without a HOME there is no primary.
        assert_eq!(
            entries_at(&f, me, Some(home), ProviderId::Codex)[2].home,
            Path::new("/hw/user/.codex")
        );
        assert!(
            entries_at(&f, me, None, ProviderId::Claude)
                .iter()
                .all(|e| !e.primary)
        );
        assert!(
            entries_at(
                &f,
                Owner(me.0.wrapping_add(1)),
                Some(home),
                ProviderId::Claude
            )
            .is_empty()
        );
        std::fs::write(&f, b"{\"accounts\": [").unwrap();
        assert!(entries_at(&f, me, Some(home), ProviderId::Claude).is_empty());
        std::fs::write(&f, b"{\"accounts\": {}}").unwrap();
        assert!(entries_at(&f, me, Some(home), ProviderId::Claude).is_empty());
        assert!(entries_at(&s.join("missing.json"), me, Some(home), ProviderId::Claude).is_empty());
        // At most MAX_ACCOUNTS.
        let many: Vec<_> = (0..40)
            .map(|i| serde_json::json!({"home": format!("/hw/a/{i}")}))
            .collect();
        std::fs::write(&f, serde_json::json!({"accounts": many}).to_string()).unwrap();
        assert_eq!(
            entries_at(&f, me, Some(home), ProviderId::Codex).len(),
            MAX_ACCOUNTS
        );
    }

    /// 037 decision 24 (Omarchy's `registered_accounts`): fewer than 2 usable accounts is
    /// no registry; a skipped entry does not count.
    #[test]
    fn a_registry_of_one_account_is_none() {
        let s = scratch("registry-one");
        let f = s.join("codex.json");
        let me = Owner::current();
        let count = |doc: serde_json::Value| {
            std::fs::write(&f, doc.to_string()).unwrap();
            entries_at(&f, me, Some(Path::new("/hw/user")), ProviderId::Codex).len()
        };
        assert_eq!(count(serde_json::json!({"accounts": [{"home": ""}]})), 0);
        assert_eq!(
            count(serde_json::json!({"accounts": [{"home": ""}, {"home": "rel"}, "x"]})),
            0
        );
        assert_eq!(count(serde_json::json!({"accounts": []})), 0);
        assert_eq!(
            count(serde_json::json!({"accounts": [{"home": ""}, {"home": "/hw/a"}]})),
            2
        );
        assert_eq!(MIN_ACCOUNTS, 2);
    }

    /// 037d, decisions 22 and 23 (vm-agy Part B 5): each registry is read under Omarchy's
    /// registry lock next to it (`.claude.lock`, `.codex.lock`, `.grok.lock`), taken
    /// shared. Another reader shares it; the `Listing` holds it until it is dropped (a
    /// writer cannot take it meanwhile). While a writer (an account switch) holds it, or
    /// when it is no regular file of ours, the read waits and the listing is `busy`: the
    /// list is still read (without the lock) and nothing else is held. No lock file at all
    /// is read without one, and none is made. One provider's lock never holds up another.
    #[test]
    fn each_registry_is_read_under_omarchy_s_shared_lock() {
        use hw_core::lock::{FileLock, SharedFlock};
        use hw_core::storage::{Access, PrivateDir};
        let s = scratch("registry-lock").join("accounts");
        let me = Owner::current();
        let dir = PrivateDir::open(&s, &[], Access::Write, me)
            .unwrap()
            .unwrap();
        let short = std::time::Duration::from_millis(200);
        let two = br#"{"accounts":[{"home":"/hw/a"},{"home":"/hw/b"}]}"#;
        for (p, file, lock_file) in [
            (ProviderId::Claude, "claude.json", ".claude.lock"),
            (ProviderId::Codex, "codex.json", ".codex.lock"),
            (ProviderId::Grok, "grok.json", ".grok.lock"),
        ] {
            assert_eq!(lock_name(p), Some(lock_file));
            let f = s.join(file);
            std::fs::write(&f, two).unwrap();
            let lock = s.join(lock_file);
            let take = || listing_at(&f, me, None, p, short);
            let summary = |l: &Listing| (l.entries.len(), l.busy, l.holds_lock());
            // No lock file: read, and none is made.
            assert_eq!(summary(&take()), (2, false, false), "{p:?}");
            assert!(!lock.exists(), "{p:?}: the lock file was made");
            // A writer (an account switch) holds it: busy after the wait, the list only.
            let writer = FileLock::acquire_in(&dir, lock_file, short).unwrap();
            let t0 = std::time::Instant::now();
            assert_eq!(summary(&take()), (2, true, false), "{p:?}");
            assert!(t0.elapsed() >= short);
            // Another provider's registry is never held up by it.
            let other = if p == ProviderId::Claude {
                ProviderId::Grok
            } else {
                ProviderId::Claude
            };
            let of = s.join(file_name(other).unwrap());
            std::fs::write(&of, two).unwrap();
            let t0 = std::time::Instant::now();
            let l = listing_at(&of, me, None, other, short);
            assert!(!l.busy && t0.elapsed() < short, "{p:?} held up {other:?}");
            drop(l);
            drop(writer);
            // Another reader holds it shared: read at once, and held by the listing.
            let reader = SharedFlock::acquire_foreign(&lock, me, short)
                .unwrap()
                .unwrap();
            let t0 = std::time::Instant::now();
            let held = take();
            assert_eq!(summary(&held), (2, false, true), "{p:?}");
            assert!(t0.elapsed() < short);
            drop(reader);
            // While the listing lives, a writer cannot take the lock; after, it can.
            assert!(
                FileLock::acquire_in(&dir, lock_file, std::time::Duration::ZERO).is_err(),
                "{p:?}: the listing does not hold the lock"
            );
            drop(held);
            drop(FileLock::acquire_in(&dir, lock_file, std::time::Duration::ZERO).unwrap());
            // A lock that is a link or a folder: busy (unsafe), the list only.
            std::fs::remove_file(&lock).unwrap();
            std::fs::write(s.join("elsewhere"), b"").unwrap();
            std::os::unix::fs::symlink(s.join("elsewhere"), &lock).unwrap();
            assert_eq!(summary(&take()), (2, true, false), "{p:?} link");
            std::fs::remove_file(&lock).unwrap();
            std::fs::create_dir(&lock).unwrap();
            assert_eq!(summary(&take()), (2, true, false), "{p:?} folder");
            std::fs::remove_dir(&lock).unwrap();
        }
        assert_eq!(REGISTRY_LOCK, ".claude.lock");
        for p in [ProviderId::Cursor, ProviderId::Antigravity] {
            assert_eq!(lock_name(p), None);
        }
    }

    /// The registry is never written: its bytes and times are unchanged after a read.
    #[test]
    fn the_registry_is_never_written() {
        use std::os::unix::fs::MetadataExt;
        let s = scratch("registry-ro");
        let f = s.join("codex.json");
        let doc = br#"{"accounts":[{"home":"/hw/a"},{"home":"/hw/b"}]}"#;
        std::fs::write(&f, doc).unwrap();
        let before = std::fs::metadata(&f).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(
            entries_at(&f, Owner::current(), None, ProviderId::Codex).len(),
            2
        );
        let after = std::fs::metadata(&f).unwrap();
        assert_eq!(
            (before.mtime_nsec(), before.ctime_nsec(), before.mode()),
            (after.mtime_nsec(), after.ctime_nsec(), after.mode())
        );
        assert_eq!(std::fs::read(&f).unwrap(), doc);
    }
}
