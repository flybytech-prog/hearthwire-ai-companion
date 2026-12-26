//! Cursor (1.x `providers/cursor.py`, `core/sqlite_store.py`), read-only in every mode
//! (plan §2.5: Cursor write-back is removed; plan Q4, Q6).
//!
//! - Sign-ins, in 1.x order: the Secret Service items `cursor-access-token` /
//!   `cursor-refresh-token` (read only); the editor's `state.vscdb` (the XDG one, then
//!   the legacy `~/.cursor` one; the first with a value is used, and a free editor login
//!   of another account than the keyring's gives way to the keyring one, as 1.x); then
//!   (new in 2.0, plan §1 C, task 030) the Cursor CLI's `auth.json` files.
//! - Cursor 3.27+ seals its editor values (`cursor-safe-storage:`, 030 item 1): a sealed
//!   value is never sent, and one sealed value seals that whole login. With nothing
//!   readable left: "Cursor's editor sign-in is encrypted ...".
//! - `state.vscdb` is opened through `hw_core::foreign::open` (a regular file of the
//!   session user, a link followed as 1.x) and read by SQLite with `mode=ro&immutable=1`
//!   and `PRAGMA query_only`: SQLite takes no lock and never writes the file, a journal, a
//!   `-wal` or a `-shm` (proven by `cursor_tests`). The cost of `immutable`: while Cursor
//!   is writing, a read may see an older value (one not yet out of the `-wal`) or fail;
//!   both read as "no value here".
//! - SQLite cannot read a handle: it opens its file by name, and `/proc/self/fd/N` too is
//!   only a name to it (it follows the link's text; 037b review M1). So the checked handle
//!   only vouches for its name: the kernel's name of the handle (absolute, every link
//!   resolved; a deleted file's ` (deleted)` name is refused) must be a regular file with
//!   the handle's device and inode, before SQLite opens it and again after the reads, and
//!   SQLite opens that name with `SQLITE_OPEN_NOFOLLOW` (a link that appears in it is
//!   refused). What is left: whoever can rename entries in the database's folders (the
//!   session user, as a rule) can swap in another file between the check and SQLite's
//!   open and swap it back before the second check, or plant a FIFO there that holds the
//!   open. 1.x had no check at all (`is_file()`, then the open by name), so this is no
//!   worse than 1.x.
//! - The database's own SQL never runs (037 audit M1). A writer of the file (an editor
//!   extension, say) could make `ItemTable` a view (whose SQL the SELECT would run, a
//!   recursive one never ending), a virtual table (FTS5: its code runs on the read) or a
//!   table with a generated column (an expression run on each read). So, before the
//!   SELECT, `sqlite_schema` must hold exactly one entry of that name, of type `table`,
//!   made by a plain `CREATE TABLE` (not `CREATE VIRTUAL TABLE`), with no hidden or
//!   generated column (`pragma_table_xinfo`); anything else reads as no value.
//!   `PRAGMA trusted_schema=OFF` alone would not do: FTS5 and the built-in functions
//!   count as harmless to SQLite and still run from a view.
//! - The connection is hardened before any read: `SQLITE_DBCONFIG_DEFENSIVE` (rusqlite's
//!   `set_db_config`, no extra feature), `trusted_schema` off, `query_only` and
//!   `cell_size_check` on, each read back.
//! - A deadline (`READ_DEADLINE`, 2 s; a real read takes milliseconds): past it, a
//!   watchdog thread interrupts the connection every `INTERRUPT_EVERY` until the reads
//!   return, and the whole read is no value (also what was read before it fired). rusqlite's `progress_handler` needs its `hooks`
//!   feature, which this build does not enable; `sqlite3_interrupt` (rusqlite's
//!   `InterruptHandle`) is available without one. SQLite clears an interrupt when a new
//!   statement starts with none running, hence the repeat.
//! - The values are capped at `MAX_VALUE_BYTES` (1 MiB) in the SELECT itself:
//!   `octet_length` (SQLite 3.43+) gives the size of a stored text without loading it,
//!   and a longer value is no value. In place of `SQLITE_LIMIT_LENGTH`, which needs
//!   rusqlite's `limits` feature (not enabled either). 1 MiB is what the largest value
//!   read may be anyway: Devin's `windsurfAuthStatus` JSON is refused above 1 MiB by its
//!   parser (`hw_core::json::Limits::DEFAULT`); Cursor's values are JWTs of about 1 KiB.
//! - No refresh in any mode, `--refresh=cursor` included: a refresh would need a write
//!   (the new access token), so it is always skipped and the read-only rule applies (037
//!   decision 5): a token whose JWT expiry has not passed (or that has no JWT expiry) is
//!   sent; an expired, missing or refused token is `paused`, and the next sign-in is
//!   tried (a lapsed editor token gives way to a CLI one that has not lapsed, as
//!   Omarchy's collector does).

use std::fmt::Write as _;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use hw_contract::catalog::MetricId;
use hw_contract::time::Timestamp;
use hw_contract::vocab::FailureKind;
use hw_core::foreign;
use hw_core::json::Limits;
use hw_core::secret::Secret;
use hw_core::storage::Owner;
use hw_core::transport::{HostSet, Method, Reply, Request, Target};
use rusqlite::config::DbConfig;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::base::{
    NetWords, Reading, StatusClass, classify_status, json_object, net_failure, status_failure,
    window,
};
use crate::ctx::{AccountHome, Context};
use crate::parse::{
    jwt_expiration, jwt_payload, non_empty, number, provider_datetime, retry_datetime,
};

pub const USAGE_URL: &str =
    "https://api2.cursor.sh/aiserver.v1.DashboardService/GetCurrentPeriodUsage";
pub const PLAN_URL: &str = "https://api2.cursor.sh/aiserver.v1.DashboardService/GetPlanInfo";

pub const HOSTS: HostSet = HostSet {
    owner: "cursor",
    hosts: &["api2.cursor.sh"],
};

/// The editor's state database (in `<base>/User/globalStorage/`).
pub const STATE_DB: &str = "state.vscdb";
/// The Cursor CLI's sign-in file.
pub const CLI_AUTH: &str = "auth.json";
pub const ACCESS_KEY: &str = "cursorAuth/accessToken";
pub const REFRESH_KEY: &str = "cursorAuth/refreshToken";
pub const MEMBERSHIP_KEY: &str = "cursorAuth/stripeMembershipType";
pub const ACCESS_SERVICE: &str = "cursor-access-token";
pub const REFRESH_SERVICE: &str = "cursor-refresh-token";
/// Cursor 3.27+ sealed values (`cursor-safe-storage:v1:` today).
pub const SEALED_PREFIX: &str = "cursor-safe-storage:";

/// The URI parameters of every `state.vscdb` open (module docs).
const SQLITE_URI_PARAMS: &str = "?mode=ro&immutable=1";
/// The kernel's mark on the name of an open file that was deleted.
const UNLINKED_MARK: &[u8] = b" (deleted)";
/// 1.x's SELECT (the first row of the key), the value kept only when it is a text of at
/// most `?2` bytes (module docs: `octet_length` does not load it).
const SELECT: &str = "SELECT CASE WHEN typeof(value) = 'text' AND octet_length(value) <= ?2 THEN value END FROM main.ItemTable WHERE key = ?1 LIMIT 1";
/// How many schema entries are named `ItemTable` (as SQLite matches names: ASCII case
/// ignored), and whether one of them is a table made by a plain `CREATE TABLE`.
const SCHEMA: &str = "SELECT count(*), coalesce(max(type = 'table' AND substr(sql, 1, 13) = 'CREATE TABLE '), 0) FROM main.sqlite_schema WHERE lower(name) = 'itemtable'";
/// The hidden and generated columns of `ItemTable` (`hidden` 1: a virtual table's,
/// 2 and 3: generated).
const COLUMNS: &str =
    "SELECT count(*) FROM pragma_table_xinfo('ItemTable', 'main') WHERE hidden <> 0";
/// The longest a read of one database may take (module docs).
const READ_DEADLINE: Duration = Duration::from_secs(2);
/// How often a read past its deadline is interrupted again (module docs).
const INTERRUPT_EVERY: Duration = Duration::from_millis(10);
/// The longest value read (module docs).
const MAX_VALUE_BYTES: i64 = 1024 * 1024;

const QUOTA_CHANGED: &str = "Cursor quota response changed.";
/// 037c (decision 11): an answer refused by the transport (over the size cap, or not a
/// readable reply) has its own sentence; 037b used the changed-response one meanwhile.
const WORDS: NetWords = NetWords {
    who: "Cursor",
    unreachable: "Cursor could not be reached.",
    unreadable: "Cursor returned unreadable usage data.",
};
const NOT_LOGGED_IN: &str = "Not logged in. Sign in through Cursor.";
const SEALED: &str = "Cursor's editor sign-in is encrypted and can't be read. Signing in to the Cursor CLI (`agent login`) may help.";
const RATE_LIMITED: &str = "Cursor is rate limited. Try again later.";
const NO_SUBSCRIPTION: &str = "No active Cursor subscription.";

/// Where a sign-in was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// An editor `state.vscdb`.
    Editor(PathBuf),
    /// The Secret Service items.
    Keyring,
    /// A Cursor CLI `auth.json`.
    Cli(PathBuf),
}

/// A readable (unsealed) sign-in; `Debug` shows no token.
pub struct Login {
    /// Empty when the sign-in holds only a refresh token (never used: no refresh).
    access: Secret<String>,
    pub source: Source,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

fn is_sealed(v: Option<&Secret<String>>) -> bool {
    v.is_some_and(|s| s.expose().starts_with(SEALED_PREFIX))
}

/// The three `ItemTable` values of one `state.vscdb` (1.x `SQLiteStateStore.read` for
/// each key: TEXT only, stripped, empty is none). Anything that cannot be read (no file,
/// another user's file, not a database, no table) reads as no value.
#[derive(Default)]
struct StateValues {
    access: Option<Secret<String>>,
    refresh: Option<Secret<String>>,
    membership: Option<Secret<String>>,
}

/// Where `state_values_with` stands (the hook's argument; tests swap files there).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// `foreign::open` gave the checked handle.
    Opened,
    /// The handle's name was taken.
    Named,
    /// The name was checked, right before SQLite opens it.
    Checked,
    /// The three values were read, right before the name is checked again.
    Read,
}

/// The kernel's name of the open `file` (`/proc/self/fd/N`): absolute, with every link
/// resolved. `None` for a deleted file (` (deleted)`) or any other text.
fn name_of(file: &File) -> Option<PathBuf> {
    let name = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()?;
    (name.is_absolute() && !name.as_os_str().as_bytes().ends_with(UNLINKED_MARK)).then_some(name)
}

/// True while `name` (its last part not followed) is a regular file with the device and
/// inode of the open `file`. (The type check is belt and braces: `foreign::open` only
/// gives a regular file, so an equal inode is one.)
fn same_file(name: &Path, file: &File) -> bool {
    let (Ok(at), Ok(held)) = (std::fs::symlink_metadata(name), file.metadata()) else {
        return false;
    };
    at.file_type().is_file() && (at.dev(), at.ino()) == (held.dev(), held.ino())
}

/// The read-only SQLite URI of an absolute name: every byte outside `A-Za-z0-9-._~/`
/// as `%HH` (a `%`, `?` or `#` would otherwise end or change the path).
fn sqlite_uri(name: &Path) -> String {
    let mut uri = String::from("file:");
    for &b in name.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            uri.push(char::from(b));
        } else {
            let _ = write!(uri, "%{b:02X}");
        }
    }
    uri.push_str(SQLITE_URI_PARAMS);
    uri
}

/// Opens `path` read-only (module docs) and reads the sign-in values.
fn state_values(path: &Path, owner: Owner) -> StateValues {
    state_values_with(path, owner, |_, _| {})
}

/// `state_values`; `hook` runs at each `Step` (with the name once there is one).
fn state_values_with(
    path: &Path,
    owner: Owner,
    hook: impl FnMut(Step, Option<&Path>),
) -> StateValues {
    let Some([access, refresh, membership]) =
        items_with(path, owner, [ACCESS_KEY, REFRESH_KEY, MEMBERSHIP_KEY], hook)
    else {
        return StateValues::default();
    };
    StateValues {
        access,
        refresh,
        membership,
    }
}

/// The `ItemTable` values of `keys` in another editor's `state.vscdb` (037c: Devin's
/// `windsurfAuthStatus`), read with every rule of this module: `foreign::open`, the
/// handle's checked name before the open and after the reads, `mode=ro&immutable=1`,
/// `SQLITE_OPEN_NOFOLLOW`, the hardened connection, the plain-table check, the deadline,
/// the one SELECT with its size cap. `None` when nothing could be read; a missing key is
/// `None` in its place.
pub(crate) fn read_items<const N: usize>(
    path: &Path,
    owner: Owner,
    keys: [&str; N],
) -> Option<[Option<Secret<String>>; N]> {
    items_with(path, owner, keys, |_, _| {})
}

/// `read_items`; `hook` runs at each `Step` (with the name once there is one).
fn items_with<const N: usize>(
    path: &Path,
    owner: Owner,
    keys: [&str; N],
    mut hook: impl FnMut(Step, Option<&Path>),
) -> Option<[Option<Secret<String>>; N]> {
    let Ok(Some(file)) = foreign::open(path, owner) else {
        return None;
    };
    hook(Step::Opened, None);
    // SQLite opens by name (module docs): the handle's own name, if it still names it.
    let name = name_of(&file)?;
    hook(Step::Named, Some(&name));
    if !same_file(&name, &file) {
        return None;
    }
    hook(Step::Checked, Some(&name));
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NOFOLLOW
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Ok(conn) = Connection::open_with_flags(sqlite_uri(&name), flags) else {
        return None;
    };
    let values = with_deadline(&conn, READ_DEADLINE, |conn| {
        (harden(conn) && plain_item_table(conn)).then(|| keys.map(|key| value_of(conn, key)))
    })
    .flatten();
    drop(conn);
    let values = values?;
    hook(Step::Read, Some(&name));
    // The values count only if the name still holds the checked file.
    if !same_file(&name, &file) {
        return None;
    }
    drop(file);
    Some(values)
}

/// One `ItemTable` value (1.x `SQLiteStateStore.read`: TEXT only, stripped, empty is
/// none), at most `MAX_VALUE_BYTES` long.
fn value_of(conn: &Connection, key: &str) -> Option<Secret<String>> {
    conn.query_row(SELECT, rusqlite::params![key, MAX_VALUE_BYTES], |row| {
        Ok(match row.get_ref(0)? {
            ValueRef::Text(t) => std::str::from_utf8(t)
                .ok()
                .map(|s| Secret::new(s.trim().to_owned())),
            _ => None,
        })
    })
    .ok()
    .flatten()
    .filter(|s| !s.expose().is_empty())
}

/// Whether pragma `name` reads `want`. SQLite sets an unknown pragma without an error
/// (a silent no-op), and an unknown one reads as no row: false here, so a SQLite that
/// lacks a setting (`trusted_schema` needs 3.31) fails `harden`.
fn pragma_is(conn: &Connection, name: &str, want: i64) -> bool {
    conn.pragma_query_value(None, name, |r| r.get::<_, i64>(0))
        .is_ok_and(|v| v == want)
}

/// Hardens a fresh connection (module docs), each setting read back; false if any did
/// not take.
fn harden(conn: &Connection) -> bool {
    let is = |name: &str, want: i64| pragma_is(conn, name, want);
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .is_ok_and(|on| on)
        && conn.pragma_update(None, "trusted_schema", false).is_ok()
        && conn.pragma_update(None, "query_only", true).is_ok()
        && conn.pragma_update(None, "cell_size_check", true).is_ok()
        && is("trusted_schema", 0)
        && is("query_only", 1)
        && is("cell_size_check", 1)
}

/// True when `ItemTable` is a plain table: one schema entry of that name, a table made
/// by `CREATE TABLE`, no hidden or generated column (module docs).
fn plain_item_table(conn: &Connection) -> bool {
    let entry = conn.query_row(SCHEMA, [], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
    });
    if !matches!(entry, Ok((1, 1))) {
        return false;
    }
    conn.query_row(COLUMNS, [], |r| r.get::<_, i64>(0))
        .is_ok_and(|n| n == 0)
}

/// Runs `read` on `conn` under a deadline (module docs): from `limit` on, a watchdog
/// thread interrupts the connection every `INTERRUPT_EVERY` until `read` returns. `None`
/// when the watchdog fired (whatever `read` got is dropped) or could not be started
/// (nothing is read then).
fn with_deadline<T>(
    conn: &Connection,
    limit: Duration,
    read: impl FnOnce(&Connection) -> T,
) -> Option<T> {
    let handle = conn.get_interrupt_handle();
    let (done, wait) = mpsc::channel::<()>();
    let fired = AtomicBool::new(false);
    let fired_ref = &fired;
    std::thread::scope(|s| {
        let watchdog = std::thread::Builder::new().spawn_scoped(s, move || {
            let mut next = limit;
            while let Err(mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(next) {
                fired_ref.store(true, Ordering::Relaxed);
                handle.interrupt();
                next = INTERRUPT_EVERY;
            }
        });
        let Ok(watchdog) = watchdog else {
            return None;
        };
        let out = read(conn);
        drop(done);
        // Joined first, so a late firing counts too.
        let _ = watchdog.join();
        (!fired.load(Ordering::Relaxed)).then_some(out)
    })
}

/// A keyring item's value (1.x `SecretToolStore.lookup` + `non_empty`).
fn keyring_value(ctx: &Context<'_>, service: &str) -> Option<Secret<String>> {
    let raw = ctx.keyring.lookup(&[("service", service)])?;
    let text = std::str::from_utf8(raw.expose()).ok()?.trim();
    (!text.is_empty()).then(|| Secret::new(text.to_owned()))
}

/// The access token of a Cursor CLI `auth.json` (`accessToken`; `access_token` too).
fn cli_token(path: &Path, ctx: &Context<'_>) -> Option<Secret<String>> {
    let raw = foreign::read(path, ctx.owner).ok()??;
    let doc = hw_core::json::parse_object(raw.expose(), Limits::DEFAULT).ok()?;
    let token = non_empty(doc.get("accessToken")).or_else(|| non_empty(doc.get("access_token")))?;
    Some(Secret::new(token.to_owned()))
}

fn subject(token: Option<&Secret<String>>) -> Option<String> {
    let body = jwt_payload(token?.expose())?;
    non_empty(body.get("sub")).map(str::to_owned)
}

fn take(v: Option<Secret<String>>) -> Secret<String> {
    v.unwrap_or_else(|| Secret::new(String::new()))
}

/// 1.x `CursorAuthStore.load`, then the CLI files: the readable sign-ins in order, and
/// whether a sealed value was seen.
pub fn logins(ctx: &Context<'_>, home: &AccountHome) -> (Vec<Login>, bool) {
    let (dbs, clis): (Vec<&PathBuf>, Vec<&PathBuf>) = home
        .files
        .iter()
        .partition(|p| p.file_name().is_some_and(|n| n == STATE_DB));
    let mut k_access = keyring_value(ctx, ACCESS_SERVICE);
    let mut k_refresh = keyring_value(ctx, REFRESH_SERVICE);
    // One sealed value seals the whole login: the other is not used alone.
    let mut sealed = is_sealed(k_access.as_ref()) || is_sealed(k_refresh.as_ref());
    if sealed {
        k_access = None;
        k_refresh = None;
    }
    let has_keyring = k_access.is_some() || k_refresh.is_some();
    let mut out = Vec::new();
    let mut keyring_used = false;
    for db in dbs {
        let v = state_values(db, ctx.owner);
        if v.access.is_none() && v.refresh.is_none() {
            continue;
        }
        if is_sealed(v.access.as_ref()) || is_sealed(v.refresh.as_ref()) {
            // The editor's sign-in; a readable keyring (CLI) login wins.
            sealed = true;
            break;
        }
        let free = v
            .membership
            .as_ref()
            .is_some_and(|m| m.expose().to_lowercase() == "free");
        let editor_sub = subject(v.access.as_ref());
        let keyring_sub = subject(k_access.as_ref());
        if free
            && editor_sub.is_some()
            && keyring_sub.is_some()
            && editor_sub != keyring_sub
            && has_keyring
        {
            keyring_used = true;
            out.push(Login {
                access: take(k_access.take()),
                source: Source::Keyring,
            });
        } else {
            out.push(Login {
                access: take(v.access),
                source: Source::Editor(db.clone()),
            });
        }
        break;
    }
    if !keyring_used && has_keyring {
        out.push(Login {
            access: take(k_access),
            source: Source::Keyring,
        });
    }
    for cli in clis {
        let Some(t) = cli_token(cli, ctx) else {
            continue;
        };
        if is_sealed(Some(&t)) {
            sealed = true;
            continue;
        }
        out.push(Login {
            access: t,
            source: Source::Cli(cli.clone()),
        });
    }
    (out, sealed)
}

/// Read-only: the token cannot be sent (none, or its JWT expiry has passed).
fn lapsed(l: &Login, now: Timestamp) -> bool {
    l.access.expose().is_empty() || jwt_expiration(l.access.expose()).is_some_and(|e| now >= e)
}

// The error is the reading shown for the account, moved once per run (no boxing).
#[allow(clippy::result_large_err)]
fn post(ctx: &Context<'_>, url: &str, token: &str) -> Result<Reply, Reading> {
    let mut req = Request::get(Target::Declared(url.to_owned()));
    req.method = Method::Post;
    req.body = Some(Secret::new(b"{}".to_vec()));
    req.headers = vec![
        ("Content-Type", Secret::new("application/json".to_owned())),
        ("Authorization", Secret::new(format!("Bearer {token}"))),
        ("Connect-Protocol-Version", Secret::new("1".to_owned())),
    ];
    req.keep_headers = &["retry-after"];
    ctx.transport
        .send(&HOSTS, &req)
        .map_err(|e| net_failure(WORDS, e))
}

/// 1.x `fetch`, read-only (module docs).
pub fn fetch(ctx: &Context<'_>, home: &AccountHome) -> Reading {
    let (logins, sealed) = logins(ctx, home);
    if logins.is_empty() {
        return Reading::unauthenticated(if sealed { SEALED } else { NOT_LOGGED_IN });
    }
    for l in &logins {
        if lapsed(l, ctx.now) {
            continue;
        }
        let reply = match post(ctx, USAGE_URL, l.access.expose()) {
            Ok(r) => r,
            Err(r) => return r,
        };
        match classify_status(reply.status) {
            // Refused, and never refreshed: the next sign-in, else paused.
            StatusClass::Rejected => continue,
            StatusClass::RateLimited => {
                let at = retry_datetime(reply.header("retry-after"), ctx.now);
                return Reading::rate_limited(RATE_LIMITED, at);
            }
            StatusClass::Success => {}
            _ => return map(&reply, None, ctx.now),
        }
        let plan = post(ctx, PLAN_URL, l.access.expose()).ok();
        return map(&reply, plan.as_ref(), ctx.now);
    }
    Reading::paused()
}

/// 1.x `CursorProvider.map`.
pub fn map(usage: &Reply, plan: Option<&Reply>, now: Timestamp) -> Reading {
    if classify_status(usage.status) != StatusClass::Success {
        return status_failure(WORDS, usage.status);
    }
    let changed = || Reading::errored(QUOTA_CHANGED, FailureKind::InvalidResponse);
    let body = json_object(usage);
    if body.as_ref().and_then(|b| b.get("enabled")) == Some(&Value::Bool(false)) {
        return Reading::unauthenticated(NO_SUBSCRIPTION);
    }
    let Some(body) = body else {
        return changed();
    };
    let Some(plan_usage) = body.get("planUsage").and_then(Value::as_object) else {
        return changed();
    };
    let reset = body.get("billingCycleEnd").and_then(provider_datetime);
    let pct = |k: &str| plan_usage.get(k).and_then(number);
    let mut total = pct("totalPercentUsed");
    if total.is_none()
        && let Some(limit) = pct("limit").filter(|l| *l > 0.0)
    {
        let spent = pct("totalSpend").unwrap_or_else(|| limit - pct("remaining").unwrap_or(limit));
        total = Some(spent / limit * 100.0);
    }
    let windows: Vec<_> = [
        (MetricId::TotalUsage, "Total Usage", total),
        (MetricId::AutoUsage, "Auto Usage", pct("autoPercentUsed")),
        (MetricId::ApiUsage, "API Usage", pct("apiPercentUsed")),
    ]
    .into_iter()
    .filter_map(|(m, caption, v)| window(m, caption, v?, reset))
    .collect();
    if windows.is_empty() {
        return changed();
    }
    let plan = plan
        .filter(|p| classify_status(p.status) == StatusClass::Success)
        .and_then(json_object)
        .and_then(|b| {
            let info = b.get("planInfo")?.as_object()?;
            non_empty(info.get("planName")).map(str::to_owned)
        });
    Reading::ok_usage(plan, windows, None, now)
}

#[cfg(test)]
#[path = "cursor_tests.rs"]
mod tests;
