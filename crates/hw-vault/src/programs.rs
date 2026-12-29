//! Starting the tools of a `--vault` run and waiting for them: every start goes through
//! `begin` or `ask`, and both check the contract first.

use std::ffi::{OsStr, OsString};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::dirops::Meta;
use hw_core::tool::{Call, Done};
use hw_desktop::base::{Env, Fail, Res, Sys, check_stop};
use hw_desktop::frontend::Mode;

use crate::contract::{self, Known};

/// What a gocryptfs or a store's tool that is already writing gets after a stop. The front
/// end's kill comes sooner, but it reaches only the front.
pub const FINISH: Duration = Duration::from_secs(10);
/// The most `ask` takes of an answer.
const MAX_ANSWER: usize = 4096;
const FIRST_LOOK: Duration = Duration::from_millis(1);
pub const LOOK: Duration = Duration::from_millis(50);

pub const MISSING: Fail = Fail::Code("missing-tool");

/// A started program. Dropping it ends it, its whole group with it, when it still runs; one
/// that ended by itself is only reaped.
pub trait Proc {
    fn exited(&self) -> bool;
    /// Its exit code; `None` when a signal ended it.
    fn code(&mut self) -> Option<i32>;
}

/// The pipe ends a program gets; /dev/null where there is none.
#[derive(Debug, Default)]
pub struct Ends {
    pub stdin: Option<OwnedFd>,
    pub stdout: Option<OwnedFd>,
}

/// The system of a `--vault` run (`worker::Worker`; tests: a fake with its own time).
pub trait Kit: Sys {
    fn start(
        &self,
        argv: &[OsString],
        env: &[(OsString, OsString)],
        ends: Ends,
    ) -> Option<Box<dyn Proc>>;
    /// This program's path, while the name still is the file that runs.
    fn own_path(&self) -> Option<PathBuf>;
    fn lstat(&self, path: &Path) -> Option<Meta>;
}

#[derive(Clone, Copy)]
pub struct Programs<'a> {
    pub env: &'a Env,
    pub mode: Mode,
    pub kit: &'a dyn Kit,
}

impl Programs<'_> {
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        hw_core::program::find(name, self.env.path())
    }

    /// The user's environment, for every tool: gocryptfs hands it on to the program it reads a
    /// key from. Without libsecret's `SECRET_BACKEND`: that can put the key in a file of its own,
    /// while busctl asks the Secret Service whether it is gone.
    fn vars(&self) -> Vec<(OsString, OsString)> {
        let vars = self.env.vars.iter().cloned();
        vars.filter(|(k, _)| k != "SECRET_BACKEND").collect()
    }

    /// Starts a program that may wait for the user: never after a stop.
    pub fn start(&self, argv: &[OsString], known: Known, ends: Ends) -> Res<Box<dyn Proc>> {
        check_stop(self.kit)?;
        self.begin(argv, known, ends)
    }

    /// Starts a program, also after a stop.
    pub fn begin(&self, argv: &[OsString], known: Known, ends: Ends) -> Res<Box<dyn Proc>> {
        contract::check(argv, self.mode, known)?;
        self.kit.start(argv, &self.vars(), ends).ok_or(MISSING)
    }

    /// The one place that takes a tool's output: the version line, and the answers of qdbus6
    /// and busctl (a boolean, the wallet's name, a handle, paths of items). `None` when it is
    /// no such question, the tool failed, or it said more than an answer can be. A stop does
    /// not cut it short.
    pub fn ask(&self, argv: &[OsString], timeout: Duration) -> Option<String> {
        contract::check_question(argv, self.mode).ok()?;
        let (program, args) = argv.split_first()?;
        let args: Option<Vec<&str>> = args.iter().map(|a| OsStr::to_str(a)).collect();
        let done = self.kit.run(Call {
            exe: Path::new(program),
            args: &args?,
            env: &self.vars(),
            timeout: Some(timeout),
            max_out: MAX_ANSWER,
            out: None,
            stop: None,
        });
        match done {
            Done::Exited { code: Some(0), out } => String::from_utf8(out).ok(),
            _ => None,
        }
    }

    /// The exit code (-1: a signal ended it); `None` after `timeout`. With `stoppable`, a
    /// stop ends the wait, but not when the program had ended first: that step is finished.
    pub fn wait(
        &self,
        p: &mut dyn Proc,
        timeout: Option<Duration>,
        stoppable: bool,
    ) -> Res<Option<i32>> {
        let until = timeout.map(|t| self.kit.mono() + t);
        let mut pause = FIRST_LOOK;
        while !p.exited() {
            if stoppable {
                check_stop(self.kit)?;
            }
            let mut nap = pause;
            if let Some(until) = until {
                let left = until.saturating_sub(self.kit.mono());
                if left.is_zero() {
                    return Ok(None);
                }
                nap = nap.min(left);
            }
            self.kit.sleep(nap);
            pause = (pause * 2).min(LOOK);
        }
        Ok(Some(p.code().unwrap_or(-1)))
    }

    /// `wait` for a step that may be past its last question: `writing` says at a stop
    /// whether it is, and then it gets `FINISH`.
    pub fn wait_or_finish(
        &self,
        p: &mut dyn Proc,
        timeout: Option<Duration>,
        writing: impl FnOnce() -> bool,
    ) -> Res<Option<i32>> {
        match self.wait(p, timeout, true) {
            Err(Fail::Stopped) if writing() => match self.wait(p, Some(FINISH), false)? {
                None => Err(Fail::Stopped),
                code => Ok(code),
            },
            other => other,
        }
    }
}
