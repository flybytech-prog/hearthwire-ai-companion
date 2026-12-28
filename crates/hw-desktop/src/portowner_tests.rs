//! 1.x tests/test_port_owner.py.
use super::*;
use crate::testkit::{scratch, write};

const ME: u32 = 1000;
const OTHER: u32 = 1001;
const OLLAMA: u32 = 950;
const PORT: u16 = 11434;
const HTTP: u16 = 3000;
const LAN: &str = "192.168.1.20";
const LAN6: &str = "fd00::20";
type Socket<'a> = (&'a str, u16, &'a str, u32);

fn kernel_hex(address: &str) -> String {
    let bytes = match address.parse().unwrap() {
        IpAddr::V4(a) => a.octets().to_vec(),
        IpAddr::V6(a) => a.octets().to_vec(),
    };
    bytes
        .chunks(4)
        .map(|w| format!("{:08X}", u32::from_le_bytes(w.try_into().unwrap())))
        .collect()
}

fn tcp(sockets: &[Socket<'_>]) -> String {
    let mut s = String::from(
        "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n",
    );
    for (i, (a, port, state, uid)) in sockets.iter().enumerate() {
        s += &format!(
            "  {i:>2}: {}:{port:04X} 00000000:0000 {state} 00000000:00000000 00:00000000 00000000 {uid:>5}        0 4000{i} 1 0000000000000000 100 0 0 10 0\n",
            kernel_hex(a)
        );
    }
    s
}

fn fib_trie(local: &[(&str, u32)], extra: &str) -> String {
    let leaves: String = local
        .iter()
        .map(|(a, p)| format!("        |-- {a}\n           /{p} host LOCAL\n"))
        .collect();
    let t = format!(
        "  +-- 0.0.0.0/0 3 0 5\n     |-- 0.0.0.0\n        /0 universe UNICAST\n     +-- 127.0.0.0/8 2 0 2\n        +-- 127.0.0.0/31 1 0 0\n           |-- 127.0.0.0\n              /8 host LOCAL\n           |-- 127.0.0.1\n              /32 host LOCAL\n        |-- 127.255.255.255\n           /32 link BROADCAST\n     +-- 192.168.1.0/24 2 0 2\n        |-- 192.168.1.0\n           /24 link UNICAST\n        |-- 192.168.1.255\n           /32 link BROADCAST\n{leaves}{extra}"
    );
    format!("Main:\n{t}Local:\n{t}")
}

fn flat6(a: &str) -> String {
    format!("{:032x}", a.parse::<Ipv6Addr>().unwrap().to_bits())
}

fn if_inet6(more: &[&str]) -> String {
    let mut s = format!("{} 01 80 10 80       lo\n", flat6("::1"));
    for a in more {
        s += &format!("{} 02 40 00 80     eth0\n", flat6(a));
    }
    s
}

fn ipv6_route(more: &[(&str, u32, u32)]) -> String {
    let mut s = String::new();
    for (a, p, flags) in [("::1", 128, 0x8020_0001)].iter().chain(more) {
        let z = "0".repeat(32);
        s += &format!(
            "{} {p:02x} {z} 00 {z} 00000000 00000002 00000000 {flags:08x}     eth0\n",
            flat6(a)
        );
    }
    s
}

struct Fx(Places);

fn fx(tag: &str) -> Fx {
    let root = scratch(tag);
    let passwd = root.join("passwd");
    write(
        &passwd,
        format!("root:x:0:0::/root:/bin/sh\nollama2:x:{OTHER}:951::/:/bin/false\nollama:x:{OLLAMA}:950::/:/bin/false\n").as_bytes(),
    );
    let f = Fx(Places {
        proc_net: root.join("net"),
        passwd,
        uid: ME,
        little_endian: true,
    });
    f.set("tcp", &tcp(&[]));
    f.set("tcp6", &tcp(&[]));
    f.set("fib_trie", &fib_trie(&[], ""));
    f.set("if_inet6", &if_inet6(&[]));
    f.set("ipv6_route", &ipv6_route(&[]));
    f
}

impl Fx {
    fn set(&self, name: &str, text: &str) {
        write(&self.0.proc_net.join(name), text.as_bytes());
    }
    fn drop(&self, name: &str) {
        std::fs::remove_file(self.0.proc_net.join(name)).unwrap();
    }
    fn tables(&self, v4: &[Socket<'_>], v6: &[Socket<'_>]) {
        self.set("tcp", &tcp(v4));
        self.set("tcp6", &tcp(v6));
    }
    /// The owner word, or `unreadable`.
    fn word(&self, port: u16, address: Option<&str>) -> String {
        let r = run(port, address.map(|a| private_address(a).unwrap()), &self.0);
        let ok = r.get("ok").unwrap().as_bool().unwrap();
        let w = r.get(if ok { "owner" } else { "error" }).unwrap();
        w.as_str().unwrap().to_owned()
    }
    fn at(&self, v4: &[Socket<'_>], v6: &[Socket<'_>]) -> String {
        self.tables(v4, v6);
        self.word(PORT, None)
    }
}

/// The trust rule: self, root and the `ollama` account; any other listener wins.
#[test]
fn owners() {
    let f = fx("po-owners");
    let l = "127.0.0.1";
    assert_eq!(f.at(&[], &[]), "none");
    assert_eq!(f.at(&[(l, PORT, "0A", ME)], &[]), "self");
    assert_eq!(f.at(&[(l, PORT, "0A", OLLAMA)], &[]), "system");
    assert_eq!(f.at(&[(l, PORT, "0A", 0)], &[]), "system");
    assert_eq!(f.at(&[(l, PORT, "0A", OTHER)], &[]), "other");
    assert_eq!(
        f.at(&[(l, PORT, "0A", ME)], &[("::1", PORT, "0A", OLLAMA)]),
        "system"
    );
    for t in [ME, OLLAMA, 0] {
        assert_eq!(
            f.at(&[(l, PORT, "0A", t)], &[("::", PORT, "0A", OTHER)]),
            "other"
        );
    }
    // Other lines are other accounts' (a Latin-1 name) or broken: they neither hide `ollama`
    // nor pass for it.
    for line in [
        "jose:x:1001:1001:Jos\u{e9}:/home:/bin/sh",
        "jose:x:1001:1001:\u{ff}:ollama:x:1001:1001",
        "ollama",
        "ollama:x",
        "ollama:x:",
        "ollama:x:1001",
        "ollama:x:1001:",
        "ollama:x:+1001:1001::/:/bin/sh",
        "ollama:x:1001 :1001::/:/bin/sh",
        "ollama:x:\u{e9}1001:1001::/:/bin/sh",
        "ollama:x:4294968297:1001::/:/bin/sh",
        "ollama\u{e9}:x:1001:1001::/:/bin/sh",
        "#ollama:x:1001:1001::/:/bin/sh",
        ":ollama:x:1001:1001::/:/bin/sh",
        "",
    ] {
        // Latin-1: one byte per character.
        let mut data: Vec<u8> = line.chars().map(|c| u8::try_from(c).unwrap()).collect();
        data.extend(format!("\nollama:x:{OLLAMA}:{OLLAMA}::/:/bin/false\n").bytes());
        write(&f.0.passwd, &data);
        assert_eq!(f.at(&[(l, PORT, "0A", OLLAMA)], &[]), "system", "{line}");
        assert_eq!(f.at(&[(l, PORT, "0A", OTHER)], &[]), "other", "{line}");
    }
    // Without an `ollama` account its uid is nobody's.
    write(&f.0.passwd, b"root:x:0:0::/root:/bin/sh\n");
    assert_eq!(f.at(&[(l, PORT, "0A", OLLAMA)], &[]), "other");
    assert_eq!(f.at(&[(l, PORT, "0A", 0)], &[]), "system");
}

#[test]
fn which_sockets_count() {
    let f = fx("po-sockets");
    for a in ["127.0.0.1", "0.0.0.0"] {
        assert_eq!(f.at(&[(a, PORT, "0A", OTHER)], &[]), "other", "{a}");
    }
    for a in ["::1", "::", "::ffff:127.0.0.1", "::ffff:0.0.0.0"] {
        assert_eq!(f.at(&[], &[(a, PORT, "0A", OTHER)]), "other", "{a}");
    }
    assert_eq!(
        f.at(
            &[
                ("127.0.0.2", PORT, "0A", OTHER),
                ("192.168.1.5", PORT, "0A", OTHER)
            ],
            &[
                ("fe80::1", PORT, "0A", OTHER),
                ("::ffff:192.168.1.5", PORT, "0A", OTHER)
            ]
        ),
        "none"
    );
    for state in ["01", "02", "06", "07", "08"] {
        assert_eq!(f.at(&[("127.0.0.1", PORT, state, OTHER)], &[]), "none");
    }
    assert_eq!(
        f.at(
            &[
                ("127.0.0.1", PORT + 1, "0A", OTHER),
                ("127.0.0.1", PORT - 1, "0A", OTHER)
            ],
            &[]
        ),
        "none"
    );
    assert_eq!(f.word(PORT + 1, None), "other");
    // A mixed table: other ports, connections on the port itself, the real server.
    assert_eq!(
        f.at(
            &[
                ("127.0.0.1", 631, "0A", 0),
                ("127.0.0.1", 34525, "0A", 954),
                ("127.0.0.1", PORT, "0A", OLLAMA),
                ("127.0.0.1", PORT, "01", OTHER),
                ("127.0.0.1", PORT, "06", OTHER),
                ("0.0.0.0", 22, "0A", 0)
            ],
            &[("::", 5355, "0A", 974), ("::1", 631, "0A", 0)]
        ),
        "system"
    );
    // Lower-case hex; a big-endian host.
    let t = tcp(&[("127.0.0.1", PORT, "0A", OTHER)]);
    f.tables(&[], &[]);
    f.set("tcp", &t.replace(" 0A ", " 0a ").replace(":2CAA", ":2caa"));
    assert_eq!(f.word(PORT, None), "other");
    let mut big = fx("po-big");
    big.0.little_endian = false;
    big.set("tcp", &t.replace("0100007F:", "7F000001:"));
    assert_eq!(big.word(PORT, None), "other");
}

/// Fail closed: a table that cannot be read or parsed is never "none".
#[test]
fn an_odd_table_is_unreadable() {
    let f = fx("po-odd");
    f.tables(&[("127.0.0.1", PORT, "0A", OLLAMA)], &[]);
    f.drop("tcp6");
    assert_eq!(f.word(PORT, None), "system", "no IPv6 in the kernel");
    std::fs::create_dir(f.0.proc_net.join("tcp6")).unwrap();
    assert_eq!(f.word(PORT, None), "unreadable");
    std::fs::remove_dir(f.0.proc_net.join("tcp6")).unwrap();
    f.drop("tcp");
    assert_eq!(f.word(PORT, None), "unreadable");
    let t = tcp(&[("127.0.0.1", PORT, "0A", OTHER)]);
    let short = t.lines().next().unwrap().to_owned() + "\n   0: 0100007F:2CAA 00000000:0000 0A\n";
    for bad in [
        String::new(),
        "\n".into(),
        "garbage\n".into(),
        short,
        t.replace("0100007F", "100007F"),
        t.replace(":2CAA", ":2CAAA"),
        t.replace("0100007F", "0100007G"),
        t.replace(" 1001 ", " ollama "),
        t.replace(" 1001 ", " -1 "),
        t.replace(" 0A ", " LISTEN "),
        t.replace("  sl", "\u{e9} sl"),
    ] {
        f.set("tcp", &bad);
        assert_eq!(f.word(PORT, None), "unreadable", "{bad}");
    }
    // An IPv4-wide address in tcp6.
    f.tables(&[], &[]);
    f.set("tcp6", &t);
    assert_eq!(f.word(PORT, None), "unreadable");
}

#[test]
fn the_arguments() {
    for (t, v) in [("1", 1), ("11434", 11434), ("65535", 65535)] {
        assert_eq!(parse_port(t), Some(v));
    }
    for bad in [
        "0",
        "65536",
        "-1",
        "+1",
        " 1",
        "1 ",
        "011434",
        "1_0",
        "x",
        "",
        "99999999999",
    ] {
        assert_eq!(parse_port(bad), None, "{bad:?}");
    }
    for ok in [
        "192.168.1.20",
        "10.0.0.0",
        "10.255.255.255",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.0.0",
        "[fd00::20]",
        "[fc00::]",
        "[fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff]",
        "[fd00:ec1::1]",
        "[fd00:ec3::1]",
    ] {
        assert!(private_address(ok).is_some(), "{ok}");
    }
    for bad in [
        "",
        "localhost",
        "127.0.0.1",
        "0.0.0.0",
        "8.8.8.8",
        "100.64.0.1",
        "169.254.169.254",
        "172.15.255.255",
        "172.32.0.0",
        "192.169.0.1",
        "192.168.1.020",
        "192.168.01.1",
        "192.168.1",
        "192.168.1.20.",
        "0xc0.168.1.20",
        "3232235796",
        " 192.168.1.20",
        "192.168.1.20 ",
        "192.168.1.256",
        "192.168.1.20:3000",
        "[192.168.1.20]",
        "fd00::20",
        "[FD00::20]",
        "[fd00:0::20]",
        "[fd00::0:20]",
        "[fd00:ec2::254]",
        "[fd00:ec2::]",
        "[fe80::1]",
        "[::1]",
        "[::]",
        "[2001:db8::1]",
        "[::ffff:192.168.1.20]",
        "[::ffff:c0a8:114]",
        "[fd00::20%25eth0]",
        "[fd00::20]:3000",
        "[[fd00::20]]",
        "[fd00::1::2]",
        "[fd000::1]",
        "nas.local",
        "-1",
    ] {
        assert_eq!(private_address(bad), None, "{bad}");
    }
}

/// Another machine's address is `remote`, whoever listens here (a non-local bind too).
#[test]
fn an_address_of_another_machine_is_remote() {
    let f = fx("po-remote");
    f.tables(
        &[("0.0.0.0", HTTP, "0A", OTHER), (LAN, HTTP, "0A", OTHER)],
        &[("::", HTTP, "0A", OTHER), (LAN6, HTTP, "0A", OTHER)],
    );
    let six = format!("[{LAN6}]");
    assert_eq!(f.word(HTTP, Some(LAN)), "remote");
    assert_eq!(f.word(HTTP, Some(&six)), "remote");
    for route in [
        " link UNICAST",
        " link BROADCAST",
        " universe UNICAST",
        " host type 12",
    ] {
        let extra = format!("        |-- {LAN}\n           /32{route}\n");
        f.set("fib_trie", &fib_trie(&[], &extra));
        assert_eq!(f.word(HTTP, Some(LAN)), "remote", "{route}");
    }
}

#[test]
fn an_own_address_counts_its_listeners_and_the_wildcards() {
    let f = fx("po-own");
    let six = format!("[{LAN6}]");
    f.set("fib_trie", &fib_trie(&[(LAN, 32)], ""));
    f.set("if_inet6", &if_inet6(&[LAN6]));
    for (a, v6) in [
        (LAN, false),
        ("0.0.0.0", false),
        ("::", true),
        ("::ffff:192.168.1.20", true),
        ("::ffff:0.0.0.0", true),
    ] {
        let s = [(a, HTTP, "0A", OTHER)];
        if v6 {
            f.tables(&[], &s);
        } else {
            f.tables(&s, &[]);
        }
        assert_eq!(f.word(HTTP, Some(LAN)), "other", "{a}");
    }
    for (uid, want) in [(ME, "self"), (OLLAMA, "system"), (0, "system")] {
        f.tables(&[(LAN, HTTP, "0A", uid)], &[(LAN6, HTTP, "0A", uid)]);
        assert_eq!(f.word(HTTP, Some(LAN)), want);
        assert_eq!(f.word(HTTP, Some(&six)), want);
    }
    f.tables(
        &[
            ("127.0.0.1", HTTP, "0A", OTHER),
            ("192.168.1.21", HTTP, "0A", OTHER),
            (LAN, HTTP + 1, "0A", OTHER),
            (LAN, HTTP, "01", OTHER),
        ],
        &[
            ("::1", HTTP, "0A", OTHER),
            ("fd00::21", HTTP, "0A", OTHER),
            ("::ffff:192.168.1.21", HTTP, "0A", OTHER),
        ],
    );
    assert_eq!(f.word(HTTP, Some(LAN)), "none");
    assert_eq!(f.word(HTTP, Some(&six)), "none");
    // An IPv6 address is never reached through an IPv4 listener.
    f.tables(&[("0.0.0.0", HTTP, "0A", OTHER)], &[("::", HTTP, "0A", ME)]);
    assert_eq!(f.word(HTTP, Some(&six)), "self");
}

#[test]
fn local_ranges_and_other_tables() {
    let f = fx("po-range");
    f.tables(
        &[("0.0.0.0", HTTP, "0A", OTHER)],
        &[("::", HTTP, "0A", OTHER)],
    );
    f.set("fib_trie", &fib_trie(&[("192.168.1.0", 24)], ""));
    assert_eq!(f.word(HTTP, Some(LAN)), "other");
    assert_eq!(f.word(HTTP, Some("192.168.2.20")), "remote");
    let more = "Id 100:\n  +-- 10.0.0.0/8 2 0 2\n     |-- 10.0.0.5\n        /32 host LOCAL tos=4\n";
    f.set("fib_trie", &(fib_trie(&[], "") + more));
    assert_eq!(f.word(HTTP, Some("10.0.0.5")), "other");
    f.set(
        "ipv6_route",
        &ipv6_route(&[("fd00::", 64, 0x8020_0001), ("fd01::", 64, 0x0020_0001)]),
    );
    assert_eq!(f.word(HTTP, Some(&format!("[{LAN6}]"))), "other");
    assert_eq!(f.word(HTTP, Some("[fd01::20]")), "remote");
}

#[test]
fn an_odd_address_table_is_unreadable() {
    let f = fx("po-routes");
    f.tables(&[("0.0.0.0", HTTP, "0A", ME)], &[("::", HTTP, "0A", ME)]);
    let good = fib_trie(&[], "");
    for bad in [
        String::new(),
        "Main:\n  +-- 0.0.0.0/0 3 0 5\n".into(),
        good.clone() + "garbage\n",
        "Main:\n           /32 host LOCAL\n".into(),
        good.clone() + "     |-- 999.1.1.1\n        /32 host LOCAL\n",
        good.clone() + "     |-- 10.0.0.1\n        /33 host LOCAL\n",
        good.replace("/8 host LOCAL", "/8 host local"),
    ] {
        f.set("fib_trie", &bad);
        assert_eq!(f.word(HTTP, Some(LAN)), "unreadable", "{bad}");
    }
    f.drop("fib_trie");
    assert_eq!(f.word(HTTP, Some(LAN)), "unreadable");
    let six = format!("[{LAN6}]");
    let z = "0".repeat(32);
    for (name, bad) in [
        ("if_inet6", "zz\n".to_owned()),
        ("if_inet6", format!("{z} 01 80 10\n")),
        ("ipv6_route", format!("{z} 80 x\n")),
        ("ipv6_route", ipv6_route(&[]).replacen(" 80 ", " 81 ", 1)),
    ] {
        let g = fx("po-routes6");
        g.set(name, &bad);
        assert_eq!(g.word(HTTP, Some(&six)), "unreadable", "{name}: {bad}");
        g.drop(name);
        assert_eq!(g.word(HTTP, Some(&six)), "unreadable", "no {name}");
    }
    // A bad socket table, for an own address too.
    let g = fx("po-routes7");
    g.set("fib_trie", &fib_trie(&[(LAN, 32)], ""));
    g.set("tcp", "not a table\n");
    assert_eq!(g.word(HTTP, Some(LAN)), "unreadable");
}
