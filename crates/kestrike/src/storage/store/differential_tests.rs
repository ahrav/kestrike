//! The differential store answers a page's reads and writes as a store that keeps the page in one record, holds
//! every acknowledged commit against delayed, parked and repeated writes of two writers, commits a page's change
//! for the write units of its tail, and carries a tenure's acknowledged entries through its successor's fence.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::num::{NonZeroU16, NonZeroU32};
use std::rc::Rc;

use super::differential::{Differential, Shape};
use super::sim::{Arm, MemLog, Shared};
use super::{Client, Instance, Item, Key, Outcome, Refusal, Store, Unavailable, Version, Write};
use crate::failover::records::{CoveragePage, Namespace, Record, ShardRecord};
use crate::storage::page_coverage::{Coverage, ENTRY_LEN, Fencing, Interval, Progress, page_len};
use crate::storage::seeded::SplitMix64;
use crate::storage::store_tests::{page, record, shard};
use crate::storage::{CacheVersion, session_at};

/// A page's form with a unit small enough that a few appends fold.
const SHAPE: Shape = Shape {
    head: 19,
    chunk: 48,
    unit: 256,
};

fn key(page: u16) -> Key {
    Key::Page(shard(), page)
}

fn bytes(rng: &mut SplitMix64, len: usize) -> Vec<u8> {
    (0..len).map(|_| rng.next_u64() as u8).collect()
}

/// `old` with another header, some of its entries left out and some entries added behind the rest; a value of
/// fresh entries where `old` is no header and whole entries.
fn edited(rng: &mut SplitMix64, old: &[u8]) -> Vec<u8> {
    let mut next = bytes(rng, SHAPE.head);
    let (entries, rest) = (old.get(SHAPE.head..).unwrap_or(&[])).as_chunks::<{ SHAPE.chunk }>();
    if rest.is_empty() {
        let leave = rng.below(16);
        for entry in entries {
            if leave >= 8 || rng.below(leave + 1) != 0 {
                next.extend_from_slice(entry);
            }
        }
    }
    let added = rng.below(4) as usize;
    next.extend(bytes(rng, added * SHAPE.chunk));
    next
}

/// The next value a writer asks for over `old`: mostly an edit of it, at times bytes of no page's form.
fn drawn(rng: &mut SplitMix64, old: &[u8]) -> Vec<u8> {
    match rng.below(10) {
        0 => {
            let len = rng.below(300) as usize;
            bytes(rng, len)
        }
        _ => edited(rng, old),
    }
}

/// Every write and read of three pages answers through two differential stores over one store as it does on a
/// store that keeps each page in one record: the same outcome for each create and each exact-version write, at the
/// held version, a passed one and a later one, alone and in one call with the writes of the other pages, and the
/// same version and value for each read. The expected answers are the simulated store's own. A store that lost
/// an append behind a fold, joined a tail to the wrong base or counted a fold as two versions would answer
/// another value or version.
#[test]
fn a_page_reads_and_commits_as_a_page_of_one_record() {
    let mut rng = SplitMix64::new(0x1207_0001);
    for case in 0..48 {
        let (plain, under) = (Shared::new(), Shared::new());
        let mut one = plain.clone();
        let mut stores = [
            Differential::over(under.clone(), SHAPE),
            Differential::over(under.clone(), SHAPE),
        ];
        let mut current: [Option<Item>; 3] = [None, None, None];
        for step in 0..240 {
            let at = rng.below(3) as usize;
            let key = key(at as u16);
            let write = match &current[at] {
                None => Write::Create(drawn(&mut rng, &[])),
                Some(item) => {
                    let value = drawn(&mut rng, &item.value);
                    let held = item.version.get();
                    let expect = match rng.below(8) {
                        0 => held + 1 + rng.below(2),
                        1 if held > 1 => held - 1,
                        _ => held,
                    };
                    match rng.below(24) {
                        0 => Write::Create(value),
                        _ => Write::Exact {
                            expect: Version::new(expect).unwrap(),
                            value,
                        },
                    }
                }
            };
            let store = &mut stores[rng.below(2) as usize];
            let expected = one.write(&key, &write);
            let answered = match rng.below(4) {
                0 => store.write_all(&[(key, write.clone())])[0],
                _ => store.write(&key, &write),
            };
            assert_eq!(answered, expected, "case {case} step {step}");
            current[at] = one.read(&key).unwrap();
            if rng.below(3) == 0 {
                let store = &mut stores[rng.below(2) as usize];
                assert_eq!(
                    store.read(&key),
                    Ok(current[at].clone()),
                    "case {case} step {step}"
                );
            }
        }
        let keys = [key(0), key(1), key(2)];
        let call: Vec<(Key, Write)> = (keys.iter().zip(&current))
            .map(|(key, item)| match item {
                None => (*key, Write::Create(drawn(&mut rng, &[]))),
                Some(item) => {
                    let value = drawn(&mut rng, &item.value);
                    let expect = item.version;
                    (*key, Write::Exact { expect, value })
                }
            })
            .collect();
        let expected = one.write_all(&call);
        assert_eq!(
            stores[0].write_all(&call),
            expected,
            "case {case}: one call"
        );
        let held = one.read_all(&keys);
        let mut fresh = Differential::over(under.clone(), SHAPE);
        assert_eq!(fresh.read_all(&keys), held, "case {case}: nothing held");
    }
}

/// The arms a write of the fault case takes: each keeps the store's contract.
const ARMS: [Arm; 11] = [
    Arm::Delay,
    Arm::Reorder,
    Arm::Hold,
    Arm::Duplicate,
    Arm::Timeout { commit: true },
    Arm::Timeout { commit: false },
    Arm::Failure { commit: true },
    Arm::Failure { commit: false },
    Arm::Throttled { commit: true },
    Arm::Throttled { commit: false },
    Arm::Unavailable,
];

/// A store that arms half of its writes with a drawn arm of [`ARMS`] and one read in eight with
/// [`Arm::Unavailable`].
struct Faulted {
    store: Shared,
    rng: SplitMix64,
}

impl Store for Faulted {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if self.rng.below(8) == 0 {
            self.store.schedule(Arm::Unavailable);
        }
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if self.rng.below(2) == 0 {
            (self.store).schedule(ARMS[self.rng.below(ARMS.len() as u64) as usize]);
        }
        self.store.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }
}

/// Two writers, each with its own differential store over one store whose writes are delayed, reordered, parked,
/// repeated, timed out, failed and throttled: every version a read or an acknowledged commit shows holds one
/// value, an acknowledged commit lands one version above its basis, and no read answers a version below one that
/// an earlier read or acknowledgment showed. A fold whose base write could land behind a later tail's appends
/// would show an acknowledged version with another value, or a read below it.
#[test]
fn an_acknowledged_commit_stands_in_every_later_read() {
    let mut rng = SplitMix64::new(0x1207_0002);
    for case in 0..400 {
        let under = Shared::new();
        let mut faulted = || {
            let store = Faulted {
                store: under.clone(),
                rng: SplitMix64::new(rng.next_u64()),
            };
            Differential::over(store, SHAPE)
        };
        let mut writers = [faulted(), faulted()];
        let key = key(0);
        let mut values: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
        let mut shown = |version: Version, value: &[u8], step: usize| {
            let held = values
                .entry(version.get())
                .or_insert_with(|| value.to_vec());
            assert_eq!(
                held, value,
                "case {case} step {step}: {version:?} holds one value"
            );
        };
        let first = edited(&mut rng, &[]);
        let created =
            Differential::over(under.clone(), SHAPE).write(&key, &Write::Create(first.clone()));
        assert_eq!(created, Outcome::Committed(Version::FIRST));
        shown(Version::FIRST, &first, 0);
        let mut floor = Version::FIRST;
        let mut bases: [Option<Item>; 2] = [None, None];
        for step in 1..160 {
            let who = rng.below(2) as usize;
            match (rng.below(10), &bases[who]) {
                (0, _) => drop(under.release()),
                (4.., Some(basis)) => {
                    let value = drawn(&mut rng, &basis.value);
                    let write = Write::Exact {
                        expect: basis.version,
                        value: value.clone(),
                    };
                    if let Outcome::Committed(version) = writers[who].write(&key, &write) {
                        assert_eq!(
                            Some(version),
                            basis.version.next(),
                            "case {case} step {step}"
                        );
                        shown(version, &value, step);
                        floor = floor.max(version);
                    }
                }
                _ => {
                    if let Ok(read) = writers[who].read(&key) {
                        let item = read.expect("the page stands");
                        assert!(item.version >= floor, "case {case} step {step}: {item:?}");
                        shown(item.version, &item.value, step);
                        floor = item.version;
                        bases[who] = Some(item);
                    }
                }
            }
        }
        drop(under.release());
        let item = Differential::over(under.clone(), SHAPE).read(&key);
        let item = item.unwrap().expect("the page stands");
        assert!(item.version >= floor, "case {case}: {item:?}");
        shown(item.version, &item.value, 160);
    }
}

/// A writer's fold closes the tail and its base write is parked with an unknown outcome. A second writer's append
/// then fails its condition on the closed tail, and its fold commits. The parked write, released behind that
/// commit, fails its condition, so the page holds the second writer's value one version above the first read.
#[test]
fn a_parked_base_write_fails_behind_another_writer_s_fold() {
    let mut rng = SplitMix64::new(0x1207_0003);
    let under = Shared::new();
    let (mut first, mut second) = (
        Differential::over(under.clone(), SHAPE),
        Differential::over(under.clone(), SHAPE),
    );
    let key = key(0);
    let start = edited(&mut rng, &[]);
    let created = first.write(&key, &Write::Create(start.clone()));
    assert_eq!(created, Outcome::Committed(Version::FIRST));
    assert_eq!(second.read(&key).unwrap().unwrap().value, start);
    let exact = |value: &[u8]| Write::Exact {
        expect: Version::FIRST,
        value: value.to_vec(),
    };
    // A value of no page's form folds: the close passes and the base write is parked.
    under.schedule(Arm::Pass);
    under.schedule(Arm::Hold);
    assert_eq!(first.write(&key, &exact(b"no page")), Outcome::Unknown);
    let mut next = start.clone();
    next.extend(bytes(&mut rng, SHAPE.chunk));
    let refused = Outcome::NotCommitted(Refusal::Condition);
    assert_eq!(
        second.write(&key, &exact(&next)),
        refused,
        "the tail is closed"
    );
    let read = second.read(&key).unwrap().unwrap();
    assert_eq!((read.version, &read.value), (Version::FIRST, &start));
    let second_version = Version::new(2).unwrap();
    assert_eq!(
        second.write(&key, &exact(&next)),
        Outcome::Committed(second_version)
    );
    assert_eq!(
        under.release(),
        [refused],
        "the parked base write names a replaced base"
    );
    for store in [&mut first, &mut second] {
        let read = store.read(&key).unwrap().unwrap();
        assert_eq!((read.version, &read.value), (second_version, &next));
    }
    assert_eq!(first.write(&key, &exact(b"no page")), refused);
}

/// A store that counts the write units of the commits it acknowledges: one unit for each started `unit` bytes of
/// the committed value.
struct Priced<S> {
    store: S,
    unit: usize,
    units: Rc<Cell<u64>>,
}

impl<S: Store> Store for Priced<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.store.write(key, write);
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        if matches!(outcome, Outcome::Committed(_)) {
            (self.units).set(self.units.get() + value.len().div_ceil(self.unit) as u64);
        }
        outcome
    }

    fn limit(&self, key: &Key) -> usize {
        self.store.limit(key)
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn instance(&self) -> Instance {
        self.store.instance()
    }
}

/// Eleven writes that each add one entry to a page of 200 entries, at 1,024 bytes a unit. The page's value is
/// 19 + 48 * 200 = 9,619 bytes, so each write of the whole page costs 10 units while the value stays at or under
/// 10,240 bytes, 110 for the eleven. Through the differential store the first ten commit a tail of
/// 30 + 19 + 48 * k bytes, 1 unit each, and the eleventh would spend 11 units against a base of
/// 12 + 9,619 + 48 * 11 = 10,159 bytes, 10 units, so it folds: 1 unit for the close and 10 for the base, 21 in
/// all. A store that folded at every write would count 121 and one that never folded 11.
#[test]
fn eleven_appends_to_a_page_of_two_hundred_entries_cost_21_units_where_the_page_costs_110() {
    let mut rng = SplitMix64::new(0x1207_0004);
    let shape = Shape {
        unit: 1024,
        ..SHAPE
    };
    let priced = |units: &Rc<Cell<u64>>| Priced {
        store: Shared::new(),
        unit: 1024,
        units: units.clone(),
    };
    let (whole, parts) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut plain = priced(&whole);
    let mut differential = Differential::over(priced(&parts), shape);
    let mut value = bytes(&mut rng, 19 + 48 * 200);
    let key = key(0);
    for store in [&mut plain as &mut dyn Store, &mut differential] {
        let created = store.write(&key, &Write::Create(value.clone()));
        assert_eq!(created, Outcome::Committed(Version::FIRST));
    }
    let (whole_before, parts_before) = (whole.get(), parts.get());
    assert_eq!((whole_before, parts_before), (10, 10), "the creates");
    for expect in 1..=11 {
        value.extend(bytes(&mut rng, 48));
        let write = Write::Exact {
            expect: Version::new(expect).unwrap(),
            value: value.clone(),
        };
        let committed = Outcome::Committed(Version::new(expect + 1).unwrap());
        for store in [&mut plain as &mut dyn Store, &mut differential] {
            assert_eq!(store.write(&key, &write), committed, "write {expect}");
        }
    }
    assert_eq!(whole.get() - whole_before, 110);
    assert_eq!(parts.get() - parts_before, 21);
    let read = differential.read(&key).unwrap().unwrap();
    assert_eq!((read.version.get(), read.value), (12, value));
}

/// A value over the store's limit for a page is refused with no request of the store, and the limit the store
/// states for a page is the store's own less the base record's 12 bytes.
#[test]
fn a_value_over_the_page_s_limit_is_refused_with_no_request() {
    let under = Shared::new();
    under.0.borrow_mut().limit = 600;
    let mut store = Differential::over(under.clone(), SHAPE);
    let key = key(0);
    assert_eq!(store.limit(&key), 588);
    assert_eq!(store.limit(&Key::Shard(shard())), 600);
    let created = store.write(&key, &Write::Create(vec![7; 588]));
    assert_eq!(created, Outcome::Committed(Version::FIRST));
    let requests = under.0.borrow().requests(&key);
    let over = Write::Exact {
        expect: Version::FIRST,
        value: vec![7; 589],
    };
    assert_eq!(
        store.write(&key, &over),
        Outcome::NotCommitted(Refusal::Rejected)
    );
    assert_eq!(under.0.borrow().requests(&key), requests);
    assert_eq!(under.0.borrow().requests(&Key::Page(shard(), 0x8000)), 0);
}

/// The form of a coverage page's value, at 1,024 bytes a write unit.
fn page_shape() -> Shape {
    Shape {
        head: page_len(0),
        chunk: ENTRY_LEN,
        unit: 1024,
    }
}

/// One tenure fences four pages and covers 300 entries of 40 keys, one entry a write, and a second tenure fences
/// the pages behind it, once on a store that keeps each page in one record and once through the differential
/// store. Both runs acknowledge the same writes, and behind each tenure the pages and the tenure's coverage are
/// equal, read through a differential store that holds nothing. A differential store that kept a dropped interval,
/// lost an entry at a fold or joined a tail to a fence it did not carry would leave another page.
#[test]
fn two_tenures_leave_the_pages_a_store_of_one_record_a_page_holds() {
    let shard = ShardRecord {
        pages: NonZeroU16::new(4).unwrap(),
        page_cap: NonZeroU32::new(page_len(60) as u32).unwrap(),
        ..record()
    };
    let mut rng = SplitMix64::new(0x1207_0005);
    let keys: Vec<[u8; 32]> = (0..40)
        .map(|_| bytes(&mut rng, 32).try_into().unwrap())
        .collect();
    let entries: Vec<([u8; 32], Interval)> = (0..300)
        .map(|_| {
            let low = rng.below(64);
            let high = CacheVersion(low + rng.below(3));
            let interval = Interval::new(CacheVersion(low), high).unwrap();
            (keys[rng.below(40) as usize], interval)
        })
        .collect();
    let (plain, under) = (Shared::new(), Shared::new());
    let pages =
        |store: &Shared| -> Vec<CoveragePage> { (0..4).map(|at| page(store, at)).collect() };
    let joined = |store: &Shared| -> Vec<CoveragePage> {
        let mut fresh = Differential::over(store.clone(), page_shape());
        let keys: Vec<Key> = (0..4).map(|at| Key::Page(shard.shard, at)).collect();
        let read = fresh.read_all(&keys).into_iter();
        read.map(|item| CoveragePage::decode(&item.unwrap().unwrap().value).unwrap())
            .collect()
    };
    let mut whole = Client::open(plain.clone(), MemLog::default()).unwrap();
    let store = Differential::over(under.clone(), page_shape());
    let mut parts = Client::open(store, MemLog::default()).unwrap();
    whole.create_shard(shard).unwrap();
    parts.create_shard(shard).unwrap();
    let first = session_at(3, 0);
    let mut by_whole = Fencing::new(&shard, &first, 2).unwrap();
    let mut by_parts = Fencing::new(&shard, &first, 2).unwrap();
    for at in 0..4 {
        assert_eq!(by_whole.fence(&mut whole, at), Ok(Progress::Done));
        assert_eq!(by_parts.fence(&mut parts, at), Ok(Progress::Done));
    }
    for (at, entry) in entries.iter().enumerate() {
        let covered = by_whole.cover_page(&mut whole, &[*entry]);
        assert_eq!(
            by_parts.cover_page(&mut parts, &[*entry]),
            covered,
            "entry {at}"
        );
    }
    assert_eq!(joined(&under), pages(&plain));
    assert_eq!(by_parts.coverage(), by_whole.coverage());
    assert!(by_whole.coverage().is_some());

    let second = session_at(3, 1);
    let mut whole = Client::open(plain.clone(), MemLog::default()).unwrap();
    let store = Differential::over(under.clone(), page_shape());
    let mut parts = Client::open(store, MemLog::default()).unwrap();
    let mut by_whole = Fencing::new(&shard, &second, 2).unwrap();
    let mut by_parts = Fencing::new(&shard, &second, 2).unwrap();
    assert_eq!(by_whole.fence_all(&mut whole), Ok(Progress::Done));
    assert_eq!(by_parts.fence_all(&mut parts), Ok(Progress::Done));
    assert_eq!(joined(&under), pages(&plain));
    assert_eq!(by_parts.coverage(), by_whole.coverage());
    assert!(pages(&plain).iter().all(|page| page.fence == second.get()));
}

/// A tenure fences four pages and covers entries through a differential store whose writes are delayed,
/// reordered, parked, repeated, timed out, failed and throttled, and a successor then fences the pages through a
/// store with no fault while the first tenure's parked writes still stand. The parked writes are released behind
/// the successor's fence. The successor's coverage and the pages as the store then holds them cover every entry
/// the first tenure acknowledged, the pages keep the successor's fence, and the first tenure acknowledges nothing
/// more. A store that joined a tail to a base the tail does not name would show a page without an acknowledged
/// entry or under the first tenure's fence. A fold's close is not held by this case: the fold rule sends the
/// successor's fence write to the base wherever the first tenure's last write went there.
#[test]
fn a_successor_s_fence_carries_every_acknowledged_entry_past_its_predecessor_s_parked_writes() {
    let shard = ShardRecord {
        pages: NonZeroU16::new(4).unwrap(),
        page_cap: NonZeroU32::new(page_len(60) as u32).unwrap(),
        ..record()
    };
    let keys: Vec<Key> = (0..4).map(|at| Key::Page(shard.shard, at)).collect();
    let (first, second) = (session_at(3, 0), session_at(3, 1));
    let mut rng = SplitMix64::new(0x1207_0006);
    let mut acknowledged = 0;
    for case in 0..200 {
        let under = Shared::new();
        let plain = Differential::over(under.clone(), page_shape());
        (Client::open(plain, MemLog::default()).unwrap())
            .create_shard(shard)
            .unwrap();
        let faulted = Faulted {
            store: under.clone(),
            rng: SplitMix64::new(rng.next_u64()),
        };
        let store = Differential::over(faulted, page_shape());
        let mut old = Client::open(store, MemLog::default()).unwrap();
        let mut by_old = Fencing::new(&shard, &first, 2).unwrap();
        let fenced = (0..64).any(|_| by_old.fence_all(&mut old) == Ok(Progress::Done));
        let pool: Vec<[u8; 32]> = (0..24)
            .map(|_| bytes(&mut rng, 32).try_into().unwrap())
            .collect();
        let entry = |rng: &mut SplitMix64| {
            let low = rng.below(64);
            let high = CacheVersion(low + rng.below(3));
            let interval = Interval::new(CacheVersion(low), high).unwrap();
            (pool[rng.below(24) as usize], interval)
        };
        let mut held = Vec::new();
        let covers = if fenced { 80 } else { 0 };
        for _ in 0..covers {
            let entry = entry(&mut rng);
            match by_old.cover_page(&mut old, &[entry]) {
                Ok(Progress::Done) => held.push(entry),
                Ok(Progress::Unresolved) => {}
                Err(_) => break,
            }
            if rng.below(16) == 0 {
                drop(under.release());
            }
        }
        acknowledged += held.len();

        let store = Differential::over(under.clone(), page_shape());
        let mut new = Client::open(store, MemLog::default()).unwrap();
        let mut by_new = Fencing::new(&shard, &second, 2).unwrap();
        assert_eq!(
            by_new.fence_all(&mut new),
            Ok(Progress::Done),
            "case {case}"
        );
        drop(under.release());
        for _ in 0..8 {
            let late = by_old.cover_page(&mut old, &[entry(&mut rng)]);
            assert_ne!(late, Ok(Progress::Done), "case {case}: behind the fence");
        }
        drop(under.release());
        let read = Differential::over(under.clone(), page_shape()).read_all(&keys);
        let pages: Vec<CoveragePage> = (read.into_iter())
            .map(|item| CoveragePage::decode(&item.unwrap().unwrap().value).unwrap())
            .collect();
        assert!(
            pages.iter().all(|page| page.fence == second.get()),
            "case {case}"
        );
        let stored = Coverage::of_pages(shard.pages, &pages);
        let carried = by_new.coverage().expect("the successor fenced every page");
        for (key, interval) in held {
            for version in [interval.low(), interval.high()] {
                assert!(
                    carried.covers(&key, version),
                    "case {case}: {key:?} {version:?}"
                );
                assert!(
                    stored.covers(&key, version),
                    "case {case}: {key:?} {version:?}"
                );
            }
        }
    }
    assert!(
        acknowledged > 4_000,
        "the cases acknowledge entries: {acknowledged}"
    );
}
