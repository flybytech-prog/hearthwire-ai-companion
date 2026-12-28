//! The bar plugin item.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::dirops::{self, How};
use hw_core::storage::{FILE_MODE, Owner, PrivateDir};

use super::state::{Bar, Hashes, Record, State};
use super::{
    BAR_FILES, Kind, MANIFEST, MAX_CONFIG, MAX_OUTPUT, OMARCHY_DIR, PLUGIN_DIR, PLUGIN_ID,
    PLUGINS_DIR, Run, UNSAFE, is_setup_temporary, ms, omarchy_path, sha, swap, trusted_folder,
};
use crate::agentspanel::{BAR_DIR, BAR_FILE, is_bar_temporary};
use crate::base::{
    FOREIGN_WRITE, Fail, OS_ERROR, Res, check_stop, delete, open_strict, os, read_strict,
    unsafe_file, wait,
};
use crate::json::{J, Repeats, parse};

const SHELL_CONFIG: &str = "shell.json";
/// Omarchy's registry watches the folder: the manifest comes last, and goes first.
const BAR_WRITE_ORDER: [usize; 3] = [1, 2, MANIFEST];
pub(super) const OMARCHY_TOOL: &str = "omarchy";
pub(super) const CATALOG_TOOL: &str = "omarchy-plugin-catalog";
pub(super) const SHELL_TOOL: &str = "omarchy-shell";
const MAX_PLUGIN_FILE: u64 = 64 * 1024;
const MAX_CATALOG: usize = 1024 * 1024;

const OMARCHY_TIMEOUT: Duration = ms(15_000);
/// The undo's `omarchy plugin disable`.
pub(super) const UNDO_TIMEOUT: Duration = ms(4_000);
/// A new plugin folder is picked up in about 5 s; the catalog is polled this long, twice at
/// most.
const BAR_WAIT: Duration = ms(10_000);
const BAR_POLL: Duration = ms(500);

/// The plugin's files, in `BAR_FILES` order.
type Files = [Option<Vec<u8>>; 3];

fn hashes(files: &Files) -> Hashes {
    files.each_ref().map(|f| f.as_deref().map(sha))
}

/// The packaged files: a real folder and regular files of root's (or ours) that nobody else
/// may write; the manifest's id must be ours. A missing one is `missing-tool`.
fn packaged(run: &Run<'_>) -> Res<Files> {
    const MISSING: Fail = Fail::Code("missing-tool");
    let path = &run.places.package;
    let m = dirops::lstat(path)
        .ok()
        .flatten()
        .filter(dirops::Meta::is_dir);
    let m = m.ok_or(MISSING)?;
    let trusted = trusted_folder(path, run.env.owner).ok_or(UNSAFE)?;
    let dir = PrivateDir::open(path, &[], hw_core::storage::Access::Read, Owner(m.uid));
    let dir = dir.ok().flatten().ok_or(MISSING)?;
    if !os(dir.meta())?.same(&trusted) {
        return Err(UNSAFE);
    }
    let read = |name: &str| {
        let file = match dir.open_at(name, How::Read) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(MISSING),
            Err(_) => return Err(UNSAFE),
        };
        let m = dirops::meta(&file).map_err(|_| UNSAFE)?;
        let ours = m.uid == 0 || m.uid == run.env.owner.0;
        if !m.is_file() || !ours || m.perm() & FOREIGN_WRITE != 0 {
            return Err(UNSAFE);
        }
        let data = dirops::read_capped(&file, MAX_PLUGIN_FILE).map_err(|_| UNSAFE)?;
        data.ok_or(UNSAFE).map(Some)
    };
    let files = [
        read(BAR_FILES[0])?,
        read(BAR_FILES[1])?,
        read(BAR_FILES[2])?,
    ];
    let manifest = files[MANIFEST].as_deref().unwrap_or_default();
    let manifest = parse(manifest, 32, Repeats::LastWins).ok_or(OS_ERROR)?;
    if manifest.get("id").and_then(J::as_str) != Some(PLUGIN_ID) {
        return Err(OS_ERROR);
    }
    Ok(files)
}

/// Our plugin folder's files; any other entry is `unsafe-file` (never ours to delete).
pub(super) fn plugin_files(plugin: Option<&PrivateDir>) -> Res<Files> {
    let Some(dir) = plugin else {
        return Ok(Files::default());
    };
    for e in os(dir.entries())? {
        let known = |n: &str| BAR_FILES.contains(&n) || is_setup_temporary(n);
        if !e.name.to_str().is_some_and(known) {
            return Err(UNSAFE);
        }
    }
    let read = |i: usize| read_strict(dir, BAR_FILES[i], MAX_PLUGIN_FILE);
    Ok([read(0)?, read(1)?, read(2)?])
}

/// Every file there is the packaged one or the one the state file names.
fn check_ours(current: &Files, installed: Option<&Bar>, packaged: Option<&Files>) -> Res<()> {
    for (i, data) in current.iter().enumerate() {
        let Some(data) = data else { continue };
        let known = installed.and_then(|b| b.hashes()[i].as_ref());
        let as_packaged = packaged.is_some_and(|p| p[i].as_ref() == Some(data));
        if !as_packaged && known != Some(&sha(data)) {
            return Err(UNSAFE);
        }
    }
    Ok(())
}

/// Omarchy's tools, from PATH only.
struct Tools {
    omarchy_path: PathBuf,
    omarchy: PathBuf,
    catalog: PathBuf,
    shell: PathBuf,
}

impl Tools {
    fn find(run: &Run<'_>, omarchy_path: PathBuf) -> Res<Self> {
        Ok(Self {
            omarchy_path,
            omarchy: run.env.which(OMARCHY_TOOL)?,
            catalog: run.env.which(CATALOG_TOOL)?,
            shell: run.env.which(SHELL_TOOL)?,
        })
    }

    fn lists_us(&self, run: &Run<'_>) -> Res<bool> {
        let limits = (MAX_CATALOG, OMARCHY_TIMEOUT);
        let path = Some(self.omarchy_path.as_path());
        let out = match run.tool(&self.catalog, &[], limits, Kind::Stoppable, path) {
            Ok(out) => out,
            Err(Fail::Stopped) => return Err(Fail::Stopped),
            Err(Fail::Code(_)) => return Ok(false),
        };
        let catalog = parse(&out, 16, Repeats::LastWins).unwrap_or(J::Null);
        let us = |i: &J| i.get("id").and_then(J::as_str) == Some(PLUGIN_ID);
        Ok(catalog.as_arr().is_some_and(|l| l.iter().any(us)))
    }

    /// Polls the catalog; not listed yet: one rescan, then again.
    fn await_catalog(&self, run: &Run<'_>) -> Res<()> {
        for again in [false, true] {
            if again {
                let limits = (MAX_OUTPUT, OMARCHY_TIMEOUT);
                let path = Some(self.omarchy_path.as_path());
                let args = ["shell", "rescanPlugins"];
                if run.tool(&self.shell, &args, limits, Kind::Stoppable, path) == Err(Fail::Stopped)
                {
                    return Err(Fail::Stopped);
                }
            }
            let until = run.until(BAR_WAIT);
            loop {
                if self.lists_us(run)? {
                    return Ok(());
                }
                let left = until.saturating_sub(run.sys.mono());
                if left.is_zero() {
                    break;
                }
                wait(run.sys, BAR_POLL.min(left))?;
            }
        }
        Err(OS_ERROR)
    }

    /// `omarchy plugin enable`, again while the shell has not picked the folder up yet.
    fn enable(&self, run: &Run<'_>) -> Res<()> {
        let until = run.until(BAR_WAIT);
        loop {
            match plugin(
                run,
                &self.omarchy,
                &self.omarchy_path,
                "enable",
                Kind::Stoppable,
            ) {
                Err(Fail::Code(_)) => {}
                done => return done,
            }
            let left = until.saturating_sub(run.sys.mono());
            if left.is_zero() {
                return Err(OS_ERROR);
            }
            wait(run.sys, BAR_POLL.min(left))?;
        }
    }
}

/// `omarchy plugin enable|disable` for our plugin.
fn plugin(run: &Run<'_>, tool: &Path, omarchy: &Path, verb: &str, kind: Kind) -> Res<()> {
    let limit = if kind == Kind::Undo {
        UNDO_TIMEOUT
    } else {
        OMARCHY_TIMEOUT
    };
    let args = ["plugin", verb, PLUGIN_ID];
    run.tool(tool, &args, (MAX_OUTPUT, limit), kind, Some(omarchy))
        .map(|_| ())
}

/// Writes the packaged files that differ, the manifest last. What was written before a
/// failure is in `written`, in that order.
pub(super) fn write_files(
    dir: &PrivateDir,
    packaged: &Files,
    current: &Files,
    written: &mut Vec<usize>,
) -> Res<()> {
    for i in BAR_WRITE_ORDER {
        if current[i] != packaged[i] {
            let new = packaged[i].as_deref().unwrap_or_default();
            swap(dir, BAR_FILES[i], new, FILE_MODE, current[i].as_deref())?;
            written.push(i);
        }
    }
    Ok(())
}

/// The undo's order: the manifest, written last, goes first.
pub(super) fn undo_order(written: &[usize]) -> impl Iterator<Item = usize> + '_ {
    written.iter().rev().copied()
}

/// Puts the written files back.
pub(super) fn unwrite_files(
    dir: &PrivateDir,
    packaged: &Files,
    current: &Files,
    written: &[usize],
) {
    for i in undo_order(written) {
        let _ = match &current[i] {
            None => delete(dir, BAR_FILES[i]),
            Some(old) => swap(dir, BAR_FILES[i], old, FILE_MODE, packaged[i].as_deref()),
        };
    }
}

fn plugins_folder(run: &Run<'_>) -> Res<Option<PrivateDir>> {
    run.config(&[OMARCHY_DIR, PLUGINS_DIR]) // Omarchy's: never made by us.
}

pub(super) fn add_bar(run: &Run<'_>, record: &mut Record) -> Res<()> {
    let omarchy = omarchy_path(run).ok_or(Fail::Code("not-omarchy"))?;
    let packaged = packaged(run)?;
    let tools = Tools::find(run, omarchy)?;
    let plugins = plugins_folder(run)?.ok_or(Fail::Code("not-omarchy"))?;
    let old_dir = open_strict(&plugins, PLUGIN_DIR)?;
    let current = plugin_files(old_dir.as_ref())?;
    check_ours(&current, record.state.bar.as_ref(), Some(&packaged))?;
    check_stop(run.sys)?; // Nothing is changed after a stop signal.
    let made = old_dir.is_none();
    let dir = match old_dir {
        Some(d) => d,
        None => {
            os(plugins.mkdir_at(PLUGIN_DIR))?;
            open_strict(&plugins, PLUGIN_DIR)?.ok_or(OS_ERROR)?
        }
    };
    let mut written = Vec::new();
    let mut enabling = false;
    let done = (|| {
        write_files(&dir, &packaged, &current, &mut written)?;
        // A cleanup left to do is no installed plugin: the whole catalog and enable path.
        // Installed already: an update, the files replaced in place, no disable or enable.
        if !matches!(record.state.bar, Some(Bar::Installed(_))) {
            tools.await_catalog(run)?;
            enabling = true;
            tools.enable(run)?;
        }
        record.save(|s| s.bar = Some(Bar::Installed(hashes(&packaged))))
    })();
    if done.is_ok() {
        return done;
    }
    let install = Install {
        plugins,
        dir,
        made,
        packaged,
        current,
        tools,
    };
    install.undo(run, record, &written, enabling);
    done
}

/// What `add_bar` works on, for its undo.
struct Install {
    plugins: PrivateDir,
    /// Our plugin folder; `made`: by this run.
    dir: PrivateDir,
    made: bool,
    packaged: Files,
    /// What was there before.
    current: Files,
    tools: Tools,
}

impl Install {
    /// The undo disables first (`enabling`: an enable was tried). When that fails, the id
    /// may be in shell.json; deleting our folder then would leave an orphan nobody can
    /// clean. So every file stays, recorded as a cleanup left to do: the next Add adopts the
    /// files, Remove disables first.
    fn undo(&self, run: &Run<'_>, record: &mut Record, written: &[usize], enabling: bool) {
        let (tool, path) = (&self.tools.omarchy, &self.tools.omarchy_path);
        if enabling && plugin(run, tool, path, "disable", Kind::Undo).is_err() {
            let mut on_disk = hashes(&self.current);
            for &i in written {
                on_disk[i] = self.packaged[i].as_deref().map(sha);
            }
            let _ = record.save(|s| s.bar = Some(Bar::Cleanup(on_disk, None)));
            return;
        }
        unwrite_files(&self.dir, &self.packaged, &self.current, written);
        if self.made {
            let _ = self.plugins.rmdir_at(PLUGIN_DIR);
        }
    }
}

/// Our bar file and its temporaries in `<state>/hearthwire/bar`; the folder if empty. The
/// file holds usage numbers, so a delete that fails is `os-error`.
fn remove_bar_file(state: &PrivateDir) -> Res<()> {
    let bar = state.child(BAR_DIR, hw_core::storage::Access::Read);
    let Some(bar) = bar.map_err(|e| unsafe_file(e.into()))? else {
        return Ok(());
    };
    for e in os(bar.entries())? {
        if let Some(n) = e.name.to_str()
            && (n == BAR_FILE || is_bar_temporary(n))
        {
            delete(&bar, n)?;
        }
    }
    os(bar.sync())?;
    let _ = state.rmdir_at(BAR_DIR); // Not empty: a file that isn't ours stays.
    Ok(())
}

pub(super) fn remove_bar(run: &Run<'_>, record: &mut Record) -> Res<()> {
    // Without a package (the app was uninstalled) the state still says what is ours.
    let packaged = packaged(run).ok();
    let plugins = plugins_folder(run)?;
    let dir = match &plugins {
        Some(p) => open_strict(p, PLUGIN_DIR)?,
        None => None,
    };
    let current = plugin_files(dir.as_ref())?;
    check_ours(&current, record.state.bar.as_ref(), packaged.as_ref())?;
    if dir.is_some() || record.state.bar.is_some() || shell_lists_us(run) {
        let omarchy = omarchy_path(run).ok_or(Fail::Code("not-omarchy"))?;
        check_stop(run.sys)?;
        // Disable FIRST; a failure leaves every file where it is.
        let tool = run.env.which(OMARCHY_TOOL)?;
        plugin(run, &tool, &omarchy, "disable", Kind::Plain)?;
    }
    if let (Some(dir), Some(plugins)) = (&dir, &plugins) {
        // Disabled is no longer installed: recorded before any delete, with what is on disk.
        // If a delete fails, a later run still knows those bytes as ours.
        record.save(|s| s.bar = Some(Bar::Cleanup(hashes(&current), Some(false))))?;
        let names = os(dir.entries())?; // Only our files and temporaries (plugin_files).
        let mut names: Vec<&str> = names.iter().filter_map(|e| e.name.to_str()).collect();
        names.sort_by_key(|n| *n != BAR_FILES[MANIFEST]);
        for name in names {
            os(dir.unlink_at(name))?;
        }
        os(dir.sync())?;
        os(plugins.rmdir_at(PLUGIN_DIR))?;
        os(plugins.sync())?;
    }
    record.save(|s| s.bar = None)?;
    remove_bar_file(&record.dir)
}

/// Whether Omarchy's shell.json (read only) names our plugin: in a bar section or in
/// `plugins`.
fn shell_lists_us(run: &Run<'_>) -> bool {
    let read = || {
        let dir = run.config(&[OMARCHY_DIR])?;
        let data = dir.map(|d| read_strict(&d, SHELL_CONFIG, MAX_CONFIG));
        data.transpose()
    };
    let data = read().ok().flatten().flatten().unwrap_or_default();
    let config = parse(&data, 16, Repeats::LastWins).unwrap_or(J::Null);
    let layout = config.get("bar").and_then(|b| b.get("layout"));
    let sections = layout.and_then(J::as_obj).unwrap_or_default();
    let lists = sections.iter().map(|(_, v)| v).chain(config.get("plugins"));
    let us =
        |e: &J| e.as_str() == Some(PLUGIN_ID) || e.get("id").and_then(J::as_str) == Some(PLUGIN_ID);
    lists.filter_map(J::as_arr).flatten().any(us)
}

/// (`bar`, `barOutdated`, `barOrphan`). `bar`: true when our files are there as recorded,
/// false when nothing of ours is there, null when nobody can tell.
pub(super) fn bar_status(run: &Run<'_>, state: &State) -> (Option<bool>, bool, bool) {
    let read = || {
        let dir = match plugins_folder(run)? {
            Some(p) => open_strict(&p, PLUGIN_DIR)?,
            None => None,
        };
        plugin_files(dir.as_ref())
    };
    let Ok(current) = read() else {
        return (None, false, false);
    };
    let orphan = current[MANIFEST].is_none() && shell_lists_us(run);
    let known = match &state.bar {
        None => {
            let nothing = current.iter().all(Option::is_none);
            return (nothing.then_some(false), false, orphan);
        }
        Some(Bar::Cleanup(..)) => return (None, false, orphan),
        Some(Bar::Installed(known)) => known,
    };
    let there = hashes(&current) == *known;
    let outdated = there && packaged(run).is_ok_and(|p| hashes(&p) != *known);
    (there.then_some(true), outdated, orphan)
}
