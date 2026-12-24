//! One usage run: the accounts of each requested provider, their readings (in parallel,
//! as 1.x `collect_snapshot`), the last-good cache, and the reports in catalog order.
//!
//! Accounts (037a/b; Omarchy's registry and several homes per provider come in 037c):
//! - Claude: `$CLAUDE_CONFIG_DIR` (after `~` expansion, absolute only) as an `env`
//!   account, else `~/.claude` as the `default` account.
//! - Codex: `$CODEX_HOME` as an `env` account, else `~/.codex` as the `default` account
//!   (its sign-in may be in `~/.config/codex/auth.json`, as 1.x tried first).
//! - Grok (037b): `~/.grok`, its sign-in `~/.grok/auth.json` (1.x).
//! - Cursor (037b): `~/.cursor` as the account folder; its sign-ins, in order, the
//!   editor's `<config>/Cursor/User/globalStorage/state.vscdb`, the legacy
//!   `~/.cursor/User/globalStorage/state.vscdb`, then the Cursor CLI's
//!   `<config>/cursor/auth.json` and `~/.cursor/auth.json` (plan §1 C). `<config>` is
//!   `$XDG_CONFIG_HOME` (absolute only), else `~/.config`.
//! - Copilot (037b): `<config>/github-copilot` as the account folder; its sign-ins
//!   `<config>/github-copilot/apps.json`, `hosts.json`, then the GitHub CLI's
//!   `<config>/gh/hosts.yml` (and the keyring, in `copilot.rs`).
//! - `account.key` is over the canonical folder path (the path as given when it does not
//!   exist); `label` is "Default" for the default home, else the folder name, else the
//!   neutral "Account N" (N = its place among the provider's accounts; 035 decision).
//!   An env account is never `primary` (plan: Omarchy notes).

use std::path::{Path, PathBuf};

use hw_contract::catalog::ProviderId;
use hw_contract::model::{Account, AccountKey, AccountSource, Label, Report};
use hw_core::discovery::{EnvValues, expand_home};

use crate::base::Reading;
use crate::cache;
use crate::ctx::{AccountHome, Context};

/// The providers 2.0 reads (037a: Claude, Codex; 037b: Grok, Cursor, Copilot).
pub fn implemented(p: ProviderId) -> bool {
    matches!(
        p,
        ProviderId::Claude
            | ProviderId::Codex
            | ProviderId::Grok
            | ProviderId::Cursor
            | ProviderId::Copilot
    )
}

/// The "not logged in" reading of an implemented provider with no home to look in.
fn not_logged_in(p: ProviderId) -> Reading {
    Reading::unauthenticated(match p {
        ProviderId::Claude => "Not logged in. Run `claude` to authenticate.",
        ProviderId::Codex => "Not logged in. Run `codex` to authenticate.",
        ProviderId::Grok => "Not logged in. Run `grok login`.",
        ProviderId::Cursor => "Not logged in. Sign in through Cursor.",
        _ => "Not logged in. Sign in to GitHub Copilot or run `gh auth login`.",
    })
}

fn key_of(dir: &Path) -> AccountKey {
    let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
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

fn account(
    provider: ProviderId,
    dir: PathBuf,
    source: AccountSource,
    files: Vec<PathBuf>,
) -> AccountHome {
    let account = Account {
        key: key_of(&dir),
        label: label_for(source, &dir, 1),
        source,
        primary: source == AccountSource::Default,
    };
    AccountHome {
        provider,
        home: dir,
        files,
        account,
        omarchy: false,
    }
}

fn env_dir(env: &dyn EnvValues, name: &str, home: Option<&Path>) -> Option<PathBuf> {
    expand_home(&env.value(name)?, home)
}

/// 1.x `XDG_CONFIG_HOME` (absolute only), else `~/.config`.
fn config_dir(env: &dyn EnvValues, home: Option<&Path>) -> Option<PathBuf> {
    env_dir(env, "XDG_CONFIG_HOME", home).or_else(|| home.map(|h| h.join(".config")))
}

/// The accounts of `provider` (module docs). Empty when no home is known.
pub fn accounts(
    provider: ProviderId,
    env: &dyn EnvValues,
    home: Option<&Path>,
) -> Vec<AccountHome> {
    match provider {
        ProviderId::Claude => {
            let (dir, source) = match env_dir(env, "CLAUDE_CONFIG_DIR", home) {
                Some(d) => (d, AccountSource::Env),
                None => match home {
                    Some(h) => (h.join(".claude"), AccountSource::Default),
                    None => return Vec::new(),
                },
            };
            let file = dir.join(crate::claude::CREDENTIALS_FILE);
            vec![account(provider, dir, source, vec![file])]
        }
        ProviderId::Codex => match env_dir(env, "CODEX_HOME", home) {
            Some(d) => {
                let file = d.join("auth.json");
                vec![account(provider, d, AccountSource::Env, vec![file])]
            }
            None => match home {
                Some(h) => {
                    let files = vec![
                        h.join(".config/codex/auth.json"),
                        h.join(".codex/auth.json"),
                    ];
                    vec![account(
                        provider,
                        h.join(".codex"),
                        AccountSource::Default,
                        files,
                    )]
                }
                None => Vec::new(),
            },
        },
        ProviderId::Grok => match home {
            Some(h) => {
                let dir = h.join(".grok");
                let file = dir.join(crate::grok::AUTH_FILE);
                vec![account(provider, dir, AccountSource::Default, vec![file])]
            }
            None => Vec::new(),
        },
        ProviderId::Cursor => match (home, config_dir(env, home)) {
            (Some(h), Some(config)) => {
                let db = |base: &Path| {
                    base.join("User/globalStorage")
                        .join(crate::cursor::STATE_DB)
                };
                let files = vec![
                    db(&config.join("Cursor")),
                    db(&h.join(".cursor")),
                    config.join("cursor").join(crate::cursor::CLI_AUTH),
                    h.join(".cursor").join(crate::cursor::CLI_AUTH),
                ];
                vec![account(
                    provider,
                    h.join(".cursor"),
                    AccountSource::Default,
                    files,
                )]
            }
            _ => Vec::new(),
        },
        ProviderId::Copilot => match config_dir(env, home) {
            Some(config) => {
                let dir = config.join("github-copilot");
                let files = vec![
                    dir.join("apps.json"),
                    dir.join("hosts.json"),
                    config.join("gh/hosts.yml"),
                ];
                vec![account(provider, dir, AccountSource::Default, files)]
            }
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// The account a not-yet-ported provider is reported under: its first installation
/// indicator as the home.
fn placeholder(provider: ProviderId, home: Option<&Path>) -> Account {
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
    let fresh = match cache::reuse(ctx.dirs, ctx.owner, home.provider, key, ctx.now) {
        Some(r) => r,
        None => {
            let r = match home.provider {
                ProviderId::Claude => crate::claude::fetch(ctx, home),
                ProviderId::Codex => crate::codex::fetch(ctx, home),
                ProviderId::Grok => crate::grok::fetch(ctx, home),
                ProviderId::Cursor => crate::cursor::fetch(ctx, home),
                ProviderId::Copilot => crate::copilot::fetch(ctx, home),
                _ => Reading::not_implemented(),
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
    reports_with(ctx, env, home, providers, schema3, &read_account)
}

fn reports_with(
    ctx: &Context<'_>,
    env: &dyn EnvValues,
    home: Option<&Path>,
    providers: &[ProviderId],
    schema3: bool,
    read: &ReadFn,
) -> Vec<Report> {
    enum Job {
        Read(AccountHome),
        NotYet(ProviderId, Account),
    }
    let mut jobs = Vec::new();
    for &p in providers {
        if implemented(p) {
            let homes = accounts(p, env, home);
            if homes.is_empty() {
                jobs.push(Job::NotYet(p, placeholder(p, home)));
            }
            jobs.extend(homes.into_iter().map(Job::Read));
        } else {
            jobs.push(Job::NotYet(p, placeholder(p, home)));
        }
    }
    std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|j| {
                s.spawn(move || match j {
                    Job::Read(h) => read(ctx, h, schema3),
                    Job::NotYet(p, _) if implemented(*p) => not_logged_in(*p),
                    Job::NotYet(..) => Reading::not_implemented(),
                })
            })
            .collect();
        handles
            .into_iter()
            .zip(&jobs)
            .map(|(h, j)| {
                let (p, account) = match j {
                    Job::Read(h) => (h.provider, h.account.clone()),
                    Job::NotYet(p, a) => (*p, a.clone()),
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
                (ProviderId::Devin, Status::Error, None, None),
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
}
