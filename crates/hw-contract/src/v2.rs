//! Schema v2, the 1.x `--json` output, byte for byte (plan §2.4: `--json` without
//! `--schema` prints v2 for all of 2.x).
//!
//! The struct field order is the printed key order (core/snapshot.py `build_snapshot`,
//! `provider_dict`, `_billing_dict`). Parsing is strict: unknown, missing and duplicate
//! keys are refused, and `validate` checks every value 1.x derives (display name, icon,
//! colour band, metric list, catalog).

use serde::{Deserialize, Deserializer, Serialize};

use crate::ContractError;
use crate::catalog::{CatalogEntry, MetricId, ProviderId, catalog_entries};
use crate::model::{Billing, BillingKind, Report, Snapshot};
use crate::num::Number;
use crate::pyjson::to_python_line;
use crate::time::PyIso;
use crate::vocab::{FailureKind, FailureKindV2, Message, Status, StatusV2};

/// A key that must be present; its value may be `null`.
fn present<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d)
}

/// A key that may be absent; when present it is never `null` (1.x leaves unset billing
/// fields out instead of printing `null`).
fn non_null<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

/// `schema_version`: printed as 2; any other value is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchemaVersion2;

impl Serialize for SchemaVersion2 {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(2)
    }
}

impl<'de> Deserialize<'de> for SchemaVersion2 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match u64::deserialize(d)? {
            2 => Ok(Self),
            _ => Err(serde::de::Error::custom("schema_version is not 2")),
        }
    }
}

/// core/model.py `threshold_color`: the 1.x Breeze bands (v2 only; v3 colours nothing).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    #[serde(rename = "#da4453")]
    Critical,
    #[serde(rename = "#f67400")]
    Warning,
    #[serde(rename = "#3daee9")]
    Normal,
}

impl Color {
    /// The band for a percent: >= 85 critical, >= 60 warning, else normal.
    pub fn for_percent(percent: Number) -> Self {
        let p = percent.as_f64();
        if p >= 85.0 {
            Self::Critical
        } else if p >= 60.0 {
            Self::Warning
        } else {
            Self::Normal
        }
    }
}

/// v2 `providers[].windows[]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowV2 {
    pub caption: String,
    pub kind: MetricId,
    pub used_percent: Number,
    pub color: Color,
    #[serde(deserialize_with = "present")]
    pub resets_at: Option<PyIso>,
}

/// v2 `providers[].billing_usage` (only the set fields are printed, in this order).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingV2 {
    pub kind: BillingKind,
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub used_amount: Option<Number>,
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub limit_amount: Option<Number>,
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub currency_code: Option<String>,
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub remaining_credits: Option<Number>,
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub usd_value: Option<Number>,
}

/// v2 `providers[]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderV2 {
    pub provider_id: ProviderId,
    pub display_name: String,
    pub icon: String,
    #[serde(deserialize_with = "present")]
    pub plan: Option<String>,
    pub status: StatusV2,
    #[serde(deserialize_with = "present")]
    pub failure_kind: Option<FailureKindV2>,
    #[serde(deserialize_with = "present")]
    pub error_message: Option<Message>,
    #[serde(deserialize_with = "present")]
    pub retry_at: Option<PyIso>,
    #[serde(deserialize_with = "present")]
    pub last_updated: Option<PyIso>,
    pub available_metrics: Vec<MetricId>,
    #[serde(deserialize_with = "present")]
    pub billing_usage: Option<BillingV2>,
    pub windows: Vec<WindowV2>,
}

/// The v2 snapshot (`--json`, and `--catalog` with no providers).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotV2 {
    pub schema_version: SchemaVersion2,
    pub generated_at: PyIso,
    pub catalog: Vec<CatalogEntry>,
    pub installed_provider_ids: Vec<ProviderId>,
    pub providers: Vec<ProviderV2>,
}

fn status_v2(status: Status) -> Option<StatusV2> {
    match status {
        Status::Ok => Some(StatusV2::Ok),
        // 1.x had no `paused`: the 1.x widget shows it as a sign-in problem with its message.
        Status::Paused | Status::Unauthenticated => Some(StatusV2::Unauthenticated),
        Status::RateLimited => Some(StatusV2::RateLimited),
        Status::Error => Some(StatusV2::Error),
        // 1.x never listed a provider that is not installed.
        Status::NotInstalled => None,
    }
}

fn failure_kind_v2(kind: FailureKind) -> FailureKindV2 {
    match kind {
        // 1.x had no `not_shared`; the closest 1.x meaning is a sign-in the tool keeps.
        FailureKind::Authentication | FailureKind::NotShared => FailureKindV2::Authentication,
        FailureKind::Storage => FailureKindV2::Storage,
        FailureKind::Transient => FailureKindV2::Transient,
        FailureKind::RateLimited => FailureKindV2::RateLimited,
        FailureKind::InvalidResponse => FailureKindV2::InvalidResponse,
    }
}

fn billing_v2(b: &Billing) -> BillingV2 {
    BillingV2 {
        kind: b.kind,
        used_amount: b.used_amount,
        limit_amount: b.limit_amount,
        currency_code: b.currency_code.clone(),
        remaining_credits: b.remaining_credits,
        usd_value: b.usd_value,
    }
}

fn provider_v2(r: &Report, status: StatusV2) -> ProviderV2 {
    let entry = r.provider.entry();
    ProviderV2 {
        provider_id: r.provider,
        display_name: entry.display_name.to_owned(),
        icon: entry.icon.to_owned(),
        plan: r.plan.clone(),
        status,
        failure_kind: r.failure_kind.map(failure_kind_v2),
        error_message: r.message.clone(),
        retry_at: r.retry_at.map(PyIso),
        last_updated: r.fetched_at.map(PyIso),
        available_metrics: r.available_metrics(),
        billing_usage: r.billing.as_ref().map(billing_v2),
        windows: r
            .windows
            .iter()
            .map(|w| WindowV2 {
                caption: w.label.as_str().to_owned(),
                kind: w.metric,
                used_percent: w.used_percent,
                color: Color::for_percent(w.used_percent),
                resets_at: w.resets_at.map(PyIso),
            })
            .collect(),
    }
}

impl SnapshotV2 {
    /// The v2 form of a snapshot (core/snapshot.py `build_snapshot`).
    pub fn from_model(s: &Snapshot) -> Self {
        Self {
            schema_version: SchemaVersion2,
            generated_at: PyIso(s.generated_at),
            catalog: catalog_entries(),
            installed_provider_ids: ProviderId::ALL
                .into_iter()
                .filter(|p| s.installed.contains(p))
                .collect(),
            providers: s
                .reports
                .iter()
                .filter_map(|r| status_v2(r.status).map(|st| provider_v2(r, st)))
                .collect(),
        }
    }

    /// The bytes 1.x printed for this snapshot (with the trailing newline).
    pub fn to_bytes(&self) -> Result<Vec<u8>, ContractError> {
        to_python_line(self).map_err(|_| ContractError::Serialize)
    }

    /// Strict parse plus `validate`.
    pub fn parse(bytes: &[u8]) -> Result<Self, ContractError> {
        let s: Self = serde_json::from_slice(bytes).map_err(|_| ContractError::BadJson)?;
        s.validate()?;
        Ok(s)
    }

    /// Every value 1.x derives must be the derived one.
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.catalog != catalog_entries() {
            return Err(ContractError::Invalid("catalog"));
        }
        let in_order: Vec<ProviderId> = ProviderId::ALL
            .into_iter()
            .filter(|p| self.installed_provider_ids.contains(p))
            .collect();
        if in_order != self.installed_provider_ids {
            return Err(ContractError::Invalid("installed_provider_ids"));
        }
        for p in &self.providers {
            let entry = p.provider_id.entry();
            if p.display_name != entry.display_name || p.icon != entry.icon {
                return Err(ContractError::Invalid("display_name/icon"));
            }
            let mut metrics: Vec<MetricId> = Vec::new();
            let billing = p.billing_usage.as_ref().map(|b| match b.kind {
                BillingKind::FlexCreditBalance => MetricId::Credits,
                _ => MetricId::ExtraUsage,
            });
            for m in p.windows.iter().map(|w| w.kind).chain(billing) {
                if !metrics.contains(&m) {
                    metrics.push(m);
                }
            }
            if metrics != p.available_metrics {
                return Err(ContractError::Invalid("available_metrics"));
            }
            for w in &p.windows {
                if w.color != Color::for_percent(w.used_percent) {
                    return Err(ContractError::Invalid("color"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Color, SnapshotV2};
    use crate::num::Number;

    #[test]
    fn colour_bands() {
        assert_eq!(Color::for_percent(Number::Float(84.9)), Color::Warning);
        assert_eq!(Color::for_percent(Number::Int(85)), Color::Critical);
        assert_eq!(Color::for_percent(Number::Float(60.0)), Color::Warning);
        assert_eq!(Color::for_percent(Number::Float(59.99)), Color::Normal);
    }

    #[test]
    fn strict_parse_refuses_unknown_missing_and_duplicate_keys() {
        let good = include_bytes!("../../../tests/fixtures/golden/devin_unreachable.json");
        assert!(SnapshotV2::parse(good).is_ok());
        let text = std::str::from_utf8(good).unwrap();
        let cases = [
            text.replacen("\"plan\":null,", "", 1),
            text.replacen("\"plan\":null,", "\"plan\":null,\"plan\":null,", 1),
            text.replacen("\"windows\":[]", "\"windows\":[],\"extra\":1", 1),
            text.replacen("\"schema_version\":2", "\"schema_version\":3", 1),
            text.replacen("Devin could not be reached.", "Devin says hi.", 1),
            text.replacen("\"Devin\",\"icon\"", "\"Devon\",\"icon\"", 1),
            text.replacen("\"#111111\"", "\"#111112\"", 1),
            text.replacen("2027-01-15T00:00:00+00:00", "2027-01-15T00:00:00Z", 1),
            text.replacen(
                "\"available_metrics\":[]",
                "\"available_metrics\":[\"daily\"]",
                1,
            ),
        ];
        for (i, bad) in cases.iter().enumerate() {
            assert_ne!(bad, text, "case {i} did not change the text");
            assert!(SnapshotV2::parse(bad.as_bytes()).is_err(), "case {i}");
        }
    }
}
