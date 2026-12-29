//! The state file: what we installed.

use hw_core::storage::PrivateDir;

use super::keybind::Key;
use super::{BAR_FILES, MAX_STATE, PLUGIN_ID, STATE_NAME};
use crate::agentspanel::STATE_DIR;
use crate::base::{self, Env, Res, hidden_temp_name, read_strict, replace};
use crate::json::{J, Repeats, parse};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Keybind {
    pub(super) key: Key,
    pub(super) sha: String,
}

/// The bar plugin's files we wrote: the sha256 per file, in `BAR_FILES` order.
pub(super) type Hashes = [Option<String>; 3];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Bar {
    Installed(Hashes),
    /// A cleanup left to do: what may still be on disk, so a later run knows those bytes as
    /// ours, also after a package upgrade. `enabled` is `Some(false)`, or `None` when nobody
    /// can tell.
    Cleanup(Hashes, Option<bool>),
}

impl Bar {
    pub(super) fn hashes(&self) -> &Hashes {
        match self {
            Self::Installed(h) | Self::Cleanup(h, _) => h,
        }
    }
}

/// What the state file says we installed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    pub(super) keybind: Option<Keybind>,
    pub(super) autostart: Option<String>,
    pub(super) bar: Option<Bar>,
}

fn sha_text(v: Option<&J>) -> Option<String> {
    let s = v?.as_str()?;
    (s.len() == 64 && base::is_hex(s)).then(|| s.to_owned())
}

fn parse_bar(v: &J) -> Option<Bar> {
    if v.get("pluginId").and_then(J::as_str) != Some(PLUGIN_ID) {
        return None;
    }
    let pending = v.has_exactly(&["pluginId", "files", "enabled", "pending"]);
    if !pending && !v.has_exactly(&["pluginId", "files"]) {
        return None;
    }
    let mut hashes = Hashes::default();
    let files = v.get("files")?.as_obj()?;
    for (name, value) in files {
        let i = BAR_FILES.iter().position(|n| n == name)?;
        hashes[i] = Some(sha_text(Some(value))?);
    }
    if !pending {
        return hashes
            .iter()
            .all(Option::is_some)
            .then_some(Bar::Installed(hashes));
    }
    let enabled = match v.get("enabled")? {
        J::Bool(false) => Some(false),
        J::Null => None,
        _ => return None,
    };
    let cleanup = v.get("pending").and_then(J::as_str) == Some("cleanup");
    cleanup.then_some(Bar::Cleanup(hashes, enabled))
}

impl State {
    /// Anything odd reads as nothing installed.
    pub(super) fn parse(data: &[u8]) -> Self {
        let Some(v) = parse(data, 4, Repeats::LastWins) else {
            return Self::default();
        };
        if v.get("format").and_then(J::as_str) != Some("hearthwire-omarchy-setup")
            || v.get("version") != Some(&J::Int(1))
        {
            return Self::default();
        }
        let keybind = v.get("keybind").and_then(|k| {
            let key = Key::parse(k.get("key")?.as_str()?)?;
            let sha = sha_text(k.get("sha256"))?;
            k.has_exactly(&["key", "sha256"])
                .then_some(Keybind { key, sha })
        });
        let autostart = v.get("autostart").and_then(|a| {
            let sha = sha_text(a.get("sha256"))?;
            a.has_exactly(&["sha256"]).then_some(sha)
        });
        Self {
            keybind,
            autostart,
            bar: v.get("bar").and_then(parse_bar),
        }
    }

    pub(super) fn text(&self) -> String {
        let bar = |b: &Bar| {
            let files = BAR_FILES.into_iter().zip(b.hashes());
            let files = files.filter_map(|(n, h)| h.as_ref().map(|h| (n, J::str(h))));
            let mut o = vec![("pluginId", J::str(PLUGIN_ID)), ("files", J::obj(files))];
            if let Bar::Cleanup(_, enabled) = b {
                o.push(("enabled", J::opt(enabled.map(J::Bool))));
                o.push(("pending", J::str("cleanup")));
            }
            J::obj(o)
        };
        let keybind = |k: &Keybind| {
            J::obj([
                ("key", J::str(k.key.canonical())),
                ("sha256", J::str(&k.sha)),
            ])
        };
        J::obj([
            ("format", J::str("hearthwire-omarchy-setup")),
            ("version", J::Int(1)),
            ("keybind", J::opt(self.keybind.as_ref().map(keybind))),
            (
                "autostart",
                J::opt(
                    self.autostart
                        .as_ref()
                        .map(|s| J::obj([("sha256", J::str(s))])),
                ),
            ),
            ("bar", J::opt(self.bar.as_ref().map(bar))),
        ])
        .ascii()
    }
}

/// The state while a change runs: the folder (locked) and what is recorded.
pub(super) struct Record {
    pub(super) dir: PrivateDir,
    pub(super) state: State,
}

impl Record {
    /// Writes the state with `change` applied; the state in memory moves only then.
    pub(super) fn save(&mut self, change: impl FnOnce(&mut State)) -> Res<()> {
        let mut new = self.state.clone();
        change(&mut new);
        if new != self.state {
            let temporary = hidden_temp_name(STATE_NAME)?;
            replace(&self.dir, STATE_NAME, &temporary, new.text().as_bytes())?;
            self.state = new;
        }
        Ok(())
    }
}

/// The state for `status`: nothing is made; anything unreadable is "nothing installed".
pub(super) fn read_state(env: &Env) -> State {
    let read = || {
        let dir = env.open(&env.state()?, &[STATE_DIR], false)?;
        let data = dir.map(|d| read_strict(&d, STATE_NAME, MAX_STATE));
        data.transpose()
    };
    let data = read().ok().flatten().flatten();
    State::parse(&data.unwrap_or_default())
}
