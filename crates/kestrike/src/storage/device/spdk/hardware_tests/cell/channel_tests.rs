use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::channel::{Call, Remote, Replied, SOCKET, parse_reply};
use super::exercise::serve;
use super::exercise_tests::{base, shape};
use super::measure::clock_us;
use super::ops::{Op, Request};
use super::owner::{Opened, Storages, open};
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
        let connect = |cycle: u64, session: u64| loop {
            let ids = (ids.run.as_str(), cycle, session);
            match Remote::connect(&there, ids, largest, (clock_us, limit)) {
                Ok(remote) => break remote,
                Err(_) if clock_us().unwrap() < limit => std::thread::yield_now(),
                Err(error) => panic!("{error}"),
            }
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
        let acked = remote.call(asked(Op::Invalidate, key, 1)).unwrap();
        assert_eq!(acked.replied, Replied::Acked);
        assert_eq!(
            remote.call(asked(Op::Get, key, 0)).unwrap().replied,
            Replied::Miss
        );
        drop(remote);
        let mut foreign = connect(ids.cycle + 1, session);
        assert_eq!(
            foreign.call(asked(Op::Get, key, 0)).unwrap().replied,
            Replied::Foreign
        );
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
    client.join().unwrap();
    assert_eq!(served.unwrap().session, session);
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
        hit.replace("0aff", "0aF"),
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
