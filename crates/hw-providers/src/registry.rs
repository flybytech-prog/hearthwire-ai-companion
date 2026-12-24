//! Omarchy's account registry (plan M, §7 Omarchy notes), read-only:
//! `$XDG_STATE_HOME/omarchy/agents/accounts/<claude|codex|grok|agy>.json` (else
//! `~/.local/state/...`), `{"accounts": [{"id", "label", "email", "plan", "home",
//! "primary", ...}]}`; a Claude account also has a `login` (the folder that holds its
//! sign-in now: logins move on a switch, so its token is read there, not at `home`).
//!
//! - Read through `hw_core::foreign::read` (a regular file of the session user, a link
//!   followed as 1.x reads other tools' files, 1 MiB cap), strict JSON. Never written.
//! - Only `home`, `label` and (Claude) `login` are taken: never a token, never `email`,
//!   `plan` or anything else. "Tokens never enter it" (Omarchy), and none is read here.
//! - Untrusted values skip the field, not the record: a label that is no valid label (an
//!   `@`, a control character, too long) is dropped (the neutral label is used instead);
//!   an entry without an absolute `home` is skipped. At most `MAX_ACCOUNTS` entries.
//!
//! PROVISIONAL (037c review M4): the meaning of `home` and `login` (above all `agy.json`'s
//! `home`, taken as agy's own folder) comes from our Omarchy notes; a read-only look at
//! Omarchy's installed scripts in a lab VM confirms it (`run.rs` module docs).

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
}

/// The registry's file name of `provider` (Antigravity is Omarchy's `agy`); `None` for a
/// provider Omarchy keeps no accounts for.
pub fn file_name(provider: ProviderId) -> Option<&'static str> {
    match provider {
        ProviderId::Claude => Some("claude.json"),
        ProviderId::Codex => Some("codex.json"),
        ProviderId::Grok => Some("grok.json"),
        ProviderId::Antigravity => Some("agy.json"),
        _ => None,
    }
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
pub fn entries_at(path: &Path, owner: Owner, home: Option<&Path>, claude: bool) -> Vec<Entry> {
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
            Some(Entry {
                home: absolute(a.get("home"), home)?,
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

/// The registry accounts of `provider` (module docs).
pub fn entries(provider: ProviderId, env: &dyn EnvValues, home: Option<&Path>) -> Vec<Entry> {
    path(provider, env, home).map_or_else(Vec::new, |p| {
        entries_at(&p, Owner::current(), home, provider == ProviderId::Claude)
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
            path(ProviderId::Antigravity, &none, Some(h)).unwrap(),
            h.join(".local/state/omarchy/agents/accounts/agy.json")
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
        for p in [ProviderId::Cursor, ProviderId::Copilot, ProviderId::Devin] {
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
                {"id": "rel", "label": "Rel", "home": "relative/dir"},
                "not an object",
                {"id": "ctl", "label": "a\u{7}b", "home": "/hw/accounts/claude/ctl", "login": 5},
            ]
        });
        std::fs::write(&f, doc.to_string()).unwrap();
        let home = Path::new("/hw/user");
        let me = Owner::current();
        let got = entries_at(&f, me, Some(home), true);
        assert_eq!(
            got,
            vec![
                Entry {
                    home: "/hw/accounts/claude/work".into(),
                    label: Some(Label::new("Work").unwrap()),
                    login: Some("/hw/user/.claude".into()),
                },
                Entry {
                    home: "/hw/user/acct/x".into(),
                    label: None,
                    login: None,
                },
                Entry {
                    home: "/hw/accounts/claude/ctl".into(),
                    label: None,
                    login: None,
                },
            ]
        );
        // Not Claude: no login is taken.
        assert!(
            entries_at(&f, me, Some(home), false)
                .iter()
                .all(|e| e.login.is_none())
        );
        assert!(entries_at(&f, Owner(me.0.wrapping_add(1)), Some(home), true).is_empty());
        std::fs::write(&f, b"{\"accounts\": [").unwrap();
        assert!(entries_at(&f, me, Some(home), true).is_empty());
        std::fs::write(&f, b"{\"accounts\": {}}").unwrap();
        assert!(entries_at(&f, me, Some(home), true).is_empty());
        assert!(entries_at(&s.join("missing.json"), me, Some(home), true).is_empty());
        // At most MAX_ACCOUNTS.
        let many: Vec<_> = (0..40)
            .map(|i| serde_json::json!({"home": format!("/hw/a/{i}")}))
            .collect();
        std::fs::write(&f, serde_json::json!({"accounts": many}).to_string()).unwrap();
        assert_eq!(entries_at(&f, me, Some(home), false).len(), MAX_ACCOUNTS);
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
        assert_eq!(entries_at(&f, Owner::current(), None, false).len(), 1);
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
