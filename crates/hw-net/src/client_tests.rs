//! hw-net client tests: loopback listeners and fixtures only (no network).
//!
//! The TLS fixtures in `testdata/` are a throwaway test CA and a `localhost` / `127.0.0.1`
//! server certificate made for the 033 spike; the system store does not trust them.

use super::*;
use hw_core::transport::Class;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn fx(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn test_ca() -> Vec<ureq::tls::Certificate<'static>> {
    vec![
        ureq::tls::Certificate::from_pem(&fx("ca.pem"))
            .unwrap()
            .to_owned(),
    ]
}

const LOCALHOST: HostSet = HostSet {
    owner: "test",
    hosts: &["localhost"],
};

/// What a fixture server saw: one request head per connection.
type Seen = Arc<Mutex<Vec<String>>>;

fn read_head(s: &mut impl Read) -> Option<String> {
    let mut got = Vec::new();
    let mut buf = [0u8; 1024];
    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => {
                return (!got.is_empty()).then(|| String::from_utf8_lossy(&got).into_owned());
            }
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
    Some(String::from_utf8_lossy(&got).into_owned())
}

/// A loopback server answering each connection with the next of `replies` (TLS when
/// `tls`). A reply of `None` is "accept, read, never answer".
fn serve(tls: bool, replies: Vec<Option<Vec<u8>>>) -> (u16, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let s2 = Arc::clone(&seen);
    let acceptor = tls.then(|| {
        let id =
            native_tls::Identity::from_pkcs8(&fx("server.pem"), &fx("server.pk8.pem")).unwrap();
        native_tls::TlsAcceptor::new(id).unwrap()
    });
    std::thread::spawn(move || {
        for reply in replies {
            let Ok((tcp, _)) = l.accept() else { return };
            let s3 = Arc::clone(&s2);
            let acc = acceptor.clone();
            std::thread::spawn(move || {
                let mut io: Box<dyn ReadWrite> = match acc {
                    Some(a) => match a.accept(tcp) {
                        Ok(t) => Box::new(t),
                        Err(_) => return,
                    },
                    None => Box::new(tcp),
                };
                if let Some(h) = read_head(&mut io) {
                    s3.lock().unwrap().push(h);
                }
                match reply {
                    Some(r) => {
                        let _ = io.write_all(&r);
                        let _ = io.flush();
                    }
                    None => std::thread::sleep(Duration::from_secs(5)),
                }
            });
        }
    });
    (port, seen)
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

fn resp(status: &str, extra: &str, body: &[u8]) -> Option<Vec<u8>> {
    let mut v = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
        body.len()
    )
    .into_bytes();
    v.extend_from_slice(body);
    Some(v)
}

fn get(url: String) -> Request {
    Request::get(Target::Declared(url))
}

fn seen_count(s: &Seen) -> usize {
    s.lock().unwrap().len()
}

/// A listener that records whether anyone connected at all.
fn silent_listener() -> (u16, TcpListener) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    (l.local_addr().unwrap().port(), l)
}

fn nobody_came(l: &TcpListener) -> bool {
    matches!(l.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
}

// --- the https agent ------------------------------------------------------------------

#[test]
fn https_get_with_the_test_ca() {
    let (p, seen) = serve(true, vec![resp("200 OK", "", br#"{"ok":true}"#)]);
    let t = HttpsTransport::with_roots(test_ca());
    let r = t
        .send(&LOCALHOST, &get(format!("https://localhost:{p}/v1/x?a=1")))
        .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(r.body.expose().as_slice(), br#"{"ok":true}"#);
    assert!(r.json_object().is_ok());
    let head = seen.lock().unwrap()[0].clone();
    assert!(head.starts_with("GET /v1/x?a=1 HTTP/1.1\r\n"), "{head}");
}

#[test]
fn the_system_store_refuses_the_test_ca() {
    let (p, _) = serve(true, vec![resp("200 OK", "", b"{}")]);
    let r = HttpsTransport::new().send(&LOCALHOST, &get(format!("https://localhost:{p}/")));
    assert_eq!(r.map(|_| ()), Err(NetError::Transport));
}

/// TLS really is used (native-tls): the first byte on the wire is a TLS handshake record.
#[test]
fn tls_is_spoken() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut b = [0u8; 3];
        s.read_exact(&mut b).unwrap();
        b
    });
    let r = HttpsTransport::with_roots(test_ca())
        .send(&LOCALHOST, &get(format!("https://localhost:{p}/")));
    assert!(r.is_err());
    let b = h.join().unwrap();
    assert_eq!(b[0], 0x16, "not a TLS handshake record");
    assert_eq!(b[1], 0x03);
}

#[test]
fn a_redirect_is_refused_and_never_followed() {
    let (p2, seen2) = serve(true, vec![resp("200 OK", "", b"{}")]);
    for code in [
        "301 Moved",
        "302 Found",
        "303 See Other",
        "307 Temporary Redirect",
        "308 Permanent Redirect",
    ] {
        let loc = format!("Location: https://localhost:{p2}/stolen\r\n");
        let (p, _) = serve(true, vec![resp(code, &loc, b"")]);
        let r = HttpsTransport::with_roots(test_ca())
            .send(&LOCALHOST, &get(format!("https://localhost:{p}/")));
        let e = r.map(|_| ()).unwrap_err();
        assert!(matches!(e, NetError::Redirect(_)), "{code}: {e:?}");
        assert_eq!(e.message(), "redirect refused");
        assert!(!e.retry_advised());
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(seen_count(&seen2), 0, "a redirect was followed");
}

#[test]
fn the_body_cap_is_1_mib() {
    let cap = usize::try_from(MAX_BODY).unwrap();
    let (p, _) = serve(
        true,
        vec![
            resp("200 OK", "", &vec![b'a'; cap]),
            resp("200 OK", "", &vec![b'a'; cap + 1]),
        ],
    );
    let t = HttpsTransport::with_roots(test_ca());
    let ok = t
        .send(&LOCALHOST, &get(format!("https://localhost:{p}/")))
        .unwrap();
    assert_eq!(ok.body.expose().len(), cap);
    let big = t.send(&LOCALHOST, &get(format!("https://localhost:{p}/")));
    assert_eq!(big.map(|_| ()), Err(NetError::TooLarge));
    assert_eq!(NetError::TooLarge.class(), Class::CutShort);
    assert_eq!(NetError::TooLarge.message(), "response too large");
}

#[test]
fn classification_of_answers() {
    let mut short =
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n0123456789".to_vec();
    short.truncate(short.len());
    let (p, _) = serve(
        true,
        vec![
            resp(
                "500 Internal Server Error",
                "",
                b"{\"error\":\"server text\"}",
            ),
            Some(short),
            Some(b"NOT HTTP AT ALL\r\n\r\n".to_vec()),
        ],
    );
    let t = HttpsTransport::with_roots(test_ca());
    let u = || get(format!("https://localhost:{p}/"));
    // A non-2xx answer is data; json_object() classifies it as Status (not retry-advised).
    let r = t.send(&LOCALHOST, &u()).unwrap();
    assert_eq!(r.status, 500);
    assert_eq!(r.json_object(), Err(NetError::Status(500)));
    assert!(!NetError::Status(500).retry_advised());
    // Cut short: the body ended before its Content-Length.
    let e = t.send(&LOCALHOST, &u()).map(|_| ()).unwrap_err();
    assert_eq!(e.class(), Class::CutShort, "{e:?}");
    // A broken answer is invalid, not a transport failure.
    let e = t.send(&LOCALHOST, &u()).map(|_| ()).unwrap_err();
    assert_eq!(e.class(), Class::Invalid, "{e:?}");
    // No listener: transport, the only retry-advised class.
    let (dead, l) = silent_listener();
    drop(l);
    let e = t
        .send(&LOCALHOST, &get(format!("https://localhost:{dead}/")))
        .map(|_| ())
        .unwrap_err();
    assert_eq!(e, NetError::Transport);
    assert!(e.retry_advised());
}

#[test]
fn the_total_deadline_holds() {
    // Accepts and never answers: no answer within the deadline is a transport failure.
    let (p, _) = serve(true, vec![None]);
    let t = HttpsTransport::with_roots(test_ca());
    let mut req = get(format!("https://localhost:{p}/"));
    req.timeout = Duration::from_millis(500);
    let t0 = Instant::now();
    assert_eq!(
        t.send(&LOCALHOST, &req).map(|_| ()),
        Err(NetError::Transport)
    );
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    // The cap: a caller cannot ask for more than DEFAULT_TIMEOUT.
    assert_eq!(deadline(Duration::from_secs(3600)), DEFAULT_TIMEOUT);
    assert_eq!(deadline(Duration::from_secs(1)), Duration::from_secs(1));
}

/// A declared http URL and a host outside the caller's set are refused before any socket.
#[test]
fn refusals_happen_before_any_connect() {
    let (p, l) = silent_listener();
    let t = HttpsTransport::with_roots(test_ca());
    for (url, err) in [
        (format!("http://localhost:{p}/"), NetError::HttpsRequired),
        (format!("https://127.0.0.1:{p}/"), NetError::HostNotAllowed),
        (format!("https://LOCALHOST:{p}/"), NetError::BadUrl),
        (format!("https://x@localhost:{p}/"), NetError::BadUrl),
    ] {
        assert_eq!(
            t.send(&LOCALHOST, &get(url.clone())).map(|_| ()),
            Err(err),
            "{url}"
        );
    }
    // An override to a non-loopback http host is refused by trusted_endpoint.
    let o = Request::get(Target::Override("http://192.168.1.2/".into()));
    assert_eq!(
        t.send(&LOCALHOST, &o).map(|_| ()),
        Err(NetError::UntrustedEndpoint)
    );
    std::thread::sleep(Duration::from_millis(50));
    assert!(nobody_came(&l), "a refused request connected");
}

#[test]
fn no_cookie_store() {
    let (p, seen) = serve(
        true,
        vec![
            resp("200 OK", "Set-Cookie: session=fixture-cookie\r\n", b"{}"),
            resp("200 OK", "", b"{}"),
        ],
    );
    let t = HttpsTransport::with_roots(test_ca());
    t.send(&LOCALHOST, &get(format!("https://localhost:{p}/a")))
        .unwrap();
    t.send(&LOCALHOST, &get(format!("https://localhost:{p}/b")))
        .unwrap();
    let s = seen.lock().unwrap();
    assert_eq!(s.len(), 2);
    assert!(!s[1].to_ascii_lowercase().contains("cookie"), "{}", s[1]);
}

/// The agent settings of design §6, pinned (test 13: both agents share cap and timeout).
#[test]
fn agent_settings() {
    let h = https_config();
    let p = http_config();
    for c in [&h, &p] {
        assert!(c.proxy().is_none(), "proxy from env");
        assert_eq!(c.max_redirects(), 0);
        assert!(!c.http_status_as_error());
        assert_eq!(c.tls_config().provider(), TlsProvider::NativeTls);
        assert_eq!(c.timeouts().global, Some(DEFAULT_TIMEOUT));
    }
    assert!(h.https_only());
    assert!(!p.https_only());
    assert_eq!(h.timeouts().global, p.timeouts().global);
    assert_eq!(
        HttpsTransport::new().config().timeouts().global,
        Some(DEFAULT_TIMEOUT)
    );
    assert_eq!(MAX_BODY, 1024 * 1024);
}

// --- child-process proofs (the environment is set before the child starts) -------------

const CHILD: &str = "HW_NET_TEST_CHILD";

fn run_child(role: &str, env: &[(&str, &str)]) -> std::process::Output {
    let mut c = std::process::Command::new(std::env::current_exe().unwrap());
    c.args([
        "--exact",
        "client::tests::child_role",
        "--test-threads=1",
        "--nocapture",
    ])
    .env(CHILD, role)
    .env_remove("NO_PROXY")
    .env_remove("no_proxy");
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().unwrap()
}

/// The child side: only with `HW_NET_TEST_CHILD` set.
#[test]
fn child_role() {
    let Some(role) = std::env::var_os(CHILD) else {
        return;
    };
    match role.to_str().unwrap() {
        "proxy" => {
            let port: u16 = std::env::var("HW_NET_TEST_PORT").unwrap().parse().unwrap();
            let short = |mut r: Request| {
                r.timeout = Duration::from_secs(1);
                r
            };
            let t = HttpsTransport::with_roots(test_ca());
            let _ = t.send(
                &LOCALHOST,
                &short(get(format!("https://localhost:{port}/x"))),
            );
            let _ = HttpsTransport::new().send(
                &LOCALHOST,
                &short(get(format!("https://localhost:{port}/x"))),
            );
            let allow = HttpAllow::parse(&format!("localhost:{port}")).unwrap();
            let spec = HttpSpec {
                timeout: Duration::from_secs(1),
            };
            let _ = get_http(&format!("http://localhost:{port}/x"), &allow, &spec);
            let _ = loopback_http(&short(Request::get(Target::Override(format!(
                "http://127.0.0.1:{port}/x"
            )))));
            println!("CHILD-DONE");
        }
        "keylog" => {
            assert!(std::env::var_os("SSLKEYLOGFILE").is_some(), "precondition");
            let (p, _) = serve(true, vec![resp("200 OK", "", b"{}")]);
            let r = HttpsTransport::with_roots(test_ca())
                .send(&LOCALHOST, &get(format!("https://localhost:{p}/")));
            assert_eq!(r.unwrap().status, 200, "the handshake must really happen");
            println!("CHILD-DONE");
        }
        other => panic!("unknown role {other}"),
    }
}

/// Proxy env is ignored by both agents (`proxy(None)`; ureq's default reads it).
#[test]
fn proxy_env_is_ignored() {
    let (pp, proxy) = silent_listener();
    // A closed port: a direct connection fails at once; only a proxy would get a socket.
    let (target, closed) = silent_listener();
    drop(closed);
    let px = format!("http://127.0.0.1:{pp}");
    let out = run_child(
        "proxy",
        &[
            ("HW_NET_TEST_PORT", &target.to_string()),
            ("HTTPS_PROXY", &px),
            ("https_proxy", &px),
            ("HTTP_PROXY", &px),
            ("http_proxy", &px),
            ("ALL_PROXY", &px),
            ("all_proxy", &px),
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("CHILD-DONE"));
    assert!(nobody_came(&proxy), "a request went to the env proxy");
}

/// `SSLKEYLOGFILE` is ignored: a real handshake with it set writes no key log. Nothing in
/// our code reads it; this pins that native-tls and the system OpenSSL do not either (an
/// OpenSSL built with `enable-sslkeylog` would fail here).
#[test]
fn sslkeylogfile_is_ignored() {
    let d = std::env::temp_dir().join(format!("hw-net-keylog-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let log = d.join("keys.log");
    let out = run_child("keylog", &[("SSLKEYLOGFILE", log.to_str().unwrap())]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("CHILD-DONE"));
    let written = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
    assert_eq!(written, 0, "TLS secrets were logged");
    std::fs::remove_dir_all(&d).unwrap();
}

// --- plain http ---------------------------------------------------------------------------

/// Fixture lookups: a fixed answer, and a count of calls.
struct FakeLookup {
    answer: Vec<SocketAddr>,
    calls: Mutex<u32>,
}

impl FakeLookup {
    fn new(answer: &[&str]) -> Self {
        Self {
            answer: answer.iter().map(|a| a.parse().unwrap()).collect(),
            calls: Mutex::new(0),
        }
    }
    fn calls(&self) -> u32 {
        *self.calls.lock().unwrap()
    }
}

impl NameLookup for FakeLookup {
    fn lookup(&self, _: &str, _: u16, _: Duration) -> Option<Vec<SocketAddr>> {
        *self.calls.lock().unwrap() += 1;
        Some(self.answer.clone())
    }
}

fn allow(s: &str) -> HttpAllow {
    HttpAllow::parse(s).unwrap()
}

fn header_names(head: &str) -> Vec<String> {
    let mut v: Vec<String> = head
        .lines()
        .skip(1)
        .filter(|l| !l.is_empty())
        .map(|l| l.split(':').next().unwrap().to_ascii_lowercase())
        .collect();
    v.sort();
    v
}

/// Test 14 + 21: exactly `GET <path>` with the fixed User-Agent and Accept, the request
/// built from the parsed parts, connected to the pinned (checked) address.
#[test]
fn get_http_sends_a_bare_get_to_the_pinned_address() {
    let (p, seen) = serve(false, vec![resp("200 OK", "", b"{}")]);
    let lookup = FakeLookup::new(&[&format!("127.0.0.1:{p}")]);
    let url = format!("http://nas.test:{p}/a/b%2Fc");
    let r = get_http_with(
        &url,
        &allow(&format!("nas.test:{p}")),
        &HttpSpec::default(),
        &lookup,
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(lookup.calls(), 1, "resolved more than once");
    let head = seen.lock().unwrap()[0].clone();
    assert!(head.starts_with("GET /a/b%2Fc HTTP/1.1\r\n"), "{head}");
    assert!(
        head.to_ascii_lowercase()
            .contains(&format!("host: nas.test:{p}\r\n")),
        "{head}"
    );
    assert!(
        head.contains("user-agent: hearthwire\r\n") || head.contains("User-Agent: hearthwire\r\n"),
        "{head}"
    );
    assert_eq!(
        header_names(&head),
        ["accept", "host", "user-agent"],
        "{head}"
    );
}

/// Test 10: no match, no connection.
#[test]
fn an_unlisted_http_url_never_connects() {
    let (p, l) = silent_listener();
    let lookup = FakeLookup::new(&[&format!("127.0.0.1:{p}")]);
    for (url, list) in [
        (format!("http://127.0.0.1:{p}/"), "127.0.0.1"),
        (format!("http://127.0.0.1:{p}/"), "nas.test"),
        (format!("http://nas.test:{p}/"), "nas.test"),
        (
            format!("http://nas.test:{p}/?q=1"),
            &*format!("nas.test:{p}"),
        ),
        (format!("https://nas.test:{p}/"), &*format!("nas.test:{p}")),
    ] {
        let r = get_http_with(&url, &allow(list), &HttpSpec::default(), &lookup);
        assert!(r.is_err(), "{url} / {list}");
    }
    assert_eq!(
        get_http_with(
            &format!("http://127.0.0.1:{p}/"),
            &HttpAllow::empty(),
            &HttpSpec::default(),
            &lookup
        )
        .map(|_| ()),
        Err(NetError::PlainHttpNotAllowed)
    );
    assert_eq!(lookup.calls(), 0, "looked up before the match");
    std::thread::sleep(Duration::from_millis(50));
    assert!(nobody_came(&l));
}

/// Test 11: a redirect from a listed host to another is refused; the second sees nothing.
#[test]
fn a_redirect_from_a_listed_host_is_refused() {
    let (p2, l2) = silent_listener();
    let (p, _) = serve(
        false,
        vec![resp(
            "302 Found",
            &format!("Location: http://127.0.0.1:{p2}/\r\n"),
            b"",
        )],
    );
    let r = get_http_with(
        &format!("http://127.0.0.1:{p}/"),
        &allow(&format!("127.0.0.1:{p},127.0.0.1:{p2}")),
        &HttpSpec::default(),
        &FakeLookup::new(&[]),
    );
    assert_eq!(r.map(|_| ()), Err(NetError::Redirect(302)));
    std::thread::sleep(Duration::from_millis(50));
    assert!(nobody_came(&l2));
}

/// Test 19: every answer of the one lookup is checked; one refused address refuses all.
#[test]
fn resolved_addresses_are_checked() {
    for answer in [
        &["169.254.169.254:80"][..],
        &["[64:ff9b::a9fe:a9fe]:80"][..],
        &["100.100.100.200:80"][..],
        &["8.8.8.8:80"][..],
        &["[2606:4700::1111]:80"][..],
        &["10.0.0.1:80", "169.254.169.254:80"][..],
        &["10.0.0.1:81"][..],
    ] {
        let lookup = FakeLookup::new(answer);
        let r = get_http_with(
            "http://nas.test/",
            &allow("nas.test"),
            &HttpSpec::default(),
            &lookup,
        );
        assert_eq!(
            r.map(|_| ()),
            Err(NetError::PlainHttpNotAllowed),
            "{answer:?}"
        );
        assert_eq!(lookup.calls(), 1);
    }
    let none = FakeLookup::new(&[]);
    let r = get_http_with(
        "http://nas.test/",
        &allow("nas.test"),
        &HttpSpec::default(),
        &none,
    );
    assert_eq!(r.map(|_| ()), Err(NetError::Transport));
}

/// Test 22: `localhost` is never looked up; it is 127.0.0.1.
#[test]
fn localhost_is_never_resolved() {
    let (p, seen) = serve(false, vec![resp("200 OK", "", b"{}")]);
    let lookup = FakeLookup::new(&["10.9.9.9:80"]);
    let r = get_http_with(
        &format!("http://localhost:{p}/"),
        &allow(&format!("localhost:{p}")),
        &HttpSpec::default(),
        &lookup,
    );
    assert_eq!(r.unwrap().status, 200);
    assert_eq!(lookup.calls(), 0);
    assert_eq!(seen_count(&seen), 1);
}

/// Test 13: the http agent's body cap and deadline equal the https agent's.
#[test]
fn plain_http_body_cap_and_deadline() {
    let cap = usize::try_from(MAX_BODY).unwrap();
    let (p, _) = serve(false, vec![resp("200 OK", "", &vec![b'a'; cap + 1]), None]);
    let list = allow(&format!("127.0.0.1:{p}"));
    let u = format!("http://127.0.0.1:{p}/");
    assert_eq!(
        get_http_with(&u, &list, &HttpSpec::default(), &FakeLookup::new(&[])).map(|_| ()),
        Err(NetError::TooLarge)
    );
    let t0 = Instant::now();
    let r = get_http_with(
        &u,
        &list,
        &HttpSpec {
            timeout: Duration::from_millis(400),
        },
        &FakeLookup::new(&[]),
    );
    assert_eq!(r.map(|_| ()), Err(NetError::Transport));
    assert!(t0.elapsed() < Duration::from_secs(3));
}

/// Test 21: the URL differential cases, each refused by our parser before anything else.
#[test]
fn url_differential_cases_are_refused() {
    let lookup = FakeLookup::new(&["127.0.0.1:80"]);
    let list = allow("nas.lan");
    for bad in [
        "http://nas.lan:80@evil/",
        "http://evil#@nas.lan/",
        "http://nas.lan\\@evil/",
        "http://nas.lan/\tx",
        "http://nas.lan/\nx",
        "http://@nas.lan/",
        "http://%6eas.lan/",
        "http://[fe80::1%25eth0]/",
        "http://NAS.lan/",
        "http://nas.lan./",
        "http://foo.0x7f/",
        "http://nas.lan/?q=1",
    ] {
        assert!(
            get_http_with(bad, &list, &HttpSpec::default(), &lookup).is_err(),
            "{bad:?}"
        );
    }
    assert_eq!(lookup.calls(), 0);
}

// --- loopback http --------------------------------------------------------------------

fn fake_proc(port: u16, uid: u32) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hw-net-proc-{}-{port}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let lo = if cfg!(target_endian = "little") {
        "0100007F"
    } else {
        "7F000001"
    };
    std::fs::write(
        d.join("tcp"),
        format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: {lo}:{port:04X} 00000000:0000 0A 00000000:00000000 00:00000000 00000000  {uid}        0 1 1 0000000000000000 100 0 0 10 0\n"
        ),
    )
    .unwrap();
    d
}

fn with_auth(url: String) -> Request {
    let mut r = Request::get(Target::Override(url));
    r.headers.push((
        "authorization",
        Secret::new("Bearer fixture-token".to_owned()),
    ));
    r
}

/// Test 23 (unit part): our own listener gets the credential; a listener the table says
/// is another uid's gets nothing.
#[test]
fn loopback_http_checks_the_port_owner() {
    let me = hw_core::storage::Owner::current().0;
    let (p, seen) = serve(false, vec![resp("200 OK", "", b"{}")]);
    // The real /proc/net/tcp: the test's own listener is ours.
    let r = loopback_http(&with_auth(format!("http://127.0.0.1:{p}/api"))).unwrap();
    assert_eq!(r.status, 200);
    assert!(
        seen.lock().unwrap()[0]
            .to_ascii_lowercase()
            .contains("authorization: bearer fixture-token")
    );
    // The same port as another uid's (fixture table): refused before any connect.
    let (q, l) = silent_listener();
    let other = fake_proc(q, me.wrapping_add(1));
    for url in [
        format!("http://127.0.0.1:{q}/"),
        format!("http://localhost:{q}/"),
    ] {
        assert_eq!(
            loopback_http_at(&with_auth(url), &other, me).map(|_| ()),
            Err(NetError::PlainHttpCredential)
        );
    }
    // No listener at all.
    let none = fake_proc(1, me);
    assert_eq!(
        loopback_http_at(&with_auth(format!("http://127.0.0.1:{q}/")), &none, me).map(|_| ()),
        Err(NetError::PlainHttpCredential)
    );
    std::thread::sleep(Duration::from_millis(50));
    assert!(nobody_came(&l));
    assert_eq!(
        NetError::PlainHttpCredential.message(),
        "sign-in data is never sent over plain http to another computer"
    );
    // Not loopback, or https: not this path.
    assert_eq!(
        loopback_http(&with_auth("http://192.168.1.2/".into())).map(|_| ()),
        Err(NetError::UntrustedEndpoint)
    );
    assert_eq!(
        loopback_http_at(&with_auth("https://127.0.0.1/".into()), &none, me).map(|_| ()),
        Err(NetError::UntrustedEndpoint)
    );
    // Through the Transport: an http loopback override takes the same check.
    let (p3, seen3) = serve(false, vec![resp("200 OK", "", b"{}")]);
    let r = HttpsTransport::new()
        .send(&LOCALHOST, &with_auth(format!("http://127.0.0.1:{p3}/")))
        .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(seen_count(&seen3), 1);
}

/// Test 23, second-uid part: needs a listener of another uid (a lab VM). Set
/// `HW_NET_FOREIGN_PORT` to a loopback port where another user listens.
#[test]
#[ignore = "lab VM only: needs a loopback listener owned by a second uid (HW_NET_FOREIGN_PORT)"]
fn loopback_http_refuses_another_uids_listener() {
    let port = std::env::var("HW_NET_FOREIGN_PORT").expect("HW_NET_FOREIGN_PORT");
    let r = loopback_http(&with_auth(format!("http://127.0.0.1:{port}/")));
    assert_eq!(r.map(|_| ()), Err(NetError::PlainHttpCredential));
}
