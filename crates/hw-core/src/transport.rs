//! The `Transport` trait (plan §2.1): one request in, a reply or a classified failure out.
//!
//! hw-net has the one real transport (ureq + native-tls); a `test-transport` build has the
//! fixture transport (`crate::test_transport::FixtureTransport`). Both apply the same
//! target rules (`check_target`) before anything else, so a fixture run refuses exactly
//! what a real run refuses.
//!
//! Classification (Omarchy `open_json`, plan §2.1): a failure is `Status` (a non-2xx
//! answer), `Transport` (no answer: connect, TLS, timeout before the answer), `CutShort`
//! (an answer that did not arrive whole: timeout or error mid-body) or `Invalid` (an
//! answer we do not accept: bad JSON, wrong shape, a broken HTTP reply, a body over the
//! cap). A `Refused` request never left this computer. Only `Transport` is
//! retry-advised.
//!
//! `Class` → v3 `failure_kind` (fixed here so 037 does not guess; design §7):
//!
//! | Class | `failure_kind` |
//! |---|---|
//! | `Refused` | null (`status: "error"`, a configuration refusal) |
//! | `Status` | by code, in 037: 401/403 `authentication`, 429 `rate_limited`, a 3xx (`Redirect`) null with `error` (a refresh POST: 1.x's "token refresh failed", `transient`), 5xx `transient`, other codes `invalid_response` (1.x) |
//! | `Transport` | `transient` |
//! | `CutShort` | `transient` (a refresh POST: "maybe used", re-read the credential under the lock before any retry) |
//! | `Invalid` | `invalid_response` (this includes `TooLarge`) |
//!
//! Deadlines (design §6, 036 manager decisions): a request waits at most `DEFAULT_TIMEOUT`
//! (10 s); a token-refresh POST (`Purpose::TokenRefresh`) may declare up to
//! `REFRESH_TIMEOUT_CAP` (20 s). A longer wait is refused before any socket opens.
//!
//! Reply headers: only the names the request lists in `keep_headers` are kept, never
//! `Set-Cookie`, and `Reply`'s `Debug` shows header names only.

use std::time::Duration;

use crate::json::{self, Limits};
use crate::secret::Secret;
use crate::url::{Scheme, Url};

/// The hosts one caller may reach over https (plan §2.5: each crate declares its hosts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostSet {
    /// Who declares them (a crate or provider id), for the URL-constant test.
    pub owner: &'static str,
    /// Exact canonical host names (lowercase, no wildcard). A bare name means port 443
    /// only; `name:port` declares that one port instead (audit L3).
    pub hosts: &'static [&'static str],
}

/// An entry's host and its declared port (`None` = 443 only).
fn split_entry(entry: &str) -> (&str, Option<&str>) {
    if entry.starts_with('[') {
        return match entry.find("]:") {
            Some(i) => (&entry[..=i], Some(&entry[i + 2..])),
            None => (entry, None),
        };
    }
    match entry.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (entry, None),
    }
}

impl HostSet {
    /// True when an entry names `host` (any port): the URL-constant scan.
    pub fn contains(&self, host: &str) -> bool {
        self.hosts.iter().any(|e| split_entry(e).0 == host)
    }

    /// True when `host` may be reached on `port`: 443 for a bare entry, else exactly the
    /// declared port.
    pub fn allows(&self, host: &str, port: u16) -> bool {
        self.hosts.iter().any(|e| match split_entry(e) {
            (h, None) => h == host && port == 443,
            (h, Some(p)) => h == host && p.parse::<u16>() == Ok(port),
        })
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

/// What a request is for: it sets the longest deadline it may declare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Usage and other reads: at most `DEFAULT_TIMEOUT`.
    Usage,
    /// A token-refresh POST: at most `REFRESH_TIMEOUT_CAP` (a refresh cut off by a short
    /// deadline may have spent a rotating refresh token).
    TokenRefresh,
}

impl Purpose {
    /// The longest total deadline a request of this purpose may declare.
    pub fn cap(self) -> Duration {
        match self {
            Self::Usage => DEFAULT_TIMEOUT,
            Self::TokenRefresh => REFRESH_TIMEOUT_CAP,
        }
    }
}

/// One request. Header values and the body are secrets (they may carry tokens).
#[derive(Debug)]
pub struct Request {
    pub method: Method,
    pub target: Target,
    pub headers: Vec<(&'static str, Secret<String>)>,
    pub body: Option<Secret<Vec<u8>>>,
    /// The caller's total deadline: at most `purpose.cap()`, else the request is refused.
    pub timeout: Duration,
    pub purpose: Purpose,
    /// The reply headers the caller needs (lowercase names); all others are dropped.
    pub keep_headers: &'static [&'static str],
}

impl Request {
    pub fn get(target: Target) -> Self {
        Self {
            method: Method::Get,
            target,
            headers: Vec::new(),
            body: None,
            timeout: DEFAULT_TIMEOUT,
            purpose: Purpose::Usage,
            keep_headers: &[],
        }
    }

    /// A token-refresh POST with its declared deadline (at most `REFRESH_TIMEOUT_CAP`).
    pub fn refresh_post(target: Target, body: Secret<Vec<u8>>, timeout: Duration) -> Self {
        Self {
            method: Method::Post,
            target,
            headers: Vec::new(),
            body: Some(body),
            timeout,
            purpose: Purpose::TokenRefresh,
            keep_headers: &[],
        }
    }

    /// True when the request carries a header, a body or a query string (possible
    /// credentials: a `?key=` style API puts its key in the URL; 036 audit N1). A target
    /// that does not parse counts as carrying data (fail closed).
    pub fn carries_data(&self) -> bool {
        !self.headers.is_empty() || self.body.is_some() || self.target_has_query()
    }

    fn target_has_query(&self) -> bool {
        match &self.target {
            Target::Declared(t) | Target::Override(t) => {
                Url::parse(t).map_or(true, |u| u.query.is_some())
            }
        }
    }
}

/// The total deadline of a request unless the caller asks for less (design §6).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest deadline a token-refresh POST may declare (1.x `TOTAL_DEADLINE`).
pub const REFRESH_TIMEOUT_CAP: Duration = Duration::from_secs(20);
/// Reply headers never kept, even when asked for.
pub const NEVER_KEPT: [&str; 2] = ["set-cookie", "set-cookie2"];
/// The largest body read (1.x `MAX_BODY`).
pub const MAX_BODY: u64 = 1024 * 1024;

/// An answer (any status but 3xx). The body is a secret (token replies).
pub struct Reply {
    pub status: u16,
    /// Lowercase names; only those of `Request::keep_headers` (`kept_headers`).
    pub headers: Vec<(String, String)>,
    pub body: Secret<Vec<u8>>,
}

/// Header names only: a value (a vendor session header, ...) is never printed.
impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("Reply")
            .field("status", &self.status)
            .field("headers", &names)
            .field("body", &self.body)
            .finish()
    }
}

/// The reply headers `request` keeps (its `keep_headers`, never `NEVER_KEPT`), with
/// lowercase names. Both transports use this.
pub fn kept_headers<'a>(
    request: &Request,
    all: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<(String, String)> {
    all.into_iter()
        .filter_map(|(k, v)| {
            let k = k.to_ascii_lowercase();
            (request.keep_headers.contains(&k.as_str()) && !NEVER_KEPT.contains(&k.as_str()))
                .then(|| (k, v.to_owned()))
        })
        .collect()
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
    /// A loopback http request with sign-in data whose port is not ours (another uid,
    /// or no listener).
    PlainHttpCredential,
    /// The request declared a longer deadline than its purpose allows.
    DeadlineTooLong,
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
pub const MSG_NET_DEADLINE: &str = "this request asked to wait longer than allowed";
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
            | Self::DeadlineTooLong
            | Self::NoFixture => Class::Refused,
            Self::Redirect(_) | Self::Status(_) => Class::Status,
            Self::Transport => Class::Transport,
            Self::CutShort => Class::CutShort,
            // Design §7: a body over the cap is `invalid_response` (an answer we refuse).
            Self::TooLarge | Self::Invalid => Class::Invalid,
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
            Self::DeadlineTooLong => MSG_NET_DEADLINE,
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
            if !hosts.allows(&url.host.to_string(), url.effective_port()) {
                return Err(NetError::HostNotAllowed);
            }
            Ok(url)
        }
        Target::Override(text) => trusted_endpoint(text),
    }
}

/// The request's total deadline: its `timeout`, when within its purpose's cap (a
/// token-refresh deadline only for a POST); else `DeadlineTooLong`.
pub fn deadline(request: &Request) -> Result<Duration, NetError> {
    let cap = match (request.purpose, request.method) {
        (Purpose::TokenRefresh, Method::Post) => REFRESH_TIMEOUT_CAP,
        _ => DEFAULT_TIMEOUT,
    };
    if request.timeout > cap {
        return Err(NetError::DeadlineTooLong);
    }
    Ok(request.timeout)
}

/// Everything a transport checks before any socket opens: `check_target`, then
/// `deadline`.
pub fn check_request(hosts: &HostSet, request: &Request) -> Result<Url, NetError> {
    let url = check_target(hosts, &request.target)?;
    deadline(request)?;
    Ok(url)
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
            NetError::DeadlineTooLong,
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
        // Review M3 / design §7: a body over the cap is invalid_response, not cut short.
        assert_eq!(NetError::TooLarge.class(), Class::Invalid);
        assert_eq!(NetError::CutShort.class(), Class::CutShort);
        assert_eq!(NetError::DeadlineTooLong.class(), Class::Refused);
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

    /// Audit L3: a bare declared host is port 443 only; another port must be declared.
    #[test]
    fn declared_targets_pin_the_port() {
        const PORTS: HostSet = HostSet {
            owner: "test",
            hosts: &["api.vendor.test", "alt.vendor.test:8443", "[::1]:9443"],
        };
        for ok in [
            "https://api.vendor.test/x",
            "https://api.vendor.test:443/x",
            "https://alt.vendor.test:8443/x",
            "https://[::1]:9443/x",
        ] {
            assert!(
                check_target(&PORTS, &Target::Declared(ok.into())).is_ok(),
                "{ok}"
            );
        }
        for bad in [
            "https://api.vendor.test:8443/x",
            "https://api.vendor.test:80/x",
            "https://alt.vendor.test/x",
            "https://alt.vendor.test:8444/x",
            "https://[::1]/x",
        ] {
            assert_eq!(
                check_target(&PORTS, &Target::Declared(bad.into())),
                Err(NetError::HostNotAllowed),
                "{bad}"
            );
        }
        assert!(PORTS.contains("alt.vendor.test"));
        assert!(PORTS.contains("[::1]"));
        assert!(!PORTS.contains("alt.vendor.test:8443"));
    }

    /// Manager decision: usage requests wait at most 10 s; a token-refresh POST may
    /// declare up to 20 s; anything longer is refused before any socket.
    #[test]
    fn deadlines_are_capped_by_purpose() {
        let target = || Target::Declared("https://api.vendor.test/t".into());
        let mut usage = Request::get(target());
        assert_eq!(usage.timeout, DEFAULT_TIMEOUT);
        assert_eq!(deadline(&usage), Ok(Duration::from_secs(10)));
        usage.timeout = Duration::from_millis(10_001);
        assert_eq!(deadline(&usage), Err(NetError::DeadlineTooLong));
        assert_eq!(
            check_request(&HOSTS, &usage).map(|_| ()),
            Err(NetError::DeadlineTooLong)
        );
        let body = || Secret::new(b"grant_type=refresh_token".to_vec());
        let refresh = Request::refresh_post(target(), body(), Duration::from_secs(20));
        assert_eq!(refresh.method, Method::Post);
        assert_eq!(deadline(&refresh), Ok(REFRESH_TIMEOUT_CAP));
        assert!(check_request(&HOSTS, &refresh).is_ok());
        let long = Request::refresh_post(target(), body(), Duration::from_millis(20_001));
        assert_eq!(deadline(&long), Err(NetError::DeadlineTooLong));
        // The refresh cap is for POSTs only.
        let mut get = Request::get(target());
        get.purpose = Purpose::TokenRefresh;
        get.timeout = Duration::from_secs(15);
        assert_eq!(deadline(&get), Err(NetError::DeadlineTooLong));
        assert_eq!(Purpose::Usage.cap(), DEFAULT_TIMEOUT);
        assert_eq!(Purpose::TokenRefresh.cap(), REFRESH_TIMEOUT_CAP);
        assert_eq!(NetError::DeadlineTooLong.message(), MSG_NET_DEADLINE);
    }

    /// Audit L2: only the asked-for reply headers are kept, never Set-Cookie, and Debug
    /// shows no header value.
    #[test]
    fn reply_headers_are_kept_only_when_asked_and_never_printed() {
        let mut req = Request::get(Target::Declared("https://api.vendor.test/".into()));
        let all = [
            ("Content-Type", "application/json"),
            ("Set-Cookie", "session=fixture-cookie-value"),
            ("X-Session", "fixture-session-value"),
            ("Retry-After", "7"),
        ];
        assert!(kept_headers(&req, all).is_empty(), "kept without asking");
        req.keep_headers = &["retry-after", "set-cookie", "content-type"];
        let kept = kept_headers(&req, all);
        assert_eq!(
            kept,
            [
                ("content-type".to_owned(), "application/json".to_owned()),
                ("retry-after".to_owned(), "7".to_owned())
            ]
        );
        let r = Reply {
            status: 200,
            headers: vec![
                ("x-session".into(), "fixture-session-value".into()),
                ("set-cookie".into(), "session=fixture-cookie-value".into()),
            ],
            body: Secret::new(b"{}".to_vec()),
        };
        let shown = format!("{r:?}");
        assert!(!shown.contains("fixture-"), "{shown}");
        assert!(shown.contains("x-session"), "{shown}");
    }

    /// 036 audit N1: a header, a body or a query string is data; an unparsable target is
    /// data too (fail closed); a bare URL is not.
    #[test]
    fn a_query_string_counts_as_data() {
        let t = |u: &str| Request::get(Target::Override(u.into()));
        assert!(!t("http://127.0.0.1:8080/api").carries_data());
        assert!(t("http://127.0.0.1:8080/api?key=fixture").carries_data());
        assert!(t("http://127.0.0.1:8080/?").carries_data());
        assert!(t("not a url").carries_data());
        let d = Request::get(Target::Declared("https://api.vendor.test/u?x=1".into()));
        assert!(d.carries_data());
        let mut h = t("http://127.0.0.1:8080/api");
        h.headers
            .push(("authorization", Secret::new("fixture".to_owned())));
        assert!(h.carries_data());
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
