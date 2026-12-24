//! The shared provider base (028 R4): provider meta from the catalog, `classify_status`,
//! `json_object`, `ok_usage`, `clamp_percent`, the transport-class to `failure_kind`
//! mapping, and the fixed-sentence constructors.
//!
//! Every message comes from `hw_contract::vocab`: `msg` takes a sentence that must be in
//! `SENTENCES` (a source scan in crates/hearthwire/tests/messages.rs checks every literal
//! passed to it), the two templates carry only a status number. Server text never reaches
//! a reading.

use hw_contract::catalog::{MetricId, ProviderId};
use hw_contract::model::{Account, Billing, BillingKind, Label, Report, Window};
use hw_contract::num::Number;
use hw_contract::time::Timestamp;
use hw_contract::vocab::{FailureKind, Message, Status};
use hw_core::transport::{Class, NetError, Reply};
use serde_json::{Map, Value};

/// A provider's catalog meta (1.x `ProviderMeta`: id, display name, icon from the catalog).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub id: ProviderId,
}

impl Meta {
    pub fn of(id: ProviderId) -> Self {
        Self { id }
    }

    /// The catalog display name ("Claude Code").
    pub fn display(self) -> &'static str {
        self.id.entry().display_name
    }
}

/// A sentence of the vocabulary (`None` for anything else; never server text).
pub fn msg(sentence: &'static str) -> Option<Message> {
    let m = Message::fixed(sentence);
    debug_assert!(m.is_some(), "not a vocabulary sentence");
    m
}

/// What one provider check found, before the account is attached (1.x `ProviderUsage`).
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub status: Status,
    pub failure_kind: Option<FailureKind>,
    pub message: Option<Message>,
    pub retry_at: Option<Timestamp>,
    /// When the shown numbers were measured.
    pub fetched_at: Option<Timestamp>,
    /// The last good numbers kept past a failed check (v3).
    pub stale: bool,
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    pub billing: Option<Billing>,
}

impl Reading {
    fn failure(status: Status, kind: Option<FailureKind>, message: Option<Message>) -> Self {
        Self {
            status,
            failure_kind: kind,
            message,
            retry_at: None,
            fetched_at: None,
            stale: false,
            plan: None,
            windows: Vec::new(),
            billing: None,
        }
    }

    /// 1.x `unauthenticated`.
    pub fn unauthenticated(sentence: &'static str) -> Self {
        Self::failure(
            Status::Unauthenticated,
            Some(FailureKind::Authentication),
            msg(sentence),
        )
    }

    /// Read-only (plan Q4, 037 decision 5): the sign-in lapsed (its expiry passed, or the
    /// server refused the token) and Hearthwire does not refresh it: refresh is off, or a
    /// refresh was skipped (no safe lock). Always the one `PAUSED` sentence (037
    /// decision 6).
    pub fn paused() -> Self {
        Self::failure(
            Status::Paused,
            Some(FailureKind::Authentication),
            Some(Message::paused()),
        )
    }

    /// 1.x `errored`.
    pub fn errored(sentence: &'static str, kind: FailureKind) -> Self {
        Self::failure(Status::Error, Some(kind), msg(sentence))
    }

    /// An error with a template message (`<who> usage request failed (<status>).`).
    pub fn errored_with(message: Option<Message>, kind: Option<FailureKind>) -> Self {
        Self::failure(Status::Error, kind, message)
    }

    /// 1.x `rate_limited`.
    pub fn rate_limited(sentence: &'static str, retry_at: Timestamp) -> Self {
        let mut r = Self::failure(
            Status::RateLimited,
            Some(FailureKind::RateLimited),
            msg(sentence),
        );
        r.retry_at = Some(retry_at);
        r
    }

    /// A provider 2.0 does not have yet (037a: Cursor, Antigravity, Copilot, Devin,
    /// Grok). There is no vocabulary sentence for it (hw-contract is read-only in 037), so
    /// it is an `error` with no failure kind and no message; the CLI adds one fixed stderr
    /// line.
    pub fn not_implemented() -> Self {
        Self::failure(Status::Error, None, None)
    }

    /// 1.x `ok_usage`: a good reading measured `now`.
    pub fn ok_usage(
        plan: Option<String>,
        windows: Vec<Window>,
        billing: Option<Billing>,
        now: Timestamp,
    ) -> Self {
        Self {
            status: Status::Ok,
            failure_kind: None,
            message: None,
            retry_at: None,
            fetched_at: Some(now),
            stale: false,
            plan,
            windows,
            billing,
        }
    }

    pub fn is_ok(&self) -> bool {
        self.status == Status::Ok
    }

    /// The report for `account` of `provider`.
    pub fn into_report(self, provider: ProviderId, account: Account) -> Report {
        Report {
            provider,
            account,
            plan: self.plan,
            status: self.status,
            failure_kind: self.failure_kind,
            message: self.message,
            retry_at: self.retry_at,
            fetched_at: self.fetched_at,
            stale: self.stale,
            windows: self.windows,
            billing: self.billing,
        }
    }
}

/// What an HTTP status means for a usage read (028 R4 `classify_status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusClass {
    /// 2xx.
    Success,
    /// 401 or 403: the token was refused.
    Rejected,
    /// 429.
    RateLimited,
    /// 5xx.
    Server,
    /// Any other status.
    Other,
}

pub fn classify_status(status: u16) -> StatusClass {
    match status {
        200..=299 => StatusClass::Success,
        401 | 403 => StatusClass::Rejected,
        429 => StatusClass::RateLimited,
        500..=599 => StatusClass::Server,
        _ => StatusClass::Other,
    }
}

/// 1.x `response.json()` + `isinstance(data, dict)`: the strict JSON object of a reply
/// (any status), or `None`.
pub fn json_object(reply: &Reply) -> Option<Map<String, Value>> {
    hw_core::json::parse_object(reply.body.expose(), hw_core::json::Limits::DEFAULT).ok()
}

/// One rule for every provider (028 B7): a percentage clamped to 0..=100. As 1.x
/// `min(max(used, 0), 100)` on a float: below 0 it is the int `0`, above 100 the int
/// `100`, else the float itself (v2 prints `0`/`100` vs `42.0` as 1.x did).
pub fn clamp_percent(used: f64) -> Number {
    if used < 0.0 {
        Number::Int(0)
    } else if used > 100.0 {
        Number::Int(100)
    } else {
        Number::Float(used)
    }
}

/// A usage window with a fixed caption (`None` only if the caption breaks the label rule,
/// which a test rules out for every caption).
pub fn window(
    metric: MetricId,
    caption: &'static str,
    used: f64,
    resets_at: Option<Timestamp>,
) -> Option<Window> {
    Some(Window {
        metric,
        label: Label::new(caption).ok()?,
        used_percent: clamp_percent(used),
        resets_at,
    })
}

/// 1.x `BillingUsage.bounded_spend` / `unbounded_spend` in USD.
pub fn spend(used: f64, limit: Option<f64>) -> Billing {
    Billing {
        kind: if limit.is_some() {
            BillingKind::BoundedSpend
        } else {
            BillingKind::UnboundedSpend
        },
        used_amount: Number::float(used),
        limit_amount: limit.and_then(Number::float),
        currency_code: Some("USD".to_owned()),
        remaining_credits: None,
        usd_value: None,
    }
}

/// The fixed sentences one provider uses for transport failures.
#[derive(Debug, Clone, Copy)]
pub struct NetWords {
    /// The template subject (`Claude`).
    pub who: &'static str,
    /// "<who> could not be reached."
    pub unreachable: &'static str,
    /// "<who> returned unreadable usage data."
    pub unreadable: &'static str,
}

/// A failed request (no answer, or an answer refused before use) as a reading, by the
/// 036 class table (`hw_core::transport` module docs):
/// - `Transport`, `CutShort`: `transient` ("could not be reached", as 1.x for any
///   exception from the HTTP call);
/// - `Invalid` (bad reply, body over the cap): `invalid_response` ("unreadable");
/// - `Status` (a 3xx, never followed): `error` with no failure kind and the status
///   template;
/// - `Refused` (never left this computer: a configuration refusal): `error` with no
///   failure kind, "could not be reached".
pub fn net_failure(words: NetWords, e: NetError) -> Reading {
    match e.class() {
        Class::Transport | Class::CutShort => {
            Reading::errored(words.unreachable, FailureKind::Transient)
        }
        Class::Invalid => Reading::errored(words.unreadable, FailureKind::InvalidResponse),
        Class::Status => {
            let code = match e {
                NetError::Redirect(c) | NetError::Status(c) => c,
                _ => 0,
            };
            Reading::errored_with(Message::usage_request_failed(words.who, code), None)
        }
        Class::Refused => Reading::errored_with(msg(words.unreachable), None),
    }
}

/// A non-2xx usage answer that is not 401/403/429 (1.x: 5xx transient, else
/// invalid_response, with the status template).
pub fn status_failure(words: NetWords, status: u16) -> Reading {
    Reading::errored_with(
        Message::usage_request_failed(words.who, status),
        Some(if status >= 500 {
            FailureKind::Transient
        } else {
            FailureKind::InvalidResponse
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hw_core::secret::Secret;

    #[test]
    fn clamp_keeps_the_1x_number_kinds() {
        assert_eq!(clamp_percent(42.0), Number::Float(42.0));
        assert_eq!(clamp_percent(130.5), Number::Int(100));
        assert_eq!(clamp_percent(-4.0), Number::Int(0));
        assert_eq!(clamp_percent(100.0), Number::Float(100.0));
        assert_eq!(clamp_percent(0.0), Number::Float(0.0));
        assert_eq!(clamp_percent(99.5), Number::Float(99.5));
    }

    #[test]
    fn status_classes() {
        assert_eq!(classify_status(200), StatusClass::Success);
        assert_eq!(classify_status(204), StatusClass::Success);
        assert_eq!(classify_status(401), StatusClass::Rejected);
        assert_eq!(classify_status(403), StatusClass::Rejected);
        assert_eq!(classify_status(429), StatusClass::RateLimited);
        assert_eq!(classify_status(503), StatusClass::Server);
        assert_eq!(classify_status(404), StatusClass::Other);
    }

    /// The 036 class table, pinned: transport and cut short are transient, invalid is
    /// invalid_response, a redirect and a refusal carry no failure kind.
    #[test]
    fn transport_classes_map_to_failure_kinds() {
        const W: NetWords = NetWords {
            who: "Claude",
            unreachable: "Claude could not be reached.",
            unreadable: "Claude returned unreadable usage data.",
        };
        let k = |e| {
            let r = net_failure(W, e);
            (
                r.status,
                r.failure_kind,
                r.message.map(|m| m.as_str().to_owned()),
            )
        };
        let reach = Some("Claude could not be reached.".to_owned());
        assert_eq!(
            k(NetError::Transport),
            (Status::Error, Some(FailureKind::Transient), reach.clone())
        );
        assert_eq!(
            k(NetError::CutShort),
            (Status::Error, Some(FailureKind::Transient), reach.clone())
        );
        assert_eq!(
            k(NetError::TooLarge),
            (
                Status::Error,
                Some(FailureKind::InvalidResponse),
                Some("Claude returned unreadable usage data.".to_owned())
            )
        );
        assert_eq!(k(NetError::Invalid).1, Some(FailureKind::InvalidResponse));
        assert_eq!(
            k(NetError::Redirect(302)),
            (
                Status::Error,
                None,
                Some("Claude usage request failed (302).".to_owned())
            )
        );
        assert_eq!(k(NetError::HostNotAllowed), (Status::Error, None, reach));
        assert_eq!(
            status_failure(W, 503).failure_kind,
            Some(FailureKind::Transient)
        );
        assert_eq!(
            status_failure(W, 404).failure_kind,
            Some(FailureKind::InvalidResponse)
        );
        let r = Reply {
            status: 200,
            headers: vec![],
            body: Secret::new(b"[1]".to_vec()),
        };
        assert!(json_object(&r).is_none());
    }
}
