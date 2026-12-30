//! [`Client::read_led_view`]: a follower's view reads the volume's record ahead of the two shard records, in at most
//! two store calls, and returns no shard record older than the volume record beside it.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use super::volume_memo_tests::{put, volume};
use crate::failover::records::{ERA, Record, ShardRecord};
use crate::net::ownership::Shard;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, StoreError, Unavailable, Write};
use crate::storage::store_tests::{record, seed_shard, seeded, shard};

const SENT_AT: u64 = 7;

fn leader() -> Shard {
    Shard::new(shard().get() + 1).unwrap()
}

/// What a call answers, by the place of the key in it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
    Whole,
    /// The key at this place has no answer.
    Without(usize),
    /// The call returns one result, whatever it was asked.
    Short,
}

/// A store that logs the keys of each call and runs the next step of `ahead` before it answers one.
struct Calls {
    inner: Shared,
    log: Rc<RefCell<Vec<Vec<Key>>>>,
    ahead: VecDeque<Step>,
}

impl Calls {
    fn step(&mut self, keys: &[Key]) -> Answer {
        self.log.borrow_mut().push(keys.to_vec());
        let Some((commit, answer)) = self.ahead.pop_front() else {
            return Answer::Whole;
        };
        commit(&self.inner);
        answer
    }
}

impl Store for Calls {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        match self.step(&[*key]) {
            Answer::Whole => self.inner.read(key),
            Answer::Without(_) | Answer::Short => Err(Unavailable),
        }
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        let answer = self.step(keys);
        let mut items: Vec<_> = keys.iter().map(|key| self.inner.read(key)).collect();
        match answer {
            Answer::Whole => {}
            Answer::Without(at) => items[at] = Err(Unavailable),
            Answer::Short => items.truncate(1),
        }
        items
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

type Log = Rc<RefCell<Vec<Vec<Key>>>>;
type Step = (Box<dyn FnOnce(&Shared)>, Answer);

/// A client that read the volume's record once, over a store that holds it at version 1 beside the leading shard's
/// record and the follower's, each at version 1.
fn viewer(ahead: Vec<Step>) -> (Client<Calls, MemLog>, Log) {
    let inner = seeded();
    seed_shard(
        &inner,
        ShardRecord {
            shard: leader(),
            ..record()
        },
    );
    assert_eq!(put(&inner, volume(ERA + 1).encode()).get(), 1);
    let log = Log::default();
    let store = Calls {
        inner,
        log: Rc::clone(&log),
        ahead: VecDeque::new(),
    };
    let mut client = Client::open(store, MemLog::default()).unwrap();
    client.read_volume(record().active).unwrap();
    client.store.ahead = ahead.into();
    log.borrow_mut().clear();
    (client, log)
}

/// The versions of the volume's record, the leading shard's and the follower's, or the error of each.
type Versions = [Result<u64, StoreError>; 3];

fn viewed(client: &mut Client<Calls, MemLog>, paired: bool) -> Versions {
    let (volume, [led, own]) =
        client.read_led_view(record().active, [leader(), shard()], SENT_AT, paired);
    for (read, of) in [(&led, leader()), (&own, shard())] {
        if let Ok(read) = read {
            assert_eq!((read.value().shard, read.sent_at), (of, Some(SENT_AT)));
        }
    }
    [
        volume.map(|read| read.version().get()),
        led.map(|read| read.version().get()),
        own.map(|read| read.version().get()),
    ]
}

/// Writes the record of `shard` back at its next version.
fn again(store: &Shared, shard: Shard) {
    let key = Key::Shard(shard);
    let held = store.0.borrow().current(&key).cloned().unwrap();
    let write = Write::Exact {
        expect: held.version,
        value: held.value,
    };
    let written = store.0.borrow_mut().write(&key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

fn quiet(answer: Answer) -> Step {
    (Box::new(|_| {}), answer)
}

/// The volume's record moves, then the leading shard's.
fn moved(answer: Answer) -> Step {
    let step = |store: &Shared| {
        put(store, volume(ERA).encode());
        again(store, leader());
    };
    (Box::new(step), answer)
}

fn volume_key() -> Key {
    Key::Volume(record().active)
}

fn shard_keys() -> Vec<Key> {
    vec![Key::Shard(leader()), Key::Shard(shard())]
}

fn all_keys() -> Vec<Key> {
    [vec![volume_key()], shard_keys()].concat()
}

/// The calls of each form of the view, in order, with the versions worked by hand. A view behind a failed one asks
/// for the volume's record in a call of its own; a paired view asks once, and again for the shard records where the
/// volume's record moved.
#[test]
fn a_follower_s_view_takes_at_most_two_calls_with_the_volume_s_record_first() {
    let (mut client, log) = viewer(vec![]);
    assert_eq!(viewed(&mut client, false), [Ok(1), Ok(1), Ok(1)]);
    assert_eq!(*log.borrow(), [vec![volume_key()], shard_keys()]);

    let (mut client, log) = viewer(vec![]);
    assert_eq!(viewed(&mut client, true), [Ok(1), Ok(1), Ok(1)]);
    assert_eq!(*log.borrow(), [all_keys()]);

    let between: Step = (Box::new(|store| again(store, leader())), Answer::Whole);
    let (mut client, log) = viewer(vec![moved(Answer::Whole), between]);
    assert_eq!(
        viewed(&mut client, true),
        [Ok(2), Ok(3), Ok(1)],
        "the second call's shard records stand beside the moved volume's record"
    );
    assert_eq!(*log.borrow(), [all_keys(), shard_keys()]);
}

/// A read with no value fails alone, except that a volume's record that moved is returned beside no shard record read
/// ahead of it: where the second call lacks one, the view reads the volume unavailable and keeps the first reads.
#[test]
fn a_follower_s_view_returns_no_moved_volume_beside_an_older_shard_record() {
    let lost = Err(StoreError::Unavailable);
    let rows: [(Vec<Step>, bool, Versions, usize); 7] = [
        (
            vec![quiet(Answer::Without(0))],
            true,
            [lost, Ok(1), Ok(1)],
            1,
        ),
        (
            vec![quiet(Answer::Without(1))],
            true,
            [Ok(1), lost, Ok(1)],
            1,
        ),
        (vec![quiet(Answer::Short)], true, [lost, lost, lost], 1),
        (
            vec![moved(Answer::Whole), quiet(Answer::Without(0))],
            true,
            [lost, Ok(2), Ok(1)],
            2,
        ),
        (
            vec![moved(Answer::Whole), quiet(Answer::Without(1))],
            true,
            [lost, Ok(2), Ok(1)],
            2,
        ),
        (
            vec![moved(Answer::Without(1)), quiet(Answer::Whole)],
            true,
            [Ok(2), Ok(2), Ok(1)],
            2,
        ),
        (
            vec![quiet(Answer::Whole), quiet(Answer::Without(0))],
            false,
            [Ok(1), lost, Ok(1)],
            2,
        ),
    ];
    for (at, (ahead, paired, versions, calls)) in rows.into_iter().enumerate() {
        let (mut client, log) = viewer(ahead);
        assert_eq!(viewed(&mut client, paired), versions, "row {at}");
        assert_eq!(log.borrow().len(), calls, "row {at}: {:?}", log.borrow());
        assert!(!client.withdrawn(), "row {at}");
    }
}
