//! hw-sys: the ONLY Hearthwire crate allowed `unsafe` (decision 2, task 033).
//! - `spawn`: supervised child spawn (PDEATHSIG + parent re-check + setsid + fd 3) via `pre_exec`,
//!   and `adopt_orphans` (PR_SET_CHILD_SUBREAPER, no unsafe; 037c review M1).
//!
//! No FFI: the libfido2 fallback was removed (user decision, round 3). FIDO2 uses the
//! `fido2-assert` CLI only, so nothing here links libfido2 at build or link time.
#![deny(
    unsafe_op_in_unsafe_fn,
    clippy::undocumented_unsafe_blocks,
    clippy::missing_safety_doc
)]

pub mod spawn {
    //! Rules (audit L3, M1):
    //! 1. PR_SET_PDEATHSIG = SIGTERM in the child, read back; anything else fails the spawn.
    //! 2. getppid() must still be the spawning process, else the parent died before step 1
    //!    took effect and the spawn fails (no orphan; setpriv has no such check).
    //! 3. setsid(): new session, so the child has no controlling tty (fido2-assert would
    //!    otherwise read the PIN from /dev/tty and hang the GUI).
    //! 4. Optional `input` pipe end becomes fd 3 (inheritable) for `-i /dev/fd/3`.
    //!
    //! PDEATHSIG fires when the parent THREAD ends: call this from a thread that lives as
    //! long as the process. It is cleared for the child's own forks, so gocryptfs must run
    //! with `-fg`. Do not combine with `Command::process_group` (setsid would get EPERM).
    //! The pre_exec hook uses raw syscalls only (rustix linux_raw): no allocation, no locks.
    use rustix::process::{self, Pid, Signal};
    use std::io;
    use std::mem::ManuallyDrop;
    use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    pub const INPUT_FD: RawFd = 3;

    /// glibc `sigset_t` (1024 bits). rustix exposes sigprocmask only behind its `runtime`
    /// feature (not approved), so this one libc call is declared by hand.
    #[repr(C)]
    pub(crate) struct SigSet(pub(crate) [u64; 16]);
    unsafe extern "C" {
        /// POSIX async-signal-safe; a thin syscall wrapper in glibc.
        fn sigprocmask(how: i32, set: *const SigSet, old: *mut SigSet) -> i32;
    }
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
        mut cmd: Command,
        input: Option<OwnedFd>,
        expected: Pid,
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
        // async-signal-safe raw syscalls (prctl, getppid, setsid, fcntl, dup2) on captured
        // plain values (a Pid and an Option<RawFd>); it neither allocates nor takes locks.
        unsafe { cmd.pre_exec(move || child_setup(expected, src)) };
        let child = cmd.spawn();
        drop(input); // the parent's copy closes once the child has its own fd 3
        child
    }

    fn child_setup(expected: Pid, src: Option<RawFd>) -> io::Result<()> {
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
