//! hw-net: the one real `Transport` (plan §2.1, §2.5): HTTPS via ureq + native-tls on the
//! system OpenSSL (Q3 = B), no proxy, no redirects, https only, a body cap and a total
//! deadline, and the per-caller host allowlist (`hw_core::transport::check_target`). Plain
//! http does not exist here: local models are asked by the chat page, not by the helper.
#![forbid(unsafe_code)]

pub mod client;

pub use client::HttpsTransport;

// native-tls is ureq's TLS backend here; named so that its version floor stays ours.
use native_tls as _;
