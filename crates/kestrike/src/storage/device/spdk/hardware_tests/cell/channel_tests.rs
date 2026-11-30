use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::channel::{Call, Remote, Replied, SOCKET, parse_reply};
use super::exercise::serve;
use super::exercise_tests::{base, shape};
use super::measure::clock_us;
use super::ops::{Op, Ops, Outcome, Request};
use super::owner::{FORM, Opened, Storages, open};
use super::owner_tests::Scratch;
use super::rules_tests::{SEED, pattern};
use super::sim::Sim;
use super::state;
use crate::storage::owner_fixture::TestPlatform;

const LIMIT_US: u64 = 60_000_000;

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
    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let base = base(&dir);
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, &dir, &shape(), &storages, &mut || ());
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
        let limit = clock_us().unwrap() + LIMIT_US;
        let largest = 200_256;
        let connect = |cycle: u64, session: u64| {
            let ids = (ids.run.as_str(), cycle, session);
            Remote::connect(&there, ids, largest, (clock_us, limit)).unwrap()
        };
        let key = 5;
        let mut remote = connect(ids.cycle, session);
        let acked = remote.call(asked(Op::Fill, key, 1)).unwrap();
        assert_eq!((acked.session, acked.replied), (session, Replied::Acked));
        let before = clock_us().unwrap();
        let Replied::Hit {
            version,
            bytes,
            at_us,
        } = remote.call(asked(Op::Get, key, 0)).unwrap().replied
        else {
            panic!("the filled key misses");
        };
        assert_eq!((version, bytes), (1, pattern().content(key, 1)));
        assert!(before <= at_us && at_us <= clock_us().unwrap());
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
        let mut foreign = connect(ids.cycle + 1, session);
        let refused = foreign.call(asked(Op::Get, key, 0)).unwrap_err();
        assert!(refused.contains("another run"), "{refused}");
        drop(foreign);
        let mut stale = connect(ids.cycle, session + 1);
        let refused = stale.call(asked(Op::Get, key, 0)).unwrap_err();
        assert!(refused.contains("session"), "{refused}");
        drop(stale);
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
        let mut again = connect(ids.cycle, session);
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
        clock_us,
    );
    assert_eq!(served.unwrap().session, session);
    client.join().unwrap();
    assert!(!dir.join(SOCKET).exists());
    assert!(state::read(&dir, state::OWNER).unwrap().is_some());
}

#[test]
fn a_reply_of_another_id_form_or_shape_is_refused() {
    let hit =
        r#"{"form":1,"id":3,"session":9,"outcome":"hit","version":1,"at_us":7,"bytes":"0aff"}"#;
    let reply = parse_reply(hit, 3).unwrap();
    let bytes = vec![0x0a, 0xff];
    assert_eq!(
        (reply.session, reply.replied),
        (
            9,
            Replied::Hit {
                version: 1,
                bytes,
                at_us: 7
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

fn told(id: u64, session: u64, outcome: &str) -> String {
    format!(r#"{{"form":{FORM},"id":{id},"session":{session},"outcome":"{outcome}"}}"#)
}

fn peer(dir: &Path, replies: Vec<Vec<u8>>) -> std::thread::JoinHandle<Vec<Vec<String>>> {
    let listener = UnixListener::bind(dir.join(SOCKET)).unwrap();
    std::thread::spawn(move || {
        let mut heard = Vec::new();
        for reply in replies {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut lines = vec![String::new()];
            if reader.read_line(&mut lines[0]).unwrap() > 0 {
                let _ = (&stream).write_all(&reply);
                lines.extend(reader.lines().map_while(Result::ok));
            }
            heard.push(lines);
        }
        heard
    })
}

fn remote(dir: &Path, limit_us: u64) -> Remote<fn() -> Option<u64>> {
    let limit_us = clock_us().unwrap() + limit_us;
    Remote::connect(dir, ("run", 4, 9), 8, (clock_us as fn() -> _, limit_us)).unwrap()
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
    let scratch = Scratch::new();
    let foreign = format!("{}\n", told(0, 9, "foreign")).into_bytes();
    let peer = peer(scratch.path(), vec![foreign.clone(), foreign]);
    let mut stepped = remote(scratch.path(), LIMIT_US);
    assert_eq!(stepped.start(0, asked(Op::Get, 1, 0)), None);
    let mut ended = Vec::new();
    stepped.step(&mut ended);
    assert_eq!(ended, [(0, Outcome::Error)]);
    drop(stepped);
    let called = remote(scratch.path(), LIMIT_US).call(asked(Op::Get, 1, 0));
    assert!(
        called
            .as_ref()
            .is_err_and(|error| error.contains("another run")),
        "{called:?}"
    );
    peer.join().unwrap();
}

#[test]
fn a_second_start_before_its_step_sends_nothing_and_keeps_the_first() {
    let scratch = Scratch::new();
    let acked = format!("{}\n", told(0, 9, "acked")).into_bytes();
    let peer = peer(scratch.path(), vec![acked]);
    let mut remote = remote(scratch.path(), LIMIT_US);
    assert_eq!(remote.start(0, asked(Op::Fill, 1, 1)), None);
    assert_eq!(remote.start(1, asked(Op::Fill, 2, 1)), Some(Outcome::Error));
    assert!(remote.call(asked(Op::Fill, 3, 1)).is_err());
    let mut ended = Vec::new();
    remote.step(&mut ended);
    assert_eq!(ended, [(0, Outcome::Acked)]);
    drop(remote);
    let heard = peer.join().unwrap();
    assert_eq!(heard[0].len(), 1, "{heard:?}");
}

#[test]
fn a_reply_past_its_bound_or_of_two_lines_is_refused_where_it_ends_in_a_line_feed() {
    let scratch = Scratch::new();
    let acked = told(0, 9, "acked");
    let padded = format!("{acked}{}\n", " ".repeat(2048)).into_bytes();
    let twice = format!("{acked}\n{acked}\n").into_bytes();
    let peer = peer(scratch.path(), vec![padded, twice]);
    let long = remote(scratch.path(), LIMIT_US).call(asked(Op::Get, 1, 0));
    assert!(
        long.as_ref().is_err_and(|error| error.contains("bound")),
        "{long:?}"
    );
    let two = remote(scratch.path(), LIMIT_US).call(asked(Op::Get, 1, 0));
    assert!(
        two.as_ref().is_err_and(|error| error.contains("one line")),
        "{two:?}"
    );
    peer.join().unwrap();
}

#[test]
fn each_wait_of_a_remote_ends_at_its_limit() {
    let scratch = Scratch::new();
    let absent = Remote::connect(scratch.path(), ("run", 4, 9), 8, (ticking(1), 1));
    assert!(absent.is_err());
    let silent = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    let mut remote =
        Remote::connect(scratch.path(), ("run", 4, 9), 8, (ticking(10), 1_000)).unwrap();
    let called = remote.call(asked(Op::Get, 1, 0));
    assert!(
        called.as_ref().is_err_and(|error| error.contains("limit")),
        "{called:?}"
    );
    drop(silent);
}

#[test]
fn each_call_of_a_remote_may_wait_as_long_as_its_connect() {
    let scratch = Scratch::new();
    let acked = format!("{}\n", told(0, 9, "acked")).into_bytes();
    let peer = peer(scratch.path(), vec![acked]);
    let now = std::rc::Rc::new(std::cell::Cell::new(clock_us().unwrap()));
    let read = std::rc::Rc::clone(&now);
    let clock = move || Some(read.get().max(clock_us()?));
    let limit = now.get() + LIMIT_US;
    let mut remote = Remote::connect(scratch.path(), ("run", 4, 9), 8, (clock, limit)).unwrap();
    now.set(limit + 1);
    let called = remote.call(asked(Op::Fill, 1, 1));
    assert_eq!(called.map(|reply| reply.replied), Ok(Replied::Acked));
    drop(remote);
    peer.join().unwrap();
}

#[test]
fn a_connect_to_a_full_backlog_ends_at_its_limit() {
    let scratch = Scratch::new();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    // SAFETY: `listener` keeps the socket descriptor open throughout the `listen` call.
    assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 0) }, 0);
    let _queued = UnixStream::connect(scratch.path().join(SOCKET)).unwrap();
    let dir = scratch.path().to_owned();
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let connected = Remote::connect(&dir, ("run", 4, 9), 8, (ticking(10), 1_000));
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
