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
//! - Claude's registry is read under Omarchy's registry lock `accounts/.claude.lock`, a
//!   shared `flock` as Omarchy's own usage collector takes it (`hw_core::lock::
//!   SharedFlock`; a switch takes it exclusively): waited for up to `REGISTRY_LOCK_WAIT`,
//!   then no registry this run; a lock file that is no regular file of the session user is
//!   no registry either; no lock file at all is read without one. The lock covers the
//!   registry read, not the later sign-in read: a switch in between can still hand the
//!   card the other account's numbers until the next run. Codex and Grok have no such
//!   lock in Omarchy (their registry lock is not taken by readers).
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
    list.iter()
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
        .collect()
}

/// `entries_at`, under Omarchy's registry lock for Claude (module docs).
pub fn locked_entries_at(
    path: &Path,
    owner: Owner,
    home: Option<&Path>,
    provider: ProviderId,
    wait: std::time::Duration,
) -> Vec<Entry> {
    if provider != ProviderId::Claude {
        return entries_at(path, owner, home, provider);
    }
    let Some(lock) = path.parent().map(|d| d.join(REGISTRY_LOCK)) else {
        return Vec::new();
    };
    // Held until the entries are read; busy or unsafe: no registry this run.
    let Ok(_guard) = hw_core::lock::SharedFlock::acquire_foreign(&lock, owner, wait) else {
        return Vec::new();
    };
    entries_at(path, owner, home, provider)
}

/// The registry accounts of `provider` (module docs).
pub fn entries(provider: ProviderId, env: &dyn EnvValues, home: Option<&Path>) -> Vec<Entry> {
    path(provider, env, home).map_or_else(Vec::new, |p| {
        locked_entries_at(&p, Owner::current(), home, provider, REGISTRY_LOCK_WAIT)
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

    /// 037d (vm-agy Part B 5): Claude's registry is read under Omarchy's registry lock
    /// `accounts/.claude.lock`, taken shared as Omarchy's own usage collector does: other
    /// readers share it; while a writer (an account switch) holds it exclusively the read
    /// waits, and past the wait there is no registry this run; a lock file that is not a
    /// regular file of ours means no registry; no lock file at all means nobody to wait
    /// for. Codex and Grok have no such lock in Omarchy: never waited for.
    #[test]
    fn claude_s_registry_is_read_under_omarchy_s_shared_lock() {
        use hw_core::lock::{FileLock, SharedFlock};
        use hw_core::storage::{Access, PrivateDir};
        let s = scratch("registry-lock").join("accounts");
        let me = Owner::current();
        let dir = PrivateDir::open(&s, &[], Access::Write, me)
            .unwrap()
            .unwrap();
        let f = s.join("claude.json");
        std::fs::write(&f, br#"{"accounts":[{"home":"/hw/a"}]}"#).unwrap();
        let lock = s.join(".claude.lock");
        let short = std::time::Duration::from_millis(200);
        let read = |p: ProviderId| locked_entries_at(&f, me, None, p, short).len();
        // No lock file: read, and none is made.
        assert_eq!(read(ProviderId::Claude), 1);
        assert!(!lock.exists(), "the lock file was made");
        // A writer (an account switch) holds it: no registry this run, after the wait.
        let writer = FileLock::acquire_in(&dir, REGISTRY_LOCK, short).unwrap();
        let t0 = std::time::Instant::now();
        assert_eq!(read(ProviderId::Claude), 0);
        assert!(t0.elapsed() >= short);
        // Codex and Grok are never held up by it.
        std::fs::copy(&f, s.join("codex.json")).unwrap();
        let t0 = std::time::Instant::now();
        assert_eq!(
            locked_entries_at(&s.join("codex.json"), me, None, ProviderId::Codex, short).len(),
            1
        );
        assert!(t0.elapsed() < short);
        drop(writer);
        // Another reader holds it shared: read at once.
        let reader = SharedFlock::acquire_foreign(&lock, me, short)
            .unwrap()
            .unwrap();
        let t0 = std::time::Instant::now();
        assert_eq!(read(ProviderId::Claude), 1);
        assert!(t0.elapsed() < short);
        drop(reader);
        assert_eq!(read(ProviderId::Claude), 1);
        // A lock that is a link or a folder: no registry.
        std::fs::remove_file(&lock).unwrap();
        std::fs::write(s.join("elsewhere"), b"").unwrap();
        std::os::unix::fs::symlink(s.join("elsewhere"), &lock).unwrap();
        assert_eq!(read(ProviderId::Claude), 0);
        std::fs::remove_file(&lock).unwrap();
        std::fs::create_dir(&lock).unwrap();
        assert_eq!(read(ProviderId::Claude), 0);
        assert_eq!(REGISTRY_LOCK, ".claude.lock");
    }

    /// The registry is never written: its bytes and times are unchanged after a read.
    #[test]
    fn the_registry_is_never_written() {
        use std::os::unix::fs::MetadataExt;
        let s = scratch("registry-ro");
        let f = s.join("codex.json");
        std::fs::write(&f, br#"{"accounts":[{"home":"/hw/a"}]}"#).unwrap();
        let before = std::fs::metadata(&f).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(
            entries_at(&f, Owner::current(), None, ProviderId::Codex).len(),
            1
        );
        let after = std::fs::metadata(&f).unwrap();
        assert_eq!(
            (before.mtime_nsec(), before.ctime_nsec(), before.mode()),
            (after.mtime_nsec(), after.ctime_nsec(), after.mode())
        );
        assert_eq!(
            std::fs::read(&f).unwrap(),
            br#"{"accounts":[{"home":"/hw/a"}]}"#
        );
    }
}
