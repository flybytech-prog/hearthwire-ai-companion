//! The gocryptfs contract, measured against gocryptfs 2.6.1 (1.x core/vault.py): flags, argv
//! shapes, prompts and exit codes are in this file and nowhere else.
//!
//! `check` runs before every start and takes only the shapes built here. It does not trust
//! the caller: it compares the arguments themselves.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use hw_desktop::base::{OS_ERROR, Res};
use hw_desktop::frontend::{ASKPASS_PATH, Mode};

use crate::relay::RELAY_ARGUMENT;

pub const GOCRYPTFS: &str = "gocryptfs";
pub const FUSERMOUNT: &str = "fusermount3";
pub const KDIALOG: &str = "kdialog";
/// The app's dialog, as a missing tool is named.
pub const ASKPASS: &str = "hearthwire-askpass";
/// Reported when gocryptfs is there but older than 2.0.
pub const GOCRYPTFS_V2: &str = "gocryptfs-v2";
pub const CONF_FILE: &str = "gocryptfs.conf";
/// What gocryptfs writes first, then renames to `CONF_FILE`.
pub const CONF_TEMP: &str = "gocryptfs.conf.tmp";
/// Everything `-init` puts into an empty folder.
pub const INIT_FILES: [&str; 3] = [CONF_TEMP, CONF_FILE, "gocryptfs.diriv"];
/// Holds only the exit status of the current-passphrase dialog.
pub const PASSWD_MARKER: &str = "passwd.status";

pub const VERSION: &str = "-version";
const VERSION_PREFIX: &[u8] = b"gocryptfs v";
const MINIMUM_MAJOR: u64 = 2;

// Fixed English prompts; none starts with "-".
const TITLE: &str = "Hearthwire";
pub const PROMPT_CREATE: &str = "Choose a passphrase for the Hearthwire encrypted chat folder. \
    If you forget it, the saved chat data cannot be recovered.";
pub const PROMPT_UNLOCK: &str = "Enter the passphrase for the Hearthwire encrypted chat folder.";
pub const PROMPT_CURRENT: &str =
    "Enter the current passphrase for the Hearthwire encrypted chat folder.";
pub const PROMPT_NEW: &str = "Choose a new passphrase for the Hearthwire encrypted chat folder.";

/// What gocryptfs is started for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Init,
    Mount,
    Passwd,
}

impl Phase {
    /// The dash arguments it may get outside an `-extpass` value.
    fn flags(self) -> &'static [&'static str] {
        match self {
            Self::Init => &["-init", "-q"],
            Self::Mount => &["-q", "-nosyslog"],
            Self::Passwd => &["-passwd", "-q"],
        }
    }

    /// Its folders: the cipher folder, and the mountpoint.
    fn positionals(self) -> usize {
        if self == Self::Mount { 2 } else { 1 }
    }
}

/// `fusermount3` refused, or something is mounted there already.
pub const EXIT_ALREADY_MOUNTED: i32 = 19;
/// The dialog gave no passphrase; `-init` asks before it writes anything.
pub const EXIT_CANCELLED: i32 = 9;
/// `-init`: the folder is not empty, so nothing in it is of this run.
pub const EXIT_NOT_EMPTY: i32 = 6;

/// The reply code for an exit code other than 0 (`-1`: a signal ended it). 9 is a cancelled
/// dialog, and an empty passphrase.
pub fn exit_error(phase: Phase, code: i32) -> &'static str {
    match (phase, code) {
        (_, EXIT_CANCELLED) => "cancelled",
        (Phase::Init, 6) => "exists",
        (Phase::Init, _) => "init-failed",
        (_, 6 | 11) => "absent",
        (_, 12) => "wrong-passphrase",
        (Phase::Mount, _) => "mount-failed",
        (Phase::Passwd, _) => "os-error",
    }
}

fn argv<'a>(program: &Path, rest: impl IntoIterator<Item = &'a OsStr>) -> Vec<OsString> {
    let mut out = vec![program.as_os_str().to_owned()];
    out.extend(rest.into_iter().map(OsStr::to_owned));
    out
}

/// A dialog's own arguments; `kind` is `--password` or `--newpassword`.
fn dialog(program: &Path, kind: &str, prompt: &str) -> Vec<OsString> {
    argv(program, ["--title", TITLE, kind, prompt].map(OsStr::new))
}

/// gocryptfs with its dialog, one `-extpass` per word (then it never splits at spaces).
fn gocryptfs(
    program: &Path,
    flags: &[&str],
    extpass: &[OsString],
    dirs: &[&Path],
) -> Vec<OsString> {
    let mut out = argv(program, flags.iter().map(OsStr::new));
    for word in extpass {
        out.push("-extpass".into());
        out.push(word.clone());
    }
    out.extend(dirs.iter().map(|d| d.as_os_str().to_owned()));
    out
}

/// `-q`: without it `-init` prints the master key.
pub fn init(program: &Path, box_: &Path, cipher: &Path) -> Vec<OsString> {
    let ask = dialog(box_, "--newpassword", PROMPT_CREATE);
    gocryptfs(program, Phase::Init.flags(), &ask, &[cipher])
}

pub fn mount(program: &Path, box_: &Path, cipher: &Path, mountpoint: &Path) -> Vec<OsString> {
    let ask = dialog(box_, "--password", PROMPT_UNLOCK);
    gocryptfs(program, Phase::Mount.flags(), &ask, &[cipher, mountpoint])
}

/// Its dialog is run by the relay (`own`: this program), which says when it is closed.
pub fn passwd(
    program: &Path,
    own: &Path,
    marker: &Path,
    box_: &Path,
    cipher: &Path,
) -> Vec<OsString> {
    let mut ask = argv(own, [OsStr::new(RELAY_ARGUMENT), marker.as_os_str()]);
    ask.extend(current_dialog(box_));
    gocryptfs(program, Phase::Passwd.flags(), &ask, &[cipher])
}

/// The dialog the relay runs, and the only one.
pub fn current_dialog(box_: &Path) -> Vec<OsString> {
    dialog(box_, "--password", PROMPT_CURRENT)
}

/// The second dialog of a change; its stdout is gocryptfs's stdin.
pub fn new_dialog(box_: &Path) -> Vec<OsString> {
    dialog(box_, "--newpassword", PROMPT_NEW)
}

/// Plain `-u`: never lazy, never forced.
pub fn unmount(program: &Path, mountpoint: &Path) -> Vec<OsString> {
    argv(program, [OsStr::new("-u"), mountpoint.as_os_str()])
}

/// Whether `gocryptfs -version` said 2.0 or later.
pub fn new_enough(line: &[u8]) -> bool {
    line.strip_prefix(VERSION_PREFIX)
        .and_then(|rest| rest.split(|b| *b == b'.').next())
        .and_then(|major| std::str::from_utf8(major).ok())
        .filter(|major| major.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|major| major.parse::<u64>().ok())
        .is_some_and(|major| major >= MINIMUM_MAJOR)
}

// --- the check before every start ----------------------------------------------------------

/// The dialogs a front end may use: an absolute kdialog for the widget, the one fixed
/// program for the app.
pub fn is_dialog(program: &OsStr, mode: Mode) -> bool {
    let path = Path::new(program);
    match mode {
        Mode::App => program == ASKPASS_PATH,
        Mode::Plasma => path.is_absolute() && path.file_name() == Some(OsStr::new(KDIALOG)),
    }
}

/// gocryptfs makes `--X` of an `-extpass` value `-X`.
fn single_dash(word: &OsStr) -> bool {
    let b = word.as_bytes();
    b.starts_with(b"-") && !b.starts_with(b"--")
}

fn absolute(word: &OsStr) -> bool {
    Path::new(word).is_absolute()
}

/// Whether `ask` is the dialog command of `phase`, word for word.
fn is_extpass(phase: Phase, ask: &[OsString], mode: Mode, own: Option<&Path>) -> bool {
    let ask = if phase == Phase::Passwd {
        // The relay: this very program, its fixed argument and the marker.
        match (ask, own) {
            ([program, word, marker, rest @ ..], Some(own))
                if program == own && word == RELAY_ARGUMENT && is_marker(marker) =>
            {
                rest
            }
            _ => return false,
        }
    } else {
        ask
    };
    let Some(program) = ask.first().filter(|p| is_dialog(p, mode)) else {
        return false;
    };
    let program = Path::new(program);
    let want = match phase {
        Phase::Init => dialog(program, "--newpassword", PROMPT_CREATE),
        Phase::Mount => dialog(program, "--password", PROMPT_UNLOCK),
        Phase::Passwd => current_dialog(program),
    };
    ask == want
}

/// The marker's path: absolute, with its one name.
pub fn is_marker(path: &OsStr) -> bool {
    absolute(path) && Path::new(path).file_name() == Some(OsStr::new(PASSWD_MARKER))
}

fn is_gocryptfs(args: &[OsString], mode: Mode, own: Option<&Path>) -> bool {
    if args == [VERSION] {
        return true;
    }
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let phase = if has("-init") {
        Phase::Init
    } else if has("-passwd") {
        Phase::Passwd
    } else {
        Phase::Mount
    };
    let (mut ask, mut dirs) = (Vec::new(), 0);
    let mut rest = args.iter();
    while let Some(word) = rest.next() {
        if word == "-extpass" {
            match rest.next() {
                Some(value) if !single_dash(value) => ask.push(value.clone()),
                _ => return false,
            }
        } else if word.as_bytes().starts_with(b"-") {
            if !phase.flags().iter().any(|f| word == f) {
                return false;
            }
        } else if absolute(word) {
            dirs += 1;
        } else {
            return false;
        }
    }
    dirs == phase.positionals() && is_extpass(phase, &ask, mode, own)
}

/// Refuses every argv that is not one of this contract's shapes for this front end: other
/// programs, other flags (key material, mount options, `-config` until there are key slots),
/// another dialog or prompt. `allow_` is refused in every word but a dialog's. `own` is this
/// program's path where the relay is expected.
pub fn check(argv: &[OsString], mode: Mode, own: Option<&Path>) -> Res<()> {
    let Some((program, args)) = argv.split_first() else {
        return Err(OS_ERROR);
    };
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if word == "-extpass" {
            words.next();
        } else if word.as_bytes().windows(6).any(|w| w == b"allow_") {
            return Err(OS_ERROR);
        }
    }
    let name = Path::new(program).file_name().and_then(OsStr::to_str);
    let fits = absolute(program)
        && match name {
            Some(GOCRYPTFS) => is_gocryptfs(args, mode, own),
            Some(FUSERMOUNT) => {
                matches!(args, [flag, point] if flag == "-u" && absolute(point))
            }
            Some(KDIALOG | ASKPASS) => {
                is_dialog(program, mode) && argv == new_dialog(Path::new(program))
            }
            _ => false,
        };
    if fits { Ok(()) } else { Err(OS_ERROR) }
}

#[cfg(test)]
#[path = "contract_tests.rs"]
mod tests;
