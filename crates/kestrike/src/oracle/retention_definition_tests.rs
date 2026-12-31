//! The retention check held against its [definition](super::retention_definition):
//! over named histories with the word that is due, over every history one edit
//! away from one of them, and over every short history.
//!
//! The check gives wrong words on some of these histories. The counts of a
//! comparison say how many, so a change of either judge shows here.

use super::action::ActionKind;
use super::checker::check;
use super::golden::{J, K};
use super::history::History;
use super::ids::OpId;
use super::obligation::Obligation;
use super::retention_alphabet::{each, each_edit};
use super::retention_definition::{
    COVERED_END, COVERED_HIT, COVERED_RESTORE, Fault, LIVE_ONLY, LOST, STALE, UNCAPTURED,
    definition,
};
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
fn the_check_against_the_definition_one_edit_away_from_each_named_history() {
    let mut counts = Counts::default();
    for &(history, ..) in NAMED.iter().chain(&ACKNOWLEDGED_BEHIND_ITS_CAPTURE) {
        each_edit(&steps(history), &mut |edited| counts.take(edited));
    }
    let registered = Counts {
        histories: 4_625,
        wrong_passes: 1_260,
        wrong_failures: 322,
        other_rule: 322,
        other_row: 87,
    };
    assert_eq!(counts, registered);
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
    // The hits, retries and covers that place one landing of A, or of B.
    ("A1w? hA A2? 0<A T<0", PASS, 0, PARTS),
    ("A1w? hA A2? 0<A T<0 rA", LIVE_ONLY, 6, PARTS),
    ("A1w? A2? 0<A T<0", LOST, 3, SAME),
    ("A1w? A2? 0<A T<0 rA", PASS, 0, SAME),
    ("A1? hA A2? 0<A x1 T<0", PASS, 0, PARTS),
    ("A1? A2? 0<A x1? x2? hA T<0", LOST, 3, PARTS),
    ("B1? hB A2? 0<A B3? T<0", LOST, 4, PARTS),
    ("A1? 0<A x1? T<0 T<0 x1 A2? hA", COVERED_HIT, 8, SAME),
    ("A1? x1 A2? 0<A x2? hA T<0", LOST, 4, PARTS),
    ("B1<50 fA x1-2? pA2w? nxB 0<A T<0", LOST, 6, PARTS),
    ("A1w? hA A2? 0<A x1-2 T<0", PASS, 0, SAME),
    // An invalidation that another row proves landed, or that takes one of two
    // landings out for certain.
    ("A1w? A2? B3<50 0<A x2-3? nxB T<0 rA", LIVE_ONLY, 8, PARTS),
    ("A1w? A2? B3<50 0<A x2-3? T<0 rA", PASS, 0, SAME),
    ("A1w? A2? 0<A T<0 x2 rA", LIVE_ONLY, 6, PARTS),
    ("A1w? A2? 0<A T<0 x2 hA", LIVE_ONLY, 6, PARTS),
    ("A1w? A2? 0<A T<0 rA x2", PASS, 0, SAME),
    ("fA (1pA2? (2x* )1 )2 A3w? 0<A T<0 rA", LIVE_ONLY, 9, PARTS),
    ("(2x* fA (1pA2? )1 )2 A3w? 0<A T<0 rA", PASS, 0, SAME),
    ("A1w? A2? 0<A x2? hA T<0", LOST, 3, PARTS),
    ("A1w? A2? 0<A x2? T<0", PASS, 0, SAME),
    ("A1w? A2? 0<A (1hA@6 x2? m@5 )1 T<0", LOST, 3, PARTS),
    ("A1w? A2? 0<A T<0 (1x2 rA )1", PASS, 0, SAME),
    ("(1x* B1? (2A2? )1 )2 hB x2? 0<A T<0", PASS, 0, SAME),
    // A sample that fits one tenure's clock alone.
    ("A1w? 0<A fA (1pA2?~@5 T<0 )1 0'm@3", PASS, 0, PARTS),
    ("A1w? 0<A fA (1pA2?~@5 T<0 )1 0'm@3 rA", LIVE_ONLY, 8, PARTS),
    ("A1w? A2? 0<A m@5 (1B3?~@1 T<0 )1", LOST, 3, PARTS),
    ("A1? 0<A m@5 (1B3?~@1 T<0 )1", LOST, 2, PARTS),
    ("A3? 0<A (1hA@9 x3-5? (2A5?~@5 )1 T<0 )2 m@3", LOST, 2, PARTS),
    // A use of a live-only entry beside an attempt of the activated tenure, which
    // the capture refuses.
    ("A1w? 0<A T<0 A2?<5 hA@7", LIVE_ONLY, 5, PARTS),
    ("A1w? 0<A T<0 (1hA@1 A2?@5 )1", LIVE_ONLY, 4, PARTS),
    ("A1w? 0<A T<0 A2? x2 hA", LIVE_ONLY, 6, PARTS),
    ("A1w? 0<A T<0 A2? hA", LIVE_ONLY, 5, PARTS),
    ("A1w? 0<A hA T<0 A2? hA", LIVE_ONLY, 6, PARTS),
    ("A1w? 0<A eA T<0 A2? hA", LIVE_ONLY, 6, PARTS),
    ("A1w?<5 0<A dA@9 T<0 A2? hA", LIVE_ONLY, 6, PARTS),
    ("A1w? 0<A ngA T<0 A2? hA", LIVE_ONLY, 6, PARTS),
    ("A1w? 0<A T<0 A2? hA hA", LIVE_ONLY, 5, PARTS),
    ("A1w? B2w? 0<A 0<B T<0 A3?<50 B4?<50 x3-4? nxB hA", LIVE_ONLY, 9, PARTS),
    ("A1w? B2w? 0<A 0<B T<0 A3?<50 B4?<50 x3-4? hA", LIVE_ONLY, 9, PARTS),
    // An end of a live-only entry, as a use of it or as its refusal.
    ("A1w? 0<A T<0 dA@9", LIVE_ONLY, 4, PARTS),
    ("A1w? 0<A T<0 eA", PASS, 0, SAME),
    ("A1w? C2 0<A 0<C T<0 eA rC", PASS, 0, SAME),
    ("A1w? C2 0<A 0<C T<0 rC eA", LIVE_ONLY, 7, PARTS),
    ("A1w C2 0<A 0<C T<0 rC eA", LIVE_ONLY, 7, PARTS),
    ("A1w 0<A T<0 eA", PASS, 0, SAME),
    ("A1w C2 0<A 0<C T<0 rC ncA", LIVE_ONLY, 7, PARTS),
    ("A1w C2 0<A 0<C T<0 rC ngA", LIVE_ONLY, 7, PARTS),
    ("A1w C2 0<A 0<C T<0 eA rC ncA", PASS, 0, SAME),
    ("A1w 0<A T<0 fB (1neA nxA )1", LIVE_ONLY, 6, PARTS),
    ("A1w 0<A T<0 (1neA nxA )1", PASS, 0, SAME),
    ("A1w C3 0<A 0<C T<0 rC (1x1-2 nxA B2 hB )1", LIVE_ONLY, 8, PARTS),
    ("A1w C3 0<A 0<C T<0 rC (1x1-2 nxA B2 )1", PASS, 0, SAME),
    ("A1w C2 0<A 0<C T<0 fB (1eA rC pB3 )1", LIVE_ONLY, 7, PARTS),
    ("A1w C2 0<A 0<C T<0 (1eA rC B3 )1", PASS, 0, SAME),
    ("A1w C2 0<A 0<C T<0 (1eA rC )1", PASS, 0, SAME),
    ("A1 C2 0<A 0<C T<0 (1neA rC )1", LOST, 3, SAME),
    // An attempt invoked behind the capture, or held behind it by a sample.
    ("A1? 0<A x1 T<0 A2? m", PASS, 0, PARTS),
    ("A1? 0<A T<0 A2? m", LOST, 2, SAME),
    ("A1? 0<A x1 T<0 rA A2?", COVERED_RESTORE, 5, SAME),
    ("A1? 0<A x1 A2? T<0", PASS, 0, PARTS),
    ("A1w? 0<A A2? T<0", PASS, 0, PARTS),
    ("A1w? 0<A A2? T<0 rA", LIVE_ONLY, 5, PARTS),
    ("A1w? 0<A A2 T<0", LOST, 2, SAME),
    ("B2? 0<B A1w? (1A3?@5 0<A m@3 )1 T<0 rB rA hB hA", LIVE_ONLY, 10, PARTS),
    ("A1w? (1A3?@5 0<A m@3 )1 T<0 rA hA", LIVE_ONLY, 7, PARTS),
    ("A1w? (1A3?@5 0<A m@3 )1 T<0", PASS, 0, PARTS),
    ("A1w? (1A3?@5 0<A m@5 )1 T<0 rA hA", PASS, 0, SAME),
    // A capture into a cut that no activation names bars the attempt too. With a
    // label of its own the second upload is a legal run.
    ("A1w? (1A3?@5 0<A m@3 )1 1<A T<1 rA", LIVE_ONLY, 8, PARTS),
    ("A1w? (1B3?@5 0<A m@3 )1 1<B T<1 rB", PASS, 0, SAME),
    ("A1 B2w? 0<B T<0 B3? 1<B T<1", PASS, 0, PARTS),
    // The capture bars the attempt that would explain the expiry.
    ("A1w?<5 0<A T<0 A2?<5 dA@9 uA", LIVE_ONLY, 5, PARTS),
    // One landing for a label in a whole history, also behind its removal. The
    // same history with a label of its own for the second upload is a legal run.
    ("A3w? eA A5? 0<A uA T<0 jA", LIVE_ONLY, 7, PARTS),
    ("A3w? eA A5? 0<A T<0 rA eA rA (1eA T<0 )1", LIVE_ONLY, 6, PARTS),
    ("A3w? eA B5? 0<B uB T<0 jB", PASS, 0, SAME),
    ("A3w? eA B5? 0<B T<0 rB eB rB (1eB T<0 )1", PASS, 0, SAME),
    ("A3w? x* A5? 0<A T<0 rA", PASS, 0, SAME),
    // Two labels of one key: a use of one beside the omission of the other.
    ("B1? hB A2w? A3? 0<A B4? T<0", LOST, 5, PARTS),
    ("A3? B2w? 0<A 0<B T<0 B4? hB", LIVE_ONLY, 7, PARTS),
    ("B2w? A3? 0<A 0<B T<0 B4? x3-4? hB", LIVE_ONLY, 8, PARTS),
    ("B2w? A3? B4w? 0<A 0<B T<0 x2? nxB", LIVE_ONLY, 8, PARTS),
    ("B2w? A3? B4w? 0<A 0<B T<0 x2? dB@9", LIVE_ONLY, 8, PARTS),
    ("A3? B2w? 0<A 0<B T<0 hB", LIVE_ONLY, 6, SAME),
    ("A3? B2w? 0<A 0<B T<0 rA B4? hB", LIVE_ONLY, 8, PARTS),
    ("A3? B2w? 0<A 0<B T<0 B4?", PASS, 0, SAME),
    ("B2w? A3? 0<A 0<B T<0 B4? x3? hB", LIVE_ONLY, 8, PARTS),
    ("(1A1 (2B2 )1 )2 0<A 0<B T<0", LOST, 6, PARTS),
    ("(1A1 (2B2 )1 )2 0<A 0<B x* T<0", PASS, 0, SAME),
    ("B8? A1? 0<A 0<B B9? T<0", LOST, 3, SAME),
    ("B8? A1? hB 0<A B9? T<0", LOST, 4, PARTS),
    ("B8? A1? (1B9? 0<A 0<B )1 T<0", LOST, 5, SAME),
    ("B8? A1? B9? 0<A 0<B T<0 rB hB", PASS, 0, SAME),
    ("B8? A1? B9? 0<A T<0", PASS, 0, SAME),
    ("A1? A3? 0<A x1 T<0", LOST, 3, SAME),
    ("A1? A3? 0<A x3 T<0", LOST, 3, SAME),
    ("A1? A3 0<A x1 T<0", LOST, 3, SAME),
    ("A1? 0<A x1 T<0", PASS, 0, SAME),
    ("A1? B2w 0<A T<0 rA hB", LIVE_ONLY, 6, PARTS),
    ("A1? B2w 0<A 0<B T<0 rA hB", LIVE_ONLY, 7, SAME),
    ("A1? B2 0<A T<0 rA hB", PASS, 0, SAME),
    ("A1? B2w 0<A T<0 rA B3? hB", LIVE_ONLY, 7, PARTS),
    // A restore, a use or an end behind a cover of the captured landing.
    ("A1? 0<A T<0 x1 A2? rA", COVERED_RESTORE, 6, PARTS),
    ("A1? 0<A T<0 x* A2? rA", COVERED_RESTORE, 6, PARTS),
    ("A1? 0<A T<0 x1 A2 rA", UNCAPTURED, 6, PARTS),
    ("A1? 0<A T<0 x1 rA", COVERED_RESTORE, 5, SAME),
    ("A1? 0<A T<0 rA x* A2?", PASS, 0, SAME),
    ("A1? 0<A T<0 x*? A2? rA", PASS, 0, SAME),
    ("A1? A5? 0<A T<0 x1 A2? rA", PASS, 0, SAME),
    ("A1? 0<A A5? x1 T<0 rA", COVERED_RESTORE, 6, PARTS),
    ("A1? 0<A A5? T<0 x1 rA", COVERED_RESTORE, 6, PARTS),
    ("A1? 0<A T<0 x1 A5? T<0 rA", COVERED_RESTORE, 7, SAME),
    ("A1? 0<A x1 B3 A5? T<0 hA", COVERED_HIT, 7, SAME),
    ("A1? 0<A B3 A5? x1 T<0 hA", COVERED_HIT, 7, SAME),
    ("A1? 0<A x1 uA A5? T<0 hA", COVERED_HIT, 7, PARTS),
    ("A1? 0<A x1 B3 A5? T<0 hA x*", COVERED_HIT, 7, PARTS),
    ("A1? 0<A T<0 x1 B3 A5? T<0 hA", COVERED_HIT, 8, SAME),
    ("A1? 0<A x1 A5? T<0 hA", COVERED_HIT, 6, SAME),
    ("A3? 0<A A5? x3? T<0 eA", STALE, 2, SAME),
    ("A3? 0<A A5? x3 T<0 eA", COVERED_END, 6, SAME),
    ("A3? 0<A A5w? x3? T<0 eA", STALE, 2, PARTS),
    ("A3? 0<A A5w? x3 T<0 eA", COVERED_END, 6, PARTS),
    ("A3? 0<A T<0 A5? x3? T<0 eA", LOST, 2, SAME),
    ("A1? 0<A x1 A5 T<0 rA", PASS, 0, SAME),
    ("A3? 0<A x3? A5? T<0 eA", STALE, 2, SAME),
    ("A3? 0<A x3 A5? T<0 eA", COVERED_END, 6, SAME),
    ("A3? 0<A x3? T<0 A5? eA", STALE, 2, SAME),
    ("A3? 0<A x3 T<0 A5? eA", COVERED_END, 6, SAME),
    ("A3? 0<A (1x* A5? )1 T<0 eA", COVERED_END, 7, SAME),
    ("A3? 0<A x3-5? A7? T<0 eA", STALE, 2, SAME),
    ("A3? 0<A (1hA x3? )1 A5? T<0 eA", STALE, 2, SAME),
    ("A3? 0<A (1x3? hA )1 A5? T<0 eA", STALE, 2, SAME),
    ("A3? 0<A x3? A5? T<0 x5 eA", STALE, 2, PARTS),
    ("A3? 0<A A5w? A7? x7 x3-5? T<0 eA", STALE, 2, PARTS),
    ("A3? 0<A x3? A5? T<0 eA x5", STALE, 2, PARTS),
    ("A3? C1 0<A 0<C x3 A5w? T<0 fB (1eA rC pB6! )1", COVERED_END, 9, PARTS),
    ("A3? C1 0<A 0<C x3 A5? T<0 fB (1eA rC pB6! )1", COVERED_END, 9, SAME),
    ("A3? C1 0<A 0<C x3 A5w? T<0 rC eA", COVERED_END, 9, PARTS),
    ("A3? C1 0<A 0<C x3 A5w? T<0 (1eA rC )1", COVERED_END, 8, PARTS),
    // Two takeovers, and one, whose rows need one joint order.
    ("A3? 0<A T<0 A5? x3-4? rA B4? 1<A 1<B T<1 nxB", LOST, 9, PARTS),
    ("A3? 0<A T<0 A5? x3-4? rA B4? 1<A 1<B T<1", LOST, 9, PARTS),
    ("A3? 0<A T<0 x3-4? rA B4? 1<A 1<B T<1 nxB", LOST, 8, SAME),
    ("A3? 0<A T<0 A5? x3-4? rA B4? 1<A 1<B eB T<1 nxB", PASS, 0, SAME),
    ("A3? 0<A T<0 B2w? B4? x3-4? 1<B T<1 rB", LIVE_ONLY, 9, PARTS),
    ("A3? 0<A T<0 B4? x3-4? 1<B T<1 rB", LOST, 2, SAME),
    ("A3? B2? 0<A 0<B T<0 A5? x2-3? rA T<0 nxB", LOST, 4, SAME),
    // The cover takes B's landing out ahead of its capture, and a capture proves a
    // landing and no more. B's end then only reports.
    ("A3? 0<A T<0 A5? x3-4? B4w? 1<A 1<B T<1 nxB", PASS, 0, PARTS),
    ("A3? B2? 0<A 0<B T<0 A5? x2-3? nxB T<0 rA", LOST, 4, SAME),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB T<0 rB eA", COVERED_END, 11, PARTS),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB eA", COVERED_END, 9, PARTS),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 eA rB T<0 rB eA", COVERED_END, 8, PARTS),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB eA T<0 rB eA", COVERED_END, 9, PARTS),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB T<0 eA rB", COVERED_END, 10, PARTS),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB T<0 eA", COVERED_END, 10, PARTS),
    ("A3? 0<A x3? A5w? T<0 A7? hA", LOST, 2, PARTS),
    ("A3? 0<A x3? T<0 A7? hA", LOST, 2, SAME),
    ("A3? 0<A x3? A5w? T<0 A7? 1<A T<1 rA", LOST, 2, PARTS),
    ("A3? 0<A x3? A5w? T<0 A7w? hA", LOST, 2, PARTS),
    ("A3? 0<A x3? A7? x7? T<0 hA", LOST, 2, PARTS),
    ("A3? 0<A x3 A5w? hA T<0", COVERED_HIT, 5, PARTS),
    ("A3? 0<A x3 A5w? hA T<0 eA", COVERED_HIT, 5, PARTS),
    ("(1x* A3? fA 0<A pA7? )1 T<0 hA", LOST, 4, SAME),
    ("A3? 0<A x3? A7? (1eA T<0 )1", PASS, 0, PARTS),
    ("A3? 0<A x3 A5w? T<0 A7? hA", COVERED_HIT, 7, PARTS),
    ("A3? 0<A x3 A5w? T<0 A7? 1<A T<1 rA", COVERED_RESTORE, 9, PARTS),
    ("A3? 0<A x3? A5w? T<0 hA", LOST, 2, PARTS),
    ("A3? 0<A x3 A5w? T<0 1<A T<1 rA", COVERED_RESTORE, 8, SAME),
    ("A3? 0<A x3 A5w? T<0 T<0 hA", COVERED_HIT, 7, SAME),
    // A label that is attempted again behind its own landing.
    ("A3? hA B4 A5? 0<A T<0", PASS, 0, PARTS),
    ("A3w B4 A5? 0<A T<0 rA", LIVE_ONLY, 6, SAME),
    ("A3w B4 A5? 0<A T<0 hA", LIVE_ONLY, 6, SAME),
    ("A3? hA B4? A5? 0<A T<0", PASS, 0, PARTS),
    ("B1 A2 0<A B3? T<0", LOST, 3, SAME),
    ("A3w? eA A5? 0<A C1w? eC C2? 0<C T<0 rA rC", LIVE_ONLY, 10, PARTS),
    ("C1 2<C A3? 0<A T<0 rA eA A5? 1<A B6 T<1", PASS, 0, SAME),
    ("A2w? hA A3? x3 A5? 0<A T<0", PASS, 0, PARTS),
    ("A3 0<A T<0 A5? eA A7? 1<A x3-5 T<1", PASS, 0, SAME),
    ("A3? 0<A T<0 rA eA A5? 1<A x3 T<1", PASS, 0, PARTS),
    ("A3? 0<A T<0 rA eA A5? 1<A x3 T<1 nxA", PASS, 0, PARTS),
    ("A3? 0<A T<0 rA eA A5? x5? 1<A x3 T<1", PASS, 0, SAME),
    ("A3? 0<A T<0 rA eA A5? 1<A x3-5 T<1", PASS, 0, SAME),
    ("A3w? hA 0<A T<0 A5? 1<A T<1 rA", LIVE_ONLY, 8, PARTS),
    ("(1x3 A3? hA )1 A5? 0<A T<0", PASS, 0, PARTS),
    ("(1x3? A3? hA )1 A5? 0<A T<0", PASS, 0, PARTS),
    ("(1x* A3? hA )1 A5? 0<A T<0", PASS, 0, PARTS),
    ("A3? eA A5? 0<A x3 x5? T<0", PASS, 0, SAME),
    ("A3 C1 0<C T<0 rC rA eA A5? T<0 rC", UNCAPTURED, 6, SAME),
    ("A3? 0<A eA A5? T<0 rA T<0 rA", PASS, 0, SAME),
    ("A1? hA A2? B3? 0<B T<0 rB", PASS, 0, SAME),
    ("x3-7? A3w? eA A5? 0<A T<0", PASS, 0, PARTS),
    ("A3w? x3-7? eA A5? 0<A T<0", PASS, 0, PARTS),
    ("x3-7? A3? eA A5? 0<A x3 T<0", PASS, 0, PARTS),
    ("x3-7? A3w? hA x3 A5? 0<A T<0", PASS, 0, PARTS),
    ("A3w? (1x3-7? eA )1 A5? 0<A T<0", PASS, 0, SAME),
    ("A3w? eA x5? A5? 0<A T<0", PASS, 0, SAME),
    ("(1A3 eA A5?@4 0<A B4@5 )1 0<B x3-4? T<0 rA", LOST, 7, PARTS),
    // The place of an end against the capture, the activation, a restore and a
    // current fill. A visibility end of any cause takes the entry out of the cut.
    ("A1 0<A neA T<0", PASS, 0, SAME),
    ("A1<5 0<A dA@9 T<0", PASS, 0, SAME),
    ("A1 0<A ngA T<0", PASS, 0, PARTS),
    ("A1 0<A ncA T<0", PASS, 0, PARTS),
    ("A1 0<A ngA T<0 rA T<0", LOST, 2, SAME),
    ("A1 eA 0<A T<0", LOST, 3, SAME),
    ("A3 (1eA fB 0<A )1 pB5! T<0", LOST, 4, PARTS),
    ("A3 (1eA fB 0<A pB5! )1 T<0", PASS, 0, SAME),
    ("A1 eA (1neA 0<A )1 T<0", LOST, 4, PARTS),
    ("A1 0<A eA (1neA T<0 rA )1 T<0", LOST, 2, PARTS),
    ("A1? eA A3?<5 0<A nxA T<0", LOST, 4, PARTS),
    ("A1 0<A T<0 rA (1ngA rA )1 hA T<0", LOST, 2, SAME),
    ("A1 0<A T<0 rA eA (1rA hA ngA )1 T<0", PASS, 0, SAME),
    ("A1 0<A eA T<0 rA T<0", LOST, 2, PARTS),
    ("A3 0<A T<0 rA eA rA (1eA T<0 )1", PASS, 0, SAME),
    ("A3 0<A T<0 rA (1eA T<0 )1", PASS, 0, PARTS),
    ("A3 (1eA 0<A T<0 )1", PASS, 0, PARTS),
    ("A3 0<A (1eA T<0 0'hA )1", LOST, 2, SAME),
    ("A3 0<A T<0 rA eA rA (1eA fB T<0 )1 1'pB5!", PASS, 0, SAME),
];
