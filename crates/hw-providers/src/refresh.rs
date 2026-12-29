//! Credential refresh (plan §2.5, 028 R5), only when the user turned it on for a provider
//! (`--refresh=IDS`, plan Q4). The rules every provider's `RotatingRefresh` follows:
//!
//! 1. **The tool's own lock, or no refresh** (037 decision 3, fail closed). Only Claude
//!    is refreshed: Codex and Grok have no lock of their own, and Omarchy takes none for
//!    them either (vm-agy Part B 5), so they are never refreshed (037 decision 14, the
//!    read-only rule below). Claude's locks are taken in one fixed order (036 audit I-a),
//!    both about the folder that holds the sign-in (`<login>`: the account folder, or a
//!    registry account's `login`; never the registry `home`): Claude Code's
//!    `<login resolved>.lock` (the canonical folder plus `.lock`, as Claude Code and
//!    Omarchy's account switch take it) outside, `<login>/.oauth_refresh.lock` inside.
//!    No lock, or a lock that cannot be taken safely (a link, a foreign folder, no birth
//!    time, no private runtime folder): the refresh is skipped (`Stop::Skipped`) and the
//!    read-only rule applies, as with refresh off (037 decision 5): a token whose expiry
//!    has not passed is still sent for the usage
//!    request; an expired or refused token is `paused` (the last good numbers shown as
//!    stale). Refresh on is never worse than refresh off. A lock held too long by
//!    another process: the 1.x "is being refreshed by another process" error.
//! 2. **Re-read under the lock** before any POST: another process may have rotated the
//!    tokens meanwhile (1.x `_refresh_locked`).
//! 3. **One POST per refresh token per run** (`ctx::Memo`, in memory only).
//! 4. **A POST that may have reached the server and got no usable answer** (no answer, an
//!    answer cut short or unreadable) may have spent the rotating refresh token: the file
//!    is re-read under the lock; new tokens there are used, else the run fails with the
//!    provider's "could not be reached" and never sends the token again (036 decision).
//! 5. **Write only while the lock is still ours** (`MkdirLock::still_held`, checked right
//!    before the write) **and the file still holds what was read** (compare-before-write,
//!    `hw_core::foreign::replace`). Else a storage failure; the spent token is never
//!    sent again.
//!
//! Claude Code's lock-owner record (`oauth_refresh.lock.owner`, 036 decision 4) is an
//! unverified lead: the lock is taken by `MkdirRules` only and the record is neither read
//! nor written.

use hw_contract::catalog::ProviderId;
use hw_core::lock::{LockError, MkdirLock, ToolLock};
use hw_core::secret::Secret;
use hw_core::transport::{Class, HostSet, NetError, Reply, Request, Target};

use crate::base::Reading;
use crate::ctx::{AccountHome, Context};

/// The refresh POST's deadline (the 036 cap: a refresh cut off early may have spent the
/// token).
pub const REFRESH_TIMEOUT: std::time::Duration = hw_core::transport::REFRESH_TIMEOUT_CAP;

/// The held locks of one refresh, outer first; dropped inner first.
#[derive(Debug)]
pub struct Held {
    locks: Vec<MkdirLock>,
}

impl Held {
    /// Every lock is still the folder it made (call right before writing).
    pub fn still_held(&self) -> bool {
        !self.locks.is_empty() && self.locks.iter().all(|l| l.still_held().is_ok())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        while let Some(inner) = self.locks.pop() {
            drop(inner);
        }
    }
}

/// Why no lock is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockFail {
    /// Another process held a lock too long.
    Busy,
    /// No lock is known, or one could not be taken safely: fail closed.
    Unsafe,
}

/// Why a refresh gave no new tokens.
#[derive(Debug)]
pub enum Stop {
    /// Skipped before anything was sent or written (module rule 1): no safe lock, or a
    /// sign-in that cannot be written back. The caller applies the read-only rule.
    Skipped,
    /// The reading to show for the account (boxed: a reading is large).
    Shown(Box<Reading>),
}

impl Stop {
    /// A reading to show.
    pub fn shown(r: Reading) -> Self {
        Self::Shown(Box::new(r))
    }
}

/// The locks a refresh of `home` takes, outer first (module rule 1). Claude only: Codex
/// and Grok are never refreshed (037 decision 14).
pub fn tool_locks(home: &AccountHome) -> Vec<ToolLock> {
    if home.provider != ProviderId::Claude {
        return Vec::new();
    }
    // Both are about the folder that holds the sign-in: `home` for the default and env
    // accounts, a registry account's `login` (037d, vm-agy Part B 5).
    let Some(login) = home.files.first().and_then(|f| f.parent()) else {
        return Vec::new();
    };
    let resolved = std::fs::canonicalize(login).unwrap_or_else(|_| login.to_path_buf());
    let Some(outer) = ToolLock::login_folder(&resolved) else {
        return Vec::new();
    };
    vec![outer, ToolLock::claude_refresh(login)]
}

/// Takes every lock of `home` in order, or none.
pub fn take(ctx: &Context<'_>, home: &AccountHome) -> Result<Held, LockFail> {
    let locks = tool_locks(home);
    if locks.is_empty() {
        return Err(LockFail::Unsafe);
    }
    let mut held = Held { locks: Vec::new() };
    for l in &locks {
        match l.acquire(ctx.dirs, ctx.lock_rules, ctx.owner) {
            Ok(m) => held.locks.push(m),
            Err(LockError::Timeout) => return Err(LockFail::Busy),
            Err(_) => return Err(LockFail::Unsafe),
        }
    }
    Ok(held)
}

/// What a refresh POST gave.
#[derive(Debug)]
pub enum Posted {
    /// An answer with a status. A 3xx (never followed) comes as a reply with an empty
    /// body, so the provider shows 1.x's "<who> token refresh failed (<status>)." (037a
    /// review L1: the server did answer).
    Reply(Reply),
    /// It may have reached the server, with no usable answer (module rule 4).
    MaybeUsed,
    /// It never left (a refusal before any socket).
    NotSent(NetError),
}

/// Sends a refresh POST (`Request::refresh_post`, the 20 s cap) with `headers` (Claude's;
/// 037d: Codex's and Grok's form-encoded refreshes are gone with decision 14).
pub fn post(
    ctx: &Context<'_>,
    hosts: &HostSet,
    url: &str,
    body: Secret<Vec<u8>>,
    headers: Vec<(&'static str, Secret<String>)>,
) -> Posted {
    let mut req = Request::refresh_post(Target::Declared(url.to_owned()), body, REFRESH_TIMEOUT);
    req.headers = headers;
    match ctx.transport.send(hosts, &req) {
        Ok(r) => Posted::Reply(r),
        Err(NetError::Redirect(status)) => Posted::Reply(Reply {
            status,
            headers: Vec::new(),
            body: Secret::new(Vec::new()),
        }),
        Err(e) => match e.class() {
            Class::Transport | Class::CutShort | Class::Invalid => Posted::MaybeUsed,
            Class::Refused | Class::Status => Posted::NotSent(e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{RULES, Script, context, dirs_in, scratch, ts};
    use hw_contract::model::{Account, AccountKey, AccountSource, Label};

    fn home(provider: ProviderId, dir: &std::path::Path) -> AccountHome {
        AccountHome {
            provider,
            home: dir.to_path_buf(),
            files: vec![dir.join(crate::claude::CREDENTIALS_FILE)],
            account: Account {
                key: AccountKey::from_canonical_home(b"/x").unwrap(),
                label: Label::new("Default").unwrap(),
                source: AccountSource::Default,
                primary: true,
            },
            plan: crate::ctx::Plan::Fetch,
        }
    }

    /// 037d (vm-agy Part B 5): Claude's locks are about the folder that holds the
    /// sign-in, never the registry `home`: Claude Code's `<login resolved>.lock` outside
    /// (the canonical folder plus `.lock`, as Claude Code and Omarchy's switch take it),
    /// `<login>/.oauth_refresh.lock` inside; an account with no sign-in file takes none
    /// (fail closed).
    #[test]
    fn a_claude_login_elsewhere_is_locked_where_it_is() {
        let s = scratch("rf-login");
        let h = s.join("accounts/work");
        let login = s.join("home/.claude");
        std::fs::create_dir_all(&login).unwrap();
        let mut a = home(ProviderId::Claude, &h);
        a.files = vec![login.join(crate::claude::CREDENTIALS_FILE)];
        let canon = std::fs::canonicalize(&login).unwrap();
        assert_eq!(
            tool_locks(&a),
            vec![
                ToolLock::login_folder(&canon).unwrap(),
                ToolLock::claude_refresh(&login)
            ]
        );
        // The login through a link: the outer lock is the resolved folder's.
        std::os::unix::fs::symlink(&login, s.join("login-link")).unwrap();
        a.files = vec![s.join("login-link").join(crate::claude::CREDENTIALS_FILE)];
        assert_eq!(
            tool_locks(&a),
            vec![
                ToolLock::login_folder(&canon).unwrap(),
                ToolLock::claude_refresh(&s.join("login-link"))
            ]
        );
        // Omarchy's unseated primary: `.primary.lock` next to it, not `~/.claude.lock`.
        let primary = s.join("state/accounts/claude/.primary");
        a.home = s.join("home/.claude");
        a.files = vec![primary.join(crate::claude::CREDENTIALS_FILE)];
        assert_eq!(
            tool_locks(&a)[0].path,
            s.join("state/accounts/claude/.primary.lock")
        );
        a.files.clear();
        assert!(tool_locks(&a).is_empty());
    }

    /// The fixed lock order, and fail closed: Codex and Grok take none (037 decision 14:
    /// they are never refreshed).
    #[test]
    fn lock_order_and_fail_closed() {
        let s = scratch("rf-order");
        let h = s.join("home/.claude");
        std::fs::create_dir_all(&h).unwrap();
        let canon = std::fs::canonicalize(&h).unwrap();
        assert_eq!(
            tool_locks(&home(ProviderId::Claude, &h)),
            vec![
                ToolLock::login_folder(&canon).unwrap(),
                ToolLock::claude_refresh(&h)
            ]
        );
        for p in [ProviderId::Codex, ProviderId::Grok] {
            assert!(tool_locks(&home(p, &h)).is_empty());
        }
        let d = dirs_in(&s);
        let t = Script::default();
        let ctx = context(&t, &d, ts("2027-01-15T00:00:00Z"), &[ProviderId::Codex]);
        assert_eq!(
            take(&ctx, &home(ProviderId::Codex, &h)).err(),
            Some(LockFail::Unsafe)
        );
        // Both locks held, both removed again when dropped.
        let held = take(&ctx, &home(ProviderId::Claude, &h)).unwrap();
        assert!(held.still_held());
        assert!(h.join(".oauth_refresh.lock").is_dir());
        assert!(s.join("home/.claude.lock").is_dir());
        drop(held);
        assert!(!h.join(".oauth_refresh.lock").exists());
        assert!(!s.join("home/.claude.lock").exists());
    }

    /// A planted link at the lock path, or no private runtime folder: no lock, no refresh.
    #[test]
    fn an_unsafe_lock_is_never_taken() {
        let s = scratch("rf-unsafe");
        let h = s.join("home/.claude");
        std::fs::create_dir_all(&h).unwrap();
        std::os::unix::fs::symlink(s.join("elsewhere"), h.join(".oauth_refresh.lock")).unwrap();
        let d = dirs_in(&s);
        let t = Script::default();
        let ctx = context(&t, &d, ts("2027-01-15T00:00:00Z"), &[ProviderId::Claude]);
        assert_eq!(
            take(&ctx, &home(ProviderId::Claude, &h)).err(),
            Some(LockFail::Unsafe)
        );
        std::fs::remove_file(h.join(".oauth_refresh.lock")).unwrap();
        let no_rt = hw_core::storage::XdgDirs::from_vars(
            [(
                std::ffi::OsString::from("HOME"),
                s.join("home").into_os_string(),
            )],
            hw_core::storage::Owner::current(),
        );
        let ctx = context(
            &t,
            &no_rt,
            ts("2027-01-15T00:00:00Z"),
            &[ProviderId::Claude],
        );
        assert_eq!(
            take(&ctx, &home(ProviderId::Claude, &h)).err(),
            Some(LockFail::Unsafe)
        );
        // A fresh lock held by another process: busy after the timeout.
        std::fs::create_dir(h.join(".oauth_refresh.lock")).unwrap();
        let ctx = context(&t, &d, ts("2027-01-15T00:00:00Z"), &[ProviderId::Claude]);
        let mut ctx = ctx;
        ctx.lock_rules = hw_core::lock::MkdirRules {
            stale: std::time::Duration::from_secs(60),
            ..RULES
        };
        assert_eq!(
            take(&ctx, &home(ProviderId::Claude, &h)).err(),
            Some(LockFail::Busy)
        );
        assert!(h.join(".oauth_refresh.lock").is_dir(), "never removed");
    }
}
