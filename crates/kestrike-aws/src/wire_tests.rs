use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use ureq::Agent;
use ureq::tls::{Certificate, RootCerts};
use ureq::unversioned::transport::{ConnectionDetails, Connector, NextTimeout, Transport, time};

use super::{Https, IDLE_AGE, Lost, LostAt, Reply, Request, Step, Wire, lost};
use crate::config::MAX_DEADLINE;
use crate::dial::{Dial, KEPT, LOOKUPS, Lookup, RENEW};
use crate::loopback::{
    Answer, CAP, Hand, Resend, accept_one, refused, reply, reset, serve, silent,
};
use kept_threads::detaches::detaches;
use kept_threads::wait::eventually;

fn send_with(
    wire: &impl Wire,
    host: &str,
    headers: &[(String, String)],
    within: Duration,
) -> (Result<Reply, Lost>, Duration) {
    let request = Request {
        host,
        headers,
        body: b"{}",
        body_cap: CAP,
    };
    let start = Instant::now();
    let outcome = wire.send(&request, start + within);
    (outcome, start.elapsed())
}

fn send_to(wire: &impl Wire, host: &str, within: Duration) -> (Result<Reply, Lost>, Duration) {
    let headers = vec![
        ("host".to_owned(), host.to_owned()),
        (
            "content-type".to_owned(),
            "application/x-amz-json-1.0".to_owned(),
        ),
    ];
    send_with(wire, host, &headers, within)
}

#[test]
fn a_wire_that_sends_again_after_a_reset_fails_the_one_attempt_check() {
    let once = reset();
    let (outcome, _) = send_to(&Https::plain(), &once.host, Duration::from_secs(1));
    assert!(outcome.is_err(), "{outcome:?}");
    assert_eq!(once.one_attempt(), Ok(()));
    let twice = reset();
    let (outcome, _) = send_to(&Resend(Https::plain()), &twice.host, Duration::from_secs(1));
    assert!(outcome.is_err(), "{outcome:?}");
    assert_eq!(
        twice.one_attempt(),
        Err("reset after the request: 2 requests, expected 1".to_owned())
    );
}

fn reused_then_reset(wire: &impl Wire) -> (Result<Reply, Lost>, usize, usize) {
    let count = AtomicUsize::new(0);
    let server = serve(move |_| {
        let keep = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_vec();
        match count.fetch_add(1, Ordering::SeqCst) {
            0 => Answer::Keep(keep),
            1 => Answer::Reset(Vec::new()),
            _ => Answer::Reply(keep),
        }
    });
    let (first, _) = send_to(wire, &server.host(), Duration::from_secs(1));
    assert_eq!(first.unwrap().status, 200);
    let (second, _) = send_to(wire, &server.host(), Duration::from_secs(1));
    thread::sleep(Duration::from_millis(200));
    (
        second,
        server.served.connections(),
        server.served.requests(),
    )
}

#[test]
fn a_send_lost_on_a_reused_connection_is_not_sent_again() {
    let (second, connections, requests) = reused_then_reset(&Https::plain());
    assert_eq!(second.unwrap_err().at, LostAt::Exchange);
    assert_eq!((connections, requests), (1, 2));
    let (second, connections, requests) = reused_then_reset(&Resend(Https::plain()));
    assert_eq!(second.unwrap().status, 200);
    assert_eq!((connections, requests), (2, 3));
}

/// The 500 ms deadline leaves room for a loopback connection that
/// delivers its request 200 ms late, so the server reads the request
/// before the send ends.
#[test]
fn a_silent_server_ends_the_send_at_its_deadline_with_one_request_read() {
    let server = serve(|_| silent(Duration::from_secs(2)));
    let deadline = Duration::from_millis(500);
    let (outcome, elapsed) = send_to(&Https::plain(), &server.host(), deadline);
    assert_eq!(
        outcome,
        Err(Lost {
            at: LostAt::Exchange,
            step: None,
            kind: std::io::ErrorKind::TimedOut
        })
    );
    assert!(elapsed >= deadline, "{elapsed:?}");
    assert!(elapsed < Duration::from_millis(1000), "{elapsed:?}");
    assert_eq!(server.served.await_requests(1), 1);
    assert_eq!(server.served.connections(), 1);
}

#[test]
fn a_throttling_reply_returns_as_soon_as_it_is_parsed() {
    let body = br#"{"__type":"com.amazonaws.dynamodb.v20120810#ThrottlingException"}"#;
    let server = serve(move |_| {
        let mut bytes = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        bytes.extend_from_slice(body);
        Answer::Keep(bytes)
    });
    let (outcome, elapsed) = send_to(&Https::plain(), &server.host(), Duration::from_secs(5));
    assert_eq!(
        outcome,
        Ok(Reply {
            status: 400,
            body: body.to_vec()
        })
    );
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    thread::sleep(Duration::from_millis(300));
    assert_eq!(server.served.requests(), 1);
}

#[test]
fn a_body_of_exactly_the_cap_is_read_whole() {
    let server = serve(|_| Answer::Reply(reply("200 OK", &[b'a'; CAP])));
    let (outcome, _) = send_to(&Https::plain(), &server.host(), Duration::from_secs(1));
    assert_eq!(outcome.unwrap().body.len(), CAP);
}

#[test]
fn a_send_whose_deadline_has_passed_writes_nothing() {
    let server = serve(|_| Answer::Reply(reply("200 OK", b"")));
    let (outcome, _) = send_to(&Https::plain(), &server.host(), Duration::ZERO);
    assert_eq!(
        outcome,
        Err(Lost {
            at: LostAt::Connect,
            step: None,
            kind: std::io::ErrorKind::TimedOut
        })
    );
    thread::sleep(Duration::from_millis(100));
    assert_eq!(server.served.connections(), 0);
}

#[test]
fn a_request_carrying_a_framing_header_is_refused_before_connecting() {
    let server = serve(|_| Answer::Reply(reply("200 OK", b"")));
    for (name, value) in [
        ("Content-Length", "0"),
        ("transfer-encoding", "chunked"),
        ("Expect", "100-continue"),
    ] {
        let headers = vec![(name.to_owned(), value.to_owned())];
        let (outcome, _) = send_with(
            &Https::plain(),
            &server.host(),
            &headers,
            Duration::from_secs(1),
        );
        assert_eq!(
            outcome,
            Err(Lost {
                at: LostAt::Connect,
                step: None,
                kind: std::io::ErrorKind::InvalidInput
            }),
            "{name}"
        );
    }
    thread::sleep(Duration::from_millis(100));
    assert_eq!(server.served.connections(), 0);
}

#[test]
fn an_idle_connection_carries_the_next_send_and_a_closed_one_is_replaced() {
    let count = AtomicUsize::new(0);
    let server = serve(move |_| {
        let keep = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_vec();
        match count.fetch_add(1, Ordering::SeqCst) {
            0 => Answer::Keep(keep),
            _ => Answer::Reply(keep),
        }
    });
    let wire = Https::plain();
    for _ in 0..2 {
        let (outcome, _) = send_to(&wire, &server.host(), Duration::from_secs(1));
        assert_eq!(outcome.unwrap().status, 200);
    }
    assert_eq!(
        (server.served.connections(), server.served.requests()),
        (1, 2)
    );
    thread::sleep(Duration::from_millis(100));
    let (outcome, _) = send_to(&wire, &server.host(), Duration::from_secs(1));
    assert_eq!(outcome.unwrap().status, 200);
    assert_eq!(
        (server.served.connections(), server.served.requests()),
        (2, 3)
    );
}

/// Both servers hold their connections open. The final send reuses the
/// first server's connection after a send to the second server.
#[test]
fn the_wire_keeps_an_idle_connection_to_each_of_two_hosts() {
    let keep =
        || serve(|_| Answer::Keep(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_vec()));
    let (first, second) = (keep(), keep());
    let wire = Https::plain();
    for server in [&first, &second, &first] {
        let (outcome, _) = send_to(&wire, &server.host(), Duration::from_secs(1));
        assert_eq!(outcome.unwrap().status, 200);
    }
    assert_eq!(
        (first.served.connections(), first.served.requests()),
        (1, 2)
    );
    assert_eq!(
        (second.served.connections(), second.served.requests()),
        (1, 1)
    );
}

/// The server holds the first connection open for ten seconds, so the
/// client alone decides whether the second send reuses it: the connection
/// has idled for longer than `IDLE_AGE`, and the second send opens a new
/// one.
#[test]
fn an_idle_connection_older_than_the_idle_age_is_replaced() {
    assert_eq!(IDLE_AGE, Duration::from_secs(5));
    let server =
        serve(|_| Answer::Keep(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_vec()));
    let wire = Https::plain();
    let (outcome, _) = send_to(&wire, &server.host(), Duration::from_secs(1));
    assert_eq!(outcome.unwrap().status, 200);
    thread::sleep(IDLE_AGE + Duration::from_millis(300));
    let (outcome, _) = send_to(&wire, &server.host(), Duration::from_secs(1));
    assert_eq!(outcome.unwrap().status, 200);
    assert_eq!(
        (server.served.connections(), server.served.requests()),
        (2, 2)
    );
}

fn framed(body: &[u8]) -> Vec<u8> {
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
    [head.as_bytes(), body].concat()
}

#[test]
fn a_reply_written_behind_another_is_never_the_next_sends_reply() {
    let chunked =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n".to_vec();
    let long = "x".repeat(1000);
    let firsts = [
        ("a short reply", framed(b"{}"), b"{}".to_vec()),
        ("a chunked reply", chunked, b"{}".to_vec()),
        ("a long body", framed(long.as_bytes()), long.into_bytes()),
    ];
    for (name, first, body) in firsts {
        let unasked = framed(b"{\"unasked\":1}");
        let own = framed(b"{\"own\":2}");
        let count = AtomicUsize::new(0);
        let server = serve(move |_| match count.fetch_add(1, Ordering::SeqCst) {
            0 => Answer::Keep([first.clone(), unasked.clone()].concat()),
            _ => Answer::Keep(own.clone()),
        });
        let wire = Https::plain();
        let (outcome, _) = send_to(&wire, &server.host(), Duration::from_secs(1));
        assert_eq!(outcome.unwrap().body, body, "{name}");
        let (outcome, _) = send_to(&wire, &server.host(), Duration::from_secs(1));
        assert_eq!(outcome.unwrap().body, b"{\"own\":2}", "{name}");
        assert_eq!(
            (server.served.connections(), server.served.requests()),
            (2, 2),
            "{name}"
        );
    }
}

const PROXY: &str = "KESTRIKE_AWS_PROXY";

const PROXY_VARIABLES: [&str; 6] = [
    "ALL_PROXY",
    "all_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
];

#[test]
fn proxy_variables_leave_the_send_direct() {
    if let Some(proxy) = std::env::var_os(PROXY) {
        assert!(
            proxy
                .to_str()
                .is_some_and(|url| url.starts_with("http://127.0.0.1:")),
            "{PROXY} names no loopback proxy"
        );
        for name in PROXY_VARIABLES {
            assert!(std::env::var_os(name) == Some(proxy.clone()), "{name}");
        }
        assert!(std::env::var_os("NO_PROXY").is_none(), "NO_PROXY");
        assert!(std::env::var_os("no_proxy").is_none(), "no_proxy");
        let server = serve(|_| Answer::Reply(reply("200 OK", b"")));
        let (outcome, _) = send_to(&Https::plain(), &server.host(), Duration::from_secs(1));
        assert_eq!(outcome.unwrap().status, 200);
        assert_eq!(server.served.requests(), 1);
        return;
    }
    let proxy = serve(|_| Answer::Reply(reply("502 Bad Gateway", b"")));
    let url = format!("http://{}", proxy.host());
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "wire::tests::proxy_variables_leave_the_send_direct",
            "--test-threads=1",
        ])
        .env(PROXY, &url)
        .env_remove("NO_PROXY")
        .env_remove("no_proxy");
    for name in PROXY_VARIABLES {
        command.env(name, &url);
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("1 passed"), "{stdout}");
    assert_eq!(proxy.served.connections(), 0);
}

#[test]
fn a_request_debug_shows_header_names_and_lengths_only() {
    let headers = vec![("x-amz-security-token".to_owned(), "secret-token".to_owned())];
    let request = Request {
        host: "h",
        headers: &headers,
        body: b"body",
        body_cap: 7,
    };
    assert_eq!(
        format!("{request:?}"),
        r#"Request { host: "h", headers: ["x-amz-security-token"], body: 4, body_cap: 7 }"#
    );
}

#[test]
fn a_lost_send_displays_its_stage_and_kind() {
    let lost: Box<dyn std::error::Error> = Box::new(Lost {
        at: LostAt::Exchange,
        step: None,
        kind: std::io::ErrorKind::TimedOut,
    });
    assert_eq!(lost.to_string(), "send lost at Exchange: timed out");
}

#[test]
fn a_deadline_past_the_bound_is_refused_before_connecting() {
    let server = serve(|_| Answer::Reply(reply("200 OK", b"")));
    let (outcome, _) = send_to(
        &Https::plain(),
        &server.host(),
        MAX_DEADLINE + Duration::from_secs(60),
    );
    assert_eq!(
        outcome,
        Err(Lost {
            at: LostAt::Connect,
            step: None,
            kind: std::io::ErrorKind::InvalidInput
        })
    );
    thread::sleep(Duration::from_millis(100));
    assert_eq!(server.served.connections(), 0);
}

#[test]
fn a_host_that_is_not_one_authority_is_refused_before_connecting() {
    let server = serve(|_| Answer::Reply(reply("200 OK", b"")));
    let address = server.host();
    for host in [
        format!("{address}/path"),
        format!("{address}?query"),
        format!("{address}#fragment"),
        format!("user@{address}"),
        String::new(),
    ] {
        let (outcome, _) = send_to(&Https::plain(), &host, Duration::from_secs(1));
        assert_eq!(
            outcome,
            Err(Lost {
                at: LostAt::Connect,
                step: None,
                kind: std::io::ErrorKind::InvalidInput
            }),
            "{host:?}"
        );
    }
    thread::sleep(Duration::from_millis(100));
    assert_eq!(server.served.connections(), 0);
    let (outcome, _) = send_to(&Https::plain(), &address, Duration::from_secs(1));
    assert_eq!(outcome.unwrap().status, 200);
    assert!(
        server.served.heads()[0].starts_with("POST / HTTP/1.1\r\n"),
        "{:?}",
        server.served.heads()
    );
}

static LOOKUPS_STARTED: AtomicUsize = AtomicUsize::new(0);

fn stalled_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    LOOKUPS_STARTED.fetch_add(1, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(600));
    Err(std::io::ErrorKind::NotFound.into())
}

/// Each stalled lookup outlives its 50 ms send and holds its helper place
/// for 600 ms, so after `LOOKUPS` sends the next ones are refused without
/// a new helper, and a send after the helpers end starts one again. A
/// refusal waits for nothing, so the fastest of three returns within
/// 25 ms. A send to an IP-literal host needs no helper, so it goes out
/// while every helper place is held.
#[test]
fn stalled_lookups_keep_a_bounded_number_of_helpers() {
    let wire = Https::resolving(stalled_lookup);
    let send = || send_to(&wire, "stalled.invalid:80", Duration::from_millis(50)).0;
    for _ in 0..LOOKUPS {
        assert_eq!(
            send(),
            Err(Lost {
                at: LostAt::Connect,
                step: Some(Step::Lookup),
                kind: std::io::ErrorKind::TimedOut
            })
        );
    }
    let fastest = (0..3)
        .map(|_| {
            let (refused, elapsed) =
                send_to(&wire, "stalled.invalid:80", Duration::from_millis(50));
            assert_eq!(
                refused,
                Err(Lost {
                    at: LostAt::Connect,
                    step: Some(Step::Lookup),
                    kind: std::io::ErrorKind::WouldBlock
                })
            );
            elapsed
        })
        .min()
        .unwrap();
    assert!(fastest < Duration::from_millis(25), "{fastest:?}");
    let server = serve(|_| Answer::Reply(reply("200 OK", b"")));
    let (literal, _) = send_to(&wire, &server.host(), Duration::from_secs(1));
    assert_eq!(literal.unwrap().status, 200);
    assert_eq!(LOOKUPS_STARTED.load(Ordering::SeqCst), LOOKUPS);
    thread::sleep(Duration::from_millis(900));
    assert_eq!(send().unwrap_err().at, LostAt::Connect);
    assert_eq!(LOOKUPS_STARTED.load(Ordering::SeqCst), LOOKUPS + 1);
}

/// A self-signed end-entity certificate for 127.0.0.1, valid from 2026 to
/// 2126, and its Ed25519 key in PKCS #8. No trust anchor signs it.
const UNTRUSTED_CERTIFICATE: [u8; 412] = [
    0x30, 0x82, 0x01, 0x98, 0x30, 0x82, 0x01, 0x4a, 0xa0, 0x03, 0x02, 0x01, 0x02, 0x02, 0x14, 0x7b,
    0x56, 0x39, 0x36, 0x8e, 0x1d, 0x3e, 0x5a, 0xf8, 0x0b, 0x37, 0x03, 0x91, 0x28, 0xfa, 0xf8, 0x66,
    0xa5, 0xb3, 0x19, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x30, 0x26, 0x31, 0x24, 0x30, 0x22,
    0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x1b, 0x69, 0x6d, 0x61, 0x67, 0x65, 0x2d, 0x63, 0x61, 0x63,
    0x68, 0x65, 0x2d, 0x61, 0x77, 0x73, 0x20, 0x74, 0x65, 0x73, 0x74, 0x20, 0x73, 0x65, 0x72, 0x76,
    0x65, 0x72, 0x30, 0x20, 0x17, 0x0d, 0x32, 0x36, 0x31, 0x31, 0x32, 0x32, 0x30, 0x33, 0x34, 0x31,
    0x35, 0x38, 0x5a, 0x18, 0x0f, 0x32, 0x31, 0x32, 0x36, 0x31, 0x30, 0x32, 0x39, 0x30, 0x33, 0x34,
    0x31, 0x35, 0x38, 0x5a, 0x30, 0x26, 0x31, 0x24, 0x30, 0x22, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c,
    0x1b, 0x69, 0x6d, 0x61, 0x67, 0x65, 0x2d, 0x63, 0x61, 0x63, 0x68, 0x65, 0x2d, 0x61, 0x77, 0x73,
    0x20, 0x74, 0x65, 0x73, 0x74, 0x20, 0x73, 0x65, 0x72, 0x76, 0x65, 0x72, 0x30, 0x2a, 0x30, 0x05,
    0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00, 0x6c, 0x47, 0xea, 0x1c, 0xc7, 0x80, 0xde, 0xb5,
    0xb5, 0x31, 0x72, 0x9d, 0x57, 0xc7, 0x2d, 0x3d, 0x56, 0x55, 0xa6, 0x5c, 0x4e, 0x42, 0x04, 0xbf,
    0x3c, 0xe1, 0x2d, 0x07, 0xd1, 0x5d, 0x24, 0x8f, 0xa3, 0x81, 0x87, 0x30, 0x81, 0x84, 0x30, 0x1d,
    0x06, 0x03, 0x55, 0x1d, 0x0e, 0x04, 0x16, 0x04, 0x14, 0xf0, 0x85, 0x34, 0x80, 0x08, 0x58, 0xe9,
    0x99, 0x64, 0x64, 0xe1, 0x95, 0xae, 0x30, 0xda, 0x14, 0x9a, 0x65, 0x6b, 0xbe, 0x30, 0x1f, 0x06,
    0x03, 0x55, 0x1d, 0x23, 0x04, 0x18, 0x30, 0x16, 0x80, 0x14, 0xf0, 0x85, 0x34, 0x80, 0x08, 0x58,
    0xe9, 0x99, 0x64, 0x64, 0xe1, 0x95, 0xae, 0x30, 0xda, 0x14, 0x9a, 0x65, 0x6b, 0xbe, 0x30, 0x0c,
    0x06, 0x03, 0x55, 0x1d, 0x13, 0x01, 0x01, 0xff, 0x04, 0x02, 0x30, 0x00, 0x30, 0x0f, 0x06, 0x03,
    0x55, 0x1d, 0x11, 0x04, 0x08, 0x30, 0x06, 0x87, 0x04, 0x7f, 0x00, 0x00, 0x01, 0x30, 0x0e, 0x06,
    0x03, 0x55, 0x1d, 0x0f, 0x01, 0x01, 0xff, 0x04, 0x04, 0x03, 0x02, 0x07, 0x80, 0x30, 0x13, 0x06,
    0x03, 0x55, 0x1d, 0x25, 0x04, 0x0c, 0x30, 0x0a, 0x06, 0x08, 0x2b, 0x06, 0x01, 0x05, 0x05, 0x07,
    0x03, 0x01, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x41, 0x00, 0xc8, 0x56, 0xbd, 0xe6,
    0x8c, 0x5a, 0x39, 0x41, 0x7b, 0xf2, 0x0d, 0x83, 0xff, 0x75, 0xda, 0x9d, 0x18, 0x9d, 0xf4, 0x77,
    0xa7, 0x0f, 0xf5, 0x4b, 0x28, 0xfa, 0x53, 0xd1, 0x32, 0x42, 0xca, 0x6c, 0xf2, 0xe6, 0x32, 0x9d,
    0x70, 0xfd, 0xc3, 0x55, 0x4f, 0x10, 0x07, 0x1d, 0xeb, 0x65, 0x18, 0xc8, 0x1c, 0xcc, 0x99, 0x85,
    0xfa, 0xd9, 0x9a, 0x0d, 0x9a, 0x69, 0x98, 0x07, 0xe6, 0x3d, 0x66, 0x0f,
];
const UNTRUSTED_KEY: [u8; 48] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
    0xfb, 0xcb, 0x38, 0x35, 0xe1, 0x29, 0x94, 0xb6, 0x47, 0x4e, 0x77, 0x9f, 0x31, 0xf7, 0xe7, 0x5a,
    0x7e, 0x67, 0x58, 0xe4, 0xbd, 0x41, 0x6f, 0x49, 0x1d, 0x6e, 0x81, 0x23, 0x1c, 0x94, 0xa2, 0xfe,
];

const EXPIRED_CERTIFICATE: [u8; 404] = [
    0x30, 0x82, 0x01, 0x90, 0x30, 0x82, 0x01, 0x42, 0xa0, 0x03, 0x02, 0x01, 0x02, 0x02, 0x14, 0x5e,
    0x66, 0xf7, 0x4b, 0x62, 0x40, 0x44, 0xb5, 0x5c, 0x9a, 0x82, 0xfd, 0x82, 0xfd, 0xe0, 0x91, 0xc8,
    0xd7, 0xfd, 0x2c, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x30, 0x23, 0x31, 0x21, 0x30, 0x1f,
    0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x18, 0x6b, 0x65, 0x73, 0x74, 0x72, 0x69, 0x6b, 0x65, 0x2d,
    0x61, 0x77, 0x73, 0x20, 0x74, 0x65, 0x73, 0x74, 0x20, 0x73, 0x65, 0x72, 0x76, 0x65, 0x72, 0x30,
    0x1e, 0x17, 0x0d, 0x30, 0x30, 0x30, 0x31, 0x30, 0x31, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x5a,
    0x17, 0x0d, 0x30, 0x31, 0x30, 0x31, 0x30, 0x31, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x5a, 0x30,
    0x23, 0x31, 0x21, 0x30, 0x1f, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x18, 0x6b, 0x65, 0x73, 0x74,
    0x72, 0x69, 0x6b, 0x65, 0x2d, 0x61, 0x77, 0x73, 0x20, 0x74, 0x65, 0x73, 0x74, 0x20, 0x73, 0x65,
    0x72, 0x76, 0x65, 0x72, 0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    0x6c, 0x47, 0xea, 0x1c, 0xc7, 0x80, 0xde, 0xb5, 0xb5, 0x31, 0x72, 0x9d, 0x57, 0xc7, 0x2d, 0x3d,
    0x56, 0x55, 0xa6, 0x5c, 0x4e, 0x42, 0x04, 0xbf, 0x3c, 0xe1, 0x2d, 0x07, 0xd1, 0x5d, 0x24, 0x8f,
    0xa3, 0x81, 0x87, 0x30, 0x81, 0x84, 0x30, 0x1d, 0x06, 0x03, 0x55, 0x1d, 0x0e, 0x04, 0x16, 0x04,
    0x14, 0xf0, 0x85, 0x34, 0x80, 0x08, 0x58, 0xe9, 0x99, 0x64, 0x64, 0xe1, 0x95, 0xae, 0x30, 0xda,
    0x14, 0x9a, 0x65, 0x6b, 0xbe, 0x30, 0x1f, 0x06, 0x03, 0x55, 0x1d, 0x23, 0x04, 0x18, 0x30, 0x16,
    0x80, 0x14, 0xf0, 0x85, 0x34, 0x80, 0x08, 0x58, 0xe9, 0x99, 0x64, 0x64, 0xe1, 0x95, 0xae, 0x30,
    0xda, 0x14, 0x9a, 0x65, 0x6b, 0xbe, 0x30, 0x0c, 0x06, 0x03, 0x55, 0x1d, 0x13, 0x01, 0x01, 0xff,
    0x04, 0x02, 0x30, 0x00, 0x30, 0x0f, 0x06, 0x03, 0x55, 0x1d, 0x11, 0x04, 0x08, 0x30, 0x06, 0x87,
    0x04, 0x7f, 0x00, 0x00, 0x01, 0x30, 0x0e, 0x06, 0x03, 0x55, 0x1d, 0x0f, 0x01, 0x01, 0xff, 0x04,
    0x04, 0x03, 0x02, 0x07, 0x80, 0x30, 0x13, 0x06, 0x03, 0x55, 0x1d, 0x25, 0x04, 0x0c, 0x30, 0x0a,
    0x06, 0x08, 0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65,
    0x70, 0x03, 0x41, 0x00, 0xb2, 0xdf, 0xba, 0xd4, 0x68, 0x6d, 0x5c, 0x33, 0x5f, 0x8c, 0x42, 0x51,
    0x26, 0xc8, 0x5b, 0xa7, 0xaa, 0x43, 0xbc, 0x8f, 0xfe, 0xe0, 0x9f, 0x77, 0x96, 0x98, 0x10, 0xb1,
    0xcc, 0xf0, 0x2d, 0x07, 0xeb, 0x8c, 0x0b, 0xdc, 0x29, 0xdb, 0xf3, 0xfa, 0x9b, 0xeb, 0x13, 0xe3,
    0x06, 0x76, 0x82, 0x42, 0x66, 0xab, 0xd4, 0xf5, 0xb9, 0x26, 0xf0, 0x59, 0x9a, 0xa6, 0xf0, 0xd7,
    0xd8, 0x25, 0xfa, 0x03,
];
const EARLY_CERTIFICATE: [u8; 408] = [
    0x30, 0x82, 0x01, 0x94, 0x30, 0x82, 0x01, 0x46, 0xa0, 0x03, 0x02, 0x01, 0x02, 0x02, 0x14, 0x61,
    0xc8, 0x3f, 0xd2, 0x62, 0xd8, 0x26, 0x9d, 0x0c, 0xa4, 0xdb, 0xcf, 0x7e, 0xfc, 0x81, 0xb4, 0x1d,
    0x1e, 0x1b, 0xce, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x30, 0x23, 0x31, 0x21, 0x30, 0x1f,
    0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x18, 0x6b, 0x65, 0x73, 0x74, 0x72, 0x69, 0x6b, 0x65, 0x2d,
    0x61, 0x77, 0x73, 0x20, 0x74, 0x65, 0x73, 0x74, 0x20, 0x73, 0x65, 0x72, 0x76, 0x65, 0x72, 0x30,
    0x22, 0x18, 0x0f, 0x32, 0x32, 0x30, 0x30, 0x30, 0x31, 0x30, 0x31, 0x30, 0x30, 0x30, 0x30, 0x30,
    0x30, 0x5a, 0x18, 0x0f, 0x32, 0x33, 0x30, 0x30, 0x30, 0x31, 0x30, 0x31, 0x30, 0x30, 0x30, 0x30,
    0x30, 0x30, 0x5a, 0x30, 0x23, 0x31, 0x21, 0x30, 0x1f, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x18,
    0x6b, 0x65, 0x73, 0x74, 0x72, 0x69, 0x6b, 0x65, 0x2d, 0x61, 0x77, 0x73, 0x20, 0x74, 0x65, 0x73,
    0x74, 0x20, 0x73, 0x65, 0x72, 0x76, 0x65, 0x72, 0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65,
    0x70, 0x03, 0x21, 0x00, 0x6c, 0x47, 0xea, 0x1c, 0xc7, 0x80, 0xde, 0xb5, 0xb5, 0x31, 0x72, 0x9d,
    0x57, 0xc7, 0x2d, 0x3d, 0x56, 0x55, 0xa6, 0x5c, 0x4e, 0x42, 0x04, 0xbf, 0x3c, 0xe1, 0x2d, 0x07,
    0xd1, 0x5d, 0x24, 0x8f, 0xa3, 0x81, 0x87, 0x30, 0x81, 0x84, 0x30, 0x1d, 0x06, 0x03, 0x55, 0x1d,
    0x0e, 0x04, 0x16, 0x04, 0x14, 0xf0, 0x85, 0x34, 0x80, 0x08, 0x58, 0xe9, 0x99, 0x64, 0x64, 0xe1,
    0x95, 0xae, 0x30, 0xda, 0x14, 0x9a, 0x65, 0x6b, 0xbe, 0x30, 0x1f, 0x06, 0x03, 0x55, 0x1d, 0x23,
    0x04, 0x18, 0x30, 0x16, 0x80, 0x14, 0xf0, 0x85, 0x34, 0x80, 0x08, 0x58, 0xe9, 0x99, 0x64, 0x64,
    0xe1, 0x95, 0xae, 0x30, 0xda, 0x14, 0x9a, 0x65, 0x6b, 0xbe, 0x30, 0x0c, 0x06, 0x03, 0x55, 0x1d,
    0x13, 0x01, 0x01, 0xff, 0x04, 0x02, 0x30, 0x00, 0x30, 0x0f, 0x06, 0x03, 0x55, 0x1d, 0x11, 0x04,
    0x08, 0x30, 0x06, 0x87, 0x04, 0x7f, 0x00, 0x00, 0x01, 0x30, 0x0e, 0x06, 0x03, 0x55, 0x1d, 0x0f,
    0x01, 0x01, 0xff, 0x04, 0x04, 0x03, 0x02, 0x07, 0x80, 0x30, 0x13, 0x06, 0x03, 0x55, 0x1d, 0x25,
    0x04, 0x0c, 0x30, 0x0a, 0x06, 0x08, 0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01, 0x30, 0x05,
    0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x41, 0x00, 0xde, 0xf0, 0xa7, 0x28, 0x26, 0x95, 0xc6, 0x89,
    0x0d, 0x50, 0xf9, 0xe1, 0xce, 0x37, 0x78, 0xb6, 0x62, 0x49, 0xff, 0x5d, 0x2f, 0xd4, 0x6f, 0x2b,
    0x3a, 0x15, 0x95, 0xf0, 0xb3, 0x59, 0x45, 0x8e, 0x78, 0x99, 0x5b, 0xf7, 0xf8, 0x7f, 0x6b, 0xb2,
    0xed, 0x96, 0x7f, 0x80, 0xeb, 0xc3, 0x9c, 0xa6, 0xb7, 0x1c, 0x40, 0xf7, 0x4d, 0x78, 0x56, 0xb1,
    0xa7, 0xc4, 0x97, 0x4c, 0x4d, 0x9a, 0xb3, 0x06,
];

type Handshake = (Option<String>, Option<rustls::Error>);

#[allow(
    deprecated,
    reason = "every rustls release from the manifest's minimum builds the ring provider through this function, and 0.23.48 marks it deprecated"
)]
fn ring() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn untrusted_config() -> Arc<rustls::ServerConfig> {
    tls_config(&UNTRUSTED_CERTIFICATE, ring())
}

fn tls_config(certificate: &[u8], provider: CryptoProvider) -> Arc<rustls::ServerConfig> {
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(certificate.to_vec())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(UNTRUSTED_KEY.to_vec())),
        )
        .unwrap();
    Arc::new(config)
}

/// The server thread makes `connections` sequential accept attempts and
/// uses `UNTRUSTED_CERTIFICATE` for each TLS handshake. Each TLS attempt
/// records the name available from `session.server_name()` and any
/// handshake error. An empty accept records a `General` error.
fn untrusted_tls(connections: usize) -> (SocketAddr, thread::JoinHandle<Vec<Handshake>>) {
    tls_peer(untrusted_config(), connections)
}

fn tls_peer(
    config: Arc<rustls::ServerConfig>,
    connections: usize,
) -> (SocketAddr, thread::JoinHandle<Vec<Handshake>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handshake = move || {
        let Some(mut stream) = accept_one(&listener) else {
            return (
                None,
                Some(rustls::Error::General("no connection".to_owned())),
            );
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut session = rustls::ServerConnection::new(Arc::clone(&config)).unwrap();
        while session.is_handshaking() {
            if let Err(error) = session.complete_io(&mut stream) {
                let cause = error
                    .get_ref()
                    .and_then(|inner| inner.downcast_ref::<rustls::Error>());
                let cause = cause
                    .cloned()
                    .unwrap_or(rustls::Error::General(error.to_string()));
                return (session.server_name().map(str::to_owned), Some(cause));
            }
        }
        let name = session.server_name().map(str::to_owned);
        let mut tls = rustls::Stream::new(&mut session, &mut stream);
        let (mut head, mut byte) = (Vec::new(), [0]);
        while !head.ends_with(b"\r\n\r\n") && matches!(tls.read(&mut byte), Ok(1)) {
            head.push(byte[0]);
        }
        let _ = tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        (name, None)
    };
    let served = thread::spawn(move || (0..connections).map(|_| handshake()).collect());
    (address, served)
}

/// `trusting` completes a TLS handshake with the server at `address` as a
/// client whose one trust anchor is `UNTRUSTED_CERTIFICATE`, posts an
/// empty request and returns the reply's bytes.
fn trusting(address: SocketAddr) -> Vec<u8> {
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from(UNTRUSTED_CERTIFICATE.to_vec()))
        .unwrap();
    #[allow(
        deprecated,
        reason = "every rustls release from the manifest's minimum builds the ring provider through this function, and 0.23.48 marks it deprecated"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let mut session =
        rustls::ClientConnection::new(Arc::new(config), ServerName::from(address.ip())).unwrap();
    let mut stream = TcpStream::connect(address).unwrap();
    let mut tls = rustls::Stream::new(&mut session, &mut stream);
    tls.write_all(b"POST / HTTP/1.1\r\nHost: test\r\nContent-Length: 0\r\n\r\n")
        .unwrap();
    let mut reply = Vec::new();
    let _ = tls.read_to_end(&mut reply);
    reply
}

/// The server holds the key of a certificate that no bundled trust anchor
/// signs. A client that trusts that certificate completes the handshake
/// and reads the reply, so the server and its certificate are sound, and
/// `Https::new` ends its handshake against the same server with nothing
/// sent: the signed request and its session token go only to a server
/// whose certificate chains to a trust anchor.
#[test]
fn a_certificate_from_no_trusted_root_is_refused_before_the_request() {
    let (address, handshake) = untrusted_tls(1);
    let reply = trusting(address);
    assert!(reply.starts_with(b"HTTP/1.1 200 OK\r\n"), "{reply:?}");
    assert_eq!(handshake.join().unwrap(), [(None, None)]);

    let (address, handshake) = untrusted_tls(1);
    let (outcome, _) = send_to(&Https::new(), &address.to_string(), Duration::from_secs(2));
    assert_eq!(
        outcome,
        Err(Lost {
            at: LostAt::Connect,
            step: Some(Step::UnknownIssuer),
            kind: io::ErrorKind::InvalidData
        })
    );
    assert!(handshake.join().unwrap()[0].1.is_some());
}

#[test]
fn a_certificate_outside_its_validity_names_the_check_it_fails() {
    let faults = [
        (&EXPIRED_CERTIFICATE[..], Step::Expired),
        (&EARLY_CERTIFICATE[..], Step::NotValidYet),
    ];
    for (certificate, step) in faults {
        let (address, handshake) = tls_peer(tls_config(certificate, ring()), 1);
        let (outcome, _) = send_to(&Https::new(), &address.to_string(), Duration::from_secs(2));
        assert_eq!(
            outcome,
            Err(Lost {
                at: LostAt::Connect,
                step: Some(step),
                kind: io::ErrorKind::InvalidData
            })
        );
        assert!(handshake.join().unwrap()[0].1.is_some());
    }
}

/// When cipher-suite negotiation finds no common suite, the peer sends
/// `handshake_failure` (alert 40).
#[test]
fn a_peer_that_shares_no_cipher_suite_ends_the_handshake_with_its_alerts_code() {
    let rsa_only = CryptoProvider {
        cipher_suites: vec![
            rustls::crypto::ring::cipher_suite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
        ],
        ..ring()
    };
    let (address, handshake) = tls_peer(tls_config(&UNTRUSTED_CERTIFICATE, rsa_only), 1);
    let (outcome, _) = send_to(&Https::new(), &address.to_string(), Duration::from_secs(2));
    assert_eq!(
        outcome,
        Err(Lost {
            at: LostAt::Connect,
            step: Some(Step::Alert(40)),
            kind: io::ErrorKind::InvalidData
        })
    );
    let incompatible = rustls::PeerIncompatible::NoCipherSuitesInCommon;
    assert_eq!(
        handshake.join().unwrap()[0].1,
        Some(rustls::Error::PeerIncompatible(incompatible))
    );
}

/// The peer waits for client bytes before closing its sending side, so
/// the client reads the end of the stream.
#[test]
fn a_peer_that_closes_during_the_handshake_reports_the_handshakes_io_kind() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let peer = thread::spawn(move || {
        let mut stream = accept_one(&listener).unwrap();
        let read = stream.read(&mut [0; 4096]).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let _ = stream.read(&mut [0; 4096]);
        read
    });
    let (outcome, _) = send_to(&Https::new(), &address.to_string(), Duration::from_secs(2));
    assert_eq!(
        outcome,
        Err(Lost {
            at: LostAt::Connect,
            step: Some(Step::Handshake),
            kind: io::ErrorKind::UnexpectedEof
        })
    );
    assert!(peer.join().unwrap() > 0);
}

#[test]
fn a_trusted_peer_that_closes_behind_the_whole_request_reports_exchange_with_no_step() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let peer = thread::spawn(move || {
        let mut stream = accept_one(&listener).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut session = rustls::ServerConnection::new(untrusted_config()).unwrap();
        let mut tls = rustls::Stream::new(&mut session, &mut stream);
        let (mut request, mut byte) = (Vec::new(), [0]);
        while !request.ends_with(b"\r\n\r\n{}") && matches!(tls.read(&mut byte), Ok(1)) {
            request.push(byte[0]);
        }
        request
    });
    let anchor = RootCerts::from([Certificate::from_der(&UNTRUSTED_CERTIFICATE)]);
    let wire = Https::build(true, Lookup::default(), anchor);
    let (outcome, _) = send_to(&wire, &address.to_string(), Duration::from_secs(2));
    assert_eq!(
        outcome,
        Err(Lost {
            at: LostAt::Exchange,
            step: None,
            kind: io::ErrorKind::UnexpectedEof
        })
    );
    let request = peer.join().unwrap();
    assert!(request.ends_with(b"\r\n\r\n{}"), "{request:?}");
}

static REFUSED_LOOKUPS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn refused_lookup(target: &str) -> io::Result<Vec<SocketAddr>> {
    REFUSED_LOOKUPS.lock().unwrap().push(target.to_owned());
    Ok(vec![refused()])
}

/// Every connection attempt starts with one lookup of the named host and
/// its port, so the lookups are the attempts the send made.
#[test]
fn a_refused_connect_is_tried_once() {
    static CLOCK: Hand = Hand::new();
    static READINGS: AtomicUsize = AtomicUsize::new(0);
    fn stepping() -> Instant {
        let reading = READINGS.fetch_add(1, Ordering::SeqCst);
        CLOCK.set(KEPT * u32::try_from(reading).unwrap());
        CLOCK.now()
    }
    let wire = || {
        let lookup = Lookup::timed(refused_lookup, stepping);
        Https::build(false, lookup, RootCerts::WebPki)
    };
    let (outcome, _) = send_to(&wire(), "refused.invalid:1", Duration::from_secs(1));
    assert_eq!(
        outcome,
        Err(Lost {
            at: LostAt::Connect,
            step: Some(Step::Connect),
            kind: io::ErrorKind::ConnectionRefused
        })
    );
    assert_eq!(*REFUSED_LOOKUPS.lock().unwrap(), ["refused.invalid:1"]);
    let (twice, _) = send_to(&Resend(wire()), "refused.invalid:1", Duration::from_secs(1));
    assert!(twice.is_err(), "{twice:?}");
    assert_eq!(REFUSED_LOOKUPS.lock().unwrap().len(), 3);
}

/// `Https::plain` resolves `localhost` with the resolver `Https::new`
/// uses, the system's, and reaches the loopback server.
#[test]
fn a_named_host_resolves_through_the_system_resolver() {
    let server = serve(|_| Answer::Reply(reply("200 OK", b"")));
    let host = format!("localhost:{}", server.address.port());
    let (outcome, _) = send_to(&Https::plain(), &host, Duration::from_secs(2));
    assert_eq!(outcome.unwrap().status, 200);
    assert_eq!(server.served.requests(), 1);
}

fn loopback_at(target: &str) -> io::Result<Vec<SocketAddr>> {
    let port = target
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse::<u16>().ok())
        .ok_or(io::ErrorKind::InvalidInput)?;
    Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))])
}

fn kept_open() -> crate::loopback::Server {
    serve(|_| Answer::Keep(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_vec()))
}

const TICK_READS: usize = 129;

#[test]
fn the_reads_of_a_tick_make_one_lookup_and_the_reads_from_the_renewing_age_one_more() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    fn resolve(target: &str) -> io::Result<Vec<SocketAddr>> {
        RAN.fetch_add(1, Ordering::SeqCst);
        loopback_at(target)
    }
    let server = kept_open();
    let host = format!("store.invalid:{}", server.address.port());
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let wire = Https::build(false, lookup, RootCerts::WebPki);
    let tick = || {
        for _ in 0..TICK_READS {
            let (outcome, _) = send_to(&wire, &host, Duration::from_secs(1));
            assert_eq!(outcome.unwrap().status, 200);
        }
    };
    tick();
    assert_eq!(RAN.load(Ordering::SeqCst), 1);
    CLOCK.set(RENEW);
    tick();
    assert!(eventually(|| RAN.load(Ordering::SeqCst) == 2));
    tick();
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
    assert_eq!(server.served.requests(), 3 * TICK_READS);
}

static NAMED: Mutex<Vec<(String, SocketAddr)>> = Mutex::new(Vec::new());
static NAMED_LOOKUPS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn named_lookup(target: &str) -> io::Result<Vec<SocketAddr>> {
    NAMED_LOOKUPS.lock().unwrap().push(target.to_owned());
    let named = NAMED.lock().unwrap();
    let address = named.iter().find(|(name, _)| name == target);
    Ok(vec![address.expect("a name of the case").1])
}

/// Two names share a port and two ports share a name, and each of the three answers from a server of its own, so
/// an answer that is kept by the name alone or by the port alone reaches the wrong one.
#[test]
fn a_kept_answer_serves_the_host_and_port_it_was_resolved_for() {
    let servers = [kept_open(), kept_open(), kept_open()];
    let ports = [0, 0, 1].map(|at: usize| servers[at].address.port());
    let targets: Vec<String> = (["first", "second", "second"].iter().zip(ports))
        .map(|(host, port)| format!("{host}.invalid:{port}"))
        .collect();
    let addresses = servers.iter().map(|server| server.address);
    *NAMED.lock().unwrap() = targets.iter().cloned().zip(addresses).collect();
    let wire = Https::resolving(named_lookup);
    for host in &targets {
        for _ in 0..2 {
            let (outcome, _) = send_to(&wire, host, Duration::from_secs(1));
            assert_eq!(outcome.unwrap().status, 200);
        }
    }
    assert_eq!(*NAMED_LOOKUPS.lock().unwrap(), targets);
    let served = servers.each_ref().map(|server| server.served.requests());
    assert_eq!(served, [2, 2, 2]);
}

fn failed_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    Err(io::ErrorKind::HostUnreachable.into())
}

fn empty_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    Ok(Vec::new())
}

/// `dying_lookup` ends its helper thread with no result and no panic
/// message.
fn dying_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    std::panic::resume_unwind(Box::new("the lookup helper ends"))
}

/// A lookup that fails keeps its error kind, one that finds no address
/// reads as `NotFound`, and one whose helper ends without a result reads
/// as `Other`; each ends before any connection.
#[test]
fn a_lookup_that_fails_or_finds_no_address_reports_connect() {
    let send = |wire: Https| send_to(&wire, "absent.invalid:80", Duration::from_secs(1)).0;
    assert_eq!(
        send(Https::resolving(failed_lookup)),
        Err(Lost {
            at: LostAt::Connect,
            step: Some(Step::Lookup),
            kind: io::ErrorKind::HostUnreachable
        })
    );
    assert_eq!(
        send(Https::resolving(empty_lookup)),
        Err(Lost {
            at: LostAt::Connect,
            step: Some(Step::Lookup),
            kind: io::ErrorKind::NotFound
        })
    );
    assert_eq!(
        send(Https::resolving(dying_lookup)),
        Err(Lost {
            at: LostAt::Connect,
            step: Some(Step::Lookup),
            kind: io::ErrorKind::Other
        })
    );
}

/// The calling thread detaches no thread in three answered lookups and the
/// wire's drop. A detach beside the helper's exit reads the helper's
/// thread descriptor, which a helper that finds itself detached frees as
/// it exits.
#[test]
fn answered_lookups_and_the_wires_drop_detach_no_thread() {
    let wire = Https::resolving(failed_lookup);
    let before = detaches();
    for _ in 0..3 {
        let (outcome, _) = send_to(&wire, "absent.invalid:80", Duration::from_secs(1));
        assert_eq!(outcome.unwrap_err().kind, io::ErrorKind::HostUnreachable);
    }
    drop(wire);
    assert_eq!(detaches() - before, 0);
}

fn slow_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    thread::sleep(Duration::from_millis(300));
    Err(io::ErrorKind::NotFound.into())
}

/// The lookup outlives its 50 ms send, so the send and the wire's drop
/// both end while the helper is still in the lookup. The calling thread
/// detaches no thread in either.
#[test]
fn a_lookup_that_times_out_and_the_wires_drop_detach_no_thread() {
    let wire = Https::resolving(slow_lookup);
    let before = detaches();
    let (outcome, _) = send_to(&wire, "slow.invalid:80", Duration::from_millis(50));
    assert_eq!(outcome.unwrap_err().kind, io::ErrorKind::TimedOut);
    drop(wire);
    assert_eq!(detaches() - before, 0);
}

static COUNTED_LOOKUPS: AtomicUsize = AtomicUsize::new(0);

fn counted_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    COUNTED_LOOKUPS.fetch_add(1, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(300));
    Err(io::ErrorKind::NotFound.into())
}

/// With no room for a thread's stack the lookup's helper cannot start: the
/// send reports the operating system's `EAGAIN` as an unsent `WouldBlock`,
/// and the resolver never runs. The refused lookup took no helper place:
/// with room again, `LOOKUPS` lookups that outlive their sends all start.
#[test]
fn a_lookup_whose_helper_cannot_start_takes_no_helper_place() {
    use kept_threads::starts::without_room_for_a_stack;
    let name = "wire::tests::a_lookup_whose_helper_cannot_start_takes_no_helper_place";
    if !kept_threads::child::enters(name, Duration::from_secs(60)) {
        return;
    }
    let wire = Https::resolving(counted_lookup);
    let send = || send_to(&wire, "counted.invalid:80", Duration::from_millis(50)).0;
    let refused = without_room_for_a_stack(send);
    assert_eq!(
        refused,
        Err(Lost {
            at: LostAt::Connect,
            step: Some(Step::Lookup),
            kind: io::ErrorKind::WouldBlock
        })
    );
    assert_eq!(COUNTED_LOOKUPS.load(Ordering::SeqCst), 0);
    for _ in 0..LOOKUPS {
        assert_eq!(send().unwrap_err().kind, io::ErrorKind::TimedOut);
    }
    assert_eq!(COUNTED_LOOKUPS.load(Ordering::SeqCst), LOOKUPS);
}

fn pinning_lookup(target: &str) -> io::Result<Vec<SocketAddr>> {
    if target.starts_with("pinned") {
        thread::sleep(Duration::from_secs(2));
    }
    Ok(vec![refused()])
}

/// Three lookups that do not return for two seconds pin three of the four
/// helpers. The fourth helper still serves: each of twenty later sends, to
/// a target of its own, takes a lookup,
/// gets its answer and reaches the connect, which is refused. A
/// helper reads busy until its lookup has returned, a few instructions
/// after the answer is out, so a send made within them is refused with
/// `WouldBlock` and made again, for up to a second.
#[test]
fn a_lookup_with_all_but_one_helper_pinned_still_resolves() {
    let wire = Https::resolving(pinning_lookup);
    for _ in 0..LOOKUPS - 1 {
        let (pinned, _) = send_to(&wire, "pinned.invalid:80", Duration::from_millis(20));
        assert_eq!(pinned.unwrap_err().kind, io::ErrorKind::TimedOut);
    }
    for n in 0..20 {
        let until = Instant::now() + Duration::from_secs(1);
        let served = loop {
            let (served, _) = send_to(
                &wire,
                &format!("served-{n}.invalid:80"),
                Duration::from_secs(1),
            );
            let refused = served
                .as_ref()
                .is_err_and(|lost| lost.kind == io::ErrorKind::WouldBlock);
            if !refused || Instant::now() >= until {
                break served;
            }
            thread::yield_now();
        };
        assert_eq!(
            served,
            Err(Lost {
                at: LostAt::Connect,
                step: Some(Step::Connect),
                kind: io::ErrorKind::ConnectionRefused
            })
        );
    }
}

/// `Expired` passes `Dial` each connect with no time left, the state ureq
/// reaches when a send's deadline passes between its lookup and its
/// connect.
#[derive(Debug)]
struct Expired(Dial);

impl Connector<()> for Expired {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        let mut addrs = details.resolver.empty();
        for address in details.addrs.iter() {
            addrs.push(*address);
        }
        let expired = ConnectionDetails {
            uri: details.uri,
            addrs,
            config: details.config,
            request_level: details.request_level,
            resolver: details.resolver,
            now: details.now,
            timeout: NextTimeout {
                after: time::Duration::Exact(Duration::ZERO),
                ..details.timeout
            },
            current_time: Arc::clone(&details.current_time),
            run_connector: Arc::clone(&details.run_connector),
            register_shutdown: Arc::clone(&details.register_shutdown),
        };
        self.0.connect(&expired, chained)
    }
}

/// With no time left ureq's connector would give the connect one second,
/// so `Dial` ends it as an unsent timeout before any connection.
#[test]
fn a_connect_with_no_time_left_opens_no_connection() {
    let server = serve(|_| Answer::Reply(reply("200 OK", b"")));
    let agent = Agent::with_parts(
        Agent::config_builder().build(),
        Expired(Dial::default()),
        Lookup::default(),
    );
    let error = agent
        .post(format!("http://{}/", server.host()))
        .send(&b"{}"[..])
        .unwrap_err();
    assert_eq!(
        lost(error),
        Lost {
            at: LostAt::Connect,
            step: Some(Step::Connect),
            kind: io::ErrorKind::TimedOut
        }
    );
    thread::sleep(Duration::from_millis(100));
    assert_eq!(server.served.connections(), 0);
}

#[test]
fn only_an_unsent_error_reports_connect() {
    use std::io::{Error, ErrorKind};
    assert_eq!(
        lost(ureq::Error::Io(Error::from(ErrorKind::ConnectionRefused))),
        Lost {
            at: LostAt::Exchange,
            step: None,
            kind: ErrorKind::ConnectionRefused
        }
    );
    let alert = rustls::Error::AlertReceived(rustls::AlertDescription::BadRecordMac);
    assert_eq!(
        lost(ureq::Error::Io(Error::new(ErrorKind::InvalidData, alert))),
        Lost {
            at: LostAt::Exchange,
            step: None,
            kind: ErrorKind::InvalidData
        }
    );
    assert_eq!(
        lost(ureq::Error::Timeout(ureq::Timeout::Global)),
        Lost {
            at: LostAt::Exchange,
            step: None,
            kind: ErrorKind::TimedOut
        }
    );
    assert_eq!(
        lost(ureq::Error::HostNotFound),
        Lost {
            at: LostAt::Connect,
            step: Some(Step::Lookup),
            kind: ErrorKind::NotFound
        }
    );
    let before_the_request = [
        ureq::Error::ConnectionFailed,
        ureq::Error::RequireHttpsOnly(String::new()),
        ureq::Error::TlsRequired,
        ureq::Error::Tls("invalid name"),
    ];
    for error in before_the_request {
        let text = error.to_string();
        assert_eq!(
            lost(error),
            Lost {
                at: LostAt::Connect,
                step: None,
                kind: ErrorKind::Other
            },
            "{text}"
        );
    }
    let unnamed = [
        ureq::Error::StatusCode(500),
        ureq::Error::TooManyRedirects,
        ureq::Error::RedirectFailed,
        ureq::Error::InvalidProxyUrl,
    ];
    for error in unnamed {
        let text = error.to_string();
        assert_eq!(
            lost(error),
            Lost {
                at: LostAt::Exchange,
                step: None,
                kind: ErrorKind::Other
            },
            "{text}"
        );
    }
}

/// The send at 10 seconds takes the kept address, whose listener has
/// closed, and reports `ConnectionRefused` at the connect step. A later
/// send succeeds after the address refresh.
#[test]
fn an_address_change_whose_earlier_address_refuses_loses_one_tick() {
    static CLOCK: Hand = Hand::new();
    static ADDRESSES: Mutex<Vec<SocketAddr>> = Mutex::new(Vec::new());
    static RAN: AtomicUsize = AtomicUsize::new(0);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        let nth = RAN.fetch_add(1, Ordering::SeqCst).min(1);
        Ok(vec![ADDRESSES.lock().unwrap()[nth]])
    }
    let earlier = TcpListener::bind("127.0.0.2:0").unwrap();
    let later = serve(|_| Answer::Reply(reply("200 OK", b"later")));
    *ADDRESSES.lock().unwrap() = vec![earlier.local_addr().unwrap(), later.address];
    let once = thread::spawn(move || {
        let mut stream = accept_one(&earlier).unwrap();
        let (mut request, mut byte) = (Vec::new(), [0]);
        while !request.ends_with(b"\r\n\r\n{}") && matches!(stream.read(&mut byte), Ok(1)) {
            request.push(byte[0]);
        }
        stream.write_all(&reply("200 OK", b"earlier")).unwrap();
    });
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let wire = Https::build(false, lookup, RootCerts::WebPki);
    let send = || send_to(&wire, "moved.invalid:80", Duration::from_secs(1)).0;
    assert_eq!(send().unwrap().body, b"earlier");
    once.join().unwrap();
    let closed = ADDRESSES.lock().unwrap()[0];
    assert!(
        eventually(|| TcpStream::connect(closed).is_err()),
        "premise: the earlier address refuses, once no child that another case forked holds its listener"
    );
    CLOCK.set(Duration::from_secs(10));
    assert_eq!(
        send(),
        Err(Lost {
            at: LostAt::Connect,
            step: Some(Step::Connect),
            kind: io::ErrorKind::ConnectionRefused
        })
    );
    assert!(eventually(|| send().is_ok()));
    CLOCK.set(Duration::from_secs(20));
    assert_eq!(send().unwrap().body, b"later");
    assert_eq!(later.served.connections(), later.served.requests());
}

/// `UNTRUSTED_CERTIFICATE` matches `127.0.0.1`. The second send to
/// `named.invalid` reuses the kept address. Certificate verification
/// fails because the certificate does not match `named.invalid`.
#[test]
fn a_send_to_a_kept_address_verifies_the_certificate_for_the_requests_host() {
    static ADDRESS: OnceLock<SocketAddr> = OnceLock::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        RAN.fetch_add(1, Ordering::SeqCst);
        Ok(vec![*ADDRESS.get().unwrap()])
    }
    let (address, served) = untrusted_tls(3);
    ADDRESS.set(address).unwrap();
    let anchor = RootCerts::from([Certificate::from_der(&UNTRUSTED_CERTIFICATE)]);
    let wire = Https::build(true, Lookup::new(resolve), anchor);
    let send = |host: &str| send_to(&wire, host, Duration::from_secs(2)).0;
    assert_eq!(send(&address.to_string()).unwrap().status, 200);
    let named = format!("named.invalid:{}", address.port());
    for _ in 0..2 {
        assert_eq!(
            send(&named),
            Err(Lost {
                at: LostAt::Connect,
                step: Some(Step::NotValidForName),
                kind: io::ErrorKind::InvalidData
            })
        );
    }
    assert_eq!(RAN.load(Ordering::SeqCst), 1);
    let served = served.join().unwrap();
    assert_eq!(served[0], (None, None));
    for (name, ended) in &served[1..] {
        assert_eq!(name.as_deref(), Some("named.invalid"));
        assert!(ended.is_some(), "{ended:?}");
    }
}

type Script = dyn Fn(usize) -> Vec<Vec<u8>> + Send + Sync;

const CLOSE_NOTIFY: Vec<u8> = Vec::new();

fn kept_tls(
    gap: Duration,
    script: impl Fn(usize) -> Vec<Vec<u8>> + Send + Sync + 'static,
) -> KeptTls {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let counts: Arc<[AtomicUsize; 3]> = Arc::default();
    let (config, script, served) = (untrusted_config(), Arc::new(script), Arc::clone(&counts));
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            served[0].fetch_add(1, Ordering::SeqCst);
            let (config, script, served) = (config.clone(), script.clone(), served.clone());
            thread::spawn(move || {
                keep_tls(stream, config, gap, &*script, &served[1]);
                served[2].fetch_add(1, Ordering::SeqCst);
            });
        }
    });
    KeptTls { address, counts }
}

fn keep_tls(
    mut stream: TcpStream,
    config: Arc<rustls::ServerConfig>,
    gap: Duration,
    script: &Script,
    requests: &AtomicUsize,
) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut session = rustls::ServerConnection::new(config).unwrap();
    loop {
        if !read_request(&mut session, &mut stream) {
            return;
        }
        let (mut records, mut closed) = (Vec::new(), false);
        for (nth, message) in script(requests.fetch_add(1, Ordering::SeqCst))
            .iter()
            .enumerate()
        {
            if nth > 0 && !gap.is_zero() {
                if stream.write_all(&records).is_err() {
                    return;
                }
                records.clear();
                thread::sleep(gap);
            }
            if *message == CLOSE_NOTIFY {
                session.send_close_notify();
                closed = true;
            } else {
                session.writer().write_all(message).unwrap();
            }
            while session.wants_write() {
                session.write_tls(&mut records).unwrap();
            }
        }
        if stream.write_all(&records).is_err() {
            return;
        }
        if closed {
            while read_request(&mut session, &mut stream) {
                requests.fetch_add(1, Ordering::SeqCst);
            }
            return;
        }
    }
}

/// `read_request` treats the first `\r\n\r\n{}` as the request boundary.
fn read_request(session: &mut rustls::ServerConnection, stream: &mut TcpStream) -> bool {
    let (mut request, mut byte) = (Vec::new(), [0]);
    while !request.ends_with(b"\r\n\r\n{}") {
        let mut tls = rustls::Stream::new(&mut *session, &mut *stream);
        if !matches!(tls.read(&mut byte), Ok(1)) {
            return false;
        }
        request.push(byte[0]);
    }
    true
}

struct KeptTls {
    address: SocketAddr,
    counts: Arc<[AtomicUsize; 3]>,
}

impl KeptTls {
    fn send(&self, wire: &Https) -> Vec<u8> {
        self.try_send(wire).unwrap().body
    }

    fn try_send(&self, wire: &Https) -> Result<Reply, Lost> {
        let host = self.address.to_string();
        let request = Request {
            host: &host,
            headers: &[],
            body: b"{}",
            body_cap: 16 * 1024,
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        wire.send(&request, deadline)
    }

    fn counts(&self) -> (usize, usize) {
        let [connections, requests, _] = &*self.counts;
        (
            connections.load(Ordering::SeqCst),
            requests.load(Ordering::SeqCst),
        )
    }

    fn counts_once_each_thread_ended(&self, wire: Https) -> (usize, usize) {
        drop(wire);
        let [connections, _, ended] = &*self.counts;
        let all_ended = || ended.load(Ordering::SeqCst) == connections.load(Ordering::SeqCst);
        assert!(
            eventually(all_ended),
            "premise: the thread of each accepted connection ends once the wire is dropped"
        );
        self.counts()
    }
}

#[test]
fn a_reply_written_behind_another_over_tls_is_never_the_next_sends_reply() {
    let clean = kept_tls(Duration::ZERO, move |_| vec![framed(b"{}")]);
    let wire = anchored();
    for _ in 0..2 {
        assert_eq!(clean.send(&wire), b"{}");
    }
    assert_eq!(clean.counts(), (1, 2));
    for length in (2048..=2048 + 4096).step_by(128) {
        let server = kept_tls(Duration::ZERO, move |nth| match nth {
            0 => vec![framed(&vec![b'x'; length]), framed(&[b'u'; 3000])],
            _ => vec![framed(b"{\"own\":2}")],
        });
        let wire = anchored();
        assert_eq!(server.send(&wire), vec![b'x'; length], "{length}");
        let second = String::from_utf8(server.send(&wire)).unwrap();
        assert_eq!(second, "{\"own\":2}", "{length}");
        assert_eq!(server.counts(), (2, 2), "{length}");
    }
}

fn anchored() -> Https {
    let anchor = RootCerts::from([Certificate::from_der(&UNTRUSTED_CERTIFICATE)]);
    Https::build(true, Lookup::default(), anchor)
}

fn chunked_with_a_trailer_line_of(last_chunk: &str, bytes: usize) -> Vec<u8> {
    let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n";
    let mut reply = format!("{head}{last_chunk}\r\nX-T: ").into_bytes();
    reply.resize(reply.len() - 5 + bytes, b'a');
    reply.extend_from_slice(b"\r\n\r\n");
    reply
}

#[test]
fn a_reply_held_inside_tls_behind_another_is_never_the_next_sends_reply() {
    const TAIL: usize = 100;
    let unasked: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"unasked\":1}";
    let own: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n{\"own\":2}";
    let input = anchored().agent.config().input_buffer_size();
    let rows = [
        ("0", input - 4, unasked, (2, 2)),
        ("0", input - 5, unasked, (2, 2)),
        ("0;x=aaaaaaaaaaaaaa", input - 4, unasked, (2, 2)),
        ("0", input - 4, &b""[..], (1, 2)),
        ("0", input - 5, &b""[..], (1, 2)),
    ];
    for (last_chunk, line, behind, counts) in rows {
        let row = format!(
            "a last chunk {last_chunk}, a trailer line of {line} bytes, {} behind",
            behind.len()
        );
        let first = chunked_with_a_trailer_line_of(last_chunk, line);
        let server = kept_tls(Duration::ZERO, move |nth| match nth {
            0 => {
                let (front, tail) = first.split_at(first.len() - TAIL);
                let mut records: Vec<Vec<u8>> = front.chunks(8192).map(<[u8]>::to_vec).collect();
                records.push([tail, behind].concat());
                records
            }
            _ => vec![own.to_vec()],
        });
        let wire = anchored();
        assert_eq!(server.send(&wire), b"{}", "{row}");
        let second = String::from_utf8(server.send(&wire)).unwrap();
        assert_eq!(second, "{\"own\":2}", "{row}");
        assert_eq!(server.counts(), counts, "{row}");
    }
}

#[test]
fn a_connection_whose_peer_sent_close_notify_behind_a_reply_serves_no_later_send() {
    let server = kept_tls(Duration::ZERO, move |nth| match nth {
        0 => vec![framed(b"{\"own\":1}"), CLOSE_NOTIFY],
        _ => vec![framed(b"{\"own\":2}")],
    });
    let wire = anchored();
    let began = Instant::now();
    let sends = [server.try_send(&wire), server.try_send(&wire)];
    assert!(
        began.elapsed() < IDLE_AGE,
        "premise: the second send began inside the idle age"
    );
    let bodies = sends.map(|sent| sent.map(|reply| String::from_utf8(reply.body).unwrap()));
    let expected = ["{\"own\":1}", "{\"own\":2}"].map(|body| Ok(body.to_owned()));
    assert_eq!(bodies, expected);
    assert_eq!(server.counts_once_each_thread_ended(wire), (2, 2));
}

/// A TLS 1.2 peer writes a HelloRequest behind its reply, in one flight.
/// rustls has a pending `no_renegotiation` alert when the pool checks the
/// connection. The check closes the connection while rustls still holds
/// the alert: the peer reads end-of-stream with 0 bytes behind the
/// request, and the next send opens a second connection.
#[test]
fn a_connection_whose_tls_layer_owes_a_write_closes_with_the_write_unsent() {
    use rustls::crypto::cipher::{OutboundChunks, OutboundPlainMessage};
    use rustls::{ConnectionTrafficSecrets, ContentType, ProtocolVersion, SupportedCipherSuite};
    let tls12 = CryptoProvider {
        cipher_suites: vec![
            rustls::crypto::ring::cipher_suite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
        ],
        ..ring()
    };
    let mut extracting = Arc::unwrap_or_clone(tls_config(&UNTRUSTED_CERTIFICATE, tls12));
    extracting.enable_secret_extraction = true;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let peer = thread::spawn(move || {
        let mut stream = accept_one(&listener).unwrap();
        let mut session = rustls::ServerConnection::new(Arc::new(extracting)).unwrap();
        assert!(read_request(&mut session, &mut stream));
        session.writer().write_all(&framed(b"{\"own\":1}")).unwrap();
        let mut flight = Vec::new();
        while session.wants_write() {
            session.write_tls(&mut flight).unwrap();
        }
        let Some(SupportedCipherSuite::Tls12(suite)) = session.negotiated_cipher_suite() else {
            panic!("the session is TLS 1.2");
        };
        let (sequence, secrets) = session.dangerous_extract_secrets().unwrap().tx;
        let ConnectionTrafficSecrets::Aes256Gcm { key, iv } = secrets else {
            panic!("the suite is AES-256-GCM");
        };
        let (salt, explicit) = iv.as_ref().split_at(4);
        let hello_request = OutboundPlainMessage {
            typ: ContentType::Handshake,
            version: ProtocolVersion::TLSv1_2,
            payload: OutboundChunks::Single(&[0; 4]),
        };
        let mut encrypter = suite.aead_alg.encrypter(key, salt, explicit);
        let record = encrypter.encrypt(hello_request, sequence).unwrap();
        flight.extend(record.encode());
        stream.write_all(&flight).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut behind = Vec::new();
        let ended = stream
            .read_to_end(&mut behind)
            .map_err(|error| error.kind());
        if let Some(second) = accept_one(&listener) {
            let script = move |_| vec![framed(b"{\"own\":2}")];
            let requests = AtomicUsize::new(0);
            keep_tls(
                second,
                untrusted_config(),
                Duration::ZERO,
                &script,
                &requests,
            );
        }
        (ended, behind.len())
    });
    let server = KeptTls {
        address,
        counts: Arc::default(),
    };
    let wire = anchored();
    let sends = [server.try_send(&wire), server.try_send(&wire)];
    drop(wire);
    assert_eq!(peer.join().unwrap(), (Ok(0), 0));
    let bodies = sends.map(|sent| sent.map(|reply| String::from_utf8(reply.body).unwrap()));
    let expected = ["{\"own\":1}", "{\"own\":2}"].map(|body| Ok(body.to_owned()));
    assert_eq!(bodies, expected);
}

const SWITCHING: &str =
    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: h2c\r\nConnection: Upgrade\r\n\r\n";

/// Each row pairs an interim response with whether the server writes the
/// first request's `200` behind it or keeps the socket quiet.
const INTERIMS: [(&str, bool); 4] = [
    ("HTTP/1.1 100 Continue\r\n\r\n", true),
    (
        "HTTP/1.1 103 Early Hints\r\nLink: </a>; rel=preload\r\n\r\n",
        true,
    ),
    (SWITCHING, true),
    (SWITCHING, false),
];

fn behind_an_interim(interim: &'static str, followed: bool, nth: usize) -> Vec<Vec<u8>> {
    match (nth, followed) {
        (0, true) => vec![interim.as_bytes().to_vec(), framed(b"{\"own\":1}")],
        (0, false) => vec![interim.as_bytes().to_vec()],
        _ => vec![framed(b"{\"own\":2}")],
    }
}

fn reads_its_own(row: &str, sends: [Result<Reply, Lost>; 2], connections: usize) {
    let own = |body: &[u8]| Reply {
        status: 200,
        body: body.to_vec(),
    };
    let (first, expected) = if row.starts_with(SWITCHING) {
        let switched = Reply {
            status: 101,
            body: Vec::new(),
        };
        (switched, 2)
    } else {
        (own(b"{\"own\":1}"), 1)
    };
    assert_eq!(sends, [Ok(first), Ok(own(b"{\"own\":2}"))], "{row}");
    assert_eq!(connections, expected, "{row}");
}

/// After `100` or `103` the first send returns its request's `200`, and
/// both sends use one connection. The first send returns `101` whether
/// the server follows it with that `200` or keeps the socket quiet, and
/// the second send reads its own reply on a second connection.
#[test]
fn a_status_below_200_ahead_of_a_reply_leaves_each_send_its_own_reply() {
    const GAP: Duration = Duration::from_millis(50);
    for (interim, followed) in INTERIMS {
        let row = format!("{interim}followed by the 200: {followed}");
        let count = AtomicUsize::new(0);
        let server = serve(move |_| {
            let nth = count.fetch_add(1, Ordering::SeqCst);
            Answer::Apart(behind_an_interim(interim, followed, nth), GAP)
        });
        let wire = Https::plain();
        let send = || send_to(&wire, &server.host(), Duration::from_secs(1)).0;
        let sends = [send(), send()];
        reads_its_own(&row, sends, server.served.connections());

        let server = kept_tls(GAP, move |nth| behind_an_interim(interim, followed, nth));
        let wire = anchored();
        let sends = [server.try_send(&wire), server.try_send(&wire)];
        reads_its_own(&row, sends, server.counts().0);
    }
}

/// The server answers a request only once four requests wait at it together, so four requests sent in order end
/// at their deadline with no reply. `send_all` gets each of its four requests a reply, at the request's own
/// position, over four connections, and a second call reuses those four.
#[test]
fn the_requests_of_one_call_are_out_together_and_keep_their_positions() {
    let together = Arc::new(std::sync::Barrier::new(4));
    let server = serve(move |head| {
        together.wait();
        let nth = crate::loopback::header(head, "x-nth").unwrap_or("none");
        Answer::Keep(framed(nth.as_bytes()))
    });
    let host = server.host();
    let headers: Vec<Vec<(String, String)>> = (0..4)
        .map(|nth| {
            vec![
                ("host".to_owned(), host.clone()),
                ("x-nth".to_owned(), nth.to_string()),
            ]
        })
        .collect();
    let requests: Vec<Request<'_>> = headers
        .iter()
        .map(|headers| Request {
            host: &host,
            headers,
            body: b"{}",
            body_cap: CAP,
        })
        .collect();
    let wire = Https::plain();
    for round in 1..=2 {
        let replies = wire.send_all(&requests, Instant::now() + Duration::from_secs(5));
        let bodies: Vec<Vec<u8>> = replies
            .into_iter()
            .map(|reply| reply.map(|reply| reply.body).unwrap_or_default())
            .collect();
        assert_eq!(bodies, [b"0", b"1", b"2", b"3"].map(|body| body.to_vec()));
        assert_eq!(
            (server.served.connections(), server.served.requests()),
            (4, 4 * round)
        );
    }
}

static CALL_LOOKUPS: AtomicUsize = AtomicUsize::new(0);
static CALL_SERVER: OnceLock<SocketAddr> = OnceLock::new();

fn call_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    CALL_LOOKUPS.fetch_add(1, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(50));
    Ok(vec![*CALL_SERVER.get().expect("the server's address")])
}

fn numbered(host: &str, count: usize) -> Vec<Vec<(String, String)>> {
    (0..count)
        .map(|nth| {
            vec![
                ("host".to_owned(), host.to_owned()),
                ("x-nth".to_owned(), nth.to_string()),
            ]
        })
        .collect()
}

fn requests<'r>(host: &'r str, headers: &'r [Vec<(String, String)>]) -> Vec<Request<'r>> {
    headers
        .iter()
        .map(|headers| Request {
            host,
            headers,
            body: b"{}",
            body_cap: CAP,
        })
        .collect()
}

fn echo() -> crate::loopback::Server {
    serve(|head| {
        let nth = crate::loopback::header(head, "x-nth").unwrap_or("none");
        Answer::Keep(framed(nth.as_bytes()))
    })
}

#[test]
fn one_lookup_serves_the_sixteen_requests_of_a_call() {
    let server = echo();
    CALL_SERVER.set(server.address).unwrap();
    let host = "call.invalid:80";
    let headers = numbered(host, 16);
    let requests = requests(host, &headers);
    let wire = Https::resolving(call_lookup);
    for round in 1..=2 {
        let replies = wire.send_all(&requests, Instant::now() + Duration::from_secs(5));
        let bodies: Vec<Vec<u8>> = replies
            .into_iter()
            .map(|reply| reply.map(|reply| reply.body).unwrap_or_default())
            .collect();
        let numbers: Vec<Vec<u8>> = (0..16).map(|nth| nth.to_string().into_bytes()).collect();
        assert_eq!(bodies, numbers, "call {round}");
        assert_eq!(CALL_LOOKUPS.load(Ordering::SeqCst), 1, "call {round}");
        assert_eq!(server.served.requests(), 16 * round);
    }
}

#[test]
fn a_call_of_sixty_four_requests_is_out_together_and_a_second_call_opens_no_connection() {
    const OUT: usize = 64;
    let together = Arc::new(std::sync::Barrier::new(OUT));
    let server = serve(move |head| {
        together.wait();
        let nth = crate::loopback::header(head, "x-nth").unwrap_or("none");
        Answer::Keep(framed(nth.as_bytes()))
    });
    let host = server.host();
    let headers = numbered(&host, OUT);
    let requests = requests(&host, &headers);
    let wire = Https::plain();
    for round in 1..=2 {
        let replies = wire.send_all(&requests, Instant::now() + Duration::from_secs(5));
        let bodies: Vec<Vec<u8>> = replies
            .into_iter()
            .map(|reply| reply.map(|reply| reply.body).unwrap_or_default())
            .collect();
        let numbers: Vec<Vec<u8>> = (0..OUT).map(|nth| nth.to_string().into_bytes()).collect();
        assert_eq!(bodies, numbers, "call {round}");
        assert_eq!(
            (server.served.connections(), server.served.requests()),
            (OUT, OUT * round),
            "call {round}"
        );
    }
}

#[test]
fn a_request_whose_thread_cannot_start_reads_as_not_sent() {
    use kept_threads::starts::without_room_for_a_stack;
    let name = "wire::tests::a_request_whose_thread_cannot_start_reads_as_not_sent";
    if !kept_threads::child::enters(name, Duration::from_secs(60)) {
        return;
    }
    let server = echo();
    let host = server.host();
    let headers = numbered(&host, 3);
    let requests = requests(&host, &headers);
    let wire = Https::plain();
    let warm = wire.send(&requests[0], Instant::now() + Duration::from_secs(5));
    assert_eq!(warm.map(|reply| reply.body), Ok(b"0".to_vec()));
    let deadline = Instant::now() + Duration::from_secs(5);
    let sent = without_room_for_a_stack(|| wire.send_all(&requests, deadline));
    let unsent = Err(Lost {
        at: LostAt::Connect,
        step: None,
        kind: io::ErrorKind::WouldBlock,
    });
    let bodies: Vec<_> = sent
        .into_iter()
        .map(|reply| reply.map(|reply| reply.body))
        .collect();
    assert_eq!(bodies, [Ok(b"0".to_vec()), unsent.clone(), unsent]);
    assert_eq!(server.served.requests(), 2);
}

#[test]
fn a_call_whose_deadline_has_passed_opens_no_connection() {
    let server = echo();
    let host = server.host();
    let headers = numbered(&host, 3);
    let requests = requests(&host, &headers);
    let sent = Https::plain().send_all(&requests, Instant::now());
    let late = Lost {
        at: LostAt::Connect,
        step: None,
        kind: io::ErrorKind::TimedOut,
    };
    assert_eq!(sent, vec![Err(late); 3]);
    assert_eq!(server.served.connections(), 0);
}

#[test]
fn a_host_whose_lookup_fails_loses_its_own_request_of_a_call_alone() {
    let server = echo();
    let reachable = server.host();
    let unresolved = "failing.invalid:80".to_owned();
    let headers = [numbered(&reachable, 1), numbered(&unresolved, 1)].concat();
    let requests = [
        requests(&reachable, &headers[..1]),
        requests(&unresolved, &headers[1..]),
    ]
    .concat();
    let wire = Https::resolving(failed_lookup);
    let sent = wire.send_all(&requests, Instant::now() + Duration::from_secs(5));
    let read: Vec<_> = sent
        .into_iter()
        .map(|reply| {
            reply
                .map(|reply| reply.body)
                .map_err(|lost| (lost.at, lost.step))
        })
        .collect();
    assert_eq!(
        read,
        [
            Ok(b"0".to_vec()),
            Err((LostAt::Connect, Some(Step::Lookup)))
        ]
    );
    assert_eq!(server.served.requests(), 1);
}

#[test]
fn a_call_to_a_host_with_no_address_is_not_sent() {
    let host = "empty.invalid:80";
    let headers = numbered(host, 3);
    let requests = requests(host, &headers);
    let wire = Https::resolving(empty_lookup);
    let sent = wire.send_all(&requests, Instant::now() + Duration::from_secs(5));
    let unfound = Lost {
        at: LostAt::Connect,
        step: Some(Step::Lookup),
        kind: io::ErrorKind::NotFound,
    };
    assert_eq!(sent, vec![Err(unfound); 3]);
}

#[test]
fn a_led_call_ends_its_last_request_at_the_lead_and_holds_each_other_to_the_deadline() {
    let late = Duration::from_millis(400);
    let server = serve(move |head| match crate::loopback::header(head, "x-nth") {
        Some("1") => silent(Duration::from_secs(2)),
        _ => Answer::Apart(
            vec![
                b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n".to_vec(),
                b"0".to_vec(),
            ],
            late,
        ),
    });
    let host = server.host();
    let headers = numbered(&host, 2);
    let requests = requests(&host, &headers);
    let start = Instant::now();
    let lead = Duration::from_millis(250);
    let sent = Https::plain().send_led(&requests, start + Duration::from_secs(1), start + lead);
    let elapsed = start.elapsed();
    let silent = Lost {
        at: LostAt::Exchange,
        step: None,
        kind: io::ErrorKind::TimedOut,
    };
    let answered = Reply {
        status: 200,
        body: b"0".to_vec(),
    };
    assert_eq!(sent, [Ok(answered), Err(silent)]);
    assert!(
        elapsed >= late && elapsed < Duration::from_millis(900),
        "the call returned at {elapsed:?}: behind the reply of 400 ms, ahead of the deadline of 1 s"
    );
    assert_eq!(server.served.await_requests(2), 2);
}

struct Limits(Mutex<Vec<Instant>>);

impl Wire for Limits {
    fn send(&self, _: &Request<'_>, deadline: Instant) -> Result<Reply, Lost> {
        self.0.lock().unwrap().push(deadline);
        Ok(Reply {
            status: 200,
            body: Vec::new(),
        })
    }
}

#[test]
fn a_wire_with_no_led_call_of_its_own_gives_the_lead_to_its_last_request_alone() {
    let wire = Limits(Mutex::new(Vec::new()));
    let host = "plain.invalid:80";
    let headers = numbered(host, 3);
    let requests = requests(host, &headers);
    let deadline = Instant::now() + Duration::from_secs(1);
    let lead = deadline - Duration::from_millis(750);
    assert_eq!(wire.send_led(&requests, deadline, lead).len(), 3);
    assert_eq!(*wire.0.lock().unwrap(), [deadline, deadline, lead]);
    assert!(wire.send_led(&[], deadline, lead).is_empty());
}
