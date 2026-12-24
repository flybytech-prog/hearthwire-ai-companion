//! The strict URL parser of every request (design-http-allowlist.md §4-§6).
//!
//! It accepts only canonical `http://` / `https://` URLs, so each host has one spelling
//! and our reading of a URL is the only one that matters: a request is always built from
//! the parsed parts (`Url::request_string`), never from the caller's text.
//!
//! Refused: any byte outside printable ASCII (so tab, CR, LF, space and non-ASCII), `\`,
//! `#` (no fragment), userinfo (`@` in the authority), uppercase in the scheme or host,
//! percent-encoding in the host, an empty or non-canonical port, and every host form of
//! design §4.3: DNS names with bad labels, a trailing dot, an all-digit or `0x…` last
//! label, IPv4 with leading zeros or fewer than four parts, IPv6 that is not in brackets,
//! not in its RFC 5952 form, with a zone id, or in an IPv4-mapped / IPv4-compatible form.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

impl Scheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
    pub fn default_port(self) -> u16 {
        match self {
            Self::Http => 80,
            Self::Https => 443,
        }
    }
}

/// A canonical host: a lowercase DNS name, an IPv4 address or an IPv6 address.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Host {
    Name(String),
    V4(Ipv4Addr),
    V6(Ipv6Addr),
}

impl Host {
    /// Parses one host in its canonical text form (IPv6 in brackets).
    pub fn parse(text: &str) -> Result<Self, UrlError> {
        if let Some(inner) = text.strip_prefix('[') {
            let inner = inner.strip_suffix(']').ok_or(UrlError)?;
            let a: Ipv6Addr = inner.parse().map_err(|_| UrlError)?;
            if a.to_string() != inner || embeds_ipv4_spelling(a) {
                return Err(UrlError);
            }
            return Ok(Self::V6(a));
        }
        if text.is_empty()
            || text.len() > 253
            || !text
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        {
            return Err(UrlError);
        }
        let labels: Vec<&str> = text.split('.').collect();
        let last = labels[labels.len() - 1];
        if !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()) {
            // Reads as an IPv4 number: only the canonical dotted quad is accepted.
            return parse_ipv4(text).map(Self::V4).ok_or(UrlError);
        }
        // WHATWG "ends in a number": a `0x…` last label is read as IPv4 by browsers.
        if last.starts_with("0x") && last[2..].bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(UrlError);
        }
        for l in &labels {
            if l.is_empty() || l.len() > 63 || l.starts_with('-') || l.ends_with('-') {
                return Err(UrlError);
            }
        }
        Ok(Self::Name(text.to_owned()))
    }

    /// The address, for a literal.
    pub fn ip(&self) -> Option<IpAddr> {
        match self {
            Self::Name(_) => None,
            Self::V4(a) => Some(IpAddr::V4(*a)),
            Self::V6(a) => Some(IpAddr::V6(*a)),
        }
    }

    /// `127.0.0.0/8`, `::1` or the exact name `localhost` (RFC 6761 §6.3; never looked up).
    pub fn is_loopback(&self) -> bool {
        match self {
            Self::Name(n) => n == "localhost",
            Self::V4(a) => a.is_loopback(),
            Self::V6(a) => *a == Ipv6Addr::LOCALHOST,
        }
    }
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(n) => f.write_str(n),
            Self::V4(a) => write!(f, "{a}"),
            Self::V6(a) => write!(f, "[{a}]"),
        }
    }
}

/// `::ffff:0:0/96` (IPv4-mapped) and `::/96` (IPv4-compatible, but not `::` and `::1`):
/// a second spelling of an IPv4 host.
fn embeds_ipv4_spelling(a: Ipv6Addr) -> bool {
    let s = a.segments();
    let mapped = s[..5] == [0, 0, 0, 0, 0] && s[5] == 0xffff;
    let compat = s[..6] == [0; 6] && a != Ipv6Addr::UNSPECIFIED && a != Ipv6Addr::LOCALHOST;
    mapped || compat
}

/// Exactly four decimal octets 0..=255, no leading zeros.
fn parse_ipv4(text: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut o = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty()
            || p.len() > 3
            || !p.bytes().all(|b| b.is_ascii_digit())
            || (p.len() > 1 && p.starts_with('0'))
        {
            return None;
        }
        o[i] = p.parse().ok()?;
    }
    Some(Ipv4Addr::from(o))
}

/// A decimal port 1..=65535 with no sign and no leading zero.
pub fn parse_port(text: &str) -> Result<u16, UrlError> {
    if text.is_empty()
        || text.len() > 5
        || text.starts_with('0')
        || !text.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(UrlError);
    }
    match text.parse::<u16>() {
        Ok(p) if p >= 1 => Ok(p),
        _ => Err(UrlError),
    }
}

/// The URL is not one we accept. One fixed sentence; the URL is never shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UrlError;

pub const MSG_URL_INVALID: &str = "the endpoint address is invalid";

impl UrlError {
    pub fn message(self) -> &'static str {
        MSG_URL_INVALID
    }
}

/// A parsed, canonical URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub scheme: Scheme,
    pub host: Host,
    /// The port as written (None = the scheme's default).
    pub port: Option<u16>,
    /// Starts with `/`.
    pub path: String,
    /// Without the `?`.
    pub query: Option<String>,
}

fn path_byte_ok(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/%".contains(&b)
}

fn check_pct(s: &str) -> Result<(), UrlError> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if !path_byte_ok(b[i]) {
            return Err(UrlError);
        }
        if b[i] == b'%' {
            if i + 2 >= b.len() || !b[i + 1].is_ascii_hexdigit() || !b[i + 2].is_ascii_hexdigit() {
                return Err(UrlError);
            }
            i += 3;
            continue;
        }
        i += 1;
    }
    Ok(())
}

impl Url {
    pub fn parse(text: &str) -> Result<Self, UrlError> {
        if text.len() > 4096 || !text.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
            return Err(UrlError);
        }
        if text.contains(['\\', '#']) {
            return Err(UrlError);
        }
        let (scheme, rest) = if let Some(r) = text.strip_prefix("https://") {
            (Scheme::Https, r)
        } else if let Some(r) = text.strip_prefix("http://") {
            (Scheme::Http, r)
        } else {
            return Err(UrlError);
        };
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        if authority.contains(['@', '%']) {
            return Err(UrlError);
        }
        let (host_text, port) = if authority.starts_with('[') {
            let close = authority.find(']').ok_or(UrlError)?;
            let (h, after) = authority.split_at(close + 1);
            match after {
                "" => (h, None),
                p => (h, Some(parse_port(p.strip_prefix(':').ok_or(UrlError)?)?)),
            }
        } else {
            match authority.split_once(':') {
                None => (authority, None),
                Some((h, p)) => (h, Some(parse_port(p)?)),
            }
        };
        let host = Host::parse(host_text)?;
        let (path, query) = match tail.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (tail, None),
        };
        let path = if path.is_empty() { "/" } else { path };
        check_pct(path)?;
        if let Some(q) = query {
            check_pct(q)?;
        }
        Ok(Self {
            scheme,
            host,
            port,
            path: path.to_owned(),
            query: query.map(str::to_owned),
        })
    }

    /// The port a connection uses.
    pub fn effective_port(&self) -> u16 {
        self.port.unwrap_or(self.scheme.default_port())
    }

    /// The URL text built from the parsed parts only.
    pub fn request_string(&self) -> String {
        let mut s = format!("{}://{}", self.scheme.as_str(), self.host);
        if let Some(p) = self.port {
            s.push_str(&format!(":{p}"));
        }
        s.push_str(&self.path);
        if let Some(q) = &self.query {
            s.push('?');
            s.push_str(q);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_urls_parse() {
        let u = Url::parse("https://api.example.test/v1/x?a=1&b=%2F").unwrap();
        assert_eq!(u.scheme, Scheme::Https);
        assert_eq!(u.host, Host::Name("api.example.test".into()));
        assert_eq!(u.effective_port(), 443);
        assert_eq!(u.path, "/v1/x");
        assert_eq!(u.query.as_deref(), Some("a=1&b=%2F"));
        assert_eq!(
            u.request_string(),
            "https://api.example.test/v1/x?a=1&b=%2F"
        );
        let u = Url::parse("http://192.168.1.20:8080").unwrap();
        assert_eq!(u.host, Host::V4(Ipv4Addr::new(192, 168, 1, 20)));
        assert_eq!(u.path, "/");
        assert_eq!(u.request_string(), "http://192.168.1.20:8080/");
        let u = Url::parse("http://[fd12:3456::7]:11434/api").unwrap();
        assert_eq!(u.request_string(), "http://[fd12:3456::7]:11434/api");
        assert!(Url::parse("http://localhost/").unwrap().host.is_loopback());
        assert!(Url::parse("http://127.8.9.1/").unwrap().host.is_loopback());
        assert!(Url::parse("http://[::1]/").unwrap().host.is_loopback());
        assert!(
            !Url::parse("http://localhost.lan/")
                .unwrap()
                .host
                .is_loopback()
        );
        assert!(Url::parse("http://xn--nxasmq6b.lan/").is_ok());
    }

    #[test]
    fn non_canonical_and_ambiguous_urls_refused() {
        for bad in [
            "ftp://x.test/",
            "HTTP://x.test/",
            "https:/x.test/",
            "//x.test/",
            "https://",
            "https:///p",
            "http://NAS.lan/",
            "http://nas.lan./",
            "http://.nas.lan/",
            "http://nas..lan/",
            "http://-a.lan/",
            "http://a-.lan/",
            "http://foo.0x7f/",
            "http://0x7f.0.0.1/",
            "http://127.1/",
            "http://1.2.3/",
            "http://1234/",
            "http://2130706433/",
            "http://192.168.001.5/",
            "http://256.1.1.1/",
            "http://nas.lan:80@evil/",
            "http://@nas.lan/",
            concat!("http://user:pw", "@nas.lan/"),
            "http://evil#@nas.lan/",
            "http://nas.lan/#frag",
            "http://nas.lan\\@evil/",
            "http://nas.lan/\tx",
            "http://nas.lan/\nx",
            "http://nas.lan/ x",
            "http://%6eas.lan/",
            "http://[fe80::1%25eth0]/",
            "http://[FD12::1]/",
            "http://[0:0::1]/",
            "http://[::ffff:a9fe:a9fe]/",
            "http://[::ffff:169.254.169.254]/",
            "http://[::a9fe:a9fe]/",
            "http://fd12::1/",
            "http://[fd12::1/",
            "http://nas.lan:/",
            "http://nas.lan:0/",
            "http://nas.lan:65536/",
            "http://nas.lan:080/",
            "http://nas.lan:+80/",
            "http://nas.lan:-1/",
            "http://nás.lan/",
            "http://nas.lan/%zz",
            "http://nas.lan/%4",
            "http://nas.lan/a\"b",
            "http://nas.lan/<x>",
            "http://*.lan/",
        ] {
            assert_eq!(Url::parse(bad), Err(UrlError), "{bad:?}");
        }
        let long = format!("http://{}.lan/", "a".repeat(64));
        assert!(Url::parse(&long).is_err());
        let name = vec!["a".repeat(63); 4].join(".");
        assert_eq!(name.len(), 255);
        assert!(Url::parse(&format!("http://{name}/")).is_err());
        let n253 = format!("{}.{}", vec!["a".repeat(63); 3].join("."), "a".repeat(61));
        assert_eq!(n253.len(), 253);
        assert!(Host::parse(&n253).is_ok());
        assert!(Host::parse(&format!("{n253}a")).is_err());
    }

    #[test]
    fn ports() {
        assert_eq!(parse_port("1"), Ok(1));
        assert_eq!(parse_port("65535"), Ok(65535));
        for bad in ["", "0", "65536", "080", "+80", "8 0", "99999999"] {
            assert_eq!(parse_port(bad), Err(UrlError), "{bad:?}");
        }
    }
}
