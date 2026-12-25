//! What one usage run hands every provider: the transport, the folders, the clock, the
//! refresh opt-ins, the user's http allowlist, and the account being checked.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hw_contract::catalog::ProviderId;
use hw_contract::model::Account;
use hw_contract::time::Timestamp;
use hw_core::keyring::KeyringLookup;
use hw_core::lock::MkdirRules;
use hw_core::secret::Secret;
use hw_core::storage::{Dirs, Owner};
use hw_core::transport::Transport;
use hw_net::HttpAllow;

/// The refresh tokens this run already sent (1.x `_sent_refresh_tokens`): in memory only,
/// never written, zeroized on drop. A token is never sent twice.
#[derive(Debug, Default)]
pub struct Memo(Mutex<Vec<Secret<String>>>);

impl Memo {
    /// True when `token` was sent before; else it is noted as sent now.
    pub fn check_and_note(&self, token: &str) -> bool {
        let mut v = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if v.iter().any(|t| t.expose() == token) {
            return true;
        }
        v.push(Secret::new(token.to_owned()));
        false
    }
}

/// One run's shared inputs.
pub struct Context<'a> {
    pub transport: &'a (dyn Transport + Sync),
    pub dirs: &'a (dyn Dirs + Sync),
    pub keyring: &'a (dyn KeyringLookup + Sync),
    /// The run's clock (a fixture clock in test-transport runs).
    pub now: Timestamp,
    /// The providers with credential refresh opted in (`--refresh=IDS`, plan Q4).
    pub refresh: Vec<ProviderId>,
    /// The providers whose program may use the user's session bus (`--session-bus=IDS`,
    /// 037 decision 19; only Antigravity's `agy`). Empty by default.
    pub session_bus: Vec<ProviderId>,
    /// The helper's own `DBUS_SESSION_BUS_ADDRESS` as given, read only when a provider is
    /// opted in, and checked by hw-core's `session_bus` before any use (`antigravity.rs`).
    pub bus_address: Option<String>,
    /// The user's plain-http allowlist (design-http-allowlist.md). 037a: Claude and Codex
    /// have no endpoint override, so neither uses it; the providers of 037b/c that have
    /// an http-capable override take it from here.
    pub http_allow: &'a HttpAllow,
    pub owner: Owner,
    /// The helper version (Codex's `User-Agent`).
    pub version: &'a str,
    /// The user's merged search path (the process PATH, then the login shell's; 1.x
    /// `search_path`): where Antigravity's `agy` is looked for (037c, plan Q5).
    pub search_path: String,
    /// The rules of other tools' mkdir locks (tests shorten them).
    pub lock_rules: MkdirRules,
    /// How long a read turn (Claude pacing) waits for another run (1.x 30 s).
    pub read_lock_timeout: Duration,
    pub memo: Memo,
}

impl std::fmt::Debug for Context<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("now", &self.now)
            .field("refresh", &self.refresh)
            .field("session_bus", &self.session_bus)
            .finish_non_exhaustive()
    }
}

impl Context<'_> {
    /// Whether the user opted in to refreshing `provider`'s credential.
    pub fn refresh_on(&self, provider: ProviderId) -> bool {
        self.refresh.contains(&provider)
    }

    /// Whether the user let `provider`'s program use the session bus (037 decision 19).
    pub fn session_bus_on(&self, provider: ProviderId) -> bool {
        self.session_bus.contains(&provider)
    }
}

/// A Claude sign-in as it was read when the run listed its accounts (037 decision 22):
/// the file's bytes (`None`: missing or unreadable) and its stamp. Never printed.
#[derive(Debug, Clone)]
pub struct SignIn {
    pub raw: Option<Arc<Secret<Vec<u8>>>>,
    pub stamp: Option<String>,
}

/// How a run reads an account (`run::accounts_for_run`).
#[derive(Debug, Clone, Default)]
pub enum Plan {
    /// The provider reads the sign-in itself when it fetches (the default).
    #[default]
    Fetch,
    /// Claude: the sign-in was read under Omarchy's registry lock, with the listing
    /// (037 decision 22); the fetch uses these bytes, not the file as it is later.
    ReadAhead(SignIn),
    /// Omarchy's registry lock was busy or unsafe: nothing of the account is read or
    /// fetched this run; its last good reading is shown, stale (`run::read_account`).
    CachedOnly,
}

/// One account of a provider: its config folder, the credential files to try (in order)
/// and the v3 account.
#[derive(Debug, Clone)]
pub struct AccountHome {
    pub provider: ProviderId,
    /// The tool's config folder (`~/.claude`, `$CODEX_HOME`, ...).
    pub home: PathBuf,
    /// The credential files, in the order 1.x tried them.
    pub files: Vec<PathBuf>,
    pub account: Account,
    /// How this run reads it.
    pub plan: Plan,
}
