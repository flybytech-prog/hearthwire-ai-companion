//! The ureq agents (design-http-allowlist.md §6) and the one real `Transport`.
//!
//! - One https agent: `proxy(None)`, `max_redirects(0)`, `https_only(true)`,
//!   `http_status_as_error(false)`, a total deadline (`DEFAULT_TIMEOUT` unless the caller
//!   asks for less; a token-refresh POST may declare up to `REFRESH_TIMEOUT_CAP`, longer
//!   is refused: `hw_core::transport::deadline`), a `MAX_BODY` body cap, no cookie store
//!   (ureq's `cookies` feature is off), native-tls on the system OpenSSL with the system
//!   roots. Only the reply headers the request asks for are kept (`kept_headers`).
//! - One http agent per plain-http request: the same settings except `https_only(false)`,
//!   built with `PinnedResolver` (it connects only to the addresses we checked). It is
//!   private to this module; the only ways in are `get_http` (a listed host: GET, no
//!   caller headers, no body, no query) and `loopback_http` (a loopback override; one that
//!   carries sign-in data only after the port-owner check, design §5, decision 3).
//! - Every request is built from the parsed URL parts (`Url::request_string`), never from
//!   the caller's text.
//! - `SSLKEYLOGFILE` is never read: native-tls sets no key-log callback, and a test pins
//!   that the system OpenSSL does not read the variable either.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::secret::Secret;
use hw_core::transport::{
    DEFAULT_TIMEOUT, HostSet, MAX_BODY, Method, NetError, Reply, Request, Target, Transport,
    check_request, deadline, kept_headers, trusted_endpoint,
};
use hw_core::url::{Host, Scheme, Url};
use ureq::config::{Config, ConfigBuilder};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::typestate::AgentScope;
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::allow::{HttpAllow, plain_http_address_ok};

/// The fixed User-Agent of plain-http requests (design §6).
pub const PLAIN_USER_AGENT: &str = "hearthwire";
/// The fixed Accept of plain-http requests.
pub const PLAIN_ACCEPT: &str = "application/json";

fn tls(roots: RootCerts) -> TlsConfig {
    TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(roots)
        .build()
}

/// The settings both agents share (design §6), with `https_only` as given.
fn builder(https_only: bool, roots: RootCerts) -> ConfigBuilder<AgentScope> {
    Config::builder()
        .tls_config(tls(roots))
        .proxy(None)
        .max_redirects(0)
        .https_only(https_only)
        .http_status_as_error(false)
        .timeout_global(Some(DEFAULT_TIMEOUT))
        .save_redirect_history(false)
}

/// The https agent's settings (system roots).
pub fn https_config() -> Config {
    builder(true, RootCerts::PlatformVerifier).build()
}

/// The http agent's settings: the https agent's, except `https_only(false)` and the fixed
/// User-Agent and Accept.
fn http_config() -> Config {
    builder(false, RootCerts::PlatformVerifier)
        .user_agent(PLAIN_USER_AGENT)
        .accept(PLAIN_ACCEPT)
        .build()
}

/// Maps a ureq error before any answer: a refusal, or no answer at all.
fn call_error(e: &ureq::Error) -> NetError {
    match e {
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => NetError::BadUrl,
        ureq::Error::RequireHttpsOnly(_) | ureq::Error::TlsRequired => NetError::HttpsRequired,
        ureq::Error::Protocol(_) | ureq::Error::LargeResponseHeader(..) => NetError::Invalid,
        ureq::Error::TooManyRedirects | ureq::Error::RedirectFailed => NetError::Redirect(300),
        _ => NetError::Transport,
    }
}

/// The answer, with the 3xx refusal, the kept headers and the body cap.
fn finish(
    request: &Request,
    r: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Reply, NetError> {
    let resp = r.map_err(|e| call_error(&e))?;
    let status = resp.status().as_u16();
    if (300..400).contains(&status) {
        // Never followed; the Location header is never read.
        return Err(NetError::Redirect(status));
    }
    let headers = kept_headers(
        request,
        resp.headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str(), v.to_str().ok()?))),
    );
    let body = resp
        .into_body()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(|e| match e {
            ureq::Error::BodyExceedsLimit(_) => NetError::TooLarge,
            _ => NetError::CutShort,
        })?;
    Ok(Reply {
        status,
        headers,
        body: Secret::new(body),
    })
}

/// Sends `request` to `url` (already checked) through `agent`.
fn send_on(agent: &ureq::Agent, url: &Url, request: &Request) -> Result<Reply, NetError> {
    let mut b = ureq::http::Request::builder()
        .method(request.method.as_str())
        .uri(url.request_string());
    for (name, value) in &request.headers {
        b = b.header(*name, value.expose().as_str());
    }
    let timeout = deadline(request)?;
    match (&request.method, &request.body) {
        (_, Some(body)) => {
            let req = b
                .body(body.expose().as_slice())
                .map_err(|_| NetError::BadUrl)?;
            let req = agent
                .configure_request(req)
                .timeout_global(Some(timeout))
                .build();
            finish(request, agent.run(req))
        }
        (Method::Get, None) | (Method::Post, None) => {
            let req = b.body(()).map_err(|_| NetError::BadUrl)?;
            let req = agent
                .configure_request(req)
                .timeout_global(Some(timeout))
                .build();
            finish(request, agent.run(req))
        }
    }
}

/// Connects only to the addresses checked before (design §5, rev 2): never resolves.
#[derive(Debug, Clone)]
struct PinnedResolver {
    addrs: Vec<SocketAddr>,
}

impl Resolver for PinnedResolver {
    fn resolve(
        &self,
        _uri: &ureq::http::Uri,
        _config: &Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut out = self.empty();
        for a in self.addrs.iter().take(16) {
            out.push(*a);
        }
        Ok(out)
    }
}

fn plain_agent(addrs: Vec<SocketAddr>) -> ureq::Agent {
    ureq::Agent::with_parts(
        http_config(),
        DefaultConnector::new(),
        PinnedResolver { addrs },
    )
}

/// The name lookup of `get_http` (rev 3: a trait; tests give fixture answers).
pub trait NameLookup {
    fn lookup(&self, name: &str, port: u16, timeout: Duration) -> Option<Vec<SocketAddr>>;
}

/// The system lookup (std `ToSocketAddrs`), within the timeout, once.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemLookup;

impl NameLookup for SystemLookup {
    fn lookup(&self, name: &str, port: u16, timeout: Duration) -> Option<Vec<SocketAddr>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let target = (name.to_owned(), port);
        std::thread::spawn(move || {
            let _ = tx.send(target.to_socket_addrs().map(Iterator::collect::<Vec<_>>));
        });
        rx.recv_timeout(timeout).ok()?.ok()
    }
}

/// What a plain-http request may take (design §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpSpec {
    pub timeout: Duration,
}

impl Default for HttpSpec {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

/// The checked addresses of a plain-http host: a literal as it is; `localhost` as
/// `127.0.0.1` (never looked up, RFC 6761 §6.3); a name looked up once, and refused when
/// any answer is not a plain-http address.
fn checked_addresses(
    url: &Url,
    lookup: &dyn NameLookup,
    timeout: Duration,
) -> Result<Vec<SocketAddr>, NetError> {
    let port = url.effective_port();
    let addrs = match &url.host {
        Host::Name(n) if n == "localhost" => {
            vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)]
        }
        Host::Name(n) => lookup.lookup(n, port, timeout).ok_or(NetError::Transport)?,
        h => vec![SocketAddr::new(h.ip().ok_or(NetError::BadUrl)?, port)],
    };
    if addrs.is_empty() {
        return Err(NetError::Transport);
    }
    if addrs
        .iter()
        .any(|a| !plain_http_address_ok(a.ip()) || a.port() != port)
    {
        return Err(NetError::PlainHttpNotAllowed);
    }
    Ok(addrs)
}

/// Plain http to a host on the user's list (design §6, rev 2): GET only, no caller
/// headers, no body, no query, so no sign-in data and no prompt can ride on it.
///
/// ```compile_fail
/// // Test 14: there is no way to pass a header (or a body).
/// let allow = hw_net::HttpAllow::empty();
/// let headers = vec![("authorization", "x")];
/// let _ = hw_net::get_http("http://nas.lan/", &allow, &hw_net::HttpSpec::default(), headers);
/// ```
pub fn get_http(url: &str, allow: &HttpAllow, spec: &HttpSpec) -> Result<Reply, NetError> {
    get_http_with(url, allow, spec, &SystemLookup)
}

fn get_http_with(
    url: &str,
    allow: &HttpAllow,
    spec: &HttpSpec,
    lookup: &dyn NameLookup,
) -> Result<Reply, NetError> {
    let url = Url::parse(url).map_err(|_| NetError::BadUrl)?;
    if url.scheme != Scheme::Http {
        return Err(NetError::BadUrl);
    }
    if url.query.is_some() || !allow.matches(&url) {
        return Err(NetError::PlainHttpNotAllowed);
    }
    let mut request = Request::get(Target::Override(String::new()));
    request.timeout = spec.timeout;
    let timeout = deadline(&request)?;
    let addrs = checked_addresses(&url, lookup, timeout)?;
    send_on(&plain_agent(addrs), &url, &request)
}

/// Where `/proc/net` is (a fixture folder in tests).
fn proc_net() -> PathBuf {
    PathBuf::from("/proc/net")
}

/// Plain http to a loopback override (design §5-§6): the caller's request. One that
/// carries sign-in data (a header, a body or a query string, `Request::carries_data`;
/// 036 audit N1) is sent only when
/// every listener on the port is ours; one without may reach any local listener
/// (decision 3).
pub fn loopback_http(request: &Request) -> Result<Reply, NetError> {
    loopback_http_at(request, &proc_net(), hw_core::storage::Owner::current().0)
}

fn loopback_http_at(request: &Request, proc_net: &Path, uid: u32) -> Result<Reply, NetError> {
    let Target::Override(text) = &request.target else {
        return Err(NetError::UntrustedEndpoint);
    };
    let url = trusted_endpoint(text)?;
    loopback_send(&url, request, proc_net, uid)
}

fn loopback_send(
    url: &Url,
    request: &Request,
    proc_net: &Path,
    uid: u32,
) -> Result<Reply, NetError> {
    if url.scheme != Scheme::Http || !url.host.is_loopback() {
        return Err(NetError::UntrustedEndpoint);
    }
    let ip = match &url.host {
        Host::Name(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
        h => h.ip().ok_or(NetError::BadUrl)?,
    };
    let port = url.effective_port();
    deadline(request)?;
    if request.carries_data() {
        match crate::portowner::only_ours(proc_net, ip, port, uid) {
            Ok(true) => {}
            _ => return Err(NetError::PlainHttpCredential),
        }
    }
    send_on(&plain_agent(vec![SocketAddr::new(ip, port)]), url, request)
}

/// The one real `Transport` (plan §2.1): https to declared hosts, overrides by the
/// `trusted_endpoint` rule (an http loopback override goes through `loopback_http`).
#[derive(Debug)]
pub struct HttpsTransport {
    agent: ureq::Agent,
}

impl Default for HttpsTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpsTransport {
    pub fn new() -> Self {
        Self {
            agent: ureq::Agent::new_with_config(https_config()),
        }
    }

    #[cfg(test)]
    fn with_roots(roots: Vec<ureq::tls::Certificate<'static>>) -> Self {
        Self {
            agent: ureq::Agent::new_with_config(builder(true, RootCerts::from(roots)).build()),
        }
    }

    /// The agent's settings (tests compare them with the http agent's).
    pub fn config(&self) -> &Config {
        self.agent.config()
    }
}

impl Transport for HttpsTransport {
    fn send(&self, hosts: &HostSet, request: &Request) -> Result<Reply, NetError> {
        let url = check_request(hosts, request)?;
        if url.scheme == Scheme::Http {
            return loopback_send(
                &url,
                request,
                &proc_net(),
                hw_core::storage::Owner::current().0,
            );
        }
        send_on(&self.agent, &url, request)
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
