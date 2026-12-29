//! Antigravity tests: a fake `agy` (a `/bin/sh` script using shell builtins only, since
//! its PATH holds nothing else) proves the argv, the environment, the scratch HOME and
//! its links, the stub opener, closed stdin, the cleanup, the sign-in prompt, the opt-in
//! bus and the 5-minute floor; `outcome` and `map` carry the mapping of the recorded
//! answer (vm-agy.md "Signed-in run": its shape, every value replaced here).
use super::*;
use crate::testkit::{Script, context, dirs_in, scratch, ts};
use hw_contract::catalog::ProviderId;
use hw_contract::model::AccountKey;
use hw_contract::num::Number;
use hw_contract::vocab::{AGY_BUS_REFUSED, AGY_BUS_SETTING, Status};
use hw_core::discovery::EnvValues;
use hw_core::secret::Secret;
use hw_core::storage::{Owner, XdgDirs};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

const NOW: &str = "2027-01-15T00:00:00Z";

struct NoEnv;
impl EnvValues for NoEnv {
    fn value(&self, _: &str) -> Option<String> {
        None
    }
    fn search_path(&self) -> String {
        String::new()
    }
}

struct Fx {
    s: PathBuf,
    dirs: XdgDirs,
    home: AccountHome,
    bin: PathBuf,
    rec: PathBuf,
}

/// A HOME with agy's own folder (and a marker file in it), a `bin/` and a record folder.
fn fx(tag: &str) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    let home = crate::testkit::accounts(ProviderId::Antigravity, &NoEnv, Some(&h)).remove(0);
    std::fs::create_dir_all(&home.home).unwrap();
    std::fs::write(home.home.join("marker"), "agy-own-file\n").unwrap();
    let (bin, rec) = (s.join("bin"), s.join("rec"));
    std::fs::create_dir(&bin).unwrap();
    std::fs::create_dir(&rec).unwrap();
    Fx {
        dirs: dirs_in(&s),
        home,
        bin,
        rec,
        s,
    }
}

/// What the fake `agy` finds at `~/.gemini/antigravity-unified-session` (into
/// `rec/session`): `link`, `none`, or `standin <mode>:<size>` (then it writes into it, as
/// an agy might: only the stand-in may change).
fn session_probe(r: &std::path::Display<'_>) -> String {
    format!(
        "m=\"$HOME/.gemini/{UNIFIED_SESSION}\"; \
         if [ -L \"$m\" ]; then printf 'link\\n' > {r}/session; \
         elif [ -f \"$m\" ]; then printf 'standin %s\\n' \"$(/usr/bin/stat -c %a:%s \"$m\")\" > {r}/session; printf 'agy-wrote' >> \"$m\"; \
         elif [ -e \"$m\" ]; then printf 'other\\n' > {r}/session; \
         else printf 'none\\n' > {r}/session; fi"
    )
}

/// The fake `agy`: records what it got (and counts its runs), prints `rec/answer`, exits
/// with `code`.
fn fake(f: &Fx, answer: &str, code: u8) {
    let r = f.rec.display();
    let session = session_probe(&r);
    let script = format!(
        "#!/bin/sh\n\
         printf 'run\\n' >> {r}/runs\n\
         printf '%s\\n' \"$@\" > {r}/argv\n\
         export -p > {r}/env\n\
         pwd > {r}/cwd\n\
         command -v xdg-open > {r}/opener\n\
         for o in xdg-open gio kde-open kde-open5 sensible-browser x-www-browser www-browser; do printf '%s %s\\n' \"$(command -v $o)\" \"$($o https://example.invalid/sign-in 2>&1; echo $?)\"; done > {r}/openers\n\
         IFS= read -r line < \"$HOME/.gemini/antigravity-cli/marker\"; printf '%s\\n' \"$line\" > {r}/marker\n\
         {session}\n\
         if IFS= read -r x; then printf 'open\\n' > {r}/stdin; else printf 'closed\\n' > {r}/stdin; fi\n\
         while IFS= read -r l; do printf '%s\\n' \"$l\"; done < {r}/answer\n\
         exit {code}\n"
    );
    // `read` drops a last line without its newline.
    std::fs::write(f.rec.join("answer"), format!("{answer}\n")).unwrap();
    put(f, &script);
}

fn put(f: &Fx, script: &str) {
    let p = f.bin.join("agy");
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// The four stderr lines of a real not-signed-in `agy` 1.6.0 (vm-agy.md A13, the URL
/// replaced), then the wait for a pasted code (here 60 s, as agy's own). The process that
/// waits is started and recorded before the first line: the run is killed as soon as that
/// line is read, so nothing after it is sure to happen.
fn not_signed_in(f: &Fx, stream: &str) {
    let r = f.rec.display();
    let session = session_probe(&r);
    put(
        f,
        &format!(
            "#!/bin/sh\n\
             printf 'run\\n' >> {r}/runs\n\
             export -p > {r}/env\n\
             {session}\n\
             /usr/bin/sleep 60 & echo $! > {r}/waiter\n\
             printf 'Authentication required. Please visit the URL to log in:\\n' {stream}\n\
             printf '  https://example.invalid/sign-in\\n' {stream}\n\
             printf 'Waiting for authentication (timeout 60s)...\\n' {stream}\n\
             printf 'Or, paste the authorization code here and press Enter:\\n' {stream}\n\
             wait\n"
        ),
    );
}

/// `export -p` (dash: `export N='v'`, bash: `declare -x N="v"`) as name -> value.
fn exported(text: &str) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    for line in text.lines() {
        let Some(rest) = line
            .strip_prefix("export ")
            .or_else(|| line.strip_prefix("declare -x "))
        else {
            continue;
        };
        let (name, value) = rest.split_once('=').unwrap_or((rest, ""));
        let value = value
            .strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            .or_else(|| value.strip_prefix('"').and_then(|v| v.strip_suffix('"')))
            .unwrap_or(value);
        out.insert(name.to_owned(), value.to_owned());
    }
    out
}

fn read(f: &Fx, name: &str) -> String {
    std::fs::read_to_string(f.rec.join(name)).unwrap_or_default()
}

fn runs(f: &Fx) -> usize {
    read(f, "runs").lines().count()
}

fn ctx_for<'a>(f: &'a Fx, t: &'a Script, now: &str) -> Context<'a> {
    let mut ctx = context(t, &f.dirs, ts(now), &[]);
    ctx.search_path = format!("relative/bin:{}", f.bin.display());
    ctx
}

fn run_fx(f: &Fx) -> Reading {
    let t = Script::default();
    let ctx = ctx_for(f, &t, NOW);
    let r = fetch_with(&ctx, &f.home, Duration::from_secs(20));
    assert!(t.calls().is_empty(), "Antigravity made a request itself");
    r
}

fn msg_of(r: &Reading) -> &str {
    r.message.as_ref().map_or("", |m| m.as_str())
}

/// The recorded answer's shape (vm-agy.md "Signed-in run"), every value replaced: fake
/// ids, names and text; only the product name "Gemini" is kept in a group name, since
/// the mapping reads it. A paid account may show the partner models' group too.
fn answer() -> serde_json::Value {
    json!({
        "conversation_id": "fixture-conversation-1",
        "status": "SUCCESS",
        "response": "Fixture text line one.\nFixture text line two.",
        "duration_seconds": 3,
        "num_turns": 1,
        "usage": {"input_tokens": 1, "output_tokens": 2, "thinking_tokens": 0,
                  "cache_read_tokens": 0, "total_tokens": 3},
        "command": {"name": "usage", "data": {
            "description": "Fixture description.",
            "groups": [
                {"name": "Gemini (fixture group)", "description": "Fixture.", "buckets": [
                    {"id": "fixture-bucket-a", "name": "Fixture A", "window": "weekly",
                     "remaining_fraction": 0.81},
                    {"id": "fixture-bucket-b", "name": "Fixture B", "window": "5h",
                     "remaining_fraction": 0.7, "reset_time": "2027-01-15T05:00:00Z"},
                ]},
                {"name": "Partner models (fixture group)", "description": "Fixture.", "buckets": [
                    {"id": "fixture-bucket-c", "name": "Fixture C", "window": "weekly",
                     "remaining_fraction": "0.5"},
                    {"id": "fixture-bucket-d", "name": "Fixture D", "window": "5h",
                     "remaining_fraction": 0.6},
                    {"id": "fixture-bucket-e", "name": "Fixture E", "window": "5h",
                     "remaining_fraction": 0.0},
                    {"id": "fixture-bucket-f", "name": "Fixture F", "window": "daily",
                     "remaining_fraction": 0.1},
                ]},
            ],
        }},
    })
}

fn exited(success: bool, out: &[u8]) -> Ran {
    Ran::Exited {
        success,
        out: Secret::new(out.to_vec()),
        over_cap: false,
    }
}

fn rows(r: &Reading) -> Vec<(MetricId, String, Number)> {
    r.windows
        .iter()
        .map(|w| (w.metric, w.label.as_str().to_owned(), w.used_percent))
        .collect()
}

/// A socket inode at `path`, 0600: bound and closed at once, so nothing listens and nothing
/// can connect. Where `bind` fails (a sandbox that refuses `socket()`, a path that is too
/// long for an address) Python's `os.mknod` makes it: hw-providers has no `rustix`
/// (hw-core's own tests use `mknodat`).
fn socket_at(path: &Path) {
    if let Err(bind) = std::os::unix::net::UnixListener::bind(path) {
        let python = std::process::Command::new("python3")
            .args([
                "-I",
                "-c",
                "import os, stat, sys; os.mknod(sys.argv[1], stat.S_IFSOCK | 0o600)",
            ])
            .arg(path)
            .status();
        assert!(
            python.as_ref().is_ok_and(|s| s.success()),
            "no socket inode: bind: {bind}; python3: {python:?}"
        );
    }
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let ft = std::fs::symlink_metadata(path).unwrap().file_type();
    assert!(std::os::unix::fs::FileTypeExt::is_socket(&ft));
}

/// The whole isolated run (module docs): exact argv, the only environment, cwd = the
/// scratch HOME, the link to agy's own folder read through, `xdg-open` = the stub,
/// stdin closed, no bus and no keyring marker; afterwards the scratch folder is gone and
/// agy's folder is untouched.
#[test]
fn agy_runs_isolated_with_the_fixed_argv_and_environment() {
    let f = fx("agy-run");
    // A keyring marker is there, but without the opt-in there is no stand-in for it.
    std::fs::write(f.s.join("home/.gemini").join(UNIFIED_SESSION), b"").unwrap();
    fake(&f, &answer().to_string(), 0);
    let r = run_fx(&f);
    assert_eq!(r.status, Status::Ok, "{:?}", msg_of(&r));
    assert_eq!(
        read(&f, "argv"),
        "-p\n/usage\n--output-format\njson\n--log-file\n/dev/null\n"
    );
    let env = exported(&read(&f, "env"));
    let names: Vec<&str> = env
        .keys()
        .map(String::as_str)
        .filter(|n| !["PWD", "OLDPWD", "SHLVL", "_"].contains(n))
        .collect();
    assert_eq!(
        names,
        [
            "BROWSER",
            "DBUS_SESSION_BUS_ADDRESS",
            "HOME",
            "PATH",
            "TMPDIR",
            "XDG_CACHE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
        ],
        "{env:?}"
    );
    assert_eq!(env["DBUS_SESSION_BUS_ADDRESS"], "disabled:");
    assert_eq!(read(&f, "session"), "none\n");
    let rt = f.s.join("rt").join(hw_core::storage::APP_DIR);
    let home = PathBuf::from(&env["HOME"]);
    let scratch_root = home.parent().unwrap().to_path_buf();
    assert_eq!(scratch_root.parent().unwrap(), rt);
    assert!(
        scratch_root
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("agy-")
    );
    assert_eq!(read(&f, "cwd").trim(), env["HOME"]);
    for (k, v) in [
        ("TMPDIR", "tmp"),
        ("XDG_CONFIG_HOME", "home/.config"),
        ("XDG_CACHE_HOME", "home/.cache"),
        ("XDG_DATA_HOME", "home/.local/share"),
        ("XDG_STATE_HOME", "home/.local/state"),
        ("BROWSER", "bin/xdg-open"),
    ] {
        assert_eq!(env[k], scratch_root.join(v).to_str().unwrap(), "{k}");
    }
    // PATH: the stub folder, then only the absolute search-path folders.
    assert_eq!(
        env["PATH"],
        format!("{}:{}", scratch_root.join("bin").display(), f.bin.display())
    );
    assert_eq!(
        read(&f, "opener").trim(),
        scratch_root.join("bin/xdg-open").to_str().unwrap()
    );
    // 037 audit I1: every opener on PATH is our do-nothing stub (no output, exit 0).
    let want: String = OPENERS
        .iter()
        .map(|o| format!("{} 0\n", scratch_root.join("bin").join(o).display()))
        .collect();
    assert_eq!(read(&f, "openers"), want);
    assert_eq!(read(&f, "marker"), "agy-own-file\n");
    assert_eq!(read(&f, "stdin"), "closed\n");
    // The scratch folder is gone; agy's folder and its file are still there.
    assert!(!scratch_root.exists());
    assert_eq!(
        std::fs::read_to_string(f.home.home.join("marker")).unwrap(),
        "agy-own-file\n"
    );
    // Only our pacing files are left in the runtime folder: no scratch folder.
    let left: Vec<String> = std::fs::read_dir(&rt)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !n.starts_with("antigravity-"))
        .collect();
    assert!(left.is_empty(), "a scratch folder left: {left:?}");
}

/// Plan Q5: without `agy` on the search path (or only a relative folder, a file that is
/// not executable): "Install Antigravity's CLI." and nothing runs.
#[test]
fn without_agy_it_says_install() {
    let f = fx("agy-none");
    fake(&f, "{}", 0);
    std::fs::set_permissions(f.bin.join("agy"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let r = run_fx(&f);
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (Status::Error, None, INSTALL_AGY)
    );
    assert_eq!(runs(&f), 0, "agy ran");
}

/// No agy folder (never signed in), or one that is a file: "Not logged in", nothing runs.
#[test]
fn without_its_folder_it_is_not_logged_in() {
    let f = fx("agy-out");
    fake(&f, "{}", 0);
    std::fs::remove_dir_all(&f.home.home).unwrap();
    let r = run_fx(&f);
    assert_eq!(
        (r.status, msg_of(&r)),
        (Status::Unauthenticated, NOT_LOGGED_IN)
    );
    std::fs::write(&f.home.home, b"x").unwrap();
    assert_eq!(run_fx(&f).status, Status::Unauthenticated);
    assert_eq!(runs(&f), 0, "agy ran");
}

/// agy's folder of another user is no sign-in of ours: "Not logged in", agy never runs.
#[test]
fn a_folder_of_another_user_is_not_logged_in() {
    let f = fx("agy-owner");
    fake(&f, "{}", 0);
    let t = Script::default();
    let mut ctx = ctx_for(&f, &t, NOW);
    ctx.owner = Owner(ctx.owner.0.wrapping_add(1));
    let r = fetch_with(&ctx, &f.home, Duration::from_secs(20));
    assert_eq!(
        (r.status, msg_of(&r)),
        (Status::Unauthenticated, NOT_LOGGED_IN)
    );
    assert_eq!(runs(&f), 0, "agy ran");
}

/// Without a private runtime folder there is no scratch HOME and agy never runs.
#[test]
fn without_a_private_runtime_folder_nothing_runs() {
    let f = fx("agy-rt");
    fake(&f, "{}", 0);
    std::fs::set_permissions(f.s.join("rt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = run_fx(&f);
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (Some(FailureKind::Storage), NO_SCRATCH)
    );
    assert_eq!(runs(&f), 0, "agy ran");
}

/// The deadline: a hanging agy is "could not be reached" (transient).
#[test]
fn a_hanging_agy_is_unreachable() {
    let f = fx("agy-hang");
    put(&f, "#!/bin/sh\nwhile :; do :; done\n");
    let t = Script::default();
    let ctx = ctx_for(&f, &t, NOW);
    let started = std::time::Instant::now();
    let r = fetch_with(&ctx, &f.home, Duration::from_millis(500));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (
            Some(FailureKind::Transient),
            "Antigravity could not be reached."
        )
    );
}

/// 037d (vm-agy finding 1): a not-signed-in agy writes "Authentication required" and
/// waits 60 s. With the real 30 s deadline the run still ends at once, on either
/// stream: "Not logged in" with the keyring hint (no bus), its wait killed.
#[test]
fn a_not_signed_in_agy_is_not_logged_in_at_once() {
    for (tag, stream) in [("agy-auth-err", ">&2"), ("agy-auth-out", "")] {
        let f = fx(tag);
        not_signed_in(&f, stream);
        let t = Script::default();
        let ctx = ctx_for(&f, &t, NOW);
        let started = std::time::Instant::now();
        let r = fetch(&ctx, &f.home);
        let took = started.elapsed();
        assert!(took < Duration::from_secs(5), "{tag}: it waited {took:?}");
        assert_eq!(
            (r.status, r.failure_kind, msg_of(&r)),
            (
                Status::Unauthenticated,
                Some(FailureKind::Authentication),
                AGY_KEYRING_HINT
            ),
            "{tag}"
        );
        assert!(AGY_KEYRING_HINT.contains(AGY_BUS_SETTING));
        let waiter: i32 = read(&f, "waiter").trim().parse().unwrap();
        let gone = (0..300).any(|_| {
            let st = std::fs::read_to_string(format!("/proc/{waiter}/stat"));
            let done = st.map_or(true, |s| {
                s.rsplit_once(") ").is_some_and(|(_, r)| r.starts_with('Z'))
            });
            if !done {
                std::thread::sleep(Duration::from_millis(10));
            }
            done
        });
        assert!(gone, "{tag}: agy's wait survived the run");
    }
}

/// 037d (decision 19): the opt-in session bus. With `--session-bus=antigravity` and the
/// helper's own address accepted, agy gets exactly that address and an empty 0600
/// stand-in for its keyring marker (decision 21: never a link to the user's file); a
/// sign-in prompt is then the plain "Not logged in". Not opted in: `disabled:`, no
/// stand-in, the hint. Opted in but refused (another form or place): `disabled:`, no
/// stand-in, the plain sentence (review-d L2). A marker that is a link, a folder, of
/// another user or missing gives no stand-in. What agy writes into the stand-in never
/// reaches the user's marker.
#[test]
fn the_session_bus_is_opt_in_and_only_our_own_socket() {
    let f = fx("agy-bus");
    let rt = f.s.join("rt");
    socket_at(&rt.join("bus"));
    let gemini = f.s.join("home/.gemini");
    let marker = gemini.join(UNIFIED_SESSION);
    std::fs::write(&marker, b"").unwrap();
    let good = format!("unix:path={}/bus", rt.display());
    let case = |opt_in: bool, address: Option<&str>| {
        let _ = std::fs::remove_file(f.rec.join("env"));
        let _ = std::fs::remove_file(f.rec.join("session"));
        // A new pacing state for each case (a new floor).
        for e in std::fs::read_dir(rt.join(hw_core::storage::APP_DIR))
            .into_iter()
            .flatten()
        {
            let e = e.unwrap();
            if e.file_name().to_string_lossy().starts_with("antigravity-") {
                std::fs::remove_file(e.path()).unwrap();
            }
        }
        let t = Script::default();
        let mut ctx = ctx_for(&f, &t, NOW);
        if opt_in {
            ctx.session_bus = vec![ProviderId::Antigravity];
        }
        ctx.bus_address = address.map(str::to_owned);
        let r = fetch(&ctx, &f.home);
        let env = exported(&read(&f, "env"));
        (
            msg_of(&r).to_owned(),
            env.get("DBUS_SESSION_BUS_ADDRESS")
                .cloned()
                .unwrap_or_default(),
            read(&f, "session").trim().to_owned(),
        )
    };
    not_signed_in(&f, ">&2");
    let marker_id = |m: &std::fs::Metadata| {
        use std::os::unix::fs::MetadataExt;
        (m.ino(), m.len(), m.mtime(), m.mtime_nsec(), m.mode())
    };
    let before = marker_id(&std::fs::symlink_metadata(&marker).unwrap());
    assert_eq!(
        case(true, Some(&good)),
        (
            NOT_LOGGED_IN.to_owned(),
            good.clone(),
            "standin 600:0".to_owned()
        )
    );
    // agy wrote into the stand-in: the user's marker is the same file, still empty.
    assert_eq!(
        marker_id(&std::fs::symlink_metadata(&marker).unwrap()),
        before
    );
    assert_eq!(std::fs::read(&marker).unwrap(), b"");
    let off = (
        AGY_KEYRING_HINT.to_owned(),
        "disabled:".to_owned(),
        "none".to_owned(),
    );
    assert_eq!(case(false, Some(&good)), off, "not opted in");
    // Opted in, but no address or a refused one: no bus, no stand-in, and the sentence
    // that says so (038 decision 2), not the hint (it names a setting already on).
    let refused = (
        "Antigravity could not use the session bus.".to_owned(),
        "disabled:".to_owned(),
        "none".to_owned(),
    );
    assert_eq!(case(true, None), refused, "no address");
    for bad in [
        "unix:abstract=/tmp/dbus-x".to_owned(),
        format!("{good},guid=0123456789abcdef0123456789abcdef"),
        format!("unix:path={}/elsewhere", f.s.display()),
        format!("unix:path={}/rt/missing", f.s.display()),
    ] {
        assert_eq!(case(true, Some(&bad)), refused, "{bad}");
    }
    // A good answer with the bus: the stand-in again; the user's marker is untouched.
    fake(&f, &answer().to_string(), 0);
    let r = {
        let t = Script::default();
        let mut ctx = ctx_for(&f, &t, "2027-01-15T01:00:00Z");
        ctx.session_bus = vec![ProviderId::Antigravity];
        ctx.bus_address = Some(good.clone());
        fetch(&ctx, &f.home)
    };
    assert_eq!(r.status, Status::Ok);
    assert_eq!(read(&f, "session"), "standin 600:0\n");
    assert_eq!(std::fs::read(&marker).unwrap(), b"");
    assert_eq!(
        marker_id(&std::fs::symlink_metadata(&marker).unwrap()),
        before
    );
    // Another user's entry is never ours (a test cannot make one: the rule itself).
    let me = Owner::current();
    assert!(of_ours(true, me.0, me));
    assert!(!of_ours(true, me.0.wrapping_add(1), me));
    assert!(!of_ours(false, me.0, me));
    // The marker as a link (never followed further), a folder, of another user, or
    // missing: no stand-in.
    assert!(has_unified_session(&f.home, Owner::current()));
    assert!(!has_unified_session(
        &f.home,
        Owner(Owner::current().0.wrapping_add(1))
    ));
    std::fs::remove_file(&marker).unwrap();
    assert!(!has_unified_session(&f.home, Owner::current()));
    not_signed_in(&f, ">&2");
    let no_standin = (NOT_LOGGED_IN.to_owned(), good.clone(), "none".to_owned());
    assert_eq!(case(true, Some(&good)), no_standin, "bus on, no marker");
    std::fs::write(f.s.join("real-marker"), b"").unwrap();
    std::os::unix::fs::symlink(f.s.join("real-marker"), &marker).unwrap();
    assert!(!has_unified_session(&f.home, Owner::current()));
    assert_eq!(case(true, Some(&good)), no_standin, "bus on, marker a link");
    assert_eq!(std::fs::read(f.s.join("real-marker")).unwrap(), b"");
    std::fs::remove_file(&marker).unwrap();
    std::fs::create_dir(&marker).unwrap();
    assert!(!has_unified_session(&f.home, Owner::current()));
    assert_eq!(
        case(true, Some(&good)),
        no_standin,
        "bus on, marker a folder"
    );
    std::fs::remove_dir(&marker).unwrap();
}

/// 037 decision 18: one agy run per account every 5 minutes, whatever it gave. In
/// between the last reading is given back as it was (a good one with its `fetched_at`, a
/// failure as it was); after 5 minutes agy runs again; turning the bus on ends the wait.
#[test]
fn agy_runs_at_most_every_five_minutes() {
    let f = fx("agy-floor");
    fake(&f, &answer().to_string(), 0);
    let t = Script::default();
    let at = |now: &str| {
        let ctx = ctx_for(&f, &t, now);
        fetch_with(&ctx, &f.home, Duration::from_secs(20))
    };
    let first = at("2027-01-15T00:00:00Z");
    assert_eq!((first.status, runs(&f)), (Status::Ok, 1));
    let again = at("2027-01-15T00:04:59Z");
    assert_eq!(runs(&f), 1, "agy ran within 5 minutes");
    assert_eq!(again.fetched_at, Some(ts("2027-01-15T00:00:00Z")));
    assert_eq!(rows(&again), rows(&first));
    assert_eq!(at("2027-01-15T00:05:00Z").status, Status::Ok);
    assert_eq!(runs(&f), 2);
    // A failure starts the wait too (each run writes into agy's folder).
    not_signed_in(&f, ">&2");
    let failed = at("2027-01-15T00:10:00Z");
    assert_eq!(msg_of(&failed), AGY_KEYRING_HINT);
    assert_eq!(runs(&f), 3);
    assert_eq!(msg_of(&at("2027-01-15T00:14:00Z")), AGY_KEYRING_HINT);
    assert_eq!(runs(&f), 3, "agy ran within 5 minutes of a failure");
    // The bus turned on: another stamp, so agy runs at once.
    socket_at(&f.s.join("rt/bus"));
    let mut ctx = ctx_for(&f, &t, "2027-01-15T00:14:30Z");
    ctx.session_bus = vec![ProviderId::Antigravity];
    ctx.bus_address = Some(format!("unix:path={}/bus", f.s.join("rt").display()));
    assert_eq!(msg_of(&fetch(&ctx, &f.home)), NOT_LOGGED_IN);
    assert_eq!(runs(&f), 4);
    // Review-d L2: opted in but the address refused is a stamp of its own (its own
    // sentence, never the hint), and turning the opt-in off again ends that wait too.
    ctx.bus_address = Some("unix:abstract=/tmp/dbus-x".to_owned());
    assert_eq!(msg_of(&fetch(&ctx, &f.home)), AGY_BUS_REFUSED);
    assert_eq!(runs(&f), 5);
    assert_eq!(msg_of(&fetch(&ctx, &f.home)), AGY_BUS_REFUSED);
    assert_eq!(runs(&f), 5, "agy ran within 5 minutes");
    ctx.session_bus.clear();
    assert_eq!(msg_of(&fetch(&ctx, &f.home)), AGY_KEYRING_HINT);
    assert_eq!(runs(&f), 6);
    assert_eq!(PACING.interval_us, 300_000_000);
}

/// 037d fix round 3 (vm-agy signed-in run 2, P1): with the bus, whether the user has the
/// keyring marker is part of the stamp, so a sign-in right after a "Not logged in" runs
/// agy at once (and a sign-out too), instead of the paced failure for up to 5 minutes.
/// The same marker gives the same stamp, so the wait holds in the steady state; without
/// the bus agy never gets the marker's stand-in, so the marker does not end that wait.
#[test]
fn a_new_sign_in_ends_the_wait() {
    let f = fx("agy-signin");
    let rt = f.s.join("rt");
    socket_at(&rt.join("bus"));
    let marker = f.s.join("home/.gemini").join(UNIFIED_SESSION);
    let t = Script::default();
    let at = |now: &str, opt_in: bool| {
        let mut ctx = ctx_for(&f, &t, now);
        if opt_in {
            ctx.session_bus = vec![ProviderId::Antigravity];
        }
        ctx.bus_address = Some(format!("unix:path={}/bus", rt.display()));
        fetch_with(&ctx, &f.home, Duration::from_secs(20))
    };
    // Not signed in: no marker, the plain sentence, then paced.
    not_signed_in(&f, ">&2");
    assert_eq!(msg_of(&at("2027-01-15T00:00:00Z", true)), NOT_LOGGED_IN);
    assert_eq!((runs(&f), read(&f, "session").trim()), (1, "none"));
    assert_eq!(msg_of(&at("2027-01-15T00:01:00Z", true)), NOT_LOGGED_IN);
    assert_eq!(runs(&f), 1, "agy ran within 5 minutes");
    // The user signs in (agy makes its marker): agy runs at once, with the stand-in.
    std::fs::write(&marker, b"").unwrap();
    std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o600)).unwrap();
    fake(&f, &answer().to_string(), 0);
    let r = at("2027-01-15T00:01:30Z", true);
    assert_eq!(
        (r.status, runs(&f)),
        (Status::Ok, 2),
        "a new sign-in stayed paced"
    );
    assert_eq!(read(&f, "session"), "standin 600:0\n");
    // The same marker again: paced, the good reading as it was.
    let again = at("2027-01-15T00:02:00Z", true);
    assert_eq!(
        (again.status, runs(&f)),
        (Status::Ok, 2),
        "agy ran within 5 minutes"
    );
    assert_eq!(again.fetched_at, Some(ts("2027-01-15T00:01:30Z")));
    // Signed out (the marker gone): agy runs at once again.
    std::fs::remove_file(&marker).unwrap();
    not_signed_in(&f, ">&2");
    assert_eq!(msg_of(&at("2027-01-15T00:03:00Z", true)), NOT_LOGGED_IN);
    assert_eq!(runs(&f), 3, "a sign-out stayed paced");
    // Without the opt-in the marker is not part of the stamp: still paced after a sign-in.
    assert_eq!(msg_of(&at("2027-01-15T00:04:00Z", false)), AGY_KEYRING_HINT);
    assert_eq!(runs(&f), 4);
    std::fs::write(&marker, b"").unwrap();
    assert_eq!(msg_of(&at("2027-01-15T00:05:00Z", false)), AGY_KEYRING_HINT);
    assert_eq!(runs(&f), 4, "without the bus the marker ended the wait");
}

/// 037c review L6: at most two agy runs at once (`MAX_PARALLEL`). Four accounts read at the
/// same moment: each fake agy notes how many runs are going on as it starts (its own
/// file plus the others'), and no count is above two.
#[test]
fn at_most_two_agy_runs_at_once() {
    let f = fx("agy-par");
    let r = f.rec.display();
    let answer = answer().to_string();
    put(
        &f,
        &format!(
            "#!/bin/sh\n\
             : > {r}/run.$$\n\
             set -- {r}/run.*\n\
             printf '%s\\n' \"$#\" >> {r}/counts\n\
             /usr/bin/sleep 1\n\
             /usr/bin/rm -f {r}/run.$$\n\
             printf '%s\\n' '{answer}'\n"
        ),
    );
    let t = Script::default();
    let ctx = ctx_for(&f, &t, NOW);
    let ctx = &ctx;
    // Four accounts (own keys: the 5-minute floor is per account).
    let homes: Vec<AccountHome> = (0..4)
        .map(|i| {
            let mut h = f.home.clone();
            h.account.key =
                AccountKey::from_canonical_home(format!("/hw-par/{i}").as_bytes()).unwrap();
            h
        })
        .collect();
    let got: Vec<Status> = std::thread::scope(|sc| {
        let hs: Vec<_> = homes
            .iter()
            .map(|home| sc.spawn(move || fetch_with(ctx, home, Duration::from_secs(20)).status))
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(got, vec![Status::Ok; 4]);
    let counts: Vec<usize> = read(&f, "counts")
        .lines()
        .map(|l| l.trim().parse().unwrap())
        .collect();
    assert_eq!(counts.len(), 4, "{counts:?}");
    // A literal 2, not `MAX_PARALLEL`: the test pins the number (round 1's CN13 lesson).
    assert!(counts.iter().all(|n| (1..=2).contains(n)), "{counts:?}");
}

/// 037c review L8: an answer that also carries a token and an email (fields the mapper
/// never takes) gives a reading that holds neither; the golden scan proves the same for
/// the whole run (`antigravity_ok`'s fake agy prints such fields).
#[test]
fn extra_fields_of_the_answer_never_reach_the_reading() {
    let mut a = answer();
    a["account"] = json!({"email": "me@example", "access_token": "fixture-tok-agy-access"});
    a["refresh_token"] = json!("fixture-tok-agy-refresh");
    a["command"]["data"]["groups"][0]["name"] = json!("Gemini me@example fixture-tok-x");
    a["response"] = json!("fixture-tok-agy-text me@example");
    let r = outcome(exited(true, a.to_string().as_bytes()), Bus::Off, ts(NOW));
    assert_eq!(r.status, Status::Ok);
    let shown = format!("{r:?}");
    for bad in ["fixture-tok", "@", "token"] {
        assert!(!shown.contains(bad), "{bad} in {shown}");
    }
}

/// The recorded shape (037d): the first bucket of each kind, 1.x's fixed order, used =
/// 1 - `remaining_fraction`, ints rounded as Python (half to even), a numeric string,
/// `reset_time`, other windows skipped; no plan.
#[test]
fn the_recorded_answer_is_mapped() {
    let r = outcome(
        exited(true, answer().to_string().as_bytes()),
        Bus::Off,
        ts(NOW),
    );
    assert_eq!((r.status, r.plan.as_deref()), (Status::Ok, None));
    assert_eq!(
        rows(&r),
        vec![
            (MetricId::Session, "Session".into(), Number::Int(30)),
            (MetricId::Weekly, "Weekly".into(), Number::Int(19)),
            (MetricId::ClaudePool, "Claude".into(), Number::Int(40)),
            (
                MetricId::ClaudePoolWeekly,
                "Claude Weekly".into(),
                Number::Int(50)
            ),
        ]
    );
    assert_eq!(
        r.windows[0].resets_at.unwrap().to_iso_z(),
        "2027-01-15T05:00:00Z"
    );
    assert_eq!(r.windows[1].resets_at, None);
    // The throwaway account's own shape: one Gemini group, one weekly bucket, an int.
    let one = json!({"status": "SUCCESS", "command": {"name": "usage", "data": {
        "description": "x", "groups": [{"name": "Gemini Models", "description": "x",
        "buckets": [{"id": "x", "name": "x", "window": "weekly", "remaining_fraction": 1,
                     "reset_time": "2027-01-20T00:00:00Z"}]}]}}});
    let r = outcome(exited(true, one.to_string().as_bytes()), Bus::Off, ts(NOW));
    assert_eq!(
        rows(&r),
        vec![(MetricId::Weekly, "Weekly".into(), Number::Int(0))]
    );
    assert_eq!(
        r.windows[0].resets_at.unwrap().to_iso_z(),
        "2027-01-20T00:00:00Z"
    );
    // Half to even (Python `round`): 87.5 -> 88, 62.5 -> 62; out of range is clamped. The
    // group name in any case.
    let ties = json!({"status": "SUCCESS", "command": {"data": {"groups": [
        {"name": "GEMINI", "buckets": [
            {"window": "5h", "remaining_fraction": 0.125},
            {"window": "weekly", "remaining_fraction": 0.375},
        ]},
        {"buckets": [
            {"window": "5h", "remaining_fraction": 1.7},
            {"window": "weekly", "remaining_fraction": -2},
        ]},
    ]}}});
    let r = outcome(exited(true, ties.to_string().as_bytes()), Bus::Off, ts(NOW));
    assert_eq!(
        r.windows.iter().map(|w| w.used_percent).collect::<Vec<_>>(),
        [
            Number::Int(88),
            Number::Int(62),
            Number::Int(0),
            Number::Int(100)
        ]
    );
    // 1.x's shapes (`response` object, root `groups`, `models`) are not read any more.
    for old in [
        json!({"status": "SUCCESS", "response": {"groups": [{"buckets": [
            {"bucketId": "gemini-5h", "remainingFraction": 0.7}]}]}}),
        json!({"status": "SUCCESS", "groups": [{"name": "Gemini", "buckets": [
            {"window": "5h", "remaining_fraction": 0.7}]}]}),
        json!({"status": "SUCCESS", "command": {"data": {"models": {"a": {
            "displayName": "Gemini", "quotaInfo": {"remainingFraction": 0.8}}}}}}),
        json!({"status": "SUCCESS", "command": {"data": {"groups": [{"name": "Gemini",
            "buckets": [{"window": "daily", "remaining_fraction": 0.7},
                        {"window": "5h"}]}]}}}),
    ] {
        let r = outcome(exited(true, old.to_string().as_bytes()), Bus::Off, ts(NOW));
        assert_eq!((r.status, msg_of(&r)), (Status::Error, CHANGED), "{old}");
    }
}

/// The failure table (module docs).
#[test]
fn failures() {
    let now = ts(NOW);
    let case = |ran: Ran| {
        let r = outcome(ran, Bus::Off, now);
        (r.status, r.failure_kind, msg_of(&r).to_owned())
    };
    let unreadable = (
        Status::Error,
        Some(FailureKind::InvalidResponse),
        "Antigravity returned unreadable usage data.".to_owned(),
    );
    let unreachable = (
        Status::Error,
        Some(FailureKind::Transient),
        "Antigravity could not be reached.".to_owned(),
    );
    let changed = (
        Status::Error,
        Some(FailureKind::InvalidResponse),
        "Antigravity quota response changed.".to_owned(),
    );
    assert_eq!(case(exited(true, b"not json")), unreadable);
    assert_eq!(
        case(Ran::Exited {
            success: true,
            out: Secret::new(answer().to_string().into_bytes()),
            over_cap: true
        }),
        unreadable
    );
    assert_eq!(case(exited(false, b"Error: something")), unreachable);
    // A nonzero exit is a failure, whatever it printed.
    assert_eq!(
        case(exited(false, answer().to_string().as_bytes())),
        unreachable
    );
    assert_eq!(case(Ran::TimedOut), unreachable);
    assert_eq!(case(Ran::NotStarted), unreachable);
    // The sign-in prompt: the hint without the opt-in, the plain sentence with the bus,
    // and the refused bus's own sentence when it was opted in but refused.
    assert_eq!(
        case(Ran::Stopped),
        (
            Status::Unauthenticated,
            Some(FailureKind::Authentication),
            AGY_KEYRING_HINT.to_owned()
        )
    );
    assert_eq!(
        msg_of(&outcome(Ran::Stopped, Bus::Used, now)),
        "Not logged in. Sign in through Antigravity."
    );
    let refused = outcome(Ran::Stopped, Bus::Refused, now);
    assert_eq!(
        (refused.status, refused.failure_kind, msg_of(&refused)),
        (
            Status::Unauthenticated,
            Some(FailureKind::Authentication),
            "Antigravity could not use the session bus."
        )
    );
    // A `status` other than SUCCESS is a failure, whatever else is there.
    for status in ["ERROR", "FAILED", "success", ""] {
        let mut a = answer();
        a["status"] = json!(status);
        assert_eq!(
            case(exited(true, a.to_string().as_bytes())),
            unreachable,
            "{status}"
        );
    }
    let mut a = answer();
    a["status"] = json!(1);
    assert_eq!(case(exited(true, a.to_string().as_bytes())), unreachable);
    // No `status` at all: the shape changed.
    let mut a = answer();
    a.as_object_mut().unwrap().remove("status");
    assert_eq!(case(exited(true, a.to_string().as_bytes())), changed);
    assert_eq!(
        case(exited(
            true,
            br#"{"status": "SUCCESS", "command": {"data": {"groups": []}}}"#
        )),
        changed
    );
    // An `error` key is a failure, even next to SUCCESS; a null one is no error.
    let mut a = answer();
    a["error"] = json!("something failed");
    assert_eq!(case(exited(true, a.to_string().as_bytes())), unreachable);
    let mut a = answer();
    a["error"] = json!(null);
    assert_eq!(case(exited(true, a.to_string().as_bytes())).0, Status::Ok);
    for e in [
        json!({"status": "ERROR", "error": {"code": 401}}),
        json!({"status": "ERROR", "error": {"code": 403, "status": "PERMISSION_DENIED"}}),
        json!({"status": "SUCCESS", "error": {"status": "UNAUTHENTICATED"}}),
    ] {
        assert_eq!(
            case(exited(false, e.to_string().as_bytes())),
            (
                Status::Unauthenticated,
                Some(FailureKind::Authentication),
                "Antigravity session expired. Sign in again.".to_owned()
            )
        );
    }
    let limited = json!({"status": "ERROR", "error": {"code": 429, "status": "RESOURCE_EXHAUSTED",
        "details": [{"@type": "x"}, {"retryDelay": "120s"}]}});
    let r = outcome(exited(false, limited.to_string().as_bytes()), Bus::Off, now);
    assert_eq!((r.status, msg_of(&r)), (Status::RateLimited, RATE_LIMITED));
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:02:00Z");
    let r = outcome(
        exited(true, br#"{"error": {"status": "RESOURCE_EXHAUSTED"}}"#),
        Bus::Off,
        now,
    );
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:05:00Z");
    assert_eq!(
        case(exited(true, br#"{"error": {"code": 500}}"#)),
        unreachable
    );
}
