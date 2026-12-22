//! The unit clause of the eviction watermark: "in-flight evictions count as headroom, so while grace is blocked
//! eviction stops once `placeable_units.saturating_sub(escrow_units) + in_flight_units` reaches `low_units`",
//! and "at most one call's victim overshoots the watermark as the read that drove it counts it".
//!
//! The test fills a 16-unit volume with fifteen one-unit objects, so one unit, the clean reserve, is
//! placeable, the watermark `low_units = 5` reads four units short, and slots stay free above
//! `min_free_slots`. A registered reader enters its interval and stays inside it, so grace cannot move and no
//! evicted extent returns. Sixty funded `Storage::maintain` calls follow, then twenty more. The first run
//! must stop evicting once the units in flight cover the shortfall, less than one victim's units beyond it,
//! and the further run must evict nothing while members remain. The retired allowance is `u64::MAX`, so it
//! never stops an eviction.
//!
//! The control runs the same calls with the reader outside its interval: every victim returns within the
//! calls, so nothing stays in flight, the placeable units themselves reach the watermark and the further run
//! evicts nothing either.
//!
//! Each run decides its readings into values, lets the reader and the storage go, and asserts afterwards.

use super::budget::WorkBudget;
use super::lookup_tests::{key, publish};
use super::maintain::DomainReport;
use super::maintain_tests::ready;
use super::{IO_UNIT, MaintainTotals, Maintained};

/// The unit watermark `low_units` of the storage, `maintain_tests::ready(LOW)`: 16 units, which fifteen
/// one-unit objects fill beside the one-unit clean reserve, 40 slots, so slots stay free while the units run
/// short, and a slot watermark `min_free_slots` of one.
const LOW: u64 = 5;

/// Calls of the first run: more than the fifteen members, so a run that never stops evicts them all.
const FIRST_RUN: usize = 60;

/// Calls of the further run.
const FURTHER_RUN: usize = 20;

/// What one run read.
struct Run {
    /// The domain after the fill, before any maintenance call.
    filled: DomainReport,
    /// The domain and the totals after the first run of calls.
    stopped: (DomainReport, MaintainTotals),
    /// The domain and the totals after the further run of calls.
    further: (DomainReport, MaintainTotals),
    /// Calls that returned an open report.
    open: usize,
}

/// Fills the volume, runs the two runs of funded maintenance calls with the reader inside its interval
/// when `pinned`, and returns the readings after the reader and the storage are gone.
fn run(pinned: bool) -> Run {
    let storage = ready(LOW);
    let mut n = 0u8;
    while storage.pool_report().unwrap().ledger.unwrap().raw.free != IO_UNIT {
        n += 1;
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    let filled = storage.domain_report().unwrap();
    let mut reader = storage.register().unwrap();
    let protected = pinned.then(|| reader.enter().unwrap());
    let mut open = 0;
    let mut calls = |count: usize| {
        for _ in 0..count {
            let result = storage.maintain(&mut WorkBudget::new(1 << 16));
            open += usize::from(matches!(result, Ok(Maintained::Open(_))));
        }
        (storage.domain_report().unwrap(), storage.maintain_totals())
    };
    let stopped = calls(FIRST_RUN);
    let further = calls(FURTHER_RUN);
    drop(protected);
    drop(reader);
    drop(storage);
    Run {
        filled,
        stopped,
        further,
        open,
    }
}

#[unit_fixture]
/// The placeable units less the escrow: the headroom the volume has without its in-flight units.
fn settled(domain: &DomainReport) -> u64 {
    domain.placeable_units.saturating_sub(domain.escrow_units)
}

#[unit_fixture]
/// The premises of both runs, read from the filled volume and the calls: fifteen members, the volume four
/// units short with nothing in flight, slots above their watermark, and every call open.
fn premises(run: &Run) -> (usize, u64, u64, bool, usize) {
    (
        run.filled.members,
        LOW - settled(&run.filled),
        run.filled.in_flight_units,
        run.filled.free_slots > run.filled.min_free_slots && run.filled.low_units == LOW,
        run.open,
    )
}

/// With a reader inside its interval, eviction stops once the units in flight cover the shortfall, less
/// than one victim's units beyond it, and twenty further calls evict nothing while members remain.
#[test]
fn with_grace_blocked_eviction_stops_once_in_flight_units_cover_the_shortfall() {
    let run = run(true);
    assert_eq!(
        premises(&run),
        (15, 4, 0, true, FIRST_RUN + FURTHER_RUN),
        "premise: a full volume of fifteen members reads four units short with nothing in flight"
    );
    let (stopped, totals) = run.stopped;
    let (further, later) = run.further;
    assert!(
        totals.evicted > 0 && stopped.in_flight as u64 == totals.evicted,
        "premise: the first run evicts and the pinned reader keeps every victim in flight: {stopped:?} {totals:?}"
    );
    // One victim's units: every eviction of the run took an object of the same size.
    let victim = totals.evicted_units / totals.evicted;
    let shortfall = LOW - settled(&stopped);
    let mut faults = Vec::new();
    if stopped.in_flight_units < shortfall {
        faults.push(format!(
            "eviction stopped with {} units in flight, short of the {shortfall} the watermark lacks",
            stopped.in_flight_units
        ));
    }
    if stopped.in_flight_units >= shortfall + victim {
        faults.push(format!(
            "{} units are in flight, a whole victim ({victim}) or more past the shortfall {shortfall}",
            stopped.in_flight_units
        ));
    }
    if later.evicted != totals.evicted || further.in_flight_units != stopped.in_flight_units {
        faults.push(format!(
            "the further run evicted {} more victims",
            later.evicted - totals.evicted
        ));
    }
    if further.members == 0 {
        faults.push("no member was left for the further run to spare".to_string());
    }
    assert!(
        faults.is_empty(),
        "while grace is blocked eviction stops once the placeable units less the escrow, plus the in-flight units, reach low_units: {faults:?}; after the first run {stopped:?}, after the further run {further:?}"
    );
}

/// The control: with the reader outside its interval every victim returns, so the same calls leave nothing in
/// flight, bring the placeable units themselves to the watermark and then evict nothing.
#[test]
fn with_grace_free_the_same_calls_return_every_victim_and_stop_at_the_watermark() {
    let run = run(false);
    assert_eq!(
        premises(&run),
        (15, 4, 0, true, FIRST_RUN + FURTHER_RUN),
        "premise: a full volume of fifteen members reads four units short with nothing in flight"
    );
    let (stopped, totals) = run.stopped;
    let (further, later) = run.further;
    assert_eq!(
        (
            stopped.in_flight_units,
            settled(&stopped),
            totals.evicted,
            later.evicted,
            further.members
        ),
        (0, LOW, 4, 4, 11),
        "four victims return, the placeable units reach low_units and eviction stops: after the first run {stopped:?}, after the further run {further:?}"
    );
}
