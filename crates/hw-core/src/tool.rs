//! A tool of the desktop, run and waited for (task 038; 1.x core/omarchysetup.py `_run`,
//! core/promptstore.py `_run_dialog` and core/termination.py).
//!
//! `program::run` is for a provider's own CLI: it kills whatever that leaves behind. A
//! desktop tool is different: `omarchy plugin enable` may start something that must stay,
//! and a text box writes its answer into a file. So here:
//!
//! - an argv list (no shell), the exact environment without `HEARTHWIRE_*`, stdin and stderr
//!   on /dev/null, spawned through `hw_sys::spawn::spawn_supervised` (its own session and
//!   process group, SIGTERM when the helper dies, no other fd, an empty signal mask);
//! - stdout is read up to `max_out` bytes, or goes to a file of ours (`out`);
//! - a tool that ended by itself is only reaped, its group is never signalled;
//! - an unfinished one (the timeout, too much output, a stop signal) gets SIGTERM for its
//!   group, `STOP_GRACE` to go, then SIGKILL, all while it is still unreaped, so the group
//!   number cannot be another's.
//!
//! `Step` (039) is the same for a program whose caller waits itself, `run_again` runs this
//! program a second time as a worker, and `run_here` is the extpass relay's one call.

use std::ffi::OsString;
use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};

pub use hw_sys::stop::{
    default_sigchld, hold as hold_stop_signals, no_core_dumps, not_dumpable, requested,
};

/// How long a stopped tool's group has after SIGTERM before SIGKILL (1.x `STOP_GRACE`).
pub const STOP_GRACE: Duration = Duration::from_millis(300);
/// How often the output, the exit and the stop flag are looked at.
const POLL: Duration = Duration::from_millis(10);

/// One call of a tool.
#[derive(Debug)]
pub struct Call<'a> {
    /// The program, by its absolute path.
    pub exe: &'a Path,
    pub args: &'a [&'a str],
    /// The child's whole environment; `HEARTHWIRE_*` is dropped here in any case.
    pub env: &'a [(OsString, OsString)],
    /// `None`: as long as it takes (a text box).
    pub timeout: Option<Duration>,
    /// The most of stdout taken; more ends the call.
    pub max_out: usize,
    /// stdout goes into this file instead.
    pub out: Option<File>,
    /// Asked while waiting: true ends the call at once.
    pub stop: Option<fn() -> bool>,
}

/// How a call ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Done {
    /// It ended by itself; `code` is `None` when a signal ended it.
    Exited {
        code: Option<i32>,
        out: Vec<u8>,
    },
    TimedOut,
    TooMuch,
    Stopped,
    NotStarted,
}

/// Exited, but not reaped (`WNOWAIT`): its number is still ours.
fn exited(pid: Pid) -> bool {
    let w = rustix::process::waitid(
        WaitId::Pid(pid),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
    );
    match w {
        Ok(s) => s.is_some(),
        Err(Errno::INTR) => false,
        Err(_) => true,
    }
}

/// Ends an unfinished call (module docs); always reaps it.
fn stop(child: &mut Child, pid: Pid) {
    if !exited(pid) {
        let _ = rustix::process::kill_process_group(pid, Signal::TERM);
        let until = Instant::now() + STOP_GRACE;
        while !exited(pid) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
        }
        // Running or a zombie: unreaped, so the group is still this one's.
        let _ = rustix::process::kill_process_group(pid, Signal::KILL);
    }
    let _ = child.wait();
}

/// Takes what the pipe holds now: `Some(true)` at its end, `None` when more than `max`.
fn take(pipe: &OwnedFd, out: &mut Vec<u8>, max: usize) -> Option<bool> {
    let mut buf = [0u8; 16 * 1024];
    loop {
        match rustix::io::read(pipe, &mut buf) {
            Ok(0) => return Some(true),
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                if out.len() > max {
                    return None;
                }
            }
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => return Some(false),
            Err(_) => return Some(true),
        }
    }
}

/// Runs one tool (module docs).
pub fn run(call: Call<'_>) -> Done {
    if !call.exe.is_absolute() {
        return Done::NotStarted;
    }
    let mut cmd = Command::new(call.exe);
    cmd.args(call.args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(match call.out {
            Some(f) => Stdio::from(f),
            None => Stdio::piped(),
        });
    crate::env::apply_child_env(&mut cmd, call.env.iter().cloned());
    let Ok(mut child) = hw_sys::spawn::spawn_supervised(cmd, None) else {
        return Done::NotStarted;
    };
    let pid = Pid::from_child(&child);
    let until = call.timeout.map(|t| Instant::now() + t);
    let mut pipe = child.stdout.take().map(OwnedFd::from);
    let mut out = Vec::new();
    let mut end = None;
    if let Some(p) = &pipe
        && rustix::io::ioctl_fionbio(p, true).is_err()
    {
        end = Some(Done::NotStarted);
    }
    while end.is_none() {
        if let Some(p) = &pipe {
            match take(p, &mut out, call.max_out) {
                None => {
                    end = Some(Done::TooMuch);
                    continue;
                }
                Some(true) => pipe = None,
                Some(false) => {}
            }
        }
        // Both the end of the output and the exit: a helper it left with the pipe open is
        // waited for up to the timeout, as 1.x does.
        if pipe.is_none() && exited(pid) {
            let code = child.wait().ok().and_then(|s| s.code());
            return Done::Exited { code, out };
        }
        if call.stop.is_some_and(|s| s()) {
            end = Some(Done::Stopped);
        } else if until.is_some_and(|t| Instant::now() >= t) {
            end = Some(Done::TimedOut);
        } else {
            std::thread::sleep(POLL);
        }
    }
    drop(pipe);
    stop(&mut child, pid);
    end.unwrap_or(Done::TimedOut)
}

/// How long `Step::end` waits for a killed group to be gone.
const GROUP_GONE: Duration = Duration::from_secs(1);

/// A started program (task 039; 1.x core/vault.py `_spawn` and termination.py). Dropping it
/// ends it, so no way out of the caller, a panic included, leaves it running.
#[derive(Debug)]
pub struct Step {
    child: Child,
    pid: Pid,
    /// Its exit code, once reaped.
    code: Option<Option<i32>>,
}

impl Step {
    /// Starts `argv` (an absolute program) with the rules of this module; `None` when it did
    /// not start. stdin and stdout are the pipe ends given, else /dev/null; this process
    /// keeps no copy of them.
    pub fn start(
        argv: &[OsString],
        env: &[(OsString, OsString)],
        stdin: Option<OwnedFd>,
        stdout: Option<OwnedFd>,
    ) -> Option<Self> {
        let (exe, args) = argv.split_first()?;
        if !Path::new(exe).is_absolute() {
            return None;
        }
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .stdin(stdin.map_or_else(Stdio::null, Stdio::from))
            .stdout(stdout.map_or_else(Stdio::null, Stdio::from))
            .stderr(Stdio::null());
        crate::env::apply_child_env(&mut cmd, env.iter().cloned());
        Self::supervised(cmd)
    }

    fn supervised(cmd: Command) -> Option<Self> {
        let child = hw_sys::spawn::spawn_supervised(cmd, None).ok()?;
        let pid = Pid::from_child(&child);
        Some(Self {
            child,
            pid,
            code: None,
        })
    }

    /// Whether it ended (it is not reaped by this).
    pub fn exited(&self) -> bool {
        self.code.is_some() || exited(self.pid)
    }

    /// Waits for its end; `None` when a signal ended it. What it left behind (the daemon of
    /// a mounted folder) is not touched.
    pub fn code(&mut self) -> Option<i32> {
        if let Some(code) = self.code {
            return code;
        }
        let code = self.child.wait().ok().and_then(|s| s.code());
        self.code = Some(code);
        code
    }

    /// Ends it when it still runs, with its whole group (module docs), and waits until
    /// nothing of the group is left (at most a second), so what it was doing is over. One
    /// that ended by itself is only reaped.
    pub fn end(&mut self) {
        if self.code.is_some() {
            return;
        }
        let unfinished = !self.exited();
        stop(&mut self.child, self.pid);
        self.code = Some(None);
        let until = Instant::now() + GROUP_GONE;
        // Only looked at, never signalled: the number is no longer surely ours.
        while unfinished
            && rustix::process::test_kill_process_group(self.pid).is_ok()
            && Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        self.end();
    }
}

/// How this program, run a second time, ended.
#[derive(Debug)]
pub struct Again {
    /// `None`: a signal ended it.
    pub code: Option<i32>,
    pub out: Vec<u8>,
    /// A stop signal came and was passed on.
    pub stopped: bool,
}

/// The program file that runs, whatever happened to its name since: replaced or deleted by
/// an upgrade, this still starts the same version.
const RUNNING: &str = "/proc/self/exe";

/// Runs this program again with `args` and this process's whole environment, and waits for
/// it. Call `hold_stop_signals` first: a stop signal is passed on (all three, so that one
/// the other process ignores does not hide it) and the wait goes on. When this process is
/// killed, the other one gets SIGTERM and another parent (`parent_is`). `None`: not started.
pub fn run_again(args: &[OsString]) -> Option<Again> {
    use std::io::Read;
    let (mut reader, writer) = std::io::pipe().ok()?;
    let mut cmd = Command::new(RUNNING);
    cmd.arg0("hearthwire")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(writer));
    let mut step = Step::supervised(cmd)?;
    let mut stopped = false;
    let mut pause = Duration::from_millis(1);
    while !step.exited() {
        if !stopped && requested() {
            stopped = true;
            for s in [Signal::TERM, Signal::HUP, Signal::INT] {
                let _ = rustix::process::kill_process(step.pid, s);
            }
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    }
    let code = step.code();
    // One short reply: it is all in the pipe. No child of the worker holds the other end.
    let mut out = Vec::new();
    let _ = reader.by_ref().take(64 * 1024).read_to_end(&mut out);
    Some(Again { code, out, stopped })
}

/// Whether `pid` is this process's parent.
pub fn parent_is(pid: i32) -> bool {
    rustix::process::getppid().map(Pid::as_raw_pid) == Some(pid)
}

/// Whether this process was started by `run_again` in the process `parent`: its parent, a
/// death signal and a session of its own.
pub fn is_worker_of(parent: i32) -> bool {
    parent_is(parent)
        && rustix::process::parent_process_death_signal() == Ok(Some(Signal::TERM))
        && std::fs::read_to_string("/proc/self/stat").is_ok_and(|s| leads_its_session(&s))
}

/// Whether a process leads its session, by its /proc stat line. rustix's `getsid` must not be
/// asked: with the leader outside this PID namespace (a container) the answer is 0. Both
/// numbers are from the line, as /proc may be another namespace's.
fn leads_its_session(stat: &str) -> bool {
    let pid = stat.split(' ').next();
    // After the name, which may hold anything: state, parent, group, session.
    let session = stat
        .rsplit_once(") ")
        .and_then(|(_, rest)| rest.split(' ').nth(3));
    session.is_some() && session == pid
}

/// The path of the program that runs, while that name still is this same file; `None` when
/// it was replaced or deleted. For a program that has to start us by name.
pub fn own_path() -> Option<std::path::PathBuf> {
    let path = std::fs::read_link(RUNNING).ok()?;
    let running = crate::dirops::stat(Path::new(RUNNING)).ok()?;
    let named = crate::dirops::lstat(&path).ok()??;
    named.same(&running).then_some(path)
}

/// Runs `argv` in this process's own group and session with this process's stdout, and waits:
/// the exit code, `None` when a signal ended it. Only for the extpass relay, whose group is
/// gocryptfs's, so that ending that group ends this program too.
pub fn run_here(argv: &[OsString]) -> std::io::Result<Option<i32>> {
    let (exe, args) = argv.split_first().ok_or(std::io::ErrorKind::InvalidInput)?;
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    crate::env::apply_child_env(&mut cmd, std::env::vars_os());
    Ok(cmd.status()?.code())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn script(tag: &str, body: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("hw-tool-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir(&d).unwrap();
        let p = d.join("tool");
        std::fs::write(&p, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        (d, p)
    }

    fn env() -> Vec<(OsString, OsString)> {
        [
            ("PATH", "/usr/bin:/bin"),
            ("HEARTHWIRE_FRONTEND", "app"),
            ("KEEP", "1"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .to_vec()
    }

    /// Another test's fork can hold the script's write handle for a moment (ETXTBSY).
    fn go(call: impl Fn() -> Done) -> Done {
        for _ in 0..50 {
            match call() {
                Done::NotStarted => std::thread::sleep(Duration::from_millis(20)),
                d => return d,
            }
        }
        Done::NotStarted
    }

    /// Whether `pid` still runs (a zombie waiting for init's reap does not).
    fn runs(pid: i32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
    }

    fn plain<'a>(exe: &'a Path, env: &'a [(OsString, OsString)], ms: u64) -> Call<'a> {
        Call {
            exe,
            args: &["a b", "$(x)"],
            env,
            timeout: Some(Duration::from_millis(ms)),
            max_out: 1024,
            out: None,
            stop: None,
        }
    }

    #[test]
    fn the_output_the_code_and_the_environment() {
        let (d, exe) = script(
            "ok",
            "printf '%s|' \"$@\" \"$HEARTHWIRE_FRONTEND\" \"$KEEP\"; read x && echo open; exit 3\n",
        );
        let e = env();
        assert_eq!(
            go(|| run(plain(&exe, &e, 5000))),
            Done::Exited {
                code: Some(3),
                out: b"a b|$(x)||1|".to_vec()
            }
        );
        assert_eq!(run(plain(&d.join("none"), &e, 100)), Done::NotStarted);
        // Not even a name that is on PATH.
        assert_eq!(run(plain(Path::new("true"), &e, 5000)), Done::NotStarted);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_slow_tool_and_a_loud_one_are_ended_with_their_group() {
        // The child ignores SIGTERM: only the group's SIGKILL ends it.
        let (d, exe) = script(
            "slow",
            "(trap '' TERM; exec sleep 30) & echo $! > \"$0.pid\"; wait\n",
        );
        let e = env();
        let t0 = Instant::now();
        assert_eq!(go(|| run(plain(&exe, &e, 400))), Done::TimedOut);
        assert!(t0.elapsed() < Duration::from_secs(10), "the timeout");
        let pid: i32 = std::fs::read_to_string(d.join("tool.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let t0 = Instant::now();
        while runs(pid) && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(t0.elapsed() < Duration::from_secs(3), "a child outlived it");
        std::fs::remove_dir_all(&d).unwrap();
        let (d, exe) = script("loud", "while :; do echo 0123456789; done\n");
        assert_eq!(go(|| run(plain(&exe, &e, 5000))), Done::TooMuch);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_stop_ends_the_wait_at_once() {
        let (d, exe) = script("stop", "trap '' TERM; sleep 30\n");
        let e = env();
        let t0 = Instant::now();
        let done = go(|| {
            let mut c = plain(&exe, &e, 20_000);
            c.timeout = None;
            c.stop = Some(|| true);
            run(c)
        });
        assert_eq!(done, Done::Stopped);
        assert!(t0.elapsed() < Duration::from_secs(5));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn stdout_can_be_a_file_and_what_it_started_stays() {
        let (d, exe) = script(
            "file",
            "sleep 30 > /dev/null 2>&1 & echo $! > \"$0.pid\"; printf hello\n",
        );
        let e = env();
        let done = go(|| {
            let mut c = plain(&exe, &e, 5000);
            c.out = Some(File::create(d.join("out")).unwrap());
            run(c)
        });
        assert_eq!(
            done,
            Done::Exited {
                code: Some(0),
                out: vec![]
            }
        );
        assert_eq!(std::fs::read(d.join("out")).unwrap(), b"hello");
        let pid: i32 = std::fs::read_to_string(d.join("tool.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(runs(pid), "a finished tool's group was signalled");
        let _ = rustix::process::kill_process(Pid::from_raw(pid).unwrap(), Signal::KILL);
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn step(exe: &Path, env: &[(OsString, OsString)]) -> Step {
        for _ in 0..50 {
            if let Some(s) = Step::start(&[exe.into(), "a b".into()], env, None, None) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(20)); // ETXTBSY, as in `go`.
        }
        panic!("not started");
    }

    fn pid_in(d: &Path) -> i32 {
        let t0 = Instant::now();
        loop {
            let text = std::fs::read_to_string(d.join("tool.pid")).unwrap_or_default();
            if let Ok(pid) = text.trim().parse() {
                return pid;
            }
            assert!(t0.elapsed() < Duration::from_secs(10), "no pid");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 039: what a program that ended by itself left in its group stays: the open folder.
    #[test]
    fn a_finished_steps_group_is_never_signalled() {
        let (d, exe) = script("step", "sleep 30 & echo $! > \"$0.pid\"; exit 7\n");
        let e = env();
        for look in [true, false] {
            let mut s = step(&exe, &e);
            let left = pid_in(&d);
            let t0 = Instant::now();
            while !s.exited() {
                assert!(t0.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(2));
            }
            if look {
                assert_eq!((s.code(), s.code()), (Some(7), Some(7)));
            }
            s.end();
            drop(s);
            std::thread::sleep(Duration::from_millis(100));
            assert!(runs(left), "a finished program's group was signalled");
            let _ = rustix::process::kill_process(Pid::from_raw(left).unwrap(), Signal::KILL);
            std::fs::remove_file(d.join("tool.pid")).unwrap();
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// 039: dropping an unfinished program ends its group, also one that ignores SIGTERM, and
    /// comes back only when nothing of it is left to finish what it was doing.
    #[test]
    fn a_dropped_step_is_over() {
        let (d, exe) = script(
            "drop",
            "trap '' TERM; (exec sleep 30) & echo $! > \"$0.pid\"; wait; sleep 30\n",
        );
        let e = env();
        let s = step(&exe, &e);
        let (parent, child) = (s.pid.as_raw_pid(), pid_in(&d));
        let t0 = Instant::now();
        drop(s);
        assert!(!runs(parent) && !runs(child));
        assert!(t0.elapsed() >= STOP_GRACE && t0.elapsed() < Duration::from_secs(5));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// 039: /dev/null where no end is given, none of our variables, no relative program.
    #[test]
    fn a_steps_streams_and_environment() {
        let (d, exe) = script(
            "streams",
            // Read before anything is written: dash redirects in the shell itself, so `$$`'s
            // own stdout would be the file meanwhile.
            "fds=$(readlink /proc/$$/fd/0 /proc/$$/fd/1 /proc/$$/fd/2)\n\
             printf '%s\\n' \"$fds\" \"$1|$HEARTHWIRE_FRONTEND|$KEEP\" > \"$0.out\"\n",
        );
        assert_eq!(step(&exe, &env()).code(), Some(0));
        let out = std::fs::read_to_string(d.join("tool.out")).unwrap();
        assert_eq!(out, "/dev/null\n/dev/null\n/dev/null\na b||1\n");
        assert!(Step::start(&["true".into()], &env(), None, None).is_none());
        assert!(Step::start(&[], &env(), None, None).is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// 039: whatever this process's own number is, and whatever the program is called.
    #[test]
    fn a_session_leader_by_its_stat_line() {
        for (stat, leads) in [
            ("70 (hearthwire) S 60 70 70 0 -1", true),
            // A group leader in another session, and one whose leader is not to be seen.
            ("70 (hearthwire) S 60 70 60 0 -1", false),
            ("70 (hearthwire) S 60 70 0 0 -1", false),
            ("70 (a) S 1 2 70 (b) S 60 70 60 0 -1", false),
            ("70 (a) S 1 2 3 (b) S 60 70 70 0 -1", true),
            ("70 (hearthwire) S 60 70", false),
            ("70", false),
            ("", false),
        ] {
            assert_eq!(leads_its_session(stat), leads, "{stat}");
        }
    }

    /// 039: no process is a worker just because it says so.
    #[test]
    fn a_worker_needs_more_than_the_right_parent() {
        let parent = i32::try_from(std::os::unix::process::parent_id()).unwrap();
        assert!(parent_is(parent) && !parent_is(parent + 1) && !parent_is(0));
        assert!(!is_worker_of(parent));
        assert_eq!(own_path(), std::env::current_exe().ok());
    }
}
