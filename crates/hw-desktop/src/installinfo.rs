//! `--install-info` (1.x core/installinfo.py): which Hearthwire copies are installed where.
//!
//! A script install puts the helper and the widget into the user's own folders, and both win
//! over a system package, so an older copy keeps running after the package is installed.
//! The widget asks this once at start to say so, and to pick the distribution's package
//! names for its hints. Read only: nothing is run, written or imported. The reply is fixed
//! words and booleans in 1.x's shape, never a path, version or file text.
//!
//! What "a copy of the helper" is changed with 2.0 (build.md): the 2.0 program
//! `hearthwire` in a `bin` folder, or a 1.x Python package `hearthwire` in a site folder.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use hw_core::dirops;

use crate::base::Env;
use crate::json::J;

const PROGRAM: &str = "hearthwire";
const PLUGIN_ID: &str = "io.github.flybytechprog.hearthwire";
const MAX_OS_RELEASE_BYTES: u64 = 64 * 1024;

/// Where to look (Linux: `Places::real`; tests: their own tree).
#[derive(Debug, Clone)]
pub struct Places {
    /// The running program.
    pub program: Option<PathBuf>,
    pub user_bin: Vec<PathBuf>,
    pub system_bin: Vec<PathBuf>,
    /// Folders that hold `python3*/{site,dist}-packages`.
    pub user_lib: Vec<PathBuf>,
    pub system_lib: Vec<PathBuf>,
    pub default_data: Vec<PathBuf>,
    /// The first that exists is read (os-release(5)).
    pub os_release: Vec<PathBuf>,
    /// The file, links followed, must be inside one of these.
    pub os_release_roots: Vec<PathBuf>,
    pub current_dir: Option<PathBuf>,
}

impl Places {
    pub fn real(env: &Env) -> Self {
        let all = |v: &[&str]| v.iter().map(PathBuf::from).collect::<Vec<_>>();
        let home = |rel: &str| home_dir(env).map(|h| h.join(rel)).into_iter().collect();
        Self {
            program: std::env::current_exe().ok(),
            user_bin: home(".local/bin"),
            system_bin: all(&["/usr/bin", "/usr/local/bin"]),
            user_lib: home(".local/lib"),
            system_lib: all(&[
                "/usr/lib",
                "/usr/lib64",
                "/usr/local/lib",
                "/usr/local/lib64",
            ]),
            default_data: all(&["/usr/local/share", "/usr/share"]),
            os_release: all(&["/etc/os-release", "/usr/lib/os-release"]),
            os_release_roots: all(&["/etc", "/usr/lib"]),
            current_dir: std::env::current_dir().ok(),
        }
    }
}

fn home_dir(env: &Env) -> Option<PathBuf> {
    env.var("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// The path with its links resolved as far as it exists (Python's `realpath`).
fn resolve(p: &Path) -> PathBuf {
    if let Ok(r) = std::fs::canonicalize(p) {
        return r;
    }
    match (p.parent(), p.file_name()) {
        (Some(d), Some(n)) if d != p => resolve(d).join(n),
        _ => p.to_path_buf(),
    }
}

/// Absolute folders, resolved, each once; the working folder is never one of them.
fn usable(paths: &[PathBuf], places: &Places) -> Vec<PathBuf> {
    let here = places.current_dir.as_deref().map(resolve);
    let mut out: Vec<PathBuf> = Vec::new();
    for p in paths.iter().filter(|p| p.is_absolute()) {
        let r = resolve(p);
        if Some(&r) != here.as_ref() && !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// The 2.0 program or the 1.x script in a `bin` folder: a regular executable file.
fn has_program(bin: &Path) -> bool {
    dirops::stat(&bin.join(PROGRAM)).is_ok_and(|m| m.is_file() && m.mode & 0o111 != 0)
}

/// A 1.x package below `<lib>/python3*/{site,dist}-packages/hearthwire/__init__.py`.
fn has_package(lib: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(lib) else {
        return false;
    };
    rd.flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("python3"))
        })
        .any(|e| {
            ["site-packages", "dist-packages"].iter().any(|s| {
                let init = e.path().join(s).join(PROGRAM).join("__init__.py");
                dirops::stat(&init).is_ok_and(|m| m.is_file())
            })
        })
}

fn has_plasmoid(data: &Path) -> bool {
    let p = data
        .join("plasma/plasmoids")
        .join(PLUGIN_ID)
        .join("metadata.json");
    dirops::stat(&p).is_ok_and(|m| m.is_file())
}

/// The user's data folder and the system ones (the user's own is never a system one).
fn data_dirs(env: &Env, places: &Places) -> (Option<PathBuf>, Vec<PathBuf>) {
    let own = env
        .var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home_dir(env).map(|h| h.join(".local/share")));
    let user = own.and_then(|p| usable(&[p], places).into_iter().next());
    let listed: Vec<PathBuf> = env
        .var("XDG_DATA_DIRS")
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .filter(|p| p.is_absolute())
        .collect();
    let from = if listed.is_empty() {
        &places.default_data
    } else {
        &listed
    };
    let mut system = usable(from, places);
    system.retain(|d| Some(d) != user.as_ref());
    (user, system)
}

/// The first os-release file that exists; `None` when it is refused or unreadable.
fn read_os_release(places: &Places) -> Option<Vec<u8>> {
    let roots: Vec<PathBuf> = places.os_release_roots.iter().map(|r| resolve(r)).collect();
    for path in &places.os_release {
        // Follow the last component even when its target is missing (a dangling link).
        let real = match std::fs::read_link(path) {
            Ok(t) => resolve(&path.parent()?.join(t)),
            Err(_) => resolve(path),
        };
        if !roots.iter().any(|r| real.starts_with(r) && real != *r) {
            return None;
        }
        let file = match dirops::open_path(&real) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        if !dirops::meta(&file).ok()?.is_file() {
            return None;
        }
        return dirops::read_capped(&file, MAX_OS_RELEASE_BYTES).ok()?;
    }
    None
}

/// (`ID`, `ID_LIKE`) of an os-release text; `None` when any line is not an assignment, a
/// comment or blank (the whole file is refused then).
fn parse_os_release(data: &[u8]) -> Option<(String, String)> {
    let text = std::str::from_utf8(data).ok()?;
    if text.contains('\0') {
        return None;
    }
    let (mut id, mut like) = (String::new(), String::new());
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let name = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        if key.is_empty() || key.as_bytes()[0].is_ascii_digit() || !key.bytes().all(name) {
            return None;
        }
        let value = unquote(value)?;
        match key {
            "ID" => value.clone_into(&mut id),
            "ID_LIKE" => value.clone_into(&mut like),
            _ => {}
        }
    }
    Some((id, like))
}

/// The value without its quotes; `None` for a broken quoting or an unquoted value with
/// spaces, quotes, a backslash, a backtick or `$`.
fn unquote(value: &str) -> Option<&str> {
    for quote in ['"', '\''] {
        if value.len() < 2 || !value.starts_with(quote) || !value.ends_with(quote) {
            continue;
        }
        let inner = &value[1..value.len() - 1];
        // Inside double quotes a quote must be escaped; single quotes have no escapes.
        let mut escaped = false;
        for c in inner.chars() {
            if escaped {
                escaped = false;
            } else if quote == '"' && c == '\\' {
                escaped = true;
            } else if c == quote {
                return None;
            }
        }
        return (!escaped).then_some(inner);
    }
    let odd = |c: char| c.is_whitespace() || "\"'\\`$".contains(c);
    (!value.contains(odd)).then_some(value)
}

/// `ID` first, then each `ID_LIKE` word in order; the first known word wins.
fn family(id: &str, like: &str) -> &'static str {
    std::iter::once(id)
        .chain(like.split_whitespace())
        .find_map(|w| match w {
            "arch" | "cachyos" | "manjaro" | "endeavouros" => Some("arch"),
            "fedora" => Some("fedora"),
            "debian" | "ubuntu" | "kubuntu" | "neon" => Some("debian"),
            _ => None,
        })
        .unwrap_or("other")
}

/// The reply (module docs).
pub fn run(env: &Env, places: &Places) -> J {
    let user_bin = usable(&places.user_bin, places);
    let mut system_bin = usable(&places.system_bin, places);
    system_bin.retain(|d| !user_bin.contains(d));
    let user_lib = usable(&places.user_lib, places);
    let mut system_lib = usable(&places.system_lib, places);
    system_lib.retain(|d| !user_lib.contains(d));
    let folder = places
        .program
        .as_deref()
        .filter(|p| p.file_name() == Some(OsStr::new(PROGRAM)))
        .and_then(Path::parent)
        .map(resolve);
    let helper = match folder {
        Some(d) if user_bin.contains(&d) => "user",
        Some(d) if system_bin.contains(&d) => "system",
        _ => "other",
    };
    let found = |bins: &[PathBuf], libs: &[PathBuf]| {
        J::Bool(bins.iter().any(|d| has_program(d)) || libs.iter().any(|d| has_package(d)))
    };
    let (user_data, system_data) = data_dirs(env, places);
    let distro = read_os_release(places)
        .and_then(|d| parse_os_release(&d))
        .map_or("other", |(id, like)| family(&id, &like));
    J::obj([
        ("ok", J::Bool(true)),
        ("install_info_version", J::Int(1)),
        ("helper", J::str(helper)),
        ("system_helper", found(&system_bin, &system_lib)),
        ("user_helper", found(&user_bin, &user_lib)),
        (
            "user_plasmoid",
            J::Bool(user_data.is_some_and(|d| has_plasmoid(&d))),
        ),
        (
            "system_plasmoid",
            J::Bool(system_data.iter().any(|d| has_plasmoid(d))),
        ),
        ("distro", J::str(distro)),
    ])
}

#[cfg(test)]
#[path = "installinfo_tests.rs"]
mod tests;
