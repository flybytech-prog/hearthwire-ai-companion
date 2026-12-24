//! hw-net: the one real `Transport` (plan §2.1, §2.5): HTTPS via ureq + native-tls on the
//! system OpenSSL (Q3 = B), no proxy, no redirects, https only, a body cap and a total
//! deadline, the per-caller host allowlist (`hw_core::transport::check_target`), and the
//! user's plain-http allowlist (design-http-allowlist.md rev 2).
#![forbid(unsafe_code)]

pub mod allow;
pub mod client;
pub mod portowner;

pub use allow::{AllowError, HttpAllow};
pub use client::{HttpSpec, HttpsTransport, get_http, loopback_http};

// native-tls is ureq's TLS backend here; named so that its version floor stays ours.
use native_tls as _;
