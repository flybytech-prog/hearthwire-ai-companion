//! The error and status vocabulary (plan §2.1, §2.4, §2.5).
//!
//! Every message a snapshot can carry is a fixed sentence from this file: no server text,
//! path, token or account name can reach `message` / `error_message`. The 1.x sentences
//! (src/hearthwire/providers/*.py, core/snapshot.py) are kept word for word so the v2
//! output stays byte-exact; the two templates carry only an HTTP status number. New in
//! 2.0: `PAUSED`, the one message of a `paused` provider (037 decision 6); `INSTALL_AGY`
//! and five "<Name> returned unreadable usage data." sentences (037 decision 11);
//! `AGY_KEYRING_HINT`, which names the `AGY_BUS_SETTING` opt-in (037 decisions 16, 19);
//! `OMARCHY_SWITCHING` and `AGY_BUS_REFUSED` (038 decision 2).

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A provider's state (v3 `status`, plan §2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    /// Read-only default: the sign-in lapsed and Hearthwire does not refresh it (Q4).
    Paused,
    Unauthenticated,
    RateLimited,
    Error,
    NotInstalled,
}

/// Why a check failed (v3 `failure_kind`, plan §2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    Authentication,
    Storage,
    Transient,
    RateLimited,
    InvalidResponse,
    /// New in v3: the tool does not share its usage with us.
    NotShared,
}

/// v2 `status` (core/model.py `ProviderStatus`; `stale` was never printed by 1.x).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusV2 {
    Ok,
    Unauthenticated,
    Error,
    RateLimited,
    Stale,
}

/// v2 `failure_kind` (core/model.py `FailureKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKindV2 {
    Authentication,
    Transient,
    RateLimited,
    InvalidResponse,
    Storage,
}

/// The message of every `paused` provider (2.0 only: 1.x had no `paused`). One sentence
/// for all providers; the frontends show the provider next to it.
pub const PAUSED: &str = "Limits paused. Run the CLI once to renew the sign-in.";

/// Antigravity without its official CLI (`agy`, plan Q5): 2.0 reads Antigravity only
/// through `agy`, so without it there is nothing to read (037 decision 11).
pub const INSTALL_AGY: &str = "Install Antigravity's CLI.";

/// The name of the per-provider opt-in that gives `agy` the user's session bus (037
/// decision 19; `--session-bus=antigravity`). The frontends show it with this name.
pub const AGY_BUS_SETTING: &str = "Let Antigravity use the session bus";

/// Antigravity's "Not logged in" when `agy` ran without the session bus (the default):
/// a sign-in kept in the desktop keyring cannot be read then, so the sentence names the
/// opt-in setting (037 decisions 16 and 19).
pub const AGY_KEYRING_HINT: &str = "Not logged in. Sign in through Antigravity. A sign-in kept \
     in the desktop keyring needs the setting \"Let Antigravity use the session bus\".";

/// Antigravity's sign-in prompt when the opt-in is on but the helper's session bus address
/// was refused or missing, so `agy` ran without the bus (038 decision 2).
pub const AGY_BUS_REFUSED: &str = "Antigravity could not use the session bus.";

/// Omarchy's account registry lock was busy (a switch) or unsafe, so nothing of its
/// accounts was read: Claude, Codex and Grok show the last good reading (038 decision 2).
pub const OMARCHY_SWITCHING: &str = "Omarchy is switching accounts. The last numbers are shown.";

/// The 1.x fixed sentences, word for word (and the per-provider forms of
/// core/snapshot.py's two f-strings, expanded for the seven display names), plus
/// `PAUSED`, and the 037c sentences (037 decision 11): `INSTALL_AGY` and the "returned
/// unreadable usage data" sentence of Copilot, Cursor, Devin, Grok and Antigravity; and
/// 038's `OMARCHY_SWITCHING` and `AGY_BUS_REFUSED`.
pub const SENTENCES: &[&str] = &[
    // 2.0: the read-only default and a skipped refresh (037 decisions 5 and 6).
    PAUSED,
    // 2.0: Omarchy's registry lock is busy or unsafe (Claude, Codex, Grok; 038 decision 2).
    OMARCHY_SWITCHING,
    // claude.py
    "Claude could not be reached.",
    "Claude is rate limited. Try again later.",
    "Claude returned an invalid refreshed token.",
    "Claude returned unreadable usage data.",
    "Not logged in. Run `claude` to authenticate.",
    "Re-login for live usage. Run `claude` and sign in again.",
    "Session expired. Run `claude` to log in again.",
    "Token expired. Run `claude` to log in again.",
    "Claude Code credentials could not be updated.",
    "Claude Code is being read by another process. Try again shortly.",
    "Claude Code is being refreshed by another process. Try again shortly.",
    "Your Claude organization doesn't allow OAuth sign-ins, so its usage can't be read. Signing in again won't change this.",
    // codex.py
    "Codex could not be reached.",
    "Codex is rate limited. Try again later.",
    "Codex returned unreadable usage data.",
    "Not logged in. Run `codex` to authenticate.",
    "Token expired. Run `codex` to log in again.",
    "Usage not available for API key.",
    "Session expired. Run `codex` to log in again.",
    "Token conflict. Run `codex` to log in again.",
    "Token revoked. Run `codex` to log in again.",
    "Codex credentials could not be updated.",
    "Codex is being refreshed by another process. Try again shortly.",
    // copilot.py
    "Copilot usage data is unavailable for this account.",
    "Copilot usage response changed.",
    "Copilot returned unreadable usage data.",
    "GitHub Copilot could not be reached.",
    "GitHub Copilot is rate limited. Try again later.",
    "GitHub token expired. Run `gh auth login` again.",
    "Not logged in. Sign in to GitHub Copilot or run `gh auth login`.",
    // cursor.py
    "Cursor could not be reached.",
    "Cursor could not refresh its session.",
    "Cursor is rate limited. Try again later.",
    "Cursor quota response changed.",
    "Cursor returned unreadable usage data.",
    "Cursor session could not be saved.",
    "Cursor session expired. Sign in again.",
    "No active Cursor subscription.",
    "Not logged in. Sign in through Cursor.",
    "Cursor's editor sign-in is encrypted and can't be read. Signing in to the Cursor CLI (`agent login`) may help.",
    // devin.py
    "Devin could not be reached.",
    "Devin is rate limited. Try again later.",
    "Devin quota data is unavailable.",
    "Devin quota response changed.",
    "Devin returned unreadable usage data.",
    "Devin session expired. Run `devin auth login`.",
    "Not logged in. Run `devin auth login`.",
    // grok.py
    "Grok could not be reached.",
    "Grok could not refresh its session.",
    "Grok credentials could not be updated.",
    "Grok is rate limited. Try again later.",
    "Grok quota response changed.",
    "Grok returned unreadable usage data.",
    "Grok session expired. Run `grok login`.",
    "Grok sign-in data could not be read.",
    "Grok weekly quota is unavailable for this account.",
    "Not logged in. Run `grok login`.",
    "Grok is being refreshed by another process. Try again shortly.",
    // antigravity.py
    "Antigravity could not be reached.",
    "Antigravity could not refresh its session.",
    "Antigravity is rate limited. Try again later.",
    "Antigravity quota response changed.",
    "Antigravity returned unreadable usage data.",
    // 2.0: Antigravity is read only through its official CLI (plan Q5).
    INSTALL_AGY,
    "Antigravity session expired. Sign in again.",
    "Not logged in. Sign in through Antigravity.",
    // 2.0: agy without the session bus cannot read a keyring sign-in (037 decision 16).
    AGY_KEYRING_HINT,
    // 2.0: the bus opt-in is on, but the address was refused (038 decision 2).
    AGY_BUS_REFUSED,
    // core/snapshot.py: "{display_name} could not be refreshed." per catalog name
    "Claude Code could not be refreshed.",
    "Codex could not be refreshed.",
    "Cursor could not be refreshed.",
    "Antigravity could not be refreshed.",
    "GitHub Copilot could not be refreshed.",
    "Devin could not be refreshed.",
    "Grok could not be refreshed.",
    // core/snapshot.py: "{display_name} sign-in data could not be read." per catalog name
    "Claude Code sign-in data could not be read.",
    "Codex sign-in data could not be read.",
    "Cursor sign-in data could not be read.",
    "Antigravity sign-in data could not be read.",
    "GitHub Copilot sign-in data could not be read.",
    "Devin sign-in data could not be read.",
];

/// Who a status template names (1.x: "<who> usage request failed (<status>).").
pub const USAGE_REQUEST_SUBJECTS: &[&str] =
    &["Claude", "Codex", "Copilot", "Cursor", "Devin", "Grok"];
/// Who a refresh template names (1.x: "<who> token refresh failed (<status>).").
pub const TOKEN_REFRESH_SUBJECTS: &[&str] = &["Claude", "Codex"];

const USAGE_REQUEST_FAILED: &str = " usage request failed (";
const TOKEN_REFRESH_FAILED: &str = " token refresh failed (";

/// A fixed sentence from the vocabulary. It can only be made from `SENTENCES` or from a
/// template with an HTTP status number, so no other text can reach the output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message(String);

impl Message {
    /// The `paused` sentence (`PAUSED`).
    pub fn paused() -> Self {
        Self(PAUSED.to_owned())
    }

    /// A sentence from `SENTENCES`; `None` for any other text.
    pub fn fixed(text: &str) -> Option<Self> {
        SENTENCES.contains(&text).then(|| Self(text.to_owned()))
    }

    /// "<who> usage request failed (<status>)." for an HTTP status 100..=599.
    pub fn usage_request_failed(who: &str, status: u16) -> Option<Self> {
        Self::template(USAGE_REQUEST_SUBJECTS, who, USAGE_REQUEST_FAILED, status)
    }

    /// "<who> token refresh failed (<status>)." for an HTTP status 100..=599.
    pub fn token_refresh_failed(who: &str, status: u16) -> Option<Self> {
        Self::template(TOKEN_REFRESH_SUBJECTS, who, TOKEN_REFRESH_FAILED, status)
    }

    fn template(subjects: &[&str], who: &str, middle: &str, status: u16) -> Option<Self> {
        (subjects.contains(&who) && (100..=599).contains(&status))
            .then(|| Self(format!("{who}{middle}{status}).")))
    }

    /// Any vocabulary sentence (fixed or a filled template); `None` for other text.
    pub fn parse(text: &str) -> Option<Self> {
        if let Some(m) = Self::fixed(text) {
            return Some(m);
        }
        for (subjects, middle) in [
            (USAGE_REQUEST_SUBJECTS, USAGE_REQUEST_FAILED),
            (TOKEN_REFRESH_SUBJECTS, TOKEN_REFRESH_FAILED),
        ] {
            let Some((who, rest)) = text.split_once(middle) else {
                continue;
            };
            let Some(digits) = rest.strip_suffix(").") else {
                continue;
            };
            if digits.len() == 3 && digits.bytes().all(|b| b.is_ascii_digit()) {
                let status: u16 = digits.parse().ok()?;
                return Self::template(subjects, who, middle, status);
            }
        }
        None
    }

    /// The sentence.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for Message {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

struct MessageVisitor;

impl Visitor<'_> for MessageVisitor {
    type Value = Message;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a fixed sentence from the vocabulary")
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Message, E> {
        // The text is never echoed: it may be anything.
        Message::parse(v).ok_or_else(|| E::custom("not a vocabulary sentence"))
    }
}

impl<'de> Deserialize<'de> for Message {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_str(MessageVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AGY_BUS_REFUSED, AGY_BUS_SETTING, AGY_KEYRING_HINT, INSTALL_AGY, Message,
        OMARCHY_SWITCHING, PAUSED, SENTENCES,
    };

    /// 037 decision 6: one fixed `paused` sentence, in the vocabulary, provider-neutral.
    #[test]
    fn the_paused_sentence_is_a_vocabulary_sentence() {
        assert_eq!(Message::paused().as_str(), PAUSED);
        assert_eq!(Message::fixed(PAUSED), Some(Message::paused()));
        assert_eq!(Message::parse(PAUSED), Some(Message::paused()));
        assert_eq!(
            SENTENCES
                .iter()
                .filter(|s| s.starts_with("Limits paused"))
                .count(),
            1
        );
        for cli in ["`claude`", "`codex`", "Token expired"] {
            assert!(!PAUSED.contains(cli), "{cli}");
        }
    }

    /// 037 decision 11: the 037c sentences. "Install Antigravity's CLI." (plan Q5: no
    /// `agy` program, so Antigravity cannot be read) and the "returned unreadable usage
    /// data" sentence of the five providers that had none (an answer over the size cap
    /// or refused by the strict reader; 037b used "... response changed." meanwhile).
    #[test]
    fn the_037c_sentences_are_vocabulary_sentences() {
        assert_eq!(INSTALL_AGY, "Install Antigravity's CLI.");
        for s in [
            INSTALL_AGY,
            "Grok returned unreadable usage data.",
            "Cursor returned unreadable usage data.",
            "Copilot returned unreadable usage data.",
            "Devin returned unreadable usage data.",
            "Antigravity returned unreadable usage data.",
        ] {
            assert!(Message::fixed(s).is_some(), "{s}");
            assert_eq!(
                Message::parse(s).map(|m| m.as_str().to_owned()),
                Some(s.to_owned())
            );
        }
        // Every provider now has exactly one "unreadable" sentence.
        assert_eq!(
            SENTENCES
                .iter()
                .filter(|s| s.ends_with(" returned unreadable usage data."))
                .count(),
            7
        );
        assert!(Message::fixed("Install Antigravity's CLI").is_none());
        assert!(Message::fixed("Gemini returned unreadable usage data.").is_none());
    }

    /// 037 decisions 16 and 19: agy run without the session bus cannot read a sign-in
    /// kept in the desktop keyring, so its "Not logged in" carries a hint that names the
    /// opt-in setting. One sentence, a vocabulary sentence, the setting named exactly.
    #[test]
    fn the_agy_keyring_hint_is_a_vocabulary_sentence() {
        assert_eq!(
            AGY_KEYRING_HINT,
            "Not logged in. Sign in through Antigravity. A sign-in kept in the desktop \
             keyring needs the setting \"Let Antigravity use the session bus\"."
        );
        assert!(AGY_KEYRING_HINT.starts_with("Not logged in. Sign in through Antigravity."));
        assert!(AGY_KEYRING_HINT.contains(&format!("\"{AGY_BUS_SETTING}\"")));
        assert_eq!(AGY_BUS_SETTING, "Let Antigravity use the session bus");
        assert_eq!(
            Message::fixed(AGY_KEYRING_HINT).map(|m| m.as_str().to_owned()),
            Some(AGY_KEYRING_HINT.to_owned())
        );
        assert_eq!(
            Message::parse(AGY_KEYRING_HINT).map(|m| m.as_str().to_owned()),
            Some(AGY_KEYRING_HINT.to_owned())
        );
        assert_eq!(
            SENTENCES.iter().filter(|s| s.contains("keyring")).count(),
            1
        );
        // The plain sentence stays (agy run with the bus, or without its folder).
        assert!(Message::fixed("Not logged in. Sign in through Antigravity.").is_some());
    }

    /// 038 decision 2: the two sentences that name what is really in the way (037 reused
    /// 1.x's "another process" and "Not logged in" ones there).
    #[test]
    fn the_038_sentences_are_vocabulary_sentences() {
        assert_eq!(
            OMARCHY_SWITCHING,
            "Omarchy is switching accounts. The last numbers are shown."
        );
        assert_eq!(
            AGY_BUS_REFUSED,
            "Antigravity could not use the session bus."
        );
        for s in [OMARCHY_SWITCHING, AGY_BUS_REFUSED] {
            assert_eq!(SENTENCES.iter().filter(|x| **x == s).count(), 1, "{s}");
            assert_eq!(
                Message::fixed(s).map(|m| m.as_str().to_owned()),
                Some(s.to_owned())
            );
            assert_eq!(
                Message::parse(s).map(|m| m.as_str().to_owned()),
                Some(s.to_owned())
            );
        }
    }

    #[test]
    fn only_vocabulary_text_is_a_message() {
        assert!(Message::fixed("Devin could not be reached.").is_some());
        assert!(Message::fixed("Devin could not be reached").is_none());
        assert!(Message::fixed("server says: token abc").is_none());
        assert_eq!(
            Message::usage_request_failed("Claude", 503)
                .unwrap()
                .as_str(),
            "Claude usage request failed (503)."
        );
        assert_eq!(
            Message::parse("Codex token refresh failed (400).")
                .unwrap()
                .as_str(),
            "Codex token refresh failed (400)."
        );
        for bad in [
            "Claude usage request failed (99).",
            "Claude usage request failed (600).",
            "Claude usage request failed (5O3).",
            "Claude usage request failed (503). extra",
            "Grok token refresh failed (400).",
            "Someone usage request failed (503).",
            "Claude usage request failed (+50).",
        ] {
            assert!(Message::parse(bad).is_none(), "{bad}");
        }
        assert!(Message::usage_request_failed("Claude", 99).is_none());
    }

    #[test]
    fn sentences_are_fixed_and_hold_no_account_data() {
        let mut seen = std::collections::HashSet::new();
        for s in SENTENCES {
            assert!(seen.insert(*s), "duplicate: {s}");
            assert!(s.ends_with('.'), "{s}");
            assert!(
                !s.contains('@') && !s.contains('/') && !s.contains('{'),
                "{s}"
            );
        }
    }
}
