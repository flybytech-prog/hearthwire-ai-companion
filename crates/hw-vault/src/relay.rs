//! The `-extpass` relay of a passphrase change (1.x core/extpass_relay.py), a hidden mode of
//! this same program:
//!
//! `hearthwire --vault-relay <marker> <dialog> <the dialog's own arguments>`
//!
//! gocryptfs runs it. The dialog inherits its stdout, gocryptfs's own pipe, so the current
//! passphrase goes straight from the dialog to gocryptfs; nothing here reads it. Once the
//! dialog is closed, its exit status (a number, nothing else) appears at `<marker>` by a
//! rename: only then may the second dialog open. If that fails the relay fails, so gocryptfs
//! gives up and the helper is not left waiting.
//!
//! It takes only the one command line of the contract and only with a pipe as its stdout;
//! anything else runs nothing. It does not ask who called it: that exact line works for any
//! program of the user, which could run the same dialog itself.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use hw_core::dirops::{self, Meta};
use hw_core::storage::{Access, FILE_MODE, Owner, PrivateDir};
use hw_core::tool;
use hw_desktop::frontend::{self, ASKPASS_PATH, Mode};

use crate::contract::{PASSWD_MARKER, current_dialog, is_dialog, is_marker};

pub const RELAY_ARGUMENT: &str = "--vault-relay";

/// Bad arguments: the caller says so as for any other unknown option.
const REFUSED: Option<u8> = None;
/// A shell's code for a program that did not start.
const NOT_STARTED: u8 = 127;

fn takes(args: &[OsString], lstat: &dyn Fn(&Path) -> Option<Meta>) -> bool {
    let [marker, ask @ ..] = args else {
        return false;
    };
    let Some(program) = ask.first() else {
        return false;
    };
    // gocryptfs's environment does not name the front end, so either one's dialog will do.
    let trusted = is_dialog(program, Mode::Plasma)
        || (is_dialog(program, Mode::App)
            && frontend::trusted_program(ASKPASS_PATH.as_ref(), lstat));
    is_marker(marker) && trusted && ask == current_dialog(Path::new(program))
}

fn is_pipe(meta: Meta) -> bool {
    meta.mode & 0o170_000 == 0o010_000
}

/// Runs the dialog and publishes how it ended; the exit status of the relay.
pub fn relay(args: &[OsString]) -> Option<u8> {
    let piped = dirops::meta(std::io::stdout()).is_ok_and(is_pipe);
    if !piped || !takes(args, &frontend::real_lstat) {
        return REFUSED;
    }
    let status = match tool::run_here(&args[1..]) {
        // A signal ended it: failed.
        Ok(code) => code.and_then(|c| u8::try_from(c).ok()).unwrap_or(1),
        Err(_) => NOT_STARTED,
    };
    Some(if publish(&args[0], status) { status } else { 1 })
}

fn publish(marker: &OsStr, status: u8) -> bool {
    let Some(folder) = Path::new(marker).parent() else {
        return false;
    };
    let Ok(Some(dir)) = PrivateDir::open(folder, &[], Access::Read, Owner::current()) else {
        return false;
    };
    let temporary = format!("{PASSWD_MARKER}.tmp");
    if dir
        .create_at(&temporary, status.to_string().as_bytes(), FILE_MODE)
        .is_err()
    {
        return false;
    }
    let done = dir.rename_at(&temporary, PASSWD_MARKER).is_ok();
    if !done {
        let _ = dir.unlink_at(&temporary);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::scratch;

    fn words(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn takes_any(args: &[OsString]) -> bool {
        takes(args, &|_| None)
    }

    /// The app's dialog only while it and every folder above it are root's alone.
    #[test]
    fn the_apps_dialog_must_be_roots() {
        let mut ask = words(&["/run/x/passwd.status"]);
        ask.extend(current_dialog(Path::new(ASKPASS_PATH)));
        let with = |uid: u32, mode: u32| {
            let lstat = move |p: &Path| {
                let is_box = p == Path::new(ASKPASS_PATH);
                Some(Meta {
                    dev: 1,
                    ino: 1,
                    mode: if is_box { 0o100_000 | mode } else { 0o040_755 },
                    uid: if is_box { uid } else { 0 },
                    links: 1,
                    size: 1,
                })
            };
            takes(&ask, &lstat)
        };
        assert!(with(0, 0o755));
        assert!(!with(1000, 0o755) && !with(0, 0o775) && !with(0, 0o644));
        assert!(!takes(&ask, &|_| None));
    }

    /// Only the contract's command line, for either front end's dialog.
    #[test]
    fn only_the_one_command_line() {
        let ask = |marker: &str, program: &str| {
            let mut v = words(&[marker]);
            v.extend(current_dialog(Path::new(program)));
            v
        };
        let good = ask("/run/x/passwd.status", "/usr/bin/kdialog");
        assert!(takes_any(&good));
        for bad in [
            ask("/run/x/other", "/usr/bin/kdialog"),
            ask("passwd.status", "/usr/bin/kdialog"),
            ask("/run/x/passwd.status", "kdialog"),
            ask("/run/x/passwd.status", "/bin/sh"),
            ask("/run/x/passwd.status", "/tmp/hearthwire-askpass"),
            good[..2].to_vec(),
            good[..1].to_vec(),
            vec![],
        ] {
            assert!(!takes_any(&bad), "{bad:?}");
        }
        for i in 2..good.len() {
            let mut other = good.clone();
            other[i] = "x".into();
            assert!(!takes_any(&other), "word {i}");
        }
        let mut more = good;
        more.push("--default".into());
        assert!(!takes_any(&more));
    }

    #[test]
    fn the_status_is_published_once_and_privately() {
        let root = scratch("relay");
        let marker = root.join(PASSWD_MARKER);
        assert!(publish(marker.as_os_str(), 7));
        assert_eq!(std::fs::read(&marker).unwrap(), b"7");
        assert_eq!(crate::testkit::mode(&marker), 0o600);
        // A name in the way is never written through.
        std::fs::remove_file(&marker).unwrap();
        let precious = root.join("precious");
        std::os::unix::fs::symlink(&precious, root.join("passwd.status.tmp")).unwrap();
        assert!(!publish(marker.as_os_str(), 0));
        assert!(!marker.exists() && !precious.exists());
        assert!(!publish(root.join("none/passwd.status").as_os_str(), 0));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
