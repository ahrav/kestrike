use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use super::channel::{
    BLOCK, Call, Desk, Ids, Remote, Replied, SOCKET, Server, Stamp, parse_reply, request_line,
};
use super::commands_tests::{private_scratch, state_scratch};
use super::exercise::serve;
use super::exercise_tests::{base, shape};
use super::measure::clock_us;
use super::ops::{Op, Ops, Outcome, Request, Verified};
use super::owner::{FORM, Opened, Storages, open};
use super::rules_tests::{SEED, pattern};
use super::sim::Sim;
use super::state;
use crate::storage::test_platform::TestPlatform;

const LIMIT: Duration = Duration::from_secs(60);

fn asked(op: Op, key: u64, version: u64) -> Request {
    Request {
        op,
        key,
        version,
        class: pattern().class(key),
    }
}

#[test]
fn a_client_thread_fills_reads_and_invalidates_over_the_socket() {
    let scratch = state_scratch();
    let dir = scratch.path().to_owned();
    let base = base(&dir);
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, &dir, &shape(), &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Cold);
    let session = record.session.unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let (ended, there, ids) = (Arc::clone(&done), dir.clone(), base.clone());
    let client = std::thread::spawn(move || {
        struct Done(Arc<AtomicBool>);
        impl Drop for Done {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let _done = Done(ended);
        let largest = 200_256;
        let connect = |cycle: u64, session: u64| {
            let ids = (ids.run.as_str(), cycle, session);
            Remote::connect(&there, ids, largest, (clock_us, LIMIT))
        };
        let key = 5;
        let mut remote = connect(ids.cycle, session).unwrap();
        let acked = remote.call(asked(Op::Fill, key, 1)).unwrap();
        assert_eq!((acked.session, acked.replied), (session, Replied::Acked));
        let before = clock_us().unwrap();
        let Replied::Hit {
            version,
            bytes,
            at_us,
            judged_error: false,
        } = remote.call(asked(Op::Get, key, 0)).unwrap().replied
        else {
            panic!("the filled key misses");
        };
        assert_eq!((version, bytes), (1, pattern().content(key, 1)));
        assert!(at_us.is_some_and(|at_us| before <= at_us && at_us <= clock_us().unwrap()));
        let large = (0..pattern().keys)
            .find(|&key| pattern().class(key) == 1)
            .unwrap();
        assert_eq!(
            remote.call(asked(Op::Fill, large, 1)).unwrap().replied,
            Replied::Acked
        );
        let Replied::Hit { bytes, .. } = remote.call(asked(Op::Get, large, 0)).unwrap().replied
        else {
            panic!("the filled large key misses");
        };
        assert_eq!(bytes, pattern().content(large, 1));
        let acked = remote.call(asked(Op::Invalidate, key, 1)).unwrap();
        assert_eq!(acked.replied, Replied::Acked);
        assert_eq!(
            remote.call(asked(Op::Get, key, 0)).unwrap().replied,
            Replied::Miss
        );
        drop(remote);
        let refused = connect(ids.cycle + 1, session)
            .and_then(|mut remote| remote.call(asked(Op::Get, key, 0)))
            .err()
            .unwrap();
        assert!(refused.contains("another run"), "{refused}");
        let refused = connect(ids.cycle, session + 1).err().unwrap();
        assert!(refused.contains("session"), "{refused}");
        use std::io::{Read, Write};
        let mut raw = std::os::unix::net::UnixStream::connect(there.join(SOCKET)).unwrap();
        raw.set_read_timeout(Some(std::time::Duration::from_secs(30)))
            .unwrap();
        raw.write_all(b"{\"id\":1,\"id\":2}\n").unwrap();
        assert_eq!(
            raw.read(&mut [0u8; 8]).unwrap(),
            0,
            "a malformed line ends the connection"
        );
        let mut again = connect(ids.cycle, session).unwrap();
        assert_eq!(
            again.call(asked(Op::Get, key, 0)).unwrap().replied,
            Replied::Miss
        );
    });
    let served = serve(
        &mut rig,
        &dir,
        (&shape(), SEED),
        (&base.run, base.cycle),
        tenure.unwrap(),
        || done.load(Ordering::Relaxed),
        (clock_us, || true, 60),
    );
    assert_eq!(served.unwrap().session, session);
    client.join().unwrap();
    assert!(!dir.join(SOCKET).exists());
    assert!(state::read(&dir, state::OWNER).unwrap().is_some());
}

#[test]
fn a_remote_read_the_owner_judged_no_hit_settles_mismatched_and_keeps_its_bytes_for_a_call() {
    let scratch = state_scratch();
    let dir = scratch.path().to_owned();
    let base = base(&dir);
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let key = 5;
    let content = pattern().content(key, 1);
    assert!(!content.is_empty());
    for (seed, settled) in [(SEED, Outcome::Hit), (SEED ^ 1, Outcome::Mismatched)] {
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, &dir, &shape(), &storages, &mut || Ok(()));
        let session = record.session.unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let (ended, there, ids) = (Arc::clone(&done), dir.clone(), base.clone());
        let client = std::thread::spawn(move || {
            struct Done(Arc<AtomicBool>);
            impl Drop for Done {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Relaxed);
                }
            }
            let _done = Done(ended);
            let ids = (ids.run.as_str(), ids.cycle, session);
            let mut remote = Remote::connect(&there, ids, 200_256, (clock_us, LIMIT)).unwrap();
            if seed == SEED {
                let acked = remote.call(asked(Op::Fill, key, 1)).unwrap();
                assert_eq!(acked.replied, Replied::Acked);
            }
            assert_eq!(remote.start(0, asked(Op::Get, key, 0)), None);
            let mut ended = Vec::new();
            remote.step(&mut ended);
            let raw = remote.call(asked(Op::Get, key, 0)).unwrap().replied;
            (ended, raw)
        });
        let served = serve(
            &mut rig,
            &dir,
            (&shape(), seed),
            (&base.run, base.cycle),
            tenure.unwrap(),
            || done.load(Ordering::Relaxed),
            (clock_us, || true, 60),
        );
        assert_eq!(served.unwrap().session, session);
        let (ended, raw) = client.join().unwrap();
        assert_eq!(ended, [(0, settled)], "the owner's seed is {seed}");
        let Replied::Hit { version, bytes, .. } = raw else {
            panic!("the owner's seed is {seed}: {raw:?}");
        };
        assert_eq!((version, bytes), (1, content.clone()), "seed {seed}");
    }
}

#[test]
fn an_owner_outside_the_host_s_time_namespace_answers_a_hit_whose_reading_the_client_drops() {
    let scratch = state_scratch();
    let dir = scratch.path().to_owned();
    let base = base(&dir);
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, &dir, &shape(), &storages, &mut || Ok(()));
    let session = record.session.unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let (ended, there, ids) = (Arc::clone(&done), dir.clone(), base.clone());
    let client = std::thread::spawn(move || {
        let ids = (ids.run.as_str(), ids.cycle, session);
        let read =
            Remote::connect(&there, ids, 200_256, (clock_us, LIMIT)).and_then(|mut remote| {
                remote.call(asked(Op::Fill, 5, 1))?;
                remote.call(asked(Op::Get, 5, 0))
            });
        ended.store(true, Ordering::Relaxed);
        read
    });
    let served = serve(
        &mut rig,
        &dir,
        (&shape(), SEED),
        (&base.run, base.cycle),
        tenure.unwrap(),
        || done.load(Ordering::Relaxed),
        (clock_us, || false, 60),
    );
    assert_eq!(served.unwrap().session, session);
    let hit = Replied::Hit {
        version: 1,
        bytes: pattern().content(5, 1),
        at_us: None,
        judged_error: false,
    };
    let read = client.join().unwrap();
    assert_eq!(read.map(|reply| reply.replied), Ok(hit));
}

const STAMP: Stamp = Stamp {
    at_us: 7,
    host_time: true,
};

#[test]
fn a_hit_s_reading_stands_only_where_the_owner_states_the_host_s_time_namespace() {
    let hit = |stated: &str| {
        format!(
            r#"{{"form":1,"id":3,"session":9,"outcome":"hit","version":1,"at_us":7{stated},"bytes":"0aff"}}"#
        )
    };
    let at_us = |line: &str| match parse_reply(line, 3).unwrap().replied {
        Replied::Hit { at_us, .. } => at_us,
        other => panic!("{other:?}"),
    };
    assert_eq!(at_us(&hit(r#","host_time":true"#)), Some(7));
    assert_eq!(at_us(&hit(r#","host_time":false"#)), None);
    assert_eq!(at_us(&hit("")), None, "a reading with no statement");
    assert_eq!(at_us(&hit(r#","host_time":null"#)), None);
    let unread = hit(r#","host_time":true"#).replace("\"at_us\":7", "\"at_us\":null");
    assert!(
        parse_reply(&unread, 3).is_err(),
        "a statement with no reading"
    );
    let acked = r#"{"form":1,"id":3,"session":9,"outcome":"acked","version":null,"at_us":null,"host_time":true,"bytes":null}"#;
    assert!(parse_reply(acked, 3).is_err(), "a statement on an ack");
    let mut desk = Desk::new("run", 4, 9);
    let read = request_line(3, "run", 4, asked(Op::Get, 1, 0));
    for host_time in [true, false] {
        assert_eq!(
            desk.request(read.trim_end(), &mut Held(None, Vec::new())),
            Ok(None)
        );
        let verified = Verified {
            version: 1,
            bytes: vec![0x0a, 0xff],
        };
        let stamp = Stamp {
            at_us: 7,
            host_time,
        };
        let told = desk.ended(Outcome::Hit, Some(verified), Some(stamp));
        assert_eq!(
            told,
            format!("{}\n", hit(&format!(r#","host_time":{host_time}"#)))
        );
    }
}

#[test]
fn a_reply_of_another_id_form_or_shape_is_refused() {
    let hit = r#"{"form":1,"id":3,"session":9,"outcome":"hit","version":1,"at_us":7,"host_time":true,"bytes":"0aff"}"#;
    let reply = parse_reply(hit, 3).unwrap();
    let bytes = vec![0x0a, 0xff];
    assert_eq!(
        (reply.session, reply.replied),
        (
            9,
            Replied::Hit {
                version: 1,
                bytes,
                at_us: Some(7),
                judged_error: false,
            }
        )
    );
    assert!(parse_reply(hit, 4).is_err());
    for other in [
        hit.replace("\"form\":1", "\"form\":2"),
        hit.replace("0aff", "0af"),
        hit.replace("0aff", "0AFF"),
        hit.replace("\"hit\"", "\"miss\""),
        hit.replace("\"hit\"", "\"served\""),
        hit.replace("\"id\":3", "\"id\":3,\"id\":3"),
        hit.replace("\"id\":3,", ""),
        hit.replace("\"id\":3", "\"id\":3,\"more\":1"),
    ] {
        assert!(parse_reply(&other, 3).is_err(), "{other}");
    }
}

#[test]
fn a_positional_array_of_valid_values_is_refused_at_both_ends() {
    let reply = r#"[1,3,9,"acked",null,null,null,null]"#;
    let refused = parse_reply(reply, 3);
    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.contains("object")),
        "{refused:?}"
    );
    let mut desk = Desk::new("run", 4, 9);
    let mut held = Held(Some(Outcome::Acked), Vec::new());
    let request = r#"[1,3,"run",4,"fill",5,6,1]"#;
    let refused = desk.request(request, &mut held);
    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.contains("object")),
        "{refused:?}"
    );
    assert!(held.1.is_empty());
}

fn told(id: u64, session: u64, outcome: &str) -> String {
    format!(r#"{{"form":{FORM},"id":{id},"session":{session},"outcome":"{outcome}"}}"#)
}

/// Models the reply a form-1 owner of run `run`, cycle 4 and session 9 gives before operation dispatch: `foreign`, with the request's id, to a request of another run or cycle. On `None`, the peer records the request and closes the connection.
fn answered_ahead_of_any_op(line: &str) -> Option<String> {
    answered_under(line, 9)
}

fn answered_under(line: &str, session: u64) -> Option<String> {
    let asked: serde_json::Value = serde_json::from_str(line).ok()?;
    if asked["form"] != FORM || (asked["run"] == "run" && asked["cycle"] == 4) {
        return None;
    }
    Some(format!(
        "{}\n",
        told(asked["id"].as_u64()?, session, "foreign")
    ))
}

fn peer(dir: &Path, replies: Vec<Vec<u8>>) -> std::thread::JoinHandle<Vec<Vec<String>>> {
    let listener = UnixListener::bind(dir.join(SOCKET)).unwrap();
    std::thread::spawn(move || {
        let mut heard = Vec::new();
        for reply in replies {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut lines = vec![String::new(), String::new()];
            let _ = reader.read_line(&mut lines[0]);
            let Some(session) = answered_ahead_of_any_op(lines[0].trim_end()) else {
                heard.push(lines);
                continue;
            };
            let _ = (&stream).write_all(session.as_bytes());
            if reader.read_line(&mut lines[1]).unwrap() > 0 {
                let _ = (&stream).write_all(&reply);
                lines.extend(reader.lines().map_while(Result::ok));
            }
            heard.push(lines);
        }
        heard
    })
}

fn remote(dir: &Path) -> Remote<fn() -> Option<u64>> {
    Remote::connect(dir, ("run", 4, 9), 8, (clock_us as fn() -> _, LIMIT)).unwrap()
}

fn ticking(step: u64) -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += step;
        Some(now)
    }
}

#[test]
fn a_foreign_reply_is_an_identity_error_through_ops_and_call() {
    let scratch = state_scratch();
    let foreign = format!("{}\n", told(0, 9, "foreign")).into_bytes();
    let peer = peer(scratch.path(), vec![foreign.clone(), foreign]);
    let mut stepped = remote(scratch.path());
    assert_eq!(stepped.start(0, asked(Op::Get, 1, 0)), None);
    let mut ended = Vec::new();
    stepped.step(&mut ended);
    assert_eq!(ended, [(0, Outcome::Error)]);
    drop(stepped);
    let called = remote(scratch.path()).call(asked(Op::Get, 1, 0));
    assert!(
        called
            .as_ref()
            .is_err_and(|error| error.contains("another run")),
        "{called:?}"
    );
    peer.join().unwrap();
}

#[test]
fn a_second_start_before_its_step_sends_nothing_and_a_later_call_reads_its_own_reply() {
    let scratch = state_scratch();
    let replies = [0, 1].map(|id| format!("{}\n", told(id, 9, "acked")).into_bytes());
    let peer = answering(scratch.path(), replies.to_vec(), |_| {});
    let mut remote = remote(scratch.path());
    assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
    assert_eq!(remote.start(1, asked(Op::Fill, 2, 1)), Some(Outcome::Error));
    assert!(remote.call(asked(Op::Fill, 3, 1)).is_err());
    let mut ended = Vec::new();
    remote.step(&mut ended);
    assert_eq!(ended, [(0, Outcome::Acked)]);
    let later = remote.call(asked(Op::Fill, 4, 1));
    assert_eq!(later.map(|reply| reply.replied), Ok(Replied::Acked));
    drop(remote);
    let heard = peer.join().unwrap();
    let sent =
        [(0, 1), (1, 4)].map(|(id, key)| request_line(id, "run", 4, asked(Op::Fill, key, 1)));
    assert_eq!(heard[1..], sent, "{heard:?}");
}

#[test]
fn the_id_sequence_ends_below_the_session_check_s_id() {
    let mut ids = Ids(u64::MAX - 1);
    assert_eq!(ids.take(), Some(u64::MAX - 1));
    assert_eq!([ids.take(), ids.take()], [None, None]);
}

#[test]
fn each_call_of_a_remote_carries_its_own_id_and_takes_the_reply_of_that_id_alone() {
    let scratch = state_scratch();
    let replies = [0, 1, 1].map(|id| format!("{}\n", told(id, 9, "acked")).into_bytes());
    let peer = answering(scratch.path(), replies.to_vec(), |_| {});
    let mut remote = remote(scratch.path());
    for key in [1, 2] {
        let reply = remote.call(asked(Op::Fill, key, 1));
        let replied = reply.map(|reply| reply.replied);
        assert_eq!(replied, Ok(Replied::Acked), "key {key}");
    }
    let stale = remote.call(asked(Op::Fill, 3, 1));
    assert!(
        stale.as_ref().is_err_and(|error| error.contains("id 1")),
        "{stale:?}"
    );
    drop(remote);
    let heard = peer.join().unwrap();
    let sent = [(0, 1), (1, 2), (2, 3)]
        .map(|(id, key)| request_line(id, "run", 4, asked(Op::Fill, key, 1)));
    assert_eq!(heard[1..], sent, "{heard:?}");
}

/// A call that ends in an error states no refusal's status, through `call` and through `called` alike: the status
/// that an earlier refused call left would be read as its own. The peer answers the second request under the
/// first request's id, and that call ends in an error.
#[test]
fn a_call_that_ends_in_an_error_states_no_status_of_an_earlier_refusal_with_its_hook_or_without() {
    let refused = told(0, 9, "refused").replace('}', r#","refused_as":"Contended"}"#);
    let refused = format!("{refused}\n").into_bytes();
    for hooked in [false, true] {
        let scratch = state_scratch();
        let peer = answering(
            scratch.path(),
            vec![refused.clone(), refused.clone()],
            |_| {},
        );
        let mut remote = remote(scratch.path());
        let mut filled = |key| {
            let request = asked(Op::Fill, key, 1);
            let reply = match hooked {
                true => remote.called(request, &mut || {}),
                false => remote.call(request),
            };
            let stated = remote.refused_as().map(str::to_owned);
            (reply.map(|reply| reply.replied), stated)
        };
        assert_eq!(
            filled(1),
            (Ok(Replied::Refused), Some("Contended".to_owned())),
            "hooked {hooked}: the refused call states its status"
        );
        let (second, stated) = filled(2);
        assert!(
            second.as_ref().is_err_and(|error| error.contains("id 0")),
            "hooked {hooked}: {second:?}"
        );
        assert_eq!(
            stated, None,
            "hooked {hooked}: the status behind the call that ended in an error"
        );
        drop(remote);
        peer.join().unwrap();
    }
}

#[test]
fn a_reply_past_its_bound_or_of_two_lines_is_refused_where_it_ends_in_a_line_feed() {
    let scratch = state_scratch();
    let acked = told(0, 9, "acked");
    let padded = format!("{acked}{}\n", " ".repeat(2048)).into_bytes();
    let twice = format!("{acked}\n{acked}\n").into_bytes();
    let bound = 2 * 8 + 1024;
    let padded_to = |length: usize| format!("{acked}{}\n", " ".repeat(length - acked.len()));
    let (whole, over) = (padded_to(bound), padded_to(bound + 1));
    let replies = vec![padded, twice, whole.into_bytes(), over.into_bytes()];
    let peer = peer(scratch.path(), replies);
    let long = remote(scratch.path()).call(asked(Op::Get, 1, 0));
    assert!(
        long.as_ref().is_err_and(|error| error.contains("bound")),
        "{long:?}"
    );
    let two = remote(scratch.path()).call(asked(Op::Get, 1, 0));
    assert!(
        two.as_ref().is_err_and(|error| error.contains("one line")),
        "{two:?}"
    );
    let whole = remote(scratch.path()).call(asked(Op::Get, 1, 0));
    let whole = whole.map(|reply| reply.replied);
    assert_eq!(whole, Ok(Replied::Acked), "a reply of {bound} bytes");
    let over = remote(scratch.path()).call(asked(Op::Get, 1, 0));
    assert!(
        over.as_ref().is_err_and(|error| error.contains("bound")),
        "one byte past the bound: {over:?}"
    );
    peer.join().unwrap();
}

/// The peer answers the session check as the form-1 owner of session 9.
fn probed(listener: &UnixListener) -> (UnixStream, BufReader<UnixStream>) {
    probed_under(listener, 9)
}

fn probed_under(listener: &UnixListener, session: u64) -> (UnixStream, BufReader<UnixStream>) {
    let (stream, _) = listener.accept().unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut probe = String::new();
    reader.read_line(&mut probe).unwrap();
    let session = answered_under(probe.trim_end(), session).unwrap();
    (&stream).write_all(session.as_bytes()).unwrap();
    (stream, reader)
}

/// `Remote` detects the queued unsolicited reply before sending the second request, so the peer receives only the first request.
#[test]
fn a_reply_line_written_behind_an_answered_request_is_refused_ahead_of_the_next_send() {
    let scratch = state_scratch();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let (go, gone) = std::sync::mpsc::channel::<()>();
    let (tell, written) = std::sync::mpsc::channel::<()>();
    let peer = std::thread::spawn(move || {
        let (stream, mut reader) = probed(&listener);
        let mut heard = vec![String::new()];
        reader.read_line(&mut heard[0]).unwrap();
        let first = format!("{}\n", told(0, 9, "acked"));
        (&stream).write_all(first.as_bytes()).unwrap();
        gone.recv().unwrap();
        let second = format!("{}\n", told(1, 9, "acked"));
        (&stream).write_all(second.as_bytes()).unwrap();
        tell.send(()).unwrap();
        heard.extend(reader.lines().map_while(Result::ok));
        heard
    });
    let mut remote = remote(scratch.path());
    let first = remote.call(asked(Op::Fill, 1, 1));
    assert_eq!(first.map(|reply| reply.replied), Ok(Replied::Acked));
    go.send(()).unwrap();
    written.recv_timeout(Duration::from_secs(30)).unwrap();
    let second = remote.call(asked(Op::Fill, 2, 1));
    assert!(
        second
            .as_ref()
            .is_err_and(|error| error.contains("no request")),
        "{second:?}"
    );
    let third = remote.call(asked(Op::Fill, 3, 1));
    assert!(
        third.as_ref().is_err_and(|error| error.contains("earlier")),
        "{third:?}"
    );
    drop(remote);
    let heard = peer.join().unwrap();
    assert_eq!(heard.len(), 1, "the peer heard one request: {heard:?}");
}

/// When the first reply's line feed occupies the receive block's last byte, `Remote` accepts a lone reply and rejects the exchange if a second line is queued.
#[test]
fn a_second_reply_line_behind_a_line_feed_at_the_block_s_last_byte_is_refused() {
    let acked = told(0, 9, "acked");
    let first = format!("{acked}{}\n", " ".repeat(BLOCK - 1 - acked.len()));
    let second = format!("{}\n", told(1, 9, "acked"));
    for (behind, outcome) in [("", Outcome::Acked), (second.as_str(), Outcome::Error)] {
        let scratch = state_scratch();
        let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
        let (tell, written) = std::sync::mpsc::channel::<()>();
        let reply = format!("{first}{behind}").into_bytes();
        let peer = std::thread::spawn(move || {
            let (stream, mut reader) = probed(&listener);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            (&stream).write_all(&reply).unwrap();
            tell.send(()).unwrap();
            reader.lines().map_while(Result::ok).count()
        });
        let clock = clock_us as fn() -> _;
        let mut remote =
            Remote::connect(scratch.path(), ("run", 4, 9), BLOCK / 2, (clock, LIMIT)).unwrap();
        assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
        written.recv_timeout(Duration::from_secs(30)).unwrap();
        let mut ended = Vec::new();
        remote.step(&mut ended);
        assert_eq!(ended, [(0, outcome)], "behind the line: {behind:?}");
        drop(remote);
        peer.join().unwrap();
    }
}

/// `Ops` and `Call` share a wire id sequence: the `Ops` request uses id 0 and the later call uses id 1. `settle` pairs the outcome for wire id 0 with the caller's tag.
#[test]
fn an_ops_request_and_a_later_call_carry_two_wire_ids_and_settle_returns_the_caller_s_tag() {
    let scratch = state_scratch();
    let acked = format!("{}\n", told(0, 9, "acked")).into_bytes();
    let peer = answering(scratch.path(), vec![acked.clone(), acked.clone()], |_| {});
    let mut remote = remote(scratch.path());
    assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
    let mut ended = Vec::new();
    remote.step(&mut ended);
    assert_eq!(ended, [(0, Outcome::Acked)]);
    let repeated = remote.call(asked(Op::Fill, 2, 1));
    assert!(
        repeated.as_ref().is_err_and(|error| error.contains("id 0")),
        "{repeated:?}"
    );
    drop(remote);
    let heard = peer.join().unwrap();
    let sent =
        [(0, 1), (1, 2)].map(|(id, key)| request_line(id, "run", 4, asked(Op::Fill, key, 1)));
    assert_eq!(heard[1..], sent, "{heard:?}");
    let tagged = state_scratch();
    let peer = answering(tagged.path(), vec![acked], |_| {});
    let mut remote = self::remote(tagged.path());
    assert_eq!(remote.start(7, asked(Op::Fill, 1, 1)), None);
    let mut ended = Vec::new();
    remote.step(&mut ended);
    assert_eq!(ended, [(7, Outcome::Acked)]);
    drop(remote);
    peer.join().unwrap();
}

#[test]
fn a_connect_dials_a_missing_or_stale_socket_again_until_its_limit() {
    let scratch = state_scratch();
    let stale = scratch.path().join("stale");
    std::fs::create_dir(&stale).unwrap();
    drop(UnixListener::bind(stale.join(SOCKET)).unwrap());
    for dir in [scratch.path().to_owned(), stale] {
        let readings = Arc::new(AtomicU64::new(0));
        let read = Arc::clone(&readings);
        let mut tick = ticking(10);
        let clock = move || {
            read.fetch_add(1, Ordering::Relaxed);
            tick()
        };
        let span = Duration::from_micros(1_000);
        let refused = Remote::connect(&dir, ("run", 4, 9), 8, (clock, span)).err();
        assert!(
            refused
                .as_ref()
                .is_some_and(|error| error.contains("limit")),
            "{refused:?}"
        );
        assert!(readings.load(Ordering::Relaxed) > 3);
    }
    let late = scratch.path().join("late");
    std::fs::create_dir(&late).unwrap();
    let there = late.clone();
    let (clock, shift) = shifted();
    let peer = std::thread::spawn(move || {
        for _ in 0..3 {
            shift.add_and_read_again(0);
        }
        answering(&there, Vec::new(), |_| {}).join().unwrap()
    });
    let connected = Remote::connect(&late, ("run", 4, 9), 8, (clock, LIMIT));
    assert!(connected.is_ok(), "{:?}", connected.err());
    drop(connected);
    assert_eq!(peer.join().unwrap().len(), 1);
}

#[test]
fn a_socket_path_too_long_or_holding_a_nul_is_refused_before_a_dial() {
    use std::os::unix::ffi::OsStringExt;
    let scratch = state_scratch();
    let silent = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let mut nul = scratch.path().join(SOCKET).into_os_string().into_vec();
    nul.extend_from_slice(b"\0/x");
    let nul = std::path::PathBuf::from(std::ffi::OsString::from_vec(nul));
    let long = scratch.path().join("d".repeat(120));
    for dir in [nul, long] {
        let span = Duration::from_micros(1_000);
        let refused = Remote::connect(&dir, ("run", 4, 9), 8, (ticking(10), span)).err();
        assert!(
            refused
                .as_ref()
                .is_some_and(|error| error.contains("InvalidInput")),
            "{refused:?}"
        );
    }
    drop(silent);
}

#[test]
fn each_wait_of_a_remote_ends_at_its_limit() {
    let scratch = state_scratch();
    let silent = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let called = Remote::connect(
        scratch.path(),
        ("run", 4, 9),
        8,
        (ticking(10), Duration::from_micros(1_000)),
    )
    .err();
    assert!(
        called.as_ref().is_some_and(|error| error.contains("limit")),
        "{called:?}"
    );
    drop(silent);
}

fn shifted() -> (impl FnMut() -> Option<u64> + Send + 'static, Shift) {
    shifted_over(clock_us)
}

fn shifted_over(
    mut base: impl FnMut() -> Option<u64> + Send + 'static,
) -> (impl FnMut() -> Option<u64> + Send + 'static, Shift) {
    let shift = Shift(Arc::new(std::sync::Mutex::new([0; 3])));
    let read = shift.clone();
    let clock = move || {
        let mut held = read.0.lock().unwrap();
        let [offset, stride, readings] = &mut *held;
        *readings += 1;
        let reading = base()? + *offset;
        *offset += *stride;
        Some(reading)
    };
    (clock, shift)
}

#[derive(Clone)]
struct Shift(Arc<std::sync::Mutex<[u64; 3]>>);

impl Shift {
    fn stride(&self, us: u64) {
        self.0.lock().unwrap()[1] = us;
    }

    fn add(&self, us: u64) -> u64 {
        let mut held = self.0.lock().unwrap();
        held[0] += us;
        held[2]
    }

    fn readings(&self) -> u64 {
        self.0.lock().unwrap()[2]
    }

    fn read_past(&self, seen: u64) {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while self.readings() <= seen {
            assert!(std::time::Instant::now() < end, "the client read no clock");
            std::thread::yield_now();
        }
    }

    fn add_and_read_again(&self, us: u64) {
        let seen = self.add(us);
        self.read_past(seen);
    }
}

/// The server thread of one connection treats line 0 as the probe and uses `replies[n - 1]` for line `n > 0`. It calls `before(n)` before writing each available answer and returns the lines it read on EOF or read error.
fn answering(
    dir: &Path,
    replies: Vec<Vec<u8>>,
    mut before: impl FnMut(usize) + Send + 'static,
) -> std::thread::JoinHandle<Vec<String>> {
    let listener = UnixListener::bind(dir.join(SOCKET)).unwrap();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut heard = Vec::new();
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            let answer = match heard.len() {
                0 => answered_ahead_of_any_op(line.trim_end()).map(String::into_bytes),
                at => replies.get(at - 1).cloned(),
            };
            heard.push(std::mem::take(&mut line));
            if let Some(answer) = answer {
                before(heard.len() - 1);
                let _ = (&stream).write_all(&answer);
            }
        }
        heard
    })
}

/// The two clock shifts put the call past the connect deadline. The peer holds each answer until the client reads the clock again, so a read retry checks the call's own deadline.
#[test]
fn each_operation_of_a_remote_waits_its_own_span_from_its_start() {
    let scratch = state_scratch();
    let (clock, shift) = shifted();
    let step = u64::try_from(LIMIT.as_micros()).unwrap() / 10 * 9;
    let acked = format!("{}\n", told(0, 9, "acked")).into_bytes();
    let peer = answering(scratch.path(), vec![acked], move |_| {
        shift.add_and_read_again(step);
    });
    let connected = Remote::connect(scratch.path(), ("run", 4, 9), 8, (clock, LIMIT));
    let called = connected.and_then(|mut remote| remote.call(asked(Op::Fill, 1, 1)));
    assert_eq!(called.map(|reply| reply.replied), Ok(Replied::Acked));
    assert_eq!(peer.join().unwrap().len(), 2);
}

#[test]
fn a_step_past_its_limit_ends_the_remote_for_a_later_call() {
    let scratch = state_scratch();
    let (clock, shift) = shifted();
    let past = 2 * u64::try_from(LIMIT.as_micros()).unwrap();
    let acked = format!("{}\n", told(0, 9, "acked")).into_bytes();
    let peer = answering(scratch.path(), vec![acked.clone(), acked], move |at| {
        if at == 1 {
            shift.add_and_read_again(past);
        }
    });
    let mut remote = Remote::connect(scratch.path(), ("run", 4, 9), 8, (clock, LIMIT)).unwrap();
    assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
    let mut ended = Vec::new();
    remote.step(&mut ended);
    assert_eq!(ended, [(0, Outcome::Error)]);
    let later = remote.call(asked(Op::Fill, 2, 1));
    assert!(
        later.as_ref().is_err_and(|error| error.contains("earlier")),
        "{later:?}"
    );
    drop(remote);
    assert_eq!(peer.join().unwrap().len(), 2);
}

/// A reply of the request's own id after the deadline leaves the call timed out, and `Remote` rejects the later call locally.
#[test]
fn a_reply_of_its_own_id_past_the_limit_ends_the_remote() {
    let scratch = state_scratch();
    let (clock, shift) = shifted();
    let past = 2 * u64::try_from(LIMIT.as_micros()).unwrap();
    let acked = format!("{}\n", told(0, 9, "acked")).into_bytes();
    let peer = answering(scratch.path(), vec![acked.clone(), acked], move |at| {
        if at == 1 {
            shift.add_and_read_again(past);
        }
    });
    let mut remote = Remote::connect(scratch.path(), ("run", 4, 9), 8, (clock, LIMIT)).unwrap();
    let late = remote.call(asked(Op::Fill, 1, 1));
    assert!(
        late.as_ref().is_err_and(|error| error.contains("limit")),
        "{late:?}"
    );
    let later = remote.call(asked(Op::Fill, 2, 1));
    assert!(
        later.as_ref().is_err_and(|error| error.contains("earlier")),
        "{later:?}"
    );
    drop(remote);
    assert_eq!(peer.join().unwrap().len(), 2);
}

type Unread<'s> = (
    std::sync::mpsc::Sender<std::sync::mpsc::Sender<usize>>,
    std::thread::ScopedJoinHandle<'s, Vec<u8>>,
    std::time::Instant,
);

fn send_buffer() -> usize {
    let (socket, _peer) = UnixStream::pair().unwrap();
    let mut size: libc::c_int = 0;
    let mut length = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: `socket` keeps the descriptor open throughout the `getsockopt` call. `size` is a `c_int`, the type of `SO_SNDBUF`, and `length` holds its size.
    let read = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&raw mut size).cast(),
            &raw mut length,
        )
    };
    assert_eq!(read, 0, "the read of a socket's send buffer");
    usize::try_from(size).unwrap()
}

/// The longest run that a full-socket case builds, in bytes.
const MOST_RUN: usize = 64 << 20;

/// For a default send buffer of `buffer` bytes, the run length is the larger of `3 * buffer + 1` bytes and 4 MiB.
///
/// # Errors
///
/// Returns a message that names `buffer` where `3 * buffer + 1` exceeds `MOST_RUN` or overflows `usize`.
fn past_three_buffers(buffer: usize) -> Result<usize, String> {
    let thrice = buffer.checked_mul(3);
    let past = thrice.and_then(|thrice| thrice.checked_add(1));
    match past {
        Some(past) if past <= MOST_RUN => Ok(past.max(4 << 20)),
        _ => Err(format!(
            "the case builds a run of {MOST_RUN} bytes at most, and a default send buffer of {buffer} bytes needs a longer one"
        )),
    }
}

/// Builds the run for this host's default send buffer.
///
/// # Panics
///
/// Panics with the error of `past_three_buffers` ahead of the run's allocation.
fn run_past_three_buffers() -> String {
    let length = past_three_buffers(send_buffer());
    "r".repeat(length.unwrap_or_else(|refused| panic!("premise: {refused}")))
}

#[test]
fn a_full_socket_request_is_longer_than_three_send_buffers_up_to_its_budget() {
    assert_eq!(past_three_buffers(212_992), Ok(4 << 20));
    let largest = (MOST_RUN - 1) / 3;
    assert_eq!(past_three_buffers(largest), Ok(MOST_RUN));
    for buffer in [
        0,
        212_992,
        (4 << 20) / 3,
        (4 << 20) / 3 + 1,
        2 << 20,
        largest,
    ] {
        let line = past_three_buffers(buffer).unwrap();
        assert!(
            buffer.checked_mul(3).is_some_and(|thrice| thrice < line) && line <= MOST_RUN,
            "a send buffer of {buffer} bytes gets a request of {line}"
        );
    }
}

#[test]
fn a_send_buffer_whose_request_would_pass_the_budget_is_refused_by_its_size() {
    let largest = (MOST_RUN - 1) / 3;
    for buffer in [
        largest + 1,
        32 << 20,
        1 << 30,
        usize::MAX / 3,
        usize::MAX / 3 + 1,
        usize::MAX,
    ] {
        let refused = past_three_buffers(buffer).unwrap_err();
        let named = format!("a default send buffer of {buffer} bytes");
        assert!(refused.contains(&named), "{buffer}: {refused}");
    }
}

/// After answering the probe, the peer waits for drain requests. Each reply reports the cumulative byte count. Dropping the last `hold` sender lets the peer read to EOF and return all bytes after the probe.
fn unread_behind_the_probe<'s>(
    scope: &'s std::thread::Scope<'s, '_>,
    dir: &Path,
    line: usize,
) -> Unread<'s> {
    let buffer = send_buffer();
    assert!(
        buffer.checked_mul(3).is_some_and(|thrice| thrice < line),
        "the case needs a request longer than three times the default send buffer of a UNIX stream socket: the request holds {line} bytes, the buffer {buffer}"
    );
    let listener = UnixListener::bind(dir.join(SOCKET)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let (hold, held) = std::sync::mpsc::channel::<std::sync::mpsc::Sender<usize>>();
    let until = std::time::Instant::now() + Duration::from_secs(30);
    let peer = scope.spawn(move || {
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(std::time::Instant::now() < until, "no client dialed");
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("the accept: {error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        let bound = Some(Duration::from_secs(30));
        stream.set_read_timeout(bound).unwrap();
        let mut reader = BufReader::new(&stream);
        let mut probe = String::new();
        reader.read_line(&mut probe).unwrap();
        let session = answered_ahead_of_any_op(probe.trim_end()).unwrap();
        (&stream).write_all(session.as_bytes()).unwrap();
        let mut read = Vec::new();
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            let drained = match held.recv_timeout(left) {
                Ok(drained) => drained,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(error) => panic!("the peer heard no drain request and no end: {error}"),
            };
            stream.set_nonblocking(true).unwrap();
            let _ = std::io::Read::read_to_end(&mut reader, &mut read);
            stream.set_nonblocking(false).unwrap();
            let _ = drained.send(read.len());
        }
        std::io::Read::read_to_end(&mut reader, &mut read).unwrap();
        read
    });
    (hold, peer, until)
}

fn received<T>(
    begun: &std::sync::mpsc::Receiver<std::time::Instant>,
    told: &std::sync::mpsc::Receiver<T>,
) -> T {
    use std::sync::mpsc::RecvTimeoutError;
    let bound = Duration::from_secs(30);
    let start = match begun.recv_timeout(bound) {
        Ok(start) => start,
        Err(RecvTimeoutError::Timeout) => {
            panic!("the worker's send did not start inside {bound:?}")
        }
        Err(RecvTimeoutError::Disconnected) => panic!("the worker ended ahead of its send"),
    };
    let left = (start + bound).saturating_duration_since(std::time::Instant::now());
    match told.recv_timeout(left) {
        Ok(found) => found,
        Err(RecvTimeoutError::Timeout) => {
            panic!("the worker gave no result inside {bound:?} of its send's start")
        }
        Err(RecvTimeoutError::Disconnected) => panic!("the worker ended with no result"),
    }
}

fn drain_answer(told: &std::sync::mpsc::Receiver<usize>, until: std::time::Instant) -> usize {
    let left = until.saturating_duration_since(std::time::Instant::now());
    (told.recv_timeout(left)).expect("the peer's count behind a drain")
}

/// The owner pauses reads after the probe, so the oversized request fills the socket buffers. When the send times out mid-line, `Remote` rejects the next call locally.
#[test]
fn a_send_that_ends_part_written_ends_the_remote() {
    let scratch = state_scratch();
    let dir = scratch.path().to_owned();
    let (tell, told) = std::sync::mpsc::channel();
    let (begin, begun) = std::sync::mpsc::channel();
    let (started, readings, later, line, rest) = std::thread::scope(|scope| {
        scope.spawn(move || {
            let run = run_past_three_buffers();
            let (hold, peer, _) = unread_behind_the_probe(scope, &dir, run.len());
            let (clock, shift) = shifted();
            let mut remote = Remote::connect(&dir, (&run, 4, 9), 8, (clock, LIMIT)).unwrap();
            shift.stride(u64::try_from(LIMIT.as_micros()).unwrap() / 2);
            let line = request_line(0, &run, 4, asked(Op::Fill, 1, 1));
            let before = shift.readings();
            let _ = begin.send(std::time::Instant::now());
            let started = remote.start(0, asked(Op::Fill, 1, 1));
            let readings = shift.readings() - before;
            let later = remote.call(asked(Op::Fill, 2, 1));
            drop(remote);
            drop(hold);
            let rest = peer.join().unwrap();
            let _ = tell.send((started, readings, later, line, rest));
        });
        received(&begun, &told)
    });
    assert_eq!(started, Some(Outcome::Error));
    assert_eq!(readings, 3, "the send's start, its one write and its end");
    assert!(
        later.as_ref().is_err_and(|error| error.contains("earlier")),
        "{later:?}"
    );
    assert!(
        !rest.is_empty() && rest.len() < line.len(),
        "{}",
        rest.len()
    );
    assert!(line.as_bytes().starts_with(&rest));
}

/// Each clock reading advances simulated time by a quarter of the limit. The reading before the third write triggers a peer drain, so the third write delivers bytes after the second write times out.
#[test]
fn a_send_to_a_full_socket_writes_again_behind_a_timed_out_write_and_the_reading_at_its_end_ends_it()
 {
    let scratch = state_scratch();
    let dir = scratch.path().to_owned();
    let (tell, told) = std::sync::mpsc::channel();
    let (begin, begun) = std::sync::mpsc::channel();
    let (sent, readings, behind, all, line) = std::thread::scope(|scope| {
        scope.spawn(move || {
            let run = run_past_three_buffers();
            let (hold, peer, until) = unread_behind_the_probe(scope, &dir, run.len());
            let limit = u64::try_from(LIMIT.as_micros()).unwrap();
            let read = Arc::new(AtomicU64::new(0));
            let drained = Arc::new(std::sync::Mutex::new((u64::MAX, 0)));
            let (count, drain, asked_of) = (read.clone(), drained.clone(), hold.clone());
            let made = move || {
                let mut drain = drain.lock().unwrap();
                if count.fetch_add(1, Ordering::SeqCst) == drain.0 {
                    let (tell, told) = std::sync::mpsc::channel();
                    asked_of.send(tell).unwrap();
                    drain.1 = drain_answer(&told, until);
                }
                Some(0)
            };
            let (clock, shift) = shifted_over(made);
            shift.stride(limit / 3000);
            let mut remote = Remote::connect(&dir, (&run, 4, 9), 8, (clock, LIMIT)).unwrap();
            shift.stride(limit / 4);
            let line = request_line(0, &run, 4, asked(Op::Fill, 1, 1)).len();
            let before = shift.readings();
            drained.lock().unwrap().0 = read.load(Ordering::SeqCst) + 3;
            let _ = begin.send(std::time::Instant::now());
            let sent = remote.call(asked(Op::Fill, 1, 1)).map(drop);
            let readings = shift.readings() - before;
            drop(remote);
            drop(hold);
            let all = peer.join().unwrap().len();
            let behind = drained.lock().unwrap().1;
            let _ = tell.send((sent, readings, behind, all, line));
        });
        received(&begun, &told)
    });
    assert_eq!(
        sent,
        Err("the owner did not answer inside the limit".to_owned())
    );
    assert_eq!(
        readings, 5,
        "the send's start, its three writes and the reading at its end"
    );
    assert!(
        0 < behind && behind < all && all < line,
        "the peer read {behind} bytes behind the second write's timeout and {all} in all, of a line of {line}"
    );
}

#[test]
fn a_send_to_a_full_socket_completes_its_line_where_the_peer_drains_behind_a_timed_out_write() {
    let scratch = state_scratch();
    let dir = scratch.path().to_owned();
    let (tell, told) = std::sync::mpsc::channel();
    let (begin, begun) = std::sync::mpsc::channel();
    let (started, counts, whole, line) = std::thread::scope(|scope| {
        scope.spawn(move || {
            let run = run_past_three_buffers();
            let (hold, peer, until) = unread_behind_the_probe(scope, &dir, run.len());
            let limit = u64::try_from(LIMIT.as_micros()).unwrap();
            let read = Arc::new(AtomicU64::new(0));
            let drained = Arc::new(std::sync::Mutex::new((u64::MAX, Vec::new())));
            let (count, drain, asked_of) = (read.clone(), drained.clone(), hold.clone());
            let made = move || {
                let mut drain = drain.lock().unwrap();
                if count.fetch_add(1, Ordering::SeqCst) >= drain.0 {
                    let (tell, told) = std::sync::mpsc::channel();
                    asked_of.send(tell).unwrap();
                    drain.1.push(drain_answer(&told, until));
                }
                Some(0)
            };
            let (clock, shift) = shifted_over(made);
            shift.stride(limit / 3000);
            let mut remote = Remote::connect(&dir, (&run, 4, 9), 8, (clock, LIMIT)).unwrap();
            let line = request_line(0, &run, 4, asked(Op::Fill, 1, 1));
            drained.lock().unwrap().0 = read.load(Ordering::SeqCst) + 3;
            let _ = begin.send(std::time::Instant::now());
            let started = remote.start(0, asked(Op::Fill, 1, 1));
            drop(remote);
            drop(hold);
            let whole = peer.join().unwrap() == line.as_bytes();
            let counts = std::mem::take(&mut drained.lock().unwrap().1);
            let _ = tell.send((started, counts, whole, line.len()));
        });
        received(&begun, &told)
    });
    assert_eq!(
        started, None,
        "the request stands pending behind its whole line"
    );
    assert!(whole, "the peer read the request's whole line");
    let behind = counts.first().copied().unwrap_or(0);
    assert!(
        0 < behind && behind < line,
        "the peer read {behind} bytes behind the second write's timeout, of a line of {line}"
    );
    let grew = counts.windows(2).all(|pair| pair[0] < pair[1]);
    assert!(
        grew && counts.last() < Some(&line),
        "the peer's counts at each drain: {counts:?}"
    );
}

/// The owner answers the session check and then stays connected and silent. The clock passes the span after the first send, so the step ends at the operation's own limit; a send whose second clock reading is past its end writes nothing.
#[test]
fn an_operation_on_a_silent_owner_ends_at_its_own_limit() {
    let span = u64::try_from(LIMIT.as_micros()).unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    let scratch = private_scratch();
    let dirs = ["waited", "expired"].map(|name| scratch.path().join(name));
    for dir in &dirs {
        std::fs::create_dir(dir).unwrap();
    }
    let [waited, expired] = dirs;
    std::thread::spawn(move || {
        let (clock, shift) = shifted();
        let peer = answering(&waited, Vec::new(), |_| {});
        let mut remote = Remote::connect(&waited, ("run", 4, 9), 8, (clock, LIMIT)).unwrap();
        let started = remote.start(0, asked(Op::Fill, 1, 1));
        shift.add(2 * span);
        let mut ended = Vec::new();
        remote.step(&mut ended);
        let later = remote.start(1, asked(Op::Fill, 2, 1));
        drop(remote);
        let (clock, shift) = shifted();
        let unsent = answering(&expired, Vec::new(), |_| {});
        let mut remote = Remote::connect(&expired, ("run", 4, 9), 8, (clock, LIMIT)).unwrap();
        shift.stride(2 * span);
        let past = remote.start(0, asked(Op::Fill, 1, 1));
        drop(remote);
        let heard = (peer.join().unwrap(), unsent.join().unwrap());
        let _ = tell.send((started, ended, later, past, heard));
    });
    let (started, ended, later, past, heard) = told.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(
        (started, later, past),
        (None, Some(Outcome::Error), Some(Outcome::Error))
    );
    assert_eq!(ended, [(0, Outcome::Error)]);
    assert_eq!((heard.0.len(), heard.1.len()), (2, 1), "{heard:?}");
}

#[test]
fn a_connect_to_a_full_backlog_ends_at_its_limit() {
    let scratch = state_scratch();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    // SAFETY: `listener` keeps the socket descriptor open throughout the `listen` call.
    assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 0) }, 0);
    let _queued = UnixStream::connect(scratch.path().join(SOCKET)).unwrap();
    let dir = scratch.path().to_owned();
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let connected = Remote::connect(
            &dir,
            ("run", 4, 9),
            8,
            (ticking(10), Duration::from_micros(1_000)),
        );
        let _ = tell.send(connected.err());
    });
    let error = told.recv_timeout(std::time::Duration::from_secs(30));
    assert!(
        error
            .as_ref()
            .is_ok_and(|error| error.as_ref().is_some_and(|error| error.contains("limit"))),
        "{error:?}"
    );
    drop(listener);
}

struct Held(Option<Outcome>, Vec<u64>);

impl Ops for Held {
    fn start(&mut self, id: u64, _: Request) -> Option<Outcome> {
        self.1.push(id);
        self.0
    }

    fn settle(&mut self, _: &mut Vec<(u64, Outcome)>) {}
}

fn filled() -> Request {
    Request {
        op: Op::Fill,
        key: 5,
        version: 6,
        class: 1,
    }
}

#[test]
fn the_request_and_reply_lines_keep_their_bytes() {
    let line =
        r#"{"form":1,"id":3,"run":"run","cycle":4,"op":"fill","key":5,"version":6,"class":1}"#;
    assert_eq!(request_line(3, "run", 4, filled()), format!("{line}\n"));
    let mut desk = Desk::new("run", 4, 9);
    let acked = desk.request(line, &mut Held(Some(Outcome::Acked), Vec::new()));
    let told = r#"{"form":1,"id":3,"session":9,"outcome":"acked","version":null,"at_us":null,"host_time":null,"bytes":null}"#;
    assert_eq!(acked, Ok(Some(format!("{told}\n"))));
    assert_eq!(parse_reply(told, 3).unwrap().replied, Replied::Acked);
    let read = line.replace("\"fill\"", "\"read\"");
    assert_eq!(desk.request(&read, &mut Held(None, Vec::new())), Ok(None));
    let verified = Verified {
        version: 6,
        bytes: vec![0x01, 0xab],
    };
    let hit = r#"{"form":1,"id":3,"session":9,"outcome":"hit","version":6,"at_us":7,"host_time":true,"bytes":"01ab"}"#;
    assert_eq!(
        desk.ended(Outcome::Hit, Some(verified), Some(STAMP)),
        format!("{hit}\n")
    );
    assert_eq!(SOCKET, "owner.sock");
}

#[test]
fn the_session_check_s_request_and_answer_keep_their_bytes() {
    let probe = r#"{"form":1,"id":18446744073709551615,"run":"","cycle":4,"op":"session","key":0,"version":0,"class":0}"#;
    let answer = r#"{"form":1,"id":18446744073709551615,"session":12884901890,"outcome":"foreign","version":null,"at_us":null,"host_time":null,"bytes":null}"#;
    let mut desk = Desk::new("run", 4, ACTIVATED);
    let mut held = Held(Some(Outcome::Acked), Vec::new());
    assert_eq!(
        desk.request(probe, &mut held),
        Ok(Some(format!("{answer}\n")))
    );
    assert!(held.1.is_empty());
    let scratch = state_scratch();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let owner = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        reader.read_line(&mut line).unwrap();
        (&stream)
            .write_all(format!("{answer}\n").as_bytes())
            .unwrap();
        line
    });
    let adopted = Remote::adopt(scratch.path(), ("run", 4), 8, (clock_us, LIMIT));
    assert_eq!(owner.join().unwrap(), format!("{probe}\n"));
    assert!(adopted.is_ok(), "{:?}", adopted.err());
}

#[test]
fn a_get_that_ended_mismatched_is_told_error_with_the_owners_bytes_and_mismatched_with_none() {
    let read = request_line(3, "run", 4, asked(Op::Get, 1, 0));
    let told = |outcome: Outcome, kept: bool| {
        let mut desk = Desk::new("run", 4, 9);
        let mut held = Held(None, Vec::new());
        assert_eq!(desk.request(read.trim_end(), &mut held), Ok(None));
        let verified = kept.then(|| Verified {
            version: 2,
            bytes: vec![1, 2],
        });
        desk.ended(outcome, verified, Some(STAMP))
    };
    let kept = told(Outcome::Mismatched, true);
    assert_eq!(kept, told(Outcome::Error, true));
    let judged = Replied::Hit {
        version: 2,
        bytes: vec![1, 2],
        at_us: Some(7),
        judged_error: true,
    };
    assert_eq!(parse_reply(kept.trim_end(), 3).unwrap().replied, judged);
    let line = r#"{"form":1,"id":3,"session":9,"outcome":"mismatched","version":null,"at_us":null,"host_time":null,"bytes":null}"#;
    assert_eq!(told(Outcome::Mismatched, false), format!("{line}\n"));
    assert_eq!(parse_reply(line, 3).unwrap().replied, Replied::Mismatched);
    let failed = line.replace("\"mismatched\"", "\"error\"");
    assert_eq!(told(Outcome::Error, false), format!("{failed}\n"));
    assert_eq!(parse_reply(&failed, 3).unwrap().replied, Replied::Error);
    let versioned = line.replace("\"version\":null", "\"version\":2");
    for refused in [
        versioned.clone(),
        line.replace("\"bytes\":null", "\"bytes\":\"0102\""),
        versioned.replace("\"bytes\":null", "\"bytes\":\"0102\""),
        line.replace("\"at_us\":null", "\"at_us\":7"),
        line.replace("\"host_time\":null", "\"host_time\":true"),
    ] {
        assert_ne!(refused, line);
        assert!(parse_reply(&refused, 3).is_err(), "{refused}");
    }
}

#[test]
fn a_get_the_owner_judged_mismatched_ends_mismatched_at_the_remote_with_or_without_its_bytes() {
    let scratch = state_scratch();
    let read = request_line(0, "run", 4, asked(Op::Get, 1, 0));
    let told = |outcome: Outcome, verified: Option<Verified>| {
        let mut desk = Desk::new("run", 4, 9);
        let mut held = Held(None, Vec::new());
        assert_eq!(desk.request(read.trim_end(), &mut held), Ok(None));
        desk.ended(outcome, verified, None).into_bytes()
    };
    let kept = |bytes: &[u8]| {
        Some(Verified {
            version: 2,
            bytes: bytes.to_vec(),
        })
    };
    let cases = [
        (Outcome::Mismatched, None, Outcome::Mismatched),
        (Outcome::Mismatched, kept(&[]), Outcome::Mismatched),
        (Outcome::Mismatched, kept(&[1, 2]), Outcome::Mismatched),
        (Outcome::Error, None, Outcome::Error),
        (Outcome::Hit, kept(&[1, 2]), Outcome::Hit),
    ];
    let replies = (cases.iter())
        .map(|(outcome, verified, _)| told(*outcome, verified.clone()))
        .collect();
    let peer = peer(scratch.path(), replies);
    for (judged, verified, settled) in &cases {
        let mut asking = remote(scratch.path());
        assert_eq!(asking.start(5, asked(Op::Get, 1, 0)), None);
        let mut ended = Vec::new();
        asking.step(&mut ended);
        assert_eq!(ended, [(5, *settled)], "{judged:?} {verified:?}");
    }
    peer.join().unwrap();
}

#[test]
fn a_read_that_ended_complete_under_its_key_answers_hit_and_any_other_answers_error() {
    let mut desk = Desk::new("run", 4, 9);
    let read = request_line(3, "run", 4, asked(Op::Get, 1, 0));
    let mut held = Held(None, Vec::new());
    let verified = Verified {
        version: 2,
        bytes: vec![1, 2],
    };
    assert_eq!(desk.request(read.trim_end(), &mut held), Ok(None));
    let mismatched = desk.ended(Outcome::Error, Some(verified), Some(STAMP));
    let hit = Replied::Hit {
        version: 2,
        bytes: vec![1, 2],
        at_us: Some(7),
        judged_error: true,
    };
    assert_eq!(parse_reply(mismatched.trim_end(), 3).unwrap().replied, hit);
    assert_eq!(desk.request(read.trim_end(), &mut held), Ok(None));
    let unverified = desk.ended(Outcome::Hit, None, Some(STAMP));
    assert_eq!(
        parse_reply(unverified.trim_end(), 3).unwrap().replied,
        Replied::Error
    );
    assert_eq!(desk.request(read.trim_end(), &mut held), Ok(None));
    let verified = Verified {
        version: 2,
        bytes: vec![1, 2],
    };
    let untimed = desk.ended(Outcome::Hit, Some(verified), None);
    assert_eq!(
        parse_reply(untimed.trim_end(), 3).unwrap().replied,
        Replied::Hit {
            version: 2,
            bytes: vec![1, 2],
            at_us: None,
            judged_error: false,
        },
        "a verified read with no clock reading is a hit"
    );
}

#[test]
fn the_owner_answers_another_run_or_cycle_foreign_and_refuses_another_form_or_op() {
    let mut desk = Desk::new("run", 4, 9);
    let mut held = Held(Some(Outcome::Acked), Vec::new());
    for line in [
        request_line(3, "other", 4, filled()),
        request_line(3, "run", 5, filled()),
    ] {
        let told = desk.request(line.trim_end(), &mut held).unwrap().unwrap();
        assert_eq!(
            parse_reply(told.trim_end(), 3).unwrap().replied,
            Replied::Foreign
        );
    }
    let line = request_line(3, "run", 4, filled());
    assert!(
        desk.request(&line.replace("\"form\":1", "\"form\":2"), &mut held)
            .is_err()
    );
    assert!(
        desk.request(&line.replace("\"fill\"", "\"served\""), &mut held)
            .is_err()
    );
    assert!(held.1.is_empty());
    let mut busy = Held(None, Vec::new());
    assert_eq!(desk.request(line.trim_end(), &mut busy), Ok(None));
    assert!(desk.request(line.trim_end(), &mut busy).is_err());
    assert_eq!(busy.1, [3]);
}

#[test]
fn bind_replaces_a_stale_socket_and_keeps_any_other_entry() {
    let scratch = state_scratch();
    drop(UnixListener::bind(scratch.path().join(SOCKET)).unwrap());
    let server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    drop(server);
    std::fs::write(scratch.path().join(SOCKET), b"kept").unwrap();
    let refused = Server::bind(scratch.path(), Desk::new("run", 4, 9)).err();
    assert_eq!(
        refused.map(|error| error.kind()),
        Some(std::io::ErrorKind::AlreadyExists)
    );
    assert_eq!(std::fs::read(scratch.path().join(SOCKET)).unwrap(), b"kept");
}

#[test]
fn the_socket_s_mode_is_set_on_the_bound_socket_and_a_link_at_its_name_is_refused_unfollowed() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = state_scratch();
    let server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    let named = std::fs::symlink_metadata(scratch.path().join(SOCKET)).unwrap();
    assert_eq!(named.permissions().mode() & 0o777, 0o600);
    drop(server);
    let target = scratch.path().join("target.sock");
    let other = UnixListener::bind(&target).unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
    let link = scratch.path().join("linked");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let refused = super::channel::socket_held(&link).map(drop);
    assert_eq!(
        refused.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::AlreadyExists)
    );
    let mode = std::fs::metadata(&target).unwrap().permissions().mode();
    assert_eq!(
        mode & 0o777,
        0o644,
        "the link's target socket keeps its mode"
    );
    drop(other);
    let source = include_str!("channel.rs");
    let bind = &source[source.find("\n    pub(crate) fn bind(").unwrap()..];
    let bind = &bind[..bind.find("\n    }\n").unwrap()];
    assert_eq!(bind.matches("set_permissions").count(), 0, "{bind}");
    assert_eq!(
        bind.matches("let entry = socket_held(&path)?;").count(),
        1,
        "{bind}"
    );
}

#[test]
fn socket_held_on_a_thread_with_a_descriptor_table_of_its_own_sets_the_mode_of_the_socket_it_opened()
 {
    use std::os::unix::fs::PermissionsExt;
    let scratch = state_scratch();
    let (path, other) = (scratch.path().join(SOCKET), scratch.path().join("other"));
    let listener = UnixListener::bind(&path).unwrap();
    let mode = |path: &Path| {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(&other, b"sentinel").unwrap();
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o644)).unwrap();
    let at = path.clone();
    // The socket's entry opens at the number that the leader's table gives the sentinel.
    let act = move |number| {
        let entry = super::channel::socket_held(&at);
        entry.map(|entry| entry.as_raw_fd() == number)
    };
    let Some(held) = super::commands_tests::with_private_descriptor_table(&other, act) else {
        return;
    };
    assert_eq!(held.map_err(|error| error.kind()), Ok(true));
    assert_eq!(
        mode(&path),
        0o600,
        "the socket the thread opened takes the mode"
    );
    assert_eq!(
        mode(&other),
        0o644,
        "the leader's file at that number keeps its mode"
    );
    drop(listener);
}

#[test]
fn a_server_s_drop_leaves_an_entry_that_took_its_socket_s_name() {
    use std::os::unix::fs::MetadataExt;
    let scratch = state_scratch();
    let path = scratch.path().join(SOCKET);
    let server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    std::fs::rename(&path, scratch.path().join("moved.sock")).unwrap();
    std::fs::write(&path, b"kept").unwrap();
    drop(server);
    assert_eq!(std::fs::read(&path).unwrap(), b"kept");
    std::fs::remove_file(&path).unwrap();
    let server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    std::fs::rename(&path, scratch.path().join("moved-again.sock")).unwrap();
    let other = UnixListener::bind(&path).unwrap();
    let identity = |meta: std::fs::Metadata| (meta.dev(), meta.ino());
    let taken = identity(std::fs::symlink_metadata(&path).unwrap());
    drop(server);
    let stands = std::fs::symlink_metadata(&path).map(identity).ok();
    assert_eq!(stands, Some(taken), "another socket at the name stays");
    drop(other);
    std::fs::remove_file(&path).unwrap();
    let server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    drop(server);
    assert!(
        std::fs::symlink_metadata(&path).is_err(),
        "its own socket is removed"
    );
}

fn turns(server: &mut Server, ops: &mut Held) {
    for _ in 0..64 {
        server.turn(ops).unwrap();
    }
}

fn client(dir: &Path) -> UnixStream {
    let stream = UnixStream::connect(dir.join(SOCKET)).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(30)))
        .unwrap();
    stream
}

#[test]
fn a_request_of_its_bound_is_served_and_one_past_it_ends_the_connection() {
    let scratch = state_scratch();
    let mut server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    let mut held = Held(Some(Outcome::Acked), Vec::new());
    let line = request_line(3, "run", 4, filled());
    let padded = format!("{:1024}\n", line.trim_end());
    let mut fits = client(scratch.path());
    fits.write_all(padded.as_bytes()).unwrap();
    turns(&mut server, &mut held);
    let mut reply = String::new();
    BufReader::new(&fits).read_line(&mut reply).unwrap();
    assert_eq!(
        parse_reply(reply.trim_end(), 3).unwrap().replied,
        Replied::Acked
    );
    // `_kept` holds the socket open after `drop(fits)`, so `shutdown` causes the server's EOF.
    let _kept = fits.try_clone().unwrap();
    fits.shutdown(Shutdown::Both).unwrap();
    drop(fits);
    turns(&mut server, &mut held);
    let mut over = client(scratch.path());
    let past = format!("{:1025}", line.trim_end());
    over.write_all(past.as_bytes()).unwrap();
    turns(&mut server, &mut held);
    assert_eq!(std::io::Read::read(&mut over, &mut [0u8; 8]).unwrap(), 0);
    assert_eq!(
        held.1,
        [3],
        "the request past the bound starts no operation"
    );
}

#[test]
fn a_reply_for_a_client_that_left_reaches_only_that_client() {
    let scratch = state_scratch();
    let mut server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    let mut held = Held(None, Vec::new());
    let mut left = client(scratch.path());
    left.write_all(request_line(3, "run", 4, filled()).as_bytes())
        .unwrap();
    turns(&mut server, &mut held);
    // `_kept` holds the socket open after `drop(left)`, so `shutdown` makes the server's reply write fail.
    let _kept = left.try_clone().unwrap();
    left.shutdown(Shutdown::Both).unwrap();
    drop(left);
    let mut next = client(scratch.path());
    next.write_all(request_line(4, "run", 4, filled()).as_bytes())
        .unwrap();
    server.ended(Outcome::Acked, None, None);
    turns(&mut server, &mut held);
    server.ended(Outcome::Acked, None, None);
    turns(&mut server, &mut held);
    let mut reader = BufReader::new(&next);
    let mut reply = String::new();
    reader.read_line(&mut reply).unwrap();
    assert_eq!(
        parse_reply(reply.trim_end(), 4).unwrap().replied,
        Replied::Acked
    );
    // Each connection carries only its own reply.
    next.set_nonblocking(true).unwrap();
    let more = reader.fill_buf().map(<[u8]>::len);
    assert_eq!(
        more.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::WouldBlock)
    );
    assert_eq!(held.1, [3, 4]);
}

#[test]
fn a_client_of_another_session_starts_no_operation() {
    let scratch = state_scratch();
    let mut server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let ended = Arc::clone(&done);
    let owner = std::thread::spawn(move || {
        let mut held = Held(Some(Outcome::Acked), Vec::new());
        while !ended.load(Ordering::Relaxed) {
            server.turn(&mut held).unwrap();
            std::thread::yield_now();
        }
        held.1
    });
    let stale = Remote::connect(scratch.path(), ("run", 4, 8), 8, (clock_us, LIMIT))
        .and_then(|mut remote| remote.call(filled()));
    done.store(true, Ordering::Relaxed);
    assert!(
        stale.as_ref().is_err_and(|error| error.contains("session")),
        "{stale:?}"
    );
    assert_eq!(owner.join().unwrap(), Vec::<u64>::new());
}

#[test]
fn the_session_check_is_answered_ahead_of_the_op_table_and_starts_no_operation() {
    let scratch = state_scratch();
    let mut server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let ended = Arc::clone(&done);
    let owner = std::thread::spawn(move || {
        let mut held = Held(Some(Outcome::Acked), Vec::new());
        while !ended.load(Ordering::Relaxed) {
            server.turn(&mut held).unwrap();
            std::thread::yield_now();
        }
        held.1
    });
    let connected = Remote::connect(scratch.path(), ("run", 4, 9), 8, (clock_us, LIMIT));
    done.store(true, Ordering::Relaxed);
    assert!(connected.is_ok(), "{:?}", connected.err());
    assert_eq!(owner.join().unwrap(), Vec::<u64>::new());
    let mut desk = Desk::new("run", 4, 9);
    let session = request_line(3, "run", 4, filled()).replace("\"fill\"", "\"session\"");
    let mut held = Held(Some(Outcome::Acked), Vec::new());
    assert!(desk.request(session.trim_end(), &mut held).is_err());
    assert!(held.1.is_empty());
}

#[test]
fn adopt_takes_the_owner_s_session_from_the_session_check_and_holds_later_replies_to_it() {
    let scratch = state_scratch();
    let mut server = Server::bind(scratch.path(), Desk::new("run", 4, ACTIVATED)).unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let ended = Arc::clone(&done);
    let owner = std::thread::spawn(move || {
        let mut held = Held(Some(Outcome::Acked), Vec::new());
        while !ended.load(Ordering::Relaxed) {
            server.turn(&mut held).unwrap();
            std::thread::yield_now();
        }
        held.1
    });
    let adopted = Remote::adopt(scratch.path(), ("run", 4), 8, (clock_us, LIMIT))
        .and_then(|mut remote| remote.call(filled()));
    done.store(true, Ordering::Relaxed);
    assert_eq!(
        adopted.map(|reply| (reply.session, reply.replied)),
        Ok((ACTIVATED, Replied::Acked))
    );
    assert_eq!(owner.join().unwrap(), vec![0]);
    let other = state_scratch();
    let listener = UnixListener::bind(other.path().join(SOCKET)).unwrap();
    let peer = std::thread::spawn(move || {
        let (stream, mut reader) = probed_under(&listener, ACTIVATED);
        let mut request = String::new();
        reader.read_line(&mut request).unwrap();
        let reply = format!("{}\n", told(0, ACTIVATED + 1, "acked"));
        (&stream).write_all(reply.as_bytes()).unwrap();
        reader.lines().map_while(Result::ok).count()
    });
    let mixed = Remote::adopt(other.path(), ("run", 4), 8, (clock_us, LIMIT))
        .and_then(|mut remote| remote.call(filled()));
    let another = format!("the reply is of session {}", ACTIVATED + 1);
    assert_eq!(mixed.err(), Some(another));
    assert_eq!(peer.join().unwrap(), 0);
    let unactivated = state_scratch();
    let peer = self::peer(unactivated.path(), vec![Vec::new()]);
    let adopted = Remote::adopt(unactivated.path(), ("run", 4), 8, (clock_us, LIMIT)).err();
    assert_eq!(
        adopted,
        Some("the owner answers under session 9, which no tenure activated".to_owned())
    );
    let heard = peer.join().unwrap();
    assert_eq!(
        heard[0][1], "",
        "the peer heard the session check alone: {heard:?}"
    );
}

const ACTIVATED: u64 = (3 << 32) + 2;

#[test]
fn a_failed_receive_ends_the_remote_and_a_later_operation_writes_nothing() {
    let scratch = state_scratch();
    let late = format!("{}\n", told(7, 9, "acked")).into_bytes();
    let peer = peer(scratch.path(), vec![late]);
    let mut remote = remote(scratch.path());
    assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
    let mut ended = Vec::new();
    remote.step(&mut ended);
    assert_eq!(ended, [(0, Outcome::Error)]);
    let later = remote.call(asked(Op::Get, 1, 0));
    assert!(
        later.as_ref().is_err_and(|error| error.contains("earlier")),
        "{later:?}"
    );
    assert_eq!(remote.start(1, asked(Op::Fill, 2, 1)), Some(Outcome::Error));
    drop(remote);
    let heard = peer.join().unwrap();
    assert_eq!(
        heard[0].len(),
        2,
        "the peer heard no request behind the failed one: {heard:?}"
    );
}

#[test]
fn each_reply_to_a_get_and_to_a_write_ends_through_ops_by_its_outcome_version_and_bytes() {
    let scratch = state_scratch();
    let read = |outcome: &str, bytes: &str| {
        let line = told(0, 9, outcome).replace('}', "");
        format!("{line},\"version\":1,\"bytes\":\"{bytes}\"}}\n").into_bytes()
    };
    let bare = |outcome: &str| format!("{}\n", told(0, 9, outcome)).into_bytes();
    let cases = [
        (Op::Get, read("hit", ""), Outcome::Error),
        (Op::Get, read("hit", "0a"), Outcome::Hit),
        (Op::Get, read("error", "0a"), Outcome::Mismatched),
        (Op::Get, read("error", ""), Outcome::Mismatched),
        (Op::Get, bare("mismatched"), Outcome::Mismatched),
        (Op::Get, bare("error"), Outcome::Error),
        (Op::Fill, read("error", "0a"), Outcome::Error),
        (Op::Invalidate, read("error", "0a"), Outcome::Error),
        (Op::Fill, bare("mismatched"), Outcome::Error),
        (Op::Invalidate, bare("mismatched"), Outcome::Error),
    ];
    let mut replies: Vec<Vec<u8>> = cases.iter().map(|(_, reply, _)| reply.clone()).collect();
    replies.push(read("error", "0a"));
    let peer = peer(scratch.path(), replies);
    for (op, reply, outcome) in &cases {
        let mut asking = remote(scratch.path());
        assert_eq!(asking.start(0, asked(*op, 1, 1)), None);
        let mut ended = Vec::new();
        asking.step(&mut ended);
        let reply = String::from_utf8_lossy(reply);
        assert_eq!(ended, [(0, *outcome)], "{op:?} {reply}");
    }
    let completed = remote(scratch.path()).call(asked(Op::Get, 1, 0));
    let judged = Replied::Hit {
        version: 1,
        bytes: vec![0x0a],
        at_us: None,
        judged_error: true,
    };
    assert_eq!(completed.map(|reply| reply.replied), Ok(judged));
    peer.join().unwrap();
}

#[test]
fn a_reply_of_a_kind_the_request_cannot_take_reads_error_through_ops_and_raw_through_call() {
    let scratch = state_scratch();
    let acked = format!("{}\n", told(0, 9, "acked")).into_bytes();
    let miss = format!("{}\n", told(0, 9, "miss")).into_bytes();
    let peer = peer(scratch.path(), vec![acked.clone(), miss, acked]);
    let mut ended = Vec::new();
    let mut read = remote(scratch.path());
    assert_eq!(read.start(0, asked(Op::Get, 1, 0)), None);
    read.step(&mut ended);
    drop(read);
    let mut filled = remote(scratch.path());
    assert_eq!(filled.start(0, asked(Op::Fill, 1, 1)), None);
    filled.step(&mut ended);
    drop(filled);
    assert_eq!(ended, [(0, Outcome::Error), (0, Outcome::Error)]);
    let called = remote(scratch.path()).call(asked(Op::Get, 1, 0));
    assert_eq!(called.map(|reply| reply.replied), Ok(Replied::Acked));
    peer.join().unwrap();
}

#[test]
fn a_fill_whose_owner_answers_another_identity_ends_with_the_identity_error_and_no_row() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = state_scratch();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let peer = std::thread::spawn(move || {
        let (stream, mut reader) = probed_under(&listener, ACTIVATED);
        let mut request = String::new();
        reader.read_line(&mut request).unwrap();
        let foreign = format!("{}\n", told(0, ACTIVATED, "foreign"));
        (&stream).write_all(foreign.as_bytes()).unwrap();
        reader.lines().map_while(Result::ok).count()
    });
    let ids = ("run", 4, ACTIVATED);
    let mut remote = Remote::connect(scratch.path(), ids, 8, (clock_us, LIMIT)).unwrap();
    let header = super::ledger::Header::new("run", 4, SEED, super::rules_tests::KEYS);
    let held = (&header, ACTIVATED);
    let refused = super::exercise::fill(&mut remote, scratch.path(), held, &pattern());
    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.contains("another run")),
        "{refused:?}"
    );
    drop(remote);
    let (ledger, _) = super::ledger::Book::open(scratch.path(), &header)
        .unwrap()
        .unwrap();
    assert!(
        ledger.lines.is_empty(),
        "no row stands for the refused fill"
    );
    peer.join().unwrap();
}

/// The next `accept` on the listener bound to `path` fails with `ENOTSOCK` because its descriptor now refers to `/dev/null`.
pub(super) fn unlistened(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let sockets = std::fs::read("/proc/net/unix").unwrap();
    let inode = (sockets.split(|byte| *byte == b'\n'))
        .map(|line| {
            (line.split(u8::is_ascii_whitespace))
                .filter(|field| !field.is_empty())
                .collect::<Vec<_>>()
        })
        .find(|row| {
            row.get(3).copied() == Some(b"00010000".as_slice())
                && row.get(7).copied() == Some(path.as_os_str().as_bytes())
        })
        .map(|row| format!("socket:[{}]", String::from_utf8_lossy(row[6])))
        .unwrap();
    let fd = (std::fs::read_dir("/proc/self/fd").unwrap())
        .filter_map(|entry| entry.ok())
        .find(|entry| std::fs::read_link(entry.path()).is_ok_and(|link| link == Path::new(&inode)))
        .and_then(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        .unwrap();
    let null = std::fs::File::open("/dev/null").unwrap();
    // SAFETY: `null` is open for the call, and `fd` is the listener's descriptor, which its owner keeps open; `dup2` replaces what `fd` names and leaves both descriptors valid.
    assert_eq!(unsafe { libc::dup2(null.as_raw_fd(), fd) }, fd);
}

#[test]
fn turn_returns_every_listener_error_but_an_empty_queue() {
    let scratch = state_scratch();
    let mut server = Server::bind(scratch.path(), Desk::new("run", 4, 9)).unwrap();
    let mut held = Held(None, Vec::new());
    let turned = server.turn(&mut held).map_err(|error| error.raw_os_error());
    assert_eq!(turned, Ok(()), "an empty queue");
    unlistened(&scratch.path().join(SOCKET));
    let turned = server.turn(&mut held).map_err(|error| error.raw_os_error());
    assert_eq!(turned, Err(Some(libc::ENOTSOCK)));
}

#[test]
fn unlistened_finds_a_listener_bound_at_a_path_outside_utf_8() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = state_scratch();
    let path = scratch
        .path()
        .join(std::ffi::OsStr::from_bytes(b"\xff.sock"));
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    unlistened(&path);
    let accepted = listener.accept().map(drop);
    assert_eq!(
        accepted.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ENOTSOCK))
    );
}

#[test]
fn a_line_past_its_bound_with_no_line_feed_is_refused_at_once_and_the_failed_remote_closes_its_stream()
 {
    let scratch = state_scratch();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let (tell, closed) = std::sync::mpsc::channel::<usize>();
    let bound = 2 * 8 + 1024;
    let peer = std::thread::spawn(move || {
        let (stream, mut reader) = probed(&listener);
        let mut request = String::new();
        reader.read_line(&mut request).unwrap();
        (&stream).write_all(&vec![b' '; bound + 1]).unwrap();
        let later = reader.lines().map_while(Result::ok).count();
        tell.send(later).unwrap();
    });
    let mut remote = remote(scratch.path());
    let long = remote.call(asked(Op::Get, 1, 0));
    assert!(
        long.as_ref().is_err_and(|error| error.contains("bound")),
        "{long:?}"
    );
    assert_eq!(
        closed.recv_timeout(Duration::from_secs(30)),
        Ok(0),
        "the peer reads the stream's end while the Remote lives"
    );
    let later = remote.call(asked(Op::Get, 1, 0));
    assert!(
        later.as_ref().is_err_and(|error| error.contains("earlier")),
        "{later:?}"
    );
    drop(remote);
    peer.join().unwrap();
}

#[test]
fn a_largest_record_whose_reply_bound_overflows_is_refused_ahead_of_the_dial() {
    let scratch = state_scratch();
    for largest in [usize::MAX, usize::MAX / 2, (usize::MAX - 1024) / 2 + 1] {
        let span = Duration::from_micros(1_000);
        let refused =
            Remote::connect(scratch.path(), ("run", 4, 9), largest, (ticking(10), span)).err();
        assert_eq!(
            refused,
            Some("the largest record leaves no bound for a reply".to_owned()),
            "{largest}"
        );
    }
    let fits = (usize::MAX - 1024) / 2;
    let span = Duration::from_micros(1_000);
    let dialed = Remote::connect(scratch.path(), ("run", 4, 9), fits, (ticking(10), span)).err();
    assert!(
        dialed.as_ref().is_some_and(|error| error.contains("limit")),
        "{dialed:?}"
    );
}

#[test]
fn a_fill_whose_owner_repeats_the_acknowledgment_of_id_0_appends_no_row_behind_the_first_request() {
    let _quiet = super::binding::spawn_quiet();
    for ops_first in [false, true] {
        let scratch = state_scratch();
        let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
        let peer = std::thread::spawn(move || {
            let (stream, mut reader) = probed_under(&listener, ACTIVATED);
            let acked = format!("{}\n", told(0, ACTIVATED, "acked"));
            let mut heard = Vec::new();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                heard.push(std::mem::take(&mut line));
                let _ = (&stream).write_all(acked.as_bytes());
            }
            heard.len()
        });
        let ids = ("run", 4, ACTIVATED);
        let mut remote = Remote::connect(scratch.path(), ids, 8, (clock_us, LIMIT)).unwrap();
        if ops_first {
            assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
            let mut ended = Vec::new();
            remote.step(&mut ended);
            assert_eq!(ended, [(0, Outcome::Acked)]);
        }
        let header = super::ledger::Header::new("run", 4, SEED, super::rules_tests::KEYS);
        let held = (&header, ACTIVATED);
        let refused = super::exercise::fill(&mut remote, scratch.path(), held, &pattern());
        assert!(
            refused.as_ref().is_err_and(|error| error.contains("id 0")),
            "{refused:?}"
        );
        drop(remote);
        assert_eq!(peer.join().unwrap(), 2, "the peer heard two requests");
        let (ledger, _) = super::ledger::Book::open(scratch.path(), &header)
            .unwrap()
            .unwrap();
        let first = pattern().acts()[0];
        let rows: Vec<_> = (ledger.lines.iter())
            .map(|line| (line.op, line.key, line.version, line.session))
            .collect();
        let acknowledged = [(first.op, first.key, first.version, ACTIVATED)];
        let kept = &acknowledged[usize::from(ops_first)..];
        assert_eq!(rows, kept, "an Ops request ahead of the fill: {ops_first}");
    }
}

#[test]
fn a_send_to_a_peer_that_left_ends_the_remote_with_the_channel_s_end_or_its_error() {
    for (unread, held) in [(false, true), (true, true), (true, false)] {
        let scratch = state_scratch();
        let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
        let (go, gone) = std::sync::mpsc::channel::<()>();
        let (tell, left) = std::sync::mpsc::channel::<()>();
        let peer = std::thread::spawn(move || {
            let (stream, mut reader) = probed(&listener);
            if !unread {
                reader.read_line(&mut String::new()).unwrap();
            }
            gone.recv().unwrap();
            let acked = format!("{}\n", told(0, 9, "acked"));
            (&stream).write_all(acked.as_bytes()).unwrap();
            gone.recv().unwrap();
            // While `kept` holds the peer's socket open, `Shutdown::Both` causes EOF on the remote read, and `Shutdown::Read` causes `BrokenPipe` on the remote write.
            let how = if unread {
                Shutdown::Read
            } else {
                Shutdown::Both
            };
            stream.shutdown(how).unwrap();
            let kept = held.then(|| stream.try_clone().unwrap());
            drop((stream, reader));
            tell.send(()).unwrap();
            kept
        });
        let mut remote = remote(scratch.path());
        assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
        go.send(()).unwrap();
        let mut ended = Vec::new();
        remote.step(&mut ended);
        assert_eq!(
            ended,
            [(0, Outcome::Acked)],
            "unread: {unread}, held: {held}"
        );
        go.send(()).unwrap();
        left.recv_timeout(Duration::from_secs(30)).unwrap();
        let sent = remote.call(asked(Op::Fill, 2, 1));
        // On Linux, closing the peer's last descriptor with the request unread can surface as `ConnectionReset` on a remote read or `BrokenPipe` on a remote write.
        let ended: &[&str] = match (unread, held) {
            (false, _) => &["the channel ended"],
            (true, true) => &["the channel: BrokenPipe"],
            (true, false) => &["the channel: ConnectionReset", "the channel: BrokenPipe"],
        };
        let named = |error: &String| ended.contains(&error.as_str());
        assert!(
            sent.as_ref().is_err_and(named),
            "unread: {unread}, held: {held}: {sent:?}"
        );
        let later = remote.call(asked(Op::Fill, 3, 1));
        assert!(
            later.as_ref().is_err_and(|error| error.contains("earlier")),
            "{later:?}"
        );
        peer.join().unwrap();
    }
}

#[test]
fn a_connect_requires_a_socket_at_the_owner_s_name_and_dials_no_link_or_other_entry() {
    let scratch = private_scratch();
    let dirs = ["missing", "link", "file", "socket"].map(|name| scratch.path().join(name));
    for dir in &dirs {
        std::fs::create_dir(dir).unwrap();
    }
    let [missing, link, file, socket] = dirs;
    let span = Duration::from_micros(1_000);
    let absent = Remote::connect(&missing, ("run", 4, 9), 8, (ticking(10), span)).err();
    assert!(
        absent.as_ref().is_some_and(|error| error.contains("limit")),
        "a missing entry reads as no owner until the limit: {absent:?}"
    );
    let peer = answering(&socket, Vec::new(), |_| {});
    std::os::unix::fs::symlink(socket.join(SOCKET), link.join(SOCKET)).unwrap();
    std::fs::write(file.join(SOCKET), "").unwrap();
    for dir in [&link, &file] {
        let refused = Remote::connect(dir, ("run", 4, 9), 8, (clock_us, LIMIT)).err();
        assert_eq!(
            refused,
            Some("the entry at the owner's socket name is no socket".to_owned()),
            "{}",
            dir.display()
        );
    }
    let connected = Remote::connect(&socket, ("run", 4, 9), 8, (clock_us, LIMIT));
    assert!(connected.is_ok(), "{:?}", connected.err());
    drop(connected);
    assert_eq!(peer.join().unwrap().len(), 1);
    let stale = scratch.path().join("stale");
    std::fs::create_dir(&stale).unwrap();
    drop(UnixListener::bind(stale.join(SOCKET)).unwrap());
    for dir in [missing, stale] {
        let (clock, shift) = shifted();
        let (name, target) = (dir.join(SOCKET), socket.join(SOCKET));
        let linker = std::thread::spawn(move || {
            for _ in 0..3 {
                shift.add_and_read_again(0);
            }
            let _ = std::fs::remove_file(&name);
            std::os::unix::fs::symlink(target, name).unwrap();
        });
        let refused = Remote::connect(&dir, ("run", 4, 9), 8, (clock, LIMIT)).err();
        linker.join().unwrap();
        assert_eq!(
            refused,
            Some("the entry at the owner's socket name is no socket".to_owned()),
            "a link installed behind a failed dial of {}",
            dir.display()
        );
    }
}

/// The server's drop and the bind's removal of a stale socket never unlink `owner.sock` by its name. An entry
/// that takes the name behind the removal's first check, a regular file or another socket, keeps its inode at
/// the name. An entry that takes the name while the checked entry is moved aside stays too: the server's own
/// socket is unlinked at the aside name, and another writer's entry that cannot return stays at the aside name.
#[test]
fn a_socket_s_removal_leaves_every_entry_that_takes_its_name_behind_the_first_check() {
    use super::channel::RETIRING;
    use std::os::unix::fs::MetadataExt;
    type Seen = std::rc::Rc<std::cell::RefCell<Vec<(u64, u64)>>>;
    let identity = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    let entries = |dir: &Path| {
        let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    // Each plant is `(at the first check, while moved aside)`: a regular file, a socket, or nothing.
    let hooked = |dir: &Path, plants: (Option<bool>, Option<bool>)| -> Seen {
        let seen = Seen::default();
        let (path, moved, planted) = (dir.join(SOCKET), dir.join("moved.sock"), seen.clone());
        let mut sockets = Vec::new();
        let hook = move |aside: bool| {
            let plant = match aside {
                false => plants.0,
                true => plants.1,
            };
            let Some(socket) = plant else {
                return;
            };
            if !aside {
                std::fs::rename(&path, &moved).unwrap();
            }
            match socket {
                true => sockets.push(UnixListener::bind(&path).unwrap()),
                false => std::fs::write(&path, b"kept").unwrap(),
            }
            planted.borrow_mut().push(identity(&path));
        };
        RETIRING.with_borrow_mut(|slot| *slot = Some(Box::new(hook)));
        seen
    };
    let unhooked = || assert!(RETIRING.with_borrow_mut(|slot| slot.take().is_some()));
    let aside = format!("{SOCKET}.{}.aside", std::process::id());
    for socket in [false, true] {
        let scratch = state_scratch();
        let (dir, path) = (scratch.path(), scratch.path().join(SOCKET));
        let server = Server::bind(dir, Desk::new("run", 4, 9)).unwrap();
        let seen = hooked(dir, (Some(socket), None));
        drop(server);
        unhooked();
        let row = format!("at the first check, a socket {socket}");
        assert_eq!(seen.borrow().as_slice(), [identity(&path)], "{row}");
        assert_eq!(entries(dir), ["moved.sock", SOCKET], "{row}");

        let scratch = state_scratch();
        let (dir, path) = (scratch.path(), scratch.path().join(SOCKET));
        let server = Server::bind(dir, Desk::new("run", 4, 9)).unwrap();
        let seen = hooked(dir, (None, Some(socket)));
        drop(server);
        unhooked();
        let row = format!("while the server's socket is aside, a socket {socket}");
        assert_eq!(seen.borrow().as_slice(), [identity(&path)], "{row}");
        assert_eq!(
            entries(dir),
            [SOCKET],
            "{row}: the server's own socket is gone"
        );

        let scratch = state_scratch();
        let (dir, path) = (scratch.path(), scratch.path().join(SOCKET));
        let server = Server::bind(dir, Desk::new("run", 4, 9)).unwrap();
        let seen = hooked(dir, (Some(socket), Some(!socket)));
        drop(server);
        unhooked();
        let row = format!("at both, a socket {socket} and then a socket {}", !socket);
        let stand = [identity(&dir.join(&aside)), identity(&path)];
        assert_eq!(
            seen.borrow().as_slice(),
            stand,
            "{row}: neither is unlinked"
        );
        assert_eq!(
            entries(dir),
            ["moved.sock", SOCKET, aside.as_str()],
            "{row}"
        );

        let scratch = state_scratch();
        let (dir, path) = (scratch.path(), scratch.path().join(SOCKET));
        drop(UnixListener::bind(&path).unwrap());
        let seen = hooked(dir, (Some(socket), None));
        let bound = Server::bind(dir, Desk::new("run", 4, 9));
        unhooked();
        let row = format!("at a stale socket's removal, a socket {socket}");
        match socket {
            // Another socket at the name reads as a dead owner's, as any socket there does.
            true => assert!(bound.is_ok(), "{row}"),
            false => {
                let refused = bound.map(drop).map_err(|error| error.kind());
                assert_eq!(refused, Err(std::io::ErrorKind::AlreadyExists), "{row}");
                assert_eq!(seen.borrow().as_slice(), [identity(&path)], "{row}");
                assert_eq!(std::fs::read(&path).unwrap(), b"kept", "{row}");
            }
        }
    }
    let scratch = state_scratch();
    drop(UnixListener::bind(scratch.path().join(SOCKET)).unwrap());
    let server = Server::bind(scratch.path(), Desk::new("run", 4, 9));
    assert!(server.is_ok(), "a stale socket is replaced");
}

/// The look a remote hands out at its peer's end reads as not ended beside a peer that holds its socket, also
/// while a reply waits unread, and it reads no byte: the remote's own read then takes that reply whole. Once the
/// peer closed its socket the look reads as ended.
#[test]
fn a_remote_s_look_at_its_peer_s_end_reads_no_byte_of_a_reply_and_reads_ended_once_the_peer_left() {
    let scratch = state_scratch();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let (go, gone) = std::sync::mpsc::channel::<()>();
    let (tell, told_so) = std::sync::mpsc::channel::<()>();
    let peer = std::thread::spawn(move || {
        let (stream, mut reader) = probed(&listener);
        reader.read_line(&mut String::new()).unwrap();
        let acked = format!("{}\n", told(0, 9, "acked"));
        (&stream).write_all(acked.as_bytes()).unwrap();
        tell.send(()).unwrap();
        gone.recv().unwrap();
        drop((stream, reader));
        tell.send(()).unwrap();
    });
    let mut remote = remote(scratch.path());
    let look = remote.ending().expect("a connected remote's look");
    assert_eq!(look(), Ok(false), "a peer that holds its socket");
    assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
    told_so.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(look(), Ok(false), "a reply that waits unread is no end");
    let mut ended = Vec::new();
    remote.step(&mut ended);
    assert_eq!(ended, [(0, Outcome::Acked)], "the look read no byte");
    go.send(()).unwrap();
    told_so.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(look(), Ok(true), "the peer closed its socket");
    peer.join().unwrap();
}

/// A peer that wrote its reply and then closed its socket reads as ended while that reply waits unread, and the
/// look reads no byte of it: the remote's own read then takes the reply whole. A look that took queued bytes for
/// a peer that stands would read this peer as not ended, and one that read them would cost the remote its reply.
#[test]
fn a_remote_s_look_reads_ended_for_a_peer_that_closed_behind_a_reply_still_queued_and_leaves_the_reply_whole()
 {
    let scratch = state_scratch();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let peer = std::thread::spawn(move || {
        let (stream, mut reader) = probed(&listener);
        reader.read_line(&mut String::new()).unwrap();
        let acked = format!("{}\n", told(0, 9, "acked"));
        (&stream).write_all(acked.as_bytes()).unwrap();
    });
    let mut remote = remote(scratch.path());
    let look = remote.ending().expect("a connected remote's look");
    assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
    peer.join().unwrap();
    assert_eq!(look(), Ok(true), "the peer closed behind its reply");
    let mut ended = Vec::new();
    remote.step(&mut ended);
    assert_eq!(
        ended,
        [(0, Outcome::Acked)],
        "the look read no byte of the reply"
    );
}

/// Runs `body` under a soft limit of `soft` open files and returns its value behind the restored limit, also
/// where `body` unwinds. The limit is the process's, so a caller runs in a one-case child. The cell's files
/// build over the start commit as well, which holds nothing of the soak cases, so the helper stands here and
/// not with theirs.
fn under_open_files<R>(soft: libc::rlim_t, body: impl FnOnce() -> R) -> R {
    let mut kept = std::mem::MaybeUninit::<libc::rlimit>::zeroed();
    // SAFETY: `kept` is writable storage for one `rlimit`.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, kept.as_mut_ptr()) };
    assert_eq!(read, 0);
    // SAFETY: `getrlimit` returned 0, so it filled `kept`.
    let kept = unsafe { kept.assume_init() };
    let low = libc::rlimit {
        rlim_cur: soft,
        ..kept
    };
    // SAFETY: `low` is one initialized `rlimit`.
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const low) },
        0
    );
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    // SAFETY: `kept` is one initialized `rlimit`.
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const kept) },
        0
    );
    result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The soft limit of open files as the process reads it.
fn open_files() -> libc::rlim_t {
    let mut limit = std::mem::MaybeUninit::<libc::rlimit>::zeroed();
    // SAFETY: `limit` is writable storage for one `rlimit`.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, limit.as_mut_ptr()) };
    assert_eq!(read, 0);
    // SAFETY: `getrlimit` returned 0, so it filled `limit`.
    unsafe { limit.assume_init() }.rlim_cur
}

/// A peer that answers the session check and holds its socket until `go` is sent or dropped.
fn holding_peer(
    listener: UnixListener,
) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (go, gone) = std::sync::mpsc::channel::<()>();
    let peer = std::thread::spawn(move || {
        let held = probed(&listener);
        let _ = gone.recv();
        drop(held);
    });
    (go, peer)
}

/// A remote whose descriptor cannot be copied still hands out a look, and the look fails with the copy's error
/// each time it is asked: a remote with no look would be read as a look that failed too, with the copy's error
/// untold. Under a soft
/// limit of 3 open files the system refuses the copy, which asks for a descriptor at 3 or above. The remote
/// connects first, the case opens no descriptor under the lowered limit, and the peer holds its socket
/// throughout.
#[test]
fn a_remote_whose_descriptor_cannot_be_copied_hands_out_a_look_that_fails_with_the_copy_s_words() {
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::channel_tests::",
        "a_remote_whose_descriptor_cannot_be_copied_hands_out_a_look_that_fails_with_the_copy_s_words",
    );
    super::tools_tests::in_a_child_this_process_reaps(ID, || {
        let scratch = state_scratch();
        let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
        let (go, peer) = holding_peer(listener);
        let remote = remote(scratch.path());
        let (limit, look) = under_open_files(3, || (open_files(), remote.ending()));
        assert_eq!(limit, 3, "premise: the soft limit stood at 3");
        let look = look.expect("a remote whose descriptor was not copied hands out a look");
        let uncopied = Err("the connection's descriptor was not copied: InvalidInput".to_owned());
        assert_eq!(look(), uncopied);
        assert_eq!(look(), uncopied, "the look fails each time it is asked");
        drop(go);
        peer.join().unwrap();
    });
}

/// A look whose poll fails gives the poll's error: read as `false`, it would say that the peer has not ended.
/// Under a soft limit of 0 open files the system refuses a poll of one entry. The look is taken first and the
/// case opens no descriptor under the lowered limit. Asked again behind the restored limit, beside the peer
/// that holds its socket, the same look reads as not ended.
#[test]
fn a_look_whose_poll_fails_fails_with_the_poll_s_words_and_reads_not_ended_once_the_poll_works() {
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::channel_tests::",
        "a_look_whose_poll_fails_fails_with_the_poll_s_words_and_reads_not_ended_once_the_poll_works",
    );
    super::tools_tests::in_a_child_this_process_reaps(ID, || {
        let scratch = state_scratch();
        let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
        let (go, peer) = holding_peer(listener);
        let remote = remote(scratch.path());
        let look = remote.ending().expect("a connected remote's look");
        let (limit, unpolled) = under_open_files(0, || (open_files(), look()));
        assert_eq!(limit, 0, "premise: the soft limit stood at 0");
        let failed = Err("the poll of the connection: InvalidInput".to_owned());
        assert_eq!(unpolled, failed);
        assert_eq!(
            look(),
            Ok(false),
            "a peer that holds its socket, once the poll works"
        );
        drop(go);
        peer.join().unwrap();
    });
}

/// The look of a remote whose call ended its stream reads as ended: the remote closed that connection itself,
/// so no peer stands behind it. A remote that gave no look there would be read as a look that failed.
#[test]
fn a_remote_whose_call_ended_its_stream_hands_out_a_look_that_reads_ended() {
    let scratch = state_scratch();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let peer = std::thread::spawn(move || drop(probed(&listener)));
    let mut remote = remote(scratch.path());
    peer.join().unwrap();
    let ended = remote.call(asked(Op::Fill, 1, 1));
    assert_eq!(
        ended,
        Err("the channel ended".to_owned()),
        "premise: the call ended the remote's stream"
    );
    let look = remote
        .ending()
        .expect("a remote with no stream hands out a look");
    assert_eq!(look(), Ok(true));
}
