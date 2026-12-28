//! The desktop commands (task 038): which one was asked for, the front-end rules
//! (1.x cli.py `main`), and its one-line JSON reply.

use std::net::IpAddr;
use std::path::PathBuf;

use hw_contract::catalog::ProviderId;
use hw_desktop::base::{Env, Fail, Linux, Res, error_reply};
use hw_desktop::frontend::{self, Mode};
use hw_desktop::json::J;
use hw_desktop::{
    agentspanel, dropped, httpwarned, installinfo, mountinfo, omarchysetup, portowner, prompts,
    settingsbackup, usagehistory, vaultmount, webdata,
};

/// The exit status after a stop signal (1.x `termination.EXIT_CODE`).
const STOPPED: u8 = 143;

/// One desktop command, its arguments checked.
#[derive(Debug, PartialEq, Eq)]
pub struct Desktop {
    /// `--applet`, also where the command itself ignores it: the front-end rule looks at it.
    pub applet: Option<u64>,
    pub job: Job,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Job {
    PortOwner(u16, Option<IpAddr>),
    InstallInfo,
    WebData(webdata::Operation),
    Prompts(prompts::Operation),
    ReadDropped(PathBuf),
    UsageHistory(usagehistory::Operation),
    SettingsBackup(settingsbackup::Operation),
    OmarchySetup(omarchysetup::Operation),
    /// `--agents-panel clear`, keeping these providers' records.
    AgentsClear(Vec<ProviderId>),
    AgentsStale,
    HttpWarned(httpwarned::Operation),
}

/// Whether this front end may not run the command: a widget never touches the app's id, the
/// app touches nothing but its own.
fn refused(d: &Desktop, mode: Mode) -> bool {
    d.applet.is_some_and(|a| !frontend::applet_allowed(a, mode))
        || (mode == Mode::App && d.job == Job::UsageHistory(usagehistory::Operation::ClearAll))
}

fn act(job: &Job, env: &Env) -> Res<J> {
    let sys = Linux::default();
    match job {
        Job::PortOwner(port, address) => {
            let places = portowner::Places::real(env.owner.0);
            Ok(portowner::run(*port, *address, &places))
        }
        Job::InstallInfo => Ok(installinfo::run(env, &installinfo::Places::real(env))),
        Job::WebData(op) => webdata::run(op, env, &vaultmount::Places::real(env.owner), &sys),
        Job::Prompts(op) => {
            let desk = prompts::Desk {
                env,
                places: &vaultmount::Places::real(env.owner),
                sys: &sys,
                lstat: &frontend::real_lstat,
            };
            prompts::run(op, desk)
        }
        Job::ReadDropped(path) => Ok(dropped::run(path, mountinfo::MOUNTINFO.as_ref())),
        Job::UsageHistory(op) => usagehistory::run(op, env, &sys),
        Job::SettingsBackup(op) => settingsbackup::run(op, env, &sys),
        Job::OmarchySetup(op) => omarchysetup::run(op, env, &omarchysetup::Places::default(), &sys),
        Job::AgentsClear(keep) => agentspanel::clear(keep, env),
        Job::AgentsStale => agentspanel::stale(env),
        Job::HttpWarned(op) => httpwarned::run(op, env, &sys),
    }
}

/// The reply line and the exit status. A panic is a code like any other surprise (1.x
/// `_helper_reply`); the panic hook has said its one fixed line.
fn guarded(act: impl FnOnce() -> Res<J> + std::panic::UnwindSafe, surprise: &str) -> (J, u8) {
    match std::panic::catch_unwind(act) {
        Ok(Ok(reply)) => (reply, 0),
        Ok(Err(Fail::Stopped)) => (error_reply("interrupted"), STOPPED),
        Ok(Err(Fail::Code(code))) => (error_reply(code), 0),
        Err(_) => (error_reply(surprise), 0),
    }
}

/// Runs the command in this front end.
pub fn run(d: &Desktop, env: &Env, mode: Mode) -> (Vec<u8>, u8) {
    if refused(d, mode) {
        return line(&error_reply("applet-not-found"), 0);
    }
    if matches!(d.job, Job::Prompts(_) | Job::OmarchySetup(_)) {
        // These undo their unfinished step first. A run that can't hold the signals still
        // works; a signal then ends it, as any other command.
        let _ = hw_core::tool::hold_stop_signals();
    }
    let surprise = match d.job {
        Job::PortOwner(..) => "unreadable",
        _ => "os-error",
    };
    let act = std::panic::AssertUnwindSafe(|| act(&d.job, env));
    let (reply, code) = guarded(act, surprise);
    line(&reply, code)
}

/// Runs one `--vault` operation in its worker (hw-vault).
pub fn vault(op: hw_vault::Operation, env: &Env, worker: &hw_vault::Worker) -> (Vec<u8>, u8) {
    let places = vaultmount::Places::real(env.owner);
    let act = std::panic::AssertUnwindSafe(|| hw_vault::run(op, env, &places, worker));
    let (reply, code) = guarded(act, "os-error");
    line(&reply, code)
}

pub fn line(reply: &J, code: u8) -> (Vec<u8>, u8) {
    (format!("{}\n", reply.text()).into_bytes(), code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surprise_is_a_code() {
        let text = |f: fn() -> Res<J>, word| {
            let (reply, code) = guarded(f, word);
            (reply.text(), code)
        };
        let error = |c: &str| format!(r#"{{"ok":false,"error":"{c}"}}"#);
        assert_eq!(
            text(|| panic!("secret"), "os-error"),
            (error("os-error"), 0)
        );
        assert_eq!(
            text(|| panic!("secret"), "unreadable"),
            (error("unreadable"), 0)
        );
        assert_eq!(
            text(|| Err(Fail::Stopped), "os-error"),
            (error("interrupted"), 143)
        );
        assert_eq!(
            text(|| Err(Fail::Code("busy")), "os-error"),
            (error("busy"), 0)
        );
    }

    /// 1.x test_frontend.py `refused_ids`, for every command that takes `--applet`.
    #[test]
    fn each_front_end_refuses_the_others_ids() {
        let app = frontend::APP_APPLET_ID;
        let d = |applet, job| Desktop { applet, job };
        let status = || Job::SettingsBackup(settingsbackup::Operation::Status);
        for (applet, plasma, own) in [(1, false, true), (app - 1, false, true), (app, true, false)]
        {
            assert_eq!(refused(&d(Some(applet), status()), Mode::Plasma), plasma);
            assert_eq!(refused(&d(Some(applet), status()), Mode::App), own);
        }
        let all = d(None, Job::UsageHistory(usagehistory::Operation::ClearAll));
        assert!(refused(&all, Mode::App) && !refused(&all, Mode::Plasma));
        assert!(!refused(&d(None, status()), Mode::App));
    }
}
