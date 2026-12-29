//! Schema v3 (plan §2.4, exact), asked for with `--json --schema=3`.
//!
//! Keys are printed in the §2.4 order (the struct field order) and numbers in serde's
//! shortest form; tests compare parsed JSON values (plan Q8a). Removed from v2:
//! `windows[].color`, `catalog`, `icon` (and `display_name`, `installed_provider_ids`,
//! which §2.4 does not list). Added: `account`, `paused`, `fetched_at`, `stale`, window
//! `kind`/`scope`, billing `currency`/`decimal_places`/`value`.
//!
//! Billing (plan §2.4 rev 2026-12-23, 035 decision 3): `used` is the figure the kind
//! measures, spent for `spend`, remaining for `balance`. Codex flex credits are a
//! `balance` in currency `credits`; their money worth goes in the optional `value`.

use serde::{Deserialize, Deserializer, Serialize};

use crate::ContractError;
use crate::catalog::{MetricId, ProviderId, WindowKind};
use crate::model::{AccountKey, AccountSource, Billing, BillingKind, Label, Report, Snapshot};
use crate::num::Number;
use crate::time::IsoZ;
use crate::vocab::{FailureKind, Message, Status};

fn present<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d)
}

/// `schema_version`: printed as 3; any other value is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchemaVersion3;

impl Serialize for SchemaVersion3 {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(3)
    }
}

impl<'de> Deserialize<'de> for SchemaVersion3 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match u64::deserialize(d)? {
            3 => Ok(Self),
            _ => Err(serde::de::Error::custom("schema_version is not 3")),
        }
    }
}

/// v3 `providers[].account`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountV3 {
    pub key: AccountKey,
    pub label: Label,
    pub source: AccountSource,
    pub primary: bool,
}

/// v3 `providers[].windows[]`.
///
/// A `scoped` window has no period of its own: its period comes from its `id` (for
/// example `spark` is the session-length Spark window, `spark_weekly` the weekly one;
/// 035 decision 2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowV3 {
    pub id: MetricId,
    pub kind: WindowKind,
    pub label: Label,
    pub used_percent: Number,
    #[serde(deserialize_with = "present")]
    pub resets_at: Option<IsoZ>,
    #[serde(deserialize_with = "present")]
    pub scope: Option<String>,
}

/// v3 billing `kind` (there is no `credits` kind: credits are a `balance`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingKindV3 {
    /// `used` is the amount spent (of `limit`, when there is one).
    Spend,
    /// `used` is the amount remaining.
    Balance,
}

/// v3 `providers[].billing.value`: the money worth of a balance (Codex credits: 1.x
/// `usd_value`). The currency is always ISO 4217, never `credits`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingValueV3 {
    pub amount: Number,
    pub currency: String,
    pub decimal_places: u8,
}

/// v3 `providers[].billing`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingV3 {
    pub kind: BillingKindV3,
    /// The figure the kind measures: spent for `spend`, remaining for `balance`.
    pub used: Number,
    #[serde(deserialize_with = "present")]
    pub limit: Option<Number>,
    /// ISO 4217, or `credits` (only with kind `balance`).
    pub currency: String,
    pub decimal_places: u8,
    /// Always printed; `null` for spend kinds and when the worth is not known (the
    /// schema refuses a value on a spend: `value only with balance`).
    #[serde(deserialize_with = "present")]
    pub value: Option<BillingValueV3>,
}

/// v3 `providers[]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderV3 {
    pub id: ProviderId,
    pub account: AccountV3,
    pub status: Status,
    #[serde(deserialize_with = "present")]
    pub failure_kind: Option<FailureKind>,
    #[serde(deserialize_with = "present")]
    pub message: Option<Message>,
    #[serde(deserialize_with = "present")]
    pub retry_at: Option<IsoZ>,
    #[serde(deserialize_with = "present")]
    pub fetched_at: Option<IsoZ>,
    pub stale: bool,
    #[serde(deserialize_with = "present")]
    pub plan: Option<String>,
    pub windows: Vec<WindowV3>,
    #[serde(deserialize_with = "present")]
    pub billing: Option<BillingV3>,
    pub available_metrics: Vec<MetricId>,
}

/// The v3 snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotV3 {
    pub schema_version: SchemaVersion3,
    pub helper_version: String,
    pub generated_at: IsoZ,
    pub providers: Vec<ProviderV3>,
}

/// The ISO 4217 minor units of a currency (`credits` → 0). Codes not listed have 2.
pub fn decimal_places_for(currency: &str) -> Option<u8> {
    const ZERO: &[&str] = &[
        "BIF", "CLP", "DJF", "GNF", "ISK", "JPY", "KMF", "KRW", "PYG", "RWF", "UGX", "UYI", "VND",
        "VUV", "XAF", "XOF", "XPF",
    ];
    const THREE: &[&str] = &["BHD", "IQD", "JOD", "KWD", "LYD", "OMR", "TND"];
    if currency == CREDITS {
        return Some(0);
    }
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    Some(if ZERO.contains(&currency) {
        0
    } else if THREE.contains(&currency) {
        3
    } else {
        2
    })
}

/// The v3 form of a 1.x billing figure.
/// - `bounded_spend` → `spend` with `used`/`limit` in `currency_code`;
/// - `unbounded_spend` → `spend` with `limit: null`;
/// - `flex_credit_balance` → `balance` in currency `credits`: `used` holds the remaining
///   credits, `limit: null`, and 1.x's `usd_value` becomes `value` in USD (2 places),
///   `null` when absent (035 decision 3).
///
/// Spend kinds always get `value: null`.
fn billing_v3(b: &Billing) -> Result<BillingV3, ContractError> {
    let bad = ContractError::Invalid("billing");
    let mut value = None;
    let (kind, used, limit, currency) = match b.kind {
        BillingKind::BoundedSpend => (
            BillingKindV3::Spend,
            b.used_amount.ok_or(bad.clone())?,
            Some(b.limit_amount.ok_or(bad.clone())?),
            b.currency_code.clone().ok_or(bad.clone())?,
        ),
        BillingKind::UnboundedSpend => (
            BillingKindV3::Spend,
            b.used_amount.ok_or(bad.clone())?,
            None,
            b.currency_code.clone().ok_or(bad.clone())?,
        ),
        BillingKind::FlexCreditBalance => {
            value = b.usd_value.map(|amount| BillingValueV3 {
                amount,
                currency: "USD".to_owned(),
                decimal_places: 2,
            });
            (
                BillingKindV3::Balance,
                b.remaining_credits.ok_or(bad.clone())?,
                None,
                CREDITS.to_owned(),
            )
        }
    };
    let decimal_places = decimal_places_for(&currency).ok_or(bad)?;
    Ok(BillingV3 {
        kind,
        used,
        limit,
        currency,
        decimal_places,
        value,
    })
}

/// The non-money billing currency (Codex flex credits).
const CREDITS: &str = "credits";

/// The metric a billing figure adds to `available_metrics`: `credits` for a figure in
/// credits, else `extra_usage` (as 1.x: flex credits → credits).
fn billing_metric(b: &BillingV3) -> MetricId {
    if b.currency == CREDITS {
        MetricId::Credits
    } else {
        MetricId::ExtraUsage
    }
}

fn provider_v3(r: &Report) -> Result<ProviderV3, ContractError> {
    let windows = r
        .windows
        .iter()
        .map(|w| {
            let (kind, scope) = w
                .metric
                .metric()
                .window
                .ok_or(ContractError::Invalid("window metric"))?;
            Ok(WindowV3 {
                id: w.metric,
                kind,
                label: w.label.clone(),
                used_percent: w.used_percent.clamp_percent(),
                resets_at: w.resets_at.map(IsoZ),
                scope: scope.map(str::to_owned),
            })
        })
        .collect::<Result<Vec<_>, ContractError>>()?;
    Ok(ProviderV3 {
        id: r.provider,
        account: AccountV3 {
            key: r.account.key.clone(),
            label: r.account.label.clone(),
            source: r.account.source,
            primary: r.account.primary,
        },
        status: r.status,
        failure_kind: r.failure_kind,
        message: r.message.clone(),
        retry_at: r.retry_at.map(IsoZ),
        fetched_at: r.fetched_at.map(IsoZ),
        stale: r.stale,
        plan: r.plan.clone(),
        windows,
        billing: r.billing.as_ref().map(billing_v3).transpose()?,
        available_metrics: r.available_metrics(),
    })
}

fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()))
}

impl SnapshotV3 {
    /// The v3 form of a snapshot. `helper_version` is the running helper's version.
    pub fn from_model(s: &Snapshot, helper_version: &str) -> Result<Self, ContractError> {
        let out = Self {
            schema_version: SchemaVersion3,
            helper_version: helper_version.to_owned(),
            generated_at: IsoZ(s.generated_at),
            providers: s
                .reports
                .iter()
                .map(provider_v3)
                .collect::<Result<_, _>>()?,
        };
        out.validate()?;
        Ok(out)
    }

    /// Compact JSON in the §2.4 key order, plus a newline.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ContractError> {
        let mut out = serde_json::to_vec(self).map_err(|_| ContractError::Serialize)?;
        out.push(b'\n');
        Ok(out)
    }

    /// Strict parse plus `validate`.
    pub fn parse(bytes: &[u8]) -> Result<Self, ContractError> {
        let s: Self = serde_json::from_slice(bytes).map_err(|_| ContractError::BadJson)?;
        s.validate()?;
        Ok(s)
    }

    /// The v3 schema rules beyond the types (labels and keys are checked by their types).
    pub fn validate(&self) -> Result<(), ContractError> {
        use ContractError::Invalid;
        if !is_version(&self.helper_version) {
            return Err(Invalid("helper_version"));
        }
        let mut seen: Vec<(ProviderId, &str)> = Vec::new();
        let mut primaries: Vec<ProviderId> = Vec::new();
        for p in &self.providers {
            let entry = p.id.entry();
            if seen.contains(&(p.id, p.account.key.as_str())) {
                return Err(Invalid("account listed twice"));
            }
            seen.push((p.id, p.account.key.as_str()));
            if p.account.primary {
                if primaries.contains(&p.id) {
                    return Err(Invalid("two primary accounts"));
                }
                primaries.push(p.id);
            }
            match p.status {
                Status::Ok if p.failure_kind.is_some() || p.message.is_some() => {
                    return Err(Invalid("ok with a failure"));
                }
                Status::RateLimited if p.failure_kind != Some(FailureKind::RateLimited) => {
                    return Err(Invalid("rate_limited failure_kind"));
                }
                Status::NotInstalled
                    if !p.windows.is_empty()
                        || p.billing.is_some()
                        || p.fetched_at.is_some()
                        || p.stale =>
                {
                    return Err(Invalid("not_installed with numbers"));
                }
                _ => {}
            }
            if p.stale && p.fetched_at.is_none() {
                return Err(Invalid("stale without fetched_at"));
            }
            for w in &p.windows {
                let (kind, scope) = w.id.metric().window.ok_or(Invalid("window metric"))?;
                if !entry.has_metric(w.id) || w.kind != kind || w.scope.as_deref() != scope {
                    return Err(Invalid("window id/kind/scope"));
                }
                // 037 decision 6: Codex credits are billing only (a balance), never a
                // window (the `credits` window is Copilot's premium requests).
                if p.id == ProviderId::Codex && w.id == MetricId::Credits {
                    return Err(Invalid("codex credits window"));
                }
                let v = w.used_percent.as_f64();
                if !(0.0..=100.0).contains(&v) {
                    return Err(Invalid("used_percent"));
                }
            }
            if let Some(b) = &p.billing {
                if !entry.has_metric(billing_metric(b)) {
                    return Err(Invalid("billing metric"));
                }
                if decimal_places_for(&b.currency) != Some(b.decimal_places) {
                    return Err(Invalid("billing decimal_places"));
                }
                if b.currency == CREDITS && b.kind != BillingKindV3::Balance {
                    return Err(Invalid("credits only as balance"));
                }
                if b.kind != BillingKindV3::Balance && b.value.is_some() {
                    return Err(Invalid("value only with balance"));
                }
                if let Some(v) = &b.value {
                    if v.currency == CREDITS || decimal_places_for(&v.currency).is_none() {
                        return Err(Invalid("value currency"));
                    }
                    if decimal_places_for(&v.currency) != Some(v.decimal_places) {
                        return Err(Invalid("value decimal_places"));
                    }
                }
            }
            let mut metrics: Vec<MetricId> = Vec::new();
            let billing = p.billing.as_ref().map(billing_metric);
            for m in p.windows.iter().map(|w| w.id).chain(billing) {
                if !metrics.contains(&m) {
                    metrics.push(m);
                }
            }
            if metrics != p.available_metrics {
                return Err(Invalid("available_metrics"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::decimal_places_for;

    #[test]
    fn currency_minor_units() {
        assert_eq!(decimal_places_for("USD"), Some(2));
        assert_eq!(decimal_places_for("EUR"), Some(2));
        assert_eq!(decimal_places_for("JPY"), Some(0));
        assert_eq!(decimal_places_for("KWD"), Some(3));
        assert_eq!(decimal_places_for("credits"), Some(0));
        for bad in ["usd", "US", "USDX", "", "U$D"] {
            assert_eq!(decimal_places_for(bad), None, "{bad}");
        }
    }
}
