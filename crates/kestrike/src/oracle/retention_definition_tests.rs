//! The retention check held against its [definition](super::retention_definition):
//! over named histories with the word that is due, and over every short history.
//!
//! The check gives wrong words on some of these histories. The counts of a
//! comparison say how many, so a change of either judge shows here.

use super::action::ActionKind;
use super::checker::check;
use super::golden::{J, K};
use super::history::History;
use super::ids::OpId;
use super::obligation::Obligation;
use super::retention_alphabet::each;
use super::retention_definition::{Fault, LIVE_ONLY, LOST, STALE, definition};
use super::retention_notation::{Step, line, rows, steps, stored};
use super::row::Row;
use super::verdict::{Verdict, Violation};

/// The definition's word on both keys: the first key that fails gives the fault.
fn defined(rows: &[Row]) -> Option<Fault> {
    [K, J].into_iter().find_map(|key| definition(rows, key))
}

fn violation(history: &History) -> Option<Violation> {
    match check(history) {
        Verdict::Pass(_) => None,
        Verdict::Violation(violation) => Some(violation),
        Verdict::Inconclusive(reason) => panic!("the check stopped: {reason:?}"),
    }
}

/// How the check's word stands against the definition's.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Counts {
    histories: usize,
    /// Histories that the check passes in some storage order and the definition
    /// fails, and the other way round.
    wrong_passes: usize,
    wrong_failures: usize,
    /// Histories that both fail by two rules, the check by one of the retained
    /// sets, and by one rule at two rows.
    other_rule: usize,
    other_row: usize,
}

impl Counts {
    /// Counts `steps`, stored in each of the four orders.
    fn take(&mut self, steps: &[Step]) {
        let Some(rows) = rows(steps) else { return };
        self.histories += 1;
        let due = defined(&rows);
        let (mut passes, mut rule, mut row) = (false, false, false);
        for history in four_orders(&rows) {
            let Some(said) = violation(&history) else {
                passes = true;
                continue;
            };
            let Some(due) = due else {
                self.wrong_failures += 1;
                return;
            };
            // The check asks the key model ahead of the retained sets, and stops at
            // its first failure.
            if said.obligation == Obligation::Restart {
                rule |= said.rule.text() != due.text;
                row |= said.rule.text() == due.text && said.op != due.op;
            }
        }
        self.wrong_passes += usize::from(passes && due.is_some());
        self.other_rule += usize::from(rule && !passes);
        self.other_row += usize::from(row && !rule && !passes);
    }
}

/// The history stored as recorded and with its operations backward, and both with
/// the release of each lookup ahead of the lookup.
fn four_orders(rows: &[Row]) -> Vec<History> {
    let mut operations: Vec<Vec<Row>> = Vec::new();
    for row in rows {
        match operations.iter_mut().find(|rows| rows[0].op == row.op) {
            Some(operation) => operation.push(row.clone()),
            None => operations.push(vec![row.clone()]),
        }
    }
    let mut histories = Vec::new();
    for _ in 0..2 {
        histories.push(stored(operations.iter().flatten()));
        operations.reverse();
        histories.push(stored(operations.iter().flatten()));
        operations.reverse();
        for operation in &mut operations {
            if operation[0].kind == ActionKind::Lookup {
                operation.reverse();
            }
        }
    }
    histories
}

/// The number of the step, from one, that records `op`.
fn step_of(steps: &[Step], op: OpId) -> usize {
    let records =
        |at: &usize| rows(&steps[..*at]).is_some_and(|rows| rows.iter().any(|row| row.op == op));
    (1..=steps.len()).find(records).unwrap_or(0)
}

/// Holds the definition's word and its row on each of `named`, and whether the
/// check passes and fails with it, in each of the four storage orders.
fn hold(named: &[Named]) {
    for &(history, due, at, agrees) in named {
        let steps = steps(history);
        assert_eq!(line(&steps), history);
        let rows = rows(&steps).expect(history);
        let fault = defined(&rows);
        let said = fault.map_or((PASS, 0), |fault| (fault.text, step_of(&steps, fault.op)));
        assert_eq!(said, (due, at), "{history}");
        for stored in four_orders(&rows) {
            assert_eq!(
                violation(&stored).is_none() == (due == PASS),
                agrees,
                "the check on {history}"
            );
        }
    }
}

#[test]
fn the_definition_gives_each_named_history_the_word_that_is_due() {
    hold(NAMED);
}

#[test]
fn a_label_acknowledged_behind_its_own_capture_fails_at_the_capture() {
    hold(&ACKNOWLEDGED_BEHIND_ITS_CAPTURE);
}

#[test]
fn the_check_against_the_definition_over_every_history_of_four_operations() {
    let mut counts = Counts::default();
    each(4, &mut |steps| counts.take(steps));
    let registered = Counts {
        histories: 56_992,
        wrong_passes: 2_329,
        wrong_failures: 1_338,
        other_rule: 95,
        other_row: 210,
    };
    assert_eq!(counts, registered);
}

const PASS: &str = "pass";
/// The check gives the definition's word, or the other one.
const SAME: bool = true;
const PARTS: bool = false;

/// A history with the rule that it breaks, the step that breaks it, from one, and
/// whether the check passes and fails with the definition.
type Named = (&'static str, &'static str, usize, bool);

/// Each breaks the recorder's rule: a label is acknowledged behind its own
/// capture, so no order gives both the acknowledgment and the capture a landing.
const ACKNOWLEDGED_BEHIND_ITS_CAPTURE: [Named; 4] = [
    ("A1? 0<A x* T<0 A2", LOST, 2, SAME),
    ("A1? 0<A x1 B3 A5 T<0 hA", LOST, 2, SAME),
    ("A3? 0<A x3 A5 T<0 eA", STALE, 2, SAME),
    ("A3? 0<A x3 T<0 A5 eA", STALE, 2, SAME),
];

#[rustfmt::skip]
const NAMED: &[Named] = &[
    // One landing for a label in a whole history, also behind its removal. The
    // same history with a label of its own for the second upload is a legal run.
    ("A3w? eA A5? 0<A uA T<0 jA", LIVE_ONLY, 7, PARTS),
    ("A3w? eA A5? 0<A T<0 rA eA rA (1eA T<0 )1", LIVE_ONLY, 6, PARTS),
    ("A3w? eA B5? 0<B uB T<0 jB", PASS, 0, SAME),
    ("A3w? eA B5? 0<B T<0 rB eB rB (1eB T<0 )1", PASS, 0, SAME),
    ("A3w? x* A5? 0<A T<0 rA", PASS, 0, SAME),
];
