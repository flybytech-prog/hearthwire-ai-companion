//! hw-core: storage (0600/0700, `O_NOFOLLOW`, owner check, atomic rename), locking,
//! environment capture, discovery, strict JSON limits, time and the `Transport` trait
//! (plan §2.1).
//!
//! Task 034: an empty skeleton, except the `test-transport` marker.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use rustix as _;
use serde as _;
use serde_json as _;
use time as _;
use zeroize as _;

/// The fixture transport (plan §2.2). Compiled only with the `test-transport` feature,
/// which is off by default and in every release build.
#[cfg(feature = "test-transport")]
pub mod test_transport {
    /// A binary contains this text exactly when it was built with `test-transport`.
    /// The release checks (checks.sh `rust` step, CI) fail when they find it.
    pub const MARKER: &str = "hearthwire-test-transport-marker-v1";
    /// The test-only flag that names the fixture directory.
    pub const FIXTURE_FLAG: &str = "--test-fixtures";
    /// The test-only flag that prints `MARKER` on stdout: the golden runner's check that
    /// it drives a test-transport build (crates/hearthwire/tests/golden_runner.rs).
    pub const PROBE_FLAG: &str = "--test-transport-probe";
    /// The scenario file in a fixture directory (hw_contract::fixture).
    pub const SCENARIO_FILE: &str = "scenario.json";
    /// The largest fixture file read.
    pub const MAX_FIXTURE_BYTES: u64 = 1024 * 1024;

    use std::fs;
    use std::io::{self, Read};
    use std::path::Path;

    /// Reads `name` from the fixture directory `dir`: a regular file (no symlink, checked
    /// without following one), at most `MAX_FIXTURE_BYTES`. `name` is one plain file name.
    pub fn read_fixture(dir: &Path, name: &str) -> io::Result<Vec<u8>> {
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        if !fs::symlink_metadata(dir)?.is_dir() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let path = dir.join(name);
        let meta = fs::symlink_metadata(&path)?;
        if !meta.file_type().is_file() || meta.len() > MAX_FIXTURE_BYTES {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        let mut out = Vec::new();
        fs::File::open(&path)?
            .take(MAX_FIXTURE_BYTES + 1)
            .read_to_end(&mut out)?;
        if out.len() as u64 > MAX_FIXTURE_BYTES {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        Ok(out)
    }

    #[cfg(test)]
    mod tests {
        use super::{MAX_FIXTURE_BYTES, read_fixture};
        use std::fs;

        fn scratch(tag: &str) -> std::path::PathBuf {
            let d = std::env::temp_dir().join(format!("hw-core-tt-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir(&d).unwrap();
            d
        }

        #[cfg(unix)]
        #[test]
        fn reads_only_plain_regular_files_within_the_cap() {
            let d = scratch("read");
            fs::write(d.join("scenario.json"), b"{}").unwrap();
            assert_eq!(read_fixture(&d, "scenario.json").unwrap(), b"{}");
            std::os::unix::fs::symlink(d.join("scenario.json"), d.join("link.json")).unwrap();
            assert!(read_fixture(&d, "link.json").is_err(), "symlink followed");
            fs::create_dir(d.join("sub")).unwrap();
            assert!(read_fixture(&d, "sub").is_err(), "directory read");
            for bad in ["", ".", "..", "sub/x", "../scenario.json"] {
                assert!(read_fixture(&d, bad).is_err(), "{bad:?}");
            }
            let big = vec![b' '; usize::try_from(MAX_FIXTURE_BYTES).unwrap() + 1];
            fs::write(d.join("big.json"), big).unwrap();
            assert!(read_fixture(&d, "big.json").is_err(), "over the cap");
            assert!(read_fixture(&d, "missing.json").is_err());
            fs::remove_dir_all(&d).unwrap();
        }
    }
}
