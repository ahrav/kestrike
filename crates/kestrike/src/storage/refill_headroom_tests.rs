//! The refill clause of the headroom stage: "a headroom stage whose read is short of free units while no
//! refill is owed starts one of `Q` units, and each committed eviction pays its victim's units toward it",
//! "while units are owed and the domain has a member, a later headroom stage selects a victim whether or
//! not its read is short", and "with `Q` zero no refill starts and every stage decides from its own read
//! alone".
//!
//! The test fills a 16-unit volume with fifteen one-unit objects, so one unit, the clean reserve, is
//! free and the watermark `low_units = 2` reads one unit short of free units. No reader stays inside an
//! interval, so every victim returns within the calls. Sixty funded `Storage::maintain` calls follow,
//! then twenty more. With a quantum of six units the first run must evict six one-unit victims, five of
//! them after the first covered the shortfall, ask for more work in every call that leaves units owed,
//! owe nothing at its end and leave seven units free; the further run must evict nothing while members
//! remain.
//!
//! The control runs the same calls with the quantum zero: its one victim covers the shortfall, nothing
//! is ever owed and no later call evicts another.
//!
//! The second test holds a lease on twelve of the fifteen objects, for "a domain without a member drops
//! the debt, and so does a funded selection that chose no victim while the read was not short": the
//! refill takes the three unleased objects, then owes nothing, and the calls after the leases end evict
//! nothing.

use super::budget::WorkBudget;
use super::lookup_tests::{key, lookup};
use super::maintain::DomainReport;
use super::maintain_tests::{fill_big, ready};
use super::publish_tests::RETRIES;
use super::{MaintainTotals, Maintained};

/// The unit watermark `low_units` of the storage, `maintain_tests::ready(LOW)`: 16 units, which fifteen
/// one-unit objects fill beside the one-unit clean reserve, so the filled volume reads one unit short.
const LOW: u64 = 2;

/// The refill quantum of the run under test, in units: six one-unit victims.
const QUANTUM: u64 = 6;

/// Calls of the first run: more than the fifteen members, so a run that never stops evicts them all.
const FIRST_RUN: usize = 60;

/// Calls of the further run.
const FURTHER_RUN: usize = 20;

/// What one run read.
struct Run {
    /// Members of the filled volume, before any maintenance call.
    filled: usize,
    /// The domain and the totals after the first run of calls.
    stopped: (DomainReport, MaintainTotals),
    /// The domain and the totals after the further run of calls.
    further: (DomainReport, MaintainTotals),
    /// The most units any call left owed, and the units owed after each run.
    owed: (u64, u64, u64),
    /// Whether every call that left units owed reported more work.
    asked: bool,
}

/// Fills the volume and runs the two runs of funded maintenance calls under the refill quantum
/// `quantum`.
fn run(quantum: u64) -> Run {
    let storage = ready(LOW);
    storage.set_refill_units(quantum);
    fill_big(&storage);
    let filled = storage.domain_report().unwrap().members;
    let (mut most, mut asked) = (0, true);
    let mut calls = |count: usize| {
        for _ in 0..count {
            let report = match storage.maintain(&mut WorkBudget::new(1 << 16)) {
                Ok(Maintained::Open(report)) => report,
                other => panic!("expected an open report, got {other:?}"),
            };
            let owed = storage.refill_owed();
            most = most.max(owed);
            asked &= owed == 0 || report.more_work;
        }
        (
            storage.domain_report().unwrap(),
            storage.maintain_totals(),
            storage.refill_owed(),
        )
    };
    let (stopped, totals, after_first) = calls(FIRST_RUN);
    let (further, later, after_further) = calls(FURTHER_RUN);
    Run {
        filled,
        stopped: (stopped, totals),
        further: (further, later),
        owed: (most, after_first, after_further),
        asked,
    }
}

/// A refill of six units evicts six one-unit victims, five of them after the first covered the
/// shortfall, then owes nothing, and twenty further calls evict nothing while members remain. The
/// control, the same calls with the quantum zero, stops at the one victim the watermark needs.
#[test]
fn a_refill_evicts_its_quantum_past_the_watermark_and_then_rests() {
    let control = run(0);
    let (stopped, totals) = control.stopped;
    let (further, later) = control.further;
    assert_eq!(
        (control.filled, totals.evicted, totals.evicted_units),
        (15, 1, 1),
        "control: one one-unit victim covers the shortfall of fifteen members: {stopped:?}"
    );
    assert_eq!(
        (later.evicted, stopped.free_units, further.free_units),
        (1, LOW, LOW),
        "control: the further run evicts nothing and the victim's unit returned"
    );
    assert_eq!(control.owed, (0, 0, 0), "control: nothing is ever owed");

    let refill = run(QUANTUM);
    let (stopped, totals) = refill.stopped;
    let (further, later) = refill.further;
    assert_eq!(
        refill.filled, 15,
        "premise: fifteen members fill the volume"
    );
    assert_eq!(
        (totals.evicted, totals.evicted_units),
        (QUANTUM, QUANTUM),
        "the refill's victims hold its quantum: {stopped:?}"
    );
    assert_eq!(
        refill.owed,
        (QUANTUM - 1, 0, 0),
        "the first victim leaves the rest of the quantum owed and the last one pays it"
    );
    assert!(
        refill.asked,
        "a call that leaves units owed reports more work"
    );
    assert_eq!(
        (stopped.free_units, stopped.members, stopped.in_flight_units),
        (1 + QUANTUM, 15 - QUANTUM as usize, 0),
        "every victim's unit returned beside the reserve: {stopped:?}"
    );
    assert_eq!(
        (later.evicted, further.free_units, further.members),
        (QUANTUM, 1 + QUANTUM, 15 - QUANTUM as usize),
        "the further run evicts nothing while members remain: {further:?}"
    );
}

/// A refill whose remaining members are all leased drops its debt: with twelve of the fifteen objects
/// leased, a refill of six units evicts the three unleased ones, the first for the shortfall, then
/// finds no victim while its read is not short, owes nothing and asks for no more work on its
/// account. Once the leases end, twenty further calls evict nothing, since no refill is owed and the
/// units rule is not short.
#[test]
fn a_refill_that_finds_only_leased_members_drops_its_debt() {
    let storage = ready(LOW);
    storage.set_refill_units(QUANTUM);
    let keys = fill_big(&storage);
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = keys[3..]
        .iter()
        .map(|&n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    let mut most = 0;
    let mut calls = |count: usize| {
        for _ in 0..count {
            let result = storage.maintain(&mut WorkBudget::new(1 << 16));
            assert!(
                matches!(result, Ok(Maintained::Open(_))),
                "expected an open report, got {result:?}"
            );
            most = most.max(storage.refill_owed());
        }
        (storage.maintain_totals(), storage.refill_owed())
    };
    let (totals, owed) = calls(FIRST_RUN);
    drop(leases);
    let (later, after) = calls(FURTHER_RUN);
    assert_eq!(
        (keys.len(), totals.evicted, totals.evicted_units),
        (15, 3, 3),
        "the refill takes the three unleased members and no leased one"
    );
    assert_eq!(
        (most, owed, after),
        (QUANTUM - 1, 0, 0),
        "the refill owed units after its first victim and dropped them once only leased members were left"
    );
    assert_eq!(
        later.evicted, 3,
        "with the leases ended, no refill is owed and the units rule is not short"
    );
}
