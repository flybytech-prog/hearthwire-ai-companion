//! Task 038: what the desktop commands may never do, read from the source; and the one
//! rule that must stay different from the network code's.

mod common;

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

use common::{code, non_test, non_test_files, root, strings};
use hw_desktop::json::J;
use hw_desktop::portowner::{self, Places};

/// The program code of every crate but its tests, with each file's path below the root.
fn sources() -> Vec<(String, String)> {
    let mut out: Vec<_> = non_test_files()
        .into_iter()
        .filter(|p| p.file_name().is_none_or(|n| n != "testkit.rs"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            let name = p.display().to_string();
            let name = name.rsplit("/crates/").next().unwrap().to_owned();
            (name, code(&non_test(&text)))
        })
        .collect();
    out.sort();
    assert!(out.iter().any(|(n, _)| n == "hw-desktop/src/webdata.rs"));
    out
}

/// Where a word is in the code.
fn uses(sources: &[(String, String)], word: &str) -> Vec<String> {
    let found = sources.iter().filter(|(_, c)| c.contains(word));
    found.map(|(n, _)| n.clone()).collect()
}

/// The desktop commands have no way to a network, and start programs only through
/// hw-core's runner (its environment, group and time rules).
#[test]
fn no_network_and_one_way_to_start_a_program() {
    let all = sources();
    let ours: Vec<_> = all
        .iter()
        .filter(|(n, _)| n.starts_with("hw-desktop/"))
        .cloned()
        .collect();
    assert!(ours.len() > 15);
    for word in [
        "hw_net",
        "transport",
        "Transport",
        "std::net::Tcp",
        "TcpStream",
        "TcpListener",
        "UdpSocket",
        "UnixStream",
        "std::process::Command",
        "Command::new",
        "set_var",
        "remove_var",
        "println!",
        "eprintln!",
        "print!",
        "stdout",
        "stderr",
    ] {
        assert_eq!(uses(&ours, word), [""; 0], "{word}");
    }
    let runs = uses(&ours, "tool::run(");
    assert_eq!(runs, ["hw-desktop/src/base.rs"]);
    let manifest = std::fs::read_to_string(root().join("crates/hw-desktop/Cargo.toml")).unwrap();
    let (_, deps) = manifest.split_once("[dependencies]").unwrap();
    let names: Vec<&str> = deps
        .lines()
        .take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split(['.', ' ', '=']).next())
        .filter(|n| !n.is_empty() && !n.starts_with('#'))
        .collect();
    assert_eq!(names, ["serde", "serde_json", "hw-core", "hw-contract"]);
}

/// Task 039: no passphrase in this process. hw-vault has no way to read a pipe: its ends go
/// from `std::io::pipe` into `Ends`, which only `Step::start` takes. The one file it reads is
/// the relay's marker, through `open_read`.
#[test]
fn the_vault_code_reads_no_pipe() {
    let all = sources();
    let ours: Vec<_> = all
        .iter()
        .filter(|(n, _)| n.starts_with("hw-vault/"))
        .cloned()
        .collect();
    assert_eq!(ours.len(), 5);
    for word in [
        "Command",
        ".read(",
        "read_to_",
        "read_exact",
        "read_line",
        "BufRead",
        "io::Read",
        "io::read",
        "io::copy",
        "splice",
        "File::from",
        "as_fd",
        "AsFd",
        "as_raw_fd",
        "try_clone",
        "dup",
        "Stdio",
        "set_var",
        "println!",
        "eprintln!",
        "print!",
        "stderr",
        "hw_net",
        "adopt_orphans",
        "reap_adopted",
    ] {
        assert_eq!(uses(&ours, word), [""; 0], "{word}");
    }
    let count = |word: &str| -> usize { ours.iter().map(|(_, c)| c.matches(word).count()).sum() };
    // One pipe, one place that takes its ends, one start with the contract's check before it.
    assert_eq!(count("io::pipe()"), 1);
    assert_eq!(count("Step::start("), 1);
    assert_eq!(count("reader"), 2);
    assert_eq!(count("writer"), 3);
    assert_eq!(count("read_capped"), 1);
    assert_eq!(count(".kit.start("), 1);
    // `is_new`: the version line, checked too.
    assert_eq!(count("kit.run("), 1);
    let flow = &ours.iter().find(|(n, _)| n.ends_with("flow.rs")).unwrap().1;
    let (_, begin) = flow.split_once("fn begin(").unwrap();
    let begin = &begin[..begin.find("\n    }").unwrap()];
    let check = begin.find("contract::check(").expect("the check");
    assert!(check < begin.find(".kit.start(").unwrap());
    // The relay prints nothing: its stdout is only looked at.
    let relay = &ours
        .iter()
        .find(|(n, _)| n.ends_with("relay.rs"))
        .unwrap()
        .1;
    assert_eq!(count("stdout()"), 1);
    assert!(relay.contains("dirops::meta(std::io::stdout())"));
}

/// An open folder's daemon is an orphan by design: only a usage run adopts those (and ends
/// them), and the front, the worker and the relay come before that point.
#[test]
fn only_a_usage_run_adopts_orphans() {
    let all = sources();
    let users = ["hearthwire/src/main.rs", "hw-core/src/program.rs"];
    assert_eq!(uses(&all, "program::adopt_orphans("), users[..1]);
    let main = &all.iter().find(|(n, _)| n == users[0]).unwrap().1;
    assert_eq!(main.matches("adopt_orphans(").count(), 1);
    let (_, body) = main.split_once("fn provider_run(").unwrap();
    let body = &body[..body.find("\n}").unwrap()];
    assert!(body.contains("adopt_orphans("));
    assert_eq!(
        uses(&all, "run_again("),
        ["hw-core/src/tool.rs", "hw-vault/src/worker.rs"]
    );
}

/// A POSIX lock belongs to the process, and closing any descriptor of the file drops it:
/// the probe may only look at files we never lock that way. So nobody takes one, and only
/// the web-data cleanup probes (the browser engine's files, never ours).
#[test]
fn one_probe_and_no_posix_lock_of_ours() {
    let all = sources();
    assert_eq!(uses(&all, "fcntl_lock"), ["hw-core/src/dirops.rs"]);
    assert_eq!(
        uses(&all, "is_locked("),
        ["hw-core/src/dirops.rs", "hw-desktop/src/webdata.rs"]
    );
    let dirops = &all
        .iter()
        .find(|(n, _)| n.ends_with("dirops.rs"))
        .unwrap()
        .1;
    // The probe's lock and its unlock, nothing else.
    assert_eq!(dirops.matches("fcntl_lock(").count(), 2);
    let (_, probe) = dirops.split_once("fn is_locked(").unwrap();
    let probe = &probe[..probe.find("\n}").unwrap()];
    assert_eq!(probe.matches("fcntl_lock(").count(), 2);
}

/// The helper closes itself to the user's other programs before it does anything else, for
/// every command and only there: a handle on its memory opened earlier would stay good.
#[test]
fn not_dumpable_comes_first() {
    let all = sources();
    let of = |name: &str| &all.iter().find(|(n, _)| n == name).unwrap().1;
    let (_, main) = of("hearthwire/src/main.rs").split_once("fn main(").unwrap();
    let (_, body) = main.split_once('{').unwrap();
    let first = body.split_once(';').unwrap().0;
    let first: String = first.split_whitespace().collect();
    assert_eq!(first, "let_=hw_core::tool::not_dumpable()");
    assert_eq!(
        uses(&all, "not_dumpable("),
        ["hearthwire/src/main.rs", "hw-sys/src/lib.rs"]
    );
}

/// 1.x test_argv_never_chooses_the_front_end: one variable, read in one place, and no
/// option that names it.
#[test]
fn only_the_environment_chooses_the_front_end() {
    let mut holders = Vec::new();
    for p in non_test_files() {
        let text = std::fs::read_to_string(&p).unwrap();
        for s in strings(&non_test(&text)) {
            if s.contains("HEARTHWIRE_FRONTEND") {
                holders.push(p.file_name().unwrap().to_str().unwrap().to_owned());
            }
            let option = s.starts_with("--") && s != "--omarchy-setup" && !s.contains(' ');
            let names = ["front", "askpass", "hypr", "omarchy"];
            let bad = option && (s == "--app" || names.iter().any(|n| s.contains(n)));
            assert!(!bad, "{}: {s}", p.display());
        }
    }
    assert_eq!(holders, ["frontend.rs"]);
}

/// 036 review I4: the chat page trusts root and the `ollama` account too; the check before
/// a credential goes out (hw-net) trusts this user alone.
#[test]
fn the_two_port_rules_stay_different() {
    let d = std::env::temp_dir().join(format!("hw-two-rules-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("passwd"), "ollama:x:970:970::/:/bin/false\n").unwrap();
    let little_endian = cfg!(target_endian = "little");
    let places = Places {
        proc_net: PathBuf::from(&d),
        passwd: d.join("passwd"),
        uid: 1000,
        little_endian,
    };
    let loopback = if little_endian {
        "0100007F"
    } else {
        "7F000001"
    };
    for (uid, word, ours) in [
        (1000, "self", true),
        (0, "system", false),
        (970, "system", false),
        (1001, "other", false),
    ] {
        let table = format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   \
             0: {loopback}:2CAA 00000000:0000 0A 00000000:00000000 00:00000000 00000000  {uid}        0 1 1 0 100 0 0 10 0\n"
        );
        std::fs::write(d.join("tcp"), table).unwrap();
        let reply = portowner::run(11434, None, &places);
        assert_eq!(reply.get("owner").and_then(J::as_str), Some(word), "{uid}");
        let local = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let net = hw_net::portowner::only_ours(&d, local, 11434, 1000);
        assert_eq!(net, Ok(ours), "{uid}");
    }
    std::fs::remove_dir_all(&d).unwrap();
}
