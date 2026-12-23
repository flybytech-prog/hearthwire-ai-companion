//! hw-net: The one real `Transport`: HTTPS via ureq + native-tls on the system OpenSSL (Q3 = B), no proxy, no redirects, https only, body cap, per-caller host allowlist (plan §2.1, §2.5).
//!
//! Task 034: an empty skeleton; the code comes in its own phase.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use hw_core as _;
use native_tls as _;
use ureq as _;
