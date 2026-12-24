//! Read-only Secret Service lookups (1.x `core/auth.py` `SecretToolStore.lookup`), used
//! for Codex's keyring copy of its sign-in.
//!
//! - `secret-tool lookup <attr> <value>...` with argv made of attribute names and values
//!   only (never a secret), stdin closed, stderr dropped, the child environment of
//!   `env::child_env` (no `HEARTHWIRE_*`), a 5 s timeout, spawned supervised
//!   (`hw_sys::spawn`: its own session, PDEATHSIG). The output is read into a `Secret`
//!   buffer sized up front, at most `MAX_OUTPUT` bytes, then stripped.
//! - 2.0 never stores into the keyring (plan §2.5): there is no `store`.
//! - `KeyringLookup` is the trait (rev 3); tests pass their own.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::secret::Secret;

/// 1.x `SecretToolStore` timeout.
pub const TIMEOUT: Duration = Duration::from_secs(5);
/// The largest lookup answer read.
pub const MAX_OUTPUT: usize = 256 * 1024;

/// A Secret Service lookup by attributes; `None` when there is no answer.
pub trait KeyringLookup {
    fn lookup(&self, attributes: &[(&str, &str)]) -> Option<Secret<Vec<u8>>>;
}

/// No keyring (tests, or no `secret-tool` on the search path).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoKeyring;

impl KeyringLookup for NoKeyring {
    fn lookup(&self, _attributes: &[(&str, &str)]) -> Option<Secret<Vec<u8>>> {
        None
    }
}

/// The `secret-tool` program (libsecret).
#[derive(Debug, Clone)]
pub struct SecretTool {
    exe: PathBuf,
    env: Vec<(OsString, OsString)>,
    timeout: Duration,
}

fn is_executable_file(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
        && rustix::fs::access(p, rustix::fs::Access::EXEC_OK).is_ok()
}

impl SecretTool {
    /// `secret-tool` from the first absolute `search_path` entry that has it (1.x
    /// `shutil.which`), run with `env` (the process environment; `HEARTHWIRE_*` is
    /// dropped at spawn).
    pub fn find(search_path: &str, env: Vec<(OsString, OsString)>) -> Option<Self> {
        let exe = search_path
            .split(':')
            .filter(|d| d.starts_with('/'))
            .map(|d| Path::new(d).join("secret-tool"))
            .find(|p| is_executable_file(p))?;
        Some(Self {
            exe,
            env,
            timeout: TIMEOUT,
        })
    }
}

/// Strips ASCII white space (space, tab, LF, FF, CR: `u8::is_ascii_whitespace`) at both
/// ends, in place. 1.x `str.strip` also strips VT and Unicode white space; secret-tool
/// output (a JSON document) holds neither at its ends.
fn strip(buf: &mut Vec<u8>) {
    let end = buf
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(0, |i| i + 1);
    buf.truncate(end);
    let start = buf
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(buf.len());
    buf.drain(..start);
}

impl KeyringLookup for SecretTool {
    fn lookup(&self, attributes: &[(&str, &str)]) -> Option<Secret<Vec<u8>>> {
        let mut cmd = Command::new(&self.exe);
        cmd.arg("lookup");
        for (k, v) in attributes {
            cmd.arg(k).arg(v);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        crate::env::apply_child_env(&mut cmd, self.env.iter().cloned());
        let mut child = hw_sys::spawn::spawn_supervised(cmd, None).ok()?;
        let deadline = Instant::now() + self.timeout;
        let stdout = child.stdout.take()?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Secret::new(Vec::with_capacity(MAX_OUTPUT + 1));
            let r = stdout
                .take(MAX_OUTPUT as u64 + 1)
                .read_to_end(out.expose_mut());
            let _ = tx.send(r.map(|_| out));
        });
        let out = rx.recv_timeout(self.timeout).ok().and_then(Result::ok);
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => break None,
            }
        };
        let Some(status) = status.filter(|s| s.success()) else {
            let pid = rustix::process::Pid::from_child(&child);
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };
        let _ = status;
        let mut out = out?;
        if out.expose().len() > MAX_OUTPUT || std::str::from_utf8(out.expose()).is_err() {
            return None;
        }
        strip(out.expose_mut());
        (!out.expose().is_empty()).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::scratch;
    use std::os::unix::fs::PermissionsExt;

    fn tool(dir: &Path, script: &str) -> SecretTool {
        let p = dir.join("secret-tool");
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        SecretTool::find(
            &format!("relative:{}", dir.display()),
            vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("HEARTHWIRE_X".into(), "fixture".into()),
            ],
        )
        .unwrap()
    }

    /// The argv holds the attributes only; the answer is stripped; HEARTHWIRE_* is not
    /// passed on; a failure, a timeout or undecodable output is no answer.
    #[test]
    fn lookups_run_secret_tool_with_attributes_only() {
        let s = scratch("keyring");
        let t = tool(
            &s,
            "#!/bin/sh\nprintf '%s|' \"$@\" > \"$0.argv\"\nenv > \"$0.env\"\nprintf '  {\"x\":1}\\n'\n",
        );
        let got = t.lookup(&[("service", "Codex Auth"), ("username", "cli|0123")]);
        assert_eq!(got.unwrap().expose(), b"{\"x\":1}");
        let argv = std::fs::read_to_string(s.join("secret-tool.argv")).unwrap();
        assert_eq!(argv, "lookup|service|Codex Auth|username|cli|0123|");
        let env = std::fs::read_to_string(s.join("secret-tool.env")).unwrap();
        assert!(!env.contains("HEARTHWIRE_"), "{env}");
        let fail = tool(&s, "#!/bin/sh\necho value\nexit 1\n");
        assert!(fail.lookup(&[("service", "x")]).is_none());
        let empty = tool(&s, "#!/bin/sh\nprintf '  \\n'\n");
        assert!(empty.lookup(&[("service", "x")]).is_none());
        let bad = tool(&s, "#!/bin/sh\nprintf '\\377\\376'\n");
        assert!(bad.lookup(&[("service", "x")]).is_none());
        let mut slow = tool(&s, "#!/bin/sh\nsleep 5\necho late\n");
        slow.timeout = Duration::from_millis(200);
        let t0 = Instant::now();
        assert!(slow.lookup(&[("service", "x")]).is_none());
        assert!(t0.elapsed() < Duration::from_secs(3));
        assert!(SecretTool::find("relative:/nonexistent", vec![]).is_none());
        assert!(NoKeyring.lookup(&[("service", "x")]).is_none());
    }
}
