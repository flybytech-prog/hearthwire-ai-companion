//! Test helpers: a home, a system with its own clock, and stand-ins for the tools that act
//! step by step on real files as that clock moves. No test here starts a process or sleeps.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use hw_core::dirops::Meta;
use hw_core::storage::Owner;
use hw_core::tool::{Call, Done};
use hw_desktop::base::{Env, Fail, Sys};
use hw_desktop::frontend;
use hw_desktop::json::J;
use hw_desktop::vaultmount::Places;

use crate::flow::{Operation, run};
use crate::programs::{Ends, Kit, Proc};
use crate::testwallet::{self, Store};

pub const OLD: &str = "old config";
pub const NEW: &str = "new config";

pub fn scratch(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("hw-vault-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(d).unwrap()
}

pub fn chmod(p: &Path, mode: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

pub fn mode(p: &Path) -> u32 {
    std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
}

pub fn write(p: &Path, data: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

/// The names in a folder, sorted; empty when it is missing.
pub fn names(p: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(p)
        .map(|d| {
            d.map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// What `fusermount3 -u` does; its exit code alone says nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Unmount {
    Works,
    /// Exit 0, and it is still mounted.
    SaysSo,
    /// Exit 1, and it is gone.
    Grumbles,
    Hangs,
}

/// How the stand-ins behave; each test changes what it needs.
pub struct Act {
    pub version: Cell<&'static str>,
    pub init_code: Cell<i32>,
    pub mount_code: Cell<i32>,
    pub passwd_code: Cell<i32>,
    /// The exit codes of the two dialogs of a passphrase change.
    pub first_code: Cell<i32>,
    pub second_code: Cell<i32>,
    /// Whether the mount table gets the line of a mount.
    pub shows: Cell<bool>,
    /// The mount line's text: what to replace by what.
    pub edit: Cell<(&'static str, &'static str)>,
    /// How often `fusermount3 -u` fails first.
    pub stuck: Cell<u32>,
    pub unmount: Cell<Unmount>,
    /// How long the second dialog stays after its answer.
    pub lingers: Cell<u64>,
    /// `-init` or `-passwd` stops in the middle of its writes and never ends.
    pub hangs: Cell<bool>,
    /// The wrong-passphrase exit comes this long after the first dialog.
    pub wrong_after: Cell<u64>,
    pub trusted: Cell<bool>,
    pub own: RefCell<Option<PathBuf>>,
}

pub struct World {
    pub root: PathBuf,
    pub clock: Cell<Duration>,
    pub slept: RefCell<Vec<Duration>>,
    /// The look at the stop flag (from 0) from which on it is set.
    pub stop_at: Cell<Option<usize>>,
    pub looks: Cell<usize>,
    /// Nothing happened since the last look at the stop flag.
    fresh: Cell<bool>,
    /// Every argv, in order.
    pub calls: RefCell<Vec<Vec<String>>>,
    /// The environment names the tools got.
    pub env_names: RefCell<Vec<OsString>>,
    running: RefCell<Vec<Rc<Run>>>,
    /// What stopped tools were cut off (by name).
    pub cut: RefCell<Vec<String>>,
    pub act: Act,
    pub wallet: Store,
    pub keyring: Store,
    /// This is the app's run.
    pub app: bool,
}

/// The fake system: `Kit` on a shared world.
#[derive(Clone)]
pub struct Fake(pub Rc<World>);

pub type Program = Box<dyn FnMut(&World, u64) -> Option<i32>>;

/// A running stand-in: at each look at any of them, every one does what is due by then.
struct Run {
    name: String,
    started: Duration,
    program: RefCell<Program>,
    code: Cell<Option<i32>>,
}

impl Run {
    fn step(&self, world: &World) {
        if self.code.get().is_none() {
            let ms = (world.clock.get() - self.started).as_millis();
            let ms = u64::try_from(ms).unwrap();
            self.code.set((self.program.borrow_mut())(world, ms));
        }
    }
}

/// The caller's handle on a stand-in.
struct Handle(Rc<World>, Rc<Run>);

impl Handle {
    fn step_all(&self) {
        for run in self.0.running.borrow().iter() {
            run.step(&self.0);
        }
    }
}

impl Proc for Handle {
    fn exited(&self) -> bool {
        self.step_all();
        self.1.code.get().is_some()
    }
    fn code(&mut self) -> Option<i32> {
        assert!(self.exited(), "a wait without an end");
        self.1.code.get().filter(|c| *c >= 0)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return; // A second panic would hide the first.
        }
        self.step_all();
        let mut running = self.0.running.borrow_mut();
        running.retain(|r| !Rc::ptr_eq(r, &self.1));
        drop(running);
        if self.1.code.get().is_none() {
            self.0.cut.borrow_mut().push(self.1.name.clone());
            if self.1.name != "gocryptfs" {
                // A dialog may take the whole grace; everything else goes on meanwhile.
                self.0
                    .clock
                    .set(self.0.clock.get() + Duration::from_millis(300));
                self.step_all();
            }
        }
    }
}

impl World {
    fn escaped(p: &str) -> String {
        p.replace('\\', "\\134").replace(' ', "\\040")
    }

    /// The mount table's line of our own mount.
    pub fn line(cipher: &str, point: &str) -> String {
        let uid = Owner::current().0;
        format!(
            "901 30 0:99 / {} rw,nosuid,nodev shared:1 - fuse.gocryptfs {} rw,user_id={uid},group_id={uid}\n",
            Self::escaped(point),
            // As gocryptfs writes it (mount.go).
            Self::escaped(&cipher.replace(',', "_"))
        )
    }

    pub fn table(&self) -> PathBuf {
        self.root.join("mountinfo")
    }

    fn add_mount(&self, cipher: &str, point: &str) {
        let (from, to) = self.act.edit.get();
        let line = Self::line(cipher, point);
        assert!(line.contains(from), "{from}");
        let line = line.replacen(from, to, 1);
        let mut text = std::fs::read_to_string(self.table()).unwrap();
        text.push_str(&line);
        std::fs::write(self.table(), text).unwrap();
    }

    fn drop_mount(&self, point: &str) {
        let text = std::fs::read_to_string(self.table()).unwrap();
        let at = format!(" {} ", Self::escaped(point));
        let mut left: Vec<&str> = text.split_inclusive('\n').collect();
        // The one on top, as fusermount3 does.
        if let Some(top) = left.iter().rposition(|l| l.contains(&at)) {
            left.remove(top);
        }
        std::fs::write(self.table(), left.concat()).unwrap();
        let _ = std::fs::remove_file(Path::new(point).with_file_name("dead"));
    }

    fn program(&self, argv: &[String], ends: Ends) -> Program {
        let tool = argv[0].rsplit('/').next().unwrap();
        let has = |w: &str| argv.iter().any(|a| a == w);
        let last = argv.last().unwrap().clone();
        match tool {
            "fusermount3" => Box::new(move |w, ms| {
                if ms < 5 {
                    return None;
                }
                if w.act.stuck.get() > 0 {
                    w.act.stuck.set(w.act.stuck.get() - 1);
                    return Some(1);
                }
                match w.act.unmount.get() {
                    Unmount::Hangs => return None,
                    Unmount::SaysSo => return Some(0),
                    Unmount::Works | Unmount::Grumbles => w.drop_mount(&last),
                }
                Some(i32::from(w.act.unmount.get() == Unmount::Grumbles))
            }),
            "gocryptfs" if has("-init") => {
                assert!(names(Path::new(&last)).is_empty(), "-init in a used folder");
                let mut at = 0;
                Box::new(move |w, ms| {
                    let dir = Path::new(&last);
                    let code = w.act.init_code.get();
                    if code != 0 {
                        return (ms >= 100).then_some(code);
                    }
                    if at < 1 && ms >= 200 {
                        write(&dir.join("gocryptfs.conf.tmp"), OLD);
                        at = 1;
                    }
                    if w.act.hangs.get() {
                        return None;
                    }
                    if at < 2 && ms >= 300 {
                        std::fs::rename(dir.join("gocryptfs.conf.tmp"), dir.join("gocryptfs.conf"))
                            .unwrap();
                        at = 2;
                    }
                    if at < 3 && ms >= 400 {
                        write(&dir.join("gocryptfs.diriv"), "iv");
                        at = 3;
                    }
                    (ms >= 500).then_some(0)
                })
            }
            "openssl" => self.store().keygen(ends, self.is_stopped()),
            "secret-tool" => self.keyring.secret_tool(argv, ends, self.is_stopped()),
            "kwallet-query" => self.wallet.query(argv, ends, self.is_stopped()),
            "gocryptfs" if has("-passwd") && has("-config") => {
                testwallet::rekey(self.config_of(argv).unwrap(), ends.stdin.unwrap())
            }
            "gocryptfs" if has("-passwd") => self.passwd(argv, last, ends.stdin.unwrap()),
            "gocryptfs" => {
                let cipher = argv[argv.len() - 2].clone();
                let config = self.config_of(argv);
                if config.is_some() {
                    let store = self.store();
                    store.touch(store.item_lock(), self.is_stopped());
                }
                // What fusermount3 and gocryptfs insist on.
                assert_eq!(mode(Path::new(&last)), 0o700);
                assert!(names(Path::new(&last)).is_empty());
                let mut mounted = false;
                Box::new(move |w, ms| {
                    let code = w.act.mount_code.get();
                    if code != 0 {
                        return (ms >= 100).then_some(code);
                    }
                    if let Some(config) = &config
                        && !mounted
                        && ms >= 100
                    {
                        match testwallet::slot_mount_code(w, config)? {
                            0 => {}
                            code => return Some(code),
                        }
                    }
                    if !mounted && ms >= 200 {
                        mounted = true;
                        if w.act.shows.get() {
                            w.add_mount(&cipher, &last);
                        }
                    }
                    (ms >= 300).then_some(0)
                })
            }
            _ => {
                let mut out = ends.stdout;
                Box::new(move |w, ms| {
                    if ms < 200 {
                        return None;
                    }
                    let code = w.act.second_code.get();
                    if let Some(fd) = out.take()
                        && code == 0
                    {
                        std::fs::File::from(fd).write_all(b"x\n").unwrap();
                    }
                    (ms >= 200 + w.act.lingers.get()).then_some(code)
                })
            }
        }
    }

    fn config_of(&self, argv: &[String]) -> Option<String> {
        let at = argv.iter().position(|a| a == "-config")?;
        Some(argv[at + 1].clone())
    }

    /// Whether the stop has come; no look at the flag.
    pub fn is_stopped(&self) -> bool {
        self.stop_at.get().is_some_and(|at| self.looks.get() > at)
    }

    /// `-passwd`: the relay's marker, an early end for a wrong passphrase, the new one from
    /// stdin, then the new config by a rename.
    fn passwd(&self, argv: &[String], cipher: String, stdin: OwnedFd) -> Program {
        let at = argv.iter().position(|a| a == "--vault-relay").unwrap();
        let marker = PathBuf::from(&argv[at + 2]);
        rustix::io::ioctl_fionbio(&stdin, true).unwrap();
        let mut stdin = std::fs::File::from(stdin);
        let (mut said, mut got, mut wrote, mut renamed) = (false, None, false, false);
        Box::new(move |w, ms| {
            let conf = Path::new(&cipher).join("gocryptfs.conf");
            let temp = Path::new(&cipher).join("gocryptfs.conf.tmp");
            let first = w.act.first_code.get();
            if !said && ms >= 100 {
                said = true;
                write(&marker, &first.to_string());
            }
            if first != 0 {
                return (ms >= 110 + w.act.wrong_after.get()).then_some(9);
            }
            let code = w.act.passwd_code.get();
            if code != 0 {
                return (ms >= 100 + w.act.wrong_after.get()).then_some(code);
            }
            if got.is_none() {
                let mut b = [0u8; 8];
                match stdin.read(&mut b) {
                    Ok(0) => return Some(9),
                    Ok(_) => got = Some(ms),
                    Err(_) => return None,
                }
            }
            let since = ms - got.unwrap();
            if !wrote && since >= 100 {
                assert!(!temp.exists(), "a left-over new config");
                write(&temp, NEW);
                wrote = true;
            }
            if w.act.hangs.get() {
                return None;
            }
            if !renamed && since >= 200 {
                std::fs::rename(&temp, &conf).unwrap();
                renamed = true;
            }
            (since >= 300).then_some(0)
        })
    }
}

impl Sys for Fake {
    fn unix(&self) -> i64 {
        0
    }
    fn mono(&self) -> Duration {
        self.0.clock.get()
    }
    fn sleep(&self, d: Duration) {
        let mut slept = self.0.slept.borrow_mut();
        // An endless wait fails its test, it does not hang it.
        assert!(slept.len() < 50_000, "a wait without an end");
        slept.push(d);
        self.0.fresh.set(false);
        self.0.clock.set(self.0.clock.get() + d);
    }
    fn stopped(&self) -> bool {
        let n = self.0.looks.get();
        self.0.looks.set(n + 1);
        self.0.fresh.set(true);
        self.0.stop_at.get().is_some_and(|at| n >= at)
    }
    fn run(&self, call: Call<'_>) -> Done {
        assert!(call.out.is_none() && call.max_out <= 4096);
        // Never cut short by a stop, and never without an end.
        assert!(call.stop.is_none());
        let limit = call.timeout.unwrap();
        self.note_env(call.env);
        if call.exe.ends_with("qdbus6") || call.exe.ends_with("qdbus-qt6") {
            let stopped = self.0.is_stopped();
            let name = call.exe.file_name().unwrap().to_str().unwrap();
            self.0.wallet.program.set(name.to_owned());
            let (said, took) = self.0.wallet.answer(call.args, limit, stopped);
            self.0.clock.set(self.0.clock.get() + took);
            return match said {
                _ if took >= limit => Done::TimedOut,
                Some(out) => Done::Exited {
                    code: Some(0),
                    out: out.into_bytes(),
                },
                // Its errors are on stdout too.
                None => Done::Exited {
                    code: Some(2),
                    out: b"true\n".to_vec(),
                },
            };
        }
        if call.exe.ends_with("busctl") {
            // busctl's own limit is the shorter one.
            assert_eq!(limit, Duration::from_secs(3));
            let (said, took) = self.0.keyring.busctl(call.args);
            self.0.clock.set(self.0.clock.get() + took);
            return Done::Exited {
                code: Some(i32::from(said.is_none())),
                out: said.unwrap_or_default().into_bytes(),
            };
        }
        assert_eq!(call.args, ["-version"]);
        Done::Exited {
            code: Some(0),
            out: self.0.act.version.get().as_bytes().to_vec(),
        }
    }
}

impl Fake {
    fn note_env(&self, env: &[(OsString, OsString)]) {
        let mut names = self.0.env_names.borrow_mut();
        names.extend(env.iter().map(|(k, _)| k.clone()));
    }
}

impl Kit for Fake {
    fn start(
        &self,
        argv: &[OsString],
        env: &[(OsString, OsString)],
        ends: Ends,
    ) -> Option<Box<dyn Proc>> {
        self.note_env(env);
        let argv: Vec<String> = argv
            .iter()
            .map(|a| a.to_str().unwrap().to_owned())
            .collect();
        // Every stream but the ends of a pipe for a passphrase or a key is /dev/null.
        let has = |words: &[&str]| argv.iter().any(|a| words.contains(&&**a));
        let mounts = argv[0].ends_with("/gocryptfs") && !has(&["-passwd"]);
        let takes = has(&["-passwd", "--write-password", "store"]) && !mounts;
        assert_eq!(ends.stdin.is_some(), takes);
        let gives = [
            crate::contract::PROMPT_NEW,
            "rand",
            "--read-password",
            "lookup",
        ];
        assert_eq!(ends.stdout.is_some(), has(&gives) && !mounts);
        self.0.calls.borrow_mut().push(argv.clone());
        // What may ask the user starts right after a look at the stop flag; an unmount never
        // depends on it.
        let fresh = self.0.fresh.replace(false);
        assert!(
            fresh || argv[0].ends_with("fusermount3"),
            "no look before a start"
        );
        let run = Rc::new(Run {
            name: argv[0].rsplit('/').next().unwrap().to_owned(),
            started: self.0.clock.get(),
            program: RefCell::new(self.0.program(&argv, ends)),
            code: Cell::new(None),
        });
        self.0.running.borrow_mut().push(Rc::clone(&run));
        Some(Box::new(Handle(Rc::clone(&self.0), run)))
    }
    fn own_path(&self) -> Option<PathBuf> {
        self.0.act.own.borrow().clone()
    }
    fn lstat(&self, path: &Path) -> Option<Meta> {
        let is_box = path == Path::new(frontend::ASKPASS_PATH);
        self.0.act.trusted.get().then_some(Meta {
            dev: 1,
            ino: 1,
            mode: if is_box { 0o100_755 } else { 0o040_755 },
            uid: 0,
            links: 1,
            size: 1,
        })
    }
}

/// A home with every tool there and no encrypted folder yet.
pub struct Rig {
    pub root: PathBuf,
    pub env: Env,
    pub places: Places,
    pub fake: Fake,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let point = self.point();
        if point.is_dir() {
            chmod(&point, 0o700);
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Rig {
    pub fn new(tag: &str) -> Self {
        Self::with(tag, &[])
    }

    pub fn app(tag: &str) -> Self {
        Self::with(tag, &[(frontend::VARIABLE, "app")])
    }

    pub fn with(tag: &str, more: &[(&str, &str)]) -> Self {
        let root = scratch(tag);
        for d in ["run", "bin", "home", "data"] {
            std::fs::create_dir(root.join(d)).unwrap();
        }
        chmod(&root.join("run"), 0o700);
        for tool in ["gocryptfs", "kdialog", "fusermount3"] {
            write(&root.join("bin").join(tool), "");
            chmod(&root.join("bin").join(tool), 0o755);
        }
        // An unrelated mount that must not matter.
        write(
            &root.join("mountinfo"),
            "22 1 0:21 / / rw shared:1 - btrfs /dev/x rw\n",
        );
        let path = |n: &str| OsString::from(root.join(n));
        let mut vars: Vec<(OsString, OsString)> = vec![
            ("HOME".into(), path("home")),
            ("PATH".into(), path("bin")),
            ("XDG_DATA_HOME".into(), path("data")),
            ("XDG_RUNTIME_DIR".into(), path("run")),
        ];
        vars.extend(more.iter().map(|(k, v)| (k.into(), v.into())));
        let env = Env::new(vars, Owner::current());
        let mut places = Places::real(env.owner);
        places.mountinfo = root.join("mountinfo");
        places.default_runtime = root.join("none");
        places.other_device = |_, _| true;
        places.open_root = |app| {
            if app.stat_at("dead")?.is_some() {
                return Err(std::io::Error::from_raw_os_error(107));
            }
            app.open_dir_os(OsStr::new("vault"))
        };
        let world = World {
            root: root.clone(),
            clock: Cell::new(Duration::from_secs(1000)),
            slept: RefCell::default(),
            stop_at: Cell::new(None),
            looks: Cell::new(0),
            fresh: Cell::new(false),
            calls: RefCell::default(),
            env_names: RefCell::default(),
            running: RefCell::default(),
            cut: RefCell::default(),
            act: Act {
                version: Cell::new("gocryptfs v2.6.1; go-fuse [vendored]; 2025-08-11\n"),
                init_code: Cell::new(0),
                mount_code: Cell::new(0),
                passwd_code: Cell::new(0),
                first_code: Cell::new(0),
                second_code: Cell::new(0),
                shows: Cell::new(true),
                edit: Cell::new(("", "")),
                stuck: Cell::new(0),
                unmount: Cell::new(Unmount::Works),
                lingers: Cell::new(20),
                hangs: Cell::new(false),
                wrong_after: Cell::new(300),
                trusted: Cell::new(true),
                own: RefCell::new(Some("/usr/bin/hearthwire".into())),
            },
            wallet: Store::new(),
            keyring: Store::new(),
            app: more.contains(&(frontend::VARIABLE, "app")),
        };
        Self {
            root,
            env,
            places,
            fake: Fake(Rc::new(world)),
        }
    }

    pub fn act(&self) -> &Act {
        &self.fake.0.act
    }

    pub fn cipher(&self) -> PathBuf {
        self.root.join("data/hearthwire/vault")
    }

    pub fn keys(&self) -> PathBuf {
        self.root.join("data/hearthwire/vault-keys")
    }

    pub fn point(&self) -> PathBuf {
        self.root.join("run/hearthwire/vault")
    }

    /// A finished encrypted folder, locked.
    pub fn locked(self) -> Self {
        write(&self.cipher().join("gocryptfs.conf"), OLD);
        write(&self.cipher().join("gocryptfs.diriv"), "iv");
        write(&self.cipher().join("abcdef"), "data");
        self
    }

    pub fn run(&self, op: Operation) -> Result<String, Fail> {
        run(op, &self.env, &self.places, &self.fake).map(|j| j.text())
    }

    /// The reply without its frame: the error code, or the text.
    pub fn say(&self, op: Operation) -> String {
        match self.run(op) {
            Ok(text) if text == r#"{"ok":true}"# => "ok".into(),
            Ok(text) => text,
            Err(Fail::Code(c)) => c.into(),
            Err(Fail::Stopped) => "stopped".into(),
        }
    }

    pub fn mounted(&self) -> bool {
        let text = std::fs::read_to_string(self.root.join("mountinfo")).unwrap();
        text.contains("/run/hearthwire/vault ")
    }

    /// Puts a line for our mountpoint into the table, `from` replaced by `to`.
    pub fn mount_line(&self, from: &str, to: &str) {
        std::fs::create_dir_all(self.point()).unwrap();
        chmod(self.point().parent().unwrap(), 0o700);
        let line = World::line(
            self.cipher().to_str().unwrap(),
            self.point().to_str().unwrap(),
        );
        assert!(line.contains(from), "{from}");
        std::fs::write(self.root.join("mountinfo"), line.replacen(from, to, 1)).unwrap();
    }

    /// Every argv since the last call of this, the tool by its file name.
    pub fn calls(&self) -> Vec<Vec<String>> {
        let mut calls = self.fake.0.calls.take();
        for c in &mut calls {
            c[0] = c[0].rsplit('/').next().unwrap().to_owned();
        }
        calls
    }

    pub fn tools_run(&self) -> Vec<String> {
        self.calls().into_iter().map(|c| c[0].clone()).collect()
    }
}

/// A fake whose every wait, and every look at the stop flag, is watched.
pub struct Watch<'a>(pub &'a Fake, pub &'a dyn Fn());

impl Sys for Watch<'_> {
    fn unix(&self) -> i64 {
        self.0.unix()
    }
    fn mono(&self) -> Duration {
        self.0.mono()
    }
    fn sleep(&self, d: Duration) {
        self.0.sleep(d);
        (self.1)();
    }
    fn stopped(&self) -> bool {
        (self.1)();
        self.0.stopped()
    }
    fn run(&self, call: Call<'_>) -> Done {
        self.0.run(call)
    }
}

impl Kit for Watch<'_> {
    fn start(
        &self,
        argv: &[OsString],
        env: &[(OsString, OsString)],
        ends: Ends,
    ) -> Option<Box<dyn Proc>> {
        self.0.start(argv, env, ends)
    }
    fn own_path(&self) -> Option<PathBuf> {
        self.0.own_path()
    }
    fn lstat(&self, path: &Path) -> Option<Meta> {
        self.0.lstat(path)
    }
}

/// Runs `op` on a fresh rig once for each look at the stop flag, the stop at that look, and
/// once without. `check` gets the rig, the reply and the look.
pub fn at_every_look(make: impl Fn() -> Rig, op: Operation, check: impl Fn(&Rig, &str, usize)) {
    let mut at = 0;
    loop {
        let r = make();
        r.fake.0.stop_at.set(Some(at));
        let reply = r.say(op);
        check(&r, &reply, at);
        // The lock is free again, no marker is left, the mountpoint is sealed.
        assert!(!r.say(Operation::Status).contains("busy"));
        let files = names(&r.root.join("run/hearthwire"));
        assert!(
            files.iter().all(|f| f == "vault" || f == "vault.lock"),
            "{files:?}"
        );
        if !r.mounted() && r.point().exists() {
            assert_eq!(mode(&r.point()), 0o500, "look {at}");
        }
        if r.fake.0.looks.get() <= at {
            break; // It ended before this look: the undisturbed run.
        }
        at += 1;
    }
    assert!(at > 5, "only {at} looks");
}

/// Runs `op`; when `at` ms have passed, `act` is done once.
pub fn run_with(r: &Rig, op: Operation, at: u64, act: impl Fn()) -> Result<J, Fail> {
    let start = r.fake.0.clock.get();
    let did = Cell::new(false);
    let kit = Watch(&r.fake, &|| {
        let since = r.fake.0.clock.get() - start;
        if since >= Duration::from_millis(at) && !did.replace(true) {
            act();
        }
    });
    let reply = run(op, &r.env, &r.places, &kit);
    assert!(did.get(), "never came to {at} ms");
    reply
}
