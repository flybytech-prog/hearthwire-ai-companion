//! KDE Wallet for the tests: its entries, what it says, and stand-ins for kwallet-query,
//! openssl and qdbus6. testkeyring.rs has the app's keyring, on a `Store` of its own. Keys go
//! through real pipes, as with the real tools.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::programs::Ends;
use crate::testkit::{Program, Rig, World, chmod, write};
use crate::walletcontract::{ENTRY, ENTRY_NEW};

/// What the user does at KDE Wallet's own password prompt.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    Opens,
    Cancels,
    Waits,
}

pub struct Store {
    pub entries: RefCell<BTreeMap<String, String>>,
    /// Items with our attributes in a second keyring, not the default one. A lookup gives the
    /// default one's when it has one, or, with `second_first`, the second one's.
    pub second: RefCell<BTreeMap<String, String>>,
    pub second_first: Cell<bool>,
    /// The wallet, or the default keyring.
    pub locked: Cell<bool>,
    /// The keyring that holds our items when `home` is not the default one.
    pub other_locked: Cell<bool>,
    /// The default one is locked without a password: it opens at the first read, no prompt.
    pub plain: Cell<bool>,
    pub prompt: Cell<Prompt>,
    /// Prompts shown, and those of them after a stop.
    pub prompts: Cell<u32>,
    pub late_prompts: Cell<u32>,
    /// Overwrites and new keys begun after a stop.
    pub late_keys: Cell<u32>,
    /// What qdbus6 prints; `None`: it fails.
    pub enabled: Cell<Option<&'static str>>,
    pub name: Cell<Option<&'static str>>,
    /// The label of the default collection, and whether `Locked` is answered.
    pub label: Cell<Option<&'static str>>,
    pub tells_locked: Cell<bool>,
    /// Only the first of these questions is answered.
    pub tells_once: Cell<bool>,
    pub tells_keys: Cell<bool>,
    /// The keyring answers one search more.
    pub one_search: Cell<bool>,
    pub handle: Cell<&'static str>,
    /// `removeEntry` really removes.
    pub removes: Cell<bool>,
    /// But never this entry.
    pub keeps: Cell<&'static str>,
    pub keygen_code: Cell<i32>,
    /// kwallet-query's exit code when it writes this entry, or reads it.
    pub store_code: Cell<(&'static str, i32)>,
    pub read_code: Cell<(&'static str, i32)>,
    /// A write of the real entry never ends.
    pub hangs: Cell<bool>,
    /// `-passwd -config` ends with this.
    pub rekey_code: Cell<i32>,
    /// qdbus6 never answers.
    pub sleeps: Cell<bool>,
    /// The keyring's tools reach no bus.
    pub no_bus: Cell<bool>,
    /// What busctl prints instead, whatever is true.
    pub raw_locked: Cell<Option<&'static str>>,
    pub raw_search: Cell<Option<&'static str>>,
    /// The collection that holds our items.
    pub home: Cell<&'static str>,
    /// What openssl prints: a key, or `empty`, `short`, `long`, `no line feed`.
    pub keygen: Cell<&'static str>,
    /// This item reads as that text.
    pub reads_as: Cell<Option<(&'static str, &'static str)>>,
    /// A read ends with a line feed; a failed one prints something all the same.
    pub line_feed: Cell<bool>,
    pub half: Cell<bool>,
    /// The lengths of what was stored.
    pub lengths: RefCell<Vec<usize>>,
    /// Looked at by the first question: whether this file is there and nobody holds a lock
    /// on it.
    pub probe: Cell<Option<PathBuf>>,
    pub probed: Cell<Option<bool>>,
    /// The name qdbus6 was found under.
    pub program: Cell<String>,
    /// Every question, as its words after the program.
    pub asked: RefCell<Vec<Vec<String>>>,
    made: Cell<u32>,
}

impl Store {
    pub fn new() -> Self {
        Self {
            entries: RefCell::default(),
            second: RefCell::default(),
            second_first: Cell::new(false),
            locked: Cell::new(false),
            other_locked: Cell::new(false),
            plain: Cell::new(false),
            prompt: Cell::new(Prompt::Opens),
            prompts: Cell::new(0),
            late_prompts: Cell::new(0),
            late_keys: Cell::new(0),
            enabled: Cell::new(Some("true\n")),
            name: Cell::new(Some("kdewallet\n")),
            label: Cell::new(Some("kdewallet\n")),
            tells_locked: Cell::new(true),
            tells_once: Cell::new(false),
            tells_keys: Cell::new(true),
            one_search: Cell::new(false),
            handle: Cell::new("1804289383\n"),
            removes: Cell::new(true),
            keeps: Cell::new(""),
            keygen_code: Cell::new(0),
            store_code: Cell::new(("", 0)),
            read_code: Cell::new(("", 0)),
            hangs: Cell::new(false),
            rekey_code: Cell::new(0),
            sleeps: Cell::new(false),
            no_bus: Cell::new(false),
            raw_locked: Cell::default(),
            raw_search: Cell::default(),
            home: Cell::new(crate::testkeyring::HOME),
            keygen: Cell::new("a key"),
            reads_as: Cell::default(),
            line_feed: Cell::new(false),
            half: Cell::new(false),
            lengths: RefCell::default(),
            probe: Cell::default(),
            probed: Cell::default(),
            program: Cell::default(),
            asked: RefCell::default(),
            made: Cell::new(0),
        }
    }

    pub fn names(&self) -> Vec<String> {
        self.entries.borrow().keys().cloned().collect()
    }

    /// What a lookup of `entry` gives, of unlocked keyrings.
    pub fn found(&self, entry: &str) -> Option<String> {
        let first = self.entries.borrow().get(entry).cloned();
        let second = self.second.borrow().get(entry).cloned();
        let second = second.filter(|_| !self.other_locked.get());
        if self.second_first.get() {
            second.or(first)
        } else {
            first.or(second)
        }
    }

    fn is_home_default(&self) -> bool {
        self.home.get() == crate::testkeyring::HOME
    }

    /// The lock that counts for our items.
    pub fn item_lock(&self) -> &Cell<bool> {
        if self.is_home_default() {
            &self.locked
        } else {
            &self.other_locked
        }
    }

    /// A tool that needs this lock open starts: its password prompt comes up.
    pub fn touch(&self, lock: &Cell<bool>, stopped: bool) {
        let silent = self.plain.get() && std::ptr::eq(lock, &raw const self.locked);
        if lock.get() && !silent {
            self.note_prompt(stopped);
        }
    }

    pub fn note_prompt(&self, stopped: bool) {
        self.prompts.set(self.prompts.get() + 1);
        let late = u32::from(stopped);
        self.late_prompts.set(self.late_prompts.get() + late);
    }

    /// Whether this lock is open now, after its prompt; `None` while that waits.
    pub fn opened(&self, lock: &Cell<bool>) -> Option<bool> {
        let silent = self.plain.get() && std::ptr::eq(lock, &raw const self.locked);
        match (lock.get(), self.prompt.get()) {
            (false, _) => Some(true),
            (true, prompt) if prompt == Prompt::Opens || silent => {
                lock.set(false);
                Some(true)
            }
            (true, Prompt::Waits) => None,
            (true, _) => Some(false),
        }
    }

    /// The first question looks at `probe`.
    pub fn look(&self) {
        if let Some(path) = self.probe.take() {
            let free = |f: std::fs::File| f.try_lock().is_ok();
            self.probed
                .set(Some(std::fs::File::open(path).is_ok_and(free)));
        }
    }

    /// qdbus6's answer and how long it took; `None`: it failed.
    pub fn answer(
        &self,
        args: &[&str],
        limit: Duration,
        stopped: bool,
    ) -> (Option<String>, Duration) {
        let words = args.iter().map(|a| (*a).to_owned()).collect();
        self.asked.borrow_mut().push(words);
        self.look();
        if self.sleeps.get() {
            return (None, limit);
        }
        let yes = |b: bool| Some(format!("{b}\n"));
        let text = |t: Option<&str>| t.map(str::to_owned);
        let method = args[2].trim_start_matches("org.kde.KWallet.");
        let said = match (args[0], method, &args[3..]) {
            ("org.freedesktop.secrets", _, []) => {
                let default = args[1].ends_with("/aliases/default");
                let ours = self.name.get().map(str::trim);
                let known = default || args[1].rsplit('/').next() == ours;
                match args[2] {
                    "Label" if default => text(self.label.get()),
                    "Locked" if known && self.tells_locked.get() => yes(self.locked.get()),
                    _ => None,
                }
            }
            (_, "isEnabled", []) => text(self.enabled.get()),
            (_, "localWallet", []) => text(self.name.get()),
            (_, "keyDoesNotExist", [_, _, entry]) => self
                .tells_keys
                .get()
                .then(|| format!("{}\n", !self.entries.borrow().contains_key(*entry))),
            (_, "open", _) => {
                if self.locked.get() {
                    self.note_prompt(stopped);
                }
                match self.opened(&self.locked) {
                    Some(true) => text(Some(self.handle.get())),
                    Some(false) => text(Some("-1\n")),
                    None => return (None, limit),
                }
            }
            (_, "removeEntry", [_, _, entry, _]) => {
                if self.removes.get() && self.keeps.get() != *entry {
                    self.entries.borrow_mut().remove(*entry);
                }
                text(Some("0\n"))
            }
            (_, "close", _) => text(Some("0\n")),
            _ => panic!("{args:?}"),
        };
        (said, Duration::from_millis(10))
    }

    /// `openssl rand -hex 32`: half a key when it fails.
    pub fn keygen(&self, ends: Ends, stopped: bool) -> Program {
        self.late_keys
            .set(self.late_keys.get() + u32::from(stopped));
        self.made.set(self.made.get() + 1);
        let key = format!("{:064x}\n", self.made.get());
        let mut out = ends.stdout;
        Box::new(move |w, ms| {
            if ms < 20 {
                return None;
            }
            let code = w.store().keygen_code.get();
            if let Some(fd) = out.take() {
                let long = "0".repeat(100);
                let part = match w.store().keygen.get() {
                    "empty" => "",
                    "short" => &key[..63],
                    "long" => &long,
                    "no line feed" => &key[..64],
                    _ if code == 0 => &key[..],
                    _ => &key[..10],
                };
                let _ = std::fs::File::from(fd).write_all(part.as_bytes());
            }
            (ms >= 30).then_some(code)
        })
    }

    /// `kwallet-query --folder Hearthwire --write-password|--read-password <entry> <wallet>`.
    pub fn query(&self, args: &[String], ends: Ends, stopped: bool) -> Program {
        let entry = args[4].clone();
        self.touch(&self.locked, stopped);
        if args[3] == "--write-password" {
            store(entry, ends.stdin.unwrap(), |w| &w.wallet)
        } else {
            print(entry, ends.stdout.unwrap())
        }
    }
}

pub fn code_for((which, code): (&str, i32), entry: &str) -> i32 {
    if which == entry { code } else { 0 }
}

/// Takes its whole stdin, then stores it; kwallet-query without the last line feed.
pub fn store(entry: String, stdin: OwnedFd, of: fn(&World) -> &Store) -> Program {
    rustix::io::ioctl_fionbio(&stdin, true).unwrap();
    let mut stdin = std::fs::File::from(stdin);
    let (mut got, mut end, mut stored) = (Vec::new(), None, false);
    Box::new(move |w, ms| {
        let s = of(w);
        // What is stored goes into the default one.
        if s.opened(&s.locked)? {
            if end.is_none() {
                match stdin.read_to_end(&mut got) {
                    Ok(_) => end = Some(ms),
                    Err(e) => {
                        assert_eq!(e.kind(), ErrorKind::WouldBlock);
                        return None;
                    }
                }
            }
        } else {
            return Some(4);
        }
        let since = ms - end.unwrap();
        if s.hangs.get() && entry == ENTRY {
            return None;
        }
        if since >= 50 {
            let code = code_for(s.store_code.get(), &entry);
            if code == 0 && !stored {
                stored = true;
                let text = String::from_utf8(got.clone()).unwrap();
                s.lengths.borrow_mut().push(text.len());
                let short = text.strip_suffix('\n').filter(|_| !w.app);
                let text = short.unwrap_or(&text).to_owned();
                s.entries.borrow_mut().insert(entry.clone(), text);
            }
            return (since >= 80).then_some(code);
        }
        None
    })
}

/// Prints the value, or its error text: both on stdout.
fn print(entry: String, stdout: OwnedFd) -> Program {
    let mut out = Some(stdout);
    Box::new(move |w, ms| {
        if ms < 40 {
            return None;
        }
        let opened = w.wallet.opened(&w.wallet.locked)?;
        let value = w.wallet.entries.borrow().get(&entry).cloned();
        let code = code_for(w.wallet.read_code.get(), &entry);
        let (text, code) = match value.filter(|_| opened && code == 0) {
            Some(value) => (value, 0),
            None => ("Failed to read entry".to_owned(), code.max(4)),
        };
        if let Some(fd) = out.take() {
            let _ = std::fs::File::from(fd).write_all(format!("{text}\n").as_bytes());
        }
        (ms >= 60).then_some(code)
    })
}

/// What a config whose master key is wrapped with `key` looks like here.
pub fn keyed(key: &str) -> String {
    format!("slot for {key}")
}

/// `gocryptfs -passwd -config <copy>`: the passphrase dialog, then the key from stdin.
pub fn rekey(config: String, stdin: OwnedFd) -> Program {
    let mut stdin = Some(stdin);
    let mut wrote = false;
    Box::new(move |w, ms| {
        if ms < 200 {
            return None;
        }
        let code = w.store().rekey_code.get();
        if code != 0 {
            return Some(code);
        }
        let (config, temp) = (Path::new(&config), format!("{config}.tmp"));
        if !wrote {
            wrote = true;
            let mut key = String::new();
            std::fs::File::from(stdin.take().unwrap())
                .read_to_string(&mut key)
                .unwrap();
            assert_eq!(key.trim().len(), 64, "no key came: {} bytes", key.len());
            let copy = std::fs::read_to_string(config).unwrap();
            assert!(copy.ends_with(" config"), "no fresh copy: {copy}");
            write(Path::new(&temp), &keyed(key.trim()));
        }
        if ms >= 300 && Path::new(&temp).exists() {
            std::fs::rename(&temp, config).unwrap();
            chmod(config, 0o400);
        }
        (ms >= 400).then_some(0)
    })
}

/// The exit code of `gocryptfs -config <slot> -extpass …`; `None` while the prompt of the
/// key's store waits.
pub fn slot_mount_code(w: &World, config: &str) -> Option<i32> {
    let Ok(slot) = std::fs::read_to_string(config) else {
        return Some(11);
    };
    let s = w.store();
    if !s.opened(s.item_lock())? || code_for(s.read_code.get(), ENTRY) != 0 {
        return Some(9);
    }
    match s.found(ENTRY) {
        Some(key) if slot == keyed(&key) => Some(0),
        Some(_) => Some(12),
        None => Some(9),
    }
}

impl Rig {
    /// KDE Wallet and its tools are there, unlocked, without our entry.
    pub fn with_wallet(self) -> Self {
        for tool in ["kwallet-query", "qdbus6", "openssl"] {
            write(&self.root.join("bin").join(tool), "");
            chmod(&self.root.join("bin").join(tool), 0o755);
        }
        write(&self.root.join("data/kwalletd/kdewallet.kwl"), "");
        self
    }

    /// A working slot: its file and its entry.
    pub fn with_slot(self) -> Self {
        let r = self.with_wallet();
        let key = "ab".repeat(32);
        write(&r.keys().join("wallet.conf"), &keyed(&key));
        chmod(&r.keys(), 0o700);
        chmod(&r.keys().join("wallet.conf"), 0o400);
        r.wallet().entries.borrow_mut().insert(ENTRY.into(), key);
        r
    }

    /// The same with a staged entry that an interrupted set-up left.
    pub fn with_staged(self) -> Self {
        let staged = (ENTRY_NEW.to_owned(), "cd".repeat(32));
        self.fake.0.store().entries.borrow_mut().extend([staged]);
        self
    }

    pub fn wallet(&self) -> &Store {
        &self.fake.0.wallet
    }

    /// Whether the slot and the entry in the wallet fit each other.
    pub fn slot_works(&self) -> bool {
        let slot = std::fs::read_to_string(self.keys().join("wallet.conf"));
        let entries = self.wallet().entries.borrow();
        slot.is_ok_and(|s| entries.get(ENTRY).is_some_and(|k| s == keyed(k)))
    }

    /// The qdbus6 methods, or busctl's verbs, asked since the last call of this.
    pub fn asked(&self) -> Vec<String> {
        let words = self.fake.0.store().asked.take();
        let last = |w: Vec<String>| w[2].rsplit('.').next().unwrap().to_owned();
        words.into_iter().map(last).collect()
    }
}
