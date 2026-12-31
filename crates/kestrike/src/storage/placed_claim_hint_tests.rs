//! The extent claim of `Storage::reserve_layout` (`storage/reserve.rs`) hints the key's
//! chain summary, both bucket lines, and the claimed slot's lines under the pool gate.
//!
//! A hint has no effect a program can observe, so each test counts the calls of `prefetch::hint`
//! (`WRITE_HINTS`) and `prefetch::hint_read` (`READ_HINTS`) on its own thread. The storage of the claim
//! tests is the indexed one of `publish_tests`: 16 slots, so the pool holds a placement window
//! (`free::WINDOW`, four slots), and one shard of 8 keys. The key is 32 bytes of 0x5A and the layout 4
//! metadata bytes and 20 body bytes.
//! A count cannot tell which lines were hinted, so the keyed claim is also judged by address:
//! `prefetch::HINT_LOG` records each hint's address and kind while a test keeps a log there.
//!
//! - `a_keyed_claim_hints_four_lines_of_the_slot_it_takes_and_three_bucket_lines`: With the key's
//!   fingerprint, `reserve_layout` must issue one write hint per distinct address from
//!   `Pool::prefetch_slot_claim` and `Storage::prefetch_bucket`. The test separately checks that
//!   `Storage::prefetch_bucket` hints the chain summary and both lines of the key's bucket.
//! - `a_keyed_claim_on_a_held_pool_gate_refuses_and_hints_nothing`: the same keyed claim while another
//!   holder has the pool gate refuses `Gate(Contended)` and leaves the hint log empty, so the claim's
//!   hints come after its gate try.
//! - `the_same_claim_without_a_key_hints_one_line`: the sibling. The same storage and layout with no
//!   fingerprint: `reserve_layout` itself issues no write hint, and `Storage::reserve`, the reservation with
//!   no key, issues exactly one write hint, the record line its completion writes, which it asks for
//!   after `reserve_layout` returned. That hint's address is the one `Pool::prefetch_record` hints for
//!   the slot the reservation took.
//! - `route_prefetching_returns_the_route_and_debits_the_charge_of_route`: for four fixed keys,
//!   `KeyHasher::route_prefetching` with the index's prefetch, for a writer and for a reader, returns
//!   the route `KeyHasher::route` returns and leaves an equal budget: one `HASH_CHARGE` of hash steps
//!   and nothing else. The three hints of each are, by address and kind, the chain summary and both
//!   lines of the bucket the returned route selects, worked out from the route's position and bucket and
//!   the index's run table. With a budget of zero both refuse `BudgetExhausted` and hint nothing. The
//!   storage of this test has three shards, the middle one disabled, and routes with the `by_first_byte`
//!   seam of `publish_tests`: the key of 0xFF bytes goes to position 1, shard 2 and bucket 1, the other
//!   three to position 0, shard 0 and bucket 0. A hint that takes its run by another number than the
//!   position, or its bucket by another number than the route's, then names other lines.
//!
//! Each test reads what it judges into plain values inside a function that ends the reservation and
//! the storage, and asserts afterwards, premises first.

use std::cell::Cell;
use std::sync::atomic::AtomicU64;

use super::budget::{WorkBudget, WorkCounters};
use super::free::window_of;
use super::gate::GateError;
use super::layout::AllocationLayout;
use super::owner::Storage;
use super::prefetch::{HINT_LOG, LINE, READ_HINTS, WRITE_HINTS};
use super::publish_tests::{budget, by_first_byte, index_config, install_seam, storage as indexed};
use super::reserve::ReserveError;
use super::seeded::SplitMix64;
use super::test_platform::TestPlatform;
use crate::index::{Bucket, HASH_CHARGE, Key, KeyRoute, Prefetch, RouteError, ShardIndex};

/// Slots of the pool: four placement windows.
const SLOTS: usize = 16;
/// The one shard's key limit.
const LIMITS: [usize; 1] = [8];
/// The key limits of the routed storage's shards. The middle shard is disabled, so the last shard has
/// position 1 among the enabled shards and index 2.
const ROUTED_LIMITS: [usize; 3] = [8, 0, 8];
const KEY: Key = [0x5A; 32];
const METADATA: usize = 4;
const BODY: usize = 20;

/// `CLAIM_HINTS` counts the taken slot's record line, free-slot word, tail and policy link.
const CLAIM_HINTS: usize = 4;
/// Hints of the key's bucket: the chain summary line and the two bucket lines.
const BUCKET_HINTS: usize = 3;

/// Hint calls on this thread: stores, then loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hints {
    write: usize,
    read: usize,
}

impl Hints {
    fn now() -> Self {
        Self {
            write: WRITE_HINTS.with(Cell::get),
            read: READ_HINTS.with(Cell::get),
        }
    }

    /// The hint calls `run` makes.
    fn during<T>(run: impl FnOnce() -> T) -> (T, Self) {
        let before = Self::now();
        let out = run();
        let after = Self::now();
        (
            out,
            Self {
                write: after.write - before.write,
                read: after.read - before.read,
            },
        )
    }
}

/// One hint: its address and whether it asked for a store.
pub(super) type Hinted = (usize, bool);

/// The hints `run` issues on this thread, in call order.
pub(super) fn logged<T>(run: impl FnOnce() -> T) -> (T, Vec<Hinted>) {
    HINT_LOG.with(|log| log.replace(Some(Vec::new())));
    let out = run();
    (out, HINT_LOG.with(|log| log.take()).unwrap_or_default())
}

/// The addresses of `hints` that asked for a store, in ascending order.
fn stores(hints: &[Hinted]) -> Vec<usize> {
    let mut stores: Vec<_> = hints
        .iter()
        .filter_map(|&(address, for_store)| for_store.then_some(address))
        .collect();
    stores.sort_unstable();
    stores
}

/// What one claim on a fresh storage showed.
#[derive(Debug)]
struct Claimed {
    /// Whether the pool holds a placement window for the key.
    window: bool,
    /// The hints of `Pool::prefetch_slot_claim` alone and of `Storage::prefetch_bucket` alone.
    parts: (Hints, Hints),
    /// The hints across `reserve_layout`.
    claim: Hints,
    /// Each hint, in call order: of `Pool::prefetch_slot_claim` alone, of `Storage::prefetch_bucket` alone and
    /// across `reserve_layout`.
    logs: [Vec<Hinted>; 3],
    /// The chain summary and both lines of the key's bucket, from the key's route and the index's run
    /// table, in ascending order.
    bucket: Vec<usize>,
    reserved: bool,
    cancelled: bool,
}

/// The layout every claim here asks for and the route of [`KEY`] on `storage`.
fn layout_and_route(storage: &Storage<TestPlatform>) -> (AllocationLayout, KeyRoute) {
    let (_, root) = storage.live().expect("premise: the storage is live");
    let layout = AllocationLayout::new(
        Some(METADATA),
        Some(BODY),
        root.metadata_cap,
        root.body_cap,
        &storage.record,
    )
    .expect("premise: the layout fits the root caps");
    let route = storage
        .route(&KEY)
        .expect("premise: the index routes the key");
    (layout, route)
}

/// One `reserve_layout` on a fresh indexed storage, with the key's fingerprint when `keyed`.
fn claim(keyed: bool) -> Claimed {
    let storage = indexed(SLOTS, &index_config(&LIMITS, (1, 1), 1));
    let (live, _) = storage.live().expect("premise: the storage is live");
    let (layout, route) = layout_and_route(&storage);
    let fingerprint = route.fingerprint();
    let index = storage.index().expect("premise: the storage has an index");
    let mut bucket = bucket_lines(&route, &index.prefetch(true)).to_vec();
    bucket.sort_unstable();
    let window = window_of(fingerprint, live.descriptor().slot_count).is_some();
    let (((), of_bucket), bucket_log) =
        logged(|| Hints::during(|| storage.prefetch_bucket(fingerprint, true)));
    let mut funds = budget();
    let ((allocation, hinted), layout_log) = logged(|| {
        Hints::during(|| {
            storage.reserve_layout(live, layout, keyed.then_some(fingerprint), &mut funds)
        })
    });
    let taken = (allocation.as_ref()).map_or(0, |(allocation, _)| allocation.id().slot().0);
    let (((), of_claim), claim_log) = logged(|| Hints::during(|| live.prefetch_slot_claim(taken)));
    let reserved = allocation.is_ok();
    let cancelled = allocation.is_ok_and(|(allocation, _)| allocation.cancel() == Ok(()));
    Claimed {
        window,
        parts: (of_claim, of_bucket),
        claim: hinted,
        logs: [claim_log, bucket_log, layout_log],
        bucket,
        reserved,
        cancelled,
    }
}

fn premises(claimed: &Claimed) {
    assert!(
        claimed.window,
        "premise: a pool of {SLOTS} slots holds a placement window"
    );
    assert!(claimed.reserved, "premise: the reservation succeeds");
    assert!(claimed.cancelled, "premise: the reservation cancels");
    assert_eq!(
        claimed.parts.0,
        Hints {
            write: CLAIM_HINTS,
            read: 0
        },
        "premise: the taken slot's claim hints are four write hints"
    );
    assert_eq!(
        claimed.parts.1,
        Hints {
            write: BUCKET_HINTS,
            read: 0
        },
        "premise: the bucket's hints for a writer are three write hints"
    );
}

#[test]
fn a_keyed_claim_hints_four_lines_of_the_slot_it_takes_and_three_bucket_lines() {
    let claimed = claim(true);
    premises(&claimed);
    assert_eq!(
        claimed.claim.write,
        CLAIM_HINTS + BUCKET_HINTS,
        "a keyed claim issues four hints of the slot it takes and three bucket hints"
    );
    let [of_claim, of_bucket, of_layout] = &claimed.logs;
    let parts = stores(&[of_claim.as_slice(), of_bucket.as_slice()].concat());
    let mut distinct = parts.clone();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        CLAIM_HINTS + BUCKET_HINTS,
        "premise: the slot's four hints and the bucket's three name seven addresses: {parts:x?}"
    );
    assert_eq!(
        stores(of_bucket),
        claimed.bucket,
        "the bucket's three hints are the chain summary and both lines of the key's bucket"
    );
    assert_eq!(
        stores(of_layout),
        parts,
        "a keyed claim hints for a store exactly the taken slot's four lines and the bucket's three"
    );
}

#[test]
fn on_a_full_table_a_claim_hints_the_record_of_the_slot_it_takes() {
    const POOL: usize = 256;
    const FREE: usize = 8;
    let storage = indexed(POOL, &index_config(&[128], (1, 1), 1));
    let (live, _) = storage.live().expect("premise: the storage is live");
    let (layout, _) = layout_and_route(&storage);
    let mut held: Vec<_> = (0..POOL)
        .map(|_| storage.reserve_layout(live, layout, None, &mut budget()))
        .map(|taken| taken.expect("premise: the pool holds a slot for each").0)
        .collect();
    for at in (0..FREE).rev() {
        let returned = held.swap_remove(at * POOL / FREE + 5).cancel();
        assert_eq!(returned, Ok(()), "premise: the slot returns");
    }
    let mut draw = SplitMix64::new(695);
    let hinted = (0..100)
        .filter(|_| {
            let fingerprint = Some(draw.next_u64());
            let (taken, log) =
                logged(|| storage.reserve_layout(live, layout, fingerprint, &mut budget()));
            let (taken, _) = taken.expect("premise: a free slot is left");
            let record = logged(|| live.prefetch_record(taken.id().slot().0)).1;
            assert_eq!(taken.cancel(), Ok(()));
            (log.iter()).any(|hint| hint.0 / LINE == record[0].0 / LINE)
        })
        .count();
    assert_eq!(hinted, 100, "claims that hinted the record they then wrote");
}

/// The claim tries the pool gate before it hints: while another holder has the gate, the keyed claim
/// refuses `Gate(Contended)` and the hint log stays empty, so the gate try comes ahead of every hint, for
/// a store or for a load.
#[test]
fn a_keyed_claim_on_a_held_pool_gate_refuses_and_hints_nothing() {
    let (refusal, log) = {
        let storage = indexed(SLOTS, &index_config(&LIMITS, (1, 1), 1));
        let (live, _) = storage.live().expect("premise: the storage is live");
        let (layout, route) = layout_and_route(&storage);
        let held = live.lock().expect("premise: the pool gate is free");
        let mut funds = budget();
        let (refusal, log) = logged(|| {
            storage
                .reserve_layout(live, layout, Some(route.fingerprint()), &mut funds)
                .err()
        });
        drop(held);
        (refusal, log)
    };
    assert_eq!(
        refusal,
        Some(ReserveError::Gate(GateError::Contended)),
        "a keyed claim on a held pool gate refuses Contended"
    );
    assert_eq!(
        log,
        Vec::new(),
        "a claim the pool gate refuses issues no hint"
    );
}

#[test]
fn the_same_claim_without_a_key_hints_one_line() {
    let claimed = claim(false);
    premises(&claimed);
    // Write hints alone: the claim's own search asks for lines to load, which these tests do not count.
    assert_eq!(
        claimed.claim.write, 0,
        "a claim without a key hints no window line and no bucket line for a store"
    );
    // `Storage::reserve`, the public reservation, has no key; its one hint is the record line the
    // completion writes.
    let (reserved, cancelled, hinted, of_reserve, record_lines) = {
        let storage = indexed(SLOTS, &index_config(&LIMITS, (1, 1), 1));
        let (live, _) = storage.live().expect("premise: the storage is live");
        let mut funds = budget();
        let ((allocation, hinted), of_reserve) =
            logged(|| Hints::during(|| storage.reserve(Some(METADATA), Some(BODY), &mut funds)));
        // What `Pool::prefetch_record` hints for the slot the reservation took and for a slot whose
        // record lies on another line.
        let record_lines = allocation.as_ref().ok().map(|allocation| {
            let slot = allocation.id().slot().0;
            [slot, (slot + 2) % SLOTS].map(|slot| logged(|| live.prefetch_record(slot)).1)
        });
        let reserved = allocation.is_ok();
        let cancelled = allocation.is_ok_and(|allocation| allocation.cancel() == Ok(()));
        (reserved, cancelled, hinted, of_reserve, record_lines)
    };
    assert!(reserved, "premise: the unkeyed reservation succeeds");
    assert!(cancelled, "premise: the unkeyed reservation cancels");
    assert_eq!(hinted.write, 1, "an unkeyed reservation hints one line");
    let [own, other] = record_lines.expect("premise: the unkeyed reservation succeeds");
    assert!(
        stores(&own).len() == 1 && stores(&other).len() == 1 && stores(&own) != stores(&other),
        "premise: a slot's record line is one store hint, at another address for a slot of another \
         line: {own:x?}, {other:x?}"
    );
    assert_eq!(
        stores(&of_reserve),
        stores(&own),
        "the unkeyed reservation's one hint is the record line of the slot it took"
    );
}

/// The three addresses a search of `route`'s base bucket begins with: the bucket's chain summary and both
/// lines of the bucket, in the run `route`'s position selects among `prefetch`'s runs.
fn bucket_lines(route: &KeyRoute, prefetch: &Prefetch<'_>) -> [usize; 3] {
    let run = &prefetch.runs[route.position()];
    let base = prefetch.base.addr();
    let summary = base + run.summaries + route.bucket() * size_of::<AtomicU64>();
    let first = base + run.offset + route.bucket() * size_of::<Bucket>();
    [summary, first, first + size_of::<Bucket>() / 2]
}

/// What routing one key showed: the plain route with its budget and hints, the same for the
/// prefetching route of a writer and of a reader, and the storage's uncharged route.
#[derive(Debug)]
struct Routed {
    plain: (Result<KeyRoute, RouteError>, WorkBudget, Hints),
    writer: (Result<KeyRoute, RouteError>, WorkBudget, Hints),
    reader: (Result<KeyRoute, RouteError>, WorkBudget, Hints),
    unpaid: Option<KeyRoute>,
    /// For the writer, then the reader: the hints its prefetching route logged, in ascending order, beside
    /// the three lines of the bucket the returned route selects, each in the kind that caller asks for;
    /// `None` beside a refused route.
    lines: [(Vec<Hinted>, Option<Vec<Hinted>>); 2],
}

/// Routes `key` three ways on a fresh storage of [`ROUTED_LIMITS`] under the `by_first_byte` seam, each
/// from a budget of `steps`.
fn routed(key: &Key, steps: usize) -> Routed {
    let mut storage = indexed(8, &index_config(&ROUTED_LIMITS, (1, 1), 1));
    install_seam(&mut storage, by_first_byte);
    let index = storage.index().expect("premise: the storage has an index");
    let mut funds = WorkBudget::new(steps);
    let (route, hints) = Hints::during(|| index.hasher.route(key, &index.geometry, &mut funds));
    let plain = (route, funds, hints);
    let prefetching = |prefetch: Prefetch<'_>| {
        let mut funds = WorkBudget::new(steps);
        let ((route, hints), mut log) = logged(|| {
            Hints::during(|| {
                index
                    .hasher
                    .route_prefetching(key, &index.geometry, &mut funds, prefetch)
            })
        });
        log.sort_unstable();
        let wanted = route.as_ref().ok().map(|route| {
            let mut lines = bucket_lines(route, &prefetch).map(|line| (line, prefetch.for_write));
            lines.sort_unstable();
            lines.to_vec()
        });
        ((route, funds, hints), (log, wanted))
    };
    let (writer, of_writer) = prefetching(index.prefetch(true));
    let (reader, of_reader) = prefetching(index.prefetch(false));
    Routed {
        plain,
        writer,
        reader,
        unpaid: storage.route(key),
        lines: [of_writer, of_reader],
    }
}

#[test]
fn route_prefetching_returns_the_route_and_debits_the_charge_of_route() {
    const STEPS: usize = 8;
    let mut counting = [0; 32];
    for (at, byte) in counting.iter_mut().enumerate() {
        *byte = at as u8;
    }
    let none = Hints { write: 0, read: 0 };
    let charged = WorkCounters {
        hashes: HASH_CHARGE,
        ..WorkCounters::default()
    };
    // The seam sends a key whose first byte is below 128 to the first enabled shard's first bucket and
    // every other key to the last enabled shard with every bucket bit set.
    let low = (0, ShardIndex(0), 0);
    let high = (1, ShardIndex(2), 1);
    for (key, place) in [
        (KEY, low),
        ([0; 32], low),
        ([0xFF; 32], high),
        (counting, low),
    ] {
        let funded = routed(&key, STEPS);
        assert!(
            funded.plain.0.is_ok() && funded.plain.0.ok() == funded.unpaid,
            "premise: `route` returns the key's route: {funded:?}"
        );
        assert_eq!(
            funded
                .unpaid
                .map(|route| (route.position(), route.shard(), route.bucket())),
            Some(place),
            "premise: the seam routes the key to this position, shard and bucket: {funded:?}"
        );
        assert_eq!(
            (funded.plain.1.remaining(), funded.plain.1.counters()),
            (STEPS - HASH_CHARGE, charged),
            "premise: `route` debits one hash charge"
        );
        assert_eq!(funded.plain.2, none, "premise: `route` hints nothing");
        for (prefetching, hints) in [
            (
                &funded.writer,
                Hints {
                    write: BUCKET_HINTS,
                    read: 0,
                },
            ),
            (
                &funded.reader,
                Hints {
                    write: 0,
                    read: BUCKET_HINTS,
                },
            ),
        ] {
            assert_eq!(
                prefetching.0, funded.plain.0,
                "`route_prefetching` returns the route `route` returns"
            );
            assert_eq!(
                prefetching.1, funded.plain.1,
                "`route_prefetching` debits the charge `route` debits"
            );
            assert_eq!(
                (prefetching.1.remaining(), prefetching.1.counters()),
                (STEPS - HASH_CHARGE, charged),
                "`route_prefetching` debits one hash charge and nothing else"
            );
            assert_eq!(
                prefetching.2, hints,
                "`route_prefetching` hints the bucket's three lines, for a store or for a load"
            );
        }
        // By address: the three hints are the chain summary and both lines of the bucket the returned
        // route selects, in the kind asked for, so three hints aimed elsewhere fail here.
        for (hinted, wanted) in &funded.lines {
            let wanted = wanted
                .as_ref()
                .expect("premise: the funded route is derived");
            assert!(
                wanted[0].0 < wanted[1].0 && wanted[1].0 < wanted[2].0,
                "premise: the bucket's three lines are three addresses: {wanted:x?}"
            );
            assert_eq!(
                hinted, wanted,
                "`route_prefetching` hints the chain summary and both lines of its route's bucket"
            );
        }
        let broke = routed(&key, 0);
        for refused in [&broke.plain, &broke.writer, &broke.reader] {
            assert_eq!(
                (refused.0, refused.1, refused.2),
                (Err(RouteError::BudgetExhausted), WorkBudget::new(0), none),
                "without the charge neither form routes, debits or hints"
            );
        }
    }
}
