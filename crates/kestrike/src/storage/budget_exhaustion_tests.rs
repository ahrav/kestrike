//! `WorkBudget` at its exhaustion: zero budgets, short preflights and failed bulk debits.
//!
//! `WorkBudget` and its exhaustion, over budgets of 0, 3 and `usize::MAX` CPU steps:
//!
//! - a budget with zero steps refuses every debit with `BudgetExhausted` and changes nothing;
//! - `WorkBudget::preflight` of more steps than remain refuses, of exactly the remaining steps passes, and
//!   changes nothing either way;
//! - a failed `WorkBudget::debit_n` spends the remaining steps: it leaves zero remaining and adds exactly the
//!   steps that remained to the counter of its kind, so spent plus remaining still equals the initial steps
//!   and the budget equals one that took the same number of single debits.
//!
//! A budget is a plain value, so each test computes its budgets first and asserts last. The premise of every
//! test is that a new budget holds its steps with every counter at zero.

use super::{BudgetExhausted, WorkBudget, WorkCounters, WorkKind};

const KINDS: [WorkKind; 5] = [
    WorkKind::Comparison,
    WorkKind::CoordinationAttempt,
    WorkKind::Visit,
    WorkKind::Update,
    WorkKind::Hash,
];

#[unit_fixture]
/// A budget of `steps` CPU steps, read back as built.
fn budget(steps: usize) -> WorkBudget {
    let budget = WorkBudget::new(steps);
    assert_eq!(
        (budget.remaining(), budget.counters()),
        (steps, WorkCounters::default()),
        "premise: a new budget holds its steps with every counter at zero"
    );
    budget
}

#[unit_fixture]
/// The steps `budget` spent, over every kind.
fn spent(budget: &WorkBudget) -> u128 {
    let WorkCounters {
        comparisons,
        coordination_attempts,
        visits,
        updates,
        hashes,
    } = budget.counters();
    [comparisons, coordination_attempts, visits, updates, hashes]
        .into_iter()
        .map(|steps| steps as u128)
        .sum()
}

#[unit_fixture]
/// The steps `budget` spent and the steps it has left.
fn conserved(budget: &WorkBudget) -> u128 {
    spent(budget) + budget.remaining() as u128
}

#[test]
fn a_budget_of_zero_steps_refuses_every_debit_and_changes_nothing() {
    let new = budget(0);
    let mut outcomes = Vec::new();
    for kind in KINDS {
        let mut single = new;
        let refused = single.debit(kind);
        let mut bulk = new;
        let refused_bulk = bulk.debit_n(kind, 2);
        outcomes.push((kind, refused, single, refused_bulk, bulk));
    }
    let expected: Vec<_> = KINDS
        .into_iter()
        .map(|kind| (kind, Err(BudgetExhausted), new, Err(BudgetExhausted), new))
        .collect();
    assert_eq!(outcomes, expected);
}

#[test]
fn a_short_preflight_refuses_and_an_exact_one_passes_with_nothing_changed() {
    let mut outcomes = Vec::new();
    let mut expected = Vec::new();

    let empty = budget(0);
    outcomes.push(("0 steps", empty.preflight(1), empty.preflight(0), empty));
    expected.push(("0 steps", Err(BudgetExhausted), Ok(()), budget(0)));

    let three = budget(3);
    outcomes.push(("3 steps", three.preflight(4), three.preflight(3), three));
    expected.push(("3 steps", Err(BudgetExhausted), Ok(()), budget(3)));

    let mut two_left = budget(3);
    let debited = two_left.debit(WorkKind::Visit);
    let before = two_left;
    outcomes.push((
        "3 steps, 1 spent",
        two_left.preflight(3),
        two_left.preflight(2),
        two_left,
    ));
    expected.push(("3 steps, 1 spent", Err(BudgetExhausted), Ok(()), before));

    let all = budget(usize::MAX);
    let exact = all.preflight(usize::MAX);

    let mut all_but_one = budget(usize::MAX);
    let debited_one = all_but_one.debit(WorkKind::Hash);
    let before_all = all_but_one;
    outcomes.push((
        "usize::MAX steps, 1 spent",
        all_but_one.preflight(usize::MAX),
        all_but_one.preflight(usize::MAX - 1),
        all_but_one,
    ));
    expected.push((
        "usize::MAX steps, 1 spent",
        Err(BudgetExhausted),
        Ok(()),
        before_all,
    ));

    assert_eq!(
        (
            debited,
            debited_one,
            before.remaining(),
            before_all.remaining()
        ),
        (Ok(()), Ok(()), 2, usize::MAX - 1),
        "premise: a single debit within the allowance takes one step"
    );
    assert_eq!(outcomes, expected);
    assert_eq!(
        (exact, all),
        (Ok(()), budget(usize::MAX)),
        "no count of steps exceeds a new budget of usize::MAX steps; the exact preflight passes"
    );
}

#[test]
fn a_failed_bulk_debit_of_three_steps_spends_them_as_single_debits_do() {
    let mut outcomes = Vec::new();
    let mut expected = Vec::new();
    for kind in KINDS {
        let mut bulk = budget(3);
        let refused = bulk.debit_n(kind, 4);
        let mut single = budget(3);
        let singles = [(); 4].map(|()| single.debit(kind));
        outcomes.push((
            kind,
            refused,
            bulk.remaining(),
            spent(&bulk),
            conserved(&bulk),
            bulk == single,
        ));
        expected.push((kind, Err(BudgetExhausted), 0, 3, 3, true));
        assert_eq!(
            singles,
            [Ok(()), Ok(()), Ok(()), Err(BudgetExhausted)],
            "premise: three single debits pass and the fourth is refused"
        );
        assert_eq!(
            (single.remaining(), spent(&single)),
            (0, 3),
            "premise: the single debits spent the three steps"
        );
    }
    assert_eq!(outcomes, expected);
}

#[test]
fn a_failed_bulk_debit_adds_the_steps_that_remained_to_its_own_kind_only() {
    let mut mixed = budget(3);
    let first = mixed.debit(WorkKind::Comparison);
    let refused = mixed.debit_n(WorkKind::Update, 5);
    let after = mixed;
    let later = (
        mixed.debit(WorkKind::Update),
        mixed.debit_n(WorkKind::Visit, 1),
        mixed.preflight(1),
        mixed.preflight(0),
    );
    assert_eq!(
        first,
        Ok(()),
        "premise: a single debit within the allowance passes"
    );
    assert_eq!(
        (
            refused,
            after.remaining(),
            after.counters(),
            conserved(&after)
        ),
        (
            Err(BudgetExhausted),
            0,
            WorkCounters {
                comparisons: 1,
                updates: 2,
                ..WorkCounters::default()
            },
            3
        )
    );
    assert_eq!(
        (later, mixed),
        (
            (
                Err(BudgetExhausted),
                Err(BudgetExhausted),
                Err(BudgetExhausted),
                Ok(())
            ),
            after
        ),
        "the spent budget refuses and stays as the failed bulk debit left it"
    );
}

#[test]
fn a_failed_bulk_debit_spends_the_rest_of_the_largest_budget() {
    let mut largest = budget(usize::MAX);
    let first = largest.debit(WorkKind::Hash);
    let refused = largest.debit_n(WorkKind::Visit, usize::MAX);
    assert_eq!(
        first,
        Ok(()),
        "premise: a single debit within the allowance passes"
    );
    assert_eq!(
        (
            refused,
            largest.remaining(),
            largest.counters(),
            conserved(&largest)
        ),
        (
            Err(BudgetExhausted),
            0,
            WorkCounters {
                hashes: 1,
                visits: usize::MAX - 1,
                ..WorkCounters::default()
            },
            usize::MAX as u128
        )
    );
}

#[test]
fn a_failed_bulk_debit_leaves_the_operations_and_the_bytes() {
    let mut funded = WorkBudget::with_io(3, 2, 4096);
    let refused = funded.debit_n(WorkKind::Visit, 4);
    assert_eq!(
        (
            refused,
            funded.remaining(),
            funded.counters().visits,
            funded.operations_remaining(),
            funded.operations_used(),
            funded.bytes_remaining(),
            funded.bytes_used()
        ),
        (Err(BudgetExhausted), 0, 3, 2, 0, 4096, 0)
    );
}

/// The counterpart of the failed bulk debits: a bulk debit within the allowance passes and takes exactly its
/// steps, down to an allowance of zero.
#[test]
fn a_bulk_debit_within_the_allowance_takes_exactly_its_steps() {
    let mut partly = budget(3);
    let two = partly.debit_n(WorkKind::Visit, 2);
    let after_two = partly;
    let rest = partly.debit_n(WorkKind::Update, 1);
    let mut whole = budget(usize::MAX);
    let all = whole.debit_n(WorkKind::Comparison, usize::MAX);
    let mut empty = budget(0);
    let none = empty.debit_n(WorkKind::Hash, 0);
    assert_eq!(
        (two, after_two.remaining(), after_two.counters()),
        (
            Ok(()),
            1,
            WorkCounters {
                visits: 2,
                ..WorkCounters::default()
            }
        )
    );
    assert_eq!(
        (rest, partly.remaining(), partly.counters()),
        (
            Ok(()),
            0,
            WorkCounters {
                visits: 2,
                updates: 1,
                ..WorkCounters::default()
            }
        )
    );
    assert_eq!(
        (all, whole.remaining(), whole.counters()),
        (
            Ok(()),
            0,
            WorkCounters {
                comparisons: usize::MAX,
                ..WorkCounters::default()
            }
        )
    );
    assert_eq!((none, empty), (Ok(()), budget(0)));
}
