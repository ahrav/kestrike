//! The oracle's rule "writable extents overlapped": the extents storage holds at one time
//! never share a device unit.
//!
//! Every run uses one storage fixture with its simulated device (`storage::owner_fixture`) and reads each
//! publication's span from the live pool's locator.
//!
//! The oracle run records production's steps through `storage::oracle_custody_tests::Watch` and judges the rows
//! with `oracle::check`. The oracle admits at most two keys and two labels a key in one history
//! (`oracle::bounds::MAX_KEYS`, `MAX_LABELS_PER_KEY`), so its four publications are two keys published twice:
//! key 1 and key 2 publish, key 1 is invalidated and publishes again while its retired extent is still held,
//! the journal persists and service reclaims the retired extent, then key 2 is invalidated and publishes
//! again while its retired extent is still held. That is four publications of four lengths, two
//! invalidations and one reclaim, with three extents held at one time. `Watch` takes each extent with its
//! span and returns the reclaimed one, so a verdict of 'writable extents overlapped' fails the test, and the
//! oracle must pass with Custody activated. Beside the oracle the scenario keeps its own list of the spans
//! held at each publication, and no publication's span may share a device unit with a span still held.
//!
//! The sibling runs the same steps without the reclaim: the journal is not persisted and no certification or
//! service call runs, so both retired extents stay held and four extents are held at one time.
//!
//! The wide run covers what the oracle's key bound leaves out: five objects of four lengths under five keys,
//! the second invalidated and reclaimed before the last two publish, judged by the scenario's own list of
//! held spans alone.
//!
//! The last test shows the oracle's check can fail: the oracle run's rows with the last extent recorded over
//! a held one are rejected under the same rule.

use super::Storage;
use super::attempt_tests::service;
use super::evict_tests::drain;
use super::layout::IO_UNIT;
use super::oracle_custody_tests::{META, Watch, generated, held, identity};
use super::owner_fixture::{Device, arena, invalidate, publish, storage};
use super::publish_tests::{TRIES, budget, key};
use super::test_platform::TestPlatform;
use crate::oracle::{
    ActionKind, KeyId, Label, Obligation, Outcome, Recorder, ResourceKind, Row, Verdict, check,
};

/// The oracle's rule over the extents storage holds at one time.
const RULE: &str = "writable extents overlapped";
/// Payload lengths in bytes: one, five, three and one device units of payload.
const LENS: [usize; 4] = [3000, 20000, 9000, 1500];

/// A span of device units: its first unit and its length in units.
type Span = (u64, u64);
/// A slot's index and incarnation.
type At = (u32, u64);

/// Two spans held at one time that share a device unit, with the publications that hold them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shared {
    taken: (u8, Span),
    held: (u8, Span),
}

/// The scenario's own record of the spans held: each held publication's slot, number and span, every
/// publication's span in order, the most extents held at one time, and every pair found sharing a unit.
#[derive(Debug, Default)]
struct Log {
    held: Vec<(At, u8, Span)>,
    spans: Vec<(u8, Span)>,
    most_held: usize,
    shared: Vec<Shared>,
}

impl Log {
    /// Publication `n` took `span` at `at`: compares it with every span still held.
    fn took(&mut self, at: At, n: u8, span: Span) {
        self.shared.extend(
            self.held
                .iter()
                .filter(|(_, _, other)| intersects(span, *other))
                .map(|&(_, m, other)| Shared {
                    taken: (n, span),
                    held: (m, other),
                }),
        );
        self.held.push((at, n, span));
        self.spans.push((n, span));
        self.most_held = self.most_held.max(self.held.len());
    }

    fn returned(&mut self, at: At) {
        self.held.retain(|&(other, _, _)| other != at);
    }
}

#[derive(Debug)]
struct Run {
    /// The oracle's verdict over the recorded rows; `None` for the wide run, which records none.
    verdict: Option<Verdict>,
    rows: Vec<Row>,
    log: Log,
    /// The ledger's retired slots after each invalidation.
    retired_after: Vec<usize>,
    /// The ledger's retired slots after the reclaim step, run or skipped.
    retired_at_reclaim: usize,
    /// The device units by which the ledger's free bytes rose across the reclaim step.
    freed_units: usize,
    /// Whether the scenario found the retired extent returned and recorded it.
    reclaimed: bool,
}

fn intersects((a, a_len): Span, (b, b_len): Span) -> bool {
    a < b + b_len && b < a + a_len
}

fn ledger(storage: &Storage<TestPlatform>) -> super::PoolLedger {
    storage
        .pool_report()
        .and_then(|report| report.ledger)
        .expect("an unpoisoned ledger")
}

fn retired_slots(storage: &Storage<TestPlatform>) -> usize {
    ledger(storage).slots.retired
}

/// The span the live pool's locator names for the slot of `at`.
fn span_of(storage: &Storage<TestPlatform>, at: At) -> Span {
    let locator = storage.live_pool().expect("a live pool").records()[at.0 as usize].locator();
    (locator.start_unit(), u64::from(locator.len_units()))
}

/// Publishes a `len`-byte object under key `object` as the oracle's `owner`, records it through the watch
/// when there is one and logs its span. The fill service then frees the departed publisher's fill record
/// for the next publication; it returns no slot and no extent.
fn published<'s>(
    (storage, device): (&'s Storage<TestPlatform>, &mut Device<'s, '_>),
    (w, log): (Option<&mut Watch>, &mut Log),
    (n, object, owner): (u8, u8, (KeyId, Label)),
    len: usize,
) -> At {
    let payload = generated(owner.0, owner.1, len);
    publish(storage, device, &key(object), META, &payload);
    let at = match w {
        Some(w) => w.published((storage, device), &key(object), owner, &payload),
        None => {
            let mut reader = storage.register().expect("a registration");
            held(
                &reader
                    .lookup(&key(object), TRIES, &mut budget())
                    .expect("the object"),
            )
        }
    };
    log.took(at, n, span_of(storage, at));
    service(storage);
    at
}

/// Invalidates key `object`, whose resident publication is `at`, and records the retirement.
fn retired(
    storage: &Storage<TestPlatform>,
    w: Option<&mut Watch>,
    (object, k, at): (u8, KeyId, At),
) -> usize {
    let invalidation = invalidate(storage, &key(object)).expect("invalidated");
    let (removed, _) = invalidation.removed.expect("the removed publication");
    assert_eq!(
        identity(removed),
        at,
        "the invalidation removed the key's resident publication"
    );
    if let Some(w) = w {
        w.rec.invalidate(k, Outcome::Acknowledged);
        w.retired(at);
    }
    retired_slots(storage)
}

#[unit_fixture]
/// Persists the journal and lets certification and service run when `reclaim`; returns the ledger's
/// retired slots afterwards and the device units by which its free bytes rose.
fn reclaim_step(
    storage: &Storage<TestPlatform>,
    device: &mut Device<'_, '_>,
    reclaim: bool,
) -> (usize, usize) {
    let free = ledger(storage).raw.free;
    if reclaim {
        device.persist_journal();
        drain(storage);
    }
    let after = ledger(storage);
    (after.slots.retired, (after.raw.free - free) / IO_UNIT)
}

#[unit_fixture]
/// The oracle run: two keys published twice each, with the first retired extent reclaimed when `reclaim`.
fn oracle_run(reclaim: bool) -> Run {
    let (storage, arena) = (storage(8), arena(4));
    let mut device = Device::new(&storage, &arena);
    let mut w = Watch::in_episode(&storage, 1);
    let mut log = Log::default();
    let owners = [
        (KeyId(0), Label(1)),
        (KeyId(1), Label(2)),
        (KeyId(0), Label(3)),
        (KeyId(1), Label(4)),
    ];
    let first = published(
        (&storage, &mut device),
        (Some(&mut w), &mut log),
        (1, 1, owners[0]),
        LENS[0],
    );
    let second = published(
        (&storage, &mut device),
        (Some(&mut w), &mut log),
        (2, 2, owners[1]),
        LENS[1],
    );
    let mut retired_after = vec![retired(&storage, Some(&mut w), (1, KeyId(0), first))];
    published(
        (&storage, &mut device),
        (Some(&mut w), &mut log),
        (3, 1, owners[2]),
        LENS[2],
    );
    let (retired_at_reclaim, freed_units) = reclaim_step(&storage, &mut device, reclaim);
    let reclaimed = reclaim && retired_at_reclaim == 0;
    if reclaimed {
        w.reclaimed(first, owners[0]);
        log.returned(first);
    }
    retired_after.push(retired(&storage, Some(&mut w), (2, KeyId(1), second)));
    published(
        (&storage, &mut device),
        (Some(&mut w), &mut log),
        (4, 2, owners[3]),
        LENS[3],
    );
    let rows = w.rec.rows().to_vec();
    Run {
        verdict: Some(check(&Recorder::rebuilt(rows.iter().cloned()))),
        rows,
        log,
        retired_after,
        retired_at_reclaim,
        freed_units,
        reclaimed,
    }
}

#[unit_fixture]
/// The wide run: five objects under five keys, the second invalidated and reclaimed before the last two.
fn wide_run() -> Run {
    let (storage, arena) = (storage(8), arena(4));
    let mut device = Device::new(&storage, &arena);
    let mut log = Log::default();
    let owner = |n: u8| (KeyId(0), Label(u64::from(n)));
    let mut at = [(0, 0); 3];
    for n in 1..=3u8 {
        at[usize::from(n) - 1] = published(
            (&storage, &mut device),
            (None, &mut log),
            (n, n, owner(n)),
            LENS[usize::from(n) - 1],
        );
    }
    let retired_after = vec![retired(&storage, None, (2, KeyId(0), at[1]))];
    let (retired_at_reclaim, freed_units) = reclaim_step(&storage, &mut device, true);
    let reclaimed = retired_at_reclaim == 0;
    if reclaimed {
        log.returned(at[1]);
    }
    published(
        (&storage, &mut device),
        (None, &mut log),
        (4, 4, owner(4)),
        LENS[1],
    );
    published(
        (&storage, &mut device),
        (None, &mut log),
        (5, 5, owner(5)),
        LENS[3],
    );
    Run {
        verdict: None,
        rows: Vec::new(),
        log,
        retired_after,
        retired_at_reclaim,
        freed_units,
        reclaimed,
    }
}

#[unit_fixture]
/// The lengths in units of `run`'s publications, in publication order.
fn lens(run: &Run) -> Vec<u64> {
    run.log.spans.iter().map(|&(_, (_, len))| len).collect()
}

#[unit_fixture]
/// Judges an oracle run: the oracle's verdict first, then the scenario's own list of held spans.
fn judge(run: &Run) {
    let verdict = run.verdict.expect("an oracle run");
    assert_ne!(
        verdict.violated(),
        Some((Obligation::Custody, RULE)),
        "the oracle judged the recorded rows '{RULE}' (spans {:?})",
        run.log.spans
    );
    assert_eq!(
        run.log.shared,
        [],
        "two extents storage held at one time share a device unit (spans {:?})",
        run.log.spans
    );
    assert!(
        matches!(verdict, Verdict::Pass(activations) if activations.count(Obligation::Custody) > 0),
        "the oracle did not pass the rows with Custody activated: {verdict:?}"
    );
}

#[test]
fn extents_held_across_four_publications_two_invalidations_and_a_reclaim_share_no_device_unit() {
    let run = oracle_run(true);
    assert_eq!(
        lens(&run),
        [1, 5, 3, 1],
        "premise: four publications of one, five, three and one units"
    );
    assert_eq!(
        run.retired_after,
        [1, 1],
        "premise: each invalidation left one retired slot, the first reclaimed before the second"
    );
    assert_eq!(
        (run.retired_at_reclaim, run.freed_units),
        (0, 1),
        "premise: service reclaimed the retired slot after the journal persisted and freed its one unit"
    );
    assert!(run.reclaimed, "premise: the reclaim was recorded");
    assert_eq!(
        run.log.most_held, 3,
        "premise: three extents were held at one time"
    );
    judge(&run);
}

#[test]
fn without_the_reclaim_both_retired_extents_stay_held_and_no_device_unit_is_shared() {
    let run = oracle_run(false);
    assert_eq!(
        lens(&run),
        [1, 5, 3, 1],
        "premise: four publications of one, five, three and one units"
    );
    assert_eq!(
        (
            run.retired_after.as_slice(),
            run.retired_at_reclaim,
            run.freed_units
        ),
        ([1, 2].as_slice(), 1, 0),
        "premise: both retired slots stay in grace and no unit was freed"
    );
    assert!(!run.reclaimed, "premise: no reclaim was recorded");
    assert_eq!(
        run.log.most_held, 4,
        "premise: four extents were held at one time"
    );
    judge(&run);
}

#[test]
fn five_objects_under_five_keys_with_one_reclaimed_share_no_device_unit() {
    let run = wide_run();
    assert_eq!(
        lens(&run),
        [1, 5, 3, 5, 1],
        "premise: five publications of one, five, three, five and one units"
    );
    assert_eq!(
        (
            run.retired_after.as_slice(),
            run.retired_at_reclaim,
            run.freed_units
        ),
        ([1].as_slice(), 0, 5),
        "premise: the invalidation retired one slot and service reclaimed it and freed its five units"
    );
    assert!(run.reclaimed, "premise: the reclaim was logged");
    assert_eq!(
        run.log.most_held, 4,
        "premise: four extents were held at one time"
    );
    assert_eq!(
        run.log.shared,
        [],
        "two extents storage held at one time share a device unit (spans {:?})",
        run.log.spans
    );
}

#[test]
fn the_oracle_runs_rows_with_the_last_extent_recorded_over_a_held_one_are_rejected() {
    let mut rows = oracle_run(true).rows;
    let takes: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            row.kind == ActionKind::Take
                && row.span.is_some()
                && row
                    .resource()
                    .is_some_and(|r| r.kind == ResourceKind::Extent)
        })
        .map(|(at, _)| at)
        .collect();
    assert_eq!(takes.len(), 4, "one extent row with a span per publication");
    // The third publication's extent is still held when the fourth is taken.
    rows[takes[3]].span = rows[takes[2]].span;
    assert_eq!(
        check(&Recorder::rebuilt(rows)).violated(),
        Some((Obligation::Custody, RULE)),
        "the oracle's rule rejects an extent recorded over the third publication's"
    );
}
