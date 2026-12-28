//! hw-net client tests: loopback listeners and fixtures only (no network).
//!
//! The TLS fixtures in `testdata/` are a throwaway test CA and a `localhost` / `127.0.0.1`
//! server certificate made for the 033 spike; the system store does not trust them.

use super::*;
use hw_core::transport::{Class, Target};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

/// `localhost` on the test server's port (a bare entry would mean port 443 only).
fn lh(port: u16) -> HostSet {
    let entry: &'static str = Box::leak(format!("localhost:{port}").into_boxed_str());
    HostSet {
        owner: "test",
        hosts: Box::leak(vec![entry].into_boxed_slice()),
    }
}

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

/// A loopback TLS server answering each connection with the next of `replies`. A reply of
/// `None` is "accept, read, never answer".
fn serve(replies: Vec<Option<Vec<u8>>>) -> (u16, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let s2 = Arc::clone(&seen);
    let id = native_tls::Identity::from_pkcs8(&fx("server.pem"), &fx("server.pk8.pem")).unwrap();
    let acceptor = native_tls::TlsAcceptor::new(id).unwrap();
    std::thread::spawn(move || {
        for reply in replies {
            let Ok((tcp, _)) = l.accept() else { return };
            let s3 = Arc::clone(&s2);
            let acc = acceptor.clone();
            std::thread::spawn(move || {
                let Ok(mut io) = acc.accept(tcp) else { return };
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
    let (p, seen) = serve(vec![resp("200 OK", "", br#"{"ok":true}"#)]);
    let t = HttpsTransport::with_roots(test_ca());
    let r = t
        .send(&lh(p), &get(format!("https://localhost:{p}/v1/x?a=1")))
        .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(r.body.expose().as_slice(), br#"{"ok":true}"#);
    assert!(r.json_object().is_ok());
    let head = seen.lock().unwrap()[0].clone();
    assert!(head.starts_with("GET /v1/x?a=1 HTTP/1.1\r\n"), "{head}");
}

#[test]
fn the_system_store_refuses_the_test_ca() {
    let (p, _) = serve(vec![resp("200 OK", "", b"{}")]);
    let r = HttpsTransport::new().send(&lh(p), &get(format!("https://localhost:{p}/")));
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
    let r =
        HttpsTransport::with_roots(test_ca()).send(&lh(p), &get(format!("https://localhost:{p}/")));
    assert!(r.is_err());
    let b = h.join().unwrap();
    assert_eq!(b[0], 0x16, "not a TLS handshake record");
    assert_eq!(b[1], 0x03);
}

#[test]
fn a_redirect_is_refused_and_never_followed() {
    let (p2, seen2) = serve(vec![resp("200 OK", "", b"{}")]);
    for code in [
        "301 Moved",
        "302 Found",
        "303 See Other",
        "307 Temporary Redirect",
        "308 Permanent Redirect",
    ] {
        let loc = format!("Location: https://localhost:{p2}/stolen\r\n");
        let (p, _) = serve(vec![resp(code, &loc, b"")]);
        let r = HttpsTransport::with_roots(test_ca())
            .send(&lh(p), &get(format!("https://localhost:{p}/")));
        let e = r.map(|_| ()).unwrap_err();
        assert!(matches!(e, NetError::Redirect(_)), "{code}: {e:?}");
        assert_eq!(e.message(), "redirect refused");
        assert_eq!(e.class(), Class::Status);
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(seen_count(&seen2), 0, "a redirect was followed");
}

#[test]
fn the_body_cap_is_1_mib() {
    let cap = usize::try_from(MAX_BODY).unwrap();
    let (p, _) = serve(vec![
        resp("200 OK", "", &vec![b'a'; cap]),
        resp("200 OK", "", &vec![b'a'; cap + 1]),
    ]);
    let t = HttpsTransport::with_roots(test_ca());
    let ok = t
        .send(&lh(p), &get(format!("https://localhost:{p}/")))
        .unwrap();
    assert_eq!(ok.body.expose().len(), cap);
    let big = t.send(&lh(p), &get(format!("https://localhost:{p}/")));
    assert_eq!(big.map(|_| ()), Err(NetError::TooLarge));
    // Review M3 / design §7: invalid_response, not cut short.
    assert_eq!(NetError::TooLarge.class(), Class::Invalid);
    assert_eq!(NetError::TooLarge.message(), "response too large");
}

#[test]
fn classification_of_answers() {
    let mut short =
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n0123456789".to_vec();
    short.truncate(short.len());
    let (p, _) = serve(vec![
        resp(
            "500 Internal Server Error",
            "",
            b"{\"error\":\"server text\"}",
        ),
        Some(short),
        Some(b"NOT HTTP AT ALL\r\n\r\n".to_vec()),
    ]);
    let t = HttpsTransport::with_roots(test_ca());
    let u = || get(format!("https://localhost:{p}/"));
    // A non-2xx answer is data; json_object() classifies it as Status (no transport failure).
    let r = t.send(&lh(p), &u()).unwrap();
    assert_eq!(r.status, 500);
    assert_eq!(r.json_object(), Err(NetError::Status(500)));
    assert_eq!(NetError::Status(500).class(), Class::Status);
    // Cut short: the body ended before its Content-Length.
    let e = t.send(&lh(p), &u()).map(|_| ()).unwrap_err();
    assert_eq!(e.class(), Class::CutShort, "{e:?}");
    // A broken answer is invalid, not a transport failure.
    let e = t.send(&lh(p), &u()).map(|_| ()).unwrap_err();
    assert_eq!(e.class(), Class::Invalid, "{e:?}");
    // No listener: the only transport failure.
    let (dead, l) = silent_listener();
    drop(l);
    let e = t
        .send(&lh(dead), &get(format!("https://localhost:{dead}/")))
        .map(|_| ())
        .unwrap_err();
    assert_eq!(e, NetError::Transport);
    assert_eq!(e.class(), Class::Transport);
}

#[test]
fn the_total_deadline_holds() {
    // Accepts and never answers: no answer within the deadline is a transport failure.
    let (p, _) = serve(vec![None]);
    let t = HttpsTransport::with_roots(test_ca());
    let mut req = get(format!("https://localhost:{p}/"));
    req.timeout = Duration::from_millis(500);
    let t0 = Instant::now();
    assert_eq!(t.send(&lh(p), &req).map(|_| ()), Err(NetError::Transport));
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    // The cap: a usage request cannot ask for more than DEFAULT_TIMEOUT; refused before
    // any socket.
    let (q, l) = silent_listener();
    let mut long = get(format!("https://localhost:{q}/"));
    long.timeout = Duration::from_secs(3600);
    assert_eq!(
        t.send(&lh(q), &long).map(|_| ()),
        Err(NetError::DeadlineTooLong)
    );
    std::thread::sleep(Duration::from_millis(50));
    assert!(nobody_came(&l), "a refused request connected");
}

/// A server that sends the head at once and then one body byte every `gap` (of 100).
fn dripping(gap: Duration) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let id = native_tls::Identity::from_pkcs8(&fx("server.pem"), &fx("server.pk8.pem")).unwrap();
    let acceptor = native_tls::TlsAcceptor::new(id).unwrap();
    std::thread::spawn(move || {
        let Ok((tcp, _)) = l.accept() else { return };
        let Ok(mut io) = acceptor.accept(tcp) else {
            return;
        };
        let _ = read_head(&mut io);
        let _ =
            io.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n");
        let _ = io.flush();
        for _ in 0..100 {
            if io.write_all(b"a").and_then(|()| io.flush()).is_err() {
                return;
            }
            std::thread::sleep(gap);
        }
    });
    port
}

/// Review L4: the total deadline holds while the body arrives (1.x TOTAL_DEADLINE): a
/// body dripping one byte per 200 ms (20 s in all) is cut off at the deadline, not before
/// and at most 1 s after it. The deadline also covers the TLS handshake, and a loaded
/// computer once needed more than 500 ms for that alone (`Transport`, no body yet): 5 s
/// leaves room for it.
#[test]
fn the_total_deadline_holds_during_the_body() {
    let deadline = Duration::from_secs(5);
    let p = dripping(Duration::from_millis(200));
    let mut req = get(format!("https://localhost:{p}/"));
    req.timeout = deadline;
    let t0 = Instant::now();
    let r = HttpsTransport::with_roots(test_ca()).send(&lh(p), &req);
    let took = t0.elapsed();
    assert_eq!(r.map(|_| ()), Err(NetError::CutShort));
    assert!(took >= deadline, "cut off before the deadline: {took:?}");
    assert!(took < deadline + Duration::from_secs(1), "{took:?}");
}

/// Manager decision: a token-refresh POST may wait past the 10 s usage deadline (up to its
/// declared 20 s): the agent's 10 s default does not cut it off. A usage GET to the same
/// slow server is cut off at 10 s. (Slow on purpose: about 11 s.)
#[test]
fn a_refresh_post_may_wait_past_the_usage_deadline() {
    let slow = |n: usize| {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let id =
            native_tls::Identity::from_pkcs8(&fx("server.pem"), &fx("server.pk8.pem")).unwrap();
        let acc = native_tls::TlsAcceptor::new(id).unwrap();
        std::thread::spawn(move || {
            for _ in 0..n {
                let Ok((tcp, _)) = l.accept() else { return };
                let acc = acc.clone();
                std::thread::spawn(move || {
                    let Ok(mut s) = acc.accept(tcp) else { return };
                    let _ = read_head(&mut s);
                    std::thread::sleep(Duration::from_millis(10_500));
                    let _ = s.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                    );
                    let _ = s.flush();
                });
            }
        });
        port
    };
    let p = slow(2);
    let t = HttpsTransport::with_roots(test_ca());
    let url = format!("https://localhost:{p}/token");
    let usage = std::thread::spawn({
        let t = HttpsTransport::with_roots(test_ca());
        let url = url.clone();
        move || {
            let t0 = Instant::now();
            let r = t.send(&lh(p), &get(url)).map(|_| ());
            (r, t0.elapsed())
        }
    });
    let refresh = Request::refresh_post(
        Target::Declared(url),
        Secret::new(b"grant_type=refresh_token".to_vec()),
        Duration::from_secs(15),
    );
    let r = t.send(&lh(p), &refresh).unwrap();
    assert_eq!(r.status, 200);
    let (u, took) = usage.join().unwrap();
    assert_eq!(u, Err(NetError::Transport));
    assert!(took < Duration::from_secs(12), "{took:?}");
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
            t.send(&lh(p), &get(url.clone())).map(|_| ()),
            Err(err),
            "{url}"
        );
    }
    std::thread::sleep(Duration::from_millis(50));
    assert!(nobody_came(&l), "a refused request connected");
}

#[test]
fn no_cookie_store() {
    let (p, seen) = serve(vec![
        resp("200 OK", "Set-Cookie: session=fixture-cookie\r\n", b"{}"),
        resp("200 OK", "", b"{}"),
    ]);
    let t = HttpsTransport::with_roots(test_ca());
    t.send(&lh(p), &get(format!("https://localhost:{p}/a")))
        .unwrap();
    t.send(&lh(p), &get(format!("https://localhost:{p}/b")))
        .unwrap();
    let s = seen.lock().unwrap();
    assert_eq!(s.len(), 2);
    assert!(!s[1].to_ascii_lowercase().contains("cookie"), "{}", s[1]);
}

/// Audit L2: the reply keeps only the headers the request asks for, never Set-Cookie.
#[test]
fn reply_headers_are_only_the_asked_ones() {
    let extra =
        "Set-Cookie: session=fixture-cookie\r\nX-Session: fixture-session\r\nRetry-After: 3\r\n";
    let (p, _) = serve(vec![
        resp("200 OK", extra, b"{}"),
        resp("200 OK", extra, b"{}"),
    ]);
    let t = HttpsTransport::with_roots(test_ca());
    let r = t
        .send(&lh(p), &get(format!("https://localhost:{p}/")))
        .unwrap();
    assert!(r.headers.is_empty(), "{r:?}");
    let mut asked = get(format!("https://localhost:{p}/"));
    asked.keep_headers = &["retry-after", "set-cookie"];
    let r = t.send(&lh(p), &asked).unwrap();
    assert_eq!(r.headers, [("retry-after".to_owned(), "3".to_owned())]);
    assert!(!format!("{r:?}").contains("fixture"));
}

/// The agent's settings, pinned.
#[test]
fn agent_settings() {
    let c = https_config();
    assert!(c.proxy().is_none(), "proxy from env");
    assert_eq!(c.max_redirects(), 0);
    assert!(!c.http_status_as_error());
    assert_eq!(c.tls_config().provider(), TlsProvider::NativeTls);
    assert_eq!(c.timeouts().global, Some(DEFAULT_TIMEOUT));
    assert!(c.https_only());
    assert!(HttpsTransport::new().config().https_only());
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
                &lh(port),
                &short(get(format!("https://localhost:{port}/x"))),
            );
            let _ = HttpsTransport::new().send(
                &lh(port),
                &short(get(format!("https://localhost:{port}/x"))),
            );
            // Review L4: a leg that really reaches a server of ours: it must go direct.
            let (own, seen) = serve(vec![resp("200 OK", "", b"{}")]);
            let r = t.send(&lh(own), &short(get(format!("https://localhost:{own}/x"))));
            assert_eq!(r.unwrap().status, 200);
            assert_eq!(seen_count(&seen), 1, "the request did not go direct");
            println!("CHILD-DONE");
        }
        "keylog" => {
            assert!(std::env::var_os("SSLKEYLOGFILE").is_some(), "precondition");
            let (p, _) = serve(vec![resp("200 OK", "", b"{}")]);
            let r = HttpsTransport::with_roots(test_ca())
                .send(&lh(p), &get(format!("https://localhost:{p}/")));
            assert_eq!(r.unwrap().status, 200, "the handshake must really happen");
            println!("CHILD-DONE");
        }
        other => panic!("unknown role {other}"),
    }
}

/// Proxy env is ignored (`proxy(None)`; ureq's default reads it).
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
