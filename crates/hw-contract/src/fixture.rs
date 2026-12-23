//! The test-transport scenario file (`<fixture dir>/scenario.json`, plan §2.2).
//!
//! Pure parsing: the helper reads the file (only in a `test-transport` build) and hands
//! the bytes here. In 035 a scenario gives the clock and, for the synthetic scenarios,
//! the provider results themselves, from which `hw-contract` builds the snapshot. From
//! 037 on, provider scenarios add their recorded responses next to this file.

use serde::{Deserialize, Deserializer};

use crate::ContractError;
use crate::catalog::{MetricId, ProviderId};
use crate::model::{
    Account, AccountKey, AccountSource, Billing, BillingKind, Label, Report, Snapshot, Window,
};
use crate::num::Number;
use crate::time::{IsoZ, Timestamp};
use crate::vocab::{FailureKind, Message, Status};

fn present<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d)
}

fn non_null<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountInput {
    /// The canonical home path the key is computed from (a fake path in fixtures).
    home: String,
    label: Label,
    source: AccountSource,
    primary: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowInput {
    metric: MetricId,
    label: Label,
    used_percent: Number,
    #[serde(deserialize_with = "present")]
    resets_at: Option<IsoZ>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BillingInput {
    kind: BillingKind,
    #[serde(default, deserialize_with = "non_null")]
    used_amount: Option<Number>,
    #[serde(default, deserialize_with = "non_null")]
    limit_amount: Option<Number>,
    #[serde(default, deserialize_with = "non_null")]
    currency_code: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    remaining_credits: Option<Number>,
    #[serde(default, deserialize_with = "non_null")]
    usd_value: Option<Number>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportInput {
    provider: ProviderId,
    account: AccountInput,
    #[serde(deserialize_with = "present")]
    plan: Option<String>,
    status: Status,
    #[serde(deserialize_with = "present")]
    failure_kind: Option<FailureKind>,
    #[serde(deserialize_with = "present")]
    message: Option<Message>,
    #[serde(deserialize_with = "present")]
    retry_at: Option<IsoZ>,
    #[serde(deserialize_with = "present")]
    fetched_at: Option<IsoZ>,
    stale: bool,
    windows: Vec<WindowInput>,
    #[serde(deserialize_with = "present")]
    billing: Option<BillingInput>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyntheticInput {
    installed: Vec<ProviderId>,
    reports: Vec<ReportInput>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioInput {
    format: u8,
    now: IsoZ,
    #[serde(default)]
    synthetic: Option<SyntheticInput>,
}

/// A parsed scenario.
#[derive(Debug)]
pub struct Scenario {
    /// The fixed clock of the run.
    pub now: Timestamp,
    /// The snapshot a synthetic scenario describes (`None` for a provider scenario).
    pub synthetic: Option<Snapshot>,
}

/// The only scenario format.
pub const FORMAT: u8 = 1;

impl Scenario {
    /// Parses `scenario.json` (strict: unknown keys, bad labels or messages are refused).
    pub fn parse(bytes: &[u8]) -> Result<Self, ContractError> {
        let input: ScenarioInput =
            serde_json::from_slice(bytes).map_err(|_| ContractError::BadFixture)?;
        if input.format != FORMAT {
            return Err(ContractError::BadFixture);
        }
        let now = input.now.0;
        let synthetic = input
            .synthetic
            .map(|s| -> Result<Snapshot, ContractError> {
                Ok(Snapshot {
                    generated_at: now,
                    installed: s.installed,
                    reports: s
                        .reports
                        .into_iter()
                        .map(report)
                        .collect::<Result<_, _>>()?,
                })
            })
            .transpose()?;
        Ok(Self { now, synthetic })
    }
}

fn report(r: ReportInput) -> Result<Report, ContractError> {
    Ok(Report {
        provider: r.provider,
        account: Account {
            key: AccountKey::from_canonical_home(r.account.home.as_bytes())?,
            label: r.account.label,
            source: r.account.source,
            primary: r.account.primary,
        },
        plan: r.plan,
        status: r.status,
        failure_kind: r.failure_kind,
        message: r.message,
        retry_at: r.retry_at.map(|t| t.0),
        fetched_at: r.fetched_at.map(|t| t.0),
        stale: r.stale,
        windows: r
            .windows
            .into_iter()
            .map(|w| Window {
                metric: w.metric,
                label: w.label,
                used_percent: w.used_percent,
                resets_at: w.resets_at.map(|t| t.0),
            })
            .collect(),
        billing: r.billing.map(|b| Billing {
            kind: b.kind,
            used_amount: b.used_amount,
            limit_amount: b.limit_amount,
            currency_code: b.currency_code,
            remaining_credits: b.remaining_credits,
            usd_value: b.usd_value,
        }),
    })
}
