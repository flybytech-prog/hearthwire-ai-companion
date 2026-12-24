//! Another tool's own CLI, run isolated (037c, plan Q5: Antigravity's `agy`).
//!
//! - `Scratch`: a new private folder `$XDG_RUNTIME_DIR/hearthwire/<tag>-<pid>-<n>/` (0700,
//!   made with `mkdirat`, each part opened `O_NOFOLLOW` and owner-checked, as every
//!   folder of ours), with `home/` (the child's HOME), `tmp/` (its TMPDIR) and `bin/` (the
//!   stubs that go first on its PATH). `link` puts one symbolic link below `home/` (the
//!   tool's own folder, read through by the tool itself: nothing is copied); `stub` writes
//!   a do-nothing program (`#!/bin/sh` + `exit 0`, 0700). Dropping it removes the whole
//!   folder; a link is removed as a link, its target is never entered (std's
//!   `remove_dir_all` never follows links). Without a private runtime folder there is no
//!   scratch folder and nothing runs.
//! - `run`: an argv list (no shell), an exact environment (`env::apply_child_env`:
//!   nothing inherited, `HEARTHWIRE_*` dropped), stdin from /dev/null, stderr dropped,
//!   spawned through `hw_sys::spawn::spawn_supervised` (a new session and so a new
//!   process group: no controlling terminal, PDEATHSIG, a cleared signal mask). stdout is
//!   read up to `max_bytes`. At the deadline, and also after a normal exit, the whole
//!   process group (pgid == pid after setsid) gets SIGKILL before the child is reaped,
//!   so nothing it started in its group is left. The output is a `Secret`: it may hold
//!   account data and is never printed.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};

use crate::secret::Secret;
use crate::storage::{APP_DIR, Access, Dirs, Owner, PrivateDir, StorageError, plain_name};

/// A stub program: does nothing, succeeds.
pub const STUB: &[u8] = b"#!/bin/sh\nexit 0\n";
const STUB_MODE: u32 = 0o700;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A private scratch folder for one isolated run (module docs). Removed on drop.
#[derive(Debug)]
pub struct Scratch {
    root: PathBuf,
    home: PrivateDir,
    bin: PrivateDir,
    owner: Owner,
}

fn io_error(e: &std::io::Error) -> StorageError {
    match e.raw_os_error().map(Errno::from_raw_os_error) {
        Some(Errno::LOOP) => StorageError::Symlink,
        Some(Errno::EXIST) => StorageError::Conflict,
        _ => StorageError::Io,
    }
}

fn errno(e: Errno) -> StorageError {
    io_error(&std::io::Error::from(e))
}

impl Scratch {
    /// A new folder `<runtime>/hearthwire/<tag>-<pid>-<n>` with `home/`, `tmp/`, `bin/`.
    pub fn create(dirs: &dyn Dirs, owner: Owner, tag: &str) -> Result<Self, StorageError> {
        plain_name(tag)?;
        let base = dirs.runtime_dir()?;
        let app = PrivateDir::open(&base, &[APP_DIR], Access::Write, owner)?
            .ok_or(StorageError::NoBase)?;
        for _ in 0..16 {
            let name = format!(
                "{tag}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            );
            // A name that is taken (a run of an earlier process with this pid) is never
            // reused: only a folder made here is ours to fill and remove.
            match rustix::fs::mkdirat(app.fd(), name.as_str(), Mode::from_raw_mode(0o700)) {
                Ok(()) => {}
                Err(Errno::EXIST) => continue,
                Err(e) => return Err(errno(e)),
            }
            let root = base.join(APP_DIR).join(&name);
            let parts = (|| {
                let dir = app.child(&name, Access::Write)?.ok_or(StorageError::Io)?;
                let home = dir.child("home", Access::Write)?.ok_or(StorageError::Io)?;
                let bin = dir.child("bin", Access::Write)?.ok_or(StorageError::Io)?;
                dir.child("tmp", Access::Write)?.ok_or(StorageError::Io)?;
                Ok((home, bin))
            })();
            return match parts {
                Ok((home, bin)) => Ok(Self {
                    root,
                    home,
                    bin,
                    owner,
                }),
                Err(e) => {
                    // The folder made above is removed again.
                    let _ = std::fs::remove_dir_all(&root);
                    Err(e)
                }
            };
        }
        Err(StorageError::Conflict)
    }

    /// The child's HOME.
    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// The child's TMPDIR.
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// The folder of the stubs (first on the child's PATH).
    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }

    /// A symbolic link `home/<folders...>/<name>` to the absolute `target`; the folders
    /// are made 0700. Nothing is read from or written to `target`.
    pub fn link(&self, folders: &[&str], name: &str, target: &Path) -> Result<(), StorageError> {
        plain_name(name)?;
        if !target.is_absolute() {
            return Err(StorageError::BadName);
        }
        let mut dir: Option<PrivateDir> = None;
        for f in folders {
            let parent = dir.as_ref().unwrap_or(&self.home);
            let next = parent.child(f, Access::Write)?.ok_or(StorageError::Io)?;
            dir = Some(next);
        }
        let at = dir.as_ref().unwrap_or(&self.home);
        rustix::fs::symlinkat(target, at.fd(), name).map_err(errno)
    }

    /// `bin/<name>`: the do-nothing `STUB`, 0700, made new (never over another file).
    pub fn stub(&self, name: &str) -> Result<(), StorageError> {
        plain_name(name)?;
        let fd = rustix::fs::openat(
            self.bin.fd(),
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(STUB_MODE),
        )
        .map_err(errno)?;
        // The umask may have taken bits away.
        rustix::fs::fchmod(&fd, Mode::from_raw_mode(STUB_MODE)).map_err(errno)?;
        let mut f = std::fs::File::from(fd);
        f.write_all(STUB).map_err(|e| io_error(&e))?;
        f.sync_all().map_err(|e| io_error(&e))?;
        let st = rustix::fs::fstat(f.as_fd()).map_err(errno)?;
        if st.st_uid != self.owner.0 {
            return Err(StorageError::NotOwned);
        }
        Ok(())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Links are removed as links (std never follows them here).
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The absolute folders of a search path (`a:b:c`), each once, in order; a relative or
/// empty entry is left out (it would depend on the working folder).
pub fn search_dirs(search_path: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for e in search_path.split(':') {
        let p = PathBuf::from(e);
        if p.is_absolute() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// The first `<dir>/<name>` of `search_path`'s absolute folders that is an executable
/// regular file (a link followed, as a shell finds a program).
pub fn find(name: &str, search_path: &str) -> Option<PathBuf> {
    plain_name(name).ok()?;
    search_dirs(search_path).into_iter().find_map(|d| {
        let p = d.join(name);
        let file = std::fs::metadata(&p).is_ok_and(|m| m.is_file());
        (file && rustix::fs::access(&p, rustix::fs::Access::EXEC_OK).is_ok()).then_some(p)
    })
}

/// What one run gave.
#[derive(Debug)]
pub enum Ran {
    /// It ran to its end within the deadline.
    Exited {
        /// Exit status 0.
        success: bool,
        /// stdout, at most `max_bytes` (`over_cap` says whether there was more).
        out: Secret<Vec<u8>>,
        over_cap: bool,
    },
    /// The deadline passed: the whole group was killed.
    TimedOut,
    /// It could not be started.
    NotStarted,
}

/// Every process of the group `pid` leads (setsid: pgid == pid) gets SIGKILL.
fn kill_group(pid: Pid) {
    let _ = rustix::process::kill_process_group(pid, Signal::KILL);
}

/// Runs `exe` with `args` (module docs). `env` is the child's whole environment.
pub fn run(
    exe: &Path,
    args: &[&str],
    env: &[(OsString, OsString)],
    cwd: &Path,
    timeout: Duration,
    max_bytes: usize,
) -> Ran {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::env::apply_child_env(&mut cmd, env.iter().cloned());
    // Not `process_group(0)`: setsid in hw-sys makes the child its own group leader.
    let Ok(mut child) = hw_sys::spawn::spawn_supervised(cmd, None) else {
        return Ran::NotStarted;
    };
    let pid = Pid::from_child(&child);
    let deadline = Instant::now() + timeout;
    let Some(stdout) = child.stdout.take() else {
        kill_group(pid);
        let _ = child.kill();
        let _ = child.wait();
        return Ran::NotStarted;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut out = Secret::new(Vec::with_capacity(4096));
        let r = stdout
            .take(max_bytes as u64 + 1)
            .read_to_end(out.expose_mut());
        let _ = tx.send(r.map(|_| out));
    });
    // Exited, not reaped yet (WNOWAIT): the group id cannot be reused before the kill.
    let exited = loop {
        let w = rustix::process::waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
        );
        match w {
            Ok(Some(_)) => break true,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Err(Errno::INTR) => {}
            _ => break false,
        }
    };
    // Whatever it left in its group goes now, before the reap.
    kill_group(pid);
    let status = child.wait();
    let left = deadline.saturating_duration_since(Instant::now());
    let out = rx.recv_timeout(left).ok().and_then(Result::ok);
    // The reader ends once every writer of the pipe is gone (the group is dead); one
    // that started its own session may hold it: the thread is then left to finish alone.
    if out.is_some() {
        let _ = reader.join();
    }
    if !exited {
        return Ran::TimedOut;
    }
    let (Ok(status), Some(mut out)) = (status, out) else {
        return Ran::TimedOut;
    };
    let over_cap = out.expose().len() > max_bytes;
    out.expose_mut().truncate(max_bytes);
    Ran::Exited {
        success: status.success(),
        out,
        over_cap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::XdgDirs;
    use crate::storage::tests::scratch;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn dirs(s: &Path) -> XdgDirs {
        let rt = s.join("rt");
        std::fs::create_dir_all(&rt).unwrap();
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
        XdgDirs::from_vars(
            [(OsString::from("XDG_RUNTIME_DIR"), rt.into_os_string())],
            Owner::current(),
        )
    }

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    /// The scratch folder: private, its parts in place, the link points at its target,
    /// the stub runs and does nothing; dropping it removes everything of ours and never
    /// enters the link's target.
    #[test]
    fn the_scratch_folder_is_private_and_removed_without_following_links() {
        let s = scratch("prog-scratch");
        let d = dirs(&s);
        let target = s.join("tool-folder");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep.json"), b"{}").unwrap();
        let sc = Scratch::create(&d, Owner::current(), "agy").unwrap();
        let root = sc.home().parent().unwrap().to_path_buf();
        assert!(root.starts_with(s.join("rt").join(APP_DIR)));
        for p in [&root, &sc.home(), &sc.tmp(), &sc.bin()] {
            let m = std::fs::symlink_metadata(p).unwrap();
            assert!(m.is_dir());
            assert_eq!(m.mode() & 0o777, 0o700, "{}", p.display());
            assert_eq!(m.uid(), Owner::current().0);
        }
        sc.link(&[".gemini"], "antigravity-cli", &target).unwrap();
        let l = sc.home().join(".gemini/antigravity-cli");
        assert_eq!(std::fs::read_link(&l).unwrap(), target);
        assert_eq!(
            std::fs::symlink_metadata(sc.home().join(".gemini"))
                .unwrap()
                .mode()
                & 0o777,
            0o700
        );
        sc.stub("xdg-open").unwrap();
        let stub = sc.bin().join("xdg-open");
        assert_eq!(std::fs::read(&stub).unwrap(), STUB);
        assert_eq!(std::fs::metadata(&stub).unwrap().mode() & 0o777, 0o700);
        assert!(
            std::process::Command::new(&stub)
                .status()
                .unwrap()
                .success()
        );
        // Never over another file, never a relative target or a bad name.
        assert_eq!(sc.stub("xdg-open"), Err(StorageError::Conflict));
        assert_eq!(
            sc.link(&[], "x", Path::new("rel")),
            Err(StorageError::BadName)
        );
        assert_eq!(sc.link(&[], "../x", &target), Err(StorageError::BadName));
        drop(sc);
        assert!(!root.exists(), "the scratch folder is left");
        assert_eq!(std::fs::read(target.join("keep.json")).unwrap(), b"{}");
        // Without a private runtime folder there is no scratch folder.
        let none = XdgDirs::from_vars([], Owner::current());
        assert!(Scratch::create(&none, Owner::current(), "agy").is_err());
        assert!(Scratch::create(&d, Owner::current(), "a/b").is_err());
    }

    /// The argv as given (no shell), the exact environment (`HEARTHWIRE_*` dropped),
    /// stdin closed, the working folder, the exit status and the output.
    #[test]
    fn run_passes_the_argv_and_the_exact_environment() {
        let s = scratch("prog-run");
        let exe = script(
            &s,
            "tool",
            "printf '%s|' \"$@\" > \"$0.argv\"\nenv > \"$0.env\"\npwd > \"$0.cwd\"\nread line && echo stdin-open > \"$0.stdin\"\nprintf '{\"ok\":1}'\nexit 3\n",
        );
        let env = vec![
            (OsString::from("HOME"), s.clone().into_os_string()),
            (OsString::from("HEARTHWIRE_X"), OsString::from("1")),
        ];
        let r = run(
            &exe,
            &["-p", "/usage", "a b", "$(x)"],
            &env,
            &s,
            Duration::from_secs(10),
            1024,
        );
        let Ran::Exited {
            success,
            out,
            over_cap,
        } = r
        else {
            panic!("{r:?}");
        };
        assert!(!success);
        assert!(!over_cap);
        assert_eq!(out.expose(), b"{\"ok\":1}");
        let argv = std::fs::read_to_string(s.join("tool.argv")).unwrap();
        assert_eq!(argv, "-p|/usage|a b|$(x)|");
        let envs = std::fs::read_to_string(s.join("tool.env")).unwrap();
        assert!(!envs.contains("HEARTHWIRE_"), "{envs}");
        assert!(envs.contains(&format!("HOME={}", s.display())));
        assert_eq!(
            std::fs::read_to_string(s.join("tool.cwd")).unwrap().trim(),
            s.to_str().unwrap()
        );
        assert!(!s.join("tool.stdin").exists(), "stdin was open");
        assert!(matches!(
            run(&s.join("missing"), &[], &[], &s, Duration::from_secs(1), 10),
            Ran::NotStarted
        ));
    }

    /// The output cap: more than `max_bytes` is cut, and said so.
    #[test]
    fn run_caps_the_output() {
        let s = scratch("prog-cap");
        let exe = script(
            &s,
            "loud",
            "i=0\nwhile [ $i -lt 300 ]; do printf 'xxxxxxxxxx'; i=$((i+1)); done\n",
        );
        match run(&exe, &[], &[], &s, Duration::from_secs(10), 1000) {
            Ran::Exited { out, over_cap, .. } => {
                assert!(over_cap);
                assert_eq!(out.expose().len(), 1000);
            }
            r => panic!("{r:?}"),
        }
    }

    /// Far more output than the cap (more than a pipe holds): the reader closes the pipe
    /// at the cap, so the program's next write fails (EPIPE) and it ends at once; the
    /// run is "over the cap", not a timeout.
    #[test]
    fn run_drains_output_past_the_cap() {
        let s = scratch("prog-drain");
        let exe = script(
            &s,
            "flood",
            "i=0\nwhile [ $i -lt 20000 ]; do printf 'xxxxxxxxxx'; i=$((i+1)); done\n",
        );
        match run(&exe, &[], &[], &s, Duration::from_secs(20), 1000) {
            Ran::Exited { out, over_cap, .. } => {
                assert!(over_cap);
                assert_eq!(out.expose().len(), 1000);
            }
            r => panic!("{r:?}"),
        }
    }

    /// The deadline: the program and everything it started in its group are killed,
    /// and a process it left behind after a normal exit is killed too.
    #[test]
    fn run_kills_the_whole_group() {
        let s = scratch("prog-kill");
        let path = OsString::from("/usr/bin:/bin");
        let env = vec![(OsString::from("PATH"), path)];
        let slow = script(&s, "slow", "sleep 30 &\necho $! > \"$0.child\"\nsleep 30\n");
        let t0 = Instant::now();
        assert!(matches!(
            run(&slow, &[], &env, &s, Duration::from_millis(500), 100),
            Ran::TimedOut
        ));
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "the deadline was not kept"
        );
        let gone = |f: &str| {
            let pid: i32 = std::fs::read_to_string(s.join(f))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(5) {
                if rustix::process::test_kill_process(Pid::from_raw(pid).unwrap()).is_err()
                    || std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|st| {
                        st.rsplit_once(") ")
                            .is_some_and(|(_, r)| r.starts_with('Z'))
                    })
                {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        assert!(
            gone("slow.child"),
            "a process of the group survived the deadline"
        );
        // A normal exit that leaves a process behind in its group: killed too.
        let leaves = script(
            &s,
            "leaves",
            "sleep 30 > /dev/null &\necho $! > \"$0.child\"\nprintf done\n",
        );
        match run(&leaves, &[], &env, &s, Duration::from_secs(10), 100) {
            Ran::Exited { success, out, .. } => {
                assert!(success);
                assert_eq!(out.expose(), b"done");
            }
            r => panic!("{r:?}"),
        }
        assert!(
            gone("leaves.child"),
            "a process left after the exit survived"
        );
    }

    /// Only absolute folders count; the first executable regular file wins; a folder,
    /// a file without the exec bit or a name with a slash is no program.
    #[test]
    fn find_takes_the_first_executable_of_the_absolute_folders() {
        use std::os::unix::fs::PermissionsExt;
        let s = crate::storage::tests::scratch("find");
        let (a, b, c) = (s.join("a"), s.join("b"), s.join("c"));
        for d in [&a, &b, &c] {
            std::fs::create_dir(d).unwrap();
        }
        std::fs::write(a.join("agy"), b"x").unwrap();
        std::fs::set_permissions(a.join("agy"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::create_dir(b.join("agy")).unwrap();
        std::fs::write(c.join("agy"), b"x").unwrap();
        std::fs::set_permissions(c.join("agy"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = format!(
            "rel::{}:{}:{}:{}",
            a.display(),
            b.display(),
            c.display(),
            a.display()
        );
        assert_eq!(find("agy", &path), Some(c.join("agy")));
        assert_eq!(find("../c/agy", &path), None);
        assert_eq!(find("agy", "rel:bin"), None);
        assert_eq!(search_dirs(&path), vec![a, b, c]);
    }
}
