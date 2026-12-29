//! Which front end runs the helper (1.x core/frontend.py): the Plasma widget or the
//! hearthwire-hyprland app.
//!
//! `HEARTHWIRE_FRONTEND` unset or `plasma` is the widget, `app` the app; anything else (the
//! empty string too) is `bad-frontend` and nothing runs. No option chooses it. The app has
//! one reserved applet id, 2^31: in app mode every `--applet` must be it, in Plasma mode it
//! is refused (`applet-not-found`), so the two never mix their files.

use std::path::Path;

use hw_core::dirops::{self, Meta};

use crate::base::{Env, Res, refuse};

pub const VARIABLE: &str = "HEARTHWIRE_FRONTEND";

/// The app's applet id: one more than the largest 32-bit signed one, still a valid
/// `--applet`.
pub const APP_APPLET_ID: u64 = 1 << 31;
/// The largest `--applet`, `--generation`, `--keep` and `--id`.
pub const MAX_INT_ARGUMENT: u64 = 1 << 31;

pub const APP_NAME: &str = "hearthwire-hyprland";
/// The app's text box, used only at this path and only while `trusted_program` takes it.
pub const ASKPASS_PATH: &str = "/usr/lib/hearthwire-hyprland/hearthwire-askpass";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Plasma,
    App,
}

/// The front end of `env`, else `bad-frontend`.
pub fn mode(env: &Env) -> Res<Mode> {
    match env.var(VARIABLE).map(|v| v.to_str()) {
        None | Some(Some("plasma")) => Ok(Mode::Plasma),
        Some(Some("app")) => Ok(Mode::App),
        Some(_) => refuse("bad-frontend"),
    }
}

/// App mode takes only `APP_APPLET_ID`; Plasma mode takes any id but that one.
pub fn applet_allowed(applet: u64, mode: Mode) -> bool {
    (applet == APP_APPLET_ID) == (mode == Mode::App)
}

/// `applet-not-found` unless `applet` belongs to the current front end. Each command that
/// takes an applet asks this itself too, not only the command line.
pub fn check_applet(applet: u64, env: &Env) -> Res<()> {
    if applet_allowed(applet, mode(env)?) {
        Ok(())
    } else {
        refuse("applet-not-found")
    }
}

/// 1.x `askpass_path`: whether `path` may run as the app's text box. It must be a regular
/// file (not a link) of root's, executable, without set-id bits, that nobody else may
/// write; and so every folder above it (a real folder of root's nobody else may write), so
/// only root could have put it there or could swap it. `lstat` is for tests.
pub fn trusted_program(path: &Path, lstat: &dyn Fn(&Path) -> Option<Meta>) -> bool {
    let root_only = |m: &Meta| m.uid == 0 && m.mode & 0o022 == 0;
    let file = lstat(path).is_some_and(|m| {
        m.is_file() && root_only(&m) && m.mode & 0o6000 == 0 && m.mode & 0o111 != 0
    });
    path.is_absolute()
        && file
        && path
            .ancestors()
            .skip(1)
            .all(|d| lstat(d).is_some_and(|m| m.is_dir() && root_only(&m)))
}

/// The real `lstat` for `trusted_program`.
pub fn real_lstat(path: &Path) -> Option<Meta> {
    dirops::lstat(path).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::Fail;
    use crate::testkit::env_of;

    #[test]
    fn unset_plasma_or_app_and_nothing_else() {
        assert_eq!(mode(&env_of(&[])), Ok(Mode::Plasma));
        assert_eq!(mode(&env_of(&[(VARIABLE, "plasma")])), Ok(Mode::Plasma));
        assert_eq!(mode(&env_of(&[(VARIABLE, "app")])), Ok(Mode::App));
        for bad in [
            "", "App", "APP", "app ", " app", "plasma\n", "kde", "omarchy", "hyprland", "1",
        ] {
            let got = mode(&env_of(&[(VARIABLE, bad)]));
            assert_eq!(got, Err(Fail::Code("bad-frontend")), "{bad:?}");
        }
    }

    #[test]
    fn each_front_end_has_its_own_ids() {
        assert_eq!(APP_APPLET_ID, 2_147_483_648);
        for id in [1, 7, 2_147_483_647] {
            assert!(!applet_allowed(id, Mode::App) && applet_allowed(id, Mode::Plasma));
        }
        assert!(applet_allowed(APP_APPLET_ID, Mode::App));
        assert!(!applet_allowed(APP_APPLET_ID, Mode::Plasma));
        let app = env_of(&[(VARIABLE, "app")]);
        assert_eq!(check_applet(7, &app), Err(Fail::Code("applet-not-found")));
        assert_eq!(check_applet(APP_APPLET_ID, &app), Ok(()));
        let odd = env_of(&[(VARIABLE, "x")]);
        assert_eq!(check_applet(7, &odd), Err(Fail::Code("bad-frontend")));
    }

    /// 1.x task 014: only a program only root could have put there or could swap.
    #[test]
    fn the_text_box_must_be_roots_alone() {
        let m = |mode: u32, uid: u32| Meta {
            dev: 1,
            ino: 1,
            mode,
            uid,
            links: 1,
            size: 1,
        };
        let path = Path::new(ASKPASS_PATH);
        let ask = |file: Meta, dir: Meta, odd: Option<(&str, Meta)>| {
            trusted_program(path, &|p| {
                match odd {
                    Some((o, m)) if p == Path::new(o) => return Some(m),
                    _ => {}
                }
                Some(if p == path { file } else { dir })
            })
        };
        let (file, dir) = (m(0o100_755, 0), m(0o040_755, 0));
        assert!(ask(file, dir, None));
        for (name, bad) in [
            ("another user's file", m(0o100_755, 1000)),
            ("group-writable file", m(0o100_775, 0)),
            ("world-writable file", m(0o100_757, 0)),
            ("setuid file", m(0o104_755, 0)),
            ("setgid file", m(0o102_755, 0)),
            ("file nobody may run", m(0o100_644, 0)),
            ("link", m(0o120_777, 0)),
            ("folder in the file's place", m(0o040_755, 0)),
        ] {
            assert!(!ask(bad, dir, None), "{name}");
        }
        for d in ["/", "/usr", "/usr/lib", "/usr/lib/hearthwire-hyprland"] {
            for (name, bad) in [
                ("another user's folder", m(0o040_755, 1000)),
                ("group-writable folder", m(0o040_775, 0)),
                ("sticky world-writable folder", m(0o041_777, 0)),
                ("link", m(0o120_777, 0)),
            ] {
                assert!(!ask(file, dir, Some((d, bad))), "{d}: {name}");
            }
        }
        assert!(!trusted_program(path, &|_| None));
        assert!(!trusted_program(Path::new("rel"), &|_| Some(file)));
    }
}
