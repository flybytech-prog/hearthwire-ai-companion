//! hw-contract: Contract v3 types and serializer, the v2 compat serializer, the error vocabulary and the provider catalog (plan §2.1, §2.4). Protected from 035 on (plan §4.3).
//!
//! Task 034: an empty skeleton; the code comes in its own phase.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use serde as _;
use serde_json as _;
