//! hw-contract: Contract v3 types and serializer, the v2 compat serializer, the error
//! vocabulary and the provider catalog (plan §2.1, §2.4). Protected from 035 on (plan §4.3).
//!
//! No OS call anywhere in this crate (plan revision 3): no file system, clock, environment
//! or process. Callers pass paths as bytes and times as values.
#![forbid(unsafe_code)]

pub mod catalog;
pub mod fixture;
pub mod model;
pub mod num;
pub mod pyjson;
mod sha256;
pub mod time;
pub mod v2;
pub mod v3;
pub mod vocab;

use std::fmt;

/// The JSON value type the tests compare v3 output with (plan Q8a).
pub use serde_json::Value as JsonValue;

/// Parses JSON into a value (tests: v3 compares parsed values).
pub fn parse_json_value(bytes: &[u8]) -> Result<JsonValue, ContractError> {
    serde_json::from_slice(bytes).map_err(|_| ContractError::BadJson)
}

/// The catalog payload of `--catalog` (1.x `catalog_snapshot()`): a v2 snapshot with no
/// provider and no installed id.
pub fn catalog_snapshot(now: time::Timestamp) -> v2::SnapshotV2 {
    v2::SnapshotV2::from_model(&model::Snapshot {
        generated_at: now,
        installed: Vec::new(),
        reports: Vec::new(),
    })
}

/// A contract error. Its sentence is fixed: it never quotes the input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractError {
    /// A label is empty, too long or has a control character.
    BadLabel,
    /// A label has an `@` (plan §2.4: never an email).
    EmailInLabel,
    /// A home path is empty or has a NUL byte.
    BadHomePath,
    /// Not JSON of the expected shape.
    BadJson,
    /// A test-transport scenario file is not valid.
    BadFixture,
    /// The serializer failed.
    Serialize,
    /// A schema rule failed (the name of the rule, a fixed word).
    Invalid(&'static str),
}

impl ContractError {
    /// The fixed sentence.
    pub fn sentence(&self) -> &'static str {
        match self {
            Self::BadLabel => "label is empty, too long or has a control character",
            Self::EmailInLabel => "label looks like an email address",
            Self::BadHomePath => "home path is empty or has a NUL byte",
            Self::BadJson => "not JSON of the expected shape",
            Self::BadFixture => "test-transport scenario file is not valid",
            Self::Serialize => "snapshot could not be serialized",
            Self::Invalid(_) => "snapshot breaks a schema rule",
        }
    }
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(rule) => write!(f, "{}: {rule}", self.sentence()),
            _ => f.write_str(self.sentence()),
        }
    }
}

impl std::error::Error for ContractError {}
