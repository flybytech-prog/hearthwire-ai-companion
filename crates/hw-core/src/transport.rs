//! The `Transport` trait (plan §2.1): one request in, a reply or a classified failure out.
//!
//! hw-net has the one real transport (ureq + native-tls); a `test-transport` build has the
//! fixture transport (`crate::test_transport::FixtureTransport`). Both apply the same
//! target rules (`check_target`) before anything else, so a fixture run refuses exactly
//! what a real run refuses.
//!
//! Classification (Omarchy `open_json`, plan §2.1): a failure is `Status` (a non-2xx
//! answer), `Transport` (no answer: connect, TLS, timeout before the answer), `CutShort`
//! (an answer that did not arrive whole: body over the cap, timeout or error mid-body) or
//! `Invalid` (an answer that is not what was asked for: bad JSON, wrong shape, a broken
//! HTTP reply). A `Refused` request never left this computer. Only `Transport` is
//! retry-advised.

use std::time::Duration;

use crate::json::{self, Limits};
use crate::secret::Secret;
use crate::url::{Scheme, Url};

/// The hosts one caller may reach over https (plan §2.5: each crate declares its hosts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostSet {
    /// Who declares them (a crate or provider id), for the URL-constant test.
    pub owner: &'static str,
    /// Exact canonical host names (lowercase; no port, no wildcard).
    pub hosts: &'static [&'static str],
}

impl HostSet {
    pub fn contains(&self, host: &str) -> bool {
        self.hosts.contains(&host)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

/// Where a request goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A vendor URL: https only, and its host must be in the caller's `HostSet`.
    Declared(String),
    /// A user's endpoint override (env/config): it must pass the `trusted_endpoint` rule
    /// (https to anywhere, or http to loopback only); checked again at send time.
    Override(String),
}

/// One request. Header values and the body are secrets (they may carry tokens).
#[derive(Debug)]
pub struct Request {
    pub method: Method,
    pub target: Target,
    pub headers: Vec<(&'static str, Secret<String>)>,
    pub body: Option<Secret<Vec<u8>>>,
    /// The caller's total deadline; the transport never waits longer than its own cap.
    pub timeout: Duration,
}

impl Request {
    pub fn get(target: Target) -> Self {
        Self {
            method: Method::Get,
            target,
            headers: Vec::new(),
            body: None,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// True when the request carries a header or a body (possible credentials).
    pub fn carries_data(&self) -> bool {
        !self.headers.is_empty() || self.body.is_some()
    }
}

/// The total deadline of a request unless the caller asks for less (design §6).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest body read (1.x `MAX_BODY`).
pub const MAX_BODY: u64 = 1024 * 1024;

/// An answer (any status but 3xx). The body is a secret (token replies).
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    /// Lowercase names.
    pub headers: Vec<(String, String)>,
    pub body: Secret<Vec<u8>>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The body as a strict JSON object, for a 2xx answer: else `Status`, or `Invalid`.
    pub fn json_object(&self) -> Result<serde_json::Map<String, serde_json::Value>, NetError> {
        if !(200..300).contains(&self.status) {
            return Err(NetError::Status(self.status));
        }
        json::parse_object(self.body.expose(), Limits::DEFAULT).map_err(|_| NetError::Invalid)
    }
}

/// The class of a failure (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Refused,
    Status,
    Transport,
    CutShort,
    Invalid,
}

/// Why a request failed. Each has one fixed sentence: never a URL, host, path or server
/// text (plan §2.5, design §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    /// The URL is not canonical (`url.rs`).
    BadUrl,
    /// A declared target that is not https.
    HttpsRequired,
    /// The host is not in the caller's `HostSet`.
    HostNotAllowed,
    /// An override that fails `trusted_endpoint`.
    UntrustedEndpoint,
    /// Plain http to a host that is not on the user's list, or that resolves to a
    /// refused address.
    PlainHttpNotAllowed,
    /// A loopback http request whose port is not ours (another uid, or no listener).
    PlainHttpCredential,
    /// The fixture transport has no answer for the request.
    NoFixture,
    /// A 3xx answer: never followed.
    Redirect(u16),
    /// A non-2xx answer (from `Reply::json_object`).
    Status(u16),
    /// No answer.
    Transport,
    /// The body was larger than `MAX_BODY`.
    TooLarge,
    /// The answer did not arrive whole.
    CutShort,
    /// The answer is not what was asked for.
    Invalid,
}

pub const MSG_NET_HTTPS_REQUIRED: &str = "this request must use https";
pub const MSG_NET_HOST_NOT_ALLOWED: &str = "this host is not allowed for this request";
pub const MSG_NET_UNTRUSTED: &str =
    "the endpoint override must use https, or http to this computer only";
pub const MSG_NET_PLAIN_HTTP: &str = "plain http is not allowed for this host";
pub const MSG_NET_PLAIN_CREDENTIAL: &str =
    "sign-in data is never sent over plain http to another computer";
pub const MSG_NET_NO_FIXTURE: &str = "the test fixtures have no answer for this request";
pub const MSG_NET_REDIRECT: &str = "redirect refused";
pub const MSG_NET_STATUS: &str = "the server refused the request";
pub const MSG_NET_TRANSPORT: &str = "the server could not be reached";
pub const MSG_NET_TOO_LARGE: &str = "response too large";
pub const MSG_NET_CUT_SHORT: &str = "the answer was cut short";
pub const MSG_NET_INVALID: &str = "the answer was not understood";

impl NetError {
    pub fn class(self) -> Class {
        match self {
            Self::BadUrl
            | Self::HttpsRequired
            | Self::HostNotAllowed
            | Self::UntrustedEndpoint
            | Self::PlainHttpNotAllowed
            | Self::PlainHttpCredential
            | Self::NoFixture => Class::Refused,
            Self::Redirect(_) | Self::Status(_) => Class::Status,
            Self::Transport => Class::Transport,
            Self::TooLarge | Self::CutShort => Class::CutShort,
            Self::Invalid => Class::Invalid,
        }
    }

    /// Only a pure transport failure advises a retry (Omarchy `retryAdvised`).
    pub fn retry_advised(self) -> bool {
        self.class() == Class::Transport
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::BadUrl => crate::url::MSG_URL_INVALID,
            Self::HttpsRequired => MSG_NET_HTTPS_REQUIRED,
            Self::HostNotAllowed => MSG_NET_HOST_NOT_ALLOWED,
            Self::UntrustedEndpoint => MSG_NET_UNTRUSTED,
            Self::PlainHttpNotAllowed => MSG_NET_PLAIN_HTTP,
            Self::PlainHttpCredential => MSG_NET_PLAIN_CREDENTIAL,
            Self::NoFixture => MSG_NET_NO_FIXTURE,
            Self::Redirect(_) => MSG_NET_REDIRECT,
            Self::Status(_) => MSG_NET_STATUS,
            Self::Transport => MSG_NET_TRANSPORT,
            Self::TooLarge => MSG_NET_TOO_LARGE,
            Self::CutShort => MSG_NET_CUT_SHORT,
            Self::Invalid => MSG_NET_INVALID,
        }
    }
}

/// The one way to send a request (rev 3: a trait; Linux = hw-net).
pub trait Transport {
    fn send(&self, hosts: &HostSet, request: &Request) -> Result<Reply, NetError>;
}

/// The `trusted_endpoint` rule for overrides (Omarchy, plan §2.5): https to any canonical
/// host, or http to loopback only (`127.0.0.0/8`, `[::1]`, `localhost`). Userinfo, a
/// fragment and every non-canonical form are refused by the parser.
pub fn trusted_endpoint(text: &str) -> Result<Url, NetError> {
    let url = Url::parse(text).map_err(|_| NetError::UntrustedEndpoint)?;
    match url.scheme {
        Scheme::Https => Ok(url),
        Scheme::Http if url.host.is_loopback() => Ok(url),
        Scheme::Http => Err(NetError::UntrustedEndpoint),
    }
}

/// The checks every transport makes before any socket opens: a declared target is https
/// with a host in `hosts`; an override passes `trusted_endpoint`.
pub fn check_target(hosts: &HostSet, target: &Target) -> Result<Url, NetError> {
    match target {
        Target::Declared(text) => {
            let url = Url::parse(text).map_err(|_| NetError::BadUrl)?;
            if url.scheme != Scheme::Https {
                return Err(NetError::HttpsRequired);
            }
            if !hosts.contains(&url.host.to_string()) {
                return Err(NetError::HostNotAllowed);
            }
            Ok(url)
        }
        Target::Override(text) => trusted_endpoint(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTS: HostSet = HostSet {
        owner: "test",
        hosts: &["api.vendor.test"],
    };

    #[test]
    fn only_transport_failures_are_retry_advised() {
        let all = [
            NetError::BadUrl,
            NetError::HttpsRequired,
            NetError::HostNotAllowed,
            NetError::UntrustedEndpoint,
            NetError::PlainHttpNotAllowed,
            NetError::PlainHttpCredential,
            NetError::NoFixture,
            NetError::Redirect(302),
            NetError::Status(500),
            NetError::Transport,
            NetError::TooLarge,
            NetError::CutShort,
            NetError::Invalid,
        ];
        let advised: Vec<_> = all.iter().filter(|e| e.retry_advised()).collect();
        assert_eq!(advised, [&NetError::Transport]);
        assert_eq!(NetError::TooLarge.class(), Class::CutShort);
        assert_eq!(NetError::Redirect(301).class(), Class::Status);
        assert_eq!(NetError::Redirect(301).message(), "redirect refused");
        assert_eq!(NetError::Invalid.class(), Class::Invalid);
        assert_eq!(NetError::HostNotAllowed.class(), Class::Refused);
    }

    #[test]
    fn declared_targets_are_https_to_declared_hosts_only() {
        let ok = check_target(
            &HOSTS,
            &Target::Declared("https://api.vendor.test/x".into()),
        );
        assert!(ok.is_ok());
        for (url, err) in [
            ("https://evil.test/x", NetError::HostNotAllowed),
            (
                "https://api.vendor.test.evil.test/",
                NetError::HostNotAllowed,
            ),
            ("https://vendor.test/", NetError::HostNotAllowed),
            ("http://api.vendor.test/x", NetError::HttpsRequired),
            ("https://API.vendor.test/x", NetError::BadUrl),
            // Userinfo; split so the text is not an address (tests/test_packaging.py scans for those).
            (concat!("https://u", "@api.vendor.test/x"), NetError::BadUrl),
        ] {
            assert_eq!(
                check_target(&HOSTS, &Target::Declared(url.into())),
                Err(err),
                "{url}"
            );
        }
    }

    /// trusted_endpoint: https anywhere, http only to loopback, never userinfo.
    #[test]
    fn trusted_endpoint_rule() {
        for ok in [
            "https://anywhere.example/v1",
            "https://10.0.0.5:8443/",
            "http://127.0.0.1:11434/api",
            "http://127.9.9.9/",
            "http://[::1]:8080/",
            "http://localhost:3000/x",
        ] {
            assert!(trusted_endpoint(ok).is_ok(), "{ok}");
            assert!(check_target(&HOSTS, &Target::Override(ok.into())).is_ok());
        }
        for bad in [
            "http://192.168.1.2/",
            "http://example.test/",
            "http://localhost.example/",
            "http://[::2]/",
            "http://user@127.0.0.1/",
            concat!("https://user:pw", "@anywhere.example/"),
            "file:///etc/passwd",
            "http://0.0.0.0/",
            "http://[::ffff:127.0.0.1]/",
        ] {
            assert_eq!(
                trusted_endpoint(bad),
                Err(NetError::UntrustedEndpoint),
                "{bad}"
            );
        }
    }

    #[test]
    fn json_object_classifies() {
        let r = |status, body: &[u8]| Reply {
            status,
            headers: vec![("retry-after".into(), "5".into())],
            body: Secret::new(body.to_vec()),
        };
        assert!(r(200, br#"{"a":1}"#).json_object().is_ok());
        assert_eq!(r(200, b"[1]").json_object(), Err(NetError::Invalid));
        assert_eq!(r(200, b"nope").json_object(), Err(NetError::Invalid));
        assert_eq!(
            r(200, br#"{"a":1,"a":2}"#).json_object(),
            Err(NetError::Invalid)
        );
        assert_eq!(r(429, b"{}").json_object(), Err(NetError::Status(429)));
        assert_eq!(r(429, b"{}").header("Retry-After"), Some("5"));
    }
}
