//! `dirops::is_locked` sees a POSIX (`fcntl`) lock, which only another process can hold
//! against us: Chromium's LevelDB locks its `LOCK` files this way. This binary runs itself
//! as the holder.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};

use hw_core::dirops::is_locked;

const HOLD: &str = "HW_TEST_HOLD_LOCK";

fn open(p: &Path) -> File {
    File::options().read(true).write(true).open(p).unwrap()
}

#[test]
fn a_posix_lock_of_another_process_is_seen() {
    if let Some(path) = std::env::var_os(HOLD) {
        let f = open(path.as_ref());
        rustix::fs::fcntl_lock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
        eprintln!("held");
        let _ = std::io::stdin().read(&mut [0]); // Until the parent closes the pipe.
        return;
    }
    let path = std::env::temp_dir().join(format!("hw-posix-lock-{}", std::process::id()));
    std::fs::write(&path, b"").unwrap();
    let file = open(&path);
    assert!(!is_locked(&file));
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("--nocapture")
        .env(HOLD, &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stderr.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "held\n");
    assert!(is_locked(&file));
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    assert!(!is_locked(&file));
    std::fs::remove_file(&path).unwrap();
}
