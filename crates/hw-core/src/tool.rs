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

use std::ffi::OsString;
use std::fs::File;
use std::os::fd::OwnedFd;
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
}
