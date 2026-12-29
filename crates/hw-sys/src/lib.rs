//! hw-sys: the ONLY Hearthwire crate allowed `unsafe` (decision 2, task 033).
//! - `spawn`: supervised child spawn (PDEATHSIG + parent re-check + setsid + fd 3 + no other
//!   inherited fd) via `pre_exec`,
//!   and `adopt_orphans` (PR_SET_CHILD_SUBREAPER, no unsafe; 037c review M1).
//! - `stop` (038): the stop signals held back and looked at between two steps, SIGCHLD at
//!   its default, no core dumps, not dumpable.
//!
//! No FFI: the libfido2 fallback was removed (user decision, round 3). FIDO2 uses the
//! `fido2-assert` CLI only, so nothing here links libfido2 at build or link time.
#![deny(
    unsafe_op_in_unsafe_fn,
    clippy::undocumented_unsafe_blocks,
    clippy::missing_safety_doc
)]

pub mod stop {
    //! Stop signals as a flag (038; 1.x core/termination.py): a desktop command that waits
    //! for a dialog or checks a change of the user's files must undo its step when it is
    //! stopped, not die in the middle.
    //!
    //! 1.x installed handlers that set a flag. Here no handler exists: `hold` blocks SIGTERM,
    //! SIGHUP and SIGINT in the calling thread (each thread started later inherits that), so
    //! a stop signal stays pending, and `requested` asks the kernel whether one is. Nothing
    //! runs in signal context. A signal that is ignored when `hold` runs (`nohup`) is not
    //! blocked, so the kernel goes on dropping it. The signals are never unblocked: the run
    //! prints its reply and ends. A child started by `spawn_supervised` has an empty mask.
    use super::spawn::SigSet;
    use std::io;

    const SIG_BLOCK: i32 = 0;
    const SIG_DFL: usize = 0;
    const SIG_ERR: usize = usize::MAX;
    const SIGHUP: u32 = 1;
    const SIGINT: u32 = 2;
    const SIGTERM: u32 = 15;
    const SIGCHLD: i32 = 17;

    unsafe extern "C" {
        /// Blocks or unblocks signals of the calling thread (POSIX); a thin glibc wrapper.
        fn pthread_sigmask(how: i32, set: *const SigSet, old: *mut SigSet) -> i32;
        /// The blocked signals that are pending for this thread or process (POSIX).
        fn sigpending(set: *mut SigSet) -> i32;
        /// Sets a signal's disposition (ISO C); used for `SIG_DFL` only, never a handler.
        fn signal(signum: i32, handler: usize) -> usize;
    }

    const fn bit(signal: u32) -> u64 {
        1 << (signal - 1)
    }

    /// The stop signals: SIGTERM, SIGHUP and SIGINT.
    const STOP: u64 = bit(SIGTERM) | bit(SIGHUP) | bit(SIGINT);

    /// The signals this process ignores (`SigIgn` of /proc/self/status); none if unreadable.
    fn ignored() -> u64 {
        let Ok(text) = std::fs::read_to_string("/proc/self/status") else {
            return 0;
        };
        text.lines()
            .find_map(|l| l.strip_prefix("SigIgn:"))
            .and_then(|v| u64::from_str_radix(v.trim(), 16).ok())
            .unwrap_or(0)
    }

    /// Holds the stop signals back from now on (module docs). Call it before any thread is
    /// started.
    pub fn hold() -> io::Result<()> {
        let mut set = SigSet([0; 16]);
        set.0[0] = STOP & !ignored();
        // SAFETY: a valid pointer to an initialized sigset_t; a NULL `old` is allowed.
        match unsafe { pthread_sigmask(SIG_BLOCK, &set, std::ptr::null_mut()) } {
            0 => Ok(()),
            e => Err(io::Error::from_raw_os_error(e)),
        }
    }

    /// Whether a held stop signal has come. False without `hold`.
    pub fn requested() -> bool {
        let mut set = SigSet([0; 16]);
        // SAFETY: a valid pointer to a sigset_t-sized buffer the call fills in.
        unsafe { sigpending(&mut set) == 0 && set.0[0] & STOP != 0 }
    }

    /// SIGCHLD back to its default: inherited as ignored, the kernel would reap exited
    /// children itself, and their exit codes would be lost (1.x task 011d).
    pub fn default_sigchld() -> bool {
        // SAFETY: SIG_DFL is a valid disposition for SIGCHLD; no handler is installed.
        unsafe { signal(SIGCHLD, SIG_DFL) != SIG_ERR }
    }

    /// RLIMIT_CORE 0/0 for this process and its children (1.x task 017): a core file would
    /// hold what the helper had in memory. No unsafe (rustix).
    pub fn no_core_dumps() -> io::Result<()> {
        use rustix::process::{Resource, Rlimit, setrlimit};
        Ok(setrlimit(
            Resource::Core,
            Rlimit {
                current: Some(0),
                maximum: Some(0),
            },
        )?)
    }

    /// `PR_SET_DUMPABLE` 0 (1.x core/worker.py): no other program of the user can attach to
    /// this process or read its memory, environment or open files under /proc, and the
    /// kernel writes no core of it, also not to a program (`core_pattern` with a pipe
    /// ignores `RLIMIT_CORE`). This process still reads its own /proc/self. A program it
    /// starts is dumpable again (exec). No unsafe (rustix).
    pub fn not_dumpable() -> io::Result<()> {
        use rustix::process::{DumpableBehavior, set_dumpable_behavior};
        Ok(set_dumpable_behavior(DumpableBehavior::NotDumpable)?)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use rustix::process::{Pid, Signal, kill_process};
        use std::io::{BufRead, BufReader, Read, Write};
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        const ROLE: &str = "HW_SYS_TEST_STOP";

        /// Child role, in two steps. The test harness has a main thread of its own that
        /// `hold` (this thread's mask) cannot reach, so "held" holds and then runs the test
        /// binary again in its place: exec keeps the mask, and every thread of the second
        /// one starts with it, as every thread of the helper does. "wait" (or "unheld")
        /// tells the parent it is ready, waits for a stop signal and reports.
        #[test]
        fn stop_role() {
            let Some(role) = std::env::var_os(ROLE) else {
                return;
            };
            assert!(!requested());
            // What `hold`, `requested` and a spawn do must also work when not dumpable, the
            // order of the helper (exec makes the process dumpable again).
            not_dumpable().unwrap();
            if role == "held" {
                hold().unwrap();
                let e = Command::new(std::env::current_exe().unwrap())
                    .args(std::env::args_os().skip(1))
                    .env(ROLE, "wait")
                    .exec();
                panic!("exec: {e}");
            }
            assert!(no_core_dumps().is_ok() && default_sigchld());
            let core = rustix::process::getrlimit(rustix::process::Resource::Core);
            println!("CORE={:?}/{:?}", core.current, core.maximum);
            println!("DUMPABLE={:?}", rustix::process::dumpable_behavior());
            println!("READY");
            std::io::stdout().flush().unwrap();
            for _ in 0..100 {
                if requested() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            println!("REQUESTED={}", requested());
            // A supervised child's mask is empty again.
            let mut c = Command::new("grep");
            c.args(["SigBlk", "/proc/self/status"])
                .stdout(Stdio::piped());
            let out = crate::spawn::spawn_supervised(c, None)
                .unwrap()
                .wait_with_output()
                .unwrap();
            print!("CHILD {}", String::from_utf8_lossy(&out.stdout));
            std::io::stdout().flush().unwrap();
        }

        /// (output, whether it ended by itself) of the role, sent `signal` once it said it is
        /// ready. `prefix` runs in the shell that becomes the role (`exec`: the same pid).
        fn role(role: &str, signal: Signal, prefix: &str) -> (String, bool) {
            let mut child = Command::new("sh")
                .arg("-c")
                .arg(format!(
                    "{prefix} exec \"$0\" --exact stop::tests::stop_role --nocapture --test-threads=1"
                ))
                .arg(std::env::current_exe().unwrap())
                .env(ROLE, role)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let mut out = BufReader::new(child.stdout.take().unwrap());
            let mut s = String::new();
            while !s.contains("READY") {
                assert_ne!(out.read_line(&mut s).unwrap(), 0, "no READY: {s}");
            }
            kill_process(Pid::from_child(&child), signal).unwrap();
            out.read_to_string(&mut s).unwrap();
            (s, child.wait().unwrap().success())
        }

        #[test]
        fn a_held_stop_signal_is_a_flag_not_a_death() {
            for signal in [Signal::TERM, Signal::HUP, Signal::INT] {
                let (s, ended) = role("held", signal, "");
                assert!(ended && s.contains("REQUESTED=true"), "{signal:?}: {s}");
                assert!(s.contains("CORE=Some(0)/Some(0)"), "{s}");
                assert!(s.contains("DUMPABLE=Ok(NotDumpable)"), "{s}");
                assert!(s.contains("CHILD SigBlk:\t0000000000000000"), "{s}");
            }
            // Without `hold` the signal still ends the process (the test has teeth).
            let (s, ended) = role("unheld", Signal::TERM, "");
            assert!(!ended && !s.contains("REQUESTED"), "{s}");
        }

        /// A signal ignored at the start stays ignored (`nohup`).
        #[test]
        fn an_ignored_signal_is_not_a_stop() {
            let (s, ended) = role("held", Signal::HUP, "trap '' HUP;");
            assert!(ended && s.contains("REQUESTED=false"), "{s}");
        }
    }
}

pub mod spawn {
    //! Rules (audit L3, M1):
    //! 1. PR_SET_PDEATHSIG = SIGTERM in the child, read back; anything else fails the spawn.
    //! 2. getppid() must still be the spawning process, else the parent died before step 1
    //!    took effect and the spawn fails (no orphan; setpriv has no such check).
    //! 3. setsid(): new session, so the child has no controlling tty (fido2-assert would
    //!    otherwise read the PIN from /dev/tty and hang the GUI).
    //! 4. Optional `input` pipe end becomes fd 3 (inheritable) for `-i /dev/fd/3`.
    //! 5. No other fd reaches the program (037 audit L1): every fd from 3 (from 4 with an
    //!    `input`) is made close-on-exec, so exec closes it; 0-2 are std's stdio. One
    //!    `close_range(first, ~0, CLOSE_RANGE_CLOEXEC)` (Linux 5.11+, glibc 2.34+); if the
    //!    kernel refuses it, a loop over every fd below the soft `RLIMIT_NOFILE` (at most
    //!    `FALLBACK_MAX_FD`) does the same with `fcntl`. Close-on-exec, not a close: std's
    //!    own pipe that reports an exec error to the parent (close-on-exec already) must
    //!    stay open until the exec, else a failed exec would look like a started child.
    //!
    //! PDEATHSIG fires when the parent THREAD ends: call this from a thread that lives as
    //! long as the process. It is cleared for the child's own forks: a gocryptfs that is to
    //! end with us must run with `-fg`; the chat folder's runs without it, so its daemon
    //! outlives the helper (039). Do not combine with `Command::process_group` (setsid would get EPERM).
    //! The pre_exec hook uses raw syscalls only (rustix linux_raw): no allocation, no locks.
    use rustix::process::{self, Pid, Signal};
    use std::io;
    use std::mem::ManuallyDrop;
    use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    pub const INPUT_FD: RawFd = 3;

    /// glibc `sigset_t` (1024 bits). rustix exposes sigprocmask only behind its `runtime`
    /// feature (not approved), and rustix 1.1 has no close_range, so these two libc calls
    /// are declared by hand.
    #[repr(C)]
    pub(crate) struct SigSet(pub(crate) [u64; 16]);
    unsafe extern "C" {
        /// POSIX async-signal-safe; a thin syscall wrapper in glibc.
        fn sigprocmask(how: i32, set: *const SigSet, old: *mut SigSet) -> i32;
        /// Linux close_range(2) (glibc 2.34+); a thin syscall wrapper, async-signal-safe.
        fn close_range(first: u32, last: u32, flags: i32) -> i32;
    }
    /// `CLOSE_RANGE_CLOEXEC` (linux/close_range.h): set close-on-exec, do not close.
    const CLOSE_RANGE_CLOEXEC: i32 = 1 << 2;
    /// The highest fd number the fallback loop looks at (rule 5).
    const FALLBACK_MAX_FD: u64 = 1 << 20;
    const SIG_SETMASK: i32 = 2;
    const EIO: i32 = 5;
    const ESRCH: i32 = 3;

    /// 037c review M1: `PR_SET_CHILD_SUBREAPER` on this process. An orphan of a process
    /// it started (a child that outlived its parent, a daemon's detached helper that left
    /// the session with `setsid`) becomes this process's child instead of init's, so it
    /// can still be found, killed and reaped (`hw_core::program`). Not inherited by
    /// children. No unsafe here (rustix's prctl wrapper); it sits in hw-sys with the
    /// other process-control calls.
    pub fn adopt_orphans() -> io::Result<()> {
        Ok(process::set_child_subreaper(Some(process::getpid()))?)
    }

    /// Whether this process adopts orphans (`adopt_orphans`).
    pub fn adopts_orphans() -> bool {
        matches!(process::child_subreaper(), Ok(Some(_)))
    }

    /// Spawn `cmd` supervised (rules above). `input`, if any, is the child's fd 3.
    pub fn spawn_supervised(cmd: Command, input: Option<OwnedFd>) -> io::Result<Child> {
        spawn_with_parent(cmd, input, process::getpid())
    }

    pub(crate) fn spawn_with_parent(
        cmd: Command,
        input: Option<OwnedFd>,
        expected: Pid,
    ) -> io::Result<Child> {
        spawn_with(cmd, input, expected, true)
    }

    /// `spawn_with_parent`; `range`: try close_range first (false: the fallback loop only,
    /// for its test).
    fn spawn_with(
        mut cmd: Command,
        input: Option<OwnedFd>,
        expected: Pid,
        range: bool,
    ) -> io::Result<Child> {
        // Keep fd 3 occupied in the parent during spawn, so std's own spawn pipes can never be
        // fd 3 (the child's dup2 onto 3 would clobber them). F_DUPFD_CLOEXEC takes the lowest
        // free fd >= 3: either 3 itself, or a higher one because 3 is already in use.
        let input = match input {
            Some(fd) => Some(rustix::io::fcntl_dupfd_cloexec(&fd, INPUT_FD)?),
            None => None,
        };
        let src = input.as_ref().map(|f| f.as_raw_fd());
        // SAFETY: the hook runs in the forked child before exec. `child_setup` only makes
        // async-signal-safe raw syscalls (prctl, getppid, setsid, sigprocmask, fcntl, dup2,
        // close_range, getrlimit) on captured plain values (a Pid, an Option<RawFd>, a
        // bool); it neither allocates nor takes locks.
        unsafe { cmd.pre_exec(move || child_setup(expected, src, range)) };
        let child = cmd.spawn();
        drop(input); // the parent's copy closes once the child has its own fd 3
        child
    }

    fn child_setup(expected: Pid, src: Option<RawFd>, range: bool) -> io::Result<()> {
        process::set_parent_process_death_signal(Some(Signal::TERM))?;
        if process::parent_process_death_signal()? != Some(Signal::TERM) {
            return Err(io::Error::from_raw_os_error(EIO));
        }
        if process::getppid() != Some(expected) {
            return Err(io::Error::from_raw_os_error(ESRCH));
        }
        process::setsid()?;
        // Round-2 finding: std's spawn does NOT reset the signal mask (a test pins this), so
        // a signal blocked in the spawning thread would stay blocked in gocryptfs/fido2-assert
        // (e.g. a blocked SIGTERM makes PDEATHSIG useless after exec). Clear it here.
        let empty = SigSet([0; 16]);
        // SAFETY: valid pointer to a zeroed sigset_t; old = NULL is allowed.
        if unsafe { sigprocmask(SIG_SETMASK, &empty, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::from_raw_os_error(EIO));
        }
        if let Some(fd) = src {
            // SAFETY: `fd` is the parent's open OwnedFd, inherited by the fork at the same
            // number and still open here (CLOEXEC only closes it at exec).
            let b = unsafe { BorrowedFd::borrow_raw(fd) };
            if fd == INPUT_FD {
                // dup2(3, 3) is a no-op that keeps CLOEXEC: clear the flag instead.
                rustix::io::fcntl_setfd(b, rustix::io::FdFlags::empty())?;
            } else {
                // SAFETY: wraps the number 3 only as dup2's target; ManuallyDrop means this
                // wrapper never closes it. dup2 itself closes whatever fd 3 was (a CLOEXEC fd).
                let mut t = ManuallyDrop::new(unsafe { OwnedFd::from_raw_fd(INPUT_FD) });
                rustix::io::dup2(b, &mut t)?; // dup2 gives a new fd without CLOEXEC
            }
        }
        // Rule 5, last: fd 3 (the input) is in place, the rest goes at exec.
        let first = INPUT_FD + RawFd::from(src.is_some());
        cloexec_from(first, range)
    }

    /// Rule 5: every fd from `first` on is made close-on-exec (in the forked child only).
    fn cloexec_from(first: RawFd, range: bool) -> io::Result<()> {
        let first = first.unsigned_abs();
        // SAFETY: close_range(2) takes plain integers and only sets the close-on-exec flag
        // of this (forked, single-threaded) process's own fds; nothing is closed.
        if range && unsafe { close_range(first, u32::MAX, CLOSE_RANGE_CLOEXEC) } == 0 {
            return Ok(());
        }
        let end = process::getrlimit(process::Resource::Nofile)
            .current
            .map_or(FALLBACK_MAX_FD, |n| n.min(FALLBACK_MAX_FD));
        let end = u32::try_from(end).unwrap_or(u32::MAX);
        for fd in first..end {
            let Ok(fd) = RawFd::try_from(fd) else {
                break;
            };
            // SAFETY: the BorrowedFd lives for two fcntl calls only. This forked child
            // runs no other thread, so nothing opens or closes an fd meanwhile; a number
            // that is not open fails F_GETFD with EBADF and is skipped.
            let b = unsafe { BorrowedFd::borrow_raw(fd) };
            match rustix::io::fcntl_getfd(b) {
                Ok(flags) if !flags.contains(rustix::io::FdFlags::CLOEXEC) => {
                    rustix::io::fcntl_setfd(b, flags | rustix::io::FdFlags::CLOEXEC)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use rustix::process::{WaitId, WaitIdOptions};
        use std::io::{Read, Write};
        use std::process::Stdio;
        use std::time::{Duration, Instant};

        const MIDDLE_ENV: &str = "HW_SYS_TEST_MIDDLE";

        /// Child role (only with MIDDLE_ENV set): spawn `sleep 30` supervised, report its pid, exit.
        #[test]
        fn middle_role() {
            if std::env::var_os(MIDDLE_ENV).is_none() {
                return;
            }
            let mut cmd = Command::new("sleep");
            cmd.arg("30");
            let c = spawn_supervised(cmd, None).unwrap();
            println!("CHILD={}", c.id());
            std::io::stdout().flush().unwrap();
            std::process::exit(0);
        }

        /// Rule 1: when the spawning process dies, the supervised child gets SIGTERM.
        #[test]
        fn child_dies_with_parent() {
            // Orphans re-parent to this test process, so we can reap and inspect them.
            process::set_child_subreaper(Some(process::getpid())).unwrap();
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "spawn::tests::middle_role",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(MIDDLE_ENV, "1")
                .stderr(Stdio::null())
                .output()
                .unwrap();
            let s = String::from_utf8_lossy(&out.stdout);
            let pid: i32 = s
                .lines()
                .find_map(|l| l.split_once("CHILD=").map(|x| x.1))
                .unwrap_or_else(|| {
                    panic!(
                        "middle output: {s} {}",
                        String::from_utf8_lossy(&out.stderr)
                    )
                })
                .trim()
                .parse()
                .unwrap();
            let pid = Pid::from_raw(pid).unwrap();
            let t0 = Instant::now();
            loop {
                let st = rustix::process::waitid(
                    WaitId::Pid(pid),
                    WaitIdOptions::EXITED | WaitIdOptions::NOHANG,
                )
                .unwrap();
                if let Some(st) = st {
                    assert_eq!(st.terminating_signal(), Some(Signal::TERM.as_raw()));
                    return;
                }
                if t0.elapsed() > Duration::from_secs(5) {
                    let _ = rustix::process::kill_process(pid, Signal::KILL);
                    let _ = rustix::process::waitid(WaitId::Pid(pid), WaitIdOptions::EXITED);
                    panic!("orphan survived its parent: PDEATHSIG not set");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        const ADOPT_ENV: &str = "HW_SYS_TEST_ADOPT";

        /// Child role (only with ADOPT_ENV set): adopt orphans, start `sh` that leaves a
        /// `sleep` behind and exits; report the orphan's parent, then kill and reap it.
        #[test]
        fn adopt_role() {
            if std::env::var_os(ADOPT_ENV).is_none() {
                return;
            }
            let before = adopts_orphans();
            adopt_orphans().unwrap();
            let out = Command::new("sh")
                .args(["-c", "sleep 30 > /dev/null 2>&1 & echo $!"])
                .output()
                .unwrap();
            let pid: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            let ppid: i32 = stat
                .rsplit_once(") ")
                .unwrap()
                .1
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse()
                .unwrap();
            let me = process::getpid().as_raw_nonzero().get();
            let pid = Pid::from_raw(pid).unwrap();
            let _ = process::kill_process(pid, Signal::KILL);
            let reaped = rustix::process::waitid(WaitId::Pid(pid), WaitIdOptions::EXITED)
                .is_ok_and(|s| s.is_some());
            println!(
                "BEFORE={before} AFTER={} PARENT_IS_ME={} REAPED={reaped}",
                adopts_orphans(),
                ppid == me
            );
            std::io::stdout().flush().unwrap();
        }

        /// 037c review M1: after `adopt_orphans`, an orphan of a child becomes this
        /// process's child (so it can be killed and reaped); the flag is off before.
        #[test]
        fn orphans_are_adopted() {
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "spawn::tests::adopt_role",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(ADOPT_ENV, "1")
                .stderr(Stdio::null())
                .output()
                .unwrap();
            let s = String::from_utf8_lossy(&out.stdout);
            assert!(
                s.contains("BEFORE=false AFTER=true PARENT_IS_ME=true REAPED=true"),
                "{s}"
            );
        }

        /// Rule 2: a parent that is not ours any more (died in the window) fails the spawn.
        #[test]
        fn wrong_parent_refused() {
            let r = spawn_with_parent(Command::new("true"), None, Pid::from_raw(1).unwrap());
            assert!(
                r.is_err(),
                "spawn must fail when getppid() != expected parent"
            );
        }

        /// Rule 3: the child leads a new session and has no controlling tty.
        #[test]
        fn new_session_no_tty() {
            let mut c = Command::new("cat");
            c.arg("/proc/self/stat").stdout(Stdio::piped());
            let child = spawn_supervised(c, None).unwrap();
            let pid = child.id().to_string();
            let out = child.wait_with_output().unwrap();
            let s = String::from_utf8_lossy(&out.stdout);
            let rest: Vec<&str> = s.rsplit_once(')').unwrap().1.split_whitespace().collect();
            // after "comm)": state ppid pgrp session tty_nr ...
            assert_eq!(rest[3], pid, "child must be its own session leader");
            assert_eq!(rest[4], "0", "child must have no controlling tty");
        }

        /// Rule 4: the input pipe is fd 3 in the child and reachable via /dev/fd/3.
        #[test]
        fn input_on_fd3() {
            let (r, mut w) = std::io::pipe().unwrap();
            w.write_all(b"line-on-fd3\n").unwrap();
            drop(w);
            let mut c = Command::new("cat");
            c.arg("/dev/fd/3").stdout(Stdio::piped());
            let out = spawn_supervised(c, Some(OwnedFd::from(r)))
                .unwrap()
                .wait_with_output()
                .unwrap();
            assert!(out.status.success());
            assert_eq!(out.stdout, b"line-on-fd3\n");
        }

        /// Without `input`, fd 3 is not inherited.
        #[test]
        fn no_fd3_without_input() {
            let st = spawn_supervised(
                {
                    let mut c = Command::new("sh");
                    c.args(["-c", "exec 9<&3"]).stderr(Stdio::null());
                    c
                },
                None,
            )
            .unwrap()
            .wait()
            .unwrap();
            assert!(!st.success(), "fd 3 leaked into the child");
        }

        /// A file of the test, opened WITHOUT close-on-exec at a number >= 4 (what a careless
        /// caller or library could leave open): its fd and the file's path.
        fn leaked_fd(tag: &str) -> (OwnedFd, std::path::PathBuf) {
            let dir = std::env::temp_dir().join(format!("hw-sys-{tag}-{}", std::process::id()));
            let _ = std::fs::create_dir(&dir);
            let path = dir.join("leak");
            std::fs::write(&path, b"leaked-content\n").unwrap();
            let f = OwnedFd::from(std::fs::File::open(&path).unwrap());
            // A number above 3, so the input's fd 3 never collides with it.
            let fd = rustix::io::fcntl_dupfd_cloexec(&f, 10).unwrap();
            rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::empty()).unwrap();
            (fd, path)
        }

        /// `cat /dev/fd/N` in a child: its status and output.
        fn cat_fd(fd: RawFd, how: Option<bool>, input: Option<OwnedFd>) -> (bool, Vec<u8>) {
            let mut c = Command::new("cat");
            c.arg(format!("/dev/fd/{fd}"))
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let child = match how {
                None => c.spawn().unwrap(),
                Some(range) => spawn_with(c, input, process::getpid(), range).unwrap(),
            };
            let out = child.wait_with_output().unwrap();
            (out.status.success(), out.stdout)
        }

        /// Rule 5 (037 audit L1): an fd the parent left without close-on-exec does not reach
        /// the supervised child (close_range, and the fallback loop), though a plain std
        /// child sees it (the precondition: the test has teeth).
        #[test]
        fn no_inherited_fd_reaches_the_child() {
            let (fd, path) = leaked_fd("leak");
            let n = fd.as_raw_fd();
            assert_eq!(
                cat_fd(n, None, None),
                (true, b"leaked-content\n".to_vec()),
                "precondition: a plain child inherits the fd"
            );
            for range in [true, false] {
                assert_eq!(
                    cat_fd(n, Some(range), None),
                    (false, vec![]),
                    "range={range}"
                );
            }
            drop(fd);
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }

        /// Rule 5 with an input: fd 3 is kept, any other inherited fd is not.
        #[test]
        fn the_input_stays_and_no_other_fd_reaches_the_child() {
            let (fd, path) = leaked_fd("leak3");
            for range in [true, false] {
                let (r, mut w) = std::io::pipe().unwrap();
                w.write_all(b"line-on-fd3\n").unwrap();
                drop(w);
                assert_eq!(
                    cat_fd(INPUT_FD, Some(range), Some(OwnedFd::from(r))),
                    (true, b"line-on-fd3\n".to_vec()),
                    "range={range}"
                );
                let (r, w) = std::io::pipe().unwrap();
                drop(w);
                assert_eq!(
                    cat_fd(fd.as_raw_fd(), Some(range), Some(OwnedFd::from(r))),
                    (false, vec![]),
                    "range={range}"
                );
            }
            drop(fd);
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }

        /// Rule 5 keeps std's exec-error report: a program that cannot be run still fails
        /// the spawn (a close in place of close-on-exec would lose it).
        #[test]
        fn a_failed_exec_still_fails_the_spawn() {
            for range in [true, false] {
                let r = spawn_with(
                    Command::new("/nonexistent/hw-sys-no-such-program"),
                    None,
                    process::getpid(),
                    range,
                );
                assert_eq!(
                    r.map(|_| ()).map_err(|e| e.kind()),
                    Err(io::ErrorKind::NotFound),
                    "range={range}"
                );
            }
        }

        // --- signal mask (round-1 note: the old test was weak because the parent blocked nothing)
        unsafe extern "C" {
            fn pthread_sigmask(how: i32, set: *const SigSet, old: *mut SigSet) -> i32;
        }
        const SIG_BLOCK: i32 = 0;
        const SIGPIPE_BIT: u64 = 1 << (13 - 1);
        const SIGUSR1_BIT: u64 = 1 << (10 - 1);

        fn field(status: &str, name: &str) -> u64 {
            let l = status.lines().find(|l| l.starts_with(name)).unwrap();
            u64::from_str_radix(l[name.len()..].trim(), 16).unwrap()
        }
        fn sigblk(status: &str) -> u64 {
            field(status, "SigBlk:")
        }
        /// (SigBlk, SigIgn) of a `cat /proc/self/status` child.
        fn child_masks(supervised: bool) -> (u64, u64) {
            let mut c = Command::new("cat");
            c.arg("/proc/self/status").stdout(Stdio::piped());
            let child = if supervised {
                spawn_supervised(c, None).unwrap()
            } else {
                c.spawn().unwrap()
            };
            let mut s = String::new();
            child.stdout.unwrap().read_to_string(&mut s).unwrap();
            (field(&s, "SigBlk:"), field(&s, "SigIgn:"))
        }

        #[test]
        fn child_sigmask_reset_even_if_parent_blocks() {
            let mut set = SigSet([0; 16]);
            set.0[0] = SIGUSR1_BIT;
            let mut old = SigSet([0; 16]);
            // SAFETY: valid pointers to properly sized sigset_t buffers; affects this test thread only.
            assert_eq!(unsafe { pthread_sigmask(SIG_BLOCK, &set, &mut old) }, 0);
            let parent = sigblk(&std::fs::read_to_string("/proc/thread-self/status").unwrap());
            let plain = child_masks(false);
            let sup = child_masks(true);
            // SAFETY: restores the saved mask of this thread.
            unsafe { pthread_sigmask(SIG_SETMASK, &old, std::ptr::null_mut()) };
            assert_ne!(
                parent & SIGUSR1_BIT,
                0,
                "precondition: parent thread blocks SIGUSR1"
            );
            // Pins the finding: plain std spawn INHERITS the blocked signal (round-1 note was wrong).
            assert_ne!(
                plain.0 & SIGUSR1_BIT,
                0,
                "std behaviour changed: re-check the hw-sys reset"
            );
            assert_eq!(
                sup.0, 0,
                "supervised spawn must clear the child's signal mask"
            );
            // std resets the SIGPIPE disposition that the Rust runtime ignores in the parent.
            assert_eq!(
                plain.1 & SIGPIPE_BIT,
                0,
                "std must reset SIGPIPE to default"
            );
            assert_eq!(
                sup.1 & SIGPIPE_BIT,
                0,
                "supervised child must not ignore SIGPIPE"
            );
        }
    }
}
