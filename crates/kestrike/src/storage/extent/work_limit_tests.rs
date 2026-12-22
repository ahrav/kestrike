//! A reservation whose
//! search counts more visits than the work limit its caller passes refuses `NoFit`, leaves the bitmap, the
//! summaries, the index, the placeable count and the ledger unchanged, and debits exactly the limit.
//!
//! Two allocator states cover the two searches. In the first the index holds every free run, so the search ends
//! at an indexed fit. In the second a one-entry index dropped the only run still free, so the search misses the
//! index and ends at the first fit through the summaries. In each state the scenario calls `reserve` and
//! `reserve_run` twice: with a limit of one visit, which funds the root read alone, and with a limit one below
//! the visits the first refusal counted, the highest limit the search still passes. Every budget holds `SPARE`
//! steps more than the limit.
//!
//! The siblings make the same four requests on the same states with `work_bound`'s limit. Each is placed where
//! the fit rule puts it and changes the free set by exactly the units it took.
//!
//! Premises are asserted apart from the judgment, each under the word "premise": a state whose free runs or
//! index differ from the ones named here, or a refused search that counted no more than its limit, is a scenario
//! that did not form.

use super::super::budget::{WorkBudget, WorkKind};
use super::super::device::IO_UNIT;
use super::allocator::Run;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, RunNode, index_capacity,
    index_table_nodes, space_words, work_bound,
};

/// Payload units of both volumes.
const UNITS: u64 = 4096;
const METADATA_UNITS: u64 = 3;
/// A one-unit full-extent charge: every placement changes the placeable count.
const CHARGE: u64 = 1;
/// Slots of the volume whose index holds every free run: eight entries.
const WIDE_SLOTS: usize = 64;
/// Slots of the volume whose index holds one entry.
const NARROW_SLOTS: usize = 8;
/// Steps each budget holds beyond the limit of its call.
const SPARE: usize = 1000;

/// The first clause of a refused reservation breaks, in the order the property states them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// The call did not return `NoFit` for its units.
    Answer,
    /// A bitmap word or a summary word changed.
    Space,
    /// An index node, an index head or the drop count changed.
    Index,
    /// The placeable count changed.
    Placeable,
    /// A ledger term changed.
    Ledger,
    /// The budget fell by an amount other than the limit, or under a counter other than visits.
    Debit,
}

/// The tables one allocator borrows.
struct Tables {
    slots: usize,
    root: ExtentRoot,
    space: Vec<u64>,
    nodes: Vec<RunNode>,
}

impl Tables {
    fn new(slots: usize) -> Self {
        Self {
            slots,
            root: ExtentRoot::default(),
            space: vec![u64::MAX; space_words(UNITS)],
            nodes: vec![RunNode::default(); index_table_nodes(slots)],
        }
    }

    fn init(&mut self) -> ExtentAllocator<'_> {
        ExtentAllocator::init(
            UNITS,
            METADATA_UNITS,
            index_capacity(self.slots),
            CHARGE,
            &mut self.root,
            &mut self.space,
            &mut self.nodes,
        )
        .expect("premise: the tables fit the volume")
    }
}

/// One request, made through `reserve` or through `reserve_run`.
#[derive(Clone, Copy, Debug)]
enum Request {
    One {
        units: u32,
        payload: usize,
    },
    Run {
        units: u32,
        count: u32,
        payload: usize,
        tail: Option<(u32, usize)>,
    },
}

impl Request {
    /// The units of one extent, which a `NoFit` names.
    fn units(self) -> u32 {
        match self {
            Self::One { units, .. } | Self::Run { units, .. } => units,
        }
    }

    /// The units of the whole span requested, the tail included.
    fn span(self) -> u64 {
        match self {
            Self::One { units, .. } => u64::from(units),
            Self::Run {
                units, count, tail, ..
            } => u64::from(units) * u64::from(count) + tail.map_or(0, |(m, _)| u64::from(m)),
        }
    }

    fn ask(
        self,
        allocator: &mut ExtentAllocator<'_>,
        limit: usize,
        budget: &mut WorkBudget,
    ) -> Result<Run, ExtentRefusal> {
        match self {
            Self::One { units, payload } => {
                allocator
                    .reserve(units, payload, limit, budget)
                    .map(|first| Run {
                        first,
                        taken: 1,
                        tail: None,
                    })
            }
            Self::Run {
                units,
                count,
                payload,
                tail,
            } => allocator.reserve_run(units, count, payload, tail, limit, budget),
        }
    }
}

/// The limit the storage passes for an extent of `units` units on a volume with `slots` slots.
fn bound(slots: usize, units: u64) -> usize {
    work_bound(UNITS, slots, units)
}

#[unit_fixture]
/// Holds `units` units with the storage's limit, as a setup step.
fn hold(allocator: &mut ExtentAllocator<'_>, slots: usize, units: u32) -> ExtentLocator {
    let limit = bound(slots, u64::from(units));
    allocator
        .reserve(units, 0, limit, &mut WorkBudget::new(limit))
        .expect("premise: the setup extent fits")
}

#[unit_fixture]
/// Returns a setup extent.
fn give(allocator: &mut ExtentAllocator<'_>, locator: ExtentLocator) {
    allocator
        .release(locator, HeldPhase::Reserved, 0)
        .expect("premise: the setup extent is held");
}

#[unit_fixture]
/// Eight three-unit extents held from unit zero and every other one returned: five free runs, all indexed.
fn indexed(tables: &mut Tables) -> ExtentAllocator<'_> {
    let slots = tables.slots;
    let mut allocator = tables.init();
    let held: Vec<ExtentLocator> = (0..8).map(|_| hold(&mut allocator, slots, 3)).collect();
    for &locator in held.iter().step_by(2) {
        give(&mut allocator, locator);
    }
    let runs = vec![(0, 3), (6, 3), (12, 3), (18, 3), (24, UNITS - 24)];
    assert_eq!(allocator.free_set(), runs, "premise: five free runs");
    assert_eq!(
        allocator.indexed_runs(),
        runs,
        "premise: the index holds every free run"
    );
    assert_eq!(allocator.drops(), 0, "premise: the index dropped nothing");
    allocator.check(METADATA_UNITS);
    allocator
}

#[unit_fixture]
/// A one-entry index that dropped the only run still free.
///
/// Four three-unit extents and the rest of the volume are held, which empties the index. The return of the first
/// extent indexes `0..3`; the return of the third offers `6..9` to the full index, which keeps it and drops
/// `0..3`; a three-unit reservation then takes `6..9` whole. The run `0..3` is free and the index is empty.
fn dropped(tables: &mut Tables) -> ExtentAllocator<'_> {
    let slots = tables.slots;
    let mut allocator = tables.init();
    let held: Vec<ExtentLocator> = (0..4).map(|_| hold(&mut allocator, slots, 3)).collect();
    hold(&mut allocator, slots, (UNITS - 12) as u32);
    assert_eq!(allocator.free_set(), vec![], "premise: every unit is held");
    give(&mut allocator, held[0]);
    give(&mut allocator, held[2]);
    assert_eq!(
        allocator.drops(),
        1,
        "premise: the full index dropped a run"
    );
    assert_eq!(
        allocator.indexed_runs(),
        vec![(6, 3)],
        "premise: the index kept the later run"
    );
    let again = hold(&mut allocator, slots, 3);
    assert_eq!(
        again.start_unit(),
        6,
        "premise: the indexed run is taken whole"
    );
    assert_eq!(
        allocator.free_set(),
        vec![(0, 3)],
        "premise: the dropped run is the only free run"
    );
    assert_eq!(
        allocator.indexed_runs(),
        vec![],
        "premise: the index is empty"
    );
    allocator.check(METADATA_UNITS);
    allocator
}

#[unit_fixture]
/// Makes `request` with `limit` and a budget of `limit + SPARE` steps, and returns the first clause
/// the call broke, with the visits the call counted.
fn refusal(
    allocator: &mut ExtentAllocator<'_>,
    request: Request,
    limit: usize,
) -> (Option<Fault>, usize) {
    let root = *allocator.root;
    let space = allocator.space.to_vec();
    let nodes = allocator.nodes.to_vec();
    let (ledger, placeable) = (allocator.ledger(), allocator.placeable());
    let mut budget = WorkBudget::new(limit + SPARE);
    let funded = budget;
    let answer = request.ask(allocator, limit, &mut budget);
    let visits = allocator.visits();
    // The root record apart from its placeable count and its ledger: the geometry, the index heads, the drops.
    let mut rest = *allocator.root;
    rest.placeable = root.placeable;
    rest.ledger = root.ledger;
    let mut debited = funded;
    let debit = debited.debit_n(WorkKind::Visit, limit).map(|()| debited);
    let fault = if !matches!(answer, Err(ExtentRefusal::NoFit { units }) if units == request.units())
    {
        Some(Fault::Answer)
    } else if allocator.space[..] != space[..] {
        Some(Fault::Space)
    } else if allocator.nodes[..] != nodes[..] || rest != root {
        Some(Fault::Index)
    } else if allocator.placeable() != placeable || allocator.root.placeable != root.placeable {
        Some(Fault::Placeable)
    } else if allocator.ledger() != ledger {
        Some(Fault::Ledger)
    } else if budget.remaining() != SPARE || debit != Ok(budget) {
        Some(Fault::Debit)
    } else {
        None
    };
    (fault, visits)
}

#[unit_fixture]
/// Refuses `request` at a limit of one visit and at one visit below the search's count.
fn refused_at_both_limits(allocator: &mut ExtentAllocator<'_>, request: Request) {
    let free = allocator.free_set();
    let indexed = allocator.indexed_runs();
    let (fault, visits) = refusal(allocator, request, 1);
    assert!(
        visits > 1,
        "premise: the search of {request:?} reads past the root, {visits} visits"
    );
    assert_eq!(fault, None, "{request:?} at a limit of one visit");
    let limit = visits - 1;
    let (fault, again) = refusal(allocator, request, limit);
    assert_eq!(
        again, visits,
        "premise: the same search counts the same visits"
    );
    assert_eq!(
        fault, None,
        "{request:?} at a limit of {limit}, one below its {visits} visits"
    );
    assert_eq!(
        allocator.free_set(),
        free,
        "{request:?}: the free runs are unchanged"
    );
    assert_eq!(
        allocator.indexed_runs(),
        indexed,
        "{request:?}: the indexed runs are unchanged"
    );
    allocator.check(METADATA_UNITS);
}

/// Places `request` with `work_bound`'s limit for its span and returns the run with the free set before the
/// call. The limit is the budget, so the call debits every visit it counted.
fn placed(
    allocator: &mut ExtentAllocator<'_>,
    slots: usize,
    request: Request,
) -> (Run, Vec<(u64, u64)>) {
    let free = allocator.free_set();
    let limit = bound(slots, request.span());
    let mut budget = WorkBudget::new(limit);
    let run = request
        .ask(allocator, limit, &mut budget)
        .unwrap_or_else(|refusal| panic!("{request:?} at the work bound {limit}: {refusal:?}"));
    assert_eq!(
        limit - budget.remaining(),
        allocator.visits(),
        "{request:?}: a placed reservation debits every visit"
    );
    allocator.check(METADATA_UNITS);
    (run, free)
}

const ONE: Request = Request::One {
    units: 2,
    payload: IO_UNIT + 1,
};
const RUN: Request = Request::Run {
    units: 1,
    count: 2,
    payload: 1,
    tail: Some((1, IO_UNIT)),
};

#[test]
fn an_indexed_fit_past_the_limit_refuses_changes_nothing_and_debits_the_limit() {
    let mut tables = Tables::new(WIDE_SLOTS);
    let mut allocator = indexed(&mut tables);
    refused_at_both_limits(&mut allocator, ONE);
    refused_at_both_limits(&mut allocator, RUN);
}

#[test]
fn a_first_fit_fallback_past_the_limit_refuses_changes_nothing_and_debits_the_limit() {
    let mut tables = Tables::new(NARROW_SLOTS);
    let mut allocator = dropped(&mut tables);
    refused_at_both_limits(&mut allocator, ONE);
    refused_at_both_limits(&mut allocator, RUN);
}

/// The sibling of the indexed refusals: the best fit `0..3` holds each request.
#[test]
fn the_indexed_requests_at_the_work_bound_are_placed() {
    let mut tables = Tables::new(WIDE_SLOTS);
    let mut allocator = indexed(&mut tables);
    let ledger = allocator.ledger();
    let (run, free) = placed(&mut allocator, WIDE_SLOTS, ONE);
    assert_eq!(
        (run.first.start_unit(), run.first.len_units(), run.taken),
        (0, 2, 1)
    );
    assert!(run.tail.is_none());
    let mut expected = free;
    expected[0] = (2, 1);
    assert_eq!(
        allocator.free_set(),
        expected,
        "two units left the lowest run"
    );
    assert_eq!(allocator.ledger().free, ledger.free - 2 * IO_UNIT);
    assert_eq!(allocator.ledger().reserved, ledger.reserved + IO_UNIT + 1);

    let mut tables = Tables::new(WIDE_SLOTS);
    let mut allocator = indexed(&mut tables);
    let (run, free) = placed(&mut allocator, WIDE_SLOTS, RUN);
    assert_eq!(
        (run.first.start_unit(), run.first.len_units(), run.taken),
        (0, 1, 2)
    );
    let tail = run.tail.expect("the run's remainder holds the tail");
    assert_eq!((tail.start_unit(), tail.len_units()), (2, 1));
    assert_eq!(
        allocator.free_set(),
        free[1..],
        "the run took the lowest run whole"
    );
    assert_eq!(allocator.ledger().free, ledger.free - 3 * IO_UNIT);
    assert_eq!(allocator.ledger().reserved, ledger.reserved + 2 + IO_UNIT);
}

/// The sibling of the fallback refusals: first fit places each request at unit zero of the dropped run.
#[test]
fn the_fallback_requests_at_the_work_bound_are_placed() {
    let mut tables = Tables::new(NARROW_SLOTS);
    let mut allocator = dropped(&mut tables);
    let ledger = allocator.ledger();
    let (run, _) = placed(&mut allocator, NARROW_SLOTS, ONE);
    assert_eq!(
        (run.first.start_unit(), run.first.len_units(), run.taken),
        (0, 2, 1)
    );
    assert!(run.tail.is_none());
    assert_eq!(
        allocator.free_set(),
        vec![(2, 1)],
        "two units left the dropped run"
    );
    assert_eq!(allocator.ledger().free, ledger.free - 2 * IO_UNIT);
    assert_eq!(allocator.ledger().reserved, ledger.reserved + IO_UNIT + 1);

    let mut tables = Tables::new(NARROW_SLOTS);
    let mut allocator = dropped(&mut tables);
    let (run, _) = placed(&mut allocator, NARROW_SLOTS, RUN);
    assert_eq!(
        (run.first.start_unit(), run.first.len_units(), run.taken),
        (0, 1, 1)
    );
    assert!(
        run.tail.is_none(),
        "a fallback takes one extent and no tail"
    );
    assert_eq!(
        allocator.free_set(),
        vec![(1, 2)],
        "one unit left the dropped run"
    );
    assert_eq!(allocator.ledger().free, ledger.free - IO_UNIT);
    assert_eq!(allocator.ledger().reserved, ledger.reserved + 1);
}
