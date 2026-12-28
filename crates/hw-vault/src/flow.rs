//! `--vault`: what each operation does, step by step (1.x core/vault.py).
//!
//! Every step runs under the vault lock and starts from what the mount table and the folders
//! say. A stop (`Fail::Stopped`) comes only where the code asks for it (`check_stop`, `wait`);
//! each such place is followed by the undo of what this run has begun:
//!
//! - a started program is ended by dropping it (`Proc`), its group with it, and only then is
//!   the mount table looked at, so a mount that was just being made is seen;
//! - unlock: whatever came up is unmounted and the bare mountpoint sealed;
//! - create: what an unfinished `-init` wrote goes, then the folder, but never a config that
//!   may be another session's (`forget_init`);
//! - change-passphrase: the marker and a cut-off new config go; the old config was never
//!   touched, gocryptfs replaces it by one rename.
//!
//! A gocryptfs that has all it needs and writes gets `FINISH` to end by itself instead.

use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::dirops::{self, Meta};
use hw_core::storage::{APP_DIR, Access, PrivateDir};
use hw_core::tool::{Call, Done};
use hw_desktop::base::{
    self, Env, Fail, LockRule, OS_ERROR, Res, Sys, check_stop, open_read, os, refuse, wait,
};
use hw_desktop::frontend::{self, ASKPASS_PATH, Mode};
use hw_desktop::json::J;
use hw_desktop::mountinfo::Mount;
use hw_desktop::vaultmount::{
    self, KEYRING_SLOT, KEYS_DIR, LOCK, Paths, Places, Root, VAULT_DIR, WALLET_SLOT, is_of,
    is_ours, mount_root, top_mount,
};

use crate::contract::{self, CONF_FILE, CONF_TEMP, MARKER_TEMP, PASSWD_MARKER, Phase};

/// How long a short tool may take.
const TOOL_TIMEOUT: Duration = Duration::from_secs(30);
/// After the current-passphrase dialog: a wrong passphrase ends gocryptfs within this, and
/// the second dialog never opens.
const PASSWD_GRACE: Duration = Duration::from_secs(1);
/// What a gocryptfs that is already writing gets after a stop. The front end's kill comes
/// sooner, but it reaches only the front.
const FINISH: Duration = Duration::from_secs(10);
/// How long a config without its diriv gets to become whole, before it counts as a leftover.
const BEING_MADE: Duration = Duration::from_secs(1);
/// The browser engine lets go of its files about a second after the chat is closed.
const UNMOUNT_RETRIES: [Duration; 2] = [Duration::from_millis(500), Duration::from_secs(1)];
/// The bare mountpoint: writable only right before a mount, so nothing is ever written into
/// the memory file system below a locked folder. fusermount3 refuses a sealed one.
const SEALED_MODE: u32 = 0o500;
const FIRST_LOOK: Duration = Duration::from_millis(1);
const LOOK: Duration = Duration::from_millis(50);

/// Another widget's dialog may hold the lock for as long as its user takes.
const PATIENT: LockRule = LockRule {
    wait: Duration::from_secs(10 * 365 * 24 * 3600),
    ..LOCK
};

const MISSING: Fail = Fail::Code("missing-tool");
/// A key slot command, or `create` and `destroy` while a slot is there: the next slice (039b). The front
/// ends show it as "nothing was changed".
const NOT_YET: &str = "not-yet";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Status,
    Create,
    Unlock,
    Lock,
    ChangePassphrase,
    Destroy,
    /// `add-key`, `remove-key`, `auto-unlock`, `unlock --method wallet`.
    Slot,
}

/// A started program. Dropping it ends it, its whole group with it, when it still runs; one
/// that ended by itself is only reaped.
pub trait Proc {
    fn exited(&self) -> bool;
    /// Its exit code; `None` when a signal ended it.
    fn code(&mut self) -> Option<i32>;
}

/// The pipe ends a program gets; /dev/null where there is none.
#[derive(Debug, Default)]
pub struct Ends {
    pub stdin: Option<OwnedFd>,
    pub stdout: Option<OwnedFd>,
}

/// The system of a `--vault` run (`worker::Worker`; tests: a fake with its own time).
pub trait Kit: Sys {
    fn start(
        &self,
        argv: &[OsString],
        env: &[(OsString, OsString)],
        ends: Ends,
    ) -> Option<Box<dyn Proc>>;
    /// This program's path, while the name still is the file that runs.
    fn own_path(&self) -> Option<PathBuf>;
    fn lstat(&self, path: &Path) -> Option<Meta>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// No cipher folder, or an empty one.
    Absent,
    Locked,
    Unlocked,
    /// Files but no config: only `destroy` helps.
    Damaged,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Locked => "locked",
            Self::Unlocked => "unlocked",
            Self::Damaged => "damaged",
        }
    }
}

struct Tools {
    gocryptfs: Option<PathBuf>,
    /// kdialog, or the app's own.
    dialog: Option<PathBuf>,
    fusermount: Option<PathBuf>,
    /// gocryptfs is there, but too old or unclear.
    old: bool,
}

struct Vault<'a> {
    env: &'a Env,
    places: &'a Places,
    kit: &'a dyn Kit,
    mode: Mode,
    tools: Tools,
    at: Paths,
}

fn done() -> Res<J> {
    Ok(J::obj([("ok", J::Bool(true))]))
}

/// Runs one operation: its reply, a fixed code, or `Stopped` with the step undone.
pub fn run(op: Operation, env: &Env, places: &Places, kit: &dyn Kit) -> Res<J> {
    if op == Operation::Slot {
        return refuse(NOT_YET);
    }
    let mode = frontend::mode(env)?;
    let v = Vault {
        env,
        places,
        kit,
        mode,
        tools: find_tools(env, mode, kit)?,
        at: vaultmount::paths(env)?,
    };
    match op {
        Operation::Status => v.status(),
        Operation::Create => v.create(),
        Operation::Unlock => v.unlock(),
        Operation::Lock => v.lock(),
        Operation::ChangePassphrase => v.change_passphrase(),
        Operation::Destroy => v.destroy(),
        Operation::Slot => refuse(NOT_YET),
    }
}

// --- the tools ---------------------------------------------------------------------------

fn find_tools(env: &Env, mode: Mode, kit: &dyn Kit) -> Res<Tools> {
    let find = |name| hw_core::program::find(name, env.path());
    let gocryptfs = find(contract::GOCRYPTFS);
    let old = match &gocryptfs {
        Some(g) => !is_new(g, env, mode, kit)?,
        None => false,
    };
    let dialog = match mode {
        Mode::Plasma => find(contract::KDIALOG),
        // Never from PATH, and never kdialog instead.
        Mode::App => {
            let path = Path::new(ASKPASS_PATH);
            frontend::trusted_program(path, &|p| kit.lstat(p)).then(|| path.to_owned())
        }
    };
    Ok(Tools {
        gocryptfs,
        dialog,
        fusermount: find(contract::FUSERMOUNT),
        old,
    })
}

/// The one output of a tool that is read: gocryptfs's version line.
fn is_new(gocryptfs: &Path, env: &Env, mode: Mode, kit: &dyn Kit) -> Res<bool> {
    let argv = [gocryptfs.as_os_str().to_owned(), contract::VERSION.into()];
    contract::check(&argv, mode, None)?;
    let done = kit.run(Call {
        exe: gocryptfs,
        args: &[contract::VERSION],
        env: &env.vars,
        timeout: Some(TOOL_TIMEOUT),
        max_out: 4096,
        out: None,
        stop: None,
    });
    Ok(matches!(done, Done::Exited { code: Some(0), out } if contract::new_enough(&out)))
}

impl Vault<'_> {
    fn missing(&self) -> Vec<&'static str> {
        let t = &self.tools;
        let dialog = match self.mode {
            Mode::Plasma => contract::KDIALOG,
            Mode::App => contract::ASKPASS,
        };
        [
            (t.gocryptfs.is_none(), contract::GOCRYPTFS),
            (t.old, contract::GOCRYPTFS_V2),
            (t.dialog.is_none(), dialog),
            (t.fusermount.is_none(), contract::FUSERMOUNT),
        ]
        .into_iter()
        .filter_map(|(gone, name)| gone.then_some(name))
        .collect()
    }

    fn gocryptfs(&self) -> Res<&Path> {
        let found = self.tools.gocryptfs.as_deref().filter(|_| !self.tools.old);
        found.ok_or(MISSING)
    }

    fn dialog(&self) -> Res<&Path> {
        self.tools.dialog.as_deref().ok_or(MISSING)
    }

    /// Everything a mount needs.
    fn need_all(&self) -> Res<()> {
        self.gocryptfs()?;
        self.dialog()?;
        self.tools.fusermount.as_ref().map(drop).ok_or(MISSING)
    }

    // --- programs -------------------------------------------------------------------------

    /// Starts a program that may wait for the user: never after a stop.
    fn start(&self, argv: &[OsString], own: Option<&Path>, ends: Ends) -> Res<Box<dyn Proc>> {
        check_stop(self.kit)?;
        self.begin(argv, own, ends)
    }

    /// The one place a program of this crate starts, but for `is_new`'s version line: the
    /// contract's check comes first.
    fn begin(&self, argv: &[OsString], own: Option<&Path>, ends: Ends) -> Res<Box<dyn Proc>> {
        contract::check(argv, self.mode, own)?;
        self.kit.start(argv, &self.env.vars, ends).ok_or(MISSING)
    }

    /// The exit code (-1: a signal ended it); `None` after `timeout`. With `stoppable`, a
    /// stop ends the wait, but not when the program had ended first: that step is finished.
    fn wait(
        &self,
        p: &mut dyn Proc,
        timeout: Option<Duration>,
        stoppable: bool,
    ) -> Res<Option<i32>> {
        let until = timeout.map(|t| self.kit.mono() + t);
        let mut pause = FIRST_LOOK;
        while !p.exited() {
            if stoppable {
                check_stop(self.kit)?;
            }
            let mut nap = pause;
            if let Some(until) = until {
                let left = until.saturating_sub(self.kit.mono());
                if left.is_zero() {
                    return Ok(None);
                }
                nap = nap.min(left);
            }
            self.kit.sleep(nap);
            pause = (pause * 2).min(LOOK);
        }
        Ok(Some(p.code().unwrap_or(-1)))
    }

    /// `wait` for a step that may be past its last question: `writing` says at a stop
    /// whether it is, and then it gets `FINISH`.
    fn wait_or_finish(&self, p: &mut dyn Proc, writing: impl FnOnce() -> bool) -> Res<i32> {
        let code = match self.wait(p, None, true) {
            Err(Fail::Stopped) if writing() => self.wait(p, Some(FINISH), false)?,
            other => other?,
        };
        code.ok_or(Fail::Stopped)
    }

    // --- the mount ------------------------------------------------------------------------

    fn lock_folder(&self, rule: LockRule) -> Res<(PrivateDir, base::Held)> {
        vaultmount::vault_lock(self.env, &self.at.runtime, rule, self.kit)
    }

    fn mounted(&self) -> Res<Option<Mount>> {
        top_mount(self.places, &self.at.mountpoint)
    }

    /// One `fusermount3 -u`, never cut short; whether nothing is mounted any more.
    fn unmount_once(&self) -> Res<bool> {
        let program = self.tools.fusermount.as_deref().ok_or(MISSING)?;
        let argv = contract::unmount(program, &self.at.mountpoint);
        let mut p = self.begin(&argv, None, Ends::default())?;
        self.wait(&mut *p, Some(TOOL_TIMEOUT), false)?
            .ok_or(OS_ERROR)?;
        Ok(self.mounted()?.is_none())
    }

    /// Unmounts, with the retries, and seals; whether it is gone.
    fn take_down(&self, app: &PrivateDir) -> Res<bool> {
        for pause in UNMOUNT_RETRIES.into_iter().map(Some).chain([None]) {
            if self.unmount_once()? {
                Self::seal(app);
                return Ok(true);
            }
            if let Some(pause) = pause {
                self.kit.sleep(pause);
            }
        }
        Ok(false)
    }

    /// Makes the bare mountpoint 0500 (best effort). Every caller has just seen, under the
    /// lock, that nothing is mounted.
    fn seal(app: &PrivateDir) {
        if let Ok(Some(dir)) = app.child(VAULT_DIR, Access::Read) {
            let _ = dirops::chmod(dir.fd(), SEALED_MODE);
        }
    }

    /// Takes down whatever an unfinished or unverified mount left; best effort.
    fn drop_mount(&self, app: &PrivateDir) {
        match self.mounted() {
            Ok(None) => Self::seal(app),
            _ => drop(self.take_down(app)),
        }
    }

    /// Unmounts a mount whose daemon is gone.
    fn clean_dead(&self, app: &PrivateDir) -> Res<()> {
        let dead = Fail::Code("stale-mount");
        self.tools.fusermount.as_ref().ok_or(dead)?;
        if !self.unmount_once()? {
            return Err(dead);
        }
        Self::seal(app);
        Ok(())
    }

    /// The state now; a dead mount is cleaned up first, one that is not ours is refused.
    fn settle(&self, app: &PrivateDir) -> Res<State> {
        if let Some(top) = self.mounted()? {
            match mount_root(app, self.places) {
                Root::Dead => self.clean_dead(app)?,
                Root::Ours(_) if is_ours(&top, &self.at.cipher, self.env.owner) => {
                    return Ok(State::Unlocked);
                }
                _ => return refuse("not-verified"),
            }
        }
        self.cipher_state()
    }

    /// Whether somebody else mounted there: not gocryptfs, or not our folder. A mount of our
    /// folder that `is_ours` refuses still counts as this run's, so that it never stays.
    fn is_strangers(&self, m: &Mount) -> bool {
        !is_of(m, &self.at.cipher)
    }

    /// Mounts with the passphrase dialog. Stopped before gocryptfs said it is mounted, or
    /// not verified after: what came up is unmounted again.
    fn mount(&self, app: &PrivateDir) -> Res<()> {
        // Stopped between `-init` and here: no dialog, the new folder stays locked.
        check_stop(self.kit)?;
        let r = self.mount_attempt(app);
        let strangers = match r {
            Err(Fail::Stopped) => {
                matches!(self.mounted(), Ok(Some(top)) if self.is_strangers(&top))
            }
            // `mount_attempt` looked already.
            _ => r == refuse("busy"),
        };
        if r.is_err() && !strangers {
            self.drop_mount(app);
        }
        r
    }

    fn mount_attempt(&self, app: &PrivateDir) -> Res<()> {
        prepare_mountpoint(app)?;
        let argv = contract::mount(
            self.gocryptfs()?,
            self.dialog()?,
            &self.at.cipher,
            &self.at.mountpoint,
        );
        let mut p = self.start(&argv, None, Ends::default())?;
        let code = self.wait(&mut *p, None, true)?.unwrap_or(-1);
        let top = self.mounted()?;
        if code != 0 {
            // Mounted meanwhile, and not by this run: `mount` leaves it alone.
            let taken = |m| code == contract::EXIT_ALREADY_MOUNTED || self.is_strangers(&m);
            if top.is_some_and(taken) {
                return refuse("busy");
            }
            return refuse(contract::exit_error(Phase::Mount, code));
        }
        let top = top.ok_or(Fail::Code("mount-failed"))?;
        let ours = is_ours(&top, &self.at.cipher, self.env.owner)
            && matches!(mount_root(app, self.places), Root::Ours(_));
        if ours { Ok(()) } else { refuse("not-verified") }
    }

    // --- the cipher folder ----------------------------------------------------------------

    /// `<data>/hearthwire`, when it is there.
    fn data_app(&self) -> Res<Option<PrivateDir>> {
        self.env.open(&self.at.data, &[APP_DIR], false)
    }

    fn cipher(&self) -> Res<Option<PrivateDir>> {
        self.env.open(&self.at.data, &[APP_DIR, VAULT_DIR], false)
    }

    fn cipher_state(&self) -> Res<State> {
        let Some(dir) = self.cipher()? else {
            return Ok(State::Absent);
        };
        match os(dir.stat_at(CONF_FILE))? {
            Some(m) if m.is_symlink() => refuse("symlink"),
            Some(m) if m.is_file() => Ok(State::Locked),
            None if os(dir.entries())?.is_empty() => Ok(State::Absent),
            _ => Ok(State::Damaged),
        }
    }

    /// Whether `-init` writes already: it has its passphrase.
    fn init_writes(&self) -> bool {
        let entries = self.cipher().ok().flatten().map(|d| d.entries());
        entries.is_some_and(|e| e.is_ok_and(|e| !e.is_empty()))
    }

    /// After an `-init` of ours that failed or was cut off: the one file it can have left
    /// goes, then the folder when this run made it. The vault lock is in the runtime folder,
    /// so another session with the same home can be at work in here too. One `-init` writes
    /// `.tmp`, renames it to the config, then writes the diriv: with two files in there the
    /// folder is whole or another's, and a diriv alone was never ours.
    fn forget_init(&self, made: bool) {
        if let Ok(Some(dir)) = self.cipher() {
            let mut name = self.init_leftover(&dir);
            if name == Some(CONF_FILE) {
                // Our gocryptfs is gone: if it becomes whole now, it is another's.
                self.kit.sleep(BEING_MADE);
                name = self.init_leftover(&dir);
            }
            if let Some(name) = name {
                let _ = dir.unlink_at(name);
            }
        }
        self.forget_folder(made);
    }

    /// `.tmp` or the config, when that is all there is and a file of ours.
    fn init_leftover(&self, dir: &PrivateDir) -> Option<&'static str> {
        let entries = dir.entries().ok()?;
        let [one] = entries.as_slice() else {
            return None;
        };
        let name = [CONF_TEMP, CONF_FILE]
            .into_iter()
            .find(|n| one.name == *n)?;
        let m = dir.stat_at(name).ok()??;
        (m.is_file() && m.uid == self.env.owner.0).then_some(name)
    }

    /// Removes the cipher folder when this run made it and it is empty.
    fn forget_folder(&self, made: bool) {
        if made && let Ok(Some(app)) = self.data_app() {
            let _ = app.rmdir_at(VAULT_DIR);
        }
    }

    // --- operations -----------------------------------------------------------------------

    fn status(&self) -> Res<J> {
        let ok = ("ok", J::Bool(true));
        let missing = self.missing();
        if !missing.is_empty() {
            let state = ("state", J::str("unavailable"));
            return Ok(J::obj([ok, state, ("missing", J::strs(missing))]));
        }
        let (app, _held) = self.lock_folder(LOCK)?;
        let state = self.settle(&app)?;
        let mut reply = vec![ok, ("state", J::str(state.word()))];
        if matches!(state, State::Locked | State::Unlocked) {
            // No key slot can be used yet, whatever is set up: the passphrase opens it.
            reply.push(("wallet", J::str("unavailable")));
            if self.mode == Mode::App {
                reply.push(("keyring", J::str("secret-service")));
                reply.push(("keyringStorage", J::str("unknown")));
            }
        }
        Ok(J::obj(reply))
    }

    fn create(&self) -> Res<J> {
        self.need_all()?;
        base::refuse_former_data(self.env)?;
        let (app, _held) = self.lock_folder(PATIENT)?;
        match self.settle(&app)? {
            State::Absent => {}
            State::Damaged => return refuse("damaged"),
            State::Locked | State::Unlocked => return refuse("exists"),
        }
        if let Some(dir) = self.data_app()? {
            // As in `destroy`: without the file nothing would lead to the key in the wallet.
            if holds_slot(&dir)? {
                return refuse(NOT_YET);
            }
            dir.remove_tree(KEYS_DIR.as_ref())?;
        }
        self.init()?;
        self.mount(&app)?;
        done()
    }

    /// Makes and initialises the cipher folder; what an unfinished attempt wrote goes.
    fn init(&self) -> Res<()> {
        let parent = self.env.open(&self.at.data, &[APP_DIR], true)?;
        let parent = parent.ok_or(OS_ERROR)?;
        let made = os(parent.stat_at(VAULT_DIR))?.is_none();
        let p = match self.start_init(&parent) {
            Ok(p) => p,
            // Nothing ran, so nothing was written.
            Err(e) => {
                self.forget_folder(made);
                return Err(e);
            }
        };
        match self.finish_init(p) {
            Ok(0) => Ok(()),
            // Not empty after all: nothing in there is this run's.
            Ok(code @ contract::EXIT_NOT_EMPTY) => refuse(contract::exit_error(Phase::Init, code)),
            // No passphrase, so nothing was written: a file in there is not this run's.
            Ok(code @ contract::EXIT_CANCELLED) => {
                self.forget_folder(made);
                refuse(contract::exit_error(Phase::Init, code))
            }
            Ok(code) => {
                self.forget_init(made);
                refuse(contract::exit_error(Phase::Init, code))
            }
            Err(e) => {
                self.forget_init(made);
                Err(e)
            }
        }
    }

    fn start_init(&self, parent: &PrivateDir) -> Res<Box<dyn Proc>> {
        parent.child(VAULT_DIR, Access::Write)?.ok_or(OS_ERROR)?;
        let argv = contract::init(self.gocryptfs()?, self.dialog()?, &self.at.cipher);
        self.start(&argv, None, Ends::default())
    }

    /// Its exit code. It takes `p`, so the program has ended before anyone cleans up after it.
    fn finish_init(&self, mut p: Box<dyn Proc>) -> Res<i32> {
        self.wait_or_finish(&mut *p, || self.init_writes())
    }

    fn unlock(&self) -> Res<J> {
        self.need_all()?;
        base::refuse_former_data(self.env)?;
        let (app, _held) = self.lock_folder(PATIENT)?;
        match self.settle(&app)? {
            State::Unlocked => {}
            State::Locked => self.mount(&app)?,
            state => return refuse(state.word()),
        }
        done()
    }

    fn lock(&self) -> Res<J> {
        let (app, _held) = self.lock_folder(LOCK)?;
        let Some(top) = self.mounted()? else {
            Self::seal(&app);
            return done();
        };
        if matches!(mount_root(&app, self.places), Root::Dead) {
            self.clean_dead(&app)?;
            return done();
        }
        if !is_ours(&top, &self.at.cipher, self.env.owner) {
            return refuse("not-verified");
        }
        // Still in use (another widget's chat, open files): never forced.
        if self.take_down(&app)? {
            done()
        } else {
            refuse("busy")
        }
    }

    fn change_passphrase(&self) -> Res<J> {
        self.gocryptfs()?;
        self.dialog()?;
        let (app, _held) = self.lock_folder(PATIENT)?;
        match self.settle(&app)? {
            State::Locked => {}
            State::Unlocked => return refuse("not-locked"),
            state => return refuse(state.word()),
        }
        match self.passwd(&app)? {
            0 => done(),
            code => refuse(contract::exit_error(Phase::Passwd, code)),
        }
    }

    /// `gocryptfs -passwd`, its exit code. The relay's dialog gives gocryptfs the current
    /// passphrase; the second dialog writes the new one into gocryptfs's stdin.
    fn passwd(&self, app: &PrivateDir) -> Res<i32> {
        let own = self.kit.own_path().ok_or(MISSING)?;
        clear_marker(app)?;
        // Left by a power cut, it would make every later change fail.
        self.forget_new_config();
        let mut old = None;
        let mut r = self.passwd_steps(app, &own, &mut old);
        // Stopped, but gocryptfs had just put the new config in place: that is finished.
        if r == Err(Fail::Stopped)
            && let (Some(old), Some(now)) = (old, self.config())
            && !now.same(&old)
        {
            r = Ok(0);
        }
        let _ = clear_marker(app);
        if r != Ok(0) {
            self.forget_new_config();
        }
        r
    }

    /// `old`: the config right before the new passphrase was asked for, once it was.
    fn passwd_steps(&self, app: &PrivateDir, own: &Path, old: &mut Option<Meta>) -> Res<i32> {
        let marker = self.at.runtime.join(APP_DIR).join(PASSWD_MARKER);
        let box_ = self.dialog()?;
        let argv = contract::passwd(self.gocryptfs()?, own, &marker, box_, &self.at.cipher);
        // Both ends are only handed over. The dialog's end is closed here whatever happens,
        // so a cancelled dialog is an end of file for gocryptfs.
        let (reader, writer) = os(std::io::pipe())?;
        let ends = Ends {
            stdin: Some(reader.into()),
            stdout: None,
        };
        // Declared before `child`, so ended after it: a dialog that takes its time to close
        // gives gocryptfs none to finish.
        let mut second: Option<Box<dyn Proc>> = None;
        let mut child = self.start(&argv, Some(own), ends)?;
        let first = self.first_dialog(app, &*child)?;
        if first == Some(0) && self.wait(&mut *child, Some(PASSWD_GRACE), true)?.is_none() {
            let ends = Ends {
                stdin: None,
                stdout: Some(writer.into()),
            };
            let before = self.config();
            second = Some(self.start(&contract::new_dialog(box_), None, ends)?);
            *old = before;
        } else {
            drop(writer);
        }
        self.wait_or_finish(&mut *child, || {
            second
                .as_mut()
                .is_some_and(|d| d.exited() && d.code() == Some(0))
        })
    }

    /// The first dialog's exit status; `None` when gocryptfs ended before it was known.
    fn first_dialog(&self, app: &PrivateDir, child: &dyn Proc) -> Res<Option<u32>> {
        while !child.exited() {
            if let Some(status) = read_marker(app)? {
                return Ok(Some(status));
            }
            wait(self.kit, LOCK.poll)?;
        }
        Ok(None)
    }

    fn config(&self) -> Option<Meta> {
        self.cipher().ok()??.stat_at(CONF_FILE).ok()?
    }

    /// A new config gocryptfs did not get to rename; the old one is whole.
    fn forget_new_config(&self) {
        if let Ok(Some(dir)) = self.cipher()
            && let Ok(Some(conf)) = dir.stat_at(CONF_FILE)
            && let Ok(Some(new)) = dir.stat_at(CONF_TEMP)
            && conf.is_file()
            && new.is_file()
            && new.uid == self.env.owner.0
        {
            let _ = dir.unlink_at(CONF_TEMP);
        }
    }

    /// Deletes the cipher folder, the key folder and the bare mountpoint.
    fn destroy(&self) -> Res<J> {
        let (app, _held) = self.lock_folder(LOCK)?;
        if self.settle(&app)? == State::Unlocked {
            return refuse("not-locked");
        }
        if let Some(dir) = self.data_app()? {
            // A slot's key is in the wallet: deleting only the files would leave it there.
            if holds_slot(&dir)? {
                return refuse(NOT_YET);
            }
            for name in [VAULT_DIR, KEYS_DIR] {
                dir.remove_tree(name.as_ref())?;
            }
        }
        // Nothing is mounted (above): the bare folder. Sealed, it cannot be emptied.
        if let Ok(Some(bare)) = app.child(VAULT_DIR, Access::Read) {
            let _ = dirops::chmod(bare.fd(), hw_core::storage::DIR_MODE);
        }
        app.remove_tree(VAULT_DIR.as_ref())?;
        done()
    }
}

/// Whether anything has the name of a key slot. A key folder that is a link holds none: only
/// the link would go.
fn holds_slot(data_app: &PrivateDir) -> Res<bool> {
    match os(data_app.stat_at(KEYS_DIR))? {
        Some(m) if m.is_dir() => {}
        _ => return Ok(false),
    }
    let Some(keys) = data_app.child(KEYS_DIR, Access::Read)? else {
        return Ok(false);
    };
    for name in WALLET_SLOT.into_iter().chain(KEYRING_SLOT) {
        if os(keys.stat_at(name))?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

// --- the bare mountpoint -------------------------------------------------------------------

/// The empty 0700 mountpoint (a sealed one is opened again).
fn prepare_mountpoint(app: &PrivateDir) -> Res<()> {
    let dir = app.child(VAULT_DIR, Access::Write)?.ok_or(OS_ERROR)?;
    if os(dir.entries())?.is_empty() {
        return Ok(());
    }
    clear_leftovers(&dir).map_err(|_| Fail::Code("mount-failed"))
}

/// `web/applet-<n>-g<n>`: folders a chat made in memory after another widget locked the
/// folder under it. If that is all there is, it goes; anything else is refused untouched.
fn clear_leftovers(dir: &PrivateDir) -> Res<()> {
    const WEB: &str = "web";
    let names = |d: &PrivateDir| -> Res<Vec<OsString>> {
        Ok(os(d.entries())?.into_iter().map(|e| e.name).collect())
    };
    if names(dir)? != [WEB] {
        return Err(OS_ERROR);
    }
    let web = dir.child(WEB, Access::Read)?.ok_or(OS_ERROR)?;
    let profiles = names(&web)?;
    for name in &profiles {
        let name = name.to_str().filter(|n| is_profile(n)).ok_or(OS_ERROR)?;
        let ours = |m: &Meta| m.is_dir() && m.uid == dir.owner().0;
        os(web.stat_at(name))?.filter(ours).ok_or(OS_ERROR)?;
    }
    for name in &profiles {
        web.remove_tree(name)?;
    }
    os(dir.rmdir_at(WEB))?;
    if names(dir)?.is_empty() {
        Ok(())
    } else {
        Err(OS_ERROR)
    }
}

fn is_profile(name: &str) -> bool {
    let number = |n: &str| {
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && (n == "0" || !n.starts_with('0'))
    };
    name.strip_prefix("applet-")
        .and_then(|rest| rest.split_once("-g"))
        .is_some_and(|(applet, generation)| number(applet) && number(generation))
}

// --- the relay's marker --------------------------------------------------------------------

fn clear_marker(app: &PrivateDir) -> Res<()> {
    base::delete(app, PASSWD_MARKER)?;
    base::delete(app, MARKER_TEMP)
}

/// The first dialog's exit status, once the relay published it: a number, never a passphrase.
fn read_marker(app: &PrivateDir) -> Res<Option<u32>> {
    let Some((file, m)) = open_read(app, PASSWD_MARKER)? else {
        return Ok(None);
    };
    if !m.is_file() || m.uid != app.owner().0 {
        return Err(OS_ERROR);
    }
    let text = os(dirops::read_capped(&file, 3))?.unwrap_or_default();
    let text = String::from_utf8(text).map_err(|_| OS_ERROR)?;
    text.parse().map(Some).map_err(|_| OS_ERROR)
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
