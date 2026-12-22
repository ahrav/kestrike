//! A waiting builder's retry and the run bound after each return.
//!
//! "A waiting builder checks the pool's run bound before it tries the gate: a bound below the
//! units of its next extent proves no free run holds that extent, and the retry returns
//! `Reserve(PayloadFull)` once the budget's preflight passes. Any other retry places as `place` does."
//!
//! The storage holds 82 units and admits objects of two extents. Direct reservations of 40, 1 and 40 units
//! fill it in that order, and the two of 40 are cancelled, so the free runs hold 40 and 41 units with the
//! one-unit reservation, the pin, between them. A builder then promises a two-extent object, whose first
//! extent is longer than 41 units and at most 82, and its first placement refuses `PayloadFull`, so it
//! waits. The scenario then shows, in this order:
//!
//! 1. with the gate held by another, the retry refuses `PayloadFull` where a placement refuses `Gate`;
//! 2. a direct reservation of one unit is made and cancelled: the return leaves every run shorter than the
//!    extent, the run bound equals the longest free run, 41, and the retry still refuses under a held gate;
//! 3. the last return. In the judged run the pin is cancelled: the runs join into one of 82 units, the run
//!    bound equals 82, and the retry places the extent. In the counterpart another one-unit reservation is
//!    cancelled instead: the bound stays 41 and the retry refuses again, with nothing placed.
//!
//! A second test makes a short fixed series of direct claims and returns and reads the run bound against the
//! longest free run after each: equal after a return, at least it after a claim, and the whole pool after
//! the last return.
//!
//! Each run decides what it saw into plain values, returns what it holds, and the test asserts last.

use super::budget::WorkBudget;
use super::builder::{Builder, PromiseError};
use super::builder_tests::{budget, direct};
use super::config::StorageConfig;
use super::geometry::EXTENT_PAYLOAD;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;

/// The body of a two-extent object, the largest the storage admits.
const TWO: usize = EXTENT_PAYLOAD as usize + 1000;

/// A live storage of `units` units and six slots whose largest object has two extents.
fn storage(units: usize) -> Storage<TestPlatform> {
    let slots = 6;
    let mut volume = super::test_volume(units * IO_UNIT, slots);
    volume.alloc_search_words = super::work_bound(units as u64, slots, 64);
    volume.block_roots = 1;
    let config = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 26,
        body_cap: TWO,
        metadata_cap: Some(0),
        lease_limit: 16,
        object_rights: 8,
        reader_limit: 2,
        volume,
    };
    Storage::initialize(
        &config.validate().unwrap(),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(4096),
    )
    .unwrap()
}

/// The pool's run bound, its longest free run and its free units, the last two read under the gate.
fn runs(storage: &Storage<TestPlatform>) -> (u64, u64, u64) {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let longest = access.tables().longest_free_run();
    let free = access.tables().free_units();
    let bound = live.telemetry().run_bound();
    access.release();
    (bound, longest, free)
}

/// Runs service passes until one returns nothing.
fn serve_out(storage: &Storage<TestPlatform>) {
    for _ in 0..4 {
        let report = storage.service(&mut budget()).unwrap();
        if report.partial == 0 && report.serviced == 0 {
            return;
        }
    }
}

/// A placement's or a retry's answer.
type Answer = Result<bool, PromiseError>;

const NO_RUN: Answer = Err(PromiseError::Reserve(ReserveError::PayloadFull));

/// What the waiting builder's run showed.
#[derive(Debug)]
struct Waited {
    /// The longest free run and the free units once the two reservations of 40 units returned.
    apart: (u64, u64),
    /// The first placement's answer, whether the builder then waits, and the units of the extent it waits for.
    first: (Answer, bool, u64),
    /// Under a gate held by another: the retry's answer, and whether a placement refused `Gate`.
    held: (Answer, bool),
    /// After the return that leaves every run short: the run bound and the longest free run, then the
    /// retry's answer under a held gate.
    short: ((u64, u64), Answer),
    /// After the last return: the run bound and the longest free run.
    last: (u64, u64),
    /// The retry's answer after the last return, with the gate free, and the extents placed before and after
    /// it and whether the builder still waits.
    retried: (Answer, u32, u32, bool),
    /// The run bound, the longest free run and the free units once everything returned.
    end: (u64, u64, u64),
}

/// The waiting builder's steps. The last return is the pin's when `join` is set, which joins the two runs,
/// and another one-unit reservation's otherwise.
fn waited(join: bool) -> Waited {
    let storage = storage(82);
    let first = direct(&storage, 40);
    let pin = direct(&storage, 1);
    let second = direct(&storage, 40);
    first.cancel().unwrap();
    second.cancel().unwrap();
    let (_, longest, free) = runs(&storage);
    let apart = (longest, free);

    let mut builder: Builder<'_, TestPlatform> =
        storage.promise(Some(0), Some(TWO), &mut budget()).unwrap();
    let answer = builder.place(&mut budget());
    let first = (answer, builder.waiting(), builder.wait_units());

    let live = storage.live_pool().unwrap();
    let gate = live.lock().unwrap();
    let retry = builder.retry(&mut budget());
    let refused_gate = matches!(
        builder.place(&mut budget()),
        Err(PromiseError::Reserve(ReserveError::Gate(_)))
    );
    drop(gate);
    let held = (retry, refused_gate);

    direct(&storage, 1).cancel().unwrap();
    let (bound, longest, _) = runs(&storage);
    let gate = live.lock().unwrap();
    let retry = builder.retry(&mut budget());
    drop(gate);
    let short = ((bound, longest), retry);

    let mut pin = Some(pin);
    if join {
        pin.take().unwrap().cancel().unwrap();
    } else {
        direct(&storage, 1).cancel().unwrap();
    }
    let (bound, longest, _) = runs(&storage);
    let last = (bound, longest);
    let before = builder.placed();
    let retry = builder.retry(&mut WorkBudget::new(builder.place_steps()));
    let retried = (retry, before, builder.placed(), builder.waiting());

    drop(builder);
    serve_out(&storage);
    if let Some(pin) = pin {
        pin.cancel().unwrap();
    }
    let end = runs(&storage);
    Waited {
        apart,
        first,
        held,
        short,
        last,
        retried,
        end,
    }
}

#[unit_fixture]
/// The steps both runs share: the runs of 40 and 41 units, the builder that waits for an extent longer than
/// 41 units and at most 82, the retry that refuses without the gate where a placement refuses `Gate`, and the
/// return that leaves every run short, after which the bound is the longest free run and the retry still
/// refuses.
fn assert_waited(seen: &Waited) {
    assert_eq!(
        seen.apart,
        (41, 81),
        "the free runs hold 40 and 41 units: {seen:?}"
    );
    let (answer, waiting, extent) = &seen.first;
    assert_eq!(
        (answer, *waiting),
        (&NO_RUN, true),
        "no run holds the first extent, so the builder waits: {seen:?}"
    );
    assert!(
        41 < *extent && *extent <= 82,
        "the extent fits the joined run and neither run apart: {seen:?}"
    );
    assert_eq!(
        seen.held,
        (NO_RUN, true),
        "under a held gate the retry refuses PayloadFull where a placement refuses Gate: {seen:?}"
    );
    assert_eq!(
        seen.short,
        ((41, 41), NO_RUN),
        "a return that leaves every run short stores the longest run, and the retry still refuses: {seen:?}"
    );
}

/// Once the pin's return joins the two runs into one of 82 units, the run bound is 82, no longer
/// below the waited extent, so the retry "places as `place` does": it places the extent and the builder
/// stops waiting.
#[test]
fn a_return_that_joins_a_run_that_fits_ends_the_waiting_retry_s_refusal() {
    let seen = waited(true);
    assert_waited(&seen);
    assert_eq!(
        seen.last,
        (82, 82),
        "the return stored the joined run as the run bound: {seen:?}"
    );
    assert_eq!(
        seen.retried,
        (Ok(false), 0, 1, false),
        "the retry placed the first extent of two: {seen:?}"
    );
    assert_eq!(
        seen.end,
        (82, 82, 82),
        "everything returned and the bound is the whole pool: {seen:?}"
    );
}

/// The same steps with a last return that joins nothing: the bound stays at 41, below the waited extent, and
/// the retry refuses `PayloadFull` with nothing placed and the builder still waiting.
#[test]
fn a_return_that_leaves_every_run_short_keeps_the_waiting_retry_s_refusal() {
    let seen = waited(false);
    assert_waited(&seen);
    assert_eq!(
        seen.last,
        (41, 41),
        "the run bound is the longest run: {seen:?}"
    );
    assert_eq!(
        seen.retried,
        (NO_RUN, 0, 0, true),
        "the retry refused and placed nothing: {seen:?}"
    );
    assert_eq!(
        seen.end,
        (82, 82, 82),
        "everything returned and the bound is the whole pool: {seen:?}"
    );
}

/// One step of the series: a claim of this many units, or the return of the claim made at this position.
#[derive(Debug, Clone, Copy)]
enum Step {
    Claim(usize),
    Return(usize),
}

/// Claims and returns over a pool of 128 units; every claim is returned by the end.
const SERIES: [Step; 12] = [
    Step::Claim(10),
    Step::Claim(5),
    Step::Claim(20),
    Step::Return(1),
    Step::Claim(3),
    Step::Return(0),
    Step::Claim(30),
    Step::Return(2),
    Step::Claim(7),
    Step::Return(4),
    Step::Return(3),
    Step::Return(5),
];

/// The run bound "equals the longest free run after each return and is at least it after each claim": a
/// return stores the longest free run, and a claim only shortens runs. After the last return the bound is
/// the whole pool.
#[test]
fn the_run_bound_is_the_longest_free_run_after_each_return() {
    let units = 128;
    let storage = storage(units);
    let mut claims: Vec<Option<super::ExtentReservation<'_, TestPlatform>>> = Vec::new();
    // The step, the run bound and the longest free run of every step the rule refuses.
    let mut broken = Vec::new();
    let mut returns = 0;
    for step in SERIES {
        match step {
            Step::Claim(units) => claims.push(Some(direct(&storage, units))),
            Step::Return(at) => {
                claims[at].take().unwrap().cancel().unwrap();
                returns += 1;
            }
        }
        let (bound, longest, _) = runs(&storage);
        let kept = match step {
            Step::Claim(_) => bound >= longest,
            Step::Return(_) => bound == longest,
        };
        if !kept {
            broken.push((step, bound, longest));
        }
    }
    let left = claims.iter().flatten().count();
    let end = runs(&storage);
    drop(claims);
    assert_eq!((returns, left), (6, 0), "the series returned every claim");
    assert!(
        broken.is_empty(),
        "the run bound left the longest free run at (step, bound, longest): {broken:?}"
    );
    assert_eq!(
        end,
        (units as u64, units as u64, units as u64),
        "after the last return the bound is the whole pool"
    );
}
