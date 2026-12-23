//! hw-providers: One module per provider on a shared base (plan §2.1). Protected from 035 on (plan §4.3).
//!
//! Task 034: an empty skeleton; the code comes in its own phase.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use hw_contract as _;
use hw_core as _;
use hw_net as _;
use rusqlite as _;
use serde as _;
use serde_json as _;
