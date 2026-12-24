//! The plain-http allowlist (design-http-allowlist.md rev 2, §4-§5).
//!
//! `HttpAllow::parse` takes the `--http-allow=` text exactly as stored: entries separated
//! by `,`, each `host` or `host:port` (IPv6 as `[addr]` / `[addr]:port`), at most 16
//! entries and 4096 bytes. Any bad entry refuses the whole list (`AllowError` names the
//! 1-based entry; 0 = the list as a whole). Nothing is normalised.
//!
//! `HttpAllow::matches` relaxes only the scheme: byte-equal host and equal port (an entry
//! without a port means port 80 only). A name never matches an address.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use hw_core::url::{Host, Scheme, Url, parse_port};

/// At most this many entries (design §2).
pub const MAX_ENTRIES: usize = 16;
/// At most this many bytes in the whole list.
pub const MAX_BYTES: usize = 4096;

/// The list is refused. `index` is the 1-based entry, or 0 for the list as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllowError {
    pub index: usize,
}

pub const MSG_ALLOW_INVALID: &str = "http allowlist is invalid; plain http stays off";

impl AllowError {
    pub fn message(self) -> &'static str {
        MSG_ALLOW_INVALID
    }
}

/// The parsed list: sorted `(host, port)` pairs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HttpAllow {
    entries: Vec<(Host, u16)>,
}

/// AWS's IPv6 metadata address, inside `fc00::/7` (design §4.4, refused by name).
const AWS_METADATA_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254);
/// Alibaba's metadata address, inside `100.64.0.0/10` (refused by name).
const ALIBABA_METADATA_V4: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 200);

fn in_v4(a: Ipv4Addr, net: [u8; 4], bits: u32) -> bool {
    let mask = if bits == 0 {
        0
    } else {
        u32::MAX << (32 - bits)
    };
    u32::from(a) & mask == u32::from(Ipv4Addr::from(net)) & mask
}

fn in_v6(a: Ipv6Addr, net: Ipv6Addr, bits: u32) -> bool {
    let mask = if bits == 0 {
        0
    } else {
        u128::MAX << (128 - bits)
    };
    u128::from(a) & mask == u128::from(net) & mask
}

/// IPv6 forms that embed an IPv4 address (design §4.4): a second spelling of an IPv4 host.
fn embeds_ipv4(a: Ipv6Addr) -> bool {
    in_v6(a, Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0, 0), 96) // IPv4-mapped
        || (in_v6(a, Ipv6Addr::UNSPECIFIED, 96) && a != Ipv6Addr::UNSPECIFIED && a != Ipv6Addr::LOCALHOST) // IPv4-compatible
        || in_v6(a, Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0, 0), 96) // NAT64, RFC 6052
        || in_v6(a, Ipv6Addr::new(0x64, 0xff9b, 1, 0, 0, 0, 0, 0), 48) // RFC 8215
        || in_v6(a, Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16) // 6to4
        || in_v6(a, Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 32) // Teredo
}

/// Design §4.4: an address plain http may go to: loopback or private, none of the
/// refused forms. Every range is its own line (a mutant per range is caught by a test).
pub fn plain_http_address_ok(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            if a == ALIBABA_METADATA_V4 {
                return false;
            }
            in_v4(a, [127, 0, 0, 0], 8)
                || in_v4(a, [10, 0, 0, 0], 8)
                || in_v4(a, [172, 16, 0, 0], 12)
                || in_v4(a, [192, 168, 0, 0], 16)
                || in_v4(a, [100, 64, 0, 0], 10)
        }
        IpAddr::V6(a) => {
            if a == AWS_METADATA_V6 || embeds_ipv4(a) {
                return false;
            }
            a == Ipv6Addr::LOCALHOST || in_v6(a, Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7)
        }
    }
}

fn parse_entry(text: &str) -> Option<(Host, u16)> {
    if text.is_empty()
        || !text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-:[]".contains(&b))
    {
        return None;
    }
    let (host, port) = if text.starts_with('[') {
        let close = text.find(']')?;
        let (h, rest) = text.split_at(close + 1);
        match rest {
            "" => (h, None),
            r => (h, Some(r.strip_prefix(':')?)),
        }
    } else {
        match text.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (text, None),
        }
    };
    let host = Host::parse(host).ok()?;
    if let Some(ip) = host.ip()
        && !plain_http_address_ok(ip)
    {
        return None;
    }
    let port = match port {
        Some(p) => parse_port(p).ok()?,
        None => 80,
    };
    Some((host, port))
}

impl HttpAllow {
    /// The empty list (plain http off, except loopback overrides).
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn parse(text: &str) -> Result<Self, AllowError> {
        if text.is_empty() {
            return Ok(Self::empty());
        }
        if text.len() > MAX_BYTES {
            return Err(AllowError { index: 0 });
        }
        let parts: Vec<&str> = text.split(',').collect();
        if parts.len() > MAX_ENTRIES {
            return Err(AllowError { index: 0 });
        }
        let mut entries = Vec::with_capacity(parts.len());
        for (i, p) in parts.iter().enumerate() {
            let e = parse_entry(p).ok_or(AllowError { index: i + 1 })?;
            if entries.contains(&e) {
                return Err(AllowError { index: i + 1 });
            }
            entries.push(e);
        }
        entries.sort();
        Ok(Self { entries })
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Design §5: an `http` URL whose host is byte-equal to an entry's and whose port is
    /// that entry's (80 when it has none). `https` URLs never match: the list is not for
    /// them.
    pub fn matches(&self, url: &Url) -> bool {
        url.scheme == Scheme::Http
            && self
                .entries
                .iter()
                .any(|(h, p)| *h == url.host && *p == url.effective_port())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    /// Test 1: the empty list matches nothing.
    #[test]
    fn empty_list_allows_nothing() {
        let a = HttpAllow::parse("").unwrap();
        assert!(a.is_empty());
        for u in [
            "http://nas.lan/",
            "http://127.0.0.1/",
            "http://192.168.1.20/",
        ] {
            assert!(!a.matches(&url(u)), "{u}");
        }
    }

    /// Test 2: each section-4 refusal, one case each.
    #[test]
    fn every_bad_entry_is_refused() {
        let long_label = format!("{}.lan", "a".repeat(64));
        let long_name = vec!["a".repeat(63); 4].join(".");
        let many = (0..17)
            .map(|i| format!("h{i}.lan"))
            .collect::<Vec<_>>()
            .join(",");
        let big = format!("{}.lan", "a.".repeat(2100));
        for bad in [
            "NAS.lan",
            "*.lan",
            "user@host",
            "http://host",
            "host/path",
            "host?x",
            "host#x",
            "%6eas.lan",
            "[fe80::1%eth0]",
            "nas lan",
            "nás.lan",
            "nas.lan.",
            ".nas.lan",
            "nas..lan",
            "-a.lan",
            &long_label,
            &long_name,
            "1.2.3",
            "1234",
            "127.1",
            "0x7f.0.0.1",
            "192.168.001.5",
            "2130706433",
            "fd12::1",
            "[0:0::1]",
            "[FD12::1]",
            "[::ffff:192.168.1.1]",
            "nas.lan:0",
            "nas.lan:65536",
            "nas.lan:080",
            "nas.lan:+80",
            "nas.lan:",
            "a,,b",
            "a,",
            ",a",
            "nas.lan,nas.lan",
            "nas.lan,nas.lan:80",
            &many,
            &big,
            "0.0.0.0",
            "[::]",
            "255.255.255.255",
            "224.0.0.1",
            "169.254.169.254",
            "[fe80::1]",
            "[fd00:ec2::254]",
            "foo.0x7f",
        ] {
            assert!(HttpAllow::parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(HttpAllow::parse("ok.lan,BAD"), Err(AllowError { index: 2 }));
        assert_eq!(HttpAllow::parse(&many), Err(AllowError { index: 0 }));
        assert_eq!(HttpAllow::parse(&big), Err(AllowError { index: 0 }));
    }

    #[test]
    fn good_lists_parse() {
        let a = HttpAllow::parse("nas.lan:8080,192.168.1.20,[fd12:3456::7]:11434,localhost:3000")
            .unwrap();
        assert!(a.matches(&url("http://nas.lan:8080/x")));
        assert!(a.matches(&url("http://192.168.1.20/")));
        assert!(a.matches(&url("http://[fd12:3456::7]:11434/api")));
        assert!(a.matches(&url("http://localhost:3000/")));
        let sixteen = (0..16)
            .map(|i| format!("h{i}.lan"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(HttpAllow::parse(&sixteen).is_ok());
    }

    /// Test 3: one bad entry refuses the whole list (never "skip it, keep the rest").
    #[test]
    fn a_bad_entry_refuses_the_whole_list() {
        assert!(HttpAllow::parse("nas.lan,169.254.169.254").is_err());
        assert!(HttpAllow::parse("169.254.169.254,nas.lan").is_err());
    }

    /// Test 4: port rules.
    #[test]
    fn ports() {
        let a = HttpAllow::parse("nas.lan").unwrap();
        assert!(a.matches(&url("http://nas.lan/")));
        assert!(a.matches(&url("http://nas.lan:80/")));
        assert!(!a.matches(&url("http://nas.lan:8080/")));
        let b = HttpAllow::parse("nas.lan:8080").unwrap();
        assert!(b.matches(&url("http://nas.lan:8080/")));
        assert!(!b.matches(&url("http://nas.lan/")));
        assert!(!b.matches(&url("http://nas.lan:8081/")));
    }

    /// Test 5: a name never matches an address and the other way round.
    #[test]
    fn names_and_addresses_never_cross_match() {
        let a = HttpAllow::parse("nas.lan").unwrap();
        assert!(!a.matches(&url("http://192.168.1.20/")));
        let b = HttpAllow::parse("192.168.1.20").unwrap();
        assert!(!b.matches(&url("http://nas.lan/")));
        assert!(!b.matches(&url("http://nas.lan.192.168.1.20.example/")));
        let c = HttpAllow::parse("nas.lan").unwrap();
        assert!(!c.matches(&url("http://nas.lan.evil/")));
        assert!(!c.matches(&url("http://x.nas.lan/")));
    }

    /// Test 6: https URLs never consult the list.
    #[test]
    fn https_never_matches() {
        let a = HttpAllow::parse("nas.lan,nas.lan:443").unwrap();
        assert!(!a.matches(&url("https://nas.lan/")));
        assert!(!a.matches(&url("https://nas.lan:443/")));
    }

    /// The embedded-IPv4 forms, each on its own. (Today none of them overlaps `::1` or
    /// `fc00::/7`, so `plain_http_address_ok` would refuse them anyway: this keeps the
    /// named refusal of design §4.4 true if the allowed v6 set ever grows.)
    #[test]
    fn embedded_ipv4_forms() {
        for e in [
            "::ffff:10.0.0.1",
            "::10.0.0.1",
            "64:ff9b::a00:1",
            "64:ff9b:1::a00:1",
            "2002:a00:1::",
            "2001:0:a00:1::",
        ] {
            assert!(embeds_ipv4(e.parse().unwrap()), "{e}");
        }
        for n in [
            "::1",
            "::",
            "fd12:3456::7",
            "64:ff9b:2::1",
            "2001:1::1",
            "2003::1",
        ] {
            assert!(!embeds_ipv4(n.parse().unwrap()), "{n}");
        }
    }

    /// Test 20: every section-4 address case, as an address (entries: test 2 and below).
    #[test]
    fn address_ranges() {
        let refused = [
            "0.1.2.3",
            "0.0.0.0",
            "240.0.0.1",
            "255.255.255.255",
            "224.0.0.1",
            "169.254.169.254",
            "100.100.100.200",
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "11.0.0.1",
            "192.169.0.1",
            "192.0.2.1",
            "::",
            "fec0::1",
            "fe80::1",
            "ff02::1",
            "::ffff:a9fe:a9fe",
            "::a9fe:a9fe",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::1",
            "2002:a9fe:a9fe::",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            "2606:4700::1111",
            "fd00:ec2::254",
        ];
        for r in refused {
            let ip: IpAddr = r.parse().unwrap();
            assert!(!plain_http_address_ok(ip), "{r} allowed");
        }
        let allowed = [
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.20",
            "100.64.0.1",
            "100.127.255.254",
            "fd12:3456::7",
            "fc00::1",
            "127.0.0.1",
            "127.200.0.1",
            "::1",
        ];
        for a in allowed {
            let ip: IpAddr = a.parse().unwrap();
            assert!(plain_http_address_ok(ip), "{a} refused");
        }
        // The same cases as entries (the canonical spellings that our parser accepts).
        for e in [
            "100.100.100.200",
            "8.8.8.8",
            "[2606:4700::1111]",
            "[fec0::1]",
            "[64:ff9b::a9fe:a9fe]",
            "[2002:a9fe:a9fe::]",
        ] {
            assert!(HttpAllow::parse(e).is_err(), "{e}");
        }
        for e in [
            "10.1.2.3",
            "172.16.0.1",
            "100.64.0.1",
            "[fd12:3456::7]",
            "127.0.0.1",
            "[::1]",
        ] {
            assert!(HttpAllow::parse(e).is_ok(), "{e}");
        }
    }
}
