//! INVALIDATEs of distinct keys, run against a shard's coverage pages over the store double `Lean`. The cases
//! count the page requests and value bytes of the acknowledgments and of each later tenure's fencing, and the
//! INVALIDATEs acknowledged when the first page, half the pages and every page read saturated.
//! `outside_flood_spends_a_shards_coverage_pages` prints its rows when `OUTSIDE_FLOOD` is set.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::num::{NonZeroU16, NonZeroU32};
use std::rc::Rc;

use super::{Coverage, ENTRY_LEN, Entry, Fencing, Interval, Limits, Progress, page_len, page_of};
use crate::failover::records::{Namespace, ShardRecord};
use crate::storage::store::sim::{MemLog, NAMESPACE, Shared};
use crate::storage::store::{
    Client, ITEM_LIMIT, Item, Key, Outcome, Refusal, Store, Unavailable, Version, Write,
};
use crate::storage::store_tests::{client as plain_client, record, shard};
use crate::storage::{CacheVersion, session_at};

const INTERVALS: usize = 4;
const ROUNDS: usize = 8;

fn printing() -> bool {
    std::env::var_os("OUTSIDE_FLOOD").is_some()
}

/// The store requests of the coverage pages and their value bytes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Tally {
    reads: u64,
    read_bytes: u64,
    writes: u64,
    write_bytes: u64,
}

/// A store that keeps the last version of each record and refuses a value above [`ITEM_LIMIT`]. It counts the
/// requests of the coverage pages. Clones share the records and the tally.
#[derive(Clone, Default)]
struct Lean {
    items: Rc<RefCell<BTreeMap<Key, Item>>>,
    tally: Rc<RefCell<Tally>>,
}

impl Lean {
    fn take(&self) -> Tally {
        std::mem::take(&mut *self.tally.borrow_mut())
    }
}

impl Store for Lean {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let item = self.items.borrow().get(key).cloned();
        if matches!(key, Key::Page(..)) {
            let mut tally = self.tally.borrow_mut();
            tally.reads += 1;
            tally.read_bytes += item.as_ref().map_or(0, |item| item.value.len() as u64);
        }
        Ok(item)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        if matches!(key, Key::Page(..)) {
            let mut tally = self.tally.borrow_mut();
            tally.writes += 1;
            tally.write_bytes += value.len() as u64;
        }
        if value.len() > ITEM_LIMIT {
            return Outcome::NotCommitted(Refusal::Rejected);
        }
        let mut items = self.items.borrow_mut();
        let version = match (write, items.get(key)) {
            (Write::Create(_), None) => Version::FIRST,
            (Write::Exact { expect, .. }, Some(item)) if item.version == *expect => {
                match expect.next() {
                    Some(next) => next,
                    None => return Outcome::NotCommitted(Refusal::Rejected),
                }
            }
            _ => return Outcome::NotCommitted(Refusal::Condition),
        };
        items.insert(
            *key,
            Item {
                version,
                value: value.clone(),
            },
        );
        Outcome::Committed(version)
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }
}

#[derive(Debug, Clone, Copy)]
struct Shape {
    pages: u16,
    page_cap: u32,
}

impl Shape {
    fn settings(self) -> ShardRecord {
        ShardRecord {
            pages: NonZeroU16::new(self.pages).unwrap(),
            page_cap: NonZeroU32::new(self.page_cap).unwrap(),
            ..record()
        }
    }

    /// The entries one page encodes within its cap.
    fn page_entries(self) -> u64 {
        ((self.page_cap as usize - page_len(0)) / ENTRY_LEN) as u64
    }

    fn budget(self) -> u64 {
        u64::from(self.pages) * self.page_entries()
    }

    fn limits(self) -> Limits {
        Limits {
            intervals: INTERVALS,
            page_bytes: self.page_cap as usize,
        }
    }
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Where a run's keys land: on the page a seeded draw gives, or on one page.
#[derive(Debug, Clone, Copy)]
enum Keys {
    Drawn,
    Aimed(u16),
}

/// The `n`th key of a run: `head` in the eight bytes that choose its page, then `n`.
fn key(n: u64, head: u64) -> [u8; 32] {
    let mut key = [0xa5; 32];
    key[..8].copy_from_slice(&head.to_le_bytes());
    key[8..16].copy_from_slice(&n.to_le_bytes());
    key
}

fn at(version: u64) -> Interval {
    Interval::new(CacheVersion(version), CacheVersion(version)).unwrap()
}

/// One run of INVALIDATEs of distinct keys through a chain of tenures on one store.
struct Run<S: Store + Clone> {
    store: S,
    shape: Shape,
    keys: Keys,
    draw: u64,
    issued: u64,
    tenure: u32,
    fencing: Fencing,
    client: Client<S, MemLog>,
}

impl<S: Store + Clone> Run<S> {
    fn next_key(&mut self) -> [u8; 32] {
        let n = self.issued;
        self.issued += 1;
        match self.keys {
            Keys::Drawn => key(n, splitmix(&mut self.draw)),
            Keys::Aimed(page) => key(n, u64::from(page) + n * u64::from(self.shape.pages)),
        }
    }

    /// Ends the tenure and fences every page under the next one.
    fn succeed(&mut self) {
        self.tenure += 1;
        self.client = Client::open(self.store.clone(), MemLog::default()).unwrap();
        self.fencing = Fencing::fenced(
            &mut self.client,
            &self.shape.settings(),
            &session_at(3, self.tenure),
            INTERVALS,
            ROUNDS,
        )
        .unwrap();
    }

    fn saturated(&self) -> usize {
        self.fencing.census().unwrap().saturated
    }

    /// Acknowledges one INVALIDATE of a new key, one page write a call.
    fn invalidate(&mut self) {
        let entry: Entry = (self.next_key(), at(1));
        let done = self.fencing.cover_page(&mut self.client, &[entry]);
        assert_eq!(done, Ok(Progress::Done), "INVALIDATE {}", self.issued);
    }
}

fn run<S: Store + Clone>(store: S, shape: Shape, keys: Keys) -> Run<S> {
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    client.create_shard(shape.settings()).unwrap();
    let fencing = Fencing::fenced(
        &mut client,
        &shape.settings(),
        &session_at(3, 1),
        INTERVALS,
        ROUNDS,
    )
    .unwrap();
    Run {
        store,
        shape,
        keys,
        draw: 1,
        issued: 0,
        tenure: 1,
        fencing,
        client,
    }
}

/// Acknowledges INVALIDATEs until `until` holds or `cap` of them ran, and returns their count and store traffic.
fn stretch(run: &mut Run<Lean>, cap: u64, until: impl Fn(&Run<Lean>) -> bool) -> (u64, Tally) {
    let from = run.issued;
    run.store.take();
    while !until(run) && run.issued - from < cap {
        run.invalidate();
    }
    (run.issued - from, run.store.take())
}

/// A successor's fencing of every page, as its store traffic.
fn fence(run: &mut Run<Lean>) -> Tally {
    run.store.take();
    run.succeed();
    run.store.take()
}

fn row(name: &str, shape: Shape, acked: u64, tally: Tally) {
    if printing() {
        println!(
            "OUTSIDE pages={} cap={} {name}: acked={acked} of_budget={:.4} reads={} read_bytes={} writes={} \
             write_bytes={}",
            shape.pages,
            shape.page_cap,
            acked as f64 / shape.budget() as f64,
            tally.reads,
            tally.read_bytes,
            tally.writes,
            tally.write_bytes,
        );
    }
}

/// Whether a fresh key of each page is refused at version 0, at version 1 and at the last version.
fn refused_everywhere(fencing: &Fencing, shape: Shape) -> bool {
    (0..shape.pages).all(|page| {
        let fresh = key(u64::MAX, u64::from(page));
        assert_eq!(page_of(&fresh, fencing.pages()), page);
        [0, 1, u64::MAX]
            .iter()
            .all(|&version| !fencing.admits(&fresh, CacheVersion(version)))
    })
}

/// The whole run on one shape: INVALIDATEs of drawn keys to half the pages' entries, to the first saturated page,
/// to half the pages saturated and to every page saturated, with a successor's fencing at each point, and then a
/// tenure of the next generation behind a flip. Returns the INVALIDATEs acknowledged at the first, the half and the
/// last saturation.
fn spent(shape: Shape) -> (u64, u64, u64) {
    let store = Lean::default();
    let mut run = run(store.clone(), shape, Keys::Drawn);
    let (budget, pages) = (shape.budget(), usize::from(shape.pages));
    row("create and first fencing", shape, 0, store.take());
    row("successor fencing at 0", shape, 0, fence(&mut run));
    let (acked, tally) = stretch(&mut run, budget / 2, |_| false);
    row("INVALIDATEs to half the budget", shape, acked, tally);
    row(
        "successor fencing at half",
        shape,
        run.issued,
        fence(&mut run),
    );
    let mut gauge = run.fencing.census().unwrap();
    let from = run.issued;
    store.take();
    while run.saturated() == 0 {
        gauge = run.fencing.census().unwrap();
        run.invalidate();
    }
    let first = run.issued;
    row(
        "INVALIDATEs to the first saturated page",
        shape,
        first - from,
        store.take(),
    );
    if printing() {
        println!(
            "OUTSIDE pages={} cap={} first saturated page at acked={first} of_budget={:.4}; the census one \
             INVALIDATE earlier: saturated={} largest={} capacity={}",
            shape.pages,
            shape.page_cap,
            first as f64 / budget as f64,
            gauge.saturated,
            gauge.largest,
            gauge.capacity,
        );
    }
    let (acked, tally) = stretch(&mut run, 4 * budget, |run| 2 * run.saturated() >= pages);
    let half = run.issued;
    row(
        "INVALIDATEs from the first to half the pages saturated",
        shape,
        acked,
        tally,
    );
    row(
        "successor fencing at half the pages saturated",
        shape,
        half,
        fence(&mut run),
    );
    let (acked, tally) = stretch(&mut run, 8 * budget, |run| run.saturated() == pages);
    let all = run.issued;
    assert_eq!(
        run.saturated(),
        pages,
        "every page saturates within eight budgets"
    );
    row(
        "INVALIDATEs from half to every page saturated",
        shape,
        acked,
        tally,
    );
    row(
        "successor fencing at every page saturated",
        shape,
        all,
        fence(&mut run),
    );
    let (acked, tally) = stretch(&mut run, 64, |_| false);
    row("64 INVALIDATEs on saturated pages", shape, acked, tally);
    assert!(
        refused_everywhere(&run.fencing, shape),
        "a saturated shard refuses every version"
    );

    let read = run.client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let flipped = run.client.flip(&read).unwrap();
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    assert_eq!(read.value().generation, flipped.generation());
    assert_eq!(read.value().generation.get(), 4);
    store.take();
    let next = Fencing::fenced(
        &mut client,
        read.value(),
        &session_at(4, 0),
        INTERVALS,
        ROUNDS,
    )
    .expect("the next generation's first tenure fences the same pages");
    row(
        "fencing by the next generation's tenure",
        shape,
        all,
        store.take(),
    );
    assert_eq!(next.census().unwrap().saturated, pages);
    assert!(
        refused_everywhere(&next, shape),
        "the next generation refuses every version too"
    );
    (first, half, all)
}

/// The in-memory coverage alone under the same drawn keys: the keys held at the first saturated page, at half
/// the pages and at every page.
fn cliff(shape: Shape) -> (u64, u64, u64) {
    let mut coverage = Coverage::new(NonZeroU16::new(shape.pages).unwrap(), shape.limits());
    let pages = usize::from(shape.pages);
    let (mut draw, mut held) = (1_u64, 0_u64);
    let (mut first, mut half) = (None, None);
    loop {
        coverage.add(key(held, splitmix(&mut draw)), at(1));
        held += 1;
        let saturated = coverage.saturated_pages;
        if saturated >= 1 {
            first.get_or_insert(held);
        }
        if 2 * saturated >= pages {
            half.get_or_insert(held);
        }
        if saturated == pages {
            return (first.unwrap(), half.unwrap(), held);
        }
    }
}

const FIXTURE: Shape = Shape {
    pages: 2,
    page_cap: 4096,
};

/// On the fixture's shape a page holds 84 entries, the first page saturates only past them, and both pages
/// saturate within eight budgets of drawn keys. From then on the shard refuses every version of every key, under
/// a successor and under the first tenure of the next generation alike.
#[test]
fn a_shards_pages_saturate_past_their_entries_and_stay_saturated_across_a_flip() {
    assert_eq!(FIXTURE.page_entries(), 84);
    let (first, half, all) = spent(FIXTURE);
    assert!(first > FIXTURE.page_entries(), "first at {first}");
    assert_eq!(half, first, "one page of two is half the pages");
    assert!(all > FIXTURE.budget(), "all at {all}");
    assert_eq!(
        cliff(FIXTURE),
        (first, half, all),
        "the in-memory coverage saturates with the pages"
    );
}

/// Keys aimed at page 0 saturate it with one INVALIDATE more than its entries. Every version of another key of
/// that page is then refused, and a key of the other page stays admitted. On the way, an INVALIDATE of an entry the
/// page already holds is acknowledged by one more write of the whole page.
#[test]
fn keys_aimed_at_one_page_saturate_it_and_leave_the_other_page_open() {
    let store = Lean::default();
    let mut run = run(store.clone(), FIXTURE, Keys::Aimed(0));
    let (some, _) = stretch(&mut run, 40, |_| false);
    let again = [(key(0, 0), at(1))];
    assert_eq!(
        run.fencing.cover_page(&mut run.client, &again),
        Ok(Progress::Done)
    );
    let repeat = store.take();
    row(
        "one INVALIDATE of an entry page 0 holds",
        FIXTURE,
        1,
        repeat,
    );
    assert_eq!(
        (repeat.writes, repeat.write_bytes),
        (1, page_len(40) as u64)
    );
    let (acked, tally) = stretch(&mut run, 2 * FIXTURE.budget(), |run| run.saturated() == 1);
    row(
        "INVALIDATEs aimed at page 0 to its saturation",
        FIXTURE,
        some + acked,
        tally,
    );
    assert_eq!(some + acked, FIXTURE.page_entries() + 1);
    let (on, off) = (key(u64::MAX, 0), key(u64::MAX, 1));
    for version in [0, 1, u64::MAX] {
        assert!(!run.fencing.admits(&on, CacheVersion(version)));
        assert!(run.fencing.admits(&off, CacheVersion(version)));
    }
}

/// The store double and the repository's simulated store hold the same page values behind the same INVALIDATEs.
#[test]
fn the_store_double_and_the_simulated_store_hold_the_same_pages() {
    let (lean, sim) = (Lean::default(), Shared::new());
    let mut on_lean = run(lean.clone(), FIXTURE, Keys::Drawn);
    let mut on_sim = run(sim.clone(), FIXTURE, Keys::Drawn);
    for _ in 0..FIXTURE.budget() + 8 {
        on_lean.invalidate();
        on_sim.invalidate();
    }
    for page in 0..FIXTURE.pages {
        let key = Key::Page(shard(), page);
        let held = lean.items.borrow().get(&key).cloned().unwrap();
        let stored = sim.0.borrow().current(&key).cloned().unwrap();
        assert_eq!(held, stored, "page {page}");
    }
    let _ = plain_client(&sim);
}

/// Prints the whole run on the fixture's shape and on two larger ones, and the in-memory coverage's saturation
/// points on shapes up to 4,096 pages at the store's item limit.
#[test]
fn outside_flood_spends_a_shards_coverage_pages() {
    if !printing() {
        return;
    }
    let item = u32::try_from(ITEM_LIMIT).unwrap();
    for shape in [
        FIXTURE,
        Shape {
            pages: 64,
            page_cap: 65_536,
        },
        Shape {
            pages: 8,
            page_cap: item,
        },
    ] {
        println!(
            "OUTSIDE pages={} cap={} entries_a_page={} budget={}",
            shape.pages,
            shape.page_cap,
            shape.page_entries(),
            shape.budget()
        );
        let points = spent(shape);
        assert_eq!(cliff(shape), points);
    }
    for (pages, page_cap) in [
        (64, 65_536),
        (256, 65_536),
        (256, item),
        (1024, item),
        (4096, item),
    ] {
        let shape = Shape { pages, page_cap };
        let (first, half, all) = cliff(shape);
        let share = |keys: u64| keys as f64 / shape.budget() as f64;
        println!(
            "OUTSIDE cliff pages={pages} cap={page_cap} entries_a_page={} budget={} first={first} ({:.4}) \
             half={half} ({:.4}) all={all} ({:.4})",
            shape.page_entries(),
            shape.budget(),
            share(first),
            share(half),
            share(all),
        );
    }
}
