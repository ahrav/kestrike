//! `Role` tests refresh credentials from a loopback IMDSv2 double under a
//! manual clock and count the metadata and service requests.

use std::cell::Cell;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use super::{REFRESH_SPACING, Role, is_role_name};
use crate::client::{Client, Stage};
use crate::loopback::{
    Answer, Counting, Credentials, DOCUMENT_PATH, LISTING_PATH, Manual, Server, TOKEN_PATH,
    accept_one, call, client, document, header, held_metadata, imds, metadata, origin, refused,
    reply, serve, silent, slow_metadata,
};
use crate::wire::Https;
use kept_threads::Workers;
use kept_threads::child;
use kept_threads::detaches::{detaches, process_detaches};
use kept_threads::wait::eventually;

const MINUTE: Duration = Duration::from_secs(60);

/// The tests use an independent 500 ms expectation to detect changes to
/// `REFRESH_WAIT`.
const WAIT: Duration = Duration::from_millis(500);

#[test]
fn the_refresh_wait_is_500_ms() {
    assert_eq!(super::REFRESH_WAIT, WAIT);
}

/// The tests use an independent count of two to detect changes to
/// `REFRESHERS`.
#[test]
fn a_role_keeps_two_refresh_helpers() {
    assert_eq!(super::REFRESHERS, 2);
}

#[test]
fn an_optional_refresh_waits_half_the_time_left_and_a_needed_one_all_of_it() {
    use super::refresh_wait;
    let ms = Duration::from_millis;
    assert_eq!(refresh_wait(ms(400), true), ms(200));
    assert_eq!(refresh_wait(ms(400), false), ms(400));
    assert_eq!(refresh_wait(ms(2000), true), WAIT);
    assert_eq!(refresh_wait(ms(2000), false), WAIT);
    assert_eq!(refresh_wait(Duration::ZERO, false), Duration::ZERO);
}

#[test]
fn collecting_a_helper_tells_a_timeout_from_a_helper_that_ended() {
    use super::collect;
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let cutoff = Instant::now() + Duration::from_millis(20);
    assert!(collect(&receiver, cutoff).is_none());
    drop(sender);
    let ended = collect(&receiver, cutoff).expect("a helper that ended is an answer");
    assert_eq!(ended.unwrap_err(), ErrorKind::Other);
}

#[test]
fn a_refresh_whose_cutoff_has_passed_connects_to_nothing() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let limits = kestrike::bind::Limits {
        io: WAIT,
        total: WAIT,
        bytes: kestrike::bind::LIMITS.bytes,
    };
    let read = super::read(listener.local_addr().unwrap(), limits, Instant::now());
    assert_eq!(read.unwrap_err(), ErrorKind::TimedOut);
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

/// The token reply arrives 250 ms into a request whose own envelope is
/// `WAIT`, so the session opens after the 100 ms cutoff, and the refresh
/// ends there with the listing unrequested.
#[test]
fn a_session_opened_after_the_cutoff_requests_no_listing() {
    let server = imds(|path| {
        if path == TOKEN_PATH {
            thread::sleep(Duration::from_millis(250));
        }
        Answer::Reply(match path {
            TOKEN_PATH => reply("200 OK", b"token"),
            LISTING_PATH => reply("200 OK", b"cache-role"),
            _ => reply(
                "200 OK",
                document("AKIDLATE", origin() + 60 * MINUTE).as_bytes(),
            ),
        })
    });
    let limits = kestrike::bind::Limits {
        io: WAIT,
        total: WAIT,
        bytes: kestrike::bind::LIMITS.bytes,
    };
    let cutoff = Instant::now() + Duration::from_millis(100);
    let read = super::read(server.address, limits, cutoff);
    assert_eq!(read.unwrap_err(), ErrorKind::TimedOut);
    thread::sleep(Duration::from_millis(100));
    let heads = server.served.heads();
    assert_eq!(heads.len(), 1, "{heads:?}");
}

#[test]
fn the_instance_role_reads_the_instance_metadata_address() {
    assert_eq!(
        Role::instance().endpoint,
        "169.254.169.254:80".parse().unwrap()
    );
}

struct Rig {
    credentials: Arc<Mutex<Credentials>>,
    metadata: Server,
    service: Server,
    silent: Arc<Mutex<bool>>,
    clock: Manual,
    sends: Rc<Cell<usize>>,
    client: Client<Counting<Https>, Manual>,
}

impl Rig {
    fn new(key: &'static str, expiry: SystemTime, deadline: Duration) -> Self {
        let credentials = Arc::new(Mutex::new(Credentials::Serve { key, expiry }));
        Self::over(
            Arc::clone(&credentials),
            metadata(credentials),
            Manual::at(origin()),
            deadline,
        )
    }

    fn over(
        credentials: Arc<Mutex<Credentials>>,
        metadata: Server,
        clock: Manual,
        deadline: Duration,
    ) -> Self {
        let silenced = Arc::new(Mutex::new(false));
        let quiet = Arc::clone(&silenced);
        let service = serve(move |_| {
            if *quiet.lock().unwrap() {
                silent(Duration::from_secs(2))
            } else {
                Answer::Reply(reply("200 OK", b"{}"))
            }
        });
        let wire = Counting::new(Https::plain());
        let sends = Rc::clone(&wire.sends);
        let client = client(
            wire,
            service.host(),
            metadata.address,
            clock.clone(),
            deadline,
        );
        Self {
            credentials,
            metadata,
            service,
            silent: silenced,
            clock,
            sends,
            client,
        }
    }

    fn serve(&self, credentials: Credentials) {
        *self.credentials.lock().unwrap() = credentials;
    }

    fn header(&self, request: usize, name: &str) -> String {
        let head = &self.service.served.heads()[request];
        header(head, name).unwrap().to_owned()
    }

    fn signer(&self, request: usize) -> String {
        let authorization = self.header(request, "authorization");
        let credential = authorization
            .split("Credential=")
            .nth(1)
            .unwrap()
            .split('/')
            .next()
            .unwrap();
        credential.to_owned()
    }
}

#[test]
fn credentials_with_more_than_the_margin_left_make_no_metadata_request() {
    let mut rig = Rig::new("AKIDFRESH", origin() + 60 * MINUTE, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 3);
    rig.clock.set(origin() + 49 * MINUTE);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 3);
    assert_eq!(rig.service.served.requests(), 2);
}

#[test]
fn credentials_near_expiry_refresh_once_before_the_send() {
    let mut rig = Rig::new("AKIDOLD", origin() + 15 * MINUTE, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    rig.serve(Credentials::Serve {
        key: "AKIDNEW",
        expiry: origin() + 60 * MINUTE,
    });
    rig.clock.set(origin() + 6 * MINUTE);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 6);
    assert_eq!(rig.signer(1), "AKIDNEW");
    assert_eq!(rig.header(1, "x-amz-security-token"), "token-AKIDNEW");
    let sessions: Vec<Option<String>> = rig
        .metadata
        .served
        .heads()
        .iter()
        .map(|head| header(head, "x-aws-ec2-metadata-token").map(str::to_owned))
        .collect();
    let token = |name: &str| Some(name.to_owned());
    assert_eq!(
        sessions,
        [
            None,
            token("token-1"),
            token("token-1"),
            None,
            token("token-2"),
            token("token-2")
        ]
    );
}

/// The metadata service serves credentials with five minutes left, as it
/// can while it rotates them. The first call adopts them and sends, and
/// a call `REFRESH_SPACING` later refreshes again.
#[test]
fn a_first_call_adopts_credentials_with_less_than_the_margin_left() {
    let mut rig = Rig::new("AKIDLATE", origin() + 5 * MINUTE, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 3);
    assert_eq!(rig.signer(0), "AKIDLATE");
    rig.clock.set(origin() + REFRESH_SPACING);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 6);
    assert_eq!(rig.service.served.requests(), 2);
}

/// The first refresh starts the `REFRESH_SPACING` interval. Calls within
/// the interval sign with the held credentials. The call at the spacing
/// refreshes, and so does a call dated before that refresh's start.
#[test]
fn a_role_inside_the_margin_refreshes_once_per_spacing() {
    let mut rig = Rig::new("AKIDLATE", origin() + 5 * MINUTE, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 3);
    let inside = [
        Duration::ZERO,
        Duration::from_secs(1),
        REFRESH_SPACING - Duration::from_nanos(1),
    ];
    for (sent, step) in inside.into_iter().enumerate() {
        rig.clock.set(origin() + step);
        rig.client.send(&call()).unwrap();
        assert_eq!(rig.metadata.served.requests(), 3, "{step:?}");
        assert_eq!(rig.signer(sent + 1), "AKIDLATE");
    }
    rig.clock.set(origin() + REFRESH_SPACING);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 6);
    rig.clock.set(origin() + Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 9);
    assert_eq!(rig.service.served.requests(), 6);
}

#[test]
fn a_call_with_no_time_left_starts_no_spacing_interval() {
    let server = metadata(Arc::new(Mutex::new(Credentials::Serve {
        key: "AKIDFRESH",
        expiry: origin() + 60 * MINUTE,
    })));
    let clock = Manual::at(origin());
    let held = crate::sign::Keys {
        access_key_id: "AKIDHELD".to_owned(),
        secret_access_key: "held-secret".to_owned(),
        session_token: None,
    };
    let mut role = Role::holding(held, origin() + 5 * MINUTE, server.address);
    let (keys, _) = role.keys(&clock, Instant::now()).unwrap();
    assert_eq!(keys.access_key_id, "AKIDHELD");
    assert_eq!(server.served.requests(), 0);
    let later = Instant::now() + Duration::from_secs(5);
    let (keys, _) = role.keys(&clock, later).unwrap();
    assert_eq!(server.served.requests(), 3);
    assert_eq!(keys.access_key_id, "AKIDFRESH");
}

#[test]
fn each_call_refreshes_at_most_once() {
    let mut rig = Rig::new("AKIDSHORT", origin() + 12 * MINUTE, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    rig.clock.set(origin() + 5 * MINUTE);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 6);
    rig.clock.set(origin() + 5 * MINUTE + REFRESH_SPACING);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 9);
    assert_eq!(rig.service.served.requests(), 3);
}

#[test]
fn a_failed_refresh_keeps_unexpired_credentials_in_use() {
    let mut rig = Rig::new("AKIDOLD", origin() + 15 * MINUTE, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    rig.serve(Credentials::Fail);
    rig.clock.set(origin() + 10 * MINUTE);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 4);
    assert_eq!(rig.signer(1), "AKIDOLD");
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 4);
    assert_eq!(rig.signer(2), "AKIDOLD");
    rig.clock.set(origin() + 10 * MINUTE + REFRESH_SPACING);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 5);
    assert_eq!(rig.signer(3), "AKIDOLD");
}

#[test]
fn a_failed_refresh_with_expired_credentials_sends_nothing() {
    let mut rig = Rig::new("AKIDOLD", origin() + 15 * MINUTE, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    rig.serve(Credentials::Fail);
    rig.clock.set(origin() + 15 * MINUTE);
    let fault = rig.client.send(&call()).unwrap_err();
    assert_eq!(
        (fault.action, fault.stage, fault.kind),
        ("GetItem", Stage::Credentials, ErrorKind::InvalidData)
    );
    rig.clock.set(origin() + 6 * MINUTE);
    let fault = rig.client.send(&call()).unwrap_err();
    assert_eq!(fault.stage, Stage::Credentials);
    assert_eq!(rig.sends.get(), 1);
    assert_eq!(rig.service.served.connections(), 1);
}

#[test]
fn credentials_that_expire_during_a_failed_refresh_send_nothing() {
    let expiry = origin() + 15 * MINUTE;
    for (advance, sent) in [(true, false), (false, true)] {
        let credentials = Arc::new(Mutex::new(Credentials::Serve {
            key: "AKIDOLD",
            expiry,
        }));
        let clock = Manual::at(origin());
        let moved = clock.clone();
        let current = Arc::clone(&credentials);
        let server = imds(move |path| {
            let current = current.lock().unwrap().clone();
            match (current, path) {
                (Credentials::Serve { .. }, TOKEN_PATH) => Answer::Reply(reply("200 OK", b"token")),
                (Credentials::Serve { .. }, LISTING_PATH) => {
                    Answer::Reply(reply("200 OK", b"cache-role"))
                }
                (Credentials::Serve { key, expiry }, _) => {
                    Answer::Reply(reply("200 OK", document(key, expiry).as_bytes()))
                }
                _ => {
                    if advance {
                        moved.set(expiry);
                    }
                    Answer::Reply(reply("500 Internal Server Error", b""))
                }
            }
        });
        let mut rig = Rig::over(credentials, server, clock, Duration::from_secs(1));
        rig.client.send(&call()).unwrap();
        rig.serve(Credentials::Fail);
        rig.clock.set(expiry - Duration::from_secs(1));
        let outcome = rig.client.send(&call());
        assert_eq!(outcome.is_ok(), sent, "{outcome:?}");
        if !sent {
            assert_eq!(outcome.unwrap_err().stage, Stage::Credentials);
        }
        let sends = if sent { 2 } else { 1 };
        assert_eq!(rig.sends.get(), sends);
        assert_eq!(rig.service.served.requests(), sends);
    }
}

/// The first failed refresh moves the clock to the expiry, so the reading
/// after it finds the held credentials expired and drops them. The clock
/// then steps back to before the expiry, and the next call, whose refresh
/// also fails, has no credentials to fall back to.
#[test]
fn credentials_dropped_after_a_failed_refresh_stay_dropped_when_the_clock_steps_back() {
    let expiry = origin() + 15 * MINUTE;
    let credentials = Arc::new(Mutex::new(Credentials::Serve {
        key: "AKIDOLD",
        expiry,
    }));
    let clock = Manual::at(origin());
    let moved = clock.clone();
    let advance = AtomicBool::new(true);
    let current = Arc::clone(&credentials);
    let server = imds(move |path| match (current.lock().unwrap().clone(), path) {
        (Credentials::Serve { .. }, TOKEN_PATH) => Answer::Reply(reply("200 OK", b"token")),
        (Credentials::Serve { .. }, LISTING_PATH) => Answer::Reply(reply("200 OK", b"cache-role")),
        (Credentials::Serve { key, expiry }, _) => {
            Answer::Reply(reply("200 OK", document(key, expiry).as_bytes()))
        }
        _ => {
            if advance.swap(false, Ordering::SeqCst) {
                moved.set(expiry);
            }
            Answer::Reply(reply("500 Internal Server Error", b""))
        }
    });
    let mut rig = Rig::over(credentials, server, clock, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    rig.serve(Credentials::Fail);
    rig.clock.set(expiry - Duration::from_secs(1));
    let fault = rig.client.send(&call()).unwrap_err();
    assert_eq!(fault.stage, Stage::Credentials);
    rig.clock.set(expiry - Duration::from_secs(2));
    let fault = rig.client.send(&call()).unwrap_err();
    assert_eq!(fault.stage, Stage::Credentials);
    assert_eq!(rig.sends.get(), 1);
    assert_eq!(rig.service.served.requests(), 1);
}

#[test]
fn the_signature_is_dated_by_the_reading_that_checked_the_credentials() {
    let expiry = origin() + 15 * MINUTE;
    let mut rig = Rig::new("AKIDOLD", expiry, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    rig.serve(Credentials::Fail);
    rig.clock.set(expiry - Duration::from_secs(2));
    rig.clock.step(Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.header(1, "x-amz-date"), "20260101T001459Z");
}

#[test]
fn a_fetched_document_expired_by_the_reading_after_the_refresh_sends_nothing() {
    let mut rig = Rig::new(
        "AKIDBRIEF",
        origin() + Duration::from_secs(1),
        Duration::from_secs(1),
    );
    rig.clock.step(Duration::from_secs(1));
    let fault = rig.client.send(&call()).unwrap_err();
    assert_eq!(
        (fault.stage, fault.kind),
        (Stage::Credentials, ErrorKind::InvalidData)
    );
    assert_eq!(rig.sends.get(), 0);
}

#[test]
fn a_backward_step_during_a_failed_refresh_leaves_expired_credentials_refused() {
    let expiry = origin() + 15 * MINUTE;
    let credentials = Arc::new(Mutex::new(Credentials::Serve {
        key: "AKIDOLD",
        expiry,
    }));
    let clock = Manual::at(origin());
    let moved = clock.clone();
    let current = Arc::clone(&credentials);
    let server = imds(move |path| match (current.lock().unwrap().clone(), path) {
        (Credentials::Serve { .. }, TOKEN_PATH) => Answer::Reply(reply("200 OK", b"token")),
        (Credentials::Serve { .. }, LISTING_PATH) => Answer::Reply(reply("200 OK", b"cache-role")),
        (Credentials::Serve { key, expiry }, _) => {
            Answer::Reply(reply("200 OK", document(key, expiry).as_bytes()))
        }
        _ => {
            moved.set(expiry - Duration::from_secs(1));
            Answer::Reply(reply("500 Internal Server Error", b""))
        }
    });
    let mut rig = Rig::over(credentials, server, clock, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    rig.serve(Credentials::Fail);
    rig.clock.set(expiry);
    let fault = rig.client.send(&call()).unwrap_err();
    assert_eq!(
        (fault.stage, fault.kind),
        (Stage::Credentials, ErrorKind::InvalidData)
    );
    assert_eq!(rig.sends.get(), 1);
    assert_eq!(rig.service.served.requests(), 1);
}

#[test]
fn a_first_call_whose_refresh_fails_sends_nothing() {
    let mut rig = Rig::new("AKIDNONE", origin(), Duration::from_secs(1));
    rig.serve(Credentials::Fail);
    let fault = rig.client.send(&call()).unwrap_err();
    assert_eq!(fault.stage, Stage::Credentials);
    assert_eq!(rig.sends.get(), 0);
    assert_eq!(rig.service.served.connections(), 0);
}

#[test]
fn a_silent_metadata_service_ends_the_refresh_within_its_wait() {
    let mut rig = Rig::new("AKIDNONE", origin(), Duration::from_secs(10));
    rig.serve(Credentials::Silent);
    let start = Instant::now();
    let fault = rig.client.send(&call()).unwrap_err();
    let elapsed = start.elapsed();
    assert_eq!(
        (fault.stage, fault.kind),
        (Stage::Credentials, ErrorKind::TimedOut)
    );
    assert!(elapsed >= WAIT, "{elapsed:?}");
    assert!(elapsed < WAIT + Duration::from_millis(400), "{elapsed:?}");
    assert!(fault.elapsed <= elapsed);
    assert_eq!(rig.sends.get(), 0);
}

#[test]
fn credentials_with_exactly_the_margin_left_make_no_metadata_request() {
    let mut rig = Rig::new("AKIDEDGE", origin() + 20 * MINUTE, Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    rig.clock.set(origin() + 10 * MINUTE);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 3);
    rig.clock
        .set(origin() + 10 * MINUTE + Duration::from_secs(1));
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.requests(), 6);
}

#[test]
fn a_stalled_document_request_ends_the_refresh_within_its_wait() {
    let mut rig = Rig::new("AKIDNONE", origin(), Duration::from_secs(10));
    rig.serve(Credentials::StallDocument);
    let start = Instant::now();
    let fault = rig.client.send(&call()).unwrap_err();
    let elapsed = start.elapsed();
    assert_eq!(
        (fault.stage, fault.kind),
        (Stage::Credentials, ErrorKind::TimedOut)
    );
    assert_eq!(rig.metadata.served.requests(), 3);
    assert!(elapsed >= WAIT, "{elapsed:?}");
    assert!(elapsed < WAIT + Duration::from_millis(400), "{elapsed:?}");
    assert_eq!(rig.sends.get(), 0);
}

/// `slow_refresh` makes a first call against a metadata service that
/// answers the token, listing and document requests after `delays`, in
/// that order, and returns the time the failed call took.
fn slow_refresh(deadline: Duration, delays: [Duration; 3]) -> (Rig, Duration) {
    let mut rig = slow_rig(deadline, delays);
    let start = Instant::now();
    let fault = rig.client.send(&call()).unwrap_err();
    let elapsed = start.elapsed();
    assert_eq!(
        (fault.stage, fault.kind),
        (Stage::Credentials, ErrorKind::TimedOut)
    );
    assert_eq!(rig.sends.get(), 0);
    (rig, elapsed)
}

fn slow_rig(deadline: Duration, delays: [Duration; 3]) -> Rig {
    let credentials = Arc::new(Mutex::new(Credentials::Fail));
    let server = slow_metadata(delays);
    Rig::over(credentials, server, Manual::at(origin()), deadline)
}

/// The wait of a call that a case ends while the metadata service holds
/// an answer of its refresh. The held request runs under `REFRESH_WAIT`,
/// ten times this wait, so the case releases the answer well inside the
/// request's own bound.
const BRIEF: Duration = Duration::from_millis(50);

/// A rig over `held_metadata(held)`, with the sender that releases each
/// held answer.
fn held_rig(held: &'static str, deadline: Duration) -> (Rig, Sender<()>) {
    let credentials = Arc::new(Mutex::new(Credentials::Fail));
    let (server, release) = held_metadata(held);
    let rig = Rig::over(credentials, server, Manual::at(origin()), deadline);
    (rig, release)
}

/// The metadata service holds the listing until the call has ended at its
/// wait. The helper then reads the listing and requests the document: a
/// refresh starts its requests by its own bound, whatever the wait of the
/// call that began it.
#[test]
fn a_refresh_of_slow_requests_ends_its_call_at_the_wait_and_then_requests_the_document() {
    let (mut rig, release) = held_rig(LISTING_PATH, Duration::from_secs(10));
    let ended = rig.client.send_until(&call(), Instant::now() + BRIEF);
    release.send(()).unwrap();
    let fault = ended.unwrap_err();
    assert_eq!(
        (fault.stage, fault.kind),
        (Stage::Credentials, ErrorKind::TimedOut)
    );
    assert_eq!(rig.metadata.served.await_requests(3), 3);
    let heads = rig.metadata.served.heads();
    assert!(heads[2].contains(DOCUMENT_PATH), "{heads:?}");
    assert_eq!(rig.service.served.connections(), 0);
}

/// Each metadata request takes 400 ms, so the listing request starts
/// before the 500 ms wait ends and is still in flight when it does. The
/// call ends at the wait and leaves the helper to finish alone.
#[test]
fn a_refresh_request_in_flight_at_the_end_of_the_wait_does_not_hold_the_call() {
    let (rig, elapsed) = slow_refresh(Duration::from_secs(10), [Duration::from_millis(400); 3]);
    assert!(elapsed >= WAIT, "{elapsed:?}");
    assert!(elapsed < WAIT + Duration::from_millis(250), "{elapsed:?}");
    assert_eq!(rig.service.served.connections(), 0);
}

/// In the first pass the metadata service answers the document as it is
/// asked, the refresh ends inside the first call's wait, and no call is
/// lost. In the second it holds the document until the first call has
/// ended at its wait and the service has read that call's three requests,
/// and answers the held one: the first call is lost alone, and the
/// credentials of its refresh serve every later call with no further
/// metadata request.
#[test]
fn a_refresh_that_outlasts_its_calls_wait_serves_every_later_call() {
    for (outlasts, answered) in [(false, 12), (true, 11)] {
        let (mut rig, release) = held_rig(DOCUMENT_PATH, Duration::from_secs(1));
        let first = if outlasts {
            let ended = rig.client.send_until(&call(), Instant::now() + BRIEF);
            assert_eq!(rig.metadata.served.await_requests(3), 3);
            release.send(()).unwrap();
            ended
        } else {
            release.send(()).unwrap();
            rig.client.send(&call())
        };
        let outcomes: Vec<_> = std::iter::once(first)
            .chain((1..12).map(|_| rig.client.send(&call())))
            .map(|sent| sent.map(|_| ()).map_err(|fault| (fault.stage, fault.kind)))
            .collect();
        let (lost, served) = outcomes.split_at(12 - answered);
        let timed_out = Err((Stage::Credentials, ErrorKind::TimedOut));
        assert!(
            lost.iter().all(|outcome| *outcome == timed_out),
            "outlasts {outlasts}: {outcomes:?}"
        );
        assert!(
            served.iter().all(Result::is_ok),
            "outlasts {outlasts}: {outcomes:?}"
        );
        assert_eq!(rig.metadata.served.requests(), 3, "outlasts {outlasts}");
        assert_eq!(
            rig.service.served.requests(),
            answered,
            "outlasts {outlasts}"
        );
        assert_eq!(rig.signer(0), "AKIDSLOW", "outlasts {outlasts}");
    }
}

#[test]
fn a_refresh_that_outlasts_its_call_leaves_its_credentials_for_the_next_call() {
    let (server, release) = held_metadata(DOCUMENT_PATH);
    let clock = Manual::at(origin());
    let mut role = Role::at(server.address);
    let first = role.keys(&clock, Instant::now() + BRIEF).map(|_| ());
    release.send(()).unwrap();
    assert_eq!(first.unwrap_err(), ErrorKind::TimedOut);
    assert!(eventually(|| role.helpers.busy() == 0));
    let (keys, _) = role.keys(&clock, Instant::now()).unwrap();
    assert_eq!(keys.access_key_id, "AKIDSLOW");
    assert_eq!(server.served.requests(), 3);
}

#[test]
fn a_late_document_that_has_expired_leaves_the_held_credentials_in_use() {
    let (server, release) = held_metadata(DOCUMENT_PATH);
    let clock = Manual::at(origin());
    let held = crate::sign::Keys {
        access_key_id: "AKIDHELD".to_owned(),
        secret_access_key: "held-secret".to_owned(),
        session_token: None,
    };
    let mut role = Role::holding(held, origin() + 65 * MINUTE, server.address);
    for minute in [56, 60] {
        clock.set(origin() + minute * MINUTE);
        let signer = role
            .keys(&clock, Instant::now() + 2 * BRIEF)
            .map(|(keys, _)| keys.access_key_id.clone());
        release.send(()).unwrap();
        assert_eq!(signer.unwrap(), "AKIDHELD", "minute {minute}");
        assert!(eventually(|| role.helpers.busy() == 0));
    }
    assert_eq!(server.served.requests(), 6);
}

/// The first call's refresh has asked for the document ahead of the
/// second call, so the second call waits for a refresh that it did not
/// begin.
#[test]
fn a_call_waits_for_the_running_refresh_inside_its_own_wait() {
    let (server, release) = held_metadata(DOCUMENT_PATH);
    let clock = Manual::at(origin());
    let mut role = Role::at(server.address);
    let mut waited = Duration::ZERO;
    let ended = [(); 2].map(|()| {
        let start = Instant::now();
        let ended = role.keys(&clock, start + BRIEF).map(|_| ());
        waited += start.elapsed();
        assert_eq!(server.served.await_requests(3), 3);
        ended
    });
    release.send(()).unwrap();
    assert_eq!(ended, [Err(ErrorKind::TimedOut); 2]);
    assert!(waited >= 2 * BRIEF, "{waited:?}");
    let (keys, _) = role
        .keys(&clock, Instant::now() + Duration::from_secs(1))
        .unwrap();
    assert_eq!(keys.access_key_id, "AKIDSLOW");
    assert_eq!(server.served.requests(), 3);
}

/// The metadata service holds its first request, the token request of the
/// first call's refresh, until that call has ended at its wait, and then
/// refuses it with a 500. It serves every later request, so the second
/// call's own refresh brings the count of requests to four.
#[test]
fn a_call_whose_awaited_refresh_fails_starts_one_of_its_own() {
    let (release, holds) = std::sync::mpsc::channel::<()>();
    let holds = Mutex::new(Some(holds));
    let server = imds(move |path| {
        let first = holds.lock().unwrap().take();
        if let Some(holds) = first {
            let _ = holds.recv_timeout(Duration::from_secs(10));
            return Answer::Reply(reply("500 Internal Server Error", b""));
        }
        Answer::Reply(match path {
            TOKEN_PATH => reply("200 OK", b"token"),
            LISTING_PATH => reply("200 OK", b"cache-role"),
            _ => reply(
                "200 OK",
                document("AKIDNEXT", origin() + 60 * MINUTE).as_bytes(),
            ),
        })
    });
    let clock = Manual::at(origin());
    let mut role = Role::at(server.address);
    let first = role.keys(&clock, Instant::now() + BRIEF).map(|_| ());
    release.send(()).unwrap();
    assert_eq!(first.unwrap_err(), ErrorKind::TimedOut);
    let (keys, _) = role
        .keys(&clock, Instant::now() + Duration::from_secs(1))
        .unwrap();
    assert_eq!(keys.access_key_id, "AKIDNEXT");
    assert_eq!(server.served.requests(), 4);
}

/// The metadata service holds the document for as long as the call runs,
/// so the refresh is unended at the call's 300 ms deadline.
#[test]
fn a_refresh_of_slow_requests_ends_by_a_call_deadline_shorter_than_its_wait() {
    let deadline = Duration::from_millis(300);
    let (mut rig, _release) = held_rig(DOCUMENT_PATH, deadline);
    let start = Instant::now();
    let fault = rig.client.send(&call()).unwrap_err();
    let elapsed = start.elapsed();
    assert_eq!(
        (fault.stage, fault.kind),
        (Stage::Credentials, ErrorKind::TimedOut)
    );
    assert_eq!(rig.sends.get(), 0);
    assert!(elapsed >= deadline, "{elapsed:?}");
    assert!(
        elapsed < deadline + Duration::from_millis(180),
        "{elapsed:?}"
    );
}

#[test]
fn a_refresh_ends_by_a_call_deadline_shorter_than_its_wait() {
    let deadline = Duration::from_millis(150);
    let mut rig = Rig::new("AKIDNONE", origin(), deadline);
    rig.serve(Credentials::Silent);
    let start = Instant::now();
    let fault = rig.client.send(&call()).unwrap_err();
    assert_eq!(fault.stage, Stage::Credentials);
    assert!(
        start.elapsed() < deadline + Duration::from_millis(300),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn an_optional_refresh_leaves_the_send_half_the_deadline() {
    let deadline = Duration::from_millis(400);
    let mut rig = Rig::new("AKIDOLD", origin() + 15 * MINUTE, deadline);
    rig.client.send(&call()).unwrap();
    rig.serve(Credentials::Silent);
    rig.clock.set(origin() + 6 * MINUTE);
    rig.client.send(&call()).unwrap();
    assert_eq!(rig.metadata.served.await_requests(4), 4);
    assert_eq!(rig.service.served.requests(), 2);
    assert_eq!(rig.signer(1), "AKIDOLD");
}

#[test]
fn a_stalled_refresh_and_a_silent_service_share_one_deadline() {
    let deadline = Duration::from_millis(600);
    let mut rig = Rig::new("AKIDOLD", origin() + 15 * MINUTE, deadline);
    rig.client.send(&call()).unwrap();
    rig.serve(Credentials::Silent);
    *rig.silent.lock().unwrap() = true;
    rig.clock.set(origin() + 6 * MINUTE);
    let start = Instant::now();
    let fault = rig.client.send(&call()).unwrap_err();
    let elapsed = start.elapsed();
    assert_eq!(
        (fault.stage, fault.kind),
        (Stage::Exchange, ErrorKind::TimedOut)
    );
    assert!(elapsed >= deadline, "{elapsed:?}");
    assert!(
        elapsed < deadline + Duration::from_millis(250),
        "{elapsed:?}"
    );
    assert!(fault.elapsed >= deadline, "{:?}", fault.elapsed);
    assert!(fault.elapsed <= elapsed, "{:?}", fault.elapsed);
    assert_eq!(rig.sends.get(), 2);
    assert_eq!(rig.service.served.await_requests(2), 2);
    assert_eq!(rig.signer(1), "AKIDOLD");
}

/// The held credentials have expired, so the call needs its refresh and
/// gives it the whole wait: with a 600 ms deadline and a silent metadata
/// service the refresh ends at `REFRESH_WAIT`, where an optional refresh
/// would end at 300 ms.
#[test]
fn a_refresh_that_replaces_expired_credentials_waits_the_whole_wait() {
    let deadline = Duration::from_millis(600);
    let expiry = origin() + 15 * MINUTE;
    let mut rig = Rig::new("AKIDOLD", expiry, deadline);
    rig.client.send(&call()).unwrap();
    rig.serve(Credentials::Silent);
    rig.clock.set(expiry);
    let start = Instant::now();
    let fault = rig.client.send(&call()).unwrap_err();
    let elapsed = start.elapsed();
    assert_eq!(
        (fault.stage, fault.kind),
        (Stage::Credentials, ErrorKind::TimedOut)
    );
    assert!(elapsed >= WAIT, "{elapsed:?}");
    assert!(
        elapsed < deadline + Duration::from_millis(250),
        "{elapsed:?}"
    );
    assert_eq!(rig.sends.get(), 1);
}

/// The call's 150 ms deadline is shorter than `REFRESH_WAIT`, and the
/// metadata service never completes its answer to the token request: it
/// stays silent, or it sends one byte of an unfinished reply every 20 ms,
/// which keeps each read short and leaves the whole request to its own
/// bound. The 150 ms deadline governs the caller's wait. The request runs
/// under `REFRESH_WAIT`, the refresh's limit for one request, so the
/// helper closes its connection `REFRESH_WAIT` or more after the call
/// starts.
#[test]
fn a_refresh_request_runs_under_the_refresh_wait_past_a_shorter_call_deadline() {
    for drip in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let closed = thread::spawn(move || {
            let mut stream = accept_one(&listener)?;
            if drip {
                let until = Instant::now() + Duration::from_secs(5);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nx-pad: ");
                while Instant::now() < until && stream.write_all(b"a").is_ok() {
                    thread::sleep(Duration::from_millis(20));
                }
            } else {
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let _ = stream.read_to_end(&mut Vec::new());
            }
            Some(Instant::now())
        });
        let service = serve(|_| Answer::Reply(reply("200 OK", b"{}")));
        let deadline = Duration::from_millis(150);
        let mut client = client(
            Https::plain(),
            service.host(),
            address,
            Manual::at(origin()),
            deadline,
        );
        let start = Instant::now();
        let fault = client.send(&call()).unwrap_err();
        assert_eq!(
            (fault.stage, fault.kind),
            (Stage::Credentials, ErrorKind::TimedOut),
            "drip {drip}"
        );
        assert!(
            fault.elapsed < deadline + Duration::from_millis(200),
            "drip {drip}: {:?}",
            fault.elapsed
        );
        let closed = closed
            .join()
            .unwrap()
            .expect("the refresh connects to the metadata service");
        let open = closed.duration_since(start);
        assert!(open >= WAIT, "drip {drip}: {open:?}");
        assert!(
            open < WAIT + Duration::from_millis(250),
            "drip {drip}: {open:?}"
        );
        assert!(deadline + Duration::from_millis(200) < WAIT);
        assert_eq!(service.served.connections(), 0);
    }
}

#[test]
fn an_unusable_listing_or_document_fails_the_refresh() {
    let expiry = origin() + 60 * MINUTE;
    let good = document("AKIDGOOD", expiry);
    let cases = [
        ("cache-role", good.replace("\"Success\"", "\"Failure\"")),
        ("cache-role", good.replace("\"Token\"", "\"Tokens\"")),
        (
            "cache-role",
            good.replace("\"AccessKeyId\":\"AKIDGOOD\"", "\"AccessKeyId\":\"\""),
        ),
        ("cache-role", good.replace("Z\"}", "\"}")),
        ("cache-role", document("AKIDGOOD", origin())),
        ("cache-role", "not json".to_owned()),
        (
            "cache-role",
            good.replace("\"token-AKIDGOOD\"", "\"token\\r\\nX-Injected: 1\""),
        ),
        ("cache-role\nother-role", good.clone()),
        ("cache-role\r\nother-role\r\n", good.clone()),
        ("../cache-role", good.clone()),
        ("cache role", good.clone()),
        ("..", good.clone()),
        (".", good.clone()),
        ("", good),
    ];
    for (role, body) in cases {
        let case = format!("{role:?} with {body}");
        let listing = role.to_owned();
        let metadata = imds(move |path| {
            Answer::Reply(match path {
                TOKEN_PATH => reply("200 OK", b"token"),
                LISTING_PATH => reply("200 OK", listing.as_bytes()),
                _ => reply("200 OK", body.as_bytes()),
            })
        });
        let service = serve(|_| Answer::Reply(reply("200 OK", b"{}")));
        let mut client = client(
            Https::plain(),
            service.host(),
            metadata.address,
            Manual::at(origin()),
            Duration::from_secs(1),
        );
        let outcome = client.send(&call());
        let Err(fault) = outcome else {
            panic!("{case}: {outcome:?}");
        };
        assert_eq!(
            (fault.stage, fault.kind),
            (Stage::Credentials, ErrorKind::InvalidData),
            "{case}"
        );
        assert_eq!(service.served.connections(), 0, "{role:?}");
        let requests = if role == "cache-role" { 3 } else { 2 };
        assert_eq!(metadata.served.requests(), requests, "{role:?}");
        let last = metadata.served.heads().pop().unwrap();
        let path = if requests == 3 {
            DOCUMENT_PATH
        } else {
            LISTING_PATH
        };
        assert!(
            last.starts_with(&format!("GET {path} ")),
            "{role:?}: {last}"
        );
    }
}

/// A metadata request that the service answers with a status ends the call at `Stage::Credentials` with the
/// kind of that status, at the session request, at the listing and at the document alike, and the call sends
/// nothing. The statuses are the ones EC2 documents for the service: 403 for a service that the instance's
/// metadata options turn off, 401 for a session token it does not accept, 503 for a request to send again, and
/// 404 for a path that holds nothing. 429 reads as 503 does, and 500 keeps `InvalidData`.
#[test]
fn a_refused_metadata_request_reads_by_its_status_at_each_of_the_three_requests() {
    let statuses = [
        ("403 Forbidden", ErrorKind::PermissionDenied),
        ("401 Unauthorized", ErrorKind::InvalidInput),
        ("429 Too Many Requests", ErrorKind::ResourceBusy),
        ("503 Service Unavailable", ErrorKind::ResourceBusy),
        ("404 Not Found", ErrorKind::NotFound),
        ("500 Internal Server Error", ErrorKind::InvalidData),
    ];
    for (status, kind) in statuses {
        for refused in [TOKEN_PATH, LISTING_PATH, DOCUMENT_PATH] {
            let metadata = imds(move |path| {
                Answer::Reply(match path {
                    path if path == refused => reply(status, b""),
                    TOKEN_PATH => reply("200 OK", b"token"),
                    LISTING_PATH => reply("200 OK", b"cache-role"),
                    _ => reply("200 OK", document("AKIDGOOD", origin() + MINUTE).as_bytes()),
                })
            });
            let service = serve(|_| Answer::Reply(reply("200 OK", b"{}")));
            let mut client = client(
                Https::plain(),
                service.host(),
                metadata.address,
                Manual::at(origin()),
                Duration::from_secs(1),
            );
            let fault = client.send(&call()).unwrap_err();
            assert_eq!(
                (fault.stage, fault.kind),
                (Stage::Credentials, kind),
                "{status} at {refused}"
            );
            assert_eq!(service.served.connections(), 0, "{status} at {refused}");
        }
    }
}

#[test]
fn a_listing_of_one_role_with_a_line_ending_is_read() {
    for listing in ["cache-role\n", "cache-role\r\n"] {
        let metadata = imds(move |path| {
            Answer::Reply(match path {
                TOKEN_PATH => reply("200 OK", b"token"),
                LISTING_PATH => reply("200 OK", listing.as_bytes()),
                DOCUMENT_PATH => reply(
                    "200 OK",
                    document("AKIDLINE", origin() + 60 * MINUTE).as_bytes(),
                ),
                _ => reply("404 Not Found", b""),
            })
        });
        let service = serve(|_| Answer::Reply(reply("200 OK", b"{}")));
        let mut client = client(
            Https::plain(),
            service.host(),
            metadata.address,
            Manual::at(origin()),
            Duration::from_secs(1),
        );
        client.send(&call()).unwrap();
        assert_eq!(service.served.requests(), 1, "{listing:?}");
    }
}

/// A document with an 8 KiB session token, twice the 4,096 bytes a
/// session token usually stays under, fits the refresh's response bound,
/// and the call sends the whole token.
#[test]
fn a_credential_document_with_a_long_session_token_is_read() {
    let token = "t".repeat(8 * 1024);
    let body =
        document("AKIDLONG", origin() + 60 * MINUTE).replace("token-AKIDLONG", token.as_str());
    let metadata = imds(move |path| {
        Answer::Reply(match path {
            TOKEN_PATH => reply("200 OK", b"token"),
            LISTING_PATH => reply("200 OK", b"cache-role"),
            _ => reply("200 OK", body.as_bytes()),
        })
    });
    let service = serve(|_| Answer::Reply(reply("200 OK", b"{}")));
    let mut client = client(
        Https::plain(),
        service.host(),
        metadata.address,
        Manual::at(origin()),
        Duration::from_secs(1),
    );
    client.send(&call()).unwrap();
    let heads = service.served.heads();
    assert_eq!(heads.len(), 1);
    assert_eq!(header(&heads[0], "x-amz-security-token"), Some(&*token));
}

#[test]
fn a_role_name_is_iams_alphabet_up_to_64_bytes() {
    assert!(is_role_name("Cache-Role_0+=,.@"));
    assert!(is_role_name(&"a".repeat(64)));
    assert!(!is_role_name(&"a".repeat(65)));
    for refused in ["", ".", "..", "a/b", "a b", "a:b", "é"] {
        assert!(!is_role_name(refused), "{refused:?}");
    }
}

const CHILD: &str = "KESTRIKE_AWS_ENVIRONMENT_CHILD";

const ENVIRONMENT: [(&str, &str); 3] = [
    ("AWS_ACCESS_KEY_ID", "AKIDENVIRONMENT"),
    ("AWS_SECRET_ACCESS_KEY", "environment-secret"),
    ("AWS_SESSION_TOKEN", "environment-token"),
];

#[test]
fn the_environment_is_no_credential_source() {
    if std::env::var_os(CHILD).is_some() {
        for (name, value) in ENVIRONMENT {
            assert!(std::env::var(name).is_ok_and(|set| set == value), "{name}");
        }
        let service = serve(|_| Answer::Reply(reply("200 OK", b"{}")));
        let wire = Counting::new(Https::plain());
        let sends = Rc::clone(&wire.sends);
        let mut client = client(
            wire,
            service.host(),
            refused(),
            Manual::at(origin()),
            Duration::from_secs(1),
        );
        let fault = client.send(&call()).unwrap_err();
        assert_eq!(fault.stage, Stage::Credentials);
        assert_eq!(sends.get(), 0);
        assert_eq!(service.served.connections(), 0);
        return;
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "credentials::tests::the_environment_is_no_credential_source",
            "--test-threads=1",
        ])
        .env(CHILD, "1");
    for (name, value) in ENVIRONMENT {
        command.env(name, value);
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("1 passed"), "{stdout}");
}

/// Bounds the run of a case's child process.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// The counter the cases of this executable read counts here: a handle
/// that drops unjoined counts once for the thread that drops it, and a
/// joined one for none. Without this, a count of zero would also be what
/// an executable reads whose calls reach the C library directly.
#[test]
fn a_dropped_handle_counts_once_for_its_dropper_and_a_joined_one_never() {
    kept_threads::detaches::assert_counts_a_thread();
}

/// The counter counts for the process here: a handle that another thread
/// drops unjoined counts once for the process and not for the calling
/// thread. The case runs alone in a child process.
#[test]
fn a_handle_dropped_by_another_thread_counts_once_for_the_process() {
    let name = "credentials::tests::a_handle_dropped_by_another_thread_counts_once_for_the_process";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    kept_threads::detaches::assert_counts_the_process();
}

/// The held credentials have less than the margin left, and each call is
/// dated `REFRESH_SPACING` after the call before it, so each call
/// refreshes. The calling thread detaches no
/// thread in three answered refreshes and the role's drop. A detach beside
/// the helper's exit reads the helper's thread descriptor, which a helper
/// that finds itself detached frees as it exits.
#[test]
fn answered_refreshes_and_the_roles_drop_detach_no_thread() {
    let expiry = origin() + 5 * MINUTE;
    let server = metadata(Arc::new(Mutex::new(Credentials::Serve {
        key: "AKIDKEPT",
        expiry,
    })));
    let clock = Manual::at(origin());
    let mut role = Role::at(server.address);
    let before = detaches();
    for call in 0..3 {
        clock.set(origin() + REFRESH_SPACING * call);
        let deadline = Instant::now() + Duration::from_secs(5);
        let (keys, _) = role.keys(&clock, deadline).unwrap();
        assert_eq!(keys.access_key_id, "AKIDKEPT");
    }
    assert_eq!(server.served.requests(), 9);
    drop(role);
    assert_eq!(detaches() - before, 0);
}

/// The metadata service answers nothing, so the refresh ends at its 100 ms
/// wait while its helper is still in the token request. The calling
/// thread detaches no thread in that refresh and the role's drop.
#[test]
fn a_refresh_that_times_out_and_the_roles_drop_detach_no_thread() {
    let server = metadata(Arc::new(Mutex::new(Credentials::Silent)));
    let clock = Manual::at(origin());
    let mut role = Role::at(server.address);
    let before = detaches();
    let refreshed = role.keys(&clock, Instant::now() + Duration::from_millis(100));
    assert_eq!(refreshed.unwrap_err(), ErrorKind::TimedOut);
    drop(role);
    assert_eq!(detaches() - before, 0);
}

/// No thread of the process detaches a thread across refreshes and the
/// drops of their roles. Three refreshes are answered, by a metadata
/// address that refuses the connection, and one times out against a
/// listener that accepts nothing. A helper reads busy until its job has
/// returned, a few instructions after its answer is out, so a refresh
/// that finds both helpers so is refused and made again. Another thread
/// drops each role, the second while its helper is still in the token
/// request, and a later set joins that helper once the request has
/// ended. Neither address runs a thread of its own. The case runs alone
/// in a child process, so the process's count is of these threads only.
#[test]
fn no_thread_of_the_process_detaches_a_refresh_helper() {
    let name = "credentials::tests::no_thread_of_the_process_detaches_a_refresh_helper";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let before = process_detaches();
    let clock = Manual::at(origin());
    let mut role = Role::at(refused());
    for _ in 0..3 {
        let until = Instant::now() + Duration::from_secs(5);
        let refreshed = loop {
            let refreshed = role.keys(&clock, until).unwrap_err();
            if refreshed != ErrorKind::WouldBlock || Instant::now() >= until {
                break refreshed;
            }
            thread::yield_now();
        };
        assert_eq!(refreshed, ErrorKind::ConnectionRefused);
    }
    thread::spawn(move || drop(role)).join().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut role = Role::at(listener.local_addr().unwrap());
    let refreshed = role.keys(&clock, Instant::now() + Duration::from_millis(100));
    assert_eq!(refreshed.unwrap_err(), ErrorKind::TimedOut);
    thread::spawn(move || drop(role)).join().unwrap();
    assert!(eventually(|| Workers::orphans_left() == 0));
    assert_eq!(process_detaches() - before, 0);
}

#[test]
fn a_role_dropped_during_its_refresh_leaves_the_helper_to_end_inside_three_waits() {
    let name = "credentials::tests::a_role_dropped_during_its_refresh_leaves_the_helper_to_end_inside_three_waits";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let ms = Duration::from_millis;
    let server = imds(move |path| {
        let body: &[u8] = match path {
            TOKEN_PATH => b"token",
            LISTING_PATH => b"cache-role",
            _ => return silent(Duration::from_secs(5)),
        };
        thread::sleep(ms(300));
        Answer::Reply(reply("200 OK", body))
    });
    let before = detaches();
    let mut role = Role::at(server.address);
    let start = Instant::now();
    let refreshed = role.keys(&Manual::at(origin()), start + ms(100));
    assert_eq!(refreshed.unwrap_err(), ErrorKind::TimedOut);
    drop(role);
    let dropped = start.elapsed();
    assert!(dropped < ms(300), "{dropped:?}");
    assert_eq!(Workers::orphans_left(), 1);
    assert!(eventually(|| Workers::orphans_left() == 0));
    let ended = start.elapsed();
    assert!(ended < 3 * WAIT + ms(250), "{ended:?}");
    assert_eq!(server.served.requests(), 3);
    assert_eq!(detaches() - before, 0);
}

#[test]
fn a_refresh_that_finds_both_helpers_busy_is_refused() {
    let expiry = origin() + 5 * MINUTE;
    let server = metadata(Arc::new(Mutex::new(Credentials::Serve {
        key: "AKIDFRESH",
        expiry,
    })));
    let clock = Manual::at(origin());
    let pin = |role: &Role| -> Vec<std::sync::mpsc::Sender<()>> {
        (0..super::REFRESHERS)
            .map(|_| {
                let (release, holds) = std::sync::mpsc::channel::<()>();
                role.helpers
                    .run(move || {
                        let _ = holds.recv_timeout(Duration::from_secs(10));
                    })
                    .unwrap();
                release
            })
            .collect()
    };
    let deadline = || Instant::now() + Duration::from_secs(5);

    let mut empty = Role::at(server.address);
    let release = pin(&empty);
    let refused = empty.keys(&clock, deadline());
    assert_eq!(refused.unwrap_err(), ErrorKind::WouldBlock);
    assert_eq!(server.served.requests(), 0);
    drop(release);

    let held = crate::sign::Keys {
        access_key_id: "AKIDHELD".to_owned(),
        secret_access_key: "held-secret".to_owned(),
        session_token: None,
    };
    let mut holding = Role::holding(held, expiry, server.address);
    let release = pin(&holding);
    let (keys, _) = holding.keys(&clock, deadline()).unwrap();
    assert_eq!(keys.access_key_id, "AKIDHELD");
    assert_eq!(server.served.requests(), 0);
    drop(release);

    let until = Instant::now() + Duration::from_secs(10);
    let mut later = true;
    let fresh = loop {
        clock.set(if later {
            origin() + REFRESH_SPACING
        } else {
            origin()
        });
        later = !later;
        match holding.keys(&clock, deadline()) {
            Ok((keys, _)) if keys.access_key_id == "AKIDFRESH" => break true,
            _ if Instant::now() >= until => break false,
            _ => thread::sleep(Duration::from_millis(1)),
        }
    };
    assert!(fresh);
    assert_eq!(server.served.requests(), 3);
}
