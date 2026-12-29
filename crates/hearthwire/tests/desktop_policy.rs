//! Task 038: what the desktop commands may never do, read from the source; and whom
//! the chat page trusts with a local port.

mod common;

use std::path::PathBuf;

use common::{code, non_test, non_test_files, root, strings};
use hw_desktop::json::J;
use hw_desktop::portowner::{self, Places};

/// The program code of every crate but its tests, with each file's path below the root.
fn sources() -> Vec<(String, String)> {
    let mut out: Vec<_> = non_test_files()
        .into_iter()
        .filter(|p| {
            let kits = ["testkit.rs", "testwallet.rs", "testkeyring.rs"];
            p.file_name().is_none_or(|n| !kits.iter().any(|k| n == *k))
        })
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

/// Task 039: no passphrase and no key in this process. hw-vault has no way to read a pipe: its
/// ends go from `std::io::pipe` into `Ends`, which only `Step::start` takes, and one `splice`
/// has the kernel move a counted key from one pipe to the next. The files it reads, all
/// through `open_read` and with a limit: the relay's marker, the config a new slot is a copy
/// of (its master key is wrapped with the passphrase), the name of the default keyring, and
/// the first 32 bytes of that keyring.
#[test]
fn the_vault_code_reads_no_pipe() {
    let all = sources();
    let ours: Vec<_> = all
        .iter()
        .filter(|(n, _)| n.starts_with("hw-vault/"))
        .cloned()
        .collect();
    assert_eq!(ours.len(), 15);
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
        "fs::read",
        "tee(",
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
    // Nor by the name of an open file.
    for p in non_test_files() {
        let texts = strings(&non_test(&std::fs::read_to_string(&p).unwrap()));
        let by_name = |s: &String| s.contains("/proc/self/fd") || s.contains("/dev/fd");
        let kit = p.file_name().unwrap().to_str().unwrap().starts_with("test");
        let ours = p.to_str().unwrap().contains("/hw-vault/") && !kit;
        assert!(!(ours && texts.iter().any(by_name)), "{}", p.display());
    }
    let count = |word: &str| -> usize { ours.iter().map(|(_, c)| c.matches(word).count()).sum() };
    // Five pipes (the new passphrase; KDE Wallet: a new key, a stored one; the keyring: what a
    // tool prints, the counted key), one place that takes their ends, one start with the
    // contract's check before it.
    assert_eq!(count("io::pipe()"), 5);
    assert_eq!(count("Step::start("), 1);
    // Each is made, and goes into `Ends` or, at once, to who asked for it.
    assert_eq!(count("reader"), 8);
    assert_eq!(count("Some(reader.into())"), 2);
    assert_eq!(count("Ok(reader.into())"), 1);
    assert_eq!(count("writer"), 11);
    assert_eq!(count("Some(writer.into())"), 4);
    assert_eq!(count("drop(writer)"), 1);
    // That one: the stored key, only ever another program's stdin.
    assert_eq!(count("entry_pipe("), 6);
    assert_eq!(count("fn entry_pipe("), 3);
    let handed = count("stdin: Some(self.entry_pipe(");
    assert_eq!(handed + count("stdin: Some(store.entry_pipe("), 2);
    let of = |name: &str| &ours.iter().find(|(n, _)| n.ends_with(name)).unwrap().1;
    // The third, and the keyring's other keys: counted and moved by `exact_key`, the one place
    // that uses rustix here, then the stdin of `store`.
    let keyring = of("/keyring.rs");
    let here = |word: &str| (count(word), keyring.matches(word).count());
    assert_eq!(here("rustix"), (2, 2));
    assert_eq!(here("ioctl_fionread"), (2, 2));
    assert_eq!(here("ioctl_fionread(source)"), (1, 1));
    assert_eq!(here("splice"), (2, 2));
    assert_eq!(here("splice(source, None, &writer, None, left,"), (1, 1));
    assert_eq!(here("exact_key("), (2, 2));
    assert_eq!(here("exact_key(&reader)"), (1, 1));
    assert_eq!(here("Ok(key.into())"), (1, 1));
    assert_eq!(here("stdin: Some(key)"), (1, 1));
    // The files, by name.
    let reads = |name: &str, word: &str| of(name).matches(word).count();
    assert_eq!(count("read_capped"), 3);
    for name in ["/flow.rs", "/slot.rs", "/keyringfile.rs"] {
        assert_eq!(reads(name, "read_capped"), 1, "{name}");
    }
    assert_eq!(count("read_head"), 1);
    assert_eq!(reads("/keyringfile.rs", "read_head::<HEAD>("), 1);
    assert_eq!(reads("/keyringfile.rs", "const HEAD: usize = 32;"), 1);
    assert_eq!(
        reads("/keyringfile.rs", "const MAX_NAME_FILE: u64 = 256;"),
        1
    );
    assert_eq!(
        uses(&all, "read_head"),
        ["hw-core/src/dirops.rs", "hw-vault/src/keyringfile.rs"]
    );
    assert_eq!(count(".kit.start("), 1);
    // `ask`: the version line, and qdbus6's and busctl's answers.
    assert_eq!(count("kit.run("), 1);
    for (name, check, start) in [
        ("fn begin(", "contract::check(", ".kit.start("),
        ("fn ask(", "contract::check_question(", ".kit.run("),
    ] {
        let (_, body) = of("/programs.rs").split_once(name).unwrap();
        let body = &body[..body.find("\n    }").unwrap()];
        let check = body.find(check).expect("the check");
        assert!(check < body.find(start).unwrap(), "{name}");
    }
    // The relay prints nothing: its stdout is only looked at.
    let relay = of("/relay.rs");
    assert_eq!(count("stdout()"), 1);
    assert!(relay.contains("dirops::meta(std::io::stdout())"));
}

/// A front end gets the store of its own mode, made in one place (and KDE Wallet for the purge,
/// which returns before that in the app).
#[test]
fn each_front_end_has_one_store() {
    let all = sources();
    assert_eq!(uses(&all, "Keyring::new("), ["hw-vault/src/store.rs"]);
    assert_eq!(
        uses(&all, "Wallet::new("),
        ["hw-vault/src/purge.rs", "hw-vault/src/store.rs"]
    );
    let code = |name: &str| &all.iter().find(|(n, _)| n == name).unwrap().1;
    let store = code("hw-vault/src/store.rs");
    assert!(store.contains("Mode::Plasma => Self::Wallet(Wallet::new(run)),"));
    assert!(store.contains("Mode::App => Self::Keyring(Keyring::new(run)),"));
}

/// Every command does its job: nothing replies, or is said to reply, that it is still to come.
#[test]
fn nothing_is_left_for_later() {
    let word = ["not", "yet"].join("-");
    let mut files = Vec::new();
    for top in ["crates", "docs"] {
        let mut folders = vec![root().join(top)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "rs" || e == "md") {
                    files.push(path);
                }
            }
        }
    }
    assert!(files.len() > 100);
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&word), "{}", path.display());
    }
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

/// 036 review I4: the chat page trusts root and the `ollama` account too, and nobody else;
/// each of them gets its own word.
#[test]
fn who_the_chat_page_trusts_with_a_local_port() {
    let d = std::env::temp_dir().join(format!("hw-port-rule-{}", std::process::id()));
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
    for (who, uid, word) in [
        ("the user", 1000, "self"),
        ("root", 0, "system"),
        ("the ollama account", 970, "system"),
        ("another user", 1001, "other"),
    ] {
        let table = format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   \
             0: {loopback}:2CAA 00000000:0000 0A 00000000:00000000 00:00000000 00000000  {uid}        0 1 1 0 100 0 0 10 0\n"
        );
        std::fs::write(d.join("tcp"), table).unwrap();
        let reply = portowner::run(11434, None, &places);
        assert_eq!(reply.get("owner").and_then(J::as_str), Some(word), "{who}");
    }
    std::fs::remove_dir_all(&d).unwrap();
}
