//! Test helpers: scratch folders, fixture homes and a scripted transport (no network:
//! every request is answered from the script, after the same target rules as hw-net).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use hw_contract::catalog::ProviderId;
use hw_contract::time::Timestamp;
use hw_core::discovery::EnvValues;
use hw_core::keyring::NoKeyring;
use hw_core::lock::MkdirRules;
use hw_core::secret::Secret;
use hw_core::storage::{Owner, XdgDirs};
use hw_core::transport::{
    HostSet, Method, NetError, Reply, Request, Transport, check_request, kept_headers,
};

use crate::ctx::{AccountHome, Context, Memo};

pub fn ts(text: &str) -> Timestamp {
    Timestamp::parse_iso_z(text).expect("a fixture time")
}

pub fn scratch(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("hw-prov-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("home")).unwrap();
    let rt = d.join("rt");
    std::fs::create_dir(&rt).unwrap();
    std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    d
}

/// XDG folders inside a scratch folder: HOME, cache and a private runtime folder.
pub fn dirs_in(s: &Path) -> XdgDirs {
    XdgDirs::from_vars(
        [
            ("HOME", s.join("home")),
            ("XDG_CACHE_HOME", s.join("cache")),
            ("XDG_RUNTIME_DIR", s.join("rt")),
        ]
        .map(|(k, v)| (OsString::from(k), v.into_os_string())),
        Owner::current(),
    )
}

/// A request as the server saw it (test only: header values and the body in clear).
#[derive(Debug, Clone)]
pub struct Seen {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// One scripted answer.
pub enum Answer {
    Reply(u16, Vec<(&'static str, &'static str)>, Vec<u8>),
    Fail(NetError),
}

pub fn json_reply(status: u16, body: &serde_json::Value) -> Answer {
    Answer::Reply(status, vec![], serde_json::to_vec(body).unwrap())
}

/// Runs before a scripted answer (another writer changes a file meanwhile).
pub type Hook = Box<dyn FnMut(&Seen) + Send>;

/// Answers each request, in order, with the next scripted answer for its method and URL
/// (the last repeats); a request with no answer gets `NoFixture`. A hook may run before
/// an answer (a CLI that rewrites the file meanwhile).
#[derive(Default)]
pub struct Script {
    answers: Mutex<Vec<(Method, String, VecDeque<Answer>)>>,
    pub seen: Mutex<Vec<Seen>>,
    pub before: Mutex<Option<Hook>>,
}

impl Script {
    pub fn on(self, method: Method, url: &str, answers: Vec<Answer>) -> Self {
        self.answers
            .lock()
            .unwrap()
            .push((method, url.to_owned(), answers.into()));
        self
    }

    pub fn calls(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    pub fn count(&self, method: Method, url: &str) -> usize {
        self.calls()
            .iter()
            .filter(|s| s.method == method && s.url == url)
            .count()
    }
}

impl Transport for Script {
    fn send(&self, hosts: &HostSet, request: &Request) -> Result<Reply, NetError> {
        let url = check_request(hosts, request)?.request_string();
        let seen = Seen {
            method: request.method,
            url: url.clone(),
            headers: request
                .headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.expose().clone()))
                .collect(),
            body: request
                .body
                .as_ref()
                .map(|b| b.expose().clone())
                .unwrap_or_default(),
        };
        if let Some(h) = self.before.lock().unwrap().as_mut() {
            h(&seen);
        }
        self.seen.lock().unwrap().push(seen);
        let mut all = self.answers.lock().unwrap();
        let Some((_, _, q)) = all
            .iter_mut()
            .find(|(m, u, _)| *m == request.method && *u == url)
        else {
            return Err(NetError::NoFixture);
        };
        let a = if q.len() > 1 { q.pop_front() } else { None };
        let Some(a) = a.as_ref().or(q.front()) else {
            return Err(NetError::NoFixture);
        };
        match a {
            Answer::Fail(e) => Err(*e),
            Answer::Reply(status, headers, body) => {
                if (300..400).contains(status) {
                    return Err(NetError::Redirect(*status));
                }
                Ok(Reply {
                    status: *status,
                    headers: kept_headers(request, headers.iter().copied()),
                    body: Secret::new(body.clone()),
                })
            }
        }
    }
}

/// Fast lock rules for tests.
pub const RULES: MkdirRules = MkdirRules {
    stale: Duration::from_millis(400),
    timeout: Duration::from_millis(600),
    poll: Duration::from_millis(20),
};

pub fn context<'a>(
    transport: &'a Script,
    dirs: &'a XdgDirs,
    now: Timestamp,
    refresh: &[hw_contract::catalog::ProviderId],
) -> Context<'a> {
    Context {
        transport,
        dirs,
        keyring: &NoKeyring,
        now,
        refresh: refresh.to_vec(),
        session_bus: Vec::new(),
        bus_address: None,
        owner: Owner::current(),
        version: "0.0.0",
        search_path: String::new(),
        lock_rules: RULES,
        read_lock_timeout: Duration::from_secs(30),
        memo: Memo::default(),
    }
}

/// Base64url without padding (test only).
pub fn b64(raw: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in raw.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |a, (i, b)| a | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(char::from(A[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

/// An unsigned JWT with `exp` (1.x tests' `_jwt`).
pub fn jwt(exp: i64) -> String {
    format!(
        "{}.{}.",
        b64(br#"{"alg":"none"}"#),
        b64(format!(r#"{{"exp":{exp}}}"#).as_bytes())
    )
}

/// The accounts of `provider` as a run lists them, nothing read ahead.
pub fn accounts(
    provider: ProviderId,
    env: &dyn EnvValues,
    home: Option<&Path>,
) -> Vec<AccountHome> {
    crate::run::listed(
        provider,
        env,
        home,
        Owner::current(),
        crate::registry::REGISTRY_LOCK_WAIT,
        None,
    )
}

/// Runs the test `name` (its full path) alone in a new process of this test binary and
/// returns true; in that process it returns false and the test's body goes on. For a test
/// that looks whether a lock is free: a child another test starts holds every open lock
/// file of this process from its fork to its exec, so the lock looks taken although its
/// owner closed it.
pub fn in_own_process(name: &str) -> bool {
    const INSIDE: &str = "HW_TEST_OWN_PROCESS";
    if std::env::var_os(INSIDE).is_some_and(|v| v == name) {
        return false;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--test-threads=1", "--nocapture"])
        .env(INSIDE, name)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && said.contains("test result: ok. 1 passed"),
        "{name}, alone in its process:\n{said}"
    );
    true
}
