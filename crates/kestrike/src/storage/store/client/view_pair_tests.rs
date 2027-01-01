//! [`Client::read_view`] returns a shard version at least as high as the shard version at the returned volume
//! version's commit.
//!
//! [`Drawn`] can answer the two reads in a `read_all` call in either order.

use std::cell::RefCell;
use std::rc::Rc;

use super::volume_memo_tests::{put, volume};
use crate::failover::records::{ERA, Record};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, StoreError, Unavailable, Write};
use crate::storage::store_tests::{record, seeded, shard};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Commits {
    None,
    Volume,
    Shard,
    ShardThenVolume,
}

#[derive(Clone, Copy, Debug)]
struct Answer {
    shard_first: bool,
    /// The commits ahead of the first answer, between the two answers and behind the second.
    commits: [Commits; 3],
}

const QUIET: Answer = Answer {
    shard_first: false,
    commits: [Commits::None; 3],
};

struct World {
    /// When `drawn` is `Some`, `Drawn::one` returns `Err(Unavailable)` with probability 1/20 per read.
    drawn: Option<SplitMix64>,
    answer: Answer,
    /// `shard_at[v]` is the shard record's version when the store committed version `v` of the volume record.
    shard_at: Vec<u64>,
    singles: u64,
    pairs: u64,
    short: bool,
    /// When `single_out` is true, `Drawn::read` returns `Err(Unavailable)` for the shard record.
    single_out: bool,
}

struct Drawn {
    inner: Shared,
    world: Rc<RefCell<World>>,
}

impl Drawn {
    fn shard_version(&self) -> u64 {
        let store = self.inner.0.borrow();
        store.current(&Key::Shard(shard())).unwrap().version.get()
    }

    fn commit(&mut self, commits: Commits) {
        if matches!(commits, Commits::Shard | Commits::ShardThenVolume) {
            let key = Key::Shard(shard());
            let held = self.inner.0.borrow().current(&key).cloned().unwrap();
            let write = Write::Exact {
                expect: held.version,
                value: held.value,
            };
            let written = self.inner.0.borrow_mut().write(&key, &write);
            assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
        }
        if matches!(commits, Commits::Volume | Commits::ShardThenVolume) {
            let era = ERA + (self.world.borrow().shard_at.len() as u32 % 2);
            let version = put(&self.inner, volume(era).encode());
            let shard = self.shard_version();
            let mut world = self.world.borrow_mut();
            assert_eq!(version.get() as usize, world.shard_at.len());
            world.shard_at.push(shard);
        }
    }

    fn one(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let failed =
            (self.world.borrow_mut().drawn.as_mut()).is_some_and(|draw| draw.below(20) == 0);
        match failed {
            true => Err(Unavailable),
            false => self.inner.read(key),
        }
    }

    fn drawn_commits(&mut self) -> Commits {
        let draw = (self.world.borrow_mut().drawn.as_mut()).map(|draw| draw.below(10));
        match draw {
            Some(0) => Commits::Volume,
            Some(1) => Commits::Shard,
            Some(2) => Commits::ShardThenVolume,
            _ => Commits::None,
        }
    }
}

impl Store for Drawn {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.world.borrow_mut().singles += u64::from(matches!(key, Key::Shard(_)));
        if self.world.borrow().single_out && matches!(key, Key::Shard(_)) {
            return Err(Unavailable);
        }
        let ahead = self.drawn_commits();
        self.commit(ahead);
        self.one(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        assert!(matches!(keys, [Key::Volume(_), Key::Shard(_)]), "{keys:?}");
        self.world.borrow_mut().pairs += 1;
        let order = (self.world.borrow_mut().drawn.as_mut()).map(|draw| draw.below(2) == 0);
        let answer = match order {
            Some(shard_first) => Answer {
                shard_first,
                commits: [(); 3].map(|()| self.drawn_commits()),
            },
            None => self.world.borrow().answer,
        };
        let (first, second) = match answer.shard_first {
            true => (&keys[1], &keys[0]),
            false => (&keys[0], &keys[1]),
        };
        self.commit(answer.commits[0]);
        let first = self.one(first);
        self.commit(answer.commits[1]);
        let second = self.one(second);
        self.commit(answer.commits[2]);
        if self.world.borrow().short {
            return vec![first];
        }
        match answer.shard_first {
            true => vec![second, first],
            false => vec![first, second],
        }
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

const SENT_AT: u64 = 7;

fn host(seed: Option<u64>) -> (Client<Drawn, MemLog>, Rc<RefCell<World>>) {
    let inner = seeded();
    assert_eq!(put(&inner, volume(ERA + 1).encode()).get(), 1);
    let world = Rc::new(RefCell::new(World {
        drawn: seed.map(SplitMix64::new),
        answer: QUIET,
        shard_at: vec![0, 1],
        singles: 0,
        pairs: 0,
        short: false,
        single_out: false,
    }));
    let store = Drawn {
        inner,
        world: Rc::clone(&world),
    };
    (Client::open(store, MemLog::default()).unwrap(), world)
}

fn view(host: &mut Client<Drawn, MemLog>) -> Option<(u64, u64)> {
    let (volume_read, shard_read) = host.read_view(record().active, shard(), SENT_AT);
    let (volume_read, shard_read) = (volume_read.ok()?, shard_read.ok()?);
    let version = volume_read.version().get();
    assert_eq!(*volume_read.value(), volume(ERA + (version as u32 % 2)));
    assert_eq!(shard_read.value(), &record());
    assert_eq!(shard_read.sent_at, Some(SENT_AT));
    Some((version, shard_read.version().get()))
}

#[test]
fn under_drawn_answers_no_view_returns_a_shard_version_below_the_one_at_its_volume_version_s_commit()
 {
    for seed in [1, 2, 3] {
        let (mut host, world) = host(Some(seed));
        let (mut judged, mut broken) = (0_u64, 0_u64);
        for _ in 0..20_000 {
            let Some((volume, shard)) = view(&mut host) else {
                continue;
            };
            judged += 1;
            broken += u64::from(shard < world.borrow().shard_at[volume as usize]);
        }
        let world = world.borrow();
        let (commits, kept) = (world.shard_at.len(), world.pairs - world.singles);
        assert!(judged > 15_000, "seed {seed}: {judged} views judged");
        assert!(commits > 10_000, "seed {seed}: {commits} volume commits");
        assert!(
            world.singles > 4_000 && kept > 4_000,
            "seed {seed}: {} second shard reads, {kept} pairs kept",
            world.singles
        );
        assert_eq!(broken, 0, "seed {seed}");
    }
}

#[test]
fn each_order_of_a_pair_s_answers_around_each_commit_returns_the_versions_worked_by_hand() {
    use Commits::{None, Shard, ShardThenVolume, Volume};
    let rows = [
        ((false, [None, None, None]), (1, 1, 0)),
        ((false, [None, Volume, None]), (1, 1, 0)),
        ((false, [None, Shard, None]), (1, 2, 0)),
        ((false, [None, ShardThenVolume, None]), (1, 2, 0)),
        ((true, [None, None, None]), (1, 1, 0)),
        ((true, [None, Volume, None]), (2, 1, 1)),
        ((true, [None, Shard, None]), (1, 1, 0)),
        ((true, [None, ShardThenVolume, None]), (2, 2, 1)),
        ((false, [Volume, None, None]), (2, 1, 1)),
        ((false, [Shard, None, None]), (1, 2, 0)),
        ((true, [ShardThenVolume, None, None]), (2, 2, 1)),
        ((true, [None, None, ShardThenVolume]), (1, 1, 0)),
    ];
    for ((shard_first, commits), (volume, shard, singles)) in rows {
        let (mut host, world) = host(Option::None);
        host.read_volume(record().active).unwrap();
        world.borrow_mut().answer = Answer {
            shard_first,
            commits,
        };
        let viewed = view(&mut host);
        let world = world.borrow();
        assert_eq!(
            (viewed, world.singles, world.pairs),
            (Some((volume, shard)), singles, 1),
            "shard first {shard_first}, commits {commits:?}"
        );
        assert!(shard >= world.shard_at[volume as usize]);
    }
}

#[test]
fn views_of_a_volume_record_at_the_version_last_read_send_no_shard_read_of_their_own() {
    let (mut host, world) = host(None);
    host.read_volume(record().active).unwrap();
    for _ in 0..9 {
        assert_eq!(view(&mut host), Some((1, 1)));
    }
    let world = world.borrow();
    assert_eq!((world.pairs, world.singles), (9, 0));
}

#[test]
fn a_view_of_a_client_that_holds_no_version_of_the_volume_record_reads_the_shard_record_again() {
    let (mut host, world) = host(None);
    assert_eq!(view(&mut host), Some((1, 1)));
    assert_eq!(view(&mut host), Some((1, 1)));
    let world = world.borrow();
    assert_eq!((world.pairs, world.singles), (2, 1));
}

#[test]
fn a_pair_answered_with_one_result_returns_both_reads_unavailable() {
    let (mut host, world) = host(None);
    host.read_volume(record().active).unwrap();
    world.borrow_mut().short = true;
    let (volume_read, shard_read) = host.read_view(record().active, shard(), SENT_AT);
    assert_eq!(volume_read.err(), Some(StoreError::Unavailable));
    assert_eq!(shard_read.err(), Some(StoreError::Unavailable));
    assert_eq!(world.borrow().singles, 0);
    assert!(!host.withdrawn());
}

#[test]
fn a_pair_behind_a_moved_volume_record_whose_second_shard_read_fails_returns_its_shard_read_beside_an_unavailable_volume_read()
 {
    let (mut host, world) = host(None);
    host.read_volume(record().active).unwrap();
    {
        let mut world = world.borrow_mut();
        world.answer.commits[0] = Commits::Volume;
        world.single_out = true;
    }
    let (volume_read, shard_read) = host.read_view(record().active, shard(), SENT_AT);
    assert_eq!(volume_read.err(), Some(StoreError::Unavailable));
    let shard_read = shard_read.expect("the pair's shard read");
    assert_eq!(
        (shard_read.version().get(), shard_read.sent_at),
        (1, Some(SENT_AT))
    );
    assert_eq!(world.borrow().singles, 1, "the shard record was read again");
    assert!(!host.withdrawn());
    {
        let mut world = world.borrow_mut();
        world.answer = QUIET;
        world.single_out = false;
    }
    assert_eq!(view(&mut host), Some((2, 1)), "the next view");
}
