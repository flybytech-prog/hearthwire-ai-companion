//! The 034 skeleton of the root program: one fixed line on stderr, exit status 2.

#[test]
fn skeleton_refuses_with_a_fixed_line() {
    for args in [&[][..], &["--install", "/tmp/x"][..]] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_hearthwire-update-root"))
            .args(args)
            .env_clear()
            .output()
            .expect("run hearthwire-update-root");
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert_eq!(
            out.stderr, b"hearthwire-update-root: not yet implemented\n",
            "{args:?}"
        );
    }
}
