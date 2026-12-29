//! `--web-data prepare|prune|remove-site|remove` (1.x core/webdata.py): the private folders
//! of the Chat tab's saved sign-ins, inside the verified encrypted folder only
//! (vaultmount.rs): `web/applet-<N>-g<G>/site-<id>`. There is no unencrypted store.
//! `--web-data purge` is in hw-vault, which holds the KDE Wallet code.
//!
//! Every folder is opened one name at a time from its parent's handle; a link is refused
//! or unlinked, never followed. A reply is a code, never a path or a name.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::time::Duration;

use hw_core::dirops::{self, How, Listing};
use hw_core::storage::{Access, Owner, PrivateDir};

use crate::backuprules::{WEB_SITES, is_user_site_id};
use crate::base::{Env, OS_ERROR, Res, Sys, os, plain_int, refuse, reply};
use crate::frontend;
use crate::json::J;
use crate::vaultmount::{self, Places, Verified};

const WEB_DIR: &str = "web";
const SITE_PREFIX: &str = "site-";
/// The built-in sites and 200 added ones.
const MAX_SITE_IDS: usize = 207;
/// How far the lock probe looks; beyond that nothing is deleted. The site's page decides how
/// much there is, so the limits are far above any real profile (1.3.1 and older: 16 levels and
/// 200,000 entries, 038 audit L1); the time is what ends the walk of a slow or endless folder.
struct Limits {
    depth: usize,
    entries: usize,
    time: Duration,
}

const LOCK_LIMITS: Limits = Limits {
    // What `remove_tree` can delete, the site's own folder being its first level.
    depth: dirops::MAX_TREE_DEPTH - 1,
    entries: 2_000_000,
    time: Duration::from_secs(30),
};

/// A chat web site's id: a built-in one, or an added site's (`Ollama` is no web site).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site(String);

impl Site {
    pub fn parse(id: &str) -> Option<Self> {
        let known = WEB_SITES.iter().any(|s| s.0 == id) || is_user_site_id(id);
        known.then(|| Self(id.to_owned()))
    }

    /// 1 to `MAX_SITE_IDS` ids, comma separated, none twice; nothing is trimmed.
    pub fn parse_list(text: &str) -> Option<Vec<Self>> {
        let mut out: Vec<Self> = Vec::new();
        for id in text.split(',') {
            let site = Self::parse(id).filter(|s| !out.contains(s))?;
            out.push(site);
        }
        (out.len() <= MAX_SITE_IDS).then_some(out)
    }

    fn folder(&self) -> String {
        format!("{SITE_PREFIX}{}", self.0)
    }
}

/// One generation of one widget's saved sign-ins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Container {
    pub applet: u64,
    pub generation: u64,
}

impl Container {
    fn name(self) -> String {
        format!("applet-{}-g{}", self.applet, self.generation)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    /// Makes the container and a folder for each site.
    Prepare(Container, Vec<Site>),
    /// Deletes everything in the container but these sites' folders.
    Prune(Container, Vec<Site>),
    /// Deletes one site's folder; `busy` while something uses it.
    RemoveSite(Container, Site),
    /// Deletes a widget's containers, except the generation `keep`.
    Remove { applet: u64, keep: Option<u64> },
}

/// The codes of 1.x's vault and folder steps.
const ERRORS: [&str; 9] = [
    "applet-not-found",
    "bad-frontend",
    "busy",
    "no-runtime-dir",
    "not-directory",
    "not-owned",
    "not-verified",
    "os-error",
    "symlink",
];

pub fn run(op: &Operation, env: &Env, places: &Places, sys: &dyn Sys) -> Res<J> {
    reply(go(op, env, places, sys), &ERRORS)
}

fn go(op: &Operation, env: &Env, places: &Places, sys: &dyn Sys) -> Res<J> {
    let applet = match op {
        Operation::Prepare(c, _) | Operation::Prune(c, _) | Operation::RemoveSite(c, _) => c.applet,
        Operation::Remove { applet, .. } => *applet,
    };
    frontend::check_applet(applet, env)?;
    let vault = vaultmount::verified(env, places, sys)?;
    let root = &vault.root;
    match op {
        Operation::Prepare(c, sites) => prepare(root, *c, sites)?,
        Operation::Prune(c, known) => {
            if let Some(dir) = container(root, *c)? {
                prune(&dir, known)?;
            }
        }
        Operation::RemoveSite(c, site) => {
            if let Some(dir) = container(root, *c)? {
                remove_site(&vault, *c, &dir, site, places, sys)?;
            }
        }
        Operation::Remove { applet, keep } => remove(root, *applet, *keep)?,
    }
    Ok(J::obj([("ok", J::Bool(true))]))
}

/// The container inside the mount, `None` when it does not exist.
fn container(root: &PrivateDir, c: Container) -> Res<Option<PrivateDir>> {
    let Some(web) = root.child(WEB_DIR, Access::Read)? else {
        return Ok(None);
    };
    Ok(web.child(&c.name(), Access::Read)?)
}

fn names(dir: &PrivateDir) -> Res<Vec<OsString>> {
    let mut all: Vec<OsString> = os(dir.entries())?.into_iter().map(|e| e.name).collect();
    all.sort();
    Ok(all)
}

fn make(parent: &PrivateDir, name: &str) -> Res<PrivateDir> {
    parent.child(name, Access::Write)?.ok_or(OS_ERROR)
}

fn prepare(root: &PrivateDir, c: Container, sites: &[Site]) -> Res<()> {
    let dir = make(&make(root, WEB_DIR)?, &c.name())?;
    // Before any site folder is handed out: never an old one after a downgrade.
    clear_after_downgrade(&dir, &names(&dir)?)?;
    for site in sites {
        make(&dir, &site.folder())?;
    }
    Ok(())
}

fn is_site_folder(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|n| n.strip_prefix(SITE_PREFIX))
        .is_some_and(|id| Site::parse(id).is_some())
}

/// Empties the container when it holds anything but site folders: only 1.0.x wrote there,
/// with the container as its one shared profile, so after a downgrade the older site
/// folders hold sign-ins the user may have ended since. Site folders go first and the
/// evidence last, so a failed delete is tried again. True when it emptied.
fn clear_after_downgrade(dir: &PrivateDir, names: &[OsString]) -> Res<bool> {
    if names.iter().all(|n| is_site_folder(n)) {
        return Ok(false);
    }
    let (sites, others): (Vec<_>, Vec<_>) = names.iter().partition(|n| is_site_folder(n));
    for name in sites.into_iter().chain(others) {
        dir.remove_tree(name)?;
    }
    Ok(true)
}

/// Whether `name` is a real folder (a link to one is not).
fn is_real_folder(dir: &PrivateDir, name: &str) -> Res<bool> {
    Ok(os(dir.stat_at(name))?.is_some_and(|m| m.is_dir()))
}

fn prune(dir: &PrivateDir, known: &[Site]) -> Res<()> {
    let names = names(dir)?;
    if clear_after_downgrade(dir, &names)? {
        return Ok(());
    }
    for name in &names {
        let keep = known.iter().map(Site::folder).find(|k| name == k.as_str());
        if let Some(k) = keep
            && is_real_folder(dir, &k)?
        {
            continue;
        }
        dir.remove_tree(name)?;
    }
    Ok(())
}

fn remove(root: &PrivateDir, applet: u64, keep: Option<u64>) -> Res<()> {
    let Some(web) = root.child(WEB_DIR, Access::Read)? else {
        return Ok(());
    };
    let prefix = format!("applet-{applet}-g");
    for name in names(&web)? {
        // Only names this helper makes: no leading zero, nothing around them.
        let generation = name
            .to_str()
            .and_then(|n| n.strip_prefix(prefix.as_str()))
            .filter(|g| {
                let digits = !g.is_empty() && g.bytes().all(|b| b.is_ascii_digit());
                digits && (*g == "0" || !g.starts_with('0'))
            });
        if let Some(g) = generation
            && (keep.is_none() || plain_int(g, u64::MAX) != keep)
        {
            web.remove_tree(&name)?;
        }
    }
    Ok(())
}

fn remove_site(
    vault: &Verified,
    c: Container,
    dir: &PrivateDir,
    site: &Site,
    places: &Places,
    sys: &dyn Sys,
) -> Res<()> {
    let name = site.folder();
    if is_real_folder(dir, &name)? {
        // The site's page can be gone while its database is still being written. Deleting
        // then would leave the old store writing on: refuse, and the front end asks again.
        let path = vaultmount::resolved(&vault.path.join(WEB_DIR).join(c.name()), dir)?;
        if in_use(&path.join(&name), &places.proc, dir.owner())? {
            return refuse("busy");
        }
        // As close to the delete as possible: the databases' own locks show a store still
        // open in a process whose files /proc hides.
        if let Some(folder) = dir.child(&name, Access::Read)?
            && locks_held(folder, &LOCK_LIMITS, sys)?
        {
            return refuse("busy");
        }
    }
    Ok(dir.remove_tree(name.as_ref())?)
}

// --- is a site folder in use? ------------------------------------------------------------

/// `folder` or something below it, also as the kernel shows a file deleted meanwhile
/// (`<path> (deleted)`).
fn names_folder(path: &[u8], folder: &[u8]) -> bool {
    let below = |p: &[u8]| {
        p.strip_prefix(folder)
            .is_some_and(|r| r.is_empty() || r[0] == b'/')
    };
    below(path) || path.strip_suffix(b" (deleted)").is_some_and(below)
}

/// The one uid of a process (real, effective, saved and file system uid alike), else
/// `None`: another user's, one running as root for us, one that is gone.
fn process_owner(process: &Path) -> Option<u32> {
    let status = std::fs::read(process.join("status")).ok()?;
    let line = status
        .split(|b| *b == b'\n')
        .find_map(|l| l.strip_prefix(b"Uid:"))?;
    let ids: Vec<u32> = std::str::from_utf8(line)
        .ok()?
        .split_ascii_whitespace()
        .map(|f| f.parse().ok())
        .collect::<Option<_>>()?;
    (ids.len() == 4 && ids.iter().all(|i| *i == ids[0])).then(|| ids[0])
}

/// The path of a `maps` line: after five fields, itself possibly with spaces.
fn mapped_path(line: &[u8]) -> Option<&[u8]> {
    let mut rest = line;
    for _ in 0..5 {
        let end = rest.iter().position(|b| *b == b' ')?;
        rest = rest[end..].trim_ascii_start();
    }
    rest.starts_with(b"/").then_some(rest)
}

/// Whether the file behind `link` may be on `device`: also when either is not known.
fn may_be_on(link: &Path, device: Option<u64>) -> bool {
    let on = dirops::stat(link).ok().map(|m| m.dev);
    device.is_none() || on.is_none() || on == device
}

/// Whether a process of ours has a file at or below `folder` open or mapped. What `/proc`
/// does not show us is skipped (several desktop processes always hide theirs; the lock
/// probe sees those). A path too long for the kernel to say (4096 bytes, and a site's folders
/// can be that deep) counts when the file may be on the folder's device; `maps` has no such
/// limit. `/proc` itself unreadable: `os-error`.
fn in_use(folder: &Path, proc: &Path, owner: Owner) -> Res<bool> {
    let device = dirops::stat(folder).ok().map(|m| m.dev);
    let folder = folder.as_os_str().as_bytes();
    for entry in os(std::fs::read_dir(proc))? {
        let Ok(entry) = entry else {
            return Err(OS_ERROR);
        };
        let process = entry.path();
        let pid = entry.file_name();
        if !pid.as_bytes().iter().all(u8::is_ascii_digit)
            || process_owner(&process) != Some(owner.0)
        {
            continue;
        }
        let open = std::fs::read_dir(process.join("fd"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|fd| match std::fs::read_link(fd.path()) {
                Ok(to) => names_folder(&to.into_os_string().into_vec(), folder),
                Err(e) if e.kind() == io::ErrorKind::InvalidFilename => {
                    may_be_on(&fd.path(), device)
                }
                Err(_) => false,
            });
        let mapped = || {
            std::fs::read(process.join("maps")).is_ok_and(|maps| {
                maps.split(|b| *b == b'\n')
                    .filter_map(mapped_path)
                    .any(|p| names_folder(p, folder))
            })
        };
        if open || mapped() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a `LOCK` file below `folder` is locked. Chromium's LevelDB keeps
/// `<database>/LOCK` locked while the database is open, whoever may see the process.
///
/// Anything odd counts as held: a `LOCK` that is no regular file or cannot be opened, a
/// folder that cannot be read. Only what vanished meanwhile does not. At a limit nobody
/// knows: `os-error`, never "free". One descriptor per level and no list of the entries.
fn locks_held(folder: PrivateDir, limits: &Limits, sys: &dyn Sys) -> Res<bool> {
    let until = sys.mono() + limits.time;
    let mut seen = 0;
    let Ok(top) = folder.list() else {
        return Ok(true);
    };
    // The folder being listed and those above it.
    let mut open = vec![top];
    loop {
        let level = open.len();
        let Some(dir) = open.last_mut() else {
            return Ok(false);
        };
        let e = match dir.next_entry() {
            Some(Ok(e)) => e,
            Some(Err(_)) => return Ok(true),
            None => {
                open.pop();
                continue;
            }
        };
        seen += 1;
        if seen > limits.entries || sys.mono() > until {
            return Err(OS_ERROR);
        }
        if e.name == "LOCK" {
            if !e.is_file || lock_is_held(dir) {
                return Ok(true);
            }
        } else if e.is_dir {
            if level > limits.depth {
                return Err(OS_ERROR);
            }
            match dir.open_dir_os(&e.name) {
                Ok(d) => open.push(d),
                Err(x) if x.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Ok(true),
            }
        }
    }
}

fn lock_is_held(dir: &Listing) -> bool {
    match dir.open_at("LOCK", How::ReadWrite) {
        Ok(f) => !dirops::meta(&f).is_ok_and(|m| m.is_file()) || dirops::is_locked(&f),
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

#[cfg(test)]
#[path = "webdata_tests.rs"]
mod tests;
