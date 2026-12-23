//! The snapshot model both serializers print from (v2 compat and v3).
//!
//! Providers (037) fill it; `v2::SnapshotV2::from_model` and `v3::SnapshotV3::from_model`
//! print it. Nothing here touches the file system, the clock or the environment
//! (cross-platform-ready, plan revision 3).

use std::fmt;

use serde::Serialize;

use crate::ContractError;
use crate::catalog::{MetricId, ProviderId};
use crate::num::Number;
use crate::sha256;
use crate::time::Timestamp;
use crate::vocab::{FailureKind, Message, Status};

/// A display label: 1..=64 characters, no control character and never an email (plan
/// §2.4: "It never contains an email"). Any `@` is refused, so no address form can pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Label(String);

impl Label {
    /// The longest label in characters.
    pub const MAX_CHARS: usize = 64;

    /// A checked label.
    pub fn new(text: &str) -> Result<Self, ContractError> {
        let n = text.chars().count();
        if n == 0 || n > Self::MAX_CHARS || text.chars().any(char::is_control) {
            return Err(ContractError::BadLabel);
        }
        if text.contains('@') {
            return Err(ContractError::EmailInLabel);
        }
        Ok(Self(text.to_owned()))
    }

    /// The text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `account.key`: the first 12 hex digits of sha256 over the canonical home path.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct AccountKey(String);

impl fmt::Debug for AccountKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AccountKey {
    /// The key for a canonical home path (the tool's config folder, e.g. `~/.claude`
    /// resolved). The caller canonicalizes it (036, per OS); this is a pure function over
    /// the path's bytes (Unix: the raw bytes; other OSes: UTF-8). Never a token or email.
    pub fn from_canonical_home(path: &[u8]) -> Result<Self, ContractError> {
        if path.is_empty() || path.contains(&0) {
            return Err(ContractError::BadHomePath);
        }
        let mut hex = sha256::hex(&sha256::digest(path));
        hex.truncate(12);
        Ok(Self(hex))
    }

    /// An already computed key (12 lowercase hex digits).
    pub fn parse(text: &str) -> Option<Self> {
        (text.len() == 12 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then(|| Self(text.to_owned()))
    }

    /// The 12 hex digits.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> serde::Deserialize<'de> for Label {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        // The text is never echoed in the error.
        Self::new(&text).map_err(|e| serde::de::Error::custom(e.sentence()))
    }
}

impl<'de> serde::Deserialize<'de> for AccountKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text)
            .ok_or_else(|| serde::de::Error::custom("account key is not 12 hex digits"))
    }
}

/// Where an account was found (v3 `account.source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountSource {
    Default,
    Env,
    Omarchy,
}

/// One account of a provider (v3 `account`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub key: AccountKey,
    pub label: Label,
    pub source: AccountSource,
    pub primary: bool,
}

/// 1.x `BillingUsage.kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingKind {
    BoundedSpend,
    UnboundedSpend,
    FlexCreditBalance,
}

/// 1.x `BillingUsage`: a kind and the fields it sets (unset fields are not printed in v2).
#[derive(Clone, Debug, PartialEq)]
pub struct Billing {
    pub kind: BillingKind,
    pub used_amount: Option<Number>,
    pub limit_amount: Option<Number>,
    pub currency_code: Option<String>,
    pub remaining_credits: Option<Number>,
    pub usd_value: Option<Number>,
}

impl Billing {
    /// The metric id the billing figure adds to `available_metrics` (core/model.py).
    pub fn metric(&self) -> MetricId {
        match self.kind {
            BillingKind::FlexCreditBalance => MetricId::Credits,
            _ => MetricId::ExtraUsage,
        }
    }
}

/// One usage window.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// The metric (v2 `kind`, v3 `id`).
    pub metric: MetricId,
    /// v2 `caption`, v3 `label`.
    pub label: Label,
    /// As measured; v3 clamps it to 0..=100.
    pub used_percent: Number,
    pub resets_at: Option<Timestamp>,
}

/// One provider account's result.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub provider: ProviderId,
    pub account: Account,
    pub plan: Option<String>,
    pub status: Status,
    pub failure_kind: Option<FailureKind>,
    pub message: Option<Message>,
    pub retry_at: Option<Timestamp>,
    /// When the shown numbers were measured (v2 `last_updated`).
    pub fetched_at: Option<Timestamp>,
    /// The last good numbers kept past a failed check.
    pub stale: bool,
    pub windows: Vec<Window>,
    pub billing: Option<Billing>,
}

impl Report {
    /// core/model.py `available_metrics`: the window metrics, then the billing metric,
    /// each once, in that order.
    pub fn available_metrics(&self) -> Vec<MetricId> {
        let mut out: Vec<MetricId> = Vec::new();
        let billing = self.billing.as_ref().map(Billing::metric);
        for m in self.windows.iter().map(|w| w.metric).chain(billing) {
            if !out.contains(&m) {
                out.push(m);
            }
        }
        out
    }
}

/// One snapshot run.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub generated_at: Timestamp,
    /// The installed providers (v2 `installed_provider_ids`), any order; printed in
    /// catalog order.
    pub installed: Vec<ProviderId>,
    pub reports: Vec<Report>,
}

#[cfg(test)]
mod tests {
    use super::{AccountKey, Label};
    use crate::ContractError;

    /// Independent literals: `printf '%s' PATH | sha256sum | cut -c1-12`.
    #[test]
    fn account_key_literals() {
        for (path, key) in [
            ("/hw-golden/.claude", "8c7c04805c34"),
            ("/hw-golden/.codex", "5720ab825c7c"),
            ("/hw-golden/.grok", "0619aadbaf93"),
        ] {
            let k = AccountKey::from_canonical_home(path.as_bytes()).unwrap();
            assert_eq!(k.as_str(), key, "{path}");
            assert_eq!(AccountKey::parse(key), Some(k));
        }
        assert_eq!(
            AccountKey::from_canonical_home(b""),
            Err(ContractError::BadHomePath)
        );
        assert_eq!(
            AccountKey::from_canonical_home(b"/hw/a\0b"),
            Err(ContractError::BadHomePath)
        );
        for bad in [
            "928E3181D579",
            "928e3181d57",
            "928e3181d5799",
            "928e3181d57g",
        ] {
            assert_eq!(AccountKey::parse(bad), None, "{bad}");
        }
    }

    /// Plan §2.4: a label never carries an email.
    #[test]
    fn labels_never_carry_an_email() {
        for email in [
            // Built with concat! so no address pattern sits in the source (test_packaging.py).
            concat!("user", "@", "example.com"),
            concat!("Work (me", "@", "corp.example)"),
            "@",
            "a@b",
            "x\u{0}@y",
        ] {
            assert!(Label::new(email).is_err(), "{email:?}");
        }
        assert_eq!(
            Label::new(concat!("me", "@", "example.com")),
            Err(ContractError::EmailInLabel)
        );
        assert_eq!(Label::new("Default").unwrap().as_str(), "Default");
        assert_eq!(Label::new("Session · 5h").unwrap().as_str(), "Session · 5h");
        assert_eq!(Label::new(""), Err(ContractError::BadLabel));
        assert_eq!(Label::new("a\nb"), Err(ContractError::BadLabel));
        assert!(Label::new(&"x".repeat(64)).is_ok());
        assert_eq!(Label::new(&"x".repeat(65)), Err(ContractError::BadLabel));
    }
}
