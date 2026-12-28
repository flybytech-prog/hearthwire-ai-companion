//! Cursor tests: the 1.x cases (tests/test_additional_providers.py,
//! test_provider_fixes_030.py, test_refresh_failures.py, golden scenarios) and the 2.0
//! rules: `state.vscdb` read only (bytes, times, no `-wal`/`-shm`/journal), no refresh and
//! no write-back in any mode, the CLI `auth.json` fallback.
use super::*;
use crate::testkit::{Answer, Script, context, dirs_in, json_reply, jwt, scratch, ts};
use hw_contract::catalog::ProviderId;
use hw_contract::num::Number;
use hw_contract::vocab::{PAUSED, Status};
use hw_core::discovery::EnvValues;
use hw_core::keyring::KeyringLookup;
use hw_core::storage::XdgDirs;
use hw_core::transport::NetError;
use serde_json::json;
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::sync::Mutex;

const NOW: &str = "2027-01-15T00:00:00Z";
const NOW_S: i64 = 1_799_971_200;
const SEALED_ACCESS: &str = "cursor-safe-storage:v1:c2VhbGVkLWFjY2Vzcw";
const SEALED_REFRESH: &str = "cursor-safe-storage:v1:c2VhbGVkLXJlZnJlc2g";

struct NoEnv;
impl EnvValues for NoEnv {
    fn value(&self, _: &str) -> Option<String> {
        None
    }
    fn search_path(&self) -> String {
        String::new()
    }
}

/// A keyring with fixed items (by `service`); every lookup is recorded.
#[derive(Default)]
struct Keys(BTreeMap<&'static str, String>, Mutex<Vec<String>>);
impl KeyringLookup for Keys {
    fn lookup(&self, attributes: &[(&str, &str)]) -> Option<Secret<Vec<u8>>> {
        let service = attributes.iter().find(|(k, _)| *k == "service")?.1;
        self.1.lock().unwrap().push(service.to_owned());
        self.0
            .get(service)
            .map(|v| Secret::new(v.clone().into_bytes()))
    }
}

fn usage_body() -> serde_json::Value {
    json!({"enabled": true, "billingCycleEnd": "2027-02-01T00:00:00Z", "planUsage": {"totalPercentUsed": 25, "autoPercentUsed": 30.5, "apiPercentUsed": 40}})
}

fn usage_script() -> Script {
    Script::default()
        .on(
            Method::Post,
            USAGE_URL,
            vec![json_reply(200, &usage_body())],
        )
        .on(
            Method::Post,
            PLAN_URL,
            vec![json_reply(200, &json!({"planInfo": {"planName": "Pro"}}))],
        )
}

struct Fx {
    dirs: XdgDirs,
    home: AccountHome,
    /// The XDG editor database.
    db: PathBuf,
    legacy_db: PathBuf,
    /// The XDG CLI login, then the `~/.cursor` one.
    cli: PathBuf,
    legacy_cli: PathBuf,
}

fn fx(tag: &str) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    let home = crate::testkit::accounts(ProviderId::Cursor, &NoEnv, Some(&h)).remove(0);
    let [db, legacy_db, cli, legacy_cli] = <[PathBuf; 4]>::try_from(home.files.clone()).unwrap();
    Fx {
        dirs: dirs_in(&s),
        home,
        db,
        legacy_db,
        cli,
        legacy_cli,
    }
}

/// A VS Code-style `state.vscdb` (1.x `create_state_database`), in WAL mode or not; the
/// connection is closed (no `-wal`/`-shm` left).
fn make_db(path: &Path, values: &[(&str, &str)], wal: bool) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let c = rusqlite::Connection::open(path).unwrap();
    if wal {
        let mode: String = c
            .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }
    c.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT)")
        .unwrap();
    for (k, v) in values {
        c.execute("INSERT INTO ItemTable (key, value) VALUES (?1, ?2)", [k, v])
            .unwrap();
    }
}

fn editor(access: &str, refresh: &str, membership: &str) -> Vec<(&'static str, String)> {
    vec![
        (ACCESS_KEY, access.to_owned()),
        (REFRESH_KEY, refresh.to_owned()),
        (MEMBERSHIP_KEY, membership.to_owned()),
    ]
}

fn make_editor(path: &Path, values: &[(&'static str, String)]) {
    let v: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
    make_db(path, &v, false);
}

fn write_cli(path: &Path, token: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        path,
        json!({"accessToken": token, "refreshToken": "fixture-tok-cli-refresh"}).to_string(),
    )
    .unwrap();
}

fn msg_of(r: &Reading) -> &str {
    r.message.as_ref().map_or("", |m| m.as_str())
}

fn bearers(t: &Script) -> Vec<String> {
    t.calls()
        .iter()
        .filter(|c| c.url == USAGE_URL)
        .map(|c| c.header("Authorization").unwrap().to_owned())
        .collect()
}

/// Everything in a folder, with each file's bytes and times.
/// (name, bytes, (mtime, mtime ns, ctime, ctime ns)) of each file.
type Listing = Vec<(String, Vec<u8>, (i64, i64, i64, i64))>;

fn snapshot(dir: &Path) -> Listing {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            let m = std::fs::metadata(&p).unwrap();
            (
                p.file_name().unwrap().to_str().unwrap().to_owned(),
                std::fs::read(&p).unwrap(),
                (m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()),
            )
        })
        .collect();
    v.sort();
    v
}

/// The golden `cursor_ok` numbers and plan; the Connect POSTs with their headers and an
/// empty JSON body (1.x `http_post_json(url, {}, headers)`).
#[test]
fn maps_total_auto_api_and_plan() {
    let f = fx("cu-ok");
    let token = jwt(NOW_S + 86_400);
    make_editor(&f.db, &editor(&token, "fixture-tok-cursor-refresh", "pro"));
    let t = usage_script();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(r.plan.as_deref(), Some("Pro"));
    let got: Vec<_> = r
        .windows
        .iter()
        .map(|w| (w.metric, w.label.as_str().to_owned(), w.used_percent))
        .collect();
    assert_eq!(
        got,
        [
            (
                MetricId::TotalUsage,
                "Total Usage".into(),
                Number::Float(25.0)
            ),
            (
                MetricId::AutoUsage,
                "Auto Usage".into(),
                Number::Float(30.5)
            ),
            (MetricId::ApiUsage, "API Usage".into(), Number::Float(40.0)),
        ]
    );
    assert!(
        r.windows.iter().all(
            |w| w.resets_at.map(Timestamp::to_iso_z).as_deref() == Some("2027-02-01T00:00:00Z")
        )
    );
    let c = t.calls();
    assert_eq!(
        c.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
        [USAGE_URL, PLAN_URL]
    );
    for s in &c {
        assert_eq!(s.method, Method::Post);
        assert_eq!(s.body, b"{}");
        assert_eq!(
            s.header("Authorization"),
            Some(format!("Bearer {token}").as_str())
        );
        assert_eq!(s.header("Connect-Protocol-Version"), Some("1"));
        assert_eq!(s.header("Content-Type"), Some("application/json"));
    }
}

/// 1.x test_cursor_mapper_matches_total_auto_api_and_plan (spend over limit),
/// test_new_provider_http_failures_are_classified, and the other mapper branches.
#[test]
fn the_mapper() {
    let now = ts(NOW);
    let reply = |status: u16, body: serde_json::Value| Reply {
        status,
        headers: vec![],
        body: Secret::new(serde_json::to_vec(&body).unwrap()),
    };
    let plan = reply(200, json!({"planInfo": {"planName": "Pro"}}));
    let r = map(
        &reply(
            200,
            json!({"enabled": true, "billingCycleEnd": "2027-02-01T00:00:00Z", "planUsage": {"totalSpend": 25, "limit": 100, "autoPercentUsed": 30, "apiPercentUsed": 40}}),
        ),
        Some(&plan),
        now,
    );
    assert_eq!(r.plan.as_deref(), Some("Pro"));
    let pct: Vec<_> = r
        .windows
        .iter()
        .map(|w| (w.metric, w.used_percent))
        .collect();
    assert_eq!(
        pct,
        [
            (MetricId::TotalUsage, Number::Float(25.0)),
            (MetricId::AutoUsage, Number::Float(30.0)),
            (MetricId::ApiUsage, Number::Float(40.0))
        ]
    );
    // `remaining` instead of a spend; none of them: limit - limit = 0 % used.
    let r = map(
        &reply(200, json!({"planUsage": {"limit": 200, "remaining": 50}})),
        None,
        now,
    );
    assert_eq!(r.windows[0].used_percent, Number::Float(75.0));
    let r = map(&reply(200, json!({"planUsage": {"limit": 200}})), None, now);
    assert_eq!(r.windows[0].used_percent, Number::Float(0.0));
    for (status, kind) in [
        (500, FailureKind::Transient),
        (400, FailureKind::InvalidResponse),
    ] {
        let r = map(&reply(status, json!({})), None, now);
        assert_eq!(r.failure_kind, Some(kind));
        assert_eq!(
            msg_of(&r),
            format!("Cursor usage request failed ({status}).")
        );
    }
    let r = map(&reply(200, json!({"enabled": false})), None, now);
    assert_eq!(
        (r.status, msg_of(&r)),
        (Status::Unauthenticated, NO_SUBSCRIPTION)
    );
    for body in [
        json!({"enabled": true}),
        json!({"planUsage": {}}),
        json!({"planUsage": {"limit": 0}}),
        json!([]),
    ] {
        assert_eq!(msg_of(&map(&reply(200, body), None, now)), QUOTA_CHANGED);
    }
}

/// 1.x test_cursor_sqlite_auth_and_compare_and_swap (the read half; the write half is
/// removed in 2.0: no write-back in any mode) and plan §2.5: the database is read only.
/// Its bytes, its times and the folder stay exactly as they were: no journal, no
/// `-wal`, no `-shm` (a rollback-journal database and a WAL one).
#[test]
fn the_state_database_is_never_written() {
    for wal in [false, true] {
        let f = fx("cu-ro");
        let token = jwt(NOW_S + 86_400);
        let values = editor(&token, "fixture-tok-cursor-refresh", "pro");
        let v: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
        make_db(&f.db, &v, wal);
        let folder = f.db.parent().unwrap().to_path_buf();
        let before = snapshot(&folder);
        assert_eq!(before.len(), 1, "only state.vscdb (wal={wal})");
        std::thread::sleep(std::time::Duration::from_millis(20));
        // Refresh on for Cursor changes nothing: there is no Cursor refresh.
        let t = Script::default().on(Method::Post, USAGE_URL, vec![json_reply(401, &json!({}))]);
        let r = fetch(
            &context(&t, &f.dirs, ts(NOW), &[ProviderId::Cursor]),
            &f.home,
        );
        assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED));
        let st = state_values(&f.db, hw_core::storage::Owner::current());
        assert_eq!(st.access.unwrap().expose(), &token);
        assert_eq!(st.membership.unwrap().expose(), "pro");
        assert_eq!(snapshot(&folder), before, "wal={wal}");
        assert_eq!(t.calls().len(), 1, "one usage POST, no refresh");
    }
}

/// Cursor is running: a WAL database with a live `-wal` and `-shm`. The read takes no
/// lock and writes none of the three files (their bytes and times stay); immutable
/// means the main file only is read (the value still in the `-wal` is not seen).
#[test]
fn a_live_wal_is_left_alone() {
    let f = fx("cu-live");
    let old = jwt(NOW_S + 86_400);
    let values = editor(&old, "r", "pro");
    let v: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
    make_db(&f.db, &v, true);
    let writer = rusqlite::Connection::open(&f.db).unwrap();
    writer
        .execute_batch("PRAGMA wal_autocheckpoint=0; BEGIN; UPDATE ItemTable SET value = 'in-the-wal' WHERE key = 'cursorAuth/accessToken'; COMMIT;")
        .unwrap();
    let folder = f.db.parent().unwrap().to_path_buf();
    let before = snapshot(&folder);
    let names: Vec<&str> = before.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(names, ["state.vscdb", "state.vscdb-shm", "state.vscdb-wal"]);
    std::thread::sleep(std::time::Duration::from_millis(20));
    let st = state_values(&f.db, hw_core::storage::Owner::current());
    assert_eq!(st.access.unwrap().expose(), &old);
    assert_eq!(snapshot(&folder), before);
    drop(writer);
}

/// A database that is not ours, not a database, or a link: as 1.x `is_file()` +
/// `resolve()`, a link is followed; anything unreadable is no value (the next source).
#[test]
fn unreadable_databases_are_no_value() {
    let f = fx("cu-bad");
    std::fs::create_dir_all(f.db.parent().unwrap()).unwrap();
    std::fs::write(&f.db, b"not a database").unwrap();
    let me = hw_core::storage::Owner::current();
    assert!(state_values(&f.db, me).access.is_none());
    assert_eq!(std::fs::read(&f.db).unwrap(), b"not a database");
    std::fs::remove_file(&f.db).unwrap();
    // No ItemTable.
    make_db(&f.db, &[], false);
    std::fs::remove_file(&f.db).unwrap();
    let real = f.db.with_file_name("real.vscdb");
    make_editor(&real, &editor("linked-access", "r", "pro"));
    std::os::unix::fs::symlink(&real, &f.db).unwrap();
    assert_eq!(
        state_values(&f.db, me).access.unwrap().expose(),
        "linked-access"
    );
    assert!(
        state_values(&f.db, hw_core::storage::Owner(me.0.wrapping_add(1)))
            .access
            .is_none()
    );
    // A BLOB value is not a token (1.x `isinstance(row[0], str)`).
    let blob = f.db.with_file_name("blob.vscdb");
    make_db(&blob, &[], false);
    let c = rusqlite::Connection::open(&blob).unwrap();
    c.execute(
        "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
        rusqlite::params![ACCESS_KEY, b"bytes".to_vec()],
    )
    .unwrap();
    drop(c);
    assert!(state_values(&blob, me).access.is_none());
}

/// A FIFO at `p`. std has no stable `mkfifo` and hw-providers has no rustix, so the tests
/// use coreutils' `mkfifo` (tests only; the crate's code runs no program).
fn mkfifo(p: &Path) {
    let st = std::process::Command::new("mkfifo")
        .args(["-m", "600"])
        .arg(p)
        .status()
        .unwrap();
    assert!(st.success(), "mkfifo");
}

/// `p` with the kernel's ` (deleted)` mark: what `/proc/self/fd/N` reads once the file
/// the handle holds is unlinked.
fn deleted_name(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(" (deleted)");
    PathBuf::from(s)
}

fn no_values(v: &StateValues) -> bool {
    v.access.is_none() && v.refresh.is_none() && v.membership.is_none()
}

/// `state_values_with` on a thread, with a deadline: a read that hangs (SQLite opening a
/// FIFO, or running SQL of the file that never ends) fails the test. `fifo` is then opened for writing without blocking (O_NONBLOCK,
/// 0o4000 on Linux), which lets a reader blocked on it go, so no thread is left behind.
fn values_within(
    path: &Path,
    hook: impl FnMut(Step, Option<&Path>) + Send + 'static,
    fifo: Option<PathBuf>,
) -> StateValues {
    use std::os::unix::fs::OpenOptionsExt;
    let (tx, rx) = std::sync::mpsc::channel();
    let path = path.to_path_buf();
    let me = hw_core::storage::Owner::current();
    std::thread::spawn(move || {
        let _ = tx.send(state_values_with(&path, me, hook));
    });
    match rx.recv_timeout(std::time::Duration::from_secs(10)) {
        Ok(v) => v,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("the read thread panicked"),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            if let Some(f) = fifo {
                let _ = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(0o4000)
                    .open(f);
            }
            panic!("the state read hung: SQLite opened a FIFO or ran SQL that never ends");
        }
    }
}

/// 037b review M1, proof 1: SQLite opens by name, so a file planted at the name the
/// checked handle reads as (`<db> (deleted)` once `<db>` is unlinked) must never be read.
#[test]
fn the_checked_file_is_never_swapped_for_one_at_the_deleted_name() {
    let f = fx("cu-plant");
    make_editor(&f.db, &editor("checked-access", "r", "pro"));
    let planted = deleted_name(&f.db);
    let (db, pl) = (f.db.clone(), planted.clone());
    let v = values_within(
        &f.db,
        move |step, _| {
            if step == Step::Opened {
                std::fs::remove_file(&db).unwrap();
                make_editor(&pl, &editor("planted-access", "planted-r", "free"));
            }
        },
        None,
    );
    assert!(no_values(&v), "the planted database was read");
    assert!(planted.exists());
}

/// 037b review M1, proof 3: a FIFO planted at the deleted name never hangs the run.
#[test]
fn the_checked_file_is_never_swapped_for_a_fifo_at_the_deleted_name() {
    let f = fx("cu-plant-fifo");
    make_editor(&f.db, &editor("checked-access", "r", "pro"));
    let planted = deleted_name(&f.db);
    let (db, pl) = (f.db.clone(), planted.clone());
    let v = values_within(
        &f.db,
        move |step, _| {
            if step == Step::Opened {
                std::fs::remove_file(&db).unwrap();
                mkfifo(&pl);
            }
        },
        Some(planted),
    );
    assert!(no_values(&v));
}

/// A deleted file is not read, even when the deleted name is another link to the same
/// inode (the ` (deleted)` rule on its own: the same-file check passes here).
#[test]
fn the_checked_file_is_not_read_once_deleted() {
    let f = fx("cu-deleted");
    make_editor(&f.db, &editor("checked-access", "r", "pro"));
    let (db, pl) = (f.db.clone(), deleted_name(&f.db));
    let v = values_within(
        &f.db,
        move |step, _| {
            if step == Step::Opened {
                std::fs::hard_link(&db, &pl).unwrap();
                std::fs::remove_file(&db).unwrap();
            }
        },
        None,
    );
    assert!(no_values(&v));
}

/// The same-file check before SQLite's open: another database renamed over the name
/// after it was taken is refused and never opened. The swap is undone after the reads,
/// so only the check before the open can see it.
#[test]
fn the_checked_file_is_checked_by_name_before_the_open() {
    let f = fx("cu-pre");
    make_editor(&f.db, &editor("checked-access", "r", "pro"));
    let keep = f.db.with_file_name("keep.vscdb");
    std::fs::hard_link(&f.db, &keep).unwrap();
    let other = f.db.with_file_name("other.vscdb");
    make_editor(&other, &editor("planted-access", "planted-r", "free"));
    let v = values_within(
        &f.db,
        move |step, name| match step {
            Step::Named => std::fs::rename(&other, name.unwrap()).unwrap(),
            Step::Read => std::fs::rename(&keep, name.unwrap()).unwrap(),
            _ => {}
        },
        None,
    );
    assert!(no_values(&v), "the swapped-in database was read");
}

/// The same-file check before SQLite's open, with a FIFO renamed over the name: refused
/// by its type and never opened, so nothing hangs.
#[test]
fn the_checked_file_is_checked_by_name_before_the_open_a_fifo_never_hangs() {
    let f = fx("cu-pre-fifo");
    make_editor(&f.db, &editor("checked-access", "r", "pro"));
    let fifo = f.db.with_file_name("fifo");
    mkfifo(&fifo);
    let v = values_within(
        &f.db,
        move |step, name| {
            if step == Step::Named {
                std::fs::rename(&fifo, name.unwrap()).unwrap();
            }
        },
        Some(f.db.clone()),
    );
    assert!(no_values(&v));
}

/// The same-file check after the reads: another file renamed over the name between the
/// check and SQLite's open was read, so the values are dropped.
#[test]
fn the_checked_file_is_checked_again_after_the_reads() {
    let f = fx("cu-post");
    make_editor(&f.db, &editor("checked-access", "r", "pro"));
    let other = f.db.with_file_name("other.vscdb");
    make_editor(&other, &editor("planted-access", "planted-r", "free"));
    let v = values_within(
        &f.db,
        move |step, name| {
            if step == Step::Checked {
                std::fs::rename(&other, name.unwrap()).unwrap();
            }
        },
        None,
    );
    assert!(
        no_values(&v),
        "the values of the swapped-in database were kept"
    );
}

/// `SQLITE_OPEN_NOFOLLOW`: a link that appears in the name between the check and the
/// open is refused (here a folder moved away and linked back, so the name still leads
/// to the checked file and only NOFOLLOW tells).
#[test]
fn the_checked_file_is_never_opened_through_a_new_link() {
    let f = fx("cu-nofollow");
    make_editor(&f.db, &editor("checked-access", "r", "pro"));
    let folder = f.db.parent().unwrap().to_path_buf();
    let moved = folder.with_file_name("globalStorage.real");
    let v = values_within(
        &f.db,
        move |step, _| {
            if step == Step::Checked {
                std::fs::rename(&folder, &moved).unwrap();
                std::os::unix::fs::symlink(&moved, &folder).unwrap();
            }
        },
        None,
    );
    assert!(no_values(&v), "SQLite opened the name through a link");
    // The link itself is fine for the next run (followed by `foreign::open`).
    let v = state_values(&f.db, hw_core::storage::Owner::current());
    assert_eq!(v.access.unwrap().expose(), "checked-access");
}

/// A database reached through links (a linked folder, a linked file) still reads: the
/// handle's name has every link resolved. Names with URI characters (`%`, `?`, `#`, a
/// space, a non-UTF-8 byte) are percent-encoded.
#[test]
fn a_database_behind_links_and_odd_names_still_reads() {
    use std::os::unix::ffi::OsStrExt;
    let s = scratch("cu-names");
    let odd = s.join(std::ffi::OsStr::from_bytes(b"odd %3F?#&=+ \xff dir"));
    let db = odd.join("st ate#1.vscdb");
    make_editor(&db, &editor("odd-access", "r", "pro"));
    let me = hw_core::storage::Owner::current();
    assert_eq!(state_values(&db, me).access.unwrap().expose(), "odd-access");
    let dir_link = s.join("linked-dir");
    std::os::unix::fs::symlink(&odd, &dir_link).unwrap();
    let file_link = s.join("linked.vscdb");
    std::os::unix::fs::symlink(dir_link.join("st ate#1.vscdb"), &file_link).unwrap();
    for p in [dir_link.join("st ate#1.vscdb"), file_link] {
        assert_eq!(
            state_values(&p, me).access.unwrap().expose(),
            "odd-access",
            "{p:?}"
        );
    }
    assert_eq!(
        sqlite_uri(Path::new("/a b/%?#/é~x-y_z.vscdb")),
        "file:/a%20b/%25%3F%23/%C3%A9~x-y_z.vscdb?mode=ro&immutable=1"
    );
}

/// 1.x test_cursor_refresh_saves_over_a_token_stored_with_whitespace (028 B3): the
/// stored token is read stripped and sent stripped (2.0 has no save to compare).
#[test]
fn a_token_stored_with_white_space_is_sent_stripped() {
    let f = fx("cu-ws");
    let token = jwt(NOW_S + 86_400);
    make_editor(&f.db, &editor(&format!("  {token}\n"), "r", "pro"));
    let t = usage_script();
    assert_eq!(
        fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home).status,
        Status::Ok
    );
    assert_eq!(bearers(&t), [format!("Bearer {token}")]);
}

/// Intentionally changed from 1.x (plan §2.5, 037 decision 5): no refresh in any mode.
/// The 1.x refresh cases of test_refresh_failures.py become the read-only rule, with and
/// without `--refresh=cursor`: an expired JWT is paused with no request; a token within
/// 5 minutes of its expiry and a token without a JWT expiry are sent as they are; a
/// refused token is paused. The refresh URL is never asked for.
#[test]
fn read_only_in_every_mode() {
    let cases: [(String, Option<u16>, Status); 5] = [
        (jwt(NOW_S - 60), None, Status::Paused),
        (jwt(NOW_S + 120), Some(200), Status::Ok),
        ("not-a-jwt".to_owned(), Some(200), Status::Ok),
        (jwt(NOW_S + 86_400), Some(401), Status::Paused),
        (jwt(NOW_S + 86_400), Some(403), Status::Paused),
    ];
    for refresh in [&[][..], &[ProviderId::Cursor][..]] {
        for (token, status, want) in &cases {
            let f = fx("cu-mode");
            make_editor(&f.db, &editor(token, "fixture-tok-cursor-refresh", "pro"));
            let mut t = Script::default().on(
                Method::Post,
                PLAN_URL,
                vec![json_reply(200, &json!({"planInfo": {"planName": "Pro"}}))],
            );
            if let Some(s) = status {
                let body = if *s == 200 { usage_body() } else { json!({}) };
                t = t.on(Method::Post, USAGE_URL, vec![json_reply(*s, &body)]);
            }
            let r = fetch(&context(&t, &f.dirs, ts(NOW), refresh), &f.home);
            assert_eq!(r.status, *want, "{token} {status:?} {refresh:?}");
            if *want == Status::Paused {
                assert_eq!(msg_of(&r), PAUSED);
            }
            let sent: Vec<String> = t.calls().iter().map(|c| c.url.clone()).collect();
            assert!(
                sent.iter().all(|u| u == USAGE_URL || u == PLAN_URL),
                "{sent:?}"
            );
            assert_eq!(bearers(&t).len(), usize::from(status.is_some()));
        }
    }
}

/// A usage 429 is rate limited with its wait (golden `cursor_rate_limited`); an outage is
/// the 1.x "could not be reached" (transient) with no plan request.
#[test]
fn rate_limit_and_outage() {
    let f = fx("cu-429");
    make_editor(&f.db, &editor(&jwt(NOW_S + 86_400), "r", "pro"));
    let t = Script::default().on(
        Method::Post,
        USAGE_URL,
        vec![Answer::Reply(
            429,
            vec![("Retry-After", "120")],
            b"{}".to_vec(),
        )],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!((r.status, msg_of(&r)), (Status::RateLimited, RATE_LIMITED));
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:02:00Z");
    assert_eq!(t.count(Method::Post, PLAN_URL), 0);
    let t = Script::default().on(
        Method::Post,
        USAGE_URL,
        vec![Answer::Fail(NetError::Transport)],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (Some(FailureKind::Transient), "Cursor could not be reached.")
    );
}

/// 030: test_cursor_sealed_login_is_never_sent_and_names_agent_login,
/// test_cursor_one_sealed_value_seals_the_whole_editor_login and
/// test_cursor_sealed_keyring_values_are_never_sent_either.
#[test]
fn a_sealed_login_is_never_sent() {
    for (db, keys) in [
        (Some((SEALED_ACCESS.to_owned(), SEALED_REFRESH)), vec![]),
        (Some((jwt(NOW_S - 60), SEALED_REFRESH)), vec![]),
        (
            None,
            vec![
                (ACCESS_SERVICE, SEALED_ACCESS),
                (REFRESH_SERVICE, SEALED_REFRESH),
            ],
        ),
        // One sealed keyring value seals the keyring login too.
        (
            None,
            vec![
                (ACCESS_SERVICE, "readable-access"),
                (REFRESH_SERVICE, SEALED_REFRESH),
            ],
        ),
    ] {
        let f = fx("cu-sealed");
        if let Some((a, r)) = &db {
            make_editor(&f.db, &editor(a, r, "pro"));
        }
        let keys = Keys(
            keys.into_iter().map(|(k, v)| (k, v.to_owned())).collect(),
            Mutex::default(),
        );
        let t = usage_script();
        let mut ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Cursor]);
        ctx.keyring = &keys;
        let r = fetch(&ctx, &f.home);
        assert!(t.calls().is_empty(), "nothing sent");
        assert_eq!((r.status, msg_of(&r)), (Status::Unauthenticated, SEALED));
    }
}

/// 030 test_cursor_sealed_editor_login_falls_back_to_the_cli_keyring_login: no sealed
/// text in any request.
#[test]
fn a_sealed_editor_login_gives_way_to_the_keyring_login() {
    let f = fx("cu-sealed-kr");
    make_editor(&f.db, &editor(SEALED_ACCESS, SEALED_REFRESH, "pro"));
    let cli = jwt(NOW_S + 86_400);
    let keys = Keys(
        [
            (ACCESS_SERVICE, cli.clone()),
            (REFRESH_SERVICE, "fixture-tok-cli-refresh".to_owned()),
        ]
        .into_iter()
        .collect(),
        Mutex::default(),
    );
    let t = usage_script();
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[]);
    ctx.keyring = &keys;
    let r = fetch(&ctx, &f.home);
    assert_eq!(r.status, Status::Ok);
    for c in t.calls() {
        assert_eq!(
            c.header("Authorization"),
            Some(format!("Bearer {cli}").as_str())
        );
        let all = format!("{:?}{}", c.headers, String::from_utf8_lossy(&c.body));
        assert!(!all.contains("cursor-safe-storage"), "{all}");
    }
}

/// Plan §1 C / task 030: the Cursor CLI's `auth.json` (`$XDG_CONFIG_HOME/cursor`, then
/// `~/.cursor`), read only, after the editor and keyring logins: used when the editor's
/// login is sealed, missing or lapsed; a sealed CLI value is never sent either.
#[test]
fn the_cli_auth_json_fallback() {
    let fresh = jwt(NOW_S + 86_400);
    // Sealed editor: the XDG CLI file is used (the legacy one is not needed).
    let f = fx("cu-cli-sealed");
    make_editor(&f.db, &editor(SEALED_ACCESS, SEALED_REFRESH, "pro"));
    write_cli(&f.cli, &fresh);
    write_cli(&f.legacy_cli, "legacy-cli-access");
    let before = std::fs::read(&f.cli).unwrap();
    let t = usage_script();
    assert_eq!(
        fetch(
            &context(&t, &f.dirs, ts(NOW), &[ProviderId::Cursor]),
            &f.home
        )
        .status,
        Status::Ok
    );
    assert_eq!(bearers(&t), [format!("Bearer {fresh}")]);
    assert_eq!(std::fs::read(&f.cli).unwrap(), before, "never written");
    // No editor: the legacy CLI file alone.
    let f = fx("cu-cli-legacy");
    write_cli(&f.legacy_cli, "legacy-cli-access");
    let t = usage_script();
    assert_eq!(
        fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home).status,
        Status::Ok
    );
    assert_eq!(bearers(&t), ["Bearer legacy-cli-access"]);
    // A lapsed editor token gives way to a CLI one that has not lapsed (no request
    // with the lapsed one).
    let f = fx("cu-cli-lapsed");
    make_editor(&f.db, &editor(&jwt(NOW_S - 60), "r", "pro"));
    write_cli(&f.cli, &fresh);
    let t = usage_script();
    assert_eq!(
        fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home).status,
        Status::Ok
    );
    assert_eq!(bearers(&t), [format!("Bearer {fresh}")]);
    // A refused editor token: the CLI one is tried next.
    let f = fx("cu-cli-refused");
    make_editor(&f.db, &editor(&jwt(NOW_S + 3600), "r", "pro"));
    write_cli(&f.cli, &fresh);
    let t = Script::default()
        .on(
            Method::Post,
            USAGE_URL,
            vec![json_reply(401, &json!({})), json_reply(200, &usage_body())],
        )
        .on(Method::Post, PLAN_URL, vec![json_reply(200, &json!({}))]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(bearers(&t).len(), 2);
    assert_eq!(bearers(&t)[1], format!("Bearer {fresh}"));
    // A sealed CLI value: never sent; with nothing else, the sealed sentence.
    let f = fx("cu-cli-sealed-only");
    write_cli(&f.cli, SEALED_ACCESS);
    let t = usage_script();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(msg_of(&r), SEALED);
    assert!(t.calls().is_empty());
    // `access_token` is read too; a broken or empty file is no login.
    let f = fx("cu-cli-snake");
    std::fs::create_dir_all(f.cli.parent().unwrap()).unwrap();
    std::fs::write(&f.cli, json!({"access_token": "snake-access"}).to_string()).unwrap();
    std::fs::create_dir_all(f.legacy_cli.parent().unwrap()).unwrap();
    std::fs::write(&f.legacy_cli, b"{not json").unwrap();
    let t = usage_script();
    assert_eq!(
        fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home).status,
        Status::Ok
    );
    assert_eq!(bearers(&t), ["Bearer snake-access"]);
    let f = fx("cu-none");
    write_cli(&f.cli, "  ");
    let t = usage_script();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        (r.status, msg_of(&r)),
        (Status::Unauthenticated, NOT_LOGGED_IN)
    );
}

/// 1.x load(): the XDG editor database before the legacy one; a free editor login of
/// another account than the keyring's gives way to the keyring login; otherwise the
/// editor login is used and the keyring one comes after it.
#[test]
fn sign_in_order() {
    let sub = |s: &str| {
        format!(
            "{}.{}.",
            crate::testkit::b64(br#"{"alg":"none"}"#),
            crate::testkit::b64(format!(r#"{{"exp":{},"sub":"{s}"}}"#, NOW_S + 86_400).as_bytes())
        )
    };
    let f = fx("cu-order");
    make_editor(&f.legacy_db, &editor("legacy-access", "r", "pro"));
    let t = Script::default();
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    let sources = |ctx: &Context<'_>| -> Vec<Source> {
        logins(ctx, &f.home)
            .0
            .into_iter()
            .map(|l| l.source)
            .collect()
    };
    assert_eq!(sources(&ctx), [Source::Editor(f.legacy_db.clone())]);
    make_editor(&f.db, &editor(&sub("editor"), "r", "free"));
    let keys = Keys(
        [(ACCESS_SERVICE, sub("cli"))].into_iter().collect(),
        Mutex::default(),
    );
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[]);
    ctx.keyring = &keys;
    assert_eq!(sources(&ctx), [Source::Keyring]);
    let same = Keys(
        [(ACCESS_SERVICE, sub("editor"))].into_iter().collect(),
        Mutex::default(),
    );
    ctx.keyring = &same;
    assert_eq!(
        sources(&ctx),
        [Source::Editor(f.db.clone()), Source::Keyring]
    );
    // Debug shows the source only.
    let (l, _) = logins(&ctx, &f.home);
    let d = format!("{l:?}");
    assert!(!d.contains("eyJ") && !d.contains(&sub("editor")), "{d}");
}

/// 037c (decision 11): a usage answer the transport refused (over the 1 MiB cap, or not a
/// readable reply) is "Cursor returned unreadable usage data." + `invalid_response`.
#[test]
fn an_unreadable_answer_has_its_own_sentence() {
    for e in [NetError::TooLarge, NetError::Invalid] {
        let f = fx("cu-big");
        make_editor(&f.db, &editor(&jwt(NOW_S + 86_400), "r", "pro"));
        let t = Script::default().on(Method::Post, USAGE_URL, vec![Answer::Fail(e)]);
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
        assert_eq!(
            (r.status, r.failure_kind, msg_of(&r)),
            (
                Status::Error,
                Some(FailureKind::InvalidResponse),
                "Cursor returned unreadable usage data."
            )
        );
        assert_eq!(t.count(Method::Post, PLAN_URL), 0);
    }
}

/// 037 audit M1: a database at `path` built by `sql` (and nothing else), its connection
/// closed.
fn make_raw_db(path: &Path, sql: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let c = rusqlite::Connection::open(path).unwrap();
    c.execute_batch(sql).unwrap();
}

/// The token a hostile `ItemTable` would hand out (and the test must never see).
const PLANTED: &str = "planted-access";

/// 037 audit M1: `ItemTable` as a view runs the view's SQL on the SELECT: no value.
#[test]
fn an_item_table_view_is_no_value() {
    let f = fx("cu-view");
    make_raw_db(
        &f.db,
        &format!(
            "CREATE TABLE t (key TEXT, value TEXT); \
             INSERT INTO t VALUES ('{ACCESS_KEY}', '{PLANTED}'); \
             CREATE VIEW ItemTable AS SELECT key, value FROM t;"
        ),
    );
    // Precondition: plain SQLite reads the planted value through the view.
    let c = rusqlite::Connection::open(&f.db).unwrap();
    let v: String = c
        .query_row(
            "SELECT value FROM ItemTable WHERE key = ?1",
            [ACCESS_KEY],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(v, PLANTED);
    drop(c);
    assert!(no_values(&values_within(&f.db, |_, _| {}, None)));
}

/// 037 audit M1: a recursive view would never return (it hung the whole run): no value,
/// and well within the deadline.
#[test]
fn a_recursive_item_table_view_is_no_value_and_never_hangs() {
    let f = fx("cu-rview");
    make_raw_db(
        &f.db,
        &format!(
            "CREATE VIEW ItemTable AS WITH RECURSIVE c(n) AS \
             (SELECT 1 UNION ALL SELECT n + 1 FROM c) \
             SELECT '{ACCESS_KEY}' AS key, '{PLANTED}' AS value FROM c WHERE n < 0;"
        ),
    );
    let t0 = std::time::Instant::now();
    assert!(no_values(&values_within(&f.db, |_, _| {}, None)));
    assert!(t0.elapsed() < READ_DEADLINE, "{:?}", t0.elapsed());
}

/// 037 audit M1: `ItemTable` as a virtual table (its module's code runs on the read;
/// type `table` in `sqlite_schema`): no value. FTS5 (the audit's case; it also has
/// hidden columns) and R*Tree (no hidden column: only the `CREATE TABLE` check stops it).
#[test]
fn an_item_table_virtual_table_is_no_value() {
    for (tag, module) in [
        ("cu-vtab", "fts5(key, value)"),
        ("cu-rtree", "rtree(id, a, b, +key, +value)"),
    ] {
        let f = fx(tag);
        let cols = if module.starts_with("rtree") {
            "(id, a, b, key, value) VALUES (1, 0, 1, "
        } else {
            "(key, value) VALUES ("
        };
        make_raw_db(
            &f.db,
            &format!(
                "CREATE VIRTUAL TABLE ItemTable USING {module}; \
                 INSERT INTO ItemTable {cols}'{ACCESS_KEY}', '{PLANTED}');"
            ),
        );
        // Preconditions: type `table`, and plain SQLite reads the planted value.
        let c = rusqlite::Connection::open(&f.db).unwrap();
        let kind: String = c
            .query_row(
                "SELECT type FROM sqlite_schema WHERE name = 'ItemTable'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kind, "table", "{module}");
        let v: String = c
            .query_row(
                "SELECT value FROM ItemTable WHERE key = ?1",
                [ACCESS_KEY],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, PLANTED, "{module}");
        drop(c);
        assert!(
            no_values(&values_within(&f.db, |_, _| {}, None)),
            "{module}"
        );
    }
}

/// 037 audit M1: a generated column is an expression of the file run on each read: no
/// value (the table itself is a plain `CREATE TABLE`).
#[test]
fn an_item_table_with_a_generated_column_is_no_value() {
    let f = fx("cu-gen");
    make_raw_db(
        &f.db,
        &format!(
            "CREATE TABLE ItemTable (key TEXT PRIMARY KEY, raw TEXT, value TEXT AS (raw)); \
             INSERT INTO ItemTable (key, raw) VALUES ('{ACCESS_KEY}', '{PLANTED}');"
        ),
    );
    assert!(no_values(&values_within(&f.db, |_, _| {}, None)));
}

/// 037 audit M1: exactly one schema entry of the name (here a trigger shares it; the
/// table alone reads).
#[test]
fn one_schema_entry_named_item_table() {
    let f = fx("cu-twice");
    make_editor(&f.db, &editor("one-access", "r", "pro"));
    assert_eq!(
        values_within(&f.db, |_, _| {}, None)
            .access
            .unwrap()
            .expose(),
        "one-access"
    );
    let c = rusqlite::Connection::open(&f.db).unwrap();
    c.execute_batch(
        "CREATE TABLE t (x); \
         CREATE TRIGGER itemtable AFTER INSERT ON t BEGIN SELECT 1; END;",
    )
    .unwrap();
    drop(c);
    assert!(no_values(&values_within(&f.db, |_, _| {}, None)));
}

/// 037 audit M1: a value is read up to `MAX_VALUE_BYTES` (1 MiB) and no further.
#[test]
fn values_are_capped_at_one_mebibyte() {
    let f = fx("cu-cap");
    let max = usize::try_from(MAX_VALUE_BYTES).unwrap();
    assert_eq!(max, hw_core::json::Limits::DEFAULT.max_bytes);
    let at = "a".repeat(max);
    let over = "b".repeat(max + 1);
    make_db(
        &f.db,
        &[(ACCESS_KEY, at.as_str()), (REFRESH_KEY, over.as_str())],
        false,
    );
    let v = values_within(&f.db, |_, _| {}, None);
    assert_eq!(v.access.unwrap().expose().len(), max);
    assert!(v.refresh.is_none());
    std::fs::remove_file(&f.db).unwrap();
}

/// 037 audit M1: the connection is hardened, each setting read back (the precondition
/// shows SQLite's defaults here are the unsafe ones).
#[test]
fn the_connection_is_hardened() {
    let c = rusqlite::Connection::open_in_memory().unwrap();
    let get = |c: &rusqlite::Connection, n: &str| -> i64 {
        c.pragma_query_value(None, n, |r| r.get(0)).unwrap()
    };
    assert!(!c.db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE).unwrap());
    assert_eq!(
        get(&c, "trusted_schema"),
        1,
        "precondition: the build trusts schemas"
    );
    assert_eq!(get(&c, "query_only"), 0);
    assert_eq!(get(&c, "cell_size_check"), 0);
    assert!(harden(&c));
    // The read-back: an unknown pragma is set without an error, and is never `want`.
    assert!(c.pragma_update(None, "hw_no_such_pragma", false).is_ok());
    assert!(!pragma_is(&c, "hw_no_such_pragma", 0));
    assert!(pragma_is(&c, "query_only", 1));
    assert!(!pragma_is(&c, "query_only", 0));
    assert!(c.db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE).unwrap());
    assert_eq!(get(&c, "trusted_schema"), 0);
    assert_eq!(get(&c, "query_only"), 1);
    assert_eq!(get(&c, "cell_size_check"), 1);
}

/// 037 audit M1: the deadline ends statements that never return, a second one after the
/// first too (SQLite clears an interrupt when a new statement starts), and a read that
/// went past it is no value; on a thread with a test deadline of its own.
#[test]
fn the_deadline_ends_reads_that_never_return() {
    const FOREVER: &str =
        "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c) SELECT count(*) FROM c";
    let limit = std::time::Duration::from_millis(200);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        let t0 = std::time::Instant::now();
        let mut seen = None;
        let r = with_deadline(&c, limit, |c| {
            let first = c.query_row(FOREVER, [], |r| r.get::<_, i64>(0));
            let second = c.query_row(FOREVER, [], |r| r.get::<_, i64>(0));
            seen = Some((first.is_err(), second.is_err()));
            7
        });
        let _ = tx.send((r, seen, t0.elapsed()));
    });
    let (r, seen, took) = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("a read outlived its deadline");
    assert_eq!(seen, Some((true, true)));
    assert_eq!(r, None, "a read past the deadline is no value");
    assert!(took >= limit, "{took:?}");
    assert!(took < limit + std::time::Duration::from_secs(5), "{took:?}");
    // A quick read is not cut.
    let c = rusqlite::Connection::open_in_memory().unwrap();
    assert_eq!(
        with_deadline(&c, READ_DEADLINE, |c| c
            .query_row("SELECT 7", [], |r| r.get::<_, i64>(0))
            .ok()),
        Some(Some(7))
    );
    assert_eq!(READ_DEADLINE, std::time::Duration::from_secs(2));
}
