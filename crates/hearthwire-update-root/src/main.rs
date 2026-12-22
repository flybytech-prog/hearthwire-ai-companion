//! hearthwire-update-root: the pkexec root program (plan §2.1, 027). It depends on
//! hw-update's verify module and std only: no TLS, no serde.
//!
//! Task 034: a skeleton. It refuses every call with a fixed line and exit status 2.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use hw_update as _;

fn main() {
    eprintln!("hearthwire-update-root: not yet implemented");
    std::process::exit(2);
}
