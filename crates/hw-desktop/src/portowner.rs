//! `--port-owner PORT [--address IP]` (1.x core/portowner.py): who owns the TCP listener the
//! chat is about to talk to, so a prompt never goes to another user's program that took the
//! port.
//!
//! Only `/proc/net` is read: no socket is opened, nothing is sent. The reply is one word:
//! `self`, `system` (root or the `ollama` account), `other`, `none`, or, for an address
//! that is not this computer's, `remote`. Anything that cannot be read or parsed is
//! `unreadable`, never `none`.
//!
//! This is the chat page's rule, NOT `hw_net::portowner::only_ours` (036 review I4): the
//! credential transport trusts only the session user's own listener, while the chat also
//! takes Ollama as it is packaged (a system service under root or `ollama`).
//! `crates/hearthwire/tests/desktop_policy.rs` pins the difference.
//!
//! `--address` is a private added site's host (`private_address`). This computer's own
//! addresses come from the kernel's tables only (`fib_trie` LOCAL routes, `if_inet6`, the
//! RTF_LOCAL routes of `ipv6_route`): a bind test would lie under `ip_nonlocal_bind`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};

use crate::json::J;

const OLLAMA_USER: &str = "ollama";
const LISTEN: u8 = 0x0a;
const RTF_LOCAL: u32 = 0x8000_0000;
const V4_ANY: Ipv4Addr = Ipv4Addr::UNSPECIFIED;
const V6_ANY: Ipv6Addr = Ipv6Addr::UNSPECIFIED;

/// Where the tables are and who asks (Linux: `Places::real`; tests: their own).
#[derive(Debug, Clone)]
pub struct Places {
    pub proc_net: PathBuf,
    pub passwd: PathBuf,
    pub uid: u32,
    /// The kernel prints each 32-bit address word in the host's byte order.
    pub little_endian: bool,
}

impl Places {
    pub fn real(uid: u32) -> Self {
        Self {
            proc_net: "/proc/net".into(),
            passwd: "/etc/passwd".into(),
            uid,
            little_endian: cfg!(target_endian = "little"),
        }
    }
}

/// `--port-owner`: a plain decimal 1..=65535.
pub fn parse_port(text: &str) -> Option<u16> {
    let n = crate::base::plain_int(text, 65535)?;
    u16::try_from(n).ok().filter(|n| *n > 0)
}

/// `--address`: exactly the host of a private added site, a canonical dotted quad in 10/8,
/// 172.16/12 or 192.168/16, or a bracketed lower-case canonical IPv6 address in fc00::/7
/// outside fd00:ec2::/32 (a cloud's metadata service).
pub fn private_address(text: &str) -> Option<IpAddr> {
    if let Some(inner) = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        let a: Ipv6Addr = inner.parse().ok()?;
        let s = a.segments();
        let private = s[0] & 0xfe00 == 0xfc00 && !(s[0] == 0xfd00 && s[1] == 0x0ec2);
        return (private && a.to_string() == inner).then_some(IpAddr::V6(a));
    }
    let a: Ipv4Addr = text.parse().ok()?;
    (a.is_private() && a.to_string() == text).then_some(IpAddr::V4(a))
}

/// A table's text (ASCII only); `Ok(None)` when it does not exist.
fn table(places: &Places, name: &str) -> Result<Option<String>, ()> {
    match std::fs::read(places.proc_net.join(name)) {
        Ok(b) if b.is_ascii() => String::from_utf8(b).map(Some).map_err(|_| ()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => Err(()),
    }
}

fn need(places: &Places, name: &str) -> Result<String, ()> {
    table(places, name)?.ok_or(())
}

/// Hex digits only, exactly `len` of them.
fn hex(text: &str, len: usize) -> Result<u32, ()> {
    if text.len() != len || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(());
    }
    u32::from_str_radix(text, 16).map_err(|_| ())
}

/// An address as `/proc/net/tcp{,6}` prints it: 32-bit words in the host's byte order.
fn kernel_address(text: &str, v6: bool, little: bool) -> Result<IpAddr, ()> {
    if !text.is_ascii() || text.len() != if v6 { 32 } else { 8 } {
        return Err(());
    }
    let mut raw = [0u8; 16];
    for (i, out) in raw
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .take(text.len() / 8)
        .enumerate()
    {
        let word = hex(&text[i * 8..i * 8 + 8], 8)?;
        out.copy_from_slice(&if little {
            word.to_le_bytes()
        } else {
            word.to_be_bytes()
        });
    }
    Ok(if v6 {
        IpAddr::V6(Ipv6Addr::from(raw))
    } else {
        IpAddr::V4(Ipv4Addr::new(raw[0], raw[1], raw[2], raw[3]))
    })
}

/// The uids of LISTEN sockets on `port` bound to one of `reach`. One line that does not
/// parse fails the whole table.
fn listeners(
    text: &str,
    port: u16,
    v6: bool,
    little: bool,
    reach: &[IpAddr],
) -> Result<Vec<u32>, ()> {
    let mut lines = text.lines();
    if lines.next().and_then(|l| l.split_whitespace().next()) != Some("sl") {
        return Err(());
    }
    let mut out = Vec::new();
    for line in lines {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.is_empty() {
            continue;
        }
        if f.len() < 10 || !f[0].ends_with(':') {
            return Err(());
        }
        let (address, local_port) = f[1].split_once(':').ok_or(())?;
        let address = kernel_address(address, v6, little)?;
        let local_port = hex(local_port, 4)?;
        let state = hex(f[3], 2)?;
        let uid: u32 = f[7].parse().map_err(|_| ())?;
        if state == u32::from(LISTEN) && local_port == u32::from(port) && reach.contains(&address) {
            out.push(uid);
        }
    }
    Ok(out)
}

/// The uid of the system `ollama` account in /etc/passwd, when there is one. The file is
/// bytes (another account's name may be Latin-1); a line without a plain uid and gid is no
/// account, as for the system. An account only another NSS source knows is not found: its
/// listener is then `other`, the careful answer.
fn ollama_uid(passwd: &Path) -> Option<u32> {
    let number = |field: &[u8]| -> Option<u32> {
        let digits = std::str::from_utf8(field).ok()?;
        let plain = digits.bytes().all(|b| b.is_ascii_digit());
        plain.then(|| digits.parse().ok())?
    };
    let account = |line: &[u8]| {
        let mut f = line.split(|b| *b == b':');
        let named = f.next() == Some(OLLAMA_USER.as_bytes());
        let _password = f.next()?;
        let uid = number(f.next()?)?;
        let _gid = number(f.next()?)?;
        named.then_some(uid)
    };
    let data = std::fs::read(passwd).ok()?;
    data.split(|b| *b == b'\n').find_map(account)
}

/// The chat's trust rule (module docs): the session user, root and `ollama`.
fn classify(uids: &[u32], places: &Places) -> &'static str {
    if uids.is_empty() {
        return "none";
    }
    let ollama = ollama_uid(&places.passwd);
    let trusted = |u: &u32| *u == places.uid || *u == 0 || Some(*u) == ollama;
    if !uids.iter().all(trusted) {
        "other"
    } else if uids.iter().all(|u| *u == places.uid) {
        "self"
    } else {
        "system"
    }
}

fn in_v4(a: Ipv4Addr, net: Ipv4Addr, prefix: u32) -> bool {
    let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
    a.to_bits() & mask == net.to_bits() & mask
}

fn in_v6(a: Ipv6Addr, net: Ipv6Addr, prefix: u32) -> bool {
    let mask = u128::MAX.checked_shl(128 - prefix).unwrap_or(0);
    a.to_bits() & mask == net.to_bits() & mask
}

/// Every LOCAL route of `fib_trie` (net/ipv4/fib_trie.c `fib_trie_seq_show`). A line of
/// another shape, a route line without a leaf right above it, or a table without a single
/// LOCAL route (127.0.0.1 always is one) fails.
fn local_v4(text: &str) -> Result<Vec<(Ipv4Addr, u32)>, ()> {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut out = Vec::new();
    let mut leaf: Option<Ipv4Addr> = None;
    for line in text.lines() {
        let body = line.trim_start_matches(' ');
        let heading = line.strip_suffix(':').is_some_and(|t| {
            t == "Main" || t == "Local" || t.strip_prefix("Id ").is_some_and(number)
        });
        if line.is_empty() || heading {
            leaf = None;
        } else if body.len() == line.len() {
            return Err(());
        } else if let Some(node) = body.strip_prefix("+-- ") {
            let f: Vec<&str> = node.split(' ').collect();
            let (_, prefix) = f[0].split_once('/').ok_or(())?;
            if f.len() != 4 || !number(prefix) || !f[1..].iter().all(|s| number(s)) {
                return Err(());
            }
            leaf = None;
        } else if let Some(address) = body.strip_prefix("|-- ") {
            leaf = Some(address.parse().map_err(|_| ())?);
        } else {
            // `/<prefix> <scope> <TYPE | type N>[ tos=N]`
            let f: Vec<&str> = body.split(' ').collect();
            let prefix: u32 = f[0]
                .strip_prefix('/')
                .filter(|p| number(p))
                .and_then(|p| p.parse().ok())
                .filter(|p| *p <= 32)
                .ok_or(())?;
            let mut rest = &f[1..];
            if let Some(tos) = rest.last().and_then(|t| t.strip_prefix("tos=")) {
                if !number(tos) {
                    return Err(());
                }
                rest = &rest[..rest.len() - 1];
            }
            let kind = match rest {
                [scope, kind] if !scope.is_empty() => *kind,
                [scope, "type", n] if !scope.is_empty() && number(n) => "OTHER",
                _ => return Err(()),
            };
            if kind.is_empty() || !kind.bytes().all(|b| b.is_ascii_uppercase()) {
                return Err(());
            }
            let net = leaf.ok_or(())?;
            if kind == "LOCAL" {
                out.push((net, prefix));
            }
        }
    }
    if out.is_empty() { Err(()) } else { Ok(out) }
}

/// 32 lower-case hex digits in network order.
fn hex_v6(text: &str) -> Result<Ipv6Addr, ()> {
    if text.len() != 32 || !crate::base::is_hex(text) {
        return Err(());
    }
    u128::from_str_radix(text, 16)
        .map(Ipv6Addr::from_bits)
        .map_err(|_| ())
}

/// This computer's IPv6 addresses (`if_inet6`) and RTF_LOCAL routes (`ipv6_route`).
fn local_v6(if_inet6: &str, route: &str) -> Result<Vec<(Ipv6Addr, u32)>, ()> {
    let mut out = Vec::new();
    let rows = |t: &'_ str| -> Vec<Vec<String>> {
        t.lines()
            .map(|l| l.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
            .filter(|f| !f.is_empty())
            .collect()
    };
    for f in rows(if_inet6) {
        if f.len() != 6 {
            return Err(());
        }
        out.push((hex_v6(&f[0])?, 128));
    }
    for f in rows(route) {
        if f.len() != 10 {
            return Err(());
        }
        let (net, prefix, flags) = (hex_v6(&f[0])?, hex(&f[1], 2)?, hex(&f[8], 8)?);
        if prefix > 128 {
            return Err(());
        }
        if flags & RTF_LOCAL != 0 {
            out.push((net, prefix));
        }
    }
    Ok(out)
}

fn is_local(a: IpAddr, places: &Places) -> Result<bool, ()> {
    Ok(match a {
        IpAddr::V4(a) => local_v4(&need(places, "fib_trie")?)?
            .into_iter()
            .any(|(n, p)| in_v4(a, n, p)),
        IpAddr::V6(a) => local_v6(&need(places, "if_inet6")?, &need(places, "ipv6_route")?)?
            .into_iter()
            .any(|(n, p)| in_v6(a, n, p)),
    })
}

/// The bind addresses (IPv4 table, IPv6 table) a connection to `target` can reach.
fn reachable(target: IpAddr) -> (Vec<IpAddr>, Vec<IpAddr>) {
    match target {
        IpAddr::V4(a) => (
            vec![a.into(), V4_ANY.into()],
            vec![
                V6_ANY.into(),
                a.to_ipv6_mapped().into(),
                V4_ANY.to_ipv6_mapped().into(),
            ],
        ),
        IpAddr::V6(a) => (vec![], vec![a.into(), V6_ANY.into()]),
    }
}

fn owner(port: u16, address: Option<IpAddr>, places: &Places) -> Result<&'static str, ()> {
    let (v4, mut v6) = match address {
        Some(a) => {
            if !is_local(a, places)? {
                return Ok("remote");
            }
            reachable(a)
        }
        None => reachable(Ipv4Addr::LOCALHOST.into()),
    };
    if address.is_none() {
        v6.push(Ipv6Addr::LOCALHOST.into());
    }
    let little = places.little_endian;
    let mut uids = listeners(&need(places, "tcp")?, port, false, little, &v4)?;
    // Without IPv6 in the kernel there is no tcp6, and no IPv6 socket either.
    if let Some(text) = table(places, "tcp6")? {
        uids.extend(listeners(&text, port, true, little, &v6)?);
    }
    Ok(classify(&uids, places))
}

/// The reply (module docs). `address` is `private_address`'s.
pub fn run(port: u16, address: Option<IpAddr>, places: &Places) -> J {
    match owner(port, address, places) {
        Ok(word) => J::obj([("ok", J::Bool(true)), ("owner", J::str(word))]),
        Err(()) => crate::base::error_reply("unreadable"),
    }
}

#[cfg(test)]
#[path = "portowner_tests.rs"]
mod tests;
