//! The ureq agent and the one real `Transport`.
//!
//! - One https agent: `proxy(None)`, `max_redirects(0)`, `https_only(true)`,
//!   `http_status_as_error(false)`, a total deadline (`DEFAULT_TIMEOUT` unless the caller
//!   asks for less; a token-refresh POST may declare up to `REFRESH_TIMEOUT_CAP`, longer
//!   is refused: `hw_core::transport::deadline`), a `MAX_BODY` body cap, no cookie store
//!   (ureq's `cookies` feature is off), native-tls on the system OpenSSL with the system
//!   roots. Only the reply headers the request asks for are kept (`kept_headers`).
//! - Every request is built from the parsed URL parts (`Url::request_string`), never from
//!   the caller's text.
//! - `SSLKEYLOGFILE` is never read: native-tls sets no key-log callback, and a test pins
//!   that the system OpenSSL does not read the variable either.

use hw_core::secret::Secret;
use hw_core::transport::{
    DEFAULT_TIMEOUT, HostSet, MAX_BODY, Method, NetError, Reply, Request, Transport, check_request,
    deadline, kept_headers,
};
use hw_core::url::Url;
use ureq::config::{Config, ConfigBuilder};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::typestate::AgentScope;

fn tls(roots: RootCerts) -> TlsConfig {
    TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(roots)
        .build()
}

/// The agent's settings (module docs).
fn builder(roots: RootCerts) -> ConfigBuilder<AgentScope> {
    Config::builder()
        .tls_config(tls(roots))
        .proxy(None)
        .max_redirects(0)
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(DEFAULT_TIMEOUT))
        .save_redirect_history(false)
}

/// The https agent's settings (system roots).
pub fn https_config() -> Config {
    builder(RootCerts::PlatformVerifier).build()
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

/// The one real `Transport` (plan §2.1): https to declared hosts.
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
            agent: ureq::Agent::new_with_config(builder(RootCerts::from(roots)).build()),
        }
    }

    /// The agent's settings (for tests).
    pub fn config(&self) -> &Config {
        self.agent.config()
    }
}

impl Transport for HttpsTransport {
    fn send(&self, hosts: &HostSet, request: &Request) -> Result<Reply, NetError> {
        let url = check_request(hosts, request)?;
        send_on(&self.agent, &url, request)
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
