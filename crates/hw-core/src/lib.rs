//! hw-core: storage (0600/0700, `O_NOFOLLOW`, owner check, atomic rename), locking,
//! environment capture, discovery, strict JSON limits, time and the `Transport` trait
//! (plan §2.1).
//!
//! Task 034: an empty skeleton, except the `test-transport` marker.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use rustix as _;
use serde as _;
use serde_json as _;
use time as _;
use zeroize as _;

/// The fixture transport (plan §2.2). Compiled only with the `test-transport` feature,
/// which is off by default and in every release build.
#[cfg(feature = "test-transport")]
pub mod test_transport {
    /// A binary contains this text exactly when it was built with `test-transport`.
    /// The release checks (checks.sh `rust` step, CI) fail when they find it.
    pub const MARKER: &str = "hearthwire-test-transport-marker-v1";
    /// The test-only flag that will name the fixture directory.
    pub const FIXTURE_FLAG: &str = "--test-fixtures";
}
