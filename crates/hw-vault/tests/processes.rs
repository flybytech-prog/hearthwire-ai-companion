//! 1.x tests/test_vault_worker.py and test_vault_signals.py with real processes, a real
//! SIGKILL and a daemon that detaches as gocryptfs does.
//!
//! This one program is everything: started as `front` it is the helper (then its worker and
//! its relay, through the crate's own functions), and through links in a scratch `bin` it is
//! gocryptfs, the dialogs, fusermount3 and openssl, KDE Wallet's kwallet-query and qdbus6,
//! and the app's secret-tool and busctl. "Mounted" is a line in a scratch mount table; nothing
//! is ever mounted, and the wallet and the keyring are scratch folders. `HOLD=<point>` makes a stand-in say it is there and wait; `<point>#2` is
//! the second time it comes there.
//!
//! As a test it has its own `main`: the helper roles need a process whose first thread is
//! theirs (a stop signal is held back per thread).
#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Output, Stdio};
use std::time::{Duration, Instant};

use hw_core::dirops::Meta;
use hw_core::tool::{Call, Done};
use hw_desktop::base::{Env, Fail, Sys, error_reply};
use hw_desktop::frontend::ASKPASS_PATH;
use hw_desktop::vaultmount::Places;
use hw_vault::{Ends, Kit, Operation, Proc, Worker};
use rustix::process::{Pid, Signal, kill_process, set_parent_process_death_signal, setsid};

const LONG: Duration = Duration::from_secs(25);
const NAP: Duration = Duration::from_millis(5);

/// What only one front end may run.
const PLASMAS: [&str; 3] = ["kdialog", "kwallet-query", "qdbus6"];
const APPS: [&str; 3] = ["hearthwire-askpass", "secret-tool", "busctl"];
const SHARED: [&str; 3] = ["gocryptfs", "fusermount3", "openssl"];

fn tools() -> impl Iterator<Item = &'static str> {
    SHARED.into_iter().chain(PLASMAS).chain(APPS)
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    let name = Path::new(&args[0]).file_name().unwrap().to_str().unwrap();
    let words: Vec<String> = args[1..]
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if tools().any(|t| t == name) {
        return ExitCode::from(stand_in::run(name, &words));
    }
    match words.first().map(String::as_str) {
        Some("front") => front(&args[2..]),
        // Started by a program that had the stop signals blocked: the mask outlives an exec.
        Some("blocked-front") => {
            hw_core::tool::hold_stop_signals().unwrap();
            become_self(&["front", &words[1]])
        }
        Some(role @ ("claims-signal" | "claims-session")) => {
            if role == "claims-signal" {
                set_parent_process_death_signal(Some(Signal::TERM)).unwrap();
            } else {
                setsid().unwrap();
            }
            let parent = std::os::unix::process::parent_id().to_string();
            become_self(&[hw_vault::WORKER_ARGUMENT, &parent, &words[1]])
        }
        // The file is gone by the time it starts its worker.
        Some("late-front") => {
            stand_in::hold("late");
            front(&args[2..])
        }
        Some(hw_vault::RELAY_ARGUMENT) => {
            stand_in::note("pids", &std::process::id().to_string());
            hw_vault::relay(&args[2..]).map_or(ExitCode::from(2), ExitCode::from)
        }
        Some(hw_vault::WORKER_ARGUMENT) => worker(&args[2], &words[2]),
        _ => cases(&words),
    }
}

fn become_self(args: &[&str]) -> ExitCode {
    let e = Command::new("/proc/self/exe").args(args).exec();
    panic!("{e}");
}

fn print(bytes: &[u8]) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(bytes).and_then(|()| out.flush());
}

fn front(args: &[OsString]) -> ExitCode {
    let (out, code) = hw_vault::front(args);
    print(&out);
    ExitCode::from(code)
}

/// What crate `hearthwire` does for its worker, with the scratch mount table.
fn worker(front: &OsString, op: &str) -> ExitCode {
    let Some(worker) = hw_vault::worker_of(front) else {
        return ExitCode::from(2);
    };
    stand_in::note("pids", &std::process::id().to_string());
    let op = match op {
        "status" => Operation::Status,
        "create" => Operation::Create,
        "unlock" => Operation::Unlock,
        "lock" => Operation::Lock,
        "change" => Operation::ChangePassphrase,
        "add-key" => Operation::AddKey,
        "remove-key" => Operation::RemoveKey,
        "unlock-wallet" => Operation::UnlockWallet,
        "auto-unlock" => Operation::AutoUnlock,
        "purge" => Operation::Purge,
        "destroy" => Operation::Destroy,
        _ => panic!("{op}"),
    };
    let env = Env::from_process();
    let mut places = Places::real(env.owner);
    places.mountinfo = stand_in::root().join("table");
    places.other_device = |_, _| true;
    places.default_runtime = stand_in::root().join("none");
    let (reply, code) = match hw_vault::run(op, &env, &places, &AppDialog(worker)) {
        Ok(reply) => (reply, 0),
        Err(Fail::Code(c)) => (error_reply(c), 0),
        Err(Fail::Stopped) => (error_reply("interrupted"), 143),
    };
    print(format!("{}\n", reply.text()).as_bytes());
    ExitCode::from(code)
}

/// The worker, on a system where the app's dialog is installed as it must be. The one that
/// may really be there is never started.
struct AppDialog(Worker);

impl Sys for AppDialog {
    fn unix(&self) -> i64 {
        self.0.unix()
    }
    fn mono(&self) -> Duration {
        self.0.mono()
    }
    fn sleep(&self, d: Duration) {
        self.0.sleep(d);
    }
    fn run(&self, call: Call<'_>) -> Done {
        self.0.run(call)
    }
    fn stopped(&self) -> bool {
        self.0.stopped()
    }
}

impl Kit for AppDialog {
    fn start(
        &self,
        argv: &[OsString],
        env: &[(OsString, OsString)],
        ends: Ends,
    ) -> Option<Box<dyn Proc>> {
        assert!(argv[0] != ASKPASS_PATH);
        self.0.start(argv, env, ends)
    }
    fn own_path(&self) -> Option<PathBuf> {
        self.0.own_path()
    }
    fn lstat(&self, path: &Path) -> Option<Meta> {
        let mut m = self.0.lstat(Path::new("/"))?;
        m.uid = 0;
        m.mode = if path == Path::new(ASKPASS_PATH) {
            0o100_755
        } else {
            0o040_755
        };
        Some(m)
    }
}

/// The tools.
mod stand_in {
    use super::*;

    pub fn root() -> PathBuf {
        std::env::var_os("HW_ROOT").unwrap().into()
    }

    /// Whether this is an app's home: no tool sees the variable that says so.
    fn app() -> bool {
        root().join("ring").exists()
    }

    /// Adds one line to a file of the scratch folder.
    pub fn note(file: &str, line: &str) {
        let mut f = fs::File::options();
        let f = f.append(true).create(true).open(root().join(file));
        f.unwrap()
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
    }

    /// Notes the point. Where the test asked for it: says so, and waits until it may go on.
    pub fn hold(point: &str) {
        note("steps", point);
        let steps = fs::read_to_string(root().join("steps")).unwrap();
        let nth = steps.lines().filter(|l| *l == point).count();
        let asked = std::env::var("HOLD").unwrap_or_default();
        if asked != point && asked != format!("{point}#{nth}") {
            return;
        }
        note("at", &asked);
        let until = Instant::now() + LONG;
        while !root().join("go").exists() && Instant::now() < until {
            std::thread::sleep(NAP);
        }
    }

    /// Runs the extpass program as gocryptfs does: stdin /dev/null, stdout a pipe.
    fn ask(args: &[String]) -> Option<String> {
        let words: Vec<&String> = args
            .iter()
            .zip(args.iter().skip(1))
            .filter_map(|(a, b)| (a == "-extpass").then_some(b))
            .collect();
        let program = if words[0] == ASKPASS_PATH {
            root().join("bin/hearthwire-askpass")
        } else {
            words[0].into()
        };
        let out = Command::new(program)
            .args(&words[1..])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap().trim().to_owned();
        (out.status.success() && !text.is_empty()).then_some(text)
    }

    fn escaped(p: &str) -> String {
        p.replace(' ', "\\040")
    }

    /// What gets a passphrase or a key on its stdin.
    const TAKES: [&str; 3] = ["-passwd", "--write-password", "store"];

    /// What every tool must find: no variable of ours, no other open file, no terminal.
    fn check(name: &str, args: &[String]) {
        for (k, v) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("HEARTHWIRE_") {
                note("bad", "a variable of the helper");
            }
            if k == "DBUS_SESSION_BUS_ADDRESS" && !v.is_empty() {
                note("bad", "a bus");
            }
        }
        let others = if app() { PLASMAS } else { APPS };
        if others.contains(&name) {
            note("bad", &format!("the other front end's {name}"));
        }
        let fds: Vec<(String, PathBuf)> = fs::read_dir("/proc/self/fd")
            .unwrap()
            .flatten()
            .filter_map(|e| {
                Some((
                    e.file_name().into_string().ok()?,
                    fs::read_link(e.path()).ok()?,
                ))
            })
            .collect();
        for (fd, to) in fds {
            let null = to == Path::new("/dev/null");
            let pipe = to.to_string_lossy().starts_with("pipe:");
            let fine = match fd.as_str() {
                "0" => null || (pipe && args.iter().any(|a| TAKES.contains(&&**a))),
                // A dialog answers into a pipe; the version line; the daemon tells its parent.
                "1" => null || pipe,
                "2" => null,
                _ => to.starts_with("/proc"),
            };
            if !fine {
                note("bad", &format!("{name}: fd {fd}"));
            }
        }
    }

    pub fn run(name: &str, args: &[String]) -> u8 {
        note("pids", &std::process::id().to_string());
        check(name, args);
        let has = |w: &str| args.iter().any(|a| a == w);
        match name {
            "kdialog" | "hearthwire-askpass" => dialog(args),
            "fusermount3" => {
                hold("unmount");
                let table = root().join("table");
                let at = format!(" {} ", escaped(&args[1]));
                let text = fs::read_to_string(&table).unwrap();
                let left: String = text
                    .split_inclusive('\n')
                    .filter(|l| !l.contains(&at))
                    .collect();
                fs::write(table, left).unwrap();
                0
            }
            "openssl" => {
                hold("keygen");
                let mut bytes = [0u8; 32];
                let mut random = fs::File::open("/dev/urandom").unwrap();
                random.read_exact(&mut bytes).unwrap();
                let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                println!("{key}");
                0
            }
            "kwallet-query" => query(args),
            "secret-tool" => secret_tool(args),
            "busctl" => {
                println!("{}", busctl(args));
                0
            }
            "qdbus6" => {
                println!("{}", qdbus(args));
                0
            }
            _ if has("-version") => {
                hold("version");
                if let Some(gone) = std::env::var_os("DELETES") {
                    let _ = fs::remove_file(gone);
                }
                println!("gocryptfs v2.6.1; stand-in");
                0
            }
            _ if has("-init") => init(args),
            _ if has("-passwd") && has("-config") => rekey(args),
            _ if has("-passwd") => passwd(args),
            _ if std::env::var_os("DAEMON").is_some() => daemon(args),
            _ => mount(args),
        }
    }

    fn entry(name: &str) -> PathBuf {
        root()
            .join(if app() { "ring" } else { "wallet" })
            .join(name)
    }

    /// `new` or `real`.
    fn which(name: &str) -> &'static str {
        if name.ends_with(".new") {
            "new"
        } else {
            "real"
        }
    }

    fn put(name: &str, value: &str) {
        fs::write(root().join("next-entry"), value).unwrap();
        fs::rename(root().join("next-entry"), entry(name)).unwrap();
    }

    /// `store <label> | lookup | clear`, then the attributes, the item's name last.
    fn secret_tool(args: &[String]) -> u8 {
        let name = args.last().unwrap();
        let (kind, which) = (&*args[0], which(name));
        match kind {
            "store" => {
                let mut value = String::new();
                std::io::stdin().read_to_string(&mut value).unwrap();
                hold(&format!("store-{which}"));
                if value.len() != 64 {
                    note("bad", "not a whole key, or more");
                }
                put(name, &value);
                0
            }
            "lookup" => {
                hold(&format!("read-{which}"));
                let Ok(value) = fs::read_to_string(entry(name)) else {
                    return 1;
                };
                print(value.as_bytes());
                0
            }
            _ => {
                hold(&format!("clear-{which}"));
                u8::from(fs::remove_file(entry(name)).is_err())
            }
        }
    }

    fn busctl(args: &[String]) -> String {
        let name = args.last().unwrap();
        if name == "Locked" {
            hold("Locked");
            return "b false".into();
        }
        hold("SearchItems");
        if entry(name).exists() {
            r#"aoao 1 "/org/freedesktop/secrets/collection/login/1" 0"#.into()
        } else {
            "aoao 0 0".into()
        }
    }

    /// `--folder Hearthwire --write-password|--read-password <entry> <wallet>`.
    fn query(args: &[String]) -> u8 {
        let (kind, name) = (&*args[2], &*args[3]);
        let which = which(name);
        if kind == "--read-password" {
            hold(&format!("read-{which}"));
            let Ok(value) = fs::read_to_string(entry(name)) else {
                println!("Failed to read entry");
                return 4;
            };
            println!("{value}");
            return 0;
        }
        let mut value = String::new();
        std::io::stdin().read_to_string(&mut value).unwrap();
        hold(&format!("store-{which}"));
        put(name, value.strip_suffix('\n').unwrap_or(&value));
        0
    }

    fn qdbus(args: &[String]) -> String {
        let method = args[2].rsplit('.').next().unwrap();
        hold(method);
        match method {
            "isEnabled" => "true".into(),
            "localWallet" | "Label" => "kdewallet".into(),
            "Locked" => "false".into(),
            "keyDoesNotExist" => (!entry(&args[5]).exists()).to_string(),
            "open" => "7".into(),
            "removeEntry" => {
                let _ = fs::remove_file(entry(&args[5]));
                "0".into()
            }
            _ => "0".into(),
        }
    }

    fn config(args: &[String]) -> Option<&Path> {
        let at = args.iter().position(|a| a == "-config")?;
        Some(Path::new(&args[at + 1]))
    }

    /// `-passwd -config <copy>`: the passphrase, then the key from stdin.
    fn rekey(args: &[String]) -> u8 {
        let config = config(args).unwrap();
        if ask(args) != fs::read_to_string(config).ok() {
            return 12;
        }
        let mut key = String::new();
        std::io::stdin().read_line(&mut key).unwrap();
        if key.trim().len() != 64 {
            return 9;
        }
        let mut temp = config.as_os_str().to_owned();
        temp.push(".tmp");
        fs::write(&temp, format!("key {}", key.trim())).unwrap();
        hold("slot-written");
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o400)).unwrap();
        fs::rename(temp, config).unwrap();
        0
    }

    fn dialog(args: &[String]) -> u8 {
        note("dialogs", &args[3]);
        let (point, answer) = match args[3].as_str() {
            t if t.starts_with("Choose a passphrase") => ("dialog-create", "one"),
            t if t.starts_with("Enter the passphrase") => ("dialog-unlock", "one"),
            t if t.starts_with("Enter the current") => ("dialog-current", "one"),
            _ => ("dialog-new", "two"),
        };
        hold(point);
        println!("{answer}");
        0
    }

    fn init(args: &[String]) -> u8 {
        let dir = Path::new(args.last().unwrap());
        let Some(word) = ask(args) else {
            return 9;
        };
        fs::write(dir.join("gocryptfs.conf.tmp"), word).unwrap();
        hold("init-writes");
        fs::rename(dir.join("gocryptfs.conf.tmp"), dir.join("gocryptfs.conf")).unwrap();
        fs::write(dir.join("gocryptfs.diriv"), "iv").unwrap();
        0
    }

    fn passwd(args: &[String]) -> u8 {
        let dir = Path::new(args.last().unwrap());
        if ask(args) != fs::read_to_string(dir.join("gocryptfs.conf")).ok() {
            return 12;
        }
        let mut new = String::new();
        std::io::stdin().read_line(&mut new).unwrap();
        if new.trim().is_empty() {
            return 9;
        }
        fs::write(dir.join("gocryptfs.conf.tmp"), new.trim()).unwrap();
        hold("rekey");
        fs::rename(dir.join("gocryptfs.conf.tmp"), dir.join("gocryptfs.conf")).unwrap();
        0
    }

    /// gocryptfs without `-fg`: a child in the same group does it all, and says when it is
    /// mounted; then this process ends and the child stays.
    #[expect(
        clippy::zombie_processes,
        reason = "the daemon stays, as gocryptfs's does"
    )]
    fn mount(args: &[String]) -> u8 {
        let mut child = Command::new(std::env::args_os().next().unwrap())
            .args(args)
            .env("DAEMON", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut said = [0u8; 1];
        let up = child.stdout.take().unwrap().read(&mut said);
        if up.is_ok_and(|n| n == 1) {
            return 0;
        }
        child.wait().unwrap().code().map_or(1, |c| c as u8)
    }

    fn daemon(args: &[String]) -> u8 {
        let (cipher, point) = (&args[args.len() - 2], &args[args.len() - 1]);
        let own = Path::new(cipher).join("gocryptfs.conf");
        let (config, said) = match config(args) {
            Some(slot) => (slot, ask(args).map(|key| format!("key {key}"))),
            None => (&*own, ask(args)),
        };
        if said.is_none() || said != fs::read_to_string(config).ok() {
            return 12;
        }
        let uid = rustix::process::getuid().as_raw();
        let line = format!(
            "901 30 0:99 / {} rw - fuse.gocryptfs {} rw,user_id={uid}",
            escaped(point),
            escaped(cipher)
        );
        note("table", &line);
        hold("mounted");
        setsid().unwrap();
        note("daemons", &std::process::id().to_string());
        print(b"+");
        let until = Instant::now() + LONG;
        while Instant::now() < until {
            let table = fs::read_to_string(root().join("table")).unwrap_or_default();
            if !table.contains(&line) {
                return 0;
            }
            std::thread::sleep(NAP);
        }
        0
    }
}

// --- the cases -----------------------------------------------------------------------------

struct Home {
    root: PathBuf,
    /// The helper's file.
    own: PathBuf,
    app: bool,
}

impl Drop for Home {
    fn drop(&mut self) {
        // Whatever a failed case left: only processes that noted themselves in this folder.
        let _ = fs::write(self.root.join("go"), "");
        let _ = fs::write(self.root.join("table"), "");
        for pid in self.pids("pids") {
            if runs(pid) {
                let _ = kill_process(Pid::from_raw(pid).unwrap(), Signal::KILL);
            }
        }
        let _ = fs::set_permissions(self.point(), fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Whether `pid` still runs this program (not a zombie, not another program by now).
fn runs(pid: i32) -> bool {
    let alive = fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "));
    alive && fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| !c.is_empty())
}

fn until(what: &str, mut is: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !is() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(NAP);
    }
}

impl Home {
    fn new() -> Self {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("hw-vault-real-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["bin", "run", "wallet", "data/kwalletd"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        fs::set_permissions(root.join("run"), fs::Permissions::from_mode(0o700)).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let own = std::env::current_exe().unwrap();
        fs::write(root.join("data/kwalletd/kdewallet.kwl"), "").unwrap();
        for tool in tools() {
            symlink(&own, root.join("bin").join(tool)).unwrap();
        }
        fs::write(root.join("table"), "").unwrap();
        Self {
            root,
            own,
            app: false,
        }
    }

    /// The app's, with its keyring.
    fn app(mut self) -> Self {
        fs::create_dir(self.root.join("ring")).unwrap();
        self.app = true;
        self
    }

    fn app_locked() -> Self {
        Self::locked().app()
    }

    fn app_with_slot() -> Self {
        Self::app_locked().and_a_slot()
    }

    fn locked() -> Self {
        let h = Self::new();
        fs::create_dir_all(h.cipher()).unwrap();
        fs::write(h.cipher().join("gocryptfs.conf"), "one").unwrap();
        fs::write(h.cipher().join("gocryptfs.diriv"), "iv").unwrap();
        h
    }

    /// With a working slot.
    fn with_slot() -> Self {
        Self::locked().and_a_slot()
    }

    fn and_a_slot(self) -> Self {
        assert_eq!(self.say("add-key"), OK);
        self.over();
        assert!(self.slot_works());
        self
    }

    fn cipher(&self) -> PathBuf {
        self.root.join("data/hearthwire/vault")
    }
    fn keys(&self) -> PathBuf {
        self.root.join("data/hearthwire/vault-keys")
    }
    fn entry(&self) -> Option<String> {
        fs::read_to_string(self.store().join("encrypted-chat-folder")).ok()
    }
    fn store(&self) -> PathBuf {
        self.root.join(if self.app { "ring" } else { "wallet" })
    }
    fn slot_name(&self) -> &'static str {
        if self.app {
            "secret-service.conf"
        } else {
            "wallet.conf"
        }
    }
    /// What `status` says of a locked folder without a slot.
    fn locked_status(&self) -> String {
        let more = r#","keyring":"secret-service","keyringStorage":"unknown""#;
        let more = if self.app { more } else { "" };
        format!(r#"{{"ok":true,"state":"locked","wallet":"off"{more}}}"#)
    }
    fn slot_works(&self) -> bool {
        let slot = fs::read_to_string(self.keys().join(self.slot_name()));
        slot.is_ok_and(|s| self.entry().is_some_and(|e| s == format!("key {e}")))
    }
    fn point(&self) -> PathBuf {
        self.root.join("run/hearthwire/vault")
    }
    fn lines(&self, file: &str) -> Vec<String> {
        let text = fs::read_to_string(self.root.join(file)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }
    fn pids(&self, file: &str) -> Vec<i32> {
        self.lines(file).iter().flat_map(|l| l.parse()).collect()
    }
    fn conf(&self) -> Option<String> {
        fs::read_to_string(self.cipher().join("gocryptfs.conf")).ok()
    }
    fn mounted(&self) -> bool {
        !self.lines("table").is_empty()
    }
    /// The daemon of the open folder, when it runs.
    fn daemon(&self) -> Option<i32> {
        self.pids("daemons").into_iter().find(|p| runs(*p))
    }

    fn command(&self, role: &str, op: &str, hold: &str) -> Command {
        let mut c = Command::new(&self.own);
        c.args([role, op]).env_clear();
        self.dress(&mut c, hold);
        c
    }

    fn dress(&self, c: &mut Command, hold: &str) {
        c.env("HOME", &self.root)
            .env("PATH", self.root.join("bin"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("DBUS_SESSION_BUS_ADDRESS", "")
            .env(
                "HEARTHWIRE_FRONTEND",
                if self.app { "app" } else { "plasma" },
            )
            .env("HW_ROOT", &self.root)
            .env("HOLD", hold)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    }

    fn say(&self, op: &str) -> String {
        reply(&self.command("front", op, "").output().unwrap(), 0)
    }

    /// Starts `op` and waits until a stand-in is at `point`.
    fn held(&self, op: &str, point: &str) -> Child {
        let child = self.command("front", op, point).spawn().unwrap();
        until(point, || self.lines("at") == [point]);
        child
    }

    /// The same, started by a program that ignored these signals.
    fn held_with(&self, ignored: &str, op: &str, point: &str) -> Child {
        let mut c = Command::new("/bin/sh");
        c.arg("-c")
            .arg(format!("trap '' {ignored}; exec \"$0\" front {op}"))
            .arg(&self.own)
            .env_clear();
        self.dress(&mut c, point);
        let child = c.spawn().unwrap();
        until(point, || self.lines("at") == [point]);
        child
    }

    /// Every process of the run is gone, but the daemon of an open folder.
    fn over(&self) {
        until("the end of the run", || {
            let daemon = self.daemon().filter(|_| self.mounted());
            self.pids("pids")
                .into_iter()
                .all(|p| Some(p) == daemon || !runs(p))
        });
        assert_eq!(self.lines("bad"), [""; 0]);
        let _ = fs::remove_file(self.root.join("at"));
        let _ = fs::remove_file(self.root.join("go"));
        // The vault lock is free, no marker is left, a bare mountpoint is sealed.
        let app = self.root.join("run/hearthwire");
        let lock = fs::File::open(app.join("vault.lock")).unwrap();
        lock.try_lock().unwrap();
        assert!(!app.join("passwd.status").exists() && !app.join("passwd.status.tmp").exists());
        assert!(!self.cipher().join("gocryptfs.conf.tmp").exists());
        if !self.mounted() && self.point().exists() {
            let mode = fs::metadata(self.point()).unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, 0o500);
        }
    }
}

fn reply(out: &Output, code: i32) -> String {
    let text = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(out.status.code(), Some(code), "{text}");
    assert!(out.stderr.is_empty());
    text.strip_suffix('\n').expect("one line").to_owned()
}

fn send(child: &Child, signal: Signal) {
    kill_process(Pid::from_child(child), signal).unwrap();
}

/// SIGKILL for the front, as Plasma does when it drops a source.
fn kill(mut child: Child) {
    child.kill().unwrap();
    child.wait().unwrap();
}

const OK: &str = r#"{"ok":true}"#;
const INTERRUPTED: &str = r#"{"ok":false,"error":"interrupted"}"#;
const LOCKED: &str = r#"{"ok":true,"state":"locked","wallet":"off"}"#;
const UNLOCKED: &str = r#"{"ok":true,"state":"unlocked","wallet":"off"}"#;
const ABSENT: &str = r#"{"ok":true,"state":"absent"}"#;

/// The whole life of a folder. Its daemon outlives the helper that started it, and every
/// later run.
fn the_open_folder_outlives_every_run() {
    let h = Home::new();
    assert_eq!(h.say("status"), ABSENT);
    assert_eq!(h.say("create"), OK);
    let daemon = h.daemon().expect("the daemon went with the helper");
    h.over();
    // Of its own session, so nothing sent to a group of ours could reach it.
    assert_eq!(
        rustix::process::getsid(Pid::from_raw(daemon))
            .unwrap()
            .as_raw_pid(),
        daemon
    );
    for op in ["status", "unlock", "create", "change", "destroy"] {
        h.say(op);
        h.over();
        assert_eq!(h.daemon(), Some(daemon), "{op}");
    }
    assert_eq!(h.say("status"), UNLOCKED);
    assert_eq!(h.say("lock"), OK);
    until("the daemon's end", || h.daemon().is_none());
    assert_eq!(h.say("status"), LOCKED);
    // The new passphrase went from the second dialog into gocryptfs.
    assert_eq!(h.say("change"), OK);
    assert!(h.conf().as_deref() == Some("two"));
    h.over();
    assert_eq!(h.say("destroy"), OK);
    assert_eq!(h.say("status"), ABSENT);
}

fn a_killed_front_at_the_unlock_dialog() {
    let h = Home::locked();
    kill(h.held("unlock", "dialog-unlock"));
    h.over();
    assert!(!h.mounted() && h.daemon().is_none());
    assert_eq!(h.say("status"), LOCKED);
}

/// The mount is up, gocryptfs has not said so: it goes again.
fn a_killed_front_after_the_mount_came_up() {
    let h = Home::locked();
    kill(h.held("unlock", "mounted"));
    h.over();
    assert!(!h.mounted() && h.daemon().is_none());
    assert_eq!(h.say("unlock"), OK);
}

fn a_killed_front_at_the_dialogs_of_create() {
    let h = Home::new();
    kill(h.held("create", "dialog-create"));
    h.over();
    assert!(!h.cipher().exists());
    // The second one: the new folder is whole and stays, locked.
    kill(h.held("create", "dialog-unlock"));
    h.over();
    assert_eq!(h.say("status"), LOCKED);
}

fn a_killed_front_while_init_writes() {
    let h = Home::new();
    let child = h.held("create", "init-writes");
    kill(child);
    std::thread::sleep(Duration::from_millis(400));
    assert!(h.cipher().join("gocryptfs.conf.tmp").exists(), "cut off");
    fs::write(h.root.join("go"), "").unwrap();
    h.over();
    assert_eq!(h.say("status"), LOCKED);
    assert!(
        !h.lines("dialogs")
            .iter()
            .any(|d| d.starts_with("Enter the passphrase"))
    );
}

fn a_killed_front_at_the_dialogs_of_a_change() {
    for point in ["dialog-current", "dialog-new"] {
        let h = Home::locked();
        let child = h.held("change", point);
        // The second dialog waits for this: it is said only once the first one is closed.
        let said = h.root.join("run/hearthwire/passwd.status").exists();
        assert_eq!(said, point == "dialog-new");
        kill(child);
        h.over();
        assert!(h.conf().as_deref() == Some("one"));
        assert_eq!(h.say("change"), OK, "after {point}");
    }
}

fn a_killed_front_while_the_change_is_written() {
    let h = Home::locked();
    kill(h.held("change", "rekey"));
    std::thread::sleep(Duration::from_millis(400));
    assert!(h.cipher().join("gocryptfs.conf.tmp").exists(), "cut off");
    fs::write(h.root.join("go"), "").unwrap();
    h.over();
    assert!(h.conf().as_deref() == Some("two"));
}

/// An unmount is never cut short; the folder is then locked.
fn a_killed_front_during_lock() {
    let h = Home::locked();
    assert_eq!(h.say("unlock"), OK);
    kill(h.held("lock", "unmount"));
    fs::write(h.root.join("go"), "").unwrap();
    h.over();
    assert!(!h.mounted());
}

fn a_killed_front_that_waited_for_the_lock() {
    let h = Home::locked();
    assert_eq!(h.say("unlock"), OK);
    let daemon = h.daemon();
    let lock = fs::File::open(h.root.join("run/hearthwire/vault.lock")).unwrap();
    lock.lock().unwrap();
    let before = h.pids("pids").len();
    let child = h.command("front", "unlock", "").spawn().unwrap();
    // The worker, and its question for the version.
    until("the worker", || h.pids("pids").len() >= before + 2);
    kill(child);
    until("the worker's end", || {
        h.pids("pids")
            .iter()
            .all(|p| Some(*p) == daemon || !runs(*p))
    });
    drop(lock);
    assert!(daemon.is_some() && h.daemon() == daemon && h.mounted());
    assert_eq!(h.say("lock"), OK);
}

/// SIGTERM ignored when the front end started us: the kernel's signal is lost, the change of
/// parent is not.
fn a_killed_front_with_sigterm_ignored() {
    let h = Home::locked();
    kill(h.held_with("TERM", "unlock", "dialog-unlock"));
    h.over();
    assert!(!h.mounted());
}

/// Whichever stop signal is left, the worker gets it: the front passes on all three.
fn a_stop_signal_with_the_others_ignored() {
    for (ignored, signal) in [
        ("HUP INT", Signal::TERM),
        ("TERM INT", Signal::HUP),
        ("TERM HUP", Signal::INT),
    ] {
        let h = Home::locked();
        let child = h.held_with(ignored, "unlock", "dialog-unlock");
        send(&child, signal);
        let out = child.wait_with_output().unwrap();
        assert_eq!(reply(&out, 143), INTERRUPTED);
        h.over();
        assert!(!h.mounted());
    }
}

/// 1.x test_a_blocked_sigterm_is_still_forwarded, and a killed front in that state.
fn a_front_started_with_the_stop_signals_blocked() {
    for killed in [false, true] {
        let h = Home::locked();
        let child = h
            .command("blocked-front", "unlock", "dialog-unlock")
            .spawn()
            .unwrap();
        until("the dialog", || h.lines("at") == ["dialog-unlock"]);
        if killed {
            kill(child);
        } else {
            send(&child, Signal::TERM);
            let out = child.wait_with_output().unwrap();
            assert_eq!(reply(&out, 143), INTERRUPTED);
        }
        h.over();
        assert!(!h.mounted());
    }
}

/// The front waits for the undo, passes the one reply on and exits 143.
fn a_stop_signal_to_the_front() {
    for signal in [Signal::TERM, Signal::HUP, Signal::INT] {
        for (op, point) in [("unlock", "mounted"), ("change", "dialog-new")] {
            let h = Home::locked();
            let child = h.held(op, point);
            send(&child, signal);
            let out = child.wait_with_output().unwrap();
            assert_eq!(reply(&out, 143), INTERRUPTED);
            let left = h.pids("pids").into_iter().filter(|p| runs(*p)).count();
            assert_eq!(left, 0, "the front ended before the run was over");
            h.over();
            assert!(!h.mounted() && h.conf().as_deref() == Some("one"));
        }
    }
}

/// An upgrade replaces or deletes the file while the helper runs.
fn a_replaced_program_file() {
    // Gone before the worker starts: the same version still does the job.
    let mut h = Home::locked();
    let copy = h.root.join("own");
    fs::copy(&h.own, &copy).unwrap();
    h.own = copy.clone();
    let child = h.command("late-front", "unlock", "late").spawn().unwrap();
    until("the front", || h.lines("at") == ["late"]);
    fs::remove_file(&copy).unwrap();
    fs::write(h.root.join("go"), "").unwrap();
    assert_eq!(reply(&child.wait_with_output().unwrap(), 0), OK);
    let own = std::env::current_exe().unwrap();
    h.own = own.clone();
    assert_eq!(h.say("lock"), OK);
    // The relay needs the name: without it no dialog opens. Another file there is no relay.
    for replaced in [false, true] {
        fs::copy(&own, &copy).unwrap();
        h.own = copy.clone();
        let _ = fs::remove_file(h.root.join("dialogs"));
        let mut c = if replaced {
            fs::copy(&own, h.root.join("next")).unwrap();
            let _ = fs::remove_file(h.root.join("at"));
            let _ = fs::remove_file(h.root.join("go"));
            h.command("late-front", "change", "late")
        } else {
            h.command("front", "change", "")
        };
        if !replaced {
            c.env("DELETES", &copy);
        }
        let child = c.spawn().unwrap();
        if replaced {
            until("the front", || h.lines("at") == ["late"]);
            fs::rename(h.root.join("next"), &copy).unwrap();
            // The kernel's text for a file that is gone; a file really named so is not us.
            fs::copy(&copy, h.root.join("own (deleted)")).unwrap();
            fs::write(h.root.join("go"), "").unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert_eq!(reply(&out, 0), r#"{"ok":false,"error":"missing-tool"}"#);
        assert_eq!(h.lines("dialogs"), [""; 0]);
    }
    assert!(h.conf().as_deref() == Some("one"));
}

/// The worker argument does nothing for whoever else gives it, whatever part of a worker it
/// has. The relay runs its one exact command line, into a pipe, for any caller, and nothing
/// else.
fn the_worker_is_for_its_front_and_the_relay_for_its_one_line() {
    let h = Home::locked();
    let me = std::process::id().to_string();
    for args in [
        vec![hw_vault::WORKER_ARGUMENT, &me, "destroy"],
        vec![hw_vault::WORKER_ARGUMENT, "1", "destroy"],
    ] {
        let mut c = Command::new(&h.own);
        c.args(args).env_clear();
        h.dress(&mut c, "");
        let out = c.output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
    // Each with the right parent, but only one of a death signal and a session of its own.
    for role in ["claims-signal", "claims-session"] {
        let out = h.command(role, "status", "").output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{role}: {said}");
        assert!(out.stdout.is_empty() && h.pids("pids").is_empty());
    }
    let marker = h.root.join("run/passwd.status");
    let dialog = h.root.join("bin/kdialog");
    let title = ["--title", "Hearthwire", "--password"];
    let prompt = "Enter the current passphrase for the Hearthwire encrypted chat folder.";
    let relay = |prompt: &str, out: Stdio| {
        let mut c = Command::new(&h.own);
        c.arg(hw_vault::RELAY_ARGUMENT).arg(&marker).arg(&dialog);
        c.args(title).arg(prompt).env_clear();
        h.dress(&mut c, "");
        c.stdout(out).output().unwrap()
    };
    // Another prompt, or no pipe to answer into.
    assert_eq!(relay("Anything", Stdio::piped()).status.code(), Some(2));
    assert_eq!(relay(prompt, Stdio::null()).status.code(), Some(2));
    assert!(!marker.exists() && h.lines("dialogs").is_empty());
    // As gocryptfs runs it: the answer goes by, the status is published.
    let out = relay(prompt, Stdio::piped());
    assert!(out.status.code() == Some(0) && out.stdout == b"one\n");
    assert_eq!(fs::read(&marker).unwrap(), b"0");
    // It cannot say so: then it fails.
    fs::remove_file(&marker).unwrap();
    fs::write(h.root.join("run/passwd.status.tmp"), "").unwrap();
    assert_eq!(relay(prompt, Stdio::piped()).status.code(), Some(1));
    // No such dialog.
    fs::remove_file(h.root.join("run/passwd.status.tmp")).unwrap();
    fs::remove_file(&dialog).unwrap();
    assert_eq!(relay(prompt, Stdio::piped()).status.code(), Some(127));
    assert_eq!(fs::read(&marker).unwrap(), b"127");
    // The dialog got none of our variables.
    assert_eq!(h.lines("bad"), [""; 0]);
}

/// The file names in a folder; empty when it is missing.
fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<String> = entries.flat_map(|e| e.file_name().into_string()).collect();
    all.sort();
    all
}

/// Runs `op` once, and then again for each point its tools came to, held there: the front
/// gets SIGKILL, or SIGTERM. `check` gets the home, the reply (none from a killed front) and
/// the point. A tool that is not ended by then may go on.
fn at_every_step(op: &str, make: Make, check: fn(&Home, Option<&str>, &str)) {
    let h = make();
    let _ = fs::remove_file(h.root.join("steps"));
    assert_eq!(h.say(op).get(..10), OK.get(..10));
    h.over();
    let mut steps = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for step in h.lines("steps") {
        seen.push(step.clone());
        let nth = seen.iter().filter(|s| **s == step).count();
        steps.push(format!("{step}#{nth}"));
    }
    assert!(steps.len() > 3, "{steps:?}");
    let one = |step: &str, killed: bool| {
        let h = make();
        let _ = fs::remove_file(h.root.join("steps"));
        let mut child = h.held(op, step);
        send(&child, if killed { Signal::KILL } else { Signal::TERM });
        std::thread::sleep(Duration::from_millis(400));
        fs::write(h.root.join("go"), "").unwrap();
        let reply = if killed {
            child.wait().unwrap();
            None
        } else {
            let out = child.wait_with_output().unwrap();
            let code = if out.stdout.starts_with(br#"{"ok":true"#) {
                0
            } else {
                143
            };
            Some(reply(&out, code))
        };
        h.over();
        check(&h, reply.as_deref(), step);
    };
    // Each waits most of its time, and has a home of its own.
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                loop {
                    let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(step) = steps.get(n / 2) else {
                        return;
                    };
                    one(step, n.is_multiple_of(2));
                }
            });
        }
    });
}

type Make = fn() -> Home;

/// What deletes a key's entry with the folder. A purge by the app runs no tool at all, and
/// leaves its item (the crate's own tests).
const DELETES: [(&str, Make); 3] = [
    ("destroy", Home::with_slot),
    ("purge", Home::with_slot),
    ("destroy", Home::app_with_slot),
];

/// Of either front end.
const WITH_SLOT: [Make; 2] = [Home::with_slot, Home::app_with_slot];

/// The front is gone or stopped at any step of a new set-up: the old slot or the new one
/// opens the folder, and nothing is left beside it.
fn a_set_up_ended_at_any_step_leaves_a_working_slot() {
    for make in WITH_SLOT {
        at_every_step("add-key", make, |h, reply, step| {
            assert!(
                [None, Some(OK), Some(INTERRUPTED)].contains(&reply),
                "{step}"
            );
            assert!(h.slot_works(), "{step}");
            assert_eq!(names(&h.keys()), [h.slot_name()], "{step}");
            assert_eq!(names(&h.store()), ["encrypted-chat-folder"], "{step}");
            assert_eq!(h.say("unlock-wallet"), OK, "{step}");
        });
    }
}

/// The first one: it works, or nothing of it is left.
fn a_first_set_up_ended_at_any_step_leaves_all_or_nothing() {
    for make in [Home::locked, Home::app_locked] {
        at_every_step("add-key", make, |h, reply, step| {
            let works = h.slot_works();
            assert!(reply.is_none() || works == (reply == Some(OK)), "{step}");
            let left = |all: &'static str| if works { vec![all] } else { vec![] };
            assert_eq!(names(&h.keys()), left(h.slot_name()), "{step}");
            assert_eq!(names(&h.store()), left("encrypted-chat-folder"));
            // The write of the entry, once begun, is let finish.
            assert!(works || !step.starts_with("store-real"), "{step}");
            assert_eq!(h.say("unlock"), OK, "{step}");
        });
    }
}

/// 1.x test_a_killed_front_during_add_key_keeps_the_open_folder.
fn a_set_up_ended_at_any_step_keeps_the_open_folder() {
    fn opened(h: Home) -> Home {
        assert_eq!(h.say("unlock"), OK);
        h.over();
        h
    }
    let make: [Make; 2] = [|| opened(Home::locked()), || opened(Home::app_locked())];
    for make in make {
        at_every_step("add-key", make, |h, _, step| {
            assert!(h.mounted() && h.daemon().is_some(), "{step}");
            assert_eq!(h.slot_works(), !names(&h.keys()).is_empty(), "{step}");
            assert_eq!(h.say("lock"), OK, "{step}");
        });
    }
}

fn an_unlock_with_the_key_ended_at_any_step() {
    let ops = ["unlock-wallet", "auto-unlock"];
    for (op, make) in ops.iter().flat_map(|op| WITH_SLOT.map(|m| (*op, m))) {
        at_every_step(op, make, |h, reply, step| {
            assert!(
                reply.is_none() || h.mounted() == (reply == Some(OK)),
                "{step}"
            );
            assert_eq!(h.daemon().is_some(), h.mounted(), "{step}");
            assert!(h.slot_works(), "{step}");
            assert_eq!(h.say("unlock-wallet"), OK, "{step}");
        });
    }
}

/// Finished, or a second run finishes it.
fn a_removal_ended_at_any_step_is_finished_by_the_next() {
    for make in WITH_SLOT {
        at_every_step("remove-key", make, |h, _, step| {
            assert!(h.slot_works() || names(&h.keys()).is_empty(), "{step}");
            assert_eq!(h.say("remove-key"), OK, "{step}");
            assert!(names(&h.keys()).is_empty() && names(&h.store()).is_empty());
            assert_eq!(h.say("status"), h.locked_status(), "{step}");
        });
    }
}

/// Nothing went, or everything did: the worker finishes without its front.
fn a_destroy_or_purge_ended_at_any_step_is_whole() {
    for (op, make) in DELETES {
        at_every_step(op, make, |h, reply, step| {
            let gone = !h.cipher().exists();
            assert_eq!(gone, !h.keys().exists(), "{step}");
            assert_eq!(gone, h.entry().is_none(), "{step}");
            assert!(gone || h.slot_works(), "{step}");
            assert!(
                reply.is_none() || gone == (reply != Some(INTERRUPTED)),
                "{step}"
            );
            // A tool of the key's store runs only after the files went.
            assert!(gone || step.starts_with("version"), "{step}");
        });
    }
}

/// `create` over the slot of an older folder: the slot's files go, the entry never does.
fn a_create_beside_an_old_slot_ended_at_any_step() {
    fn older(h: Home) -> Home {
        fs::remove_dir_all(h.cipher()).unwrap();
        h
    }
    let make: [Make; 2] = [|| older(Home::with_slot()), || older(Home::app_with_slot())];
    for make in make {
        at_every_step("create", make, |h, reply, step| {
            assert!(h.entry().is_some(), "{step}");
            assert!(
                h.mounted() == (reply == Some(OK)) || reply.is_none(),
                "{step}"
            );
            let whole = names(&h.cipher()) == ["gocryptfs.conf", "gocryptfs.diriv"];
            assert!(whole || !h.cipher().exists(), "{step}");
            assert!(!h.keys().exists() || step.starts_with("version"), "{step}");
        });
    }
}

/// SIGKILL for the worker itself: nothing undoes the step. What the docs say is left, and
/// that the passphrase and the next run always work.
fn a_killed_worker_in_the_middle_of_a_slot() {
    let end = |h: &Home, op: &str, point: &str| {
        let _ = fs::remove_file(h.root.join("pids"));
        let child = h.held(op, point);
        let worker = h.pids("pids")[0];
        kill_process(Pid::from_raw(worker).unwrap(), Signal::KILL).unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(reply(&out, 0), r#"{"ok":false,"error":"os-error"}"#);
        until("the end of the tools", || {
            h.pids("pids").into_iter().all(|p| !runs(p))
        });
        let _ = fs::remove_file(h.root.join("at"));
    };
    // Between the swap and the entry: the new slot, the old key.
    for make in WITH_SLOT {
        let h = make();
        end(&h, "add-key", "store-real");
        assert!(!h.slot_works());
        let slot = h.slot_name();
        assert_eq!(names(&h.keys()), [slot, &format!("{slot}.old")]);
        let error = |code: &str| format!(r#"{{"ok":false,"error":"{code}"}}"#);
        assert_eq!(h.say("unlock-wallet"), error("wallet-mismatch"));
        assert_eq!(h.say("unlock"), OK);
        assert_eq!(h.say("lock"), OK);
        assert_eq!(h.say("add-key"), OK);
        assert!(h.slot_works());
        assert_eq!(names(&h.keys()), [slot]);
        assert_eq!(names(&h.store()), ["encrypted-chat-folder"]);
        h.over();
    }
    // After the files, before the entry: only this leaves one behind.
    for (op, make) in DELETES {
        let h = make();
        end(&h, op, "keygen");
        assert!(!h.cipher().exists() && h.entry().is_some(), "{op}");
        assert_eq!(h.keys().exists(), op == "purge");
        assert_eq!(h.say(op).get(..10), OK.get(..10));
        assert_eq!(h.entry().is_none(), op == "purge", "{op}");
    }
}

type Case = (&'static str, fn());

macro_rules! list {
    ($($name:ident),* $(,)?) => { &[$((stringify!($name), $name as fn())),*] };
}

const CASES: &[Case] = list![
    the_open_folder_outlives_every_run,
    a_killed_front_at_the_unlock_dialog,
    a_killed_front_after_the_mount_came_up,
    a_killed_front_at_the_dialogs_of_create,
    a_killed_front_while_init_writes,
    a_killed_front_at_the_dialogs_of_a_change,
    a_killed_front_while_the_change_is_written,
    a_killed_front_during_lock,
    a_killed_front_that_waited_for_the_lock,
    a_killed_front_with_sigterm_ignored,
    a_stop_signal_to_the_front,
    a_stop_signal_with_the_others_ignored,
    a_front_started_with_the_stop_signals_blocked,
    a_replaced_program_file,
    the_worker_is_for_its_front_and_the_relay_for_its_one_line,
    a_set_up_ended_at_any_step_leaves_a_working_slot,
    a_first_set_up_ended_at_any_step_leaves_all_or_nothing,
    a_set_up_ended_at_any_step_keeps_the_open_folder,
    an_unlock_with_the_key_ended_at_any_step,
    a_removal_ended_at_any_step_is_finished_by_the_next,
    a_destroy_or_purge_ended_at_any_step_is_whole,
    a_create_beside_an_old_slot_ended_at_any_step,
    a_killed_worker_in_the_middle_of_a_slot,
];

/// Runs the cases whose name has one of the words (all without), in libtest's own words.
fn cases(words: &[String]) -> ExitCode {
    let words: Vec<&String> = words.iter().filter(|w| !w.starts_with('-')).collect();
    let asked = |name: &str| words.is_empty() || words.iter().any(|w| name.contains(*w));
    let (mut passed, mut failed) = (0, 0);
    for (name, case) in CASES.iter().filter(|(n, _)| asked(n)) {
        let ok = std::thread::spawn(*case).join().is_ok();
        println!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
        if ok { passed += 1 } else { failed += 1 }
    }
    let word = if failed == 0 { "ok" } else { "FAILED" };
    println!(
        "\ntest result: {word}. {passed} passed; {failed} failed; 0 ignored; 0 measured; {} filtered out",
        CASES.len() - passed - failed
    );
    ExitCode::from(u8::from(failed != 0))
}
