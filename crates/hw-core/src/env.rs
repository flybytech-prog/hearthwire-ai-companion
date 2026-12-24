//! Environment capture (R6/P1) and the child environment rule (1.x `core/environment.py`,
//! `core/childenv.py`).
//!
//! - `child_env`: what every external program the helper starts gets: a copy of the given
//!   environment without any `HEARTHWIRE_*` variable (1.x `child_environment`).
//! - `LoginShellEnv`: a fixed allowlist of names (`SUPPORTED_NAMES`), read from this
//!   process first, then from the user's login shell (`$SHELL -ilc` with a command made of
//!   `echo`/`printenv` only, output trusted only between the markers). Only the allowlist
//!   is ever captured: that is 1.x's filter, so no token-like variable can enter the
//!   result or the cache.
//! - New in 2.0: the probe's result is cached 0600 in `$XDG_RUNTIME_DIR/hearthwire/`
//!   (`CACHE_FILE`), keyed by the shell path, HOME and the mtimes (and sizes) of the shell
//!   start files (`rc_files`), with a TTL. A cache that is corrupt, not ours, a symlink,
//!   writable by others, of another key or older than the TTL is ignored (and replaced
//!   when that is safe). Without a private runtime folder nothing is cached. Only a probe
//!   that really ran is cached (the runner answered and both markers were found): a
//!   failed or timed-out probe is never stored, so the next run probes again.
//! - Spawning goes through the `ShellRunner` trait (rev 3). `StdShellRunner` spawns via
//!   `hw_sys::spawn::spawn_supervised`: a new session with no controlling terminal (1.x
//!   `start_new_session=True`). In the caller's session an interactive (`-i`) bash or zsh
//!   would try to take the terminal from a background group and be stopped (SIGTTIN)
//!   until the timeout (036 review H1).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::json::{Limits, Top};
use crate::storage::{APP_DIR, Access, Dirs, Expect, Owner, PrivateDir, XdgDirs};

/// The prefix of the variables that are for the helper only (1.x `childenv.PREFIX`).
pub const PREFIX: &str = "HEARTHWIRE_";

/// 1.x `child_environment`: `vars` without any `HEARTHWIRE_*` variable.
pub fn child_env(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    vars.into_iter()
        .filter(|(k, _)| !k.as_bytes().starts_with(PREFIX.as_bytes()))
        .collect()
}

/// Sets `cmd`'s environment to exactly `child_env(vars)` (nothing inherited).
pub fn apply_child_env(cmd: &mut Command, vars: impl IntoIterator<Item = (OsString, OsString)>) {
    cmd.env_clear();
    cmd.envs(child_env(vars));
}

/// The names the capture reads: 1.x `_SUPPORTED_NAMES` in the same order, then two names
/// new in 2.0 (037c, plan M): `GROK_HOME` (Grok's account folder, as `CODEX_HOME`) and
/// `XDG_STATE_HOME` (where Omarchy's account registry lives). Neither holds a secret.
pub const SUPPORTED_NAMES: [&str; 8] = [
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "PATH",
    "GROK_HOME",
    "XDG_STATE_HOME",
];
const BEGIN_MARKER: &str = "__HEARTHWIRE_ENV_BEGIN__";
const END_MARKER: &str = "__HEARTHWIRE_ENV_END__";
const VAR_MARKER: &str = "__HEARTHWIRE_ENV_VAR__";

/// The probe's timeout (1.x 5 s).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a cached probe result is used (new in 2.0; build.md open question).
pub const CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// The cache file in `$XDG_RUNTIME_DIR/hearthwire/`.
pub const CACHE_FILE: &str = "login-env.json";
/// The largest cache file read.
pub const CACHE_MAX_BYTES: u64 = 64 * 1024;
/// The largest probe output read.
pub const PROBE_MAX_BYTES: usize = 1024 * 1024;

/// The shell-agnostic capture command, built only from constants (1.x `command()`).
pub fn capture_command() -> String {
    let mut parts = vec![format!("echo {BEGIN_MARKER}")];
    for name in SUPPORTED_NAMES {
        parts.push(format!("echo {VAR_MARKER}{name}"));
        parts.push(format!("printenv {name}"));
    }
    parts.push(format!("echo {END_MARKER}"));
    parts.join("; ")
}

/// 1.x `parse()`: only text framed by both markers counts, a partial line before the end
/// marker is dropped, only `SUPPORTED_NAMES` are kept, a value is stripped and dropped
/// when empty or when it held invalid UTF-8.
pub fn parse_capture(output: &str) -> BTreeMap<String, String> {
    parse_framed(output).unwrap_or_default()
}

/// `parse_capture`, but `None` when the output is not framed by both markers (the probe
/// did not really run: such a result is never cached).
pub fn parse_framed(output: &str) -> Option<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    let begin = output.find(BEGIN_MARKER)? + BEGIN_MARKER.len();
    let end = output[begin..].find(END_MARKER)?;
    let framed = &output[begin..begin + end];
    let framed = &framed[..framed.rfind('\n').map_or(0, |i| i + 1)];
    let mut collected: Vec<(String, Vec<&str>)> = Vec::new();
    let mut current: Option<usize> = None;
    for line in framed.lines() {
        if let Some(m) = line.find(VAR_MARKER) {
            let name = line[m + VAR_MARKER.len()..].trim();
            current = if SUPPORTED_NAMES.contains(&name) {
                collected.retain(|(n, _)| n != name);
                collected.push((name.to_owned(), Vec::new()));
                Some(collected.len() - 1)
            } else {
                None
            };
            continue;
        }
        if let Some(i) = current {
            collected[i].1.push(line);
        }
    }
    for (name, lines) in collected {
        let value = lines.join("\n");
        let value = value.trim();
        if !value.is_empty() && !value.contains('\u{fffd}') {
            values.insert(name, value.to_owned());
        }
    }
    Some(values)
}

/// Runs the login shell (rev 3: a trait; tests and other OSes plug their own).
pub trait ShellRunner {
    /// stdout of `shell args...` with exactly `env`, closed stdin, within `timeout`;
    /// `None` when it could not run, timed out or printed too much.
    fn run(
        &self,
        shell: &Path,
        args: &[&str],
        env: &[(OsString, OsString)],
        timeout: Duration,
    ) -> Option<Vec<u8>>;
}

/// The Linux runner: `hw_sys::spawn::spawn_supervised` (a new session, so no controlling
/// terminal; PDEATHSIG; a cleared signal mask), stdin from /dev/null, stderr dropped, the
/// whole process group (pgid == pid after setsid) killed at the timeout.
#[derive(Debug, Default, Clone, Copy)]
pub struct StdShellRunner;

impl ShellRunner for StdShellRunner {
    fn run(
        &self,
        shell: &Path,
        args: &[&str],
        env: &[(OsString, OsString)],
        timeout: Duration,
    ) -> Option<Vec<u8>> {
        let mut cmd = Command::new(shell);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        apply_child_env(&mut cmd, env.iter().cloned());
        // Not `process_group(0)`: setsid in hw-sys makes the shell its own group leader.
        let mut child = hw_sys::spawn::spawn_supervised(cmd, None).ok()?;
        let deadline = Instant::now() + timeout;
        let stdout = child.stdout.take()?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let r = stdout
                .take(PROBE_MAX_BYTES as u64 + 1)
                .read_to_end(&mut buf);
            let _ = tx.send(r.map(|_| buf));
        });
        let out = rx.recv_timeout(timeout).ok().and_then(Result::ok);
        let exited = loop {
            match child.try_wait() {
                Ok(Some(_)) => break true,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => break false,
            }
        };
        if !exited || out.is_none() {
            // The group is ours (setsid: pgid == pid): the shell and what it started.
            let pid = rustix::process::Pid::from_child(&child);
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        out.filter(|b| b.len() <= PROBE_MAX_BYTES)
    }
}

/// Where and how the probe result is cached.
#[derive(Debug, Clone)]
pub struct CacheSpec {
    /// The checked runtime folder (`Dirs::runtime_dir`).
    pub runtime_dir: PathBuf,
    pub ttl: Duration,
    pub owner: Owner,
}

/// The capture of one run (1.x `LoginShellEnvironment`).
pub struct LoginShellEnv<'r> {
    dirs: XdgDirs,
    runner: &'r dyn ShellRunner,
    timeout: Duration,
    cache: Option<CacheSpec>,
    passwd: PathBuf,
    now: fn() -> SystemTime,
    captured: OnceLock<BTreeMap<String, String>>,
}

impl std::fmt::Debug for LoginShellEnv<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginShellEnv").finish_non_exhaustive()
    }
}

fn clean(v: Option<&OsStr>) -> Option<String> {
    let v = v?.to_str()?.trim();
    (!v.is_empty()).then(|| v.to_owned())
}

fn is_executable_file(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
        && rustix::fs::access(p, rustix::fs::Access::EXEC_OK).is_ok()
}

/// mtime (s, ns) and size of `p`, following links; None when missing.
fn stamp(p: &Path) -> Value {
    match std::fs::metadata(p) {
        Ok(m) => {
            let t = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .unwrap_or_default();
            json!([t.as_secs(), t.subsec_nanos(), m.len()])
        }
        Err(_) => Value::Null,
    }
}

impl<'r> LoginShellEnv<'r> {
    /// `dirs` holds the process environment; `cache` None = no cache.
    pub fn new(dirs: XdgDirs, runner: &'r dyn ShellRunner, cache: Option<CacheSpec>) -> Self {
        Self {
            dirs,
            runner,
            timeout: PROBE_TIMEOUT,
            cache,
            passwd: PathBuf::from("/etc/passwd"),
            now: SystemTime::now,
            captured: OnceLock::new(),
        }
    }

    /// From this process: its environment, `StdShellRunner`, the cache in the runtime
    /// folder when that folder is private (else no cache).
    pub fn from_process(runner: &'r dyn ShellRunner) -> Self {
        let dirs = XdgDirs::from_env();
        let cache = dirs.runtime_dir().ok().map(|runtime_dir| CacheSpec {
            runtime_dir,
            ttl: CACHE_TTL,
            owner: Owner::current(),
        });
        Self::new(dirs, runner, cache)
    }

    pub fn with_passwd(mut self, p: PathBuf) -> Self {
        self.passwd = p;
        self
    }

    pub fn with_clock(mut self, now: fn() -> SystemTime) -> Self {
        self.now = now;
        self
    }

    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }

    /// 1.x `value`: the process value (stripped), else the captured one; only for
    /// `SUPPORTED_NAMES`.
    pub fn value(&self, name: &str) -> Option<String> {
        if !SUPPORTED_NAMES.contains(&name) {
            return None;
        }
        clean(self.dirs.var(name)).or_else(|| self.captured().get(name).cloned())
    }

    /// 1.x `snapshot`.
    pub fn snapshot(&self) -> BTreeMap<String, String> {
        SUPPORTED_NAMES
            .iter()
            .filter_map(|n| self.value(n).map(|v| ((*n).to_owned(), v)))
            .collect()
    }

    /// 1.x `search_path`: the process PATH, then the login shell's, entries deduplicated.
    pub fn search_path(&self) -> String {
        let direct = clean(self.dirs.var("PATH"));
        let captured = self.captured().get("PATH").cloned();
        let mut entries: Vec<String> = Vec::new();
        for v in [direct, captured].into_iter().flatten() {
            for e in v.split(':') {
                if !e.is_empty() && !entries.iter().any(|x| x == e) {
                    entries.push(e.to_owned());
                }
            }
        }
        entries.join(":")
    }

    /// The home folder the probe and the rc files use.
    pub fn home(&self) -> Option<PathBuf> {
        self.dirs.home().ok()
    }

    /// 1.x `_shell`: `$SHELL` when an executable file, else the passwd shell, else /bin/sh.
    pub fn shell(&self) -> PathBuf {
        if let Some(s) = clean(self.dirs.var("SHELL")).map(PathBuf::from)
            && is_executable_file(&s)
        {
            return s;
        }
        if let Some(s) = crate::storage::passwd_field(&self.passwd, Owner::current().0, 6)
            && is_executable_file(&s)
        {
            return s;
        }
        PathBuf::from("/bin/sh")
    }

    /// The shell start files whose mtime keys the cache (every common login shell).
    pub fn rc_files(&self) -> Vec<PathBuf> {
        let mut v = Vec::new();
        if let Some(h) = self.home() {
            for n in [
                ".profile",
                ".bash_profile",
                ".bash_login",
                ".bashrc",
                ".zshenv",
                ".zprofile",
                ".zshrc",
                ".zlogin",
            ] {
                v.push(h.join(n));
            }
        }
        if let Some(z) = clean(self.dirs.var("ZDOTDIR")).map(PathBuf::from)
            && z.is_absolute()
        {
            for n in [".zshenv", ".zprofile", ".zshrc", ".zlogin"] {
                v.push(z.join(n));
            }
        }
        if let Ok(c) = self.dirs.config_home() {
            v.push(c.join("fish/config.fish"));
            v.push(c.join("fish/conf.d"));
        }
        for s in [
            "/etc/profile",
            "/etc/profile.d",
            "/etc/environment",
            "/etc/bash.bashrc",
            "/etc/zsh/zshenv",
            "/etc/zsh/zprofile",
            "/etc/zsh/zshrc",
            "/etc/zsh/zlogin",
            "/etc/zshenv",
            "/etc/zprofile",
            "/etc/fish/config.fish",
            "/etc/fish/conf.d",
        ] {
            v.push(PathBuf::from(s));
        }
        v
    }

    fn cache_key(&self, shell: &Path) -> Value {
        let rc: Vec<Value> = self
            .rc_files()
            .iter()
            .map(|p| json!([p.to_string_lossy(), stamp(p)]))
            .collect();
        json!({
            "shell": shell.to_string_lossy(),
            "home": self.home().map(|h| h.to_string_lossy().into_owned()),
            "rc": rc,
        })
    }

    fn captured(&self) -> &BTreeMap<String, String> {
        self.captured.get_or_init(|| self.capture())
    }

    fn cache_dir(&self, access: Access) -> Option<PrivateDir> {
        let spec = self.cache.as_ref()?;
        PrivateDir::open(&spec.runtime_dir, &[APP_DIR], access, spec.owner)
            .ok()
            .flatten()
    }

    fn now_secs(&self) -> u64 {
        (self.now)()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    /// The cached values when the cache is ours, whole, of this key and fresh.
    fn cached(&self, key: &Value) -> Option<BTreeMap<String, String>> {
        let ttl = self.cache.as_ref()?.ttl.as_secs();
        let bytes = self
            .cache_dir(Access::Read)?
            .read(CACHE_FILE, CACHE_MAX_BYTES)
            .ok()??;
        let limits = Limits {
            max_bytes: CACHE_MAX_BYTES as usize,
            max_depth: 8,
        };
        let doc = crate::json::parse(&bytes, limits, Top::Object).ok()?;
        if doc.get("v") != Some(&json!(1)) || doc.get("key") != Some(key) {
            return None;
        }
        let at = doc.get("at")?.as_u64()?;
        let now = self.now_secs();
        if at > now || now - at >= ttl {
            return None;
        }
        let mut out = BTreeMap::new();
        for (k, v) in doc.get("values")?.as_object()? {
            let v = v.as_str()?;
            // The same filter as the probe: an edited cache gains nothing.
            if !SUPPORTED_NAMES.contains(&k.as_str())
                || v.trim().is_empty()
                || v.trim() != v
                || v.contains('\u{fffd}')
            {
                return None;
            }
            out.insert(k.clone(), v.to_owned());
        }
        Some(out)
    }

    fn store(&self, key: &Value, values: &BTreeMap<String, String>) {
        let Some(dir) = self.cache_dir(Access::Write) else {
            return;
        };
        let doc = json!({"v": 1, "key": key, "at": self.now_secs(), "values": values});
        if let Ok(bytes) = serde_json::to_vec(&doc) {
            // A refusal (symlink, foreign file, ...) only means: no cache this time.
            let _ = dir.write(CACHE_FILE, &bytes, Expect::Any);
        }
    }

    fn capture(&self) -> BTreeMap<String, String> {
        let shell = self.shell();
        let key = self.cache_key(&shell);
        if let Some(hit) = self.cached(&key) {
            return hit;
        }
        let Some(values) = self.probe(&shell) else {
            // Failed or timed out: nothing for this run, and nothing cached.
            return BTreeMap::new();
        };
        if self.cache.is_some() {
            self.store(&key, &values);
        }
        values
    }

    /// The captured values; `None` when the probe did not really run.
    fn probe(&self, shell: &Path) -> Option<BTreeMap<String, String>> {
        let mut env: Vec<(OsString, OsString)> = Vec::new();
        for k in ["HOME", "USER", "LOGNAME", "SHELL", "TERM"] {
            if let Some(v) = self.dirs.var(k).filter(|v| !v.is_empty()) {
                env.push((k.into(), v.to_os_string()));
            }
        }
        let has = |env: &[(OsString, OsString)], k: &str| env.iter().any(|(n, _)| n == k);
        if !has(&env, "HOME")
            && let Some(h) = self.home()
        {
            env.push(("HOME".into(), h.into_os_string()));
        }
        if !has(&env, "SHELL") {
            env.push(("SHELL".into(), shell.as_os_str().to_os_string()));
        }
        if !has(&env, "TERM") {
            env.push(("TERM".into(), "dumb".into()));
        }
        env.push(("PATH".into(), "/usr/local/bin:/usr/bin:/bin".into()));
        let env = child_env(env);
        let cmd = capture_command();
        let out = self
            .runner
            .run(shell, &["-ilc", &cmd], &env, self.timeout)?;
        parse_framed(&String::from_utf8_lossy(&out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::scratch;
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn child_env_drops_only_hearthwire_variables() {
        let vars = [
            ("HEARTHWIRE_FRONTEND", "app"),
            ("HEARTHWIRE_RUN", "1"),
            ("HEARTHWIRE_", "x"),
            ("PATH", "/usr/bin"),
            ("hearthwire_lower", "kept"),
            ("XHEARTHWIRE_Y", "kept"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let out = child_env(vars);
        let names: Vec<_> = out.iter().map(|(k, _)| k.to_str().unwrap()).collect();
        assert_eq!(names, ["PATH", "hearthwire_lower", "XHEARTHWIRE_Y"]);
    }

    /// The real spawn path: exactly the given env, minus HEARTHWIRE_*, nothing inherited.
    #[test]
    fn std_runner_passes_exactly_the_child_env() {
        let env = [
            ("HEARTHWIRE_APPLET", "secret-applet"),
            ("ONLY_THIS", "1"),
            ("PATH", "/usr/bin:/bin"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let out = StdShellRunner
            .run(
                Path::new("/bin/sh"),
                &["-c", "env"],
                &env,
                Duration::from_secs(5),
            )
            .unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("ONLY_THIS=1"), "{text}");
        assert!(!text.contains("HEARTHWIRE_"), "{text}");
        assert!(!text.contains("CARGO"), "inherited the parent env: {text}");
    }

    #[test]
    fn std_runner_kills_at_the_timeout() {
        let s = crate::storage::tests::scratch("env-kill");
        let pidfile = s.join("pgid");
        let t0 = Instant::now();
        let script = format!("echo $$ > '{}'; sleep 30 & sleep 30", pidfile.display());
        let out = StdShellRunner.run(
            Path::new("/bin/sh"),
            &["-c", &script],
            &[("PATH".into(), "/usr/bin:/bin".into())],
            Duration::from_millis(300),
        );
        assert!(out.is_none());
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
        // The whole group is gone (the background `sleep` too): no leftover process.
        let pgid: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let pgid = rustix::process::Pid::from_raw(pgid).unwrap();
        let gone = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            rustix::process::test_kill_process_group(pgid).is_err()
        });
        assert!(gone, "the probe left processes behind");
        // stdin is closed: a shell reading it sees EOF at once.
        let out = StdShellRunner
            .run(
                Path::new("/bin/sh"),
                &["-c", "read x; echo got:$?"],
                &[("PATH".into(), "/usr/bin:/bin".into())],
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(out, b"got:1\n");
    }

    #[test]
    fn parse_matches_1x() {
        let out = "startup noise\n__HEARTHWIRE_ENV_BEGIN__\n__HEARTHWIRE_ENV_VAR__CLAUDE_CONFIG_DIR\n/profiles/work\n__HEARTHWIRE_ENV_VAR__CODEX_HOME\n/profiles/codex\n__HEARTHWIRE_ENV_VAR__PATH\n/login/bin:/process/bin\n__HEARTHWIRE_ENV_END__\nmore noise";
        let v = parse_capture(out);
        assert_eq!(v["CLAUDE_CONFIG_DIR"], "/profiles/work");
        assert_eq!(v["CODEX_HOME"], "/profiles/codex");
        assert_eq!(v["PATH"], "/login/bin:/process/bin");
        assert_eq!(v.len(), 3);
        // No end marker, no begin marker: nothing.
        assert!(
            parse_capture("__HEARTHWIRE_ENV_BEGIN__\n__HEARTHWIRE_ENV_VAR__PATH\n/x\n").is_empty()
        );
        assert!(parse_capture("__HEARTHWIRE_ENV_VAR__PATH\n/x\n__HEARTHWIRE_ENV_END__").is_empty());
        // A partial line before the end marker (prompt escapes) is dropped; invalid UTF-8
        // (U+FFFD after lossy decoding) and unsupported names are dropped.
        let v = parse_capture(
            "__HEARTHWIRE_ENV_BEGIN__\n__HEARTHWIRE_ENV_VAR__PATH\n/a\n__HEARTHWIRE_ENV_VAR__CODEX_HOME\nbad\u{fffd}\n__HEARTHWIRE_ENV_VAR__AWS_SECRET_ACCESS_KEY\nfixture-secret\n\x1b]0;prompt__HEARTHWIRE_ENV_END__",
        );
        assert_eq!(v.len(), 1);
        assert_eq!(v["PATH"], "/a");
        assert!(capture_command().starts_with("echo __HEARTHWIRE_ENV_BEGIN__; echo __HEARTHWIRE_ENV_VAR__CLAUDE_CONFIG_DIR; printenv CLAUDE_CONFIG_DIR"));
    }

    /// 037c (plan M): the login shell's `GROK_HOME` and `XDG_STATE_HOME` are captured
    /// (Grok's env account, Omarchy's registry), after the 1.x six; the probe asks for
    /// them, and still for nothing else.
    #[test]
    fn the_037c_names_are_captured() {
        let out = "__HEARTHWIRE_ENV_BEGIN__\n__HEARTHWIRE_ENV_VAR__GROK_HOME\n/profiles/grok\n__HEARTHWIRE_ENV_VAR__XDG_STATE_HOME\n/state\n__HEARTHWIRE_ENV_VAR__GROK_API_KEY\nfixture-secret\n__HEARTHWIRE_ENV_END__\n";
        let v = parse_capture(out);
        assert_eq!(v["GROK_HOME"], "/profiles/grok");
        assert_eq!(v["XDG_STATE_HOME"], "/state");
        assert_eq!(v.len(), 2);
        let cmd = capture_command();
        assert!(cmd.contains("printenv GROK_HOME;") || cmd.ends_with("printenv GROK_HOME"));
        assert!(cmd.contains("printenv XDG_STATE_HOME"));
        assert_eq!(
            SUPPORTED_NAMES,
            [
                "CLAUDE_CONFIG_DIR",
                "CODEX_HOME",
                "XDG_CACHE_HOME",
                "XDG_CONFIG_HOME",
                "XDG_DATA_HOME",
                "PATH",
                "GROK_HOME",
                "XDG_STATE_HOME",
            ]
        );
    }

    /// 1.x test_parse_tolerates_noise_and_filters_values.
    #[test]
    fn parse_tolerates_noise_and_filters_values() {
        let out = "\x1b]0;title\x07welcome banner\n\x1b[0m__HEARTHWIRE_ENV_BEGIN__\n__HEARTHWIRE_ENV_VAR__CLAUDE_CONFIG_DIR\n__HEARTHWIRE_ENV_VAR__CODEX_HOME\n/profiles/codex\n__HEARTHWIRE_ENV_VAR__AWS_SECRET_ACCESS_KEY\nmust-not-be-read\n__HEARTHWIRE_ENV_VAR__XDG_DATA_HOME\n/broken/\u{fffd}/path\n__HEARTHWIRE_ENV_VAR__PATH\n/login/bin\n\x1b[0m__HEARTHWIRE_ENV_END__\ngoodbye noise\n";
        let v = parse_capture(out);
        let want: BTreeMap<String, String> =
            [("CODEX_HOME", "/profiles/codex"), ("PATH", "/login/bin")]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .into();
        assert_eq!(v, want);
    }

    /// 1.x test_capture_command_is_shell_agnostic_and_allow_listed.
    #[test]
    fn capture_command_is_shell_agnostic_and_allow_listed() {
        let c = capture_command();
        for bad in ["for ", " do ", "$(", "`", "\\0", "\0", "|", ">", "<", "&"] {
            assert!(!c.contains(bad), "{bad:?} in {c}");
        }
        let mut printed = Vec::new();
        for st in c.split(';').map(str::trim) {
            if let Some(n) = st.strip_prefix("printenv ") {
                assert!(SUPPORTED_NAMES.contains(&n));
                printed.push(n);
            } else {
                assert!(
                    st == format!("echo {BEGIN_MARKER}")
                        || st == format!("echo {END_MARKER}")
                        || SUPPORTED_NAMES
                            .iter()
                            .any(|n| st == format!("echo {VAR_MARKER}{n}")),
                    "{st}"
                );
            }
        }
        assert_eq!(printed, SUPPORTED_NAMES);
        assert!(c.ends_with(&format!("echo {END_MARKER}")));
    }

    /// 1.x test_real_login_shell_capture: each installed shell, a scratch HOME.
    #[test]
    fn real_login_shell_capture() {
        check_real_shells(&["sh", "bash", "zsh", "fish"]);
    }

    /// Runs the real probe for each installed shell of `names` (scratch HOME) and asserts
    /// the value set in its start file is captured.
    fn check_real_shells(names: &[&str]) {
        let cases = [
            ("sh", ".profile", "export CODEX_HOME=/t/sh\n"),
            ("bash", ".bash_profile", "export CODEX_HOME=/t/bash\n"),
            ("zsh", ".zshrc", "export CODEX_HOME=/t/zsh\n"),
            (
                "fish",
                ".config/fish/config.fish",
                "if status is-interactive\n    set -gx CODEX_HOME /t/fish\nend\n",
            ),
        ];
        for (name, rel, content) in cases {
            if !names.contains(&name) {
                continue;
            }
            let Some(shell) = ["/usr/bin", "/bin"]
                .iter()
                .map(|d| Path::new(d).join(name))
                .find(|p| p.is_file())
            else {
                continue;
            };
            let home = scratch(&format!("shell-{name}"));
            let f = home.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, content).unwrap();
            let vars = [
                ("HOME", home.to_str().unwrap()),
                ("SHELL", shell.to_str().unwrap()),
            ]
            .map(|(k, v)| (OsString::from(k), OsString::from(v)));
            let e = LoginShellEnv::new(
                XdgDirs::from_vars(vars, Owner::current()),
                &StdShellRunner,
                None,
            )
            .with_timeout(Duration::from_secs(10));
            assert_eq!(
                e.value("CODEX_HOME").as_deref(),
                Some(&*format!("/t/{name}")),
                "{name}"
            );
            assert_eq!(e.value("CLAUDE_CONFIG_DIR"), None, "{name}");
        }
    }

    const TTY_CHILD: &str = "HW_CORE_TEST_TTY_CHILD";

    /// The child side of `the_probe_works_under_a_controlling_terminal` (only with
    /// `HW_CORE_TEST_TTY_CHILD` set, run by `script` on a new pty).
    #[test]
    fn tty_child_role() {
        if std::env::var_os(TTY_CHILD).is_none() {
            return;
        }
        // Precondition: this process really has a controlling terminal.
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let rest: Vec<&str> = stat
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .collect();
        assert_ne!(rest[4], "0", "precondition: no controlling tty");
        let t0 = Instant::now();
        check_real_shells(&["bash", "zsh"]);
        println!("TTY-CHILD-OK {:?}", t0.elapsed());
    }

    /// Review H1 (regression): under a controlling terminal, `bash -ilc` / `zsh -ilc` in
    /// the caller's session stop on SIGTTIN until the timeout. The probe runs in its own
    /// session, so they finish at once. The test re-runs itself under `script` (a new pty
    /// as the controlling terminal); it is skipped only when `script` is not installed.
    #[test]
    fn the_probe_works_under_a_controlling_terminal() {
        let Some(script) = ["/usr/bin/script", "/bin/script"]
            .iter()
            .map(Path::new)
            .find(|p| p.is_file())
        else {
            eprintln!("skipped: script(1) is not installed");
            return;
        };
        let exe = std::env::current_exe().unwrap();
        let inner = format!(
            "'{}' --exact env::tests::tty_child_role --nocapture --test-threads=1",
            exe.display()
        );
        let t0 = Instant::now();
        let out = Command::new(script)
            .args(["-qec", &inner, "/dev/null"])
            .env(TTY_CHILD, "1")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("TTY-CHILD-OK"),
            "under a pty: {text} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(t0.elapsed() < Duration::from_secs(8), "{:?}", t0.elapsed());
    }

    /// The probe's shell leads its own session and has no controlling terminal.
    #[test]
    fn the_shell_runs_in_its_own_session() {
        let out = StdShellRunner
            .run(
                Path::new("/bin/sh"),
                &["-c", "echo $$; exec cat /proc/self/stat"],
                &[("PATH".into(), "/usr/bin:/bin".into())],
                Duration::from_secs(5),
            )
            .unwrap();
        let text = String::from_utf8(out).unwrap();
        let (pid, stat) = text.split_once('\n').unwrap();
        let rest: Vec<&str> = stat
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .collect();
        // After "comm)": state ppid pgrp session tty_nr.
        assert_eq!(rest[2], pid, "not its own process group");
        assert_eq!(rest[3], pid, "not its own session");
        assert_eq!(rest[4], "0", "has a controlling terminal");
    }

    /// Review M1: a failed, timed-out or unframed probe is never cached; the next run
    /// probes again.
    #[test]
    fn a_failed_probe_is_never_cached() {
        struct Fails(Cell<u32>);
        impl ShellRunner for Fails {
            fn run(
                &self,
                _: &Path,
                _: &[&str],
                _: &[(OsString, OsString)],
                _: Duration,
            ) -> Option<Vec<u8>> {
                self.0.set(self.0.get() + 1);
                None
            }
        }
        let w = world("env-nocache");
        let fails = Fails(Cell::new(0));
        assert_eq!(env_for(&w, &fails, Owner::current()).search_path(), "");
        assert_eq!(fails.0.get(), 1);
        assert!(!cache_path(&w).exists(), "a failed probe was cached");
        // Output without both markers (cut off, a shell that printed nothing).
        for out in [
            "",
            "__HEARTHWIRE_ENV_BEGIN__\n__HEARTHWIRE_ENV_VAR__PATH\n/x\n",
        ] {
            let f = Fake::new(out);
            assert_eq!(env_for(&w, &f, Owner::current()).search_path(), "");
            assert!(!cache_path(&w).exists(), "an unframed probe was cached");
        }
        // The next run probes again and caches its real answer.
        let fake = Fake::new(&shell_output("/a/bin"));
        assert_eq!(env_for(&w, &fake, Owner::current()).search_path(), "/a/bin");
        assert_eq!(fake.runs.get(), 1);
        assert!(cache_path(&w).exists());
        // A framed probe with no values is a real answer: cached (an empty login env).
        let w2 = world("env-empty");
        let f = Fake::new("__HEARTHWIRE_ENV_BEGIN__\n__HEARTHWIRE_ENV_END__\n");
        env_for(&w2, &f, Owner::current()).search_path();
        assert!(cache_path(&w2).exists());
    }

    /// A failing probe (no shell, timeout) yields no values (1.x test_capture_failures).
    #[test]
    fn a_failed_probe_yields_nothing() {
        struct Fails;
        impl ShellRunner for Fails {
            fn run(
                &self,
                _: &Path,
                _: &[&str],
                _: &[(OsString, OsString)],
                _: Duration,
            ) -> Option<Vec<u8>> {
                None
            }
        }
        let vars = [("SHELL", "/bin/sh"), ("HOME", "/nonexistent-home")]
            .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let e = LoginShellEnv::new(XdgDirs::from_vars(vars, Owner::current()), &Fails, None);
        assert_eq!(e.value("CODEX_HOME"), None);
        assert_eq!(e.search_path(), "");
        let missing = StdShellRunner.run(
            Path::new("/nonexistent/shell"),
            &["-ilc", "true"],
            &[],
            Duration::from_secs(1),
        );
        assert!(missing.is_none());
    }

    /// A fake shell: counts its runs and prints `output`.
    struct Fake {
        runs: Cell<u32>,
        output: RefCell<String>,
        env_seen: RefCell<Vec<(OsString, OsString)>>,
    }
    impl Fake {
        fn new(output: &str) -> Self {
            Self {
                runs: Cell::new(0),
                output: RefCell::new(output.to_owned()),
                env_seen: RefCell::new(Vec::new()),
            }
        }
    }
    impl ShellRunner for Fake {
        fn run(
            &self,
            _: &Path,
            args: &[&str],
            env: &[(OsString, OsString)],
            _: Duration,
        ) -> Option<Vec<u8>> {
            assert_eq!(args[0], "-ilc");
            self.runs.set(self.runs.get() + 1);
            *self.env_seen.borrow_mut() = env.to_vec();
            Some(self.output.borrow().clone().into_bytes())
        }
    }

    const SECRET_VALUE: &str = "ghp_fixtureTokenValue0123456789abcdef";

    fn shell_output(path: &str) -> String {
        format!(
            "__HEARTHWIRE_ENV_BEGIN__\n__HEARTHWIRE_ENV_VAR__PATH\n{path}\n__HEARTHWIRE_ENV_VAR__GITHUB_TOKEN\n{SECRET_VALUE}\n__HEARTHWIRE_ENV_END__\n"
        )
    }

    struct World {
        root: PathBuf,
        home: PathBuf,
        rt: PathBuf,
    }

    fn world(tag: &str) -> World {
        let root = scratch(tag);
        let home = root.join("home");
        let rt = root.join("rt");
        std::fs::create_dir(&home).unwrap();
        std::fs::create_dir(&rt).unwrap();
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(home.join(".profile"), b"# rc\n").unwrap();
        World { root, home, rt }
    }

    fn env_for<'r>(w: &World, runner: &'r dyn ShellRunner, owner: Owner) -> LoginShellEnv<'r> {
        let vars = [
            ("HOME", w.home.to_str().unwrap()),
            ("SHELL", "/bin/sh"),
            ("XDG_CONFIG_HOME", w.root.join("cfg").to_str().unwrap()),
            ("XDG_RUNTIME_DIR", w.rt.to_str().unwrap()),
            ("HEARTHWIRE_FRONTEND", "app"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let dirs = XdgDirs::from_vars(vars, Owner::current());
        let cache = CacheSpec {
            runtime_dir: w.rt.clone(),
            ttl: Duration::from_secs(600),
            owner,
        };
        LoginShellEnv::new(dirs, runner, Some(cache)).with_passwd(w.root.join("no-passwd"))
    }

    fn cache_path(w: &World) -> PathBuf {
        w.rt.join(APP_DIR).join(CACHE_FILE)
    }

    #[test]
    fn process_values_win_and_the_probe_runs_once() {
        let w = world("env-once");
        let fake = Fake::new(&shell_output("/login/bin:/process/bin"));
        let vars = [
            ("PATH", "/process/bin"),
            ("SHELL", "/bin/sh"),
            ("HOME", w.home.to_str().unwrap()),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let e = LoginShellEnv::new(XdgDirs::from_vars(vars, Owner::current()), &fake, None);
        assert_eq!(e.value("PATH").as_deref(), Some("/process/bin"));
        assert_eq!(fake.runs.get(), 0);
        assert_eq!(e.search_path(), "/process/bin:/login/bin");
        assert_eq!(e.value("CODEX_HOME"), None);
        assert_eq!(e.value("GITHUB_TOKEN"), None);
        assert_eq!(fake.runs.get(), 1);
        assert!(!cache_path(&w).exists(), "no cache spec, no cache");
        // The probe's own env: HOME/SHELL from ours, TERM=dumb, a fixed PATH, nothing else.
        let seen = fake.env_seen.borrow();
        let names: Vec<_> = seen.iter().map(|(k, _)| k.to_str().unwrap()).collect();
        assert_eq!(names, ["HOME", "SHELL", "TERM", "PATH"]);
    }

    #[test]
    fn cache_hit_and_no_secret_in_the_cache() {
        let w = world("env-hit");
        let fake = Fake::new(&shell_output("/a/bin"));
        let e = env_for(&w, &fake, Owner::current());
        assert_eq!(e.search_path(), "/a/bin");
        assert_eq!(fake.runs.get(), 1);
        let bytes = std::fs::read(cache_path(&w)).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains(SECRET_VALUE), "secret in the cache");
        assert!(!text.contains("GITHUB_TOKEN"));
        let m = std::fs::metadata(cache_path(&w)).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o600);
        // A second run with the same key: no probe.
        let fake2 = Fake::new(&shell_output("/other"));
        let e2 = env_for(&w, &fake2, Owner::current());
        assert_eq!(e2.search_path(), "/a/bin");
        assert_eq!(fake2.runs.get(), 0, "cache not used");
    }

    #[test]
    fn cache_miss_on_an_rc_mtime_change() {
        let w = world("env-mtime");
        let fake = Fake::new(&shell_output("/a/bin"));
        env_for(&w, &fake, Owner::current()).search_path();
        let f = std::fs::File::options()
            .write(true)
            .open(w.home.join(".profile"))
            .unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        drop(f);
        let fake2 = Fake::new(&shell_output("/b/bin"));
        assert_eq!(
            env_for(&w, &fake2, Owner::current()).search_path(),
            "/b/bin"
        );
        assert_eq!(fake2.runs.get(), 1);
        // A new rc file appearing changes the key too.
        std::fs::write(w.home.join(".zshrc"), b"").unwrap();
        let fake3 = Fake::new(&shell_output("/c/bin"));
        assert_eq!(
            env_for(&w, &fake3, Owner::current()).search_path(),
            "/c/bin"
        );
        assert_eq!(fake3.runs.get(), 1);
    }

    fn later() -> SystemTime {
        SystemTime::now() + Duration::from_secs(601)
    }
    fn earlier() -> SystemTime {
        SystemTime::now() - Duration::from_secs(3600)
    }

    #[test]
    fn cache_miss_on_ttl_expiry_and_on_a_future_stamp() {
        let w = world("env-ttl");
        let fake = Fake::new(&shell_output("/a/bin"));
        env_for(&w, &fake, Owner::current()).search_path();
        let fake2 = Fake::new(&shell_output("/b/bin"));
        let e = env_for(&w, &fake2, Owner::current()).with_clock(later);
        assert_eq!(e.search_path(), "/b/bin");
        assert_eq!(fake2.runs.get(), 1, "expired cache used");
        // The cache now says "written in 601 s"; a clock before that is refused too.
        let fake3 = Fake::new(&shell_output("/c/bin"));
        let e = env_for(&w, &fake3, Owner::current()).with_clock(earlier);
        assert_eq!(e.search_path(), "/c/bin");
        assert_eq!(fake3.runs.get(), 1);
    }

    #[test]
    fn corrupt_or_edited_cache_is_ignored_and_replaced() {
        let w = world("env-corrupt");
        let fake = Fake::new(&shell_output("/a/bin"));
        env_for(&w, &fake, Owner::current()).search_path();
        let good = std::fs::read_to_string(cache_path(&w)).unwrap();
        for bad in [
            "not json".to_owned(),
            good.replace("\"v\":1", "\"v\":2"),
            good.replace("\"values\":{", "\"values\":{\"GITHUB_TOKEN\":\"x\","),
            good.replace("/a/bin", "/a/bin\u{fffd}"),
            good.clone() + " trailing",
            good.replacen('{', "{\"v\":1,", 1),
        ] {
            std::fs::write(cache_path(&w), &bad).unwrap();
            let f = Fake::new(&shell_output("/new/bin"));
            assert_eq!(
                env_for(&w, &f, Owner::current()).search_path(),
                "/new/bin",
                "{bad}"
            );
            assert_eq!(f.runs.get(), 1);
            let now = std::fs::read_to_string(cache_path(&w)).unwrap();
            assert!(now.contains("/new/bin"), "not replaced");
        }
    }

    #[test]
    fn foreign_linked_or_open_cache_is_ignored() {
        let w = world("env-foreign");
        let fake = Fake::new(&shell_output("/a/bin"));
        env_for(&w, &fake, Owner::current()).search_path();
        // As another uid sees it: not ours, so ignored (and not written).
        let other = Owner(Owner::current().0.wrapping_add(1));
        let f = Fake::new(&shell_output("/b/bin"));
        assert_eq!(env_for(&w, &f, other).search_path(), "/b/bin");
        assert_eq!(f.runs.get(), 1);
        assert!(
            std::fs::read_to_string(cache_path(&w))
                .unwrap()
                .contains("/a/bin")
        );
        // Writable by others: ignored, then replaced by a fresh 0600 file (decision 2).
        std::fs::set_permissions(cache_path(&w), std::fs::Permissions::from_mode(0o666)).unwrap();
        let f = Fake::new(&shell_output("/c/bin"));
        assert_eq!(env_for(&w, &f, Owner::current()).search_path(), "/c/bin");
        assert_eq!(f.runs.get(), 1);
        let m = std::fs::metadata(cache_path(&w)).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o600);
        assert!(
            std::fs::read_to_string(cache_path(&w))
                .unwrap()
                .contains("/c/bin")
        );
        // A symlink at the cache: never followed, never written through.
        std::fs::remove_file(cache_path(&w)).unwrap();
        let target = w.root.join("planted.json");
        std::fs::write(&target, b"{}").unwrap();
        std::os::unix::fs::symlink(&target, cache_path(&w)).unwrap();
        let f = Fake::new(&shell_output("/d/bin"));
        assert_eq!(env_for(&w, &f, Owner::current()).search_path(), "/d/bin");
        assert_eq!(std::fs::read(&target).unwrap(), b"{}");
    }

    #[test]
    fn shell_choice() {
        let w = world("env-shell");
        let fake = Fake::new("");
        let mk = |shell: &str, passwd: &Path| {
            let vars = [("SHELL", shell), ("HOME", w.home.to_str().unwrap())]
                .map(|(k, v)| (OsString::from(k), OsString::from(v)));
            LoginShellEnv::new(XdgDirs::from_vars(vars, Owner::current()), &fake, None)
                .with_passwd(passwd.to_path_buf())
        };
        let none = w.root.join("none");
        assert_eq!(mk("/bin/sh", &none).shell(), Path::new("/bin/sh"));
        let not_exec = w.root.join("not-exec");
        std::fs::write(&not_exec, b"").unwrap();
        let pw = w.root.join("passwd");
        std::fs::write(&pw, format!("u:x:{}:1::/h:/bin/sh\n", Owner::current().0)).unwrap();
        assert_eq!(
            mk(not_exec.to_str().unwrap(), &pw).shell(),
            Path::new("/bin/sh")
        );
        assert_eq!(mk("relative-sh", &none).shell(), Path::new("/bin/sh"));
        // Review L4: the passwd shell (an executable that is not /bin/sh) is chosen when
        // $SHELL is unusable, and only when it is executable.
        let pw_shell = w.root.join("pw-shell");
        std::fs::write(&pw_shell, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&pw_shell, std::fs::Permissions::from_mode(0o700)).unwrap();
        let pw2 = w.root.join("passwd2");
        std::fs::write(
            &pw2,
            format!("u:x:{}:1::/h:{}\n", Owner::current().0, pw_shell.display()),
        )
        .unwrap();
        assert_eq!(mk(not_exec.to_str().unwrap(), &pw2).shell(), pw_shell);
        assert_eq!(mk("relative-sh", &pw2).shell(), pw_shell);
        // $SHELL still wins when it is executable.
        assert_eq!(mk("/bin/sh", &pw2).shell(), Path::new("/bin/sh"));
        std::fs::set_permissions(&pw_shell, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            mk(not_exec.to_str().unwrap(), &pw2).shell(),
            Path::new("/bin/sh"),
            "a non-executable passwd shell was chosen"
        );
    }
}
