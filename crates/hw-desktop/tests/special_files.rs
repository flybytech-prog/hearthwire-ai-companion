//! A FIFO in place of a file is refused at once, never waited on (every open is
//! non-blocking). In its own binary, because `mkfifo` is another process (src/testkit.rs).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use hw_core::storage::Owner;
use hw_desktop::base::{Env, Fail};
use hw_desktop::{config, dropped, installinfo, mountinfo, omarchysetup};

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hw-desktop-fifo-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn fifo(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let made = std::process::Command::new("mkfifo").arg(p).status();
    assert!(made.unwrap().success());
}

fn env(root: &Path) -> Env {
    let vars = ["HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME"]
        .map(|k| (OsString::from(k), root.join(k).into_os_string()));
    Env::new(vars, Owner::current())
}

/// With a deadline of its own: an open that waits for a writer never ends.
#[test]
fn a_fifo_is_never_waited_on() {
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        every_reader();
        let _ = done.send(());
    });
    let got = wait.recv_timeout(std::time::Duration::from_secs(20));
    got.expect("a reader failed, or waits for a FIFO's writer");
}

fn every_reader() {
    let root = scratch("all");
    let env = env(&root);
    let unreadable = Err(Fail::Code("settings-unreadable"));

    fifo(&root.join("drop"));
    let r = dropped::run(&root.join("drop"), Path::new(mountinfo::MOUNTINFO));
    assert_eq!(r.text(), r#"{"ok":false,"error":"not-file"}"#);

    let config = root.join("XDG_CONFIG_HOME");
    fifo(&config.join(config::WINDOWED_RC));
    assert_eq!(
        config::widget_settings(&env, 21, &["usageMode"]),
        unreadable
    );
    fifo(&config.join(config::APPLETSRC));
    assert_eq!(
        config::widget_settings(&env, 21, &["usageMode"]),
        unreadable
    );

    let app = config.join("hearthwire-hyprland");
    fifo(&app.join("settings.json"));
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    std::fs::set_permissions(&app, mode).unwrap();
    assert_eq!(config::app_settings(&env, &["usageMode"]), unreadable);

    fifo(&root.join("etc/os-release"));
    let mut places = installinfo::Places::real(&env);
    places.os_release = vec![root.join("etc/os-release")];
    places.os_release_roots = vec![root.join("etc")];
    let r = installinfo::run(&env, &places);
    assert_eq!(r.get("distro").and_then(|d| d.as_str()), Some("other"));

    // Omarchy's Hyprland config: refused before any tool is looked for.
    fifo(&config.join("hypr/hyprland.lua"));
    std::fs::create_dir(root.join("omarchy")).unwrap();
    let places = omarchysetup::Places {
        omarchy: root.join("omarchy"),
        package: root.join("package"),
    };
    let key = Some("SUPER+SHIFT+U".into());
    let op = omarchysetup::Operation::Add(omarchysetup::Item::Keybind, key);
    let sys = hw_desktop::base::Linux::default();
    let r = omarchysetup::run(&op, &env, &places, &sys).unwrap();
    assert_eq!(r.text(), r#"{"ok":false,"error":"unsafe-file"}"#);
}
