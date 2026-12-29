//! One usage run: the accounts of each requested provider, their readings (in parallel,
//! as 1.x `collect_snapshot`), the last-good cache, and the reports in catalog order.
//!
//! Accounts (plan M, §7 Omarchy notes; 037c: several per provider), in this order:
//! 1. The env home, when its variable is set (absolute after `~` expansion):
//!    `$CLAUDE_CONFIG_DIR`, `$CODEX_HOME`, `$GROK_HOME` (new in 2.0). `source: env`, never
//!    `primary` (Omarchy: these variables select an added account, so honouring them as
//!    primary would make whichever account launched the shell look like the primary).
//!    It comes first because it is the account 1.x read (v2 prints one account per
//!    provider: the first).
//! 2. The default home (`~/.claude`, `~/.codex`, ...): `source: default`, `primary`.
//!    Listed when it (or one of its sign-in files) exists, or when no other account was
//!    found (so a provider with nothing signed in still shows its one "Not logged in").
//! 3. Omarchy's registry (`registry.rs`; Claude, Codex and Grok only, vm-agy Part B):
//!    `source: omarchy`, read-only, labels and folders only, never a token. A registry
//!    entry with an empty `home` is Omarchy's primary, `~/.<provider>`: `primary`. A
//!    registry Claude account's sign-in is read at its `login`, not at `home`. A registry
//!    of fewer than 2 accounts is none (037 decision 24).
//!
//! A v3 run lists them with `accounts_for_run` (037 decisions 22, 23 and the addition to
//! brief-fix2-d): Omarchy's shared registry lock is taken before the registry read and,
//! for Claude, held until every listed account's sign-in file has been read
//! (`Plan::ReadAhead`, `claude::read_ahead`); it is dropped at the end of `listed`, before
//! the first request. When the lock is busy or unsafe, the registry's accounts (every card
//! marked `source: omarchy`) are `Plan::CachedOnly`: nothing of them is read or fetched,
//! `read_account` gives their last good reading, stale, with the provider's "another
//! process" sentence; `keep_cached` leaves out one without a cached reading (but never
//! every card of the provider).
//!
//! An env home that is the default folder (review L1) is the default account: `default`
//! and `primary`, never an `env` account beside it.
//!
//! Joins, in two passes (037d: the registry's order does not matter):
//! 1. The same folder found twice (its `account.key`, over the canonical folder) is one
//!    account: a registry entry for a home already listed marks it `source: omarchy`,
//!    gives it the registry's label (so the default card carries the primary's label),
//!    makes it `primary` when the entry is the primary, and keeps its place. Claude: its
//!    sign-in is then read at the registry's `login` (an unseated primary's login is
//!    `accounts/claude/.primary`, while `~/.claude` holds the seated account's; the
//!    seated account's card reads `~/.claude` under its own key, so the two stay two
//!    cards, each keyed by its registry `home`).
//! 2. Claude (review L2): an account whose sign-in file is in the same folder as one
//!    listed before it is that account; a registry entry joined that way gives an unmarked
//!    card its label and `source: omarchy`. The card keeps its own folder.
//!
//! A v2 run reads one account per provider, the first of the env and default accounts,
//! and no registry (`first_account`: 1.x parity).
//!
//! Per provider:
//! - Claude: `<dir>/.credentials.json`.
//! - Codex: `<dir>/auth.json`; the default account tries `~/.config/codex/auth.json`
//!   first (1.x).
//! - Grok: `<dir>/auth.json` (1.x `~/.grok`).
//! - Cursor: `~/.cursor` as the account folder; its sign-ins, in order, the editor's
//!   `<config>/Cursor/User/globalStorage/state.vscdb`, the legacy
//!   `~/.cursor/User/globalStorage/state.vscdb`, then the Cursor CLI's
//!   `<config>/cursor/auth.json` and `~/.cursor/auth.json` (plan §1 C).
//! - Copilot: `<config>/github-copilot` as the account folder; its sign-ins
//!   `<config>/github-copilot/apps.json`, `hosts.json`, then the GitHub CLI's
//!   `<config>/gh/hosts.yml` (and the keyring, in `copilot.rs`).
//! - Devin (037c): `<data>/devin` as the account folder; its sign-ins
//!   `<data>/devin/credentials.toml`, then the editor's
//!   `<config>/Devin/User/globalStorage/state.vscdb` and `<config>/devin/...` (1.x).
//! - Antigravity (037c): the `agy` CLI's own folder `~/.gemini/antigravity-cli`, the one
//!   account (no registry, no `$AGY_DIR`); no file is read here, `agy` reads it itself
//!   (`antigravity.rs`).
//! - `<config>` is `$XDG_CONFIG_HOME` (absolute only), else `~/.config`; `<data>` is
//!   `$XDG_DATA_HOME` (absolute only), else `~/.local/share`.
//! - `account.key` is over the canonical folder path (the path as given when it does not
//!   exist); `label` is the registry's label, else "Default" for the default home, else
//!   the folder name, else the neutral "Account N" (N = its place among the provider's
//!   accounts; 035 decision). A label never holds an `@` (`Label`).

use std::path::{Path, PathBuf};

use hw_contract::catalog::ProviderId;
use hw_contract::model::{Account, AccountKey, AccountSource, Label, Report};
use hw_core::discovery::{EnvValues, expand_home};

use crate::base::Reading;
use crate::cache;
use crate::ctx::{AccountHome, Context, Plan};

/// The "not logged in" reading of a provider with no home to look in (no HOME at all).
fn not_logged_in(p: ProviderId) -> Reading {
    Reading::unauthenticated(match p {
        ProviderId::Claude => crate::claude::NOT_LOGGED_IN,
        ProviderId::Codex => crate::codex::NOT_LOGGED_IN,
        ProviderId::Grok => crate::grok::NOT_LOGGED_IN,
        ProviderId::Cursor => crate::cursor::NOT_LOGGED_IN,
        ProviderId::Devin => crate::devin::NOT_LOGGED_IN,
        ProviderId::Antigravity => crate::antigravity::NOT_LOGGED_IN,
        ProviderId::Copilot => crate::copilot::NOT_LOGGED_IN,
    })
}

fn key_of(dir: &Path) -> AccountKey {
    // A folder that does not exist (yet): the path as given, without `.` parts or a
    // trailing slash (review L1: `~/.claude/` is `~/.claude`).
    let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.components().collect());
    AccountKey::from_canonical_home(canon.as_os_str().as_encoded_bytes())
        .or_else(|_| AccountKey::from_canonical_home(b"/"))
        .unwrap_or_else(|_| unreachable!("a fixed path hashes"))
}

/// The label of the `n`th (1-based) account of a provider.
pub fn label_for(source: AccountSource, dir: &Path, n: usize) -> Label {
    let named = match source {
        AccountSource::Default => Label::new("Default").ok(),
        _ => dir
            .file_name()
            .and_then(|f| f.to_str())
            .and_then(|f| Label::new(f).ok()),
    };
    named.unwrap_or_else(|| {
        Label::new(&format!("Account {n}")).unwrap_or_else(|_| unreachable!("a short label"))
    })
}

fn env_dir(env: &dyn EnvValues, name: &str, home: Option<&Path>) -> Option<PathBuf> {
    expand_home(&env.value(name)?, home)
}

/// 1.x `XDG_CONFIG_HOME` (absolute only), else `~/.config`.
fn config_dir(env: &dyn EnvValues, home: Option<&Path>) -> Option<PathBuf> {
    env_dir(env, "XDG_CONFIG_HOME", home).or_else(|| home.map(|h| h.join(".config")))
}

/// 1.x `XDG_DATA_HOME` (absolute only), else `~/.local/share`.
fn data_dir(env: &dyn EnvValues, home: Option<&Path>) -> Option<PathBuf> {
    env_dir(env, "XDG_DATA_HOME", home).or_else(|| home.map(|h| h.join(".local/share")))
}

/// The `agy` CLI's own folder below a HOME (`antigravity.rs` links it into the scratch
/// HOME it runs `agy` in).
pub const AGY_FOLDER: &str = ".gemini/antigravity-cli";

/// One account found, before keys and labels are set.
struct Found {
    dir: PathBuf,
    source: AccountSource,
    files: Vec<PathBuf>,
    label: Option<Label>,
    primary: bool,
}

/// The sign-in files of a Claude, Codex or Grok folder (an env or registry home).
fn files_in(provider: ProviderId, dir: &Path) -> Vec<PathBuf> {
    match provider {
        ProviderId::Claude => vec![dir.join(crate::claude::CREDENTIALS_FILE)],
        ProviderId::Codex | ProviderId::Grok => vec![dir.join(crate::grok::AUTH_FILE)],
        _ => Vec::new(),
    }
}

/// The variable that names a provider's home, as 1.x reads it, plus `GROK_HOME` (2.0,
/// 037c: Omarchy selects a Grok account by it).
pub fn env_name(provider: ProviderId) -> Option<&'static str> {
    match provider {
        ProviderId::Claude => Some("CLAUDE_CONFIG_DIR"),
        ProviderId::Codex => Some("CODEX_HOME"),
        ProviderId::Grok => Some("GROK_HOME"),
        _ => None,
    }
}

/// The default account of `provider`: its folder and sign-in files.
fn default_account(
    provider: ProviderId,
    env: &dyn EnvValues,
    h: &Path,
) -> Option<(PathBuf, Vec<PathBuf>)> {
    let state_db = |base: &Path| {
        base.join("User/globalStorage")
            .join(crate::cursor::STATE_DB)
    };
    Some(match provider {
        ProviderId::Claude => {
            let d = h.join(".claude");
            let f = files_in(provider, &d);
            (d, f)
        }
        ProviderId::Codex => (
            h.join(".codex"),
            vec![
                h.join(".config/codex/auth.json"),
                h.join(".codex/auth.json"),
            ],
        ),
        ProviderId::Grok => {
            let d = h.join(".grok");
            let f = files_in(provider, &d);
            (d, f)
        }
        ProviderId::Cursor => {
            let config = config_dir(env, Some(h))?;
            (
                h.join(".cursor"),
                vec![
                    state_db(&config.join("Cursor")),
                    state_db(&h.join(".cursor")),
                    config.join("cursor").join(crate::cursor::CLI_AUTH),
                    h.join(".cursor").join(crate::cursor::CLI_AUTH),
                ],
            )
        }
        ProviderId::Copilot => {
            let config = config_dir(env, Some(h))?;
            let dir = config.join("github-copilot");
            let files = vec![
                dir.join("apps.json"),
                dir.join("hosts.json"),
                config.join("gh/hosts.yml"),
            ];
            (dir, files)
        }
        ProviderId::Devin => {
            let config = config_dir(env, Some(h))?;
            let dir = data_dir(env, Some(h))?.join("devin");
            let files = vec![
                dir.join(crate::devin::CREDENTIALS_FILE),
                state_db(&config.join("Devin")),
                state_db(&config.join("devin")),
            ];
            (dir, files)
        }
        ProviderId::Antigravity => (h.join(AGY_FOLDER), Vec::new()),
    })
}

/// What reads a Claude sign-in ahead (`claude::read_ahead`; a test passes one that also
/// looks at the lock).
pub(crate) type ReadAheadFn = dyn Fn(&Path, hw_core::storage::Owner) -> crate::ctx::SignIn;

/// The accounts a v3 usage run reads (037 decisions 22-24, module docs):
/// - Omarchy's shared registry lock is taken (`registry::listing`) before the registry is
///   read and held while Claude's local sign-ins are read (each account's first sign-in
///   file, `Plan::ReadAhead`); it is released when this returns, before any request.
/// - Busy or unsafe: the registry's accounts are listed but `Plan::CachedOnly` (nothing
///   of them read or fetched), the other accounts as usual.
pub fn accounts_for_run(
    provider: ProviderId,
    env: &dyn EnvValues,
    home: Option<&Path>,
    owner: hw_core::storage::Owner,
    wait: std::time::Duration,
) -> Vec<AccountHome> {
    listed(
        provider,
        env,
        home,
        owner,
        wait,
        Some(&crate::claude::read_ahead),
    )
}

pub(crate) fn listed(
    provider: ProviderId,
    env: &dyn EnvValues,
    home: Option<&Path>,
    owner: hw_core::storage::Owner,
    wait: std::time::Duration,
    read_ahead: Option<&ReadAheadFn>,
) -> Vec<AccountHome> {
    // Omarchy's registry lock starts here (when there is a registry and a lock file)...
    let mut listing = crate::registry::listing(provider, env, home, owner, wait);
    let entries = std::mem::take(&mut listing.entries);
    let mut homes = accounts_with(provider, env, home, entries);
    if listing.busy {
        for h in homes
            .iter_mut()
            .filter(|h| h.account.source == AccountSource::Omarchy)
        {
            h.plan = Plan::CachedOnly;
        }
    } else if let Some(read) = read_ahead.filter(|_| provider == ProviderId::Claude) {
        for h in &mut homes {
            if let Some(f) = h.files.first() {
                h.plan = Plan::ReadAhead(read(f, owner));
            }
        }
    }
    // ...and ends here, before any request of the run.
    drop(listing);
    homes
}

/// The one account a v2 run reads (037c review M2): the first of the env and default
/// accounts, without Omarchy's registry (1.x read no registry; 037d: the registry's
/// primary would move v2's Claude read to `.primary`).
pub fn first_account(
    provider: ProviderId,
    env: &dyn EnvValues,
    home: Option<&Path>,
) -> Vec<AccountHome> {
    let mut v = accounts_with(provider, env, home, Vec::new());
    v.truncate(1);
    v
}

fn accounts_with(
    provider: ProviderId,
    env: &dyn EnvValues,
    home: Option<&Path>,
    registry: Vec<crate::registry::Entry>,
) -> Vec<AccountHome> {
    let mut found: Vec<Found> = Vec::new();
    let default = home.and_then(|h| default_account(provider, env, h));
    let env_home = env_name(provider).and_then(|n| env_dir(env, n, home));
    // 037c review L1: an env home that is the default folder is the default account.
    let env_is_default = env_home
        .as_ref()
        .zip(default.as_ref())
        .is_some_and(|(e, (d, _))| key_of(e) == key_of(d));
    if let Some(dir) = env_home.filter(|_| !env_is_default) {
        found.push(Found {
            files: files_in(provider, &dir),
            dir,
            source: AccountSource::Env,
            label: None,
            primary: false,
        });
    }
    if let Some((dir, files)) = default {
        let exists = dir.exists() || files.iter().any(|f| f.exists());
        if exists || env_is_default || (found.is_empty() && registry.is_empty()) {
            found.push(Found {
                dir,
                source: AccountSource::Default,
                files,
                label: None,
                primary: true,
            });
        }
    }
    for e in registry {
        let files = match &e.login {
            Some(login) => files_in(provider, login),
            None => files_in(provider, &e.home),
        };
        found.push(Found {
            dir: e.home,
            source: AccountSource::Omarchy,
            files,
            label: e.label,
            primary: e.primary,
        });
    }
    let joined = join_by_folder(provider, found);
    join_by_sign_in(provider, joined)
}

/// The first pass (module docs): the same folder (its key) found twice is one account; a
/// registry entry marks the one listed (its label, `omarchy`, primary when it is the
/// registry's primary; Claude: its sign-in at the registry's `login`).
fn join_by_folder(provider: ProviderId, found: Vec<Found>) -> Vec<AccountHome> {
    let mut out: Vec<AccountHome> = Vec::new();
    for f in found {
        let key = key_of(&f.dir);
        if let Some(seen) = out.iter_mut().find(|a| a.account.key == key) {
            if f.source == AccountSource::Omarchy {
                seen.account.source = AccountSource::Omarchy;
                seen.account.primary |= f.primary;
                if let Some(l) = f.label {
                    seen.account.label = l;
                }
                // Claude: the sign-in is at the registry's `login`. Codex keeps the
                // default's 1.x file order.
                if provider == ProviderId::Claude {
                    seen.files = f.files;
                }
            }
            continue;
        }
        let n = out.len() + 1;
        let label = f.label.unwrap_or_else(|| label_for(f.source, &f.dir, n));
        out.push(AccountHome {
            provider,
            account: Account {
                key,
                label,
                source: f.source,
                primary: f.primary,
            },
            home: f.dir,
            files: f.files,
            plan: Plan::Fetch,
        });
    }
    out
}

/// The second pass, Claude only (037c review L2): an account whose sign-in is in the
/// folder of one listed before it is that account (one card, one request); a registry
/// account joined that way gives an unmarked card its label and `omarchy`. After the
/// first pass, so the registry's order does not matter.
fn join_by_sign_in(provider: ProviderId, accounts: Vec<AccountHome>) -> Vec<AccountHome> {
    let mut out: Vec<AccountHome> = Vec::new();
    for a in accounts {
        let sign_in = claude_sign_in(provider, &a.files);
        let seen = sign_in.as_ref().and_then(|s| {
            out.iter_mut()
                .find(|o| claude_sign_in(provider, &o.files).as_ref() == Some(s))
        });
        let Some(seen) = seen else {
            out.push(a);
            continue;
        };
        seen.account.primary |= a.account.primary;
        if a.account.source == AccountSource::Omarchy
            && seen.account.source != AccountSource::Omarchy
        {
            seen.account.source = AccountSource::Omarchy;
            seen.account.label = a.account.label;
        }
    }
    out
}

/// Claude: the canonical folder of an account's sign-in file (review L2); `None` for the
/// other providers.
fn claude_sign_in(provider: ProviderId, files: &[PathBuf]) -> Option<PathBuf> {
    if provider != ProviderId::Claude {
        return None;
    }
    let dir = files.first()?.parent()?;
    Some(std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()))
}

/// The account a provider is reported under when no home is known at all (no HOME):
/// its first installation indicator as the folder.
fn no_home_account(provider: ProviderId, home: Option<&Path>) -> Account {
    let dir = provider
        .entry()
        .installation_indicators
        .first()
        .and_then(|i| expand_home(i, home))
        .unwrap_or_else(|| PathBuf::from("/"));
    Account {
        key: key_of(&dir),
        label: label_for(AccountSource::Default, &dir, 1),
        source: AccountSource::Default,
        primary: true,
    }
}

/// The reading of one account: the 15 s probe reuse, else the provider; a good reading is
/// stored; with `schema3`, a failure keeps the last good numbers as stale (v2 stays as
/// 1.x printed it).
pub fn read_account(ctx: &Context<'_>, home: &AccountHome, schema3: bool) -> Reading {
    let key = &home.account.key;
    let last = cache::load(ctx.dirs, ctx.owner, home.provider, key);
    // Omarchy's registry lock was busy: nothing is read or fetched, the last good
    // numbers are shown stale (module docs).
    if matches!(home.plan, Plan::CachedOnly) {
        return cache::merge(registry_busy(), last, ctx.now);
    }
    let fresh = match cache::reuse(ctx.dirs, ctx.owner, home.provider, key, ctx.now) {
        Some(r) => r,
        None => {
            let r = match home.provider {
                ProviderId::Claude => crate::claude::fetch(ctx, home),
                ProviderId::Codex => crate::codex::fetch(ctx, home),
                ProviderId::Grok => crate::grok::fetch(ctx, home),
                ProviderId::Cursor => crate::cursor::fetch(ctx, home),
                ProviderId::Copilot => crate::copilot::fetch(ctx, home),
                ProviderId::Devin => crate::devin::fetch(ctx, home),
                ProviderId::Antigravity => crate::antigravity::fetch(ctx, home),
            };
            cache::store(ctx.dirs, ctx.owner, home.provider, key, &r);
            r
        }
    };
    if schema3 {
        cache::merge(fresh, last, ctx.now)
    } else {
        fresh
    }
}

/// The reading of an account that Omarchy's busy (or unsafe) registry lock left
/// unread (Claude, Codex, Grok): one sentence for all three, transient (038 decision 2).
fn registry_busy() -> Reading {
    Reading::errored(
        hw_contract::vocab::OMARCHY_SWITCHING,
        hw_contract::vocab::FailureKind::Transient,
    )
}

/// 1.x `_safe_fetch`'s reading after a panic. A panic in one account's thread unwinds that
/// thread only (the release profile has `panic = "unwind"`, 037 decision 7); `main`'s
/// panic hook prints one fixed stderr line, never the payload.
fn could_not_refresh(p: ProviderId) -> Reading {
    let sentence = match p {
        ProviderId::Claude => "Claude Code could not be refreshed.",
        ProviderId::Codex => "Codex could not be refreshed.",
        ProviderId::Cursor => "Cursor could not be refreshed.",
        ProviderId::Antigravity => "Antigravity could not be refreshed.",
        ProviderId::Copilot => "GitHub Copilot could not be refreshed.",
        ProviderId::Devin => "Devin could not be refreshed.",
        ProviderId::Grok => "Grok could not be refreshed.",
    };
    Reading::errored(sentence, hw_contract::vocab::FailureKind::Transient)
}

/// The coordinator's addition to brief-fix2-d: an account left `CachedOnly` is shown only
/// with a last good reading to show; one without is left out, unless that would leave
/// the provider with no card (then the first stays, with the busy sentence alone).
fn keep_cached(ctx: &Context<'_>, homes: &mut Vec<AccountHome>) {
    let keep: Vec<bool> = homes
        .iter()
        .map(|h| {
            !matches!(h.plan, Plan::CachedOnly)
                || cache::load(ctx.dirs, ctx.owner, h.provider, &h.account.key).is_some()
        })
        .collect();
    if keep.iter().any(|k| *k) {
        let mut k = keep.into_iter();
        homes.retain(|_| k.next().unwrap_or(true));
    } else {
        homes.truncate(1);
    }
}

/// What reads one account: `read_account` (a test passes one that panics).
type ReadFn = dyn Fn(&Context<'_>, &AccountHome, bool) -> Reading + Sync;

/// The reports of `providers` (catalog order kept by the caller), every account read in
/// parallel. An account whose read panics is reported as "<name> could not be refreshed."
/// and the others still report (1.x `_safe_fetch`).
pub fn reports(
    ctx: &Context<'_>,
    env: &dyn EnvValues,
    home: Option<&Path>,
    providers: &[ProviderId],
    schema3: bool,
) -> Vec<Report> {
    // Plan §2.5, 037c review L5: 1.x's Antigravity token cache goes on every usage run
    // (2.0 reads Antigravity only through `agy`), whether or not Antigravity is read.
    crate::cache::remove_legacy_antigravity(ctx.dirs, ctx.owner);
    reports_with(
        ctx,
        env,
        home,
        providers,
        schema3,
        crate::registry::REGISTRY_LOCK_WAIT,
        &read_account,
    )
}

fn reports_with(
    ctx: &Context<'_>,
    env: &dyn EnvValues,
    home: Option<&Path>,
    providers: &[ProviderId],
    schema3: bool,
    registry_wait: std::time::Duration,
    read: &ReadFn,
) -> Vec<Report> {
    enum Job {
        Read(AccountHome),
        NoHome(ProviderId, Account),
    }
    let mut jobs = Vec::new();
    for &p in providers {
        // 037c review M2: v2 prints only the first account, so only it is read.
        let homes = if !schema3 {
            first_account(p, env, home)
        } else {
            let mut homes = accounts_for_run(p, env, home, ctx.owner, registry_wait);
            keep_cached(ctx, &mut homes);
            homes
        };
        if homes.is_empty() {
            jobs.push(Job::NoHome(p, no_home_account(p, home)));
        }
        jobs.extend(homes.into_iter().map(Job::Read));
    }
    std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|j| {
                s.spawn(move || match j {
                    Job::Read(h) => read(ctx, h, schema3),
                    Job::NoHome(p, _) => not_logged_in(*p),
                })
            })
            .collect();
        handles
            .into_iter()
            .zip(&jobs)
            .map(|(h, j)| {
                let (p, account) = match j {
                    Job::Read(h) => (h.provider, h.account.clone()),
                    Job::NoHome(p, a) => (*p, a.clone()),
                };
                h.join()
                    .unwrap_or_else(|_| could_not_refresh(p))
                    .into_report(p, account)
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::accounts;
    use std::collections::BTreeMap;

    struct Env(BTreeMap<&'static str, String>);
    impl EnvValues for Env {
        fn value(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
        fn search_path(&self) -> String {
            String::new()
        }
    }

    /// 037 decision 7 (1.x `_safe_fetch`): a provider that panics is an error ("<name>
    /// could not be refreshed.", transient) and every other account still reports.
    #[test]
    fn a_panicking_provider_is_an_error_alone() {
        use crate::testkit::{Script, context, dirs_in, scratch, ts};
        use hw_contract::vocab::{FailureKind, Status};
        let s = scratch("run-panic");
        let home = s.join("home");
        for d in [".claude", ".codex"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let dirs = dirs_in(&s);
        let t = Script::default();
        let now = ts("2027-01-15T00:00:00Z");
        let ctx = context(&t, &dirs, now, &[]);
        let read = move |_: &Context<'_>, h: &AccountHome, _: bool| match h.provider {
            ProviderId::Claude => panic!("a provider bug"),
            _ => Reading::ok_usage(None, Vec::new(), None, now),
        };
        let providers = [ProviderId::Claude, ProviderId::Codex, ProviderId::Devin];
        let got = reports_with(
            &ctx,
            &Env(BTreeMap::new()),
            Some(&home),
            &providers,
            true,
            crate::registry::REGISTRY_LOCK_WAIT,
            &read,
        );
        let seen: Vec<_> = got
            .iter()
            .map(|r| {
                (
                    r.provider,
                    r.status,
                    r.failure_kind,
                    r.message.as_ref().map(|m| m.as_str().to_owned()),
                )
            })
            .collect();
        assert_eq!(
            seen,
            vec![
                (
                    ProviderId::Claude,
                    Status::Error,
                    Some(FailureKind::Transient),
                    Some("Claude Code could not be refreshed.".to_owned())
                ),
                (ProviderId::Codex, Status::Ok, None, None),
                (ProviderId::Devin, Status::Ok, None, None),
            ]
        );
    }

    #[test]
    fn accounts_and_labels() {
        let home = Path::new("/hw-test/home");
        let none = Env(BTreeMap::new());
        let c = accounts(ProviderId::Claude, &none, Some(home));
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].home, home.join(".claude"));
        assert_eq!(c[0].files, vec![home.join(".claude/.credentials.json")]);
        assert_eq!(c[0].account.label.as_str(), "Default");
        assert_eq!(c[0].account.source, AccountSource::Default);
        assert!(c[0].account.primary);
        assert_eq!(
            c[0].account.key,
            AccountKey::from_canonical_home(b"/hw-test/home/.claude").unwrap()
        );
        let env = Env(BTreeMap::from([
            ("CLAUDE_CONFIG_DIR", "~/work-claude".to_owned()),
            ("CODEX_HOME", "/x/me@example".to_owned()),
        ]));
        let c = accounts(ProviderId::Claude, &env, Some(home));
        assert_eq!(c[0].home, home.join("work-claude"));
        assert_eq!(c[0].account.label.as_str(), "work-claude");
        assert_eq!(c[0].account.source, AccountSource::Env);
        assert!(!c[0].account.primary);
        // A folder name that is no label (an email) gets the neutral label.
        let x = accounts(ProviderId::Codex, &env, Some(home));
        assert_eq!(x[0].account.label.as_str(), "Account 1");
        assert_eq!(x[0].files, vec![PathBuf::from("/x/me@example/auth.json")]);
        let d = accounts(ProviderId::Codex, &none, Some(home));
        assert_eq!(
            d[0].files,
            vec![
                home.join(".config/codex/auth.json"),
                home.join(".codex/auth.json")
            ]
        );
        assert_eq!(d[0].home, home.join(".codex"));
        // A relative env home is not used (2.0: absolute paths only).
        let rel = Env(BTreeMap::from([(
            "CLAUDE_CONFIG_DIR",
            "rel/dir".to_owned(),
        )]));
        assert_eq!(
            accounts(ProviderId::Claude, &rel, Some(home))[0].home,
            home.join(".claude")
        );
        assert_eq!(
            label_for(AccountSource::Env, Path::new("/"), 2).as_str(),
            "Account 2"
        );
    }

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn summary(a: &[AccountHome]) -> Vec<(String, AccountSource, bool)> {
        a.iter()
            .map(|h| {
                (
                    h.account.label.as_str().to_owned(),
                    h.account.source,
                    h.account.primary,
                )
            })
            .collect()
    }

    /// 037c (plan M, §7): the env home first (`source: env`, never primary), the default
    /// home (primary, only when it exists or nothing else was found), then Omarchy's
    /// registry (`source: omarchy`, its labels, never an email); the same folder twice is
    /// one account; a registry Claude account's sign-in is read at its `login`.
    #[test]
    fn several_accounts_per_provider() {
        use crate::testkit::scratch;
        let s = scratch("run-multi");
        let home = s.join("home");
        let state = s.join("state");
        let reg = state.join("omarchy/agents/accounts");
        let work = s.join("accounts/claude/work");
        let login = s.join("logins/work");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        write(
            &reg.join("claude.json"),
            &serde_json::json!({"accounts": [
                {"id": "work", "label": "Work", "email": "me@example",
                 "home": work.to_str().unwrap(), "login": login.to_str().unwrap()},
                {"id": "main", "label": "me@example",
                 "home": home.join(".claude").to_str().unwrap()},
            ]})
            .to_string(),
        );
        let env = Env(BTreeMap::from([
            ("XDG_STATE_HOME", state.display().to_string()),
            (
                "CLAUDE_CONFIG_DIR",
                s.join("env-claude").display().to_string(),
            ),
        ]));
        let c = accounts(ProviderId::Claude, &env, Some(&home));
        assert_eq!(
            summary(&c),
            vec![
                ("env-claude".to_owned(), AccountSource::Env, false),
                // The default home, marked by the registry; its email label is dropped.
                ("Default".to_owned(), AccountSource::Omarchy, true),
                ("Work".to_owned(), AccountSource::Omarchy, false),
            ]
        );
        assert_eq!(c[2].home, work);
        assert_eq!(c[2].files, vec![login.join(".credentials.json")]);
        let keys: Vec<_> = c.iter().map(|a| a.account.key.clone()).collect();
        assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
        // GROK_HOME is an env account; registry Grok homes.
        let gh = s.join("grok-b");
        write(
            &reg.join("grok.json"),
            &serde_json::json!({"accounts": [
                {"label": "B", "home": gh.to_str().unwrap()},
                {"label": "C", "home": s.join("grok-c").to_str().unwrap()},
            ]})
            .to_string(),
        );
        let env = Env(BTreeMap::from([
            ("XDG_STATE_HOME", state.display().to_string()),
            ("GROK_HOME", s.join("grok-a").display().to_string()),
        ]));
        let g = accounts(ProviderId::Grok, &env, Some(&home));
        assert_eq!(
            summary(&g),
            vec![
                ("grok-a".to_owned(), AccountSource::Env, false),
                ("B".to_owned(), AccountSource::Omarchy, false),
                ("C".to_owned(), AccountSource::Omarchy, false),
            ]
        );
        assert_eq!(g[1].files, vec![gh.join("auth.json")]);
        // 037 decision 24: a registry of one account is none.
        write(
            &reg.join("grok.json"),
            &serde_json::json!({"accounts": [{"label": "B", "home": gh.to_str().unwrap()}]})
                .to_string(),
        );
        assert_eq!(
            summary(&accounts(ProviderId::Grok, &env, Some(&home))),
            vec![("grok-a".to_owned(), AccountSource::Env, false)]
        );
        // 037d (vm-agy Part B 1): Omarchy keeps no agy accounts; an `agy.json` is not read.
        write(
            &reg.join("agy.json"),
            &serde_json::json!({"accounts": [{"label": "Other", "home": s.join("agy-b").to_str().unwrap()}]})
                .to_string(),
        );
        let a = accounts(ProviderId::Antigravity, &env, Some(&home));
        assert_eq!(
            summary(&a),
            vec![("Default".to_owned(), AccountSource::Default, true)]
        );
        assert_eq!(a[0].home, home.join(".gemini/antigravity-cli"));
        assert!(a[0].files.is_empty());
        // Nothing found at all: the one default account (so "Not logged in" shows).
        let none = Env(BTreeMap::new());
        let d = accounts(ProviderId::Devin, &none, Some(&home));
        assert_eq!(
            summary(&d),
            vec![("Default".to_owned(), AccountSource::Default, true)]
        );
        assert_eq!(d[0].home, home.join(".local/share/devin"));
        // No primary is made up: with only env and registry accounts there is none.
        assert!(g.iter().all(|a| !a.account.primary));
    }

    /// 037c review M2: v2 prints one account per provider (the first, the one 1.x read),
    /// so a v2 run reads only that one: no other account's token is sent and no other
    /// `agy` is started. v3 reads every account.
    #[test]
    fn v2_reads_only_the_first_account() {
        use crate::testkit::{Script, context, dirs_in, scratch, ts};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let s = scratch("run-first");
        let home = s.join("home");
        let state = s.join("state");
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        write(
            &state.join("omarchy/agents/accounts/codex.json"),
            &serde_json::json!({"accounts": [
                {"label": "Work", "home": s.join("codex-work").to_str().unwrap()},
                {"label": "Job", "home": s.join("codex-job").to_str().unwrap()},
            ]})
            .to_string(),
        );
        // 037d: an env home beside the default (two accounts even without the registry).
        let env = Env(BTreeMap::from([
            ("XDG_STATE_HOME", state.display().to_string()),
            ("CODEX_HOME", s.join("codex-env").display().to_string()),
        ]));
        let dirs = dirs_in(&s);
        let t = Script::default();
        let now = ts("2027-01-15T00:00:00Z");
        let ctx = context(&t, &dirs, now, &[]);
        let reads = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = reads.clone();
        let read = move |_: &Context<'_>, _: &AccountHome, _: bool| {
            counter.fetch_add(1, Ordering::SeqCst);
            Reading::ok_usage(None, Vec::new(), None, now)
        };
        let providers = [ProviderId::Codex, ProviderId::Devin];
        let got = reports_with(
            &ctx,
            &env,
            Some(&home),
            &providers,
            false,
            crate::registry::REGISTRY_LOCK_WAIT,
            &read,
        );
        let seen: Vec<_> = got
            .iter()
            .map(|r| (r.provider, r.account.label.as_str().to_owned()))
            .collect();
        assert_eq!(
            seen,
            vec![
                (ProviderId::Codex, "codex-env".to_owned()),
                (ProviderId::Devin, "Default".to_owned()),
            ]
        );
        assert_eq!(
            reads.load(Ordering::SeqCst),
            2,
            "an account v2 never prints was read"
        );
        reads.store(0, Ordering::SeqCst);
        let got = reports_with(
            &ctx,
            &env,
            Some(&home),
            &providers,
            true,
            crate::registry::REGISTRY_LOCK_WAIT,
            &read,
        );
        assert_eq!(got.len(), 5);
        assert_eq!(reads.load(Ordering::SeqCst), 5);
        assert!(t.calls().is_empty());
    }

    /// 037c review L5 (plan §2.5): every usage run removes 1.x's Antigravity token cache,
    /// whether or not Antigravity is read (the full rules are in `cache::tests`).
    #[test]
    fn every_usage_run_removes_the_1x_antigravity_cache() {
        use crate::testkit::{Script, context, dirs_in, scratch, ts};
        use std::os::unix::fs::PermissionsExt;
        let s = scratch("run-legacy");
        let app = s.join("cache").join(hw_core::storage::APP_DIR);
        std::fs::create_dir_all(&app).unwrap();
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(app.join(crate::cache::LEGACY_AGY_CACHE), b"{}").unwrap();
        let dirs = dirs_in(&s);
        let t = Script::default();
        let ctx = context(&t, &dirs, ts("2027-01-15T00:00:00Z"), &[]);
        let got = reports(&ctx, &Env(BTreeMap::new()), None, &[], true);
        assert!(got.is_empty());
        assert!(!app.join(crate::cache::LEGACY_AGY_CACHE).exists());
    }

    /// 055 (037 M3): without any home, each provider says its own sentence.
    #[test]
    fn no_home_is_each_providers_own_sentence() {
        use crate::testkit::{Script, context, dirs_in, scratch, ts};
        let dirs = dirs_in(&scratch("run-nohome"));
        let t = Script::default();
        let ctx = context(&t, &dirs, ts("2027-01-15T00:00:00Z"), &[]);
        let own = |p: ProviderId| match p {
            ProviderId::Claude => "`claude`",
            ProviderId::Codex => "`codex`",
            ProviderId::Grok => "`grok login`",
            ProviderId::Cursor => "through Cursor",
            ProviderId::Devin => "`devin auth login`",
            ProviderId::Antigravity => "through Antigravity",
            ProviderId::Copilot => "GitHub Copilot",
        };
        for schema3 in [false, true] {
            let none = Env(BTreeMap::new());
            let got = reports(&ctx, &none, None, &ProviderId::ALL, schema3);
            assert_eq!(got.len(), ProviderId::ALL.len());
            for r in got {
                let said = r.message.as_ref().map_or("", |m| m.as_str());
                assert!(said.starts_with("Not logged in. "), "{said}");
                assert!(said.contains(own(r.provider)), "{said}");
            }
        }
    }

    /// 037c review L1: an env variable that names the default folder (`~/.claude`, also
    /// through a link or with a trailing slash) is the one default account: `default`,
    /// primary, listed even before the folder exists.
    #[test]
    fn an_env_home_that_is_the_default_folder_is_the_primary() {
        use crate::testkit::scratch;
        let s = scratch("run-envdefault");
        let home = s.join("home");
        for v in ["~/.claude", "~/.claude/", "~/./.claude"] {
            let env = Env(BTreeMap::from([("CLAUDE_CONFIG_DIR", v.to_owned())]));
            let c = accounts(ProviderId::Claude, &env, Some(&home));
            assert_eq!(
                summary(&c),
                vec![("Default".to_owned(), AccountSource::Default, true)],
                "{v}"
            );
        }
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::os::unix::fs::symlink(home.join(".codex"), s.join("codex-link")).unwrap();
        for v in [
            format!("{}/", home.join(".codex").display()),
            s.join("codex-link").display().to_string(),
        ] {
            let env = Env(BTreeMap::from([("CODEX_HOME", v.clone())]));
            let x = accounts(ProviderId::Codex, &env, Some(&home));
            assert_eq!(
                summary(&x),
                vec![("Default".to_owned(), AccountSource::Default, true)],
                "{v}"
            );
            // The default's 1.x file order.
            assert_eq!(x[0].files[0], home.join(".config/codex/auth.json"));
        }
    }

    /// 037c review L2 (037d: the second join pass): two Claude accounts whose sign-in is
    /// in the same folder are one card. The registry account whose `login` is the
    /// default folder marks the default (its label, `omarchy`); the default keeps its
    /// key, its folder and stays primary. Two registry accounts on one login are one
    /// card too (the first).
    #[test]
    fn claude_accounts_on_one_sign_in_are_one_card() {
        use crate::testkit::scratch;
        let s = scratch("run-login");
        let home = s.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let (work, other) = (s.join("accounts/work"), s.join("accounts/other"));
        let shared = s.join("logins/shared");
        std::fs::create_dir_all(&shared).unwrap();
        let state = s.join("state");
        write(
            &state.join("omarchy/agents/accounts/claude.json"),
            &serde_json::json!({"accounts": [
                {"label": "Work", "home": work.to_str().unwrap(),
                 "login": home.join(".claude").to_str().unwrap()},
                {"label": "A", "home": other.to_str().unwrap(), "login": shared.to_str().unwrap()},
                {"label": "B", "home": s.join("accounts/b").to_str().unwrap(),
                 "login": format!("{}/", shared.display())},
            ]})
            .to_string(),
        );
        let env = Env(BTreeMap::from([(
            "XDG_STATE_HOME",
            state.display().to_string(),
        )]));
        let c = accounts(ProviderId::Claude, &env, Some(&home));
        assert_eq!(
            summary(&c),
            vec![
                ("Work".to_owned(), AccountSource::Omarchy, true),
                ("A".to_owned(), AccountSource::Omarchy, false),
            ]
        );
        assert_eq!(
            c[0].account.key,
            AccountKey::from_canonical_home(
                std::fs::canonicalize(home.join(".claude"))
                    .unwrap()
                    .as_os_str()
                    .as_encoded_bytes()
            )
            .unwrap()
        );
        // 037d: the card keeps its own folder (Claude Code's `<X>.lock` is about the
        // folder holding the login, not the registry `home`).
        assert_eq!(c[0].home, home.join(".claude"));
        assert_eq!(c[0].files, vec![home.join(".claude/.credentials.json")]);
        assert_eq!(c[1].home, other);
    }

    /// 037d (vm-agy Part B 2-4): Omarchy's registry after a switch to "Work": the primary
    /// "Main" has an empty `home` (`~/.claude`) and its login in `accounts/claude/.primary`;
    /// the seated "Work" has its own `home` and its login in `~/.claude`. Two cards, in any
    /// registry order: the default card is Main's (its label, primary, its sign-in read at
    /// `.primary`), and Work's card reads `~/.claude`. Codex's and Grok's primary (an empty
    /// `home`) is the default card with its label.
    #[test]
    fn the_registry_primary_is_the_default_card() {
        use crate::testkit::scratch;
        let s = scratch("run-primary");
        let home = s.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let state = s.join("state");
        let reg = state.join("omarchy/agents/accounts");
        let work = reg.join("claude/work");
        let primary_login = reg.join("claude/.primary");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&primary_login).unwrap();
        let main = serde_json::json!({"id": "main", "label": "Main", "home": "", "primary": true,
            "login": primary_login.to_str().unwrap()});
        let seated = serde_json::json!({"id": "work", "label": "Work",
            "home": work.to_str().unwrap(), "login": home.join(".claude").to_str().unwrap()});
        let env = Env(BTreeMap::from([(
            "XDG_STATE_HOME",
            state.display().to_string(),
        )]));
        for order in [[&main, &seated], [&seated, &main]] {
            write(
                &reg.join("claude.json"),
                &serde_json::json!({"active": "work", "seated": "work", "accounts": order})
                    .to_string(),
            );
            let c = accounts(ProviderId::Claude, &env, Some(&home));
            assert_eq!(
                summary(&c),
                vec![
                    ("Main".to_owned(), AccountSource::Omarchy, true),
                    ("Work".to_owned(), AccountSource::Omarchy, false),
                ],
                "{order:?}"
            );
            assert_eq!(c[0].home, home.join(".claude"));
            assert_eq!(c[0].files, vec![primary_login.join(".credentials.json")]);
            assert_eq!(c[1].home, work);
            assert_eq!(c[1].files, vec![home.join(".claude/.credentials.json")]);
            assert_eq!(c[0].account.key, key_of(&home.join(".claude")));
            assert_eq!(c[1].account.key, key_of(&work));
        }
        // Not seated any more (Main is back in `~/.claude`): still two cards, same keys.
        let main_back = serde_json::json!({"label": "Main", "home": "",
            "login": home.join(".claude").to_str().unwrap()});
        let work_away = serde_json::json!({"label": "Work", "home": work.to_str().unwrap(),
            "login": work.to_str().unwrap()});
        write(
            &reg.join("claude.json"),
            &serde_json::json!({"accounts": [work_away, main_back]}).to_string(),
        );
        let c = accounts(ProviderId::Claude, &env, Some(&home));
        assert_eq!(
            summary(&c),
            vec![
                ("Main".to_owned(), AccountSource::Omarchy, true),
                ("Work".to_owned(), AccountSource::Omarchy, false),
            ]
        );
        assert_eq!(c[0].files, vec![home.join(".claude/.credentials.json")]);
        assert_eq!(c[1].files, vec![work.join(".credentials.json")]);
        // Codex: the primary is the default card; its 1.x file order is kept.
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        write(
            &reg.join("codex.json"),
            &serde_json::json!({"accounts": [
                {"label": "Personal", "home": ""},
                {"label": "Job", "home": s.join("codex-job").to_str().unwrap()},
            ]})
            .to_string(),
        );
        let x = accounts(ProviderId::Codex, &env, Some(&home));
        assert_eq!(
            summary(&x),
            vec![
                ("Personal".to_owned(), AccountSource::Omarchy, true),
                ("Job".to_owned(), AccountSource::Omarchy, false),
            ]
        );
        assert_eq!(x[0].files[0], home.join(".config/codex/auth.json"));
        // The primary listed even when `~/.codex` does not exist yet.
        std::fs::remove_dir(home.join(".codex")).unwrap();
        let x = accounts(ProviderId::Codex, &env, Some(&home));
        assert_eq!(
            summary(&x),
            vec![
                ("Personal".to_owned(), AccountSource::Omarchy, true),
                ("Job".to_owned(), AccountSource::Omarchy, false),
            ]
        );
        // v2 (1.x) reads no registry: the default card only, read where 1.x read it.
        let v2 = first_account(ProviderId::Claude, &env, Some(&home));
        assert_eq!(
            summary(&v2),
            vec![("Default".to_owned(), AccountSource::Default, true)]
        );
        assert_eq!(v2[0].files, vec![home.join(".claude/.credentials.json")]);
        // 037 decision 24 (as Omarchy): the primary alone in the registry is no registry,
        // so the default card is "Default", read at `~/.claude`.
        write(
            &reg.join("claude.json"),
            &serde_json::json!({"accounts": [main]}).to_string(),
        );
        let one = accounts(ProviderId::Claude, &env, Some(&home));
        assert_eq!(
            summary(&one),
            vec![("Default".to_owned(), AccountSource::Default, true)]
        );
        assert_eq!(one[0].files, vec![home.join(".claude/.credentials.json")]);
    }

    /// A Claude sign-in file with `token` (expiring in 2100).
    fn claude_sign_in_file(dir: &Path, token: &str) {
        write(
            &dir.join(crate::claude::CREDENTIALS_FILE),
            &serde_json::json!({"claudeAiOauth": {"accessToken": token,
                "refreshToken": "fixture-refresh", "expiresAt": 4_102_444_800_000_i64,
                "scopes": ["user:profile"]}})
            .to_string(),
        );
    }

    /// Omarchy's Claude registry after a switch to "Work" (`Main` unseated, its login in
    /// `.primary`; `Work` seated in `~/.claude`), plus `extra` accounts, and its lock
    /// file. Returns (env, the registry folder, Work's home).
    fn switched_registry(s: &Path, extra: &[serde_json::Value]) -> (Env, PathBuf, PathBuf) {
        use hw_core::storage::{Access, Owner, PrivateDir};
        let home = s.join("home");
        let state = s.join("state");
        let reg = state.join("omarchy/agents/accounts");
        drop(PrivateDir::open(&reg, &[], Access::Write, Owner::current()).unwrap());
        let work = reg.join("claude/work");
        let primary_login = reg.join("claude/.primary");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&primary_login).unwrap();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let mut list = vec![
            serde_json::json!({"label": "Main", "home": "", "primary": true,
                "login": primary_login.to_str().unwrap()}),
            serde_json::json!({"label": "Work", "home": work.to_str().unwrap(),
                "login": home.join(".claude").to_str().unwrap()}),
        ];
        list.extend(extra.iter().cloned());
        write(
            &reg.join("claude.json"),
            &serde_json::json!({"accounts": list}).to_string(),
        );
        std::fs::write(reg.join(crate::registry::REGISTRY_LOCK), b"").unwrap();
        let env = Env(BTreeMap::from([(
            "XDG_STATE_HOME",
            state.display().to_string(),
        )]));
        (env, reg, work)
    }

    /// Whether a writer could take Omarchy's registry lock now (no one holds it).
    fn registry_lock_free(reg: &Path) -> bool {
        use hw_core::storage::{Access, Owner, PrivateDir};
        let dir = PrivateDir::open(reg, &[], Access::Write, Owner::current())
            .unwrap()
            .unwrap();
        hw_core::lock::FileLock::acquire_in(
            &dir,
            crate::registry::REGISTRY_LOCK,
            std::time::Duration::ZERO,
        )
        .is_ok()
    }

    /// 037 decision 22 (review-d M2): Omarchy's shared `accounts/.claude.lock` is held
    /// from the registry read through the run's local Claude sign-in reads, and released
    /// before any request. A switch right after the listing (the two logins swap) does
    /// not hand a card the other account's sign-in: each card sends the token that was
    /// its own under the lock.
    #[test]
    fn claude_sign_ins_are_read_under_omarchy_s_registry_lock() {
        use crate::testkit::{Script, context, dirs_in, in_own_process, scratch, ts};
        if in_own_process("run::tests::claude_sign_ins_are_read_under_omarchy_s_registry_lock") {
            return;
        }
        use std::sync::atomic::{AtomicUsize, Ordering};
        let s = scratch("run-readahead");
        let home = s.join("home");
        let (env, reg, _work) = switched_registry(&s, &[]);
        let primary_login = reg.join("claude/.primary");
        claude_sign_in_file(&primary_login, "fixture-tok-main");
        claude_sign_in_file(&home.join(".claude"), "fixture-tok-work");
        let me = hw_core::storage::Owner::current();
        let under_lock = std::sync::Arc::new(AtomicUsize::new(0));
        let seen = under_lock.clone();
        let reg2 = reg.clone();
        let check = move |p: &Path, o: hw_core::storage::Owner| {
            assert!(
                !registry_lock_free(&reg2),
                "a sign-in was read without Omarchy's registry lock"
            );
            seen.fetch_add(1, Ordering::SeqCst);
            crate::claude::read_ahead(p, o)
        };
        let short = std::time::Duration::from_millis(300);
        let c = listed(
            ProviderId::Claude,
            &env,
            Some(&home),
            me,
            short,
            Some(&check),
        );
        assert_eq!(under_lock.load(Ordering::SeqCst), 2);
        assert!(registry_lock_free(&reg), "the lock outlived the listing");
        assert_eq!(
            summary(&c),
            vec![
                ("Main".to_owned(), AccountSource::Omarchy, true),
                ("Work".to_owned(), AccountSource::Omarchy, false),
            ]
        );
        // A switch back to Main right after the listing: the logins swap.
        claude_sign_in_file(&primary_login, "fixture-tok-work");
        claude_sign_in_file(&home.join(".claude"), "fixture-tok-main");
        let dirs = dirs_in(&s);
        for (name, card, token) in [
            ("first account", &c[0], "fixture-tok-main"),
            ("second account", &c[1], "fixture-tok-work"),
        ] {
            let t = Script::default();
            let ctx = context(&t, &dirs, ts("2027-01-15T00:00:00Z"), &[]);
            let _ = crate::claude::fetch(&ctx, card);
            let calls = t.calls();
            assert_eq!(calls.len(), 1, "{name}");
            assert_eq!(
                calls[0].header("Authorization"),
                Some(format!("Bearer {token}").as_str()),
                "{name}"
            );
        }
        // The production path reads ahead too, and the lock is free at every request.
        claude_sign_in_file(&primary_login, "fixture-tok-main");
        claude_sign_in_file(&home.join(".claude"), "fixture-tok-work");
        let t = Script::default();
        let free = std::sync::Arc::new(AtomicUsize::new(0));
        let (f2, reg3) = (free.clone(), reg);
        *t.before.lock().unwrap() = Some(Box::new(move |_| {
            if registry_lock_free(&reg3) {
                f2.fetch_add(1, Ordering::SeqCst);
            }
        }));
        let ctx = context(&t, &dirs, ts("2027-01-16T00:00:00Z"), &[]);
        let got = reports_with(
            &ctx,
            &env,
            Some(&home),
            &[ProviderId::Claude],
            true,
            short,
            &read_account,
        );
        assert_eq!(got.len(), 2);
        assert_eq!(t.calls().len(), 2);
        assert_eq!(
            free.load(Ordering::SeqCst),
            2,
            "a request was sent while Omarchy's registry lock was held"
        );
        let mut sent: Vec<String> = t
            .calls()
            .iter()
            .filter_map(|c| c.header("Authorization").map(str::to_owned))
            .collect();
        sent.sort();
        assert_eq!(sent, ["Bearer fixture-tok-main", "Bearer fixture-tok-work"]);
        // `accounts` (no run) reads nothing ahead.
        assert!(
            accounts(ProviderId::Claude, &env, Some(&home))
                .iter()
                .all(|a| matches!(a.plan, Plan::Fetch))
        );
    }

    /// 037 decision 22: the 15-minute pacing turn compares the stamp of the sign-in read
    /// ahead (under the lock), not of the file as it is when the turn starts: the file
    /// rewritten after the listing does not end the wait for the sign-in that is used
    /// (the next run's listing reads the new one, and then the wait ends).
    #[test]
    fn a_read_ahead_sign_in_keeps_its_stamp() {
        use crate::testkit::{Script, context, dirs_in, json_reply, scratch, ts};
        use hw_core::transport::Method;
        let s = scratch("run-stamp");
        let home = s.join("home");
        let (env, reg, _work) = switched_registry(&s, &[]);
        claude_sign_in_file(&reg.join("claude/.primary"), "fixture-tok-main");
        claude_sign_in_file(&home.join(".claude"), "fixture-tok-work");
        let me = hw_core::storage::Owner::current();
        let dirs = dirs_in(&s);
        let short = std::time::Duration::from_millis(300);
        let body = serde_json::json!({"five_hour": {"utilization": 42}});
        let t = Script::default().on(
            Method::Get,
            crate::claude::USAGE_URL,
            vec![json_reply(200, &body)],
        );
        let fetch_main = |now: &str, rewrite: bool| {
            let c = accounts_for_run(ProviderId::Claude, &env, Some(&home), me, short);
            if rewrite {
                // Another file (another stamp) right after the listing.
                std::thread::sleep(std::time::Duration::from_millis(20));
                claude_sign_in_file(&reg.join("claude/.primary"), "fixture-tok-main2");
            }
            let ctx = context(&t, &dirs, ts(now), &[]);
            crate::claude::fetch(&ctx, &c[0])
        };
        assert!(fetch_main("2027-01-15T00:00:00Z", false).is_ok());
        assert_eq!(t.calls().len(), 1);
        assert!(fetch_main("2027-01-15T00:01:00Z", true).is_ok());
        assert_eq!(t.calls().len(), 1, "the wait ended for a stamp never used");
        // The next listing reads the new sign-in: another stamp, read at once.
        assert!(fetch_main("2027-01-15T00:02:00Z", false).is_ok());
        assert_eq!(t.calls().len(), 2);
        assert_eq!(
            t.calls()[1].header("Authorization"),
            Some("Bearer fixture-tok-main2")
        );
    }

    /// The coordinator's addition to brief-fix2-d (a USER question): while Omarchy's
    /// registry lock is busy (an account switch) or unsafe, the registry's accounts do not
    /// drop off: each shows its last good numbers, stale, with the busy sentence, and
    /// nothing of them is read or fetched. One without a cached reading is left out; if
    /// none has one, the first stays with the sentence alone. Accounts the registry does
    /// not list are read as usual. Once the lock is free, all are read again.
    #[test]
    fn a_busy_registry_shows_its_accounts_from_the_cache() {
        use crate::testkit::{Script, context, dirs_in, scratch, ts};
        use hw_contract::time::Timestamp;
        use hw_contract::vocab::Status;
        use hw_core::storage::{Access, Owner, PrivateDir};
        let s = scratch("run-busy");
        let home = s.join("home");
        let new_home = s.join("accounts/new");
        let (env, reg, work) = switched_registry(
            &s,
            &[serde_json::json!({"label": "New", "home": new_home.to_str().unwrap()})],
        );
        // No sign-in file anywhere: a read would say "Not logged in", never stale numbers.
        let dirs = dirs_in(&s);
        let me = Owner::current();
        let t0 = ts("2027-01-15T00:00:00Z");
        let good = Reading::ok_usage(
            Some("Max 5x".into()),
            vec![
                crate::base::window(
                    hw_contract::catalog::MetricId::Session,
                    "Session",
                    40.0,
                    None,
                )
                .unwrap(),
            ],
            None,
            t0,
        );
        for dir in [home.join(".claude"), work] {
            cache::store(&dirs, me, ProviderId::Claude, &key_of(&dir), &good);
        }
        let short = std::time::Duration::from_millis(200);
        let dir = PrivateDir::open(&reg, &[], Access::Write, me)
            .unwrap()
            .unwrap();
        let writer =
            hw_core::lock::FileLock::acquire_in(&dir, crate::registry::REGISTRY_LOCK, short)
                .unwrap();
        let t = Script::default();
        let ctx = context(&t, &dirs, ts("2027-01-15T01:00:00Z"), &[]);
        let run = || {
            reports_with(
                &ctx,
                &env,
                Some(&home),
                &[ProviderId::Claude],
                true,
                short,
                &read_account,
            )
        };
        let shown = |got: &[Report]| -> Vec<(String, Status, bool, Option<Timestamp>, String)> {
            got.iter()
                .map(|r| {
                    (
                        r.account.label.as_str().to_owned(),
                        r.status,
                        r.stale,
                        r.fetched_at,
                        r.message.as_ref().map_or("", |m| m.as_str()).to_owned(),
                    )
                })
                .collect()
        };
        let busy = "Omarchy is switching accounts. The last numbers are shown.";
        let stale = |label: &str| {
            (
                label.to_owned(),
                Status::Error,
                true,
                Some(t0),
                busy.to_owned(),
            )
        };
        let got = run();
        assert_eq!(shown(&got), vec![stale("Main"), stale("Work")]);
        assert!(got.iter().all(|r| r.windows.len() == 1 && r.plan.is_some()));
        assert!(
            t.calls().is_empty(),
            "a busy registry's account was fetched"
        );
        // An account the registry does not list (an env folder) is read as usual.
        let mut vars = env.0.clone();
        vars.insert(
            "CLAUDE_CONFIG_DIR",
            s.join("env-claude").display().to_string(),
        );
        let with_env = reports_with(
            &ctx,
            &Env(vars),
            Some(&home),
            &[ProviderId::Claude],
            true,
            short,
            &read_account,
        );
        assert_eq!(
            shown(&with_env),
            vec![
                (
                    "env-claude".to_owned(),
                    Status::Unauthenticated,
                    false,
                    None,
                    "Not logged in. Run `claude` to authenticate.".to_owned()
                ),
                stale("Main"),
                stale("Work"),
            ]
        );
        // An unsafe lock (a link) is the same.
        drop(writer);
        let lock = reg.join(crate::registry::REGISTRY_LOCK);
        std::fs::remove_file(&lock).unwrap();
        std::os::unix::fs::symlink(s.join("elsewhere"), &lock).unwrap();
        assert_eq!(shown(&run()), vec![stale("Main"), stale("Work")]);
        assert!(t.calls().is_empty());
        // No cached reading for any: the first card stays, with the sentence alone.
        let dirs2 = hw_core::storage::XdgDirs::from_vars(
            [
                ("HOME", home.clone()),
                ("XDG_CACHE_HOME", s.join("cache2")),
                ("XDG_RUNTIME_DIR", s.join("rt")),
            ]
            .map(|(k, v)| (std::ffi::OsString::from(k), v.into_os_string())),
            me,
        );
        let ctx2 = context(&t, &dirs2, ts("2027-01-15T01:00:00Z"), &[]);
        let alone = reports_with(
            &ctx2,
            &env,
            Some(&home),
            &[ProviderId::Claude],
            true,
            short,
            &read_account,
        );
        assert_eq!(
            shown(&alone),
            vec![(
                "Main".to_owned(),
                Status::Error,
                false,
                None,
                busy.to_owned()
            )]
        );
        assert!(t.calls().is_empty());
        // The lock free again: all three are read (no sign-in: "Not logged in").
        std::fs::remove_file(&lock).unwrap();
        std::fs::write(&lock, b"").unwrap();
        let got = run();
        assert_eq!(
            got.iter()
                .map(|r| (r.account.label.as_str().to_owned(), r.status, r.stale))
                .collect::<Vec<_>>(),
            vec![
                ("Main".to_owned(), Status::Unauthenticated, false),
                ("Work".to_owned(), Status::Unauthenticated, false),
                ("New".to_owned(), Status::Unauthenticated, false),
            ]
        );
    }
}
