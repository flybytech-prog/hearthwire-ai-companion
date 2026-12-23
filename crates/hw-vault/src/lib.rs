//! hw-vault: gocryptfs worker, process groups, pidfd, extpass relay and the key slots; spawning goes through hw-sys (plan §2.1).
//!
//! Task 034: an empty skeleton; the code comes in its own phase.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use base64 as _;
use hw_core as _;
use hw_sys as _;
use rustix as _;
use zeroize as _;
