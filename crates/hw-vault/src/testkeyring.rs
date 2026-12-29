//! The Secret Service keyring for the tests: stand-ins for secret-tool and busctl on a
//! `Store` of its own (testwallet.rs), as measured with gnome-keyring (1.x task 014).

use std::io::Write;
use std::os::fd::OwnedFd;
use std::time::Duration;

use crate::programs::Ends;
use crate::testkit::{Program, Rig, World, chmod, write};
use crate::testwallet::{Store, code_for, keyed, store};
use crate::walletcontract::ENTRY;

pub const HOME: &str = "/org/freedesktop/secrets/collection/Default_5fkeyring";
pub const ELSEWHERE: &str = "/org/freedesktop/secrets/collection/other";
pub const PLAIN: &[u8] = b"[keyring]\ndisplay-name=Default keyring\n";
pub const ENCRYPTED: &[u8] = b"GnomeKeyring\n\r\0\n\0\0\0\0 and what follows";

impl Store {
    /// busctl's answer and how long it took; `None`: it failed.
    pub fn busctl(&self, args: &[&str]) -> (Option<String>, Duration) {
        let words = args.iter().map(|a| (*a).to_owned()).collect();
        self.asked.borrow_mut().push(words);
        self.look();
        let took = Duration::from_millis(10);
        if self.sleeps.get() {
            // Its own time limit, a little before ours.
            return (None, Duration::from_secs(2));
        }
        if self.no_bus.get() {
            return (None, took);
        }
        let [
            "--user",
            "--timeout=2",
            kind,
            "org.freedesktop.secrets",
            rest @ ..,
        ] = args
        else {
            panic!("{args:?}");
        };
        let said = match (*kind, rest) {
            ("get-property", [alias, interface, "Locked"]) => {
                assert_eq!(*alias, "/org/freedesktop/secrets/aliases/default");
                assert_eq!(*interface, "org.freedesktop.Secret.Collection");
                let raw = self.raw_locked.get().map(str::to_owned);
                raw.or_else(|| {
                    let locked = self.locked.get();
                    let tells = self.tells_locked.get();
                    self.tells_locked.set(tells && !self.tells_once.get());
                    tells.then(|| format!("b {locked}\n"))
                })
            }
            ("call", [path, interface, "SearchItems", "a{ss}", "2", rest @ ..]) => {
                assert_eq!(*path, "/org/freedesktop/secrets");
                assert_eq!(*interface, "org.freedesktop.Secret.Service");
                let ["application", "hearthwire", "item", entry] = rest else {
                    panic!("{args:?}");
                };
                let there = self.entries.borrow().contains_key(*entry);
                let raw = self.raw_search.get().map(str::to_owned);
                raw.or_else(|| {
                    let path = |keyring: &str| format!(" \"{keyring}/{}\"", entry.len());
                    let first = (there, self.item_lock().get(), path(self.home.get()));
                    let there = self.second.borrow().contains_key(*entry);
                    let second = (there, self.other_locked.get(), path(ELSEWHERE));
                    let group = |locked: bool| {
                        let here = |i: &&(bool, bool, String)| i.0 && i.1 == locked;
                        let all: Vec<_> = [&first, &second].into_iter().filter(here).collect();
                        let paths: String = all.iter().map(|i| &*i.2).collect();
                        format!("{}{paths}", all.len())
                    };
                    let said = format!("aoao {} {}\n", group(false), group(true));
                    let tells = self.tells_keys.get();
                    self.tells_keys.set(tells && !self.one_search.get());
                    tells.then_some(said)
                })
            }
            _ => panic!("{args:?}"),
        };
        (said, took)
    }

    /// `secret-tool store --label=… | lookup | clear … item <entry>`.
    pub fn secret_tool(&self, args: &[String], ends: Ends, stopped: bool) -> Program {
        let entry = args.last().unwrap().clone();
        let default = args[1] == "store";
        let lock = if default {
            &self.locked
        } else {
            self.item_lock()
        };
        self.touch(lock, stopped);
        match &*args[1] {
            "store" => store(entry, ends.stdin.unwrap(), |w| &w.keyring),
            "lookup" => lookup(entry, ends.stdout.unwrap()),
            "clear" => clear(entry),
            _ => panic!("{args:?}"),
        }
    }
}

/// Prints the value, without a line feed of its own; nothing when it fails.
fn lookup(entry: String, stdout: OwnedFd) -> Program {
    let mut out = Some(stdout);
    Box::new(move |w, ms| {
        if ms < 40 {
            return None;
        }
        let s = &w.keyring;
        let opened = s.opened(s.item_lock())?;
        let mut value = s.found(&entry);
        if let Some((which, text)) = s.reads_as.get()
            && which == entry
        {
            value = Some(text.to_owned());
        }
        let mut code = code_for(s.read_code.get(), &entry);
        if value.is_none() || !opened {
            code = code.max(1);
        }
        if let Some(fd) = out.take() {
            // A failure with half an answer: whoever takes it before the exit code is wrong.
            let half = s.half.get().then(|| "0".repeat(64));
            let text = if code == 0 { value } else { half };
            let end = if s.line_feed.get() { "\n" } else { "" };
            let text = text.map(|t| format!("{t}{end}")).unwrap_or_default();
            let _ = std::fs::File::from(fd).write_all(text.as_bytes());
        }
        (ms >= 60).then_some(code)
    })
}

/// Its exit code says nothing: 1 for a missing item and for a failure.
fn clear(entry: String) -> Program {
    Box::new(move |w, ms| {
        if ms < 40 {
            return None;
        }
        let s = &w.keyring;
        if s.opened(s.item_lock())? && s.removes.get() && s.keeps.get() != entry {
            s.entries.borrow_mut().remove(&entry);
            // Only unlocked ones, and it asks for no password.
            if !s.other_locked.get() {
                s.second.borrow_mut().remove(&entry);
            }
        }
        (ms >= 60).then_some(1)
    })
}

impl World {
    /// The store of this front end.
    pub fn store(&self) -> &Store {
        if self.app {
            &self.keyring
        } else {
            &self.wallet
        }
    }
}

impl Rig {
    /// The Secret Service's tools are there, its keyring unlocked, without our item.
    pub fn with_keyring(self) -> Self {
        for tool in ["secret-tool", "busctl", "openssl"] {
            write(&self.root.join("bin").join(tool), "");
            chmod(&self.root.join("bin").join(tool), 0o755);
        }
        self
    }

    /// A working slot of the app: its file and its item.
    pub fn with_key(self) -> Self {
        let r = self.with_keyring();
        let key = "ab".repeat(32);
        write(&r.keys().join("secret-service.conf"), &keyed(&key));
        chmod(&r.keys(), 0o700);
        chmod(&r.keys().join("secret-service.conf"), 0o400);
        r.ring().entries.borrow_mut().insert(ENTRY.into(), key);
        r
    }

    pub fn ring(&self) -> &Store {
        &self.fake.0.keyring
    }

    /// Whether the app's slot and the item in the keyring fit each other.
    pub fn key_works(&self) -> bool {
        let slot = std::fs::read_to_string(self.keys().join("secret-service.conf"));
        let entries = self.ring().entries.borrow();
        slot.is_ok_and(|s| entries.get(ENTRY).is_some_and(|k| s == keyed(k)))
    }

    /// gnome-keyring's files, as Omarchy has them; the default keyring starts with `head`.
    /// A plain one opens without a password.
    pub fn keyring_file(&self, head: &[u8]) {
        let dir = self.root.join("data/keyrings");
        write(&dir.join("default"), "Default_keyring\n");
        std::fs::write(dir.join("Default_keyring.keyring"), head).unwrap();
        self.ring().plain.set(head == PLAIN);
    }
}
