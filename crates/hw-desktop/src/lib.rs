//! hw-desktop: the desktop commands (plan §2.1; task 038): usage history, settings backup,
//! app and applet configuration, install info, port owner, dropped files, the http list,
//! saved prompts, web data folders, the Omarchy setup, the Agents-panel records and the bar
//! file.
//!
//! Every file and reply is 1.3.x's (`src/hearthwire/core/`), so either version reads what
//! the other wrote. Nothing here uses the network, and nothing prints: a command returns
//! its reply (`json::J`) or a fixed refusal code (`base::Fail`). What depends on the
//! operating system (the clock, tools, `/proc`, install and Omarchy paths) comes in through
//! `base::Sys` and each module's own places, Linux only for now (plan revision 3).
#![forbid(unsafe_code)]

pub mod agentspanel;
pub mod backuprules;
pub mod base;
pub mod config;
pub mod dropped;
pub mod frontend;
pub mod hash;
pub mod httpwarned;
pub mod installinfo;
pub mod json;
pub mod mountinfo;
pub mod omarchysetup;
pub mod portowner;
pub mod prompts;
pub mod settingsbackup;
pub mod unitables;
pub mod usagehistory;
pub mod vaultmount;
pub mod webdata;

#[cfg(test)]
mod testkit;
