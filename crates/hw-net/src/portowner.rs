//! Who owns a loopback TCP listener (1.x `core/portowner.py`, ported to hw-net for the
//! loopback-http credential rule, design-http-allowlist.md §5).
//!
//! Only `/proc/net/tcp` and `/proc/net/tcp6` are read: no socket is opened, no netlink,
//! no `unsafe`. A line that does not parse fails the whole table (a check that cannot read
//! the table must never say "none").
//!
//! 2.0 rule (design §5): the request may go only when at least one listener can take the
//! connection and **every** such listener is ours. 1.x `--port-owner` also trusted root and
//! the `ollama` system user for the chat page; the helper's loopback http is stricter.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

const LISTEN: &str = "0A";

/// A `/proc/net/tcp{,6}` table that does not have the expected shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcNetError;

fn address(text: &str, v6: bool) -> Result<IpAddr, ProcNetError> {
    if text.len() != if v6 { 32 } else { 8 } || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ProcNetError);
    }
    let mut raw = Vec::with_capacity(16);
    for i in (0..text.len()).step_by(8) {
        let word = u32::from_str_radix(&text[i..i + 8], 16).map_err(|_| ProcNetError)?;
        // The kernel prints each 32-bit word in host byte order.
        raw.extend_from_slice(&word.to_ne_bytes());
    }
    Ok(if v6 {
        let b: [u8; 16] = raw.try_into().map_err(|_| ProcNetError)?;
        IpAddr::V6(Ipv6Addr::from(b))
    } else {
        let b: [u8; 4] = raw.try_into().map_err(|_| ProcNetError)?;
        IpAddr::V4(Ipv4Addr::from(b))
    })
}

/// 1.x `listener_uids`: uids of LISTEN sockets on `port` bound to an address in `allowed`.
pub fn listener_uids(
    text: &str,
    port: u16,
    v6: bool,
    allowed: &[IpAddr],
) -> Result<Vec<u32>, ProcNetError> {
    let mut lines = text.lines();
    let header = lines.next().ok_or(ProcNetError)?;
    if header.split_whitespace().next() != Some("sl") {
        return Err(ProcNetError);
    }
    let mut uids = Vec::new();
    for line in lines {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.is_empty() {
            continue;
        }
        if f.len() < 10 || !f[0].ends_with(':') {
            return Err(ProcNetError);
        }
        let (addr, port_text) = f[1].split_once(':').ok_or(ProcNetError)?;
        if port_text.len() != 4 || f[3].len() != 2 {
            return Err(ProcNetError);
        }
        let a = address(addr, v6)?;
        let local_port = u16::from_str_radix(port_text, 16).map_err(|_| ProcNetError)?;
        u8::from_str_radix(f[3], 16).map_err(|_| ProcNetError)?;
        let uid: u32 = f[7].parse().map_err(|_| ProcNetError)?;
        if f[3].eq_ignore_ascii_case(LISTEN) && local_port == port && allowed.contains(&a) {
            uids.push(uid);
        }
    }
    Ok(uids)
}

/// 1.x `_bind_addresses`: (IPv4, IPv6) bind addresses a connection to `target` can reach.
pub fn bind_addresses(target: IpAddr) -> (Vec<IpAddr>, Vec<IpAddr>) {
    match target {
        IpAddr::V4(a) => (
            vec![IpAddr::V4(a), IpAddr::V4(Ipv4Addr::UNSPECIFIED)],
            vec![
                IpAddr::V6(Ipv6Addr::UNSPECIFIED),
                IpAddr::V6(a.to_ipv6_mapped()),
                IpAddr::V6(Ipv4Addr::UNSPECIFIED.to_ipv6_mapped()),
            ],
        ),
        IpAddr::V6(a) => (
            vec![],
            vec![IpAddr::V6(a), IpAddr::V6(Ipv6Addr::UNSPECIFIED)],
        ),
    }
}

/// True when a listener on `target:port` exists and every one is owned by `uid`.
/// `proc_net` is `/proc/net` (a fixture folder in tests). A missing `tcp6` means a kernel
/// without IPv6 (1.x: no IPv6 socket can exist).
pub fn only_ours(
    proc_net: &Path,
    target: IpAddr,
    port: u16,
    uid: u32,
) -> Result<bool, ProcNetError> {
    let (v4, v6) = bind_addresses(target);
    let read = |name: &str| -> Result<Option<String>, ProcNetError> {
        match std::fs::read(proc_net.join(name)) {
            Ok(b) if b.len() <= 16 * 1024 * 1024 => {
                String::from_utf8(b).map(Some).map_err(|_| ProcNetError)
            }
            Ok(_) => Err(ProcNetError),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && name == "tcp6" => Ok(None),
            Err(_) => Err(ProcNetError),
        }
    };
    let mut uids = listener_uids(&read("tcp")?.ok_or(ProcNetError)?, port, false, &v4)?;
    if let Some(t6) = read("tcp6")? {
        uids.extend(listener_uids(&t6, port, true, &v6)?);
    }
    Ok(!uids.is_empty() && uids.iter().all(|u| *u == uid))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";

    fn line(addr: &str, port: u16, st: &str, uid: u32) -> String {
        format!(
            "   0: {addr}:{port:04X} 00000000:0000 {st} 00000000:00000000 00:00000000 00000000  {uid}        0 1 1 0000000000000000 100 0 0 10 0\n"
        )
    }

    fn lo4() -> &'static str {
        if cfg!(target_endian = "little") {
            "0100007F"
        } else {
            "7F000001"
        }
    }

    #[test]
    fn parses_listeners_on_loopback_and_wildcard() {
        let t = format!(
            "{HEADER}{}{}{}{}",
            line(lo4(), 11434, "0A", 1000),
            line("00000000", 11434, "0A", 0),
            line(lo4(), 11434, "01", 2000),
            line(lo4(), 80, "0A", 3000),
        );
        let (v4, _) = bind_addresses(IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(listener_uids(&t, 11434, false, &v4), Ok(vec![1000, 0]));
        assert_eq!(listener_uids(&t, 80, false, &v4), Ok(vec![3000]));
        assert_eq!(listener_uids(&t, 81, false, &v4), Ok(vec![]));
        let l6 = format!(
            "{HEADER}{}",
            line("00000000000000000000000001000000", 11434, "0A", 1000)
        );
        let (_, v6) = bind_addresses(IpAddr::V6(Ipv6Addr::LOCALHOST));
        if cfg!(target_endian = "little") {
            assert_eq!(listener_uids(&l6, 11434, true, &v6), Ok(vec![1000]));
        }
    }

    #[test]
    fn a_malformed_table_fails_whole() {
        let (v4, _) = bind_addresses(IpAddr::V4(Ipv4Addr::LOCALHOST));
        for bad in [
            String::new(),
            "nope\n".to_owned(),
            format!("{HEADER}   0: 0100007F:2CAA\n"),
            format!("{HEADER}{}", line("0100007", 1, "0A", 1)),
            format!("{HEADER}{}", line("0100007G", 1, "0A", 1)),
            format!(
                "{HEADER}{}",
                line(lo4(), 1, "0A", 1000).replace(" 1000 ", " -1 ")
            ),
            format!("{HEADER}{}", line(lo4(), 1, "ZZ", 1)),
            format!(
                "{HEADER}{}",
                line(lo4(), 1, "0A", 1).replace("   0:", "   0")
            ),
        ] {
            assert_eq!(
                listener_uids(&bad, 1, false, &v4),
                Err(ProcNetError),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn only_ours_on_fixture_tables() {
        let d = std::env::temp_dir().join(format!("hw-net-po-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
        std::fs::write(
            d.join("tcp"),
            format!("{HEADER}{}", line(lo4(), 9000, "0A", 1000)),
        )
        .unwrap();
        assert_eq!(
            only_ours(&d, lo, 9000, 1000),
            Ok(true),
            "no tcp6 = no IPv6 sockets"
        );
        assert_eq!(
            only_ours(&d, lo, 9000, 1001),
            Ok(false),
            "another uid's listener"
        );
        assert_eq!(only_ours(&d, lo, 9001, 1000), Ok(false), "no listener");
        // A second listener of another uid on the wildcard (v6 dual stack) spoils it.
        std::fs::write(
            d.join("tcp6"),
            format!(
                "{HEADER}{}",
                line("00000000000000000000000000000000", 9000, "0A", 0)
            ),
        )
        .unwrap();
        assert_eq!(only_ours(&d, lo, 9000, 1000), Ok(false));
        std::fs::write(d.join("tcp6"), "garbage").unwrap();
        assert_eq!(only_ours(&d, lo, 9000, 1000), Err(ProcNetError));
        std::fs::remove_file(d.join("tcp")).unwrap();
        assert_eq!(only_ours(&d, lo, 9000, 1000), Err(ProcNetError));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
