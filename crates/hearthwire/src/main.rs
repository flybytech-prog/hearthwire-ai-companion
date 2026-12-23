//! hearthwire: the 2.0 helper CLI (plan §2.1, §2.2).
//!
//! Task 034: a skeleton. Every call gets one fixed line on stderr and exit status 2.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use hw_contract as _;
use hw_core as _;
use hw_desktop as _;
use hw_net as _;
use hw_providers as _;
use hw_update as _;
use hw_vault as _;

/// The one line the skeleton prints (stderr carries fixed sentences only, plan §2.5).
const NOT_YET: &str = "hearthwire: not yet implemented";

fn main() {
    #[cfg(feature = "test-transport")]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(hw_core::test_transport::FIXTURE_FLAG))
    {
        eprintln!("{}: {NOT_YET}", hw_core::test_transport::MARKER);
        std::process::exit(2);
    }
    eprintln!("{NOT_YET}");
    std::process::exit(2);
}
