//! hw-vault: the passphrase-encrypted chat folder (gocryptfs; plan §2.1, task 039; 1.x
//! core/vault.py, worker.py, termination.py and extpass_relay.py).
//!
//! The ciphertext is `$XDG_DATA_HOME/hearthwire/vault`, the open folder is mounted at
//! `$XDG_RUNTIME_DIR/hearthwire/vault`. Four rules shape this crate:
//!
//! - **No passphrase in this process.** gocryptfs runs the dialog itself; a new passphrase
//!   goes from the second dialog into gocryptfs through a pipe whose ends we only hand over.
//!   Nothing here reads a pipe (a source test in crate `hearthwire` pins that).
//! - **A killed helper still undoes its step.** The process the front end started (`front`)
//!   only starts this program again as the worker, which does the job and gets SIGTERM when
//!   the front dies. The worker looks at that between any two steps.
//! - **An open folder outlives us.** gocryptfs leaves a daemon behind once it mounted; a
//!   finished gocryptfs is only reaped, its group never signalled, and no orphan is adopted.
//! - **A mount counts only once the mount table shows it is ours** (`hw_desktop::vaultmount`,
//!   the one check of the workspace).
//!
//! A key slot is a second way in: a copy of the config whose master key is wrapped with a
//! random key that KDE Wallet keeps (slot.rs, wallet.rs). Rule one holds for that key too. The
//! app's keyring slot is the next slice: there every slot command replies `not-yet`, and so
//! does `destroy` while that slot's file is there.
#![forbid(unsafe_code)]

mod contract;
mod flow;
mod programs;
mod purge;
mod relay;
mod slot;
mod wallet;
mod walletcontract;
mod worker;

pub use flow::{Operation, run};
pub use relay::{RELAY_ARGUMENT, relay};
pub use worker::{WORKER_ARGUMENT, Worker, front, worker_of};

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from the
// key slots on.
use base64 as _;
use hw_sys as _;
use rustix as _;
use zeroize as _;

#[cfg(test)]
mod testkit;
#[cfg(test)]
mod testwallet;
