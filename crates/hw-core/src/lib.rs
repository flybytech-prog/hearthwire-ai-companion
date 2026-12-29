//! hw-core: storage (0600/0700, `O_NOFOLLOW`, owner check, atomic rename), locking,
//! environment capture, discovery, strict JSON limits, time and the `Transport` trait
//! (plan §2.1).
//!
//! Task 036: the foundations that 037-039 build on (plan §2.1, §2.5, revision 3). Each
//! OS-specific piece sits behind a small trait (`storage::Dirs`, `env::ShellRunner`,
//! `transport::Transport`); 2.0 has the Linux implementations only.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// a later phase on.
use time as _;

pub mod dirops;
pub mod discovery;
pub mod env;
pub mod foreign;
pub mod json;
pub mod keyring;
pub mod lock;
pub mod program;
pub mod secret;
pub mod storage;
pub mod tool;
pub mod transport;
pub mod url;

/// The fixture transport (plan §2.2). Compiled only with the `test-transport` feature,
/// which is off by default and in every release build.
#[cfg(feature = "test-transport")]
pub mod test_transport;
