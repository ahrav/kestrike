//! The fixture measures store traffic from [`Fencing`] after shard creation and initial fencing. It counts requests
//! and value bytes separately for reads and writes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::num::{NonZeroU16, NonZeroU32};
use std::rc::Rc;
use std::time::Instant;

use super::super::super::seeded::SplitMix64;
use super::{ENTRY_LEN, Entry, Fencing, Interval, Progress, page_len, page_of};
use crate::failover::records::{Namespace, ShardRecord};
use crate::storage::store::sim::NAMESPACE;
use crate::storage::store::{
    Client, ITEM_LIMIT, Item, Key, Outcome, Refusal, Store, Unavailable, Version, Watermark,
    WatermarkLog, Write,
};
use crate::storage::store_tests::record;
use crate::storage::{CacheVersion, session_at};

const INTERVALS: usize = 4;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Tally {
    reads: u64,
    writes: u64,
    read_bytes: u64,
    written_bytes: u64,
}

#[derive(Clone, Default)]
struct Plain {
    items: Rc<RefCell<HashMap<Key, Item>>>,
    tally: Rc<RefCell<Tally>>,
}

impl Plain {
    fn taken(&self) -> Tally {
        std::mem::take(&mut *self.tally.borrow_mut())
    }
}

impl Store for Plain {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let item = self.items.borrow().get(key).cloned();
        let mut tally = self.tally.borrow_mut();
        tally.reads += 1;
        tally.read_bytes += item.as_ref().map_or(0, |item| item.value.len() as u64);
        Ok(item)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        let mut tally = self.tally.borrow_mut();
        tally.writes += 1;
        tally.written_bytes += value.len() as u64;
        if value.len() > ITEM_LIMIT {
            return Outcome::NotCommitted(Refusal::Rejected);
        }
        let mut items = self.items.borrow_mut();
        let next = match (write, items.get(key)) {
            (Write::Create(_), None) => Some(Version::FIRST),
            (Write::Exact { expect, .. }, Some(item)) if item.version == *expect => {
                item.version.next()
            }
            _ => return Outcome::NotCommitted(Refusal::Condition),
        };
        let Some(version) = next else {
            return Outcome::NotCommitted(Refusal::Rejected);
        };
        let value = value.clone();
        items.insert(*key, Item { version, value });
        Outcome::Committed(version)
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }
}

struct Still;

impl WatermarkLog for Still {
    fn load(&self) -> std::io::Result<Watermark> {
        Ok(Watermark::default())
    }

    fn record(&mut self, _mark: &Watermark) -> std::io::Result<()> {
        Ok(())
    }
}

struct Tenure {
    store: Plain,
    client: Client<Plain, Still>,
    shard: ShardRecord,
    fencing: Fencing,
}

fn tenure(pages: u16, cap: usize) -> Tenure {
    let shard = ShardRecord {
        pages: NonZeroU16::new(pages).expect("a page count above zero"),
        page_cap: u32::try_from(cap)
            .ok()
            .and_then(NonZeroU32::new)
            .expect("a page cap above zero"),
        ..record()
    };
    let store = Plain::default();
    let mut client = Client::open(store.clone(), Still).expect("a client");
    client.create_shard(shard).expect("the shard and its pages");
    let mut fencing = Fencing::new(&shard, &session_at(3, 0), INTERVALS).expect("a fencing");
    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Done));
    store.taken();
    Tenure {
        store,
        client,
        shard,
        fencing,
    }
}

fn fresh(rng: &mut SplitMix64) -> [u8; 32] {
    let mut key = [0; 32];
    for chunk in key.as_chunks_mut::<8>().0 {
        *chunk = rng.next_u64().to_le_bytes();
    }
    key
}

fn at(version: u64) -> Interval {
    Interval::new(CacheVersion(version), CacheVersion(version)).expect("one version")
}

fn entries_of(cap: usize) -> usize {
    (cap - page_len(0)) / ENTRY_LEN
}

fn saturated(tenure: &Tenure) -> usize {
    (tenure.fencing.census())
        .expect("every page is fenced")
        .saturated
}

fn invalidate(tenure: &mut Tenure, entries: &[Entry]) {
    let covered = tenure.fencing.cover_page(&mut tenure.client, entries);
    assert_eq!(covered, Ok(Progress::Done));
}

/// `refenced` replaces the tenure's fencing with a successor's at `attempts` and returns the fence's requests.
fn refenced(tenure: &mut Tenure, attempts: u32) -> Tally {
    let session = session_at(3, attempts);
    let mut next = Fencing::new(&tenure.shard, &session, INTERVALS).expect("a fencing");
    tenure.store.taken();
    assert_eq!(next.fence_all(&mut tenure.client), Ok(Progress::Done));
    tenure.fencing = next;
    tenure.store.taken()
}

#[derive(Debug, Clone, Copy, Default)]
struct Mark {
    keys: u64,
    writes: u64,
    written_bytes: u64,
    pairs: usize,
    heap: usize,
    marked_nanos: u128,
    slowest_nanos: u128,
}

/// `spent` invalidates fresh keys at version 1, `held` drawn a round with each page's keys of a round in one
/// write, and returns the marks at the first saturated page, at half the pages and at every page, up to `marks`.
fn spent(tenure: &mut Tenure, seed: u64, held: usize, marks: usize) -> Vec<Mark> {
    let pages = tenure.shard.pages;
    let goals = [
        1,
        usize::from(pages.get()).div_ceil(2),
        usize::from(pages.get()),
    ];
    let mut rng = SplitMix64::new(seed);
    let (mut reached, mut sum) = (Vec::new(), Mark::default());
    while reached.len() < marks {
        let mut round: Vec<Entry> = (0..held).map(|_| (fresh(&mut rng), at(1))).collect();
        round.sort_by_key(|(key, _)| page_of(key, pages));
        for batch in round.chunk_by(|a, b| page_of(&a.0, pages) == page_of(&b.0, pages)) {
            let started = Instant::now();
            invalidate(tenure, batch);
            let nanos = started.elapsed().as_nanos();
            let tally = tenure.store.taken();
            sum.keys += batch.len() as u64;
            sum.writes += tally.writes;
            sum.written_bytes += tally.written_bytes;
            let marked = reached.len() < marks && saturated(tenure) >= goals[reached.len()];
            if !marked {
                sum.slowest_nanos = sum.slowest_nanos.max(nanos);
            }
            while reached.len() < marks && saturated(tenure) >= goals[reached.len()] {
                let coverage = tenure.fencing.coverage().expect("a fenced tenure");
                reached.push(Mark {
                    pairs: tenure.fencing.growth().pairs,
                    heap: coverage.heap_bytes(),
                    marked_nanos: nanos,
                    ..sum
                });
            }
        }
    }
    reached
}

/// `thrown` returns the count of keys drawn from `seed` when one page first holds more than `entries` of them.
fn thrown(pages: NonZeroU16, entries: usize, seed: u64) -> u64 {
    let mut rng = SplitMix64::new(seed);
    let mut held = vec![0usize; usize::from(pages.get())];
    for keys in 1.. {
        let page = usize::from(page_of(&fresh(&mut rng), pages));
        held[page] += 1;
        if held[page] > entries {
            return keys;
        }
    }
    unreachable!("a page passes its entries")
}

fn asked() -> bool {
    std::env::var_os("OUTSIDE_PROBE").is_some()
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

#[test]
fn outside_probe_spends_a_shard_s_pages() {
    if !asked() {
        return;
    }
    let pages: u16 = setting("OUTSIDE_PURGE_PAGES", 64);
    let cap: usize = setting("OUTSIDE_PURGE_CAP", 4096);
    let seed: u64 = setting("OUTSIDE_PURGE_SEED", 1);
    let held: usize = setting("OUTSIDE_PURGE_HELD", 1);
    let marks: usize = setting("OUTSIDE_PURGE_MARKS", 3);
    let per = entries_of(cap);
    let room = u64::from(pages) * per as u64;
    let mut tenure = tenure(pages, cap);
    let started = Instant::now();
    let reached = spent(&mut tenure, seed, held, marks);
    let seconds = started.elapsed().as_secs_f64();
    for (name, mark) in ["first", "half", "all"].iter().zip(&reached) {
        println!(
            "BUDGET pages={pages} cap={cap} entries={per} room={room} seed={seed} held={held} mark={name} \
             keys={} share={:.4} writes={} written_bytes={} bytes_a_key={:.0} pairs={} heap={} \
             marked_nanos={} slowest_nanos={}",
            mark.keys,
            mark.keys as f64 / room as f64,
            mark.writes,
            mark.written_bytes,
            mark.written_bytes as f64 / mark.keys as f64,
            mark.pairs,
            mark.heap,
            mark.marked_nanos,
            mark.slowest_nanos,
        );
    }
    let fence = refenced(&mut tenure, 1);
    println!(
        "FENCE pages={pages} cap={cap} seed={seed} saturated={} reads={} writes={} read_bytes={} \
         written_bytes={} seconds={seconds:.1}",
        saturated(&tenure),
        fence.reads,
        fence.writes,
        fence.read_bytes,
        fence.written_bytes,
    );
}

#[test]
fn outside_probe_times_an_invalidation_by_its_page() {
    if !asked() {
        return;
    }
    let cap: usize = setting("OUTSIDE_PURGE_CAP", 4096);
    let per = entries_of(cap);
    let mut rng = SplitMix64::new(setting("OUTSIDE_PURGE_SEED", 1));
    for eighths in [1, 2, 4, 6, 7] {
        let mut tenure = tenure(1, cap);
        let mut held = 0;
        while held + 64 <= per * eighths / 8 {
            let batch: Vec<Entry> = (0..64).map(|_| (fresh(&mut rng), at(1))).collect();
            invalidate(&mut tenure, &batch);
            held += 64;
        }
        tenure.store.taken();
        let timed = 64.min(per - held);
        let started = Instant::now();
        for _ in 0..timed {
            invalidate(&mut tenure, &[(fresh(&mut rng), at(1))]);
        }
        let nanos = started.elapsed().as_nanos() / timed.max(1) as u128;
        let tally = tenure.store.taken();
        let coverage = tenure.fencing.coverage().expect("a fenced tenure");
        println!(
            "TIME cap={cap} entries={per} held={held} timed={timed} ns_a_write={nanos} bytes_a_write={} \
             reads={} saturated={} heap={}",
            tally.written_bytes / tally.writes.max(1),
            tally.reads,
            saturated(&tenure),
            coverage.heap_bytes(),
        );
    }
}

fn on(page: u16, pages: NonZeroU16, rng: &mut SplitMix64) -> [u8; 32] {
    loop {
        let key = fresh(rng);
        if page_of(&key, pages) == page {
            return key;
        }
    }
}

#[test]
fn a_page_past_its_cap_refuses_each_fill_of_its_keys_under_each_later_fence() {
    let mut tenure = tenure(4, page_len(8));
    let pages = tenure.shard.pages;
    let mut rng = SplitMix64::new(0x53);
    for version in 1..=8 {
        invalidate(&mut tenure, &[(on(1, pages, &mut rng), at(version))]);
    }
    assert_eq!(saturated(&tenure), 0);
    let bystander = on(1, pages, &mut rng);
    assert!(tenure.fencing.admits(&bystander, CacheVersion(9)));
    invalidate(&mut tenure, &[(on(1, pages, &mut rng), at(9))]);
    assert_eq!(saturated(&tenure), 1);
    for attempts in 1..=3 {
        refenced(&mut tenure, attempts);
        assert_eq!(saturated(&tenure), 1, "attempt {attempts}");
        let other = on(1, pages, &mut rng);
        for version in [0, 1, 9, 10, u64::MAX] {
            let version = CacheVersion(version);
            assert!(!tenure.fencing.admits(&bystander, version), "{version:?}");
            assert!(!tenure.fencing.admits(&other, version), "{version:?}");
        }
        let elsewhere = on(0, pages, &mut rng);
        assert!(tenure.fencing.admits(&elsewhere, CacheVersion(10)));
        invalidate(&mut tenure, &[(on(1, pages, &mut rng), at(20))]);
    }
    assert_eq!(saturated(&tenure), 1);
}

#[test]
fn each_invalidation_writes_its_page_whole_and_a_fence_reads_and_writes_every_page() {
    let mut tenure = tenure(2, page_len(64));
    let pages = tenure.shard.pages;
    let mut rng = SplitMix64::new(0x54);
    for held in 1..=64 {
        invalidate(&mut tenure, &[(on(0, pages, &mut rng), at(held))]);
        let written = Tally {
            writes: 1,
            written_bytes: page_len(held as usize) as u64,
            ..Tally::default()
        };
        assert_eq!(tenure.store.taken(), written, "entry {held}");
    }
    let both = (page_len(64) + page_len(0)) as u64;
    let fence = Tally {
        reads: 2,
        writes: 2,
        read_bytes: both,
        written_bytes: both,
    };
    assert_eq!(refenced(&mut tenure, 1), fence);
    assert_eq!(saturated(&tenure), 0);
}

#[test]
fn the_first_page_saturates_at_the_key_that_passes_its_entries() {
    for (pages, entries, seed) in [(4, 5, 1), (16, 20, 3), (64, 85, 2)] {
        let mut tenure = tenure(pages, page_len(entries));
        let first = spent(&mut tenure, seed, 1, 1)[0];
        assert_eq!(first.keys, thrown(tenure.shard.pages, entries, seed));
        assert_eq!(first.writes, first.keys);
        assert!(first.keys > entries as u64 && first.keys <= u64::from(pages) * entries as u64 + 1);
    }
}

/// `Folding` models one page whose pass of its entries blocks each version up to `floor` of each of its keys and
/// keeps the entries above the floor.
#[derive(Default)]
struct Folding {
    floor: Option<u64>,
    held: Vec<Entry>,
    folds: u64,
}

impl Folding {
    fn cover(&mut self, entry: Entry, entries: usize) {
        if (self.floor).is_some_and(|floor| entry.1.high().0 <= floor) {
            return;
        }
        self.held.push(entry);
        if self.held.len() > entries {
            let high = (self.held.iter()).map(|(_, interval)| interval.high().0);
            self.floor = self.floor.max(high.max());
            self.held.clear();
            self.folds += 1;
        }
    }

    fn excludes(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        let mut of_key = (self.held.iter()).filter(|(held, _)| held == key);
        (self.floor).is_some_and(|floor| version.0 <= floor)
            || match version.0 {
                0 => of_key.next().is_some(),
                _ => of_key.any(|(_, interval)| interval.contains(version)),
            }
    }
}

#[test]
fn a_fold_to_a_floor_holds_each_invalidated_version_and_admits_the_versions_above_it() {
    const ENTRIES: usize = 8;
    let mut tenure = tenure(1, page_len(ENTRIES));
    let mut folding = Folding::default();
    let mut rng = SplitMix64::new(0x55);
    let mut invalidated: Vec<([u8; 32], u64)> = Vec::new();
    let (mut admitted, mut passed) = (0, 0);
    for round in 1..=40u64 {
        let (key, version) = (fresh(&mut rng), round * 10);
        invalidate(&mut tenure, &[(key, at(version))]);
        folding.cover((key, at(version)), ENTRIES);
        invalidated.push((key, version));
        let whole = saturated(&tenure) == 1;
        assert_eq!(whole, round > ENTRIES as u64, "round {round}");
        for &(key, version) in &invalidated {
            for probe in [0, version - 1, version, version + 1] {
                let probe = CacheVersion(probe);
                let excluded = folding.excludes(&key, probe);
                let refused = !tenure.fencing.admits(&key, probe);
                assert!(excluded || !refused || whole, "round {round} {probe:?}");
                assert!(!excluded || refused, "round {round} {probe:?}");
            }
            assert!(folding.excludes(&key, CacheVersion(version)));
            assert!(folding.excludes(&key, CacheVersion(0)));
        }
        let later = (fresh(&mut rng), CacheVersion(version + 5));
        admitted += u64::from(tenure.fencing.admits(&later.0, later.1));
        passed += u64::from(!folding.excludes(&later.0, later.1));
    }
    assert_eq!((admitted, passed, folding.folds), (ENTRIES as u64, 40, 4));
}

#[test]
fn control_a_merge_that_keeps_its_entry_alone_leaves_the_page_below_its_cap() {
    let mut tenure = tenure(4, page_len(8));
    let pages = tenure.shard.pages;
    let mut rng = SplitMix64::new(0x53);
    let bystander = on(1, pages, &mut rng);
    super::SHRINKS.with(|plant| plant.set(true));
    for version in 1..=9 {
        invalidate(&mut tenure, &[(on(1, pages, &mut rng), at(version))]);
    }
    super::SHRINKS.with(|plant| plant.set(false));
    assert_eq!(saturated(&tenure), 0);
    assert_eq!(tenure.store.taken().written_bytes, 9 * page_len(1) as u64);
    refenced(&mut tenure, 1);
    assert!(tenure.fencing.admits(&bystander, CacheVersion(9)));
}
