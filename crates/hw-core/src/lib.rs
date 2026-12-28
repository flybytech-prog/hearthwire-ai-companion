//! hw-core: storage (0600/0700, `O_NOFOLLOW`, owner check, atomic rename), locking,
//! environment capture, discovery, strict JSON limits, time and the `Transport` trait
//! (plan §2.1).
//!
//! Task 036: the foundations that 037-039 build on (plan §2.1, §2.5, revision 3). Each
//! OS-specific piece sits behind a small trait (`storage::Dirs`, `env::ShellRunner`,
//! `transport::Transport`); 2.0 has the Linux implementations only.
#![forbid(unsafe_code)]

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// a later phase on.
use time as _;

pub mod dirops;
pub mod discovery;
pub mod env;
pub mod foreign;
pub mod json;
pub mod keyring;
pub mod lock;
pub mod program;
pub mod secret;
pub mod storage;
pub mod tool;
pub mod transport;
pub mod url;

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
    /// The largest fixture file read: room for answers over the 1 MiB body cap (036:
    /// the cap test needs a body of `MAX_BODY + 1` bytes).
    pub const MAX_FIXTURE_BYTES: u64 = 4 * 1024 * 1024;

    use std::fs;
    use std::io::{self, Read};
    use std::path::Path;

    use rustix::fs::{Mode, OFlags};

    /// Reads `name` from the fixture directory `dir`: a regular file, at most
    /// `MAX_FIXTURE_BYTES`. `name` is one plain file name. The directory and the file are
    /// each opened with `O_NOFOLLOW` (no symlink is followed, no check-then-open gap), the
    /// file without blocking (a FIFO never hangs the run), and the checks are made on the
    /// opened handle.
    pub fn read_fixture(dir: &Path, name: &str) -> io::Result<Vec<u8>> {
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let dir_fd = rustix::fs::open(
            dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let file_fd = rustix::fs::openat(
            &dir_fd,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let file = fs::File::from(file_fd);
        let meta = file.metadata()?;
        if !meta.file_type().is_file() || meta.len() > MAX_FIXTURE_BYTES {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        let mut out = Vec::new();
        file.take(MAX_FIXTURE_BYTES + 1).read_to_end(&mut out)?;
        if out.len() as u64 > MAX_FIXTURE_BYTES {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        Ok(out)
    }

    /// The recorded answers of the fixture transport in a fixture directory.
    pub const TRANSPORT_FILE: &str = "transport.json";

    use crate::secret::Secret;
    use crate::transport::{
        HostSet, MAX_BODY, NetError, Reply, Request, Transport, check_request, kept_headers,
    };

    /// The fixture transport (plan §2.2): answers from `transport.json`
    /// (`{"responses": [{"method", "url", "status", "headers", "body"} | {"method", "url",
    /// "fail": "transport" | "cut_short"}]}`), matched by method and the URL rebuilt from
    /// its parsed parts. It applies the same target rules as hw-net before looking.
    /// Several answers for one method and URL are given in file order, one per request;
    /// the last of them repeats (037: a 401, then a 200 after the refresh).
    #[derive(Debug)]
    pub struct FixtureTransport {
        responses: Vec<serde_json::Value>,
        used: std::sync::Mutex<Vec<bool>>,
    }

    impl FixtureTransport {
        /// Reads `dir/transport.json` (strict JSON, `MAX_FIXTURE_BYTES`).
        pub fn load(dir: &Path) -> io::Result<Self> {
            let bytes = read_fixture(dir, TRANSPORT_FILE)?;
            let doc = crate::json::parse_object(
                &bytes,
                crate::json::Limits {
                    max_bytes: MAX_FIXTURE_BYTES as usize,
                    max_depth: 8,
                },
            )
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
            let responses = doc
                .get("responses")
                .and_then(|r| r.as_array())
                .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?
                .clone();
            let used = std::sync::Mutex::new(vec![false; responses.len()]);
            Ok(Self { responses, used })
        }
    }

    impl Transport for FixtureTransport {
        fn send(&self, hosts: &HostSet, request: &Request) -> Result<Reply, NetError> {
            let url = check_request(hosts, request)?;
            let want = url.request_string();
            let matching: Vec<usize> = self
                .responses
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    r.get("method").and_then(|m| m.as_str()) == Some(request.method.as_str())
                        && r.get("url").and_then(|u| u.as_str()) == Some(want.as_str())
                })
                .map(|(i, _)| i)
                .collect();
            let pick = {
                let mut used = self
                    .used
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let i = matching
                    .iter()
                    .copied()
                    .find(|i| !used[*i])
                    .or_else(|| matching.last().copied())
                    .ok_or(NetError::NoFixture)?;
                used[i] = true;
                i
            };
            let r = &self.responses[pick];
            match r.get("fail").and_then(|f| f.as_str()) {
                Some("transport") => return Err(NetError::Transport),
                Some("cut_short") => return Err(NetError::CutShort),
                Some(_) => return Err(NetError::NoFixture),
                None => {}
            }
            let status = r
                .get("status")
                .and_then(|s| s.as_u64())
                .and_then(|s| u16::try_from(s).ok())
                .filter(|s| (100..=599).contains(s))
                .ok_or(NetError::NoFixture)?;
            if (300..400).contains(&status) {
                return Err(NetError::Redirect(status));
            }
            let body = r
                .get("body")
                .and_then(|b| b.as_str())
                .unwrap_or("")
                .as_bytes();
            if body.len() as u64 > MAX_BODY {
                return Err(NetError::TooLarge);
            }
            let headers = r
                .get("headers")
                .and_then(|h| h.as_object())
                .map(|h| {
                    kept_headers(
                        request,
                        h.iter()
                            .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))),
                    )
                })
                .unwrap_or_default();
            Ok(Reply {
                status,
                headers,
                body: Secret::new(body.to_vec()),
            })
        }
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
            // A symlinked fixture directory is refused too (opened with O_NOFOLLOW).
            let dir_link = d.with_extension("link");
            let _ = fs::remove_file(&dir_link);
            std::os::unix::fs::symlink(&d, &dir_link).unwrap();
            assert!(
                read_fixture(&dir_link, "scenario.json").is_err(),
                "directory symlink followed"
            );
            fs::remove_file(&dir_link).unwrap();
            // A FIFO is not a regular file: refused at once, never waited on.
            let dfd = rustix::fs::open(&d, rustix::fs::OFlags::RDONLY, rustix::fs::Mode::empty())
                .unwrap();
            rustix::fs::mknodat(
                &dfd,
                "fifo.json",
                rustix::fs::FileType::Fifo,
                rustix::fs::Mode::from_raw_mode(0o600),
                0,
            )
            .unwrap();
            assert!(read_fixture(&d, "fifo.json").is_err(), "fifo read");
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

        #[test]
        fn fixture_transport_answers_and_refuses_like_the_real_one() {
            use super::FixtureTransport;
            use crate::transport::{HostSet, NetError, Request, Target, Transport};
            let d = scratch("ft");
            fs::write(
                d.join("transport.json"),
                br#"{"responses":[
                {"method":"GET","url":"https://api.vendor.test/u","status":200,"headers":{"X-A":"1"},"body":"{\"ok\":true}"},
                {"method":"GET","url":"https://api.vendor.test/r","status":302,"body":""},
                {"method":"GET","url":"https://api.vendor.test/t","fail":"transport"},
                {"method":"GET","url":"https://evil.test/u","status":200,"body":""}]}"#,
            )
            .unwrap();
            let t = FixtureTransport::load(&d).unwrap();
            let hosts = HostSet {
                owner: "test",
                hosts: &["api.vendor.test"],
            };
            let send = |u: &str| t.send(&hosts, &Request::get(Target::Declared(u.into())));
            let r = send("https://api.vendor.test/u").unwrap();
            assert_eq!(r.status, 200);
            assert_eq!(r.header("x-a"), None, "a header kept without asking");
            let mut asked = Request::get(Target::Declared("https://api.vendor.test/u".into()));
            asked.keep_headers = &["x-a"];
            assert_eq!(t.send(&hosts, &asked).unwrap().header("x-a"), Some("1"));
            // The deadline rule applies here too.
            asked.timeout = std::time::Duration::from_secs(11);
            assert_eq!(
                t.send(&hosts, &asked).map(|_| ()),
                Err(NetError::DeadlineTooLong)
            );
            assert!(r.json_object().is_ok());
            assert_eq!(
                send("https://api.vendor.test/r").map(|_| ()),
                Err(NetError::Redirect(302))
            );
            assert_eq!(
                send("https://api.vendor.test/t").map(|_| ()),
                Err(NetError::Transport)
            );
            assert_eq!(
                send("https://api.vendor.test/none").map(|_| ()),
                Err(NetError::NoFixture)
            );
            // The host rule comes first, even when a fixture would answer.
            assert_eq!(
                send("https://evil.test/u").map(|_| ()),
                Err(NetError::HostNotAllowed)
            );
            assert_eq!(
                send("http://api.vendor.test/u").map(|_| ()),
                Err(NetError::HttpsRequired)
            );
            fs::remove_dir_all(&d).unwrap();
        }

        /// 037: answers for one method and URL come in order; the last repeats.
        #[test]
        fn fixture_transport_answers_in_order() {
            use super::FixtureTransport;
            use crate::transport::{HostSet, Request, Target, Transport};
            let d = scratch("ft-order");
            fs::write(
                d.join("transport.json"),
                br#"{"responses":[
                {"method":"GET","url":"https://api.vendor.test/u","status":401,"body":""},
                {"method":"POST","url":"https://api.vendor.test/u","status":201,"body":""},
                {"method":"GET","url":"https://api.vendor.test/u","status":200,"body":""}]}"#,
            )
            .unwrap();
            let t = FixtureTransport::load(&d).unwrap();
            let hosts = HostSet {
                owner: "test",
                hosts: &["api.vendor.test"],
            };
            let get = || {
                t.send(
                    &hosts,
                    &Request::get(Target::Declared("https://api.vendor.test/u".into())),
                )
                .unwrap()
                .status
            };
            assert_eq!([get(), get(), get()], [401, 200, 200]);
            fs::remove_dir_all(&d).unwrap();
        }

        /// The fixture transport has the real body cap (1 MiB).
        #[test]
        fn fixture_transport_caps_the_body() {
            use super::FixtureTransport;
            use crate::transport::{HostSet, MAX_BODY, NetError, Request, Target, Transport};
            let d = scratch("ft-cap");
            let body = |n: u64| "a".repeat(usize::try_from(n).unwrap());
            let doc = format!(
                r#"{{"responses":[{{"method":"GET","url":"https://api.vendor.test/max","status":200,"body":"{}"}},{{"method":"GET","url":"https://api.vendor.test/over","status":200,"body":"{}"}}]}}"#,
                body(MAX_BODY),
                body(MAX_BODY + 1)
            );
            fs::write(d.join("transport.json"), doc).unwrap();
            let t = FixtureTransport::load(&d).unwrap();
            let hosts = HostSet {
                owner: "test",
                hosts: &["api.vendor.test"],
            };
            let send = |u: &str| t.send(&hosts, &Request::get(Target::Declared(u.into())));
            assert_eq!(
                send("https://api.vendor.test/max")
                    .unwrap()
                    .body
                    .expose()
                    .len() as u64,
                MAX_BODY
            );
            assert_eq!(
                send("https://api.vendor.test/over").map(|_| ()),
                Err(NetError::TooLarge)
            );
            fs::remove_dir_all(&d).unwrap();
        }
    }
}
