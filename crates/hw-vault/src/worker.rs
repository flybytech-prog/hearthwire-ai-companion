//! The two processes of one `--vault` run (1.x core/worker.py).
//!
//! The front (what the front end started) takes no lock and opens nothing: it starts this
//! program again with `--vault-worker <its pid>` before the same arguments, passes a stop
//! signal on, waits, and prints the worker's one reply. So a SIGKILL of the front reaches a
//! process that is still there to undo the step.
//!
//! The worker learns of the front's end in two ways: SIGTERM (the kernel's parent-death
//! signal, held back as a flag), and its parent being another process. The second one also
//! counts when SIGTERM was ignored when the front end started us.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::dirops::Meta;
use hw_core::tool::{self, Again, Call, Done, Step};
use hw_desktop::base::{Linux, Sys, error_reply};
use hw_desktop::frontend;

use crate::flow::{Ends, Kit, Proc};

pub const WORKER_ARGUMENT: &str = "--vault-worker";
/// The exit status after a stop signal (1.x `termination.EXIT_CODE`).
const STOPPED: u8 = 143;

/// The worker's system: the real one, and the front it works for.
#[derive(Debug)]
pub struct Worker {
    linux: Linux,
    front: i32,
}

impl Sys for Worker {
    fn unix(&self) -> i64 {
        self.linux.unix()
    }
    fn mono(&self) -> Duration {
        self.linux.mono()
    }
    fn sleep(&self, d: Duration) {
        self.linux.sleep(d);
    }
    fn stopped(&self) -> bool {
        self.linux.stopped() || !tool::parent_is(self.front)
    }
    fn run(&self, call: Call<'_>) -> Done {
        self.linux.run(call)
    }
}

impl Proc for Step {
    fn exited(&self) -> bool {
        Step::exited(self)
    }
    fn code(&mut self) -> Option<i32> {
        Step::code(self)
    }
}

impl Kit for Worker {
    fn start(
        &self,
        argv: &[OsString],
        env: &[(OsString, OsString)],
        ends: Ends,
    ) -> Option<Box<dyn Proc>> {
        let step = Step::start(argv, env, ends.stdin, ends.stdout)?;
        Some(Box::new(step))
    }
    fn own_path(&self) -> Option<PathBuf> {
        tool::own_path()
    }
    fn lstat(&self, path: &Path) -> Option<Meta> {
        frontend::real_lstat(path)
    }
}

/// The worker of the front whose pid is `word`; `None` unless that process really started
/// this one as its worker (then the argument is like any unknown option). Holds the stop
/// signals back from here on.
pub fn worker_of(word: &OsStr) -> Option<Worker> {
    let front: i32 = word.to_str()?.parse().ok()?;
    if !tool::is_worker_of(front) {
        return None;
    }
    // Without it a stop signal ends the worker in the middle of a step.
    tool::hold_stop_signals().ok()?;
    Some(Worker {
        linux: Linux::default(),
        front,
    })
}

/// Runs `args` (a checked `--vault` command line) in a worker: the reply and exit status.
pub fn front(args: &[OsString]) -> (Vec<u8>, u8) {
    // A front that cannot hold them just dies of one, which the worker sees.
    let _ = tool::hold_stop_signals();
    let pid = std::process::id().to_string();
    let mut all = vec![OsString::from(WORKER_ARGUMENT), pid.into()];
    all.extend_from_slice(args);
    answer(tool::run_again(&all))
}

/// The worker's own reply and exit status when it gave one, else a fixed one.
fn answer(end: Option<Again>) -> (Vec<u8>, u8) {
    let line = |code: &str| format!("{}\n", error_reply(code).text()).into_bytes();
    match end {
        Some(Again {
            code: Some(code @ (0 | 143)),
            out,
            ..
        }) if out.ends_with(b"}\n") => (out, if code == 0 { 0 } else { STOPPED }),
        // Stopped before it held the signals back: nothing had begun.
        Some(Again { stopped: true, .. }) => (line("interrupted"), STOPPED),
        _ => (line("os-error"), 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_front_says_what_the_worker_said_or_a_fixed_line() {
        let end = |code, out: &str, stopped| {
            let out = out.as_bytes().to_vec();
            let (out, code) = answer(Some(Again { code, out, stopped }));
            (String::from_utf8(out).unwrap(), code)
        };
        let ok = "{\"ok\":true}\n";
        let error = |c: &str| format!("{{\"ok\":false,\"error\":\"{c}\"}}\n");
        assert_eq!(end(Some(0), ok, false), (ok.into(), 0));
        // It finished all the same: a stop does not turn that into a failure.
        assert_eq!(end(Some(0), ok, true), (ok.into(), 0));
        let stopped = error("interrupted");
        assert_eq!(end(Some(143), &stopped, true), (stopped.clone(), 143));
        assert_eq!(end(None, "", true), (stopped, 143));
        for (code, out) in [
            (None, ""),
            (Some(1), ""),
            (Some(0), ""),
            (Some(0), "{\"ok\""),
        ] {
            assert_eq!(end(code, out, false), (error("os-error"), 0));
        }
        let none = answer(None);
        assert_eq!(none, (error("os-error").into_bytes(), 0));
    }

    /// Neither the wrong pid nor the right one alone makes a worker.
    #[test]
    fn nobody_else_is_a_worker() {
        let parent = std::os::unix::process::parent_id();
        for word in [
            parent.to_string(), // Right, but this process has no death signal.
            "1".into(),
            "0".into(),
            "-1".into(),
            String::new(),
        ] {
            assert!(worker_of(OsStr::new(&word)).is_none(), "{word}");
        }
    }
}
