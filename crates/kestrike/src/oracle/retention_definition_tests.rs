//! The retention check held against its [definition](super::retention_definition):
//! over named histories with the word that is due, over every history one edit
//! away from one of them, and over every short history.
//!
//! The two give one verdict on each of them. Where both fail a history by a rule of
//! a retained set they name one rule and one row. The check asks the key model ahead
//! of the retained sets, so on some histories that both fail it names another row,
//! and the count of those is registered. A change of either judge that moves a count
//! shows here. One that names a third row on a history of that count may move none.
//!
//! The account of [preservation](super::preservation) reads from the same orders which
//! captures are members. It is held to the definition too, over the same histories where
//! the check passes them: as the rows stand, and as a binding of each entry has them.

use super::action::ActionKind;
use super::checker::{check, check_keeping, in_order};
use super::golden::{A, B, J, K};
use super::history::History;
use super::ids::{KeyId, Label, OpId, Tenure};
use super::obligation::Obligation;
use super::preservation::{NEVER_SERVED, Preserved, preserved};
use super::retention::sparing;
use super::retention_alphabet::{each, each_edit};
use super::retention_definition::{
    COLD_START, COVERED_END, COVERED_HIT, COVERED_RESTORE, EARLY_END, FILL_CURRENT, Fault,
    LATE_PUBLICATION, LIVE_ONLY, LOST, Membership, NO_ORDER, REMOVED_HIT, REVIVED, REVOKED, STALE,
    UNCAPTURED, UNPUBLISHED_HIT, UNRECORDED_CUT, UNSAMPLED, excuses, given_up, is_doubted, judged,
    memberships, of_each_order, was_open,
};
use super::retention_notation::{Act, Step, line, rows, steps, stored};
use super::retention_order::Member;
use super::row::Row;
use super::tenure::ActivationLog;
use super::verdict::{Inconclusive, Verdict, Violation};
use std::collections::HashSet;
use std::panic::catch_unwind;

/// The definition's word on a history of both keys.
fn defined(rows: &[Row]) -> Option<Fault> {
    judged(rows, &[K, J])
}

/// The check's failure of `history`, if it has one, or the reason where its rows fit a right
/// run and a wrong one.
fn violation(history: &History) -> Result<Option<Violation>, Inconclusive> {
    match check(history) {
        Verdict::Pass(_) => Ok(None),
        Verdict::Violation(violation) => Ok(Some(violation)),
        Verdict::Inconclusive(reason) if fits_both(reason) => Err(reason),
        Verdict::Inconclusive(reason) => panic!("the check stopped: {reason:?}"),
    }
}

const fn fits_both(reason: Inconclusive) -> bool {
    matches!(
        reason,
        Inconclusive::UnknownExclusion { .. } | Inconclusive::UnplacedSample { .. }
    )
}

/// How the check's words stand against the definition's: how many histories are of
/// each kind. A history on which the check gives the definition's word, text and
/// row, in each storage order is counted in `histories` alone.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Counts {
    histories: usize,
    /// Histories whose rows fit a right run and a wrong one by the definition, and those that
    /// it and the check part on so.
    no_verdict: usize,
    no_verdict_parts: usize,
    /// Histories that the check passes and the definition fails, and the other way
    /// round.
    wrong_passes: usize,
    wrong_failures: usize,
    /// Histories that both fail, the check by another of the rules on a retained
    /// set, by the same one at another row, and by another rule or row of the key
    /// model, which the check asks first.
    other_rule: usize,
    other_row: usize,
    other_key_rule: usize,
    /// Histories that the check passes in one storage order and fails in another,
    /// which count as nothing else, and those that it fails by two rules or at two
    /// rows in two of the orders.
    orders_part: usize,
    orders_differ: usize,
}

/// The rules of a retained set and of a tenure's start. Any other rule that the check names
/// is one of the key model, also where its search of the retained sets names it.
const OF_A_RETAINED_SET: [&str; 7] = [
    LOST,
    STALE,
    LIVE_ONLY,
    UNCAPTURED,
    REVIVED,
    UNRECORDED_CUT,
    COLD_START,
];

impl Counts {
    /// Counts the history of `rows`, stored in each of the four orders, on each of which
    /// the definition has to say one thing.
    fn take(&mut self, rows: &[Row]) {
        self.histories += 1;
        let orders = four_orders(rows);
        let said: Vec<_> = orders.iter().map(violation).collect();
        let open = said.iter().filter(|said| said.is_err()).count();
        let doubted = is_doubted(rows, &[K, J]) && defined(rows).is_none();
        self.no_verdict += usize::from(doubted);
        if doubted || open > 0 {
            let parts = !doubted || open < said.len();
            self.no_verdict_parts += usize::from(parts);
            return;
        }
        let said: Vec<_> = said.into_iter().flatten().collect();
        let failures: Vec<&Violation> = said.iter().flatten().collect();
        if ![0, said.len()].contains(&failures.len()) {
            self.orders_part += 1;
            return;
        }
        self.orders_differ += usize::from(said.iter().any(|word| *word != said[0]));
        let due = defined(rows);
        let word = |fault: Option<Fault>| fault.map(|fault| (fault.text, fault.op, fault.kind));
        for stored in &orders {
            let stored = word(defined(stored.rows()));
            assert_eq!(stored, word(due), "the definition by another storage order");
        }
        let Some(due) = due else {
            self.wrong_failures += usize::from(!failures.is_empty());
            return;
        };
        let kept = |said: &&&Violation| OF_A_RETAINED_SET.contains(&said.rule.text());
        let (sets, model): (Vec<&Violation>, Vec<_>) = failures.iter().partition(kept);
        let text = |said: &&Violation| said.rule.text() != due.text;
        if failures.is_empty() {
            self.wrong_passes += 1;
        } else if sets.iter().any(text) {
            self.other_rule += 1;
        } else if sets.iter().any(|said| said.op != due.op) {
            self.other_row += 1;
        } else if model.iter().any(|said| text(said) || said.op != due.op) {
            self.other_key_rule += 1;
        }
    }
}

/// The rows stored as they were recorded and backward, and both with each lookup
/// and its release the other way round. Recorded, an operation that is open across
/// another has its rows apart: a fill ahead of the other one, its publication behind.
fn four_orders(rows: &[Row]) -> Vec<History> {
    let mut released_first = rows.to_vec();
    for at in 1..rows.len() {
        if rows[at - 1].kind == ActionKind::Lookup && rows[at].op == rows[at - 1].op {
            released_first.swap(at - 1, at);
        }
    }
    ([rows, &released_first].into_iter())
        .flat_map(|rows| [stored(rows), stored(rows.iter().rev())])
        .collect()
}

/// The number of the step, from one, at which `fault`'s operation opened, also
/// where it stayed open across later steps. A publication apart from its fill has a
/// step of its own.
fn step_of(steps: &[Step], fault: Fault) -> usize {
    let breaks = |row: &Row| (row.op, row.kind) == (fault.op, fault.kind);
    let records = |at: &usize| rows(&steps[..*at]).is_some_and(|rows| rows.iter().any(breaks));
    (1..=steps.len()).find(records).unwrap_or(0)
}

/// Holds the definition's word and its row on each of `named`, and the check's to
/// the same one in each storage order. Returns how many of them both fail, the check
/// by another rule or row of the key model.
fn hold(named: &[Named]) -> usize {
    let mut other = 0;
    for &(history, due, at) in named {
        let steps = steps(history);
        assert_eq!(line(&steps), history);
        let rows = rows(&steps).expect(history);
        let fault = defined(&rows);
        let passes = if is_doubted(&rows, &[K, J]) {
            NO_VERDICT
        } else {
            PASS
        };
        let said = fault.map_or((passes, 0), |fault| (fault.text, step_of(&steps, fault)));
        assert_eq!(said, (due, at), "{history}");
        let mut counts = Counts::default();
        counts.take(&rows);
        assert_eq!(
            counts.no_verdict,
            usize::from(due == NO_VERDICT),
            "{history}"
        );
        counts.no_verdict = 0;
        other += counts.other_key_rule;
        counts.other_key_rule = 0;
        let agrees = Counts {
            histories: 1,
            ..Counts::default()
        };
        assert_eq!(counts, agrees, "the check on {history}");
    }
    other
}

#[test]
fn the_definition_gives_each_named_history_the_word_that_is_due() {
    assert_eq!(hold(NAMED), 2);
}

#[test]
fn a_label_acknowledged_behind_its_own_capture_fails_at_the_capture() {
    assert_eq!(hold(&ACKNOWLEDGED_BEHIND_ITS_CAPTURE), 0);
}

#[test]
fn a_mark_of_another_operation_makes_no_history() {
    let marks = [
        ("0<A", "! w @5 @- <9 ~"),
        ("T<0", "? ! w @5 @- <9 ~ +"),
        ("x1", "w @5 <9 +"),
        ("m", "w @- <9 ~ +"),
        ("hA", "? ! w @- <9 ~ +"),
        ("dA", "? ! w @- <9 ~ +"),
        ("eA", "? ! w @5 @- <9 ~ +"),
        ("rA", "? ! w @5 @- <9 ~ +"),
        ("uA", "? ! w @5 @- <9 ~"),
        ("B2", "+"),
    ];
    for (op, marks) in marks {
        let history = format!("A1 0<A T<0 {op}");
        assert!(rows(&steps(&history)).is_some(), "{history}");
        for mark in marks.split(' ') {
            assert!(
                rows(&steps(&format!("{history}{mark}"))).is_none(),
                "{history}{mark}"
            );
        }
    }
    assert!(rows(&steps("A1 0<A 0'T<0")).is_none());
}

#[test]
fn a_mark_that_another_one_overwrites_or_behind_a_closing_token_is_refused() {
    let overwrites = "a mark overwrites another one";
    let refused = [
        ("A1w? 0<A!? A2? 1<A T<1 rA", overwrites),
        ("A1ww", overwrites),
        ("A1??", overwrites),
        ("A1?!", overwrites),
        ("A1~~", overwrites),
        ("0<A++", overwrites),
        ("m@5@5", overwrites),
        ("A1@-@5", overwrites),
        ("A1<5<9", overwrites),
        ("(1x1? )1!", "a mark behind a closing token"),
    ];
    for (history, text) in refused {
        let panic = catch_unwind(|| steps(history)).expect_err(history);
        let said = panic.downcast::<String>().expect(history);
        assert!(said.contains(text), "{history}: {said}");
    }
}

#[test]
fn the_mark_of_a_tenure_ahead_of_a_capture_stands_in_its_row() {
    let history = "A1 0<A T<0 0'1<A";
    let steps = steps(history);
    assert_eq!(line(&steps), history);
    let rows = rows(&steps).expect(history);
    let captures = rows.iter().filter(|row| row.kind == ActionKind::Captured);
    let tenures: Vec<_> = captures.map(|row| row.tenure).collect();
    assert_eq!(tenures, [None, Some(Tenure::INITIAL)]);
}

#[test]
fn an_edit_that_takes_out_an_operation_never_closed_leaves_the_last_step() {
    let mut edits = Vec::new();
    each_edit(&steps("A1 0<A (1x1? T<0"), &mut |edited| {
        edits.push(line(edited));
    });
    assert!(edits.iter().any(|edit| edit == "A1 0<A T<0"), "{edits:?}");
}

#[test]
fn the_check_against_the_definition_one_edit_away_from_each_named_history() {
    let mut counts = Counts::default();
    let mut met = HashSet::new();
    for &(history, ..) in NAMED.iter().chain(&ACKNOWLEDGED_BEHIND_ITS_CAPTURE) {
        let steps = steps(history);
        let whole = rows(&steps);
        each_edit(&steps, &mut |edited| {
            // An edit that changes no row is none, and two edits that give one
            // history count once.
            let edited = rows(edited).filter(|rows| whole.as_ref() != Some(rows));
            if let Some(rows) = edited
                && met.insert(format!("{rows:?}"))
            {
                counts.take(&rows);
            }
        });
    }
    let registered = Counts {
        histories: 8_039,
        no_verdict: 381,
        no_verdict_parts: 0,
        wrong_passes: 0,
        wrong_failures: 0,
        other_rule: 0,
        other_row: 0,
        other_key_rule: 265,
        orders_part: 0,
        orders_differ: 0,
    };
    assert_eq!(counts, registered);
}

#[test]
fn the_check_against_the_definition_over_every_history_of_four_operations() {
    let mut counts = Counts::default();
    each(4, &mut |steps| counts.take(&rows(steps).expect("a script")));
    let registered = Counts {
        histories: 73_468,
        no_verdict: 1_028,
        no_verdict_parts: 0,
        wrong_passes: 0,
        wrong_failures: 0,
        other_rule: 0,
        other_row: 0,
        other_key_rule: 1_950,
        orders_part: 0,
        orders_differ: 0,
    };
    assert_eq!(counts, registered);
}

const PASS: &str = "pass";
/// The rows fit a right run and a wrong one, so neither word is due.
const NO_VERDICT: &str = "no verdict";

/// Histories that pass, where the check says neither: one way to place the samples of no
/// recorded tenure bears each out, and another way does not.
///
/// - The end needs second 6 in the later tenure, and B's attempt came too late there unless
///   second 10 was read in the earlier one. With none of the two and with both it fails.
/// - One sample is asked for in two tenures: the end needs it in the earlier one, and it
///   keeps B's attempt from landing in the later one. So it is where another sample explains
///   the end, and the attempt alone asks for this one.
/// - With none of the two and with both it passes, and with second 10 alone it fails.
const UNDECIDED: [&str; 4] = [
    "(1C3?~@10 T<0 A1<5 C2?~@6 nxA )1 B4?<9 1<B T<1 rB",
    "A1<5 0<A (1C2?~@10 nxA T<0 )1 B3?<9 1<B T<1 rB",
    "A1<5 0<A (1C2?~@10 m@7 nxA T<0 )1 B3?<9 1<B T<1 rB",
    "B1w 0<B T<0 A4?<12 (1m@9 C5?~@10 C6?~@13 A2?<9 nxA )1",
];

#[test]
fn a_history_that_one_place_of_its_samples_bears_out_is_undecided() {
    // Each of the two ends needs the one sample, in a tenure of its own.
    let shared = "A1<5 0<A (1C2?~@10 nxA T<0 B3<5 nxB )1";
    let shared = rows(&steps(shared)).expect(shared);
    for judged in [
        defined(&shared).map(|fault| fault.text),
        violation(&stored(&shared))
            .expect("a word")
            .map(|said| said.rule.text()),
    ] {
        assert_eq!(judged, Some(EARLY_END));
    }
    for history in UNDECIDED {
        let rows = rows(&steps(history)).expect(history);
        assert!(defined(&rows).is_none(), "{history}");
        for stored in four_orders(&rows) {
            let said = check(&stored);
            assert!(
                matches!(
                    said,
                    Verdict::Inconclusive(Inconclusive::UnplacedSample { .. })
                ),
                "{history}: {said:?}"
            );
        }
    }
}

/// B is lost wherever the end read its second, and with seven samples to place as with four.
/// So it is where A was never published, and the end fails. In the last three histories seven
/// samples give more ways to place them than the check reads. Each reading of the seconds that
/// the end asks for proves neither a pass nor a failure. What holds with no way to place them
/// stands all the same: an end that only a sample still open at its answer explains fails, and
/// so does the loss of an attempt that no sample on record keeps from landing. In the second of
/// the three an answered sample explains the end, and the check says neither.
#[test]
fn a_key_with_more_samples_to_place_than_the_check_reads_is_undecided() {
    let never_held = "a removal of a label the key never held";
    let [six, ten] = [" C2?~@6", " C3?~@10"];
    let mixed = six.repeat(3) + &ten.repeat(4);
    let (four, seven, behind) = (ten.repeat(4), ten.repeat(7), six.repeat(6));
    for (history, rule) in [
        (format!("B1 0<B T<0 A1<5{four} nxA"), Some(LOST)),
        (format!("B1 0<B T<0 A1<5{seven} nxA"), Some(LOST)),
        (format!("B1 0<B T<0{ten} nxA"), Some(never_held)),
        (format!("B1 0<B T<0{seven} nxA"), Some(never_held)),
        (
            format!("B1w 0<B (1C3?~@10 T<0 A4?<9{behind} nxA )1"),
            Some(EARLY_END),
        ),
        (format!("T B2<5{mixed} nxB A4?<9 0<A T<0 rA"), None),
        (format!("T A1<5{mixed} nxA B4w? B5?<9 0<B T<0"), Some(LOST)),
    ] {
        let said = check(&stored(&rows(&steps(&history)).expect(&history)));
        let fails = match said {
            Verdict::Violation(said) => Some(said.rule.text()),
            Verdict::Inconclusive(Inconclusive::UnreadPlaces { .. }) => None,
            said => panic!("{history}: {said:?}"),
        };
        assert_eq!(fails, rule, "{history}");
    }
}

/// A history with the rule that it breaks and the step at which the operation that
/// breaks it opened, from one.
type Named = (&'static str, &'static str, usize);

/// Each breaks the recorder's rule: a label is acknowledged behind its own
/// capture, so no order gives both the acknowledgment and the capture a landing.
/// What takes the acknowledged landing out leaves the capture as it is.
const ACKNOWLEDGED_BEHIND_ITS_CAPTURE: [Named; 6] = [
    ("A1? 0<A A2w T<0", LOST, 2),
    ("A1? 0<A A2 eA T<0", LOST, 2),
    ("A1? 0<A x* T<0 A2", LOST, 2),
    ("A1? 0<A x1 B3 A5 T<0 hA", LOST, 2),
    ("A3? 0<A x3 A5 T<0 eA", STALE, 2),
    ("A3? 0<A x3 T<0 A5 eA", STALE, 2),
];

#[rustfmt::skip]
const NAMED: &[Named] = &[
    // The hits, retries and covers that place one landing of A, or of B. A hit shows that the
    // first attempt landed. It does not show that the same copy was there at the capture: the
    // second attempt can have landed behind an eviction that no row records, and then the
    // capture holds that copy, and the omission is its loss.
    ("A1w? hA A2? 0<A T<0", NO_VERDICT, 0),
    ("A1w? hA A2? 0<A T<0 rA", LIVE_ONLY, 6),
    ("A1w? A2? 0<A T<0", LOST, 3),
    ("A1w? A2? 0<A T<0 rA", PASS, 0),
    ("A1? hA A2? 0<A x1 T<0", NO_VERDICT, 0),
    // An earlier capture shows no more than a hit does.
    ("A1? 1<A A2? 0<A x1 T<0", NO_VERDICT, 0),
    ("A1w? 1<A A2? 0<A T<0 m", NO_VERDICT, 0),
    ("A1? A2? 0<A x1? x2? hA T<0", LOST, 3),
    ("B1? hB A2? 0<A B3? T<0", LOST, 4),
    ("A1? 0<A x1? T<0 T<0 x1 A2? hA", COVERED_HIT, 8),
    ("A1? x1 A2? 0<A x2? hA T<0", LOST, 4),
    ("B1<50 fA x1-2? pA2w? nxB 0<A T<0", LOST, 6),
    ("A1w? hA A2? 0<A x1-2 T<0", PASS, 0),
    // An invalidation that another row proves landed, or that takes one of two
    // landings out for certain.
    ("A1w? A2? B3<50 0<A x2-3? nxB T<0 rA", LIVE_ONLY, 8),
    ("A1w? A2? B3<50 0<A x2-3? T<0 rA", PASS, 0),
    ("A1w? A2? 0<A T<0 x2 rA", LIVE_ONLY, 6),
    ("A1w? A2? 0<A T<0 x2 hA", LIVE_ONLY, 6),
    ("A1w? A2? 0<A T<0 rA x2", PASS, 0),
    ("fA (1pA2? (2x* )1 )2 A3w? 0<A T<0 rA", LIVE_ONLY, 9),
    ("(2x* fA (1pA2? )1 )2 A3w? 0<A T<0 rA", PASS, 0),
    ("A1w? A2? 0<A x2? hA T<0", LOST, 3),
    ("A1w? A2? 0<A x2? T<0", PASS, 0),
    ("A1w? A2? 0<A (1hA@6 x2? m@5 )1 T<0", LOST, 3),
    ("A1w? A2? 0<A T<0 (1x2 rA )1", PASS, 0),
    ("(1x* B1? (2A2? )1 )2 hB x2? 0<A T<0", PASS, 0),
    // The publication fails and not the fill, though the two are one operation.
    ("fA x* pA1", REVOKED, 3),
    // Rows that order themselves in a circle: real time has the first sample first,
    // and the clock has the second.
    ("m@2 m@1", NO_ORDER, 1),
    // A sample that fits one tenure's clock alone.
    ("A1w? 0<A fA (1pA2?~@5 T<0 )1 0'm@3", PASS, 0),
    ("A1w? 0<A fA (1pA2?~@5 T<0 0'm@3 )1", PASS, 0),
    ("A1w? 0<A fA (1pA2?~@5 T<0 )1 0'm@3 rA", LIVE_ONLY, 8),
    ("A1w? A2? 0<A m@5 (1B3?~@1 T<0 )1", LOST, 3),
    ("A1? 0<A m@5 (1B3?~@1 T<0 )1", LOST, 2),
    ("A3? 0<A (1hA@9 x3-5? (2A5?~@5 )1 T<0 )2 m@3", LOST, 2),
    // The other key's sample has the first invalidation ahead of the plain attempt and the
    // witnessed one past its deadline. So the plain one landed, and the last invalidation
    // may have covered it. The account's word on it stands in `retention_order_tests`.
    (
        "(1x* (2A2?@7 )1 C1?@5 )2 A3w?<5 0<A x2? T<0",
        PASS,
        0,
    ),
    // A use of a live-only entry beside an attempt of the activated tenure, which
    // the capture refuses.
    ("A1w? 0<A T<0 A2?<5 hA@7", LIVE_ONLY, 5),
    ("A1w? 0<A T<0 (1hA@1 A2?@5 )1", LIVE_ONLY, 4),
    ("A1w? 0<A T<0 A2? x2 hA", LIVE_ONLY, 6),
    ("A1w? 0<A T<0 A2? hA", LIVE_ONLY, 5),
    // The same with an entry of the other key in the cut, so that no capture refuses the
    // attempt. Its deadline, its sample and its cover bar it from the hit, one in each, and
    // in the control nothing does.
    ("A1w? C3 0<C T<0 rC A2?<5 hA@7", LIVE_ONLY, 7),
    ("A1w? C3 0<C T<0 rC (1hA@1 A2?@5 )1", LIVE_ONLY, 6),
    ("A1w? C3 0<C T<0 rC A2? x2 hA", LIVE_ONLY, 8),
    ("A1w? C3 0<C T<0 rC A2? hA", PASS, 0),
    ("A1w? 0<A hA T<0 A2? hA", LIVE_ONLY, 6),
    ("A1w? 0<A eA T<0 A2? hA", LIVE_ONLY, 6),
    ("A1w?<5 0<A dA@9 T<0 A2? hA", LIVE_ONLY, 6),
    ("A1w? 0<A ngA T<0 A2? hA", LIVE_ONLY, 6),
    ("A1w? 0<A T<0 A2? hA hA", LIVE_ONLY, 5),
    ("A1w? B2w? 0<A 0<B T<0 A3?<50 B4?<50 x3-4? nxB hA", LIVE_ONLY, 9),
    ("A1w? B2w? 0<A 0<B T<0 A3?<50 B4?<50 x3-4? hA", LIVE_ONLY, 9),
    // A cover that the end of B tells of takes the retry of A with it, so the hit is of the
    // live-only entry. With no cover the end is one of B itself, which is live-only too. With
    // a cover of B alone, or with no end of B, the retry stands behind A's own capture, which
    // leaves the captured landing to its witness.
    ("A1w? B2w? 0<A 0<B T<0 A3? x2-3? nxB hA", LIVE_ONLY, 9),
    ("A1w? B2w? 0<A 0<B T<0 A3? x2-3 nxB hA", LIVE_ONLY, 9),
    ("A1w? B2w? 0<A 0<B T<0 A3? nxB hA", LIVE_ONLY, 7),
    ("A1w? B2w? 0<A 0<B T<0 A3? x2? nxB hA", LIVE_ONLY, 9),
    ("A1w? B2w? 0<A 0<B T<0 A3? x2-3? hA", LIVE_ONLY, 8),
    // An end of a live-only entry, as a use of it or as its refusal.
    ("A1w? 0<A T<0 dA@9", LIVE_ONLY, 4),
    ("A1w? 0<A T<0 eA", PASS, 0),
    ("A1w? C2 0<A 0<C T<0 eA rC", PASS, 0),
    ("A1w? C2 0<A 0<C T<0 rC eA", LIVE_ONLY, 7),
    ("A1w C2 0<A 0<C T<0 rC eA", LIVE_ONLY, 7),
    ("A1w 0<A T<0 eA", PASS, 0),
    ("A1w C2 0<A 0<C T<0 rC ncA", LIVE_ONLY, 7),
    ("A1w C2 0<A 0<C T<0 rC ngA", LIVE_ONLY, 7),
    ("A1w C2 0<A 0<C T<0 eA rC ncA", PASS, 0),
    ("A1w 0<A T<0 fB (1neA nxA )1", LIVE_ONLY, 6),
    ("A1w 0<A T<0 (1neA nxA )1", PASS, 0),
    ("A1w C3 0<A 0<C T<0 rC (1x1-2 nxA B2 hB )1", LIVE_ONLY, 8),
    ("A1w C3 0<A 0<C T<0 rC (1x1-2 nxA B2 )1", PASS, 0),
    ("A1w C2 0<A 0<C T<0 fB (1eA rC pB3 )1", LIVE_ONLY, 7),
    ("A1w C2 0<A 0<C T<0 (1eA rC B3 )1", PASS, 0),
    ("A1w C2 0<A 0<C T<0 (1eA rC )1", PASS, 0),
    ("A1 C2 0<A 0<C T<0 (1neA rC )1", LOST, 3),
    // Each key has a legal order of its own, and the restore of C stands at two
    // places in them.
    ("A1w C2 0<A 0<C T<0 eC (1rC hC eA )1", PASS, 0),
    // An attempt invoked behind the capture, or held behind it by a sample.
    ("A1? 0<A x1 T<0 A2? m", PASS, 0),
    ("A1? 0<A T<0 A2? m", LOST, 2),
    ("A1? 0<A x1 T<0 rA A2?", COVERED_RESTORE, 5),
    ("A1w? 0<A A2? T<0", PASS, 0),
    ("A1w? 0<A A2? T<0 rA", LIVE_ONLY, 5),
    ("A1w? 0<A A2 T<0", LOST, 2),
    ("B2? 0<B A1w? (1A3?@5 0<A m@3 )1 T<0 rB rA hB hA", LIVE_ONLY, 10),
    ("A1w? (1A3?@5 0<A m@3 )1 T<0 rA hA", LIVE_ONLY, 7),
    ("A1w? (1A3?@5 0<A m@3 )1 T<0", PASS, 0),
    ("A1w? (1A3?@5 0<A m@5 )1 T<0 rA hA", PASS, 0),
    // A capture into a cut that no activation names bars the attempt too. With a
    // label of its own the second upload is a legal run.
    ("A1w? (1A3?@5 0<A m@3 )1 1<A T<1 rA", LIVE_ONLY, 8),
    ("A1w? (1B3?@5 0<A m@3 )1 1<B T<1 rB", PASS, 0),
    ("A1 B2w? 0<B T<0 B3? 1<B T<1", NO_VERDICT, 0),
    // A capture that timed out recorded no event: it is none and bars nothing.
    ("A1w? 0<A? A2? 1<A T<1 rA", PASS, 0),
    // The capture bars the attempt that would explain the expiry.
    ("A1w?<5 0<A T<0 A2?<5 dA@9 uA", LIVE_ONLY, 5),
    // One landing for a label in a whole history, also behind its removal. The
    // same history with a label of its own for the second upload is a legal run.
    ("A3w? eA A5? 0<A uA T<0 jA", LIVE_ONLY, 7),
    ("A3w? eA A5? 0<A T<0 rA eA rA (1eA T<0 )1", LIVE_ONLY, 6),
    ("A3w? eA B5? 0<B uB T<0 jB", PASS, 0),
    ("A3w? eA B5? 0<B T<0 rB eB rB (1eB T<0 )1", NO_VERDICT, 0),
    ("A3w? x* A5? 0<A T<0 rA", PASS, 0),
    // Two labels of one key: a use of one beside the omission of the other.
    ("B1? hB A2w? A3? 0<A B4? T<0", LOST, 5),
    ("A3? B2w? 0<A 0<B T<0 B4? hB", LIVE_ONLY, 7),
    ("B2w? A3? 0<A 0<B T<0 B4? x3-4? hB", LIVE_ONLY, 8),
    ("B2w? A3? B4w? 0<A 0<B T<0 x2? nxB", LIVE_ONLY, 8),
    ("B2w? A3? B4w? 0<A 0<B T<0 x2? dB@9", LIVE_ONLY, 8),
    ("A3? B2w? 0<A 0<B T<0 hB", LIVE_ONLY, 6),
    ("A3? B2w? 0<A 0<B T<0 rA B4? hB", LIVE_ONLY, 8),
    ("A3? B2w? 0<A 0<B T<0 B4?", PASS, 0),
    ("B2w? A3? 0<A 0<B T<0 B4? x3? hB", LIVE_ONLY, 8),
    ("(1A1 (2B2 )1 )2 0<A 0<B T<0", LOST, 6),
    ("(1A1 (2B2 )1 )2 0<A 0<B x* T<0", PASS, 0),
    ("B8? A1? 0<A 0<B B9? T<0", LOST, 3),
    ("B8? A1? hB 0<A B9? T<0", LOST, 4),
    ("B8? A1? (1B9? 0<A 0<B )1 T<0", LOST, 5),
    ("B8? A1? B9? 0<A 0<B T<0 rB hB", PASS, 0),
    ("B8? A1? B9? 0<A 0<B T<0 hB", LOST, 5),
    ("B8? A1? B9? 0<A T<0", PASS, 0),
    ("A1? A3? 0<A x1 T<0", LOST, 3),
    ("A1? A3? 0<A x3 T<0", LOST, 3),
    ("A1? A3 0<A x1 T<0", LOST, 3),
    ("A1? 0<A x1 T<0", PASS, 0),
    ("A1? B2w 0<A T<0 rA hB", LIVE_ONLY, 6),
    ("A1? B2w 0<A 0<B T<0 rA hB", LIVE_ONLY, 7),
    ("A1? B2 0<A T<0 rA hB", PASS, 0),
    ("A1? B2w 0<A T<0 rA B3? hB", LIVE_ONLY, 7),
    // A cover in the activated tenure takes the entry out where that tenure restores nothing,
    // also behind a hit of it. The hit shows that the load held the entry, so nothing was
    // lost, and the restore that no row records is owed by nobody.
    ("A1 0<A (11'x1 T<0 hA )1", PASS, 0),
    // A restore, a use or an end behind a cover of the captured landing.
    ("A1? 0<A T<0 x1 A2? rA", COVERED_RESTORE, 6),
    ("A1? 0<A T<0 x* A2? rA", COVERED_RESTORE, 6),
    ("A1? 0<A T<0 x1 A2 rA", UNCAPTURED, 6),
    ("A1? 0<A T<0 x1 rA", COVERED_RESTORE, 5),
    ("A1? 0<A T<0 rA x* A2?", PASS, 0),
    ("A1? 0<A T<0 x*? A2? rA", PASS, 0),
    ("A1? A5? 0<A T<0 x1 A2? rA", PASS, 0),
    ("A1? 0<A A5? x1 T<0 rA", COVERED_RESTORE, 6),
    ("A1? 0<A A5? T<0 x1 rA", COVERED_RESTORE, 6),
    ("A1? 0<A T<0 x1 A5? T<0 rA", COVERED_RESTORE, 7),
    ("A1? 0<A x1 B3 A5? T<0 hA", COVERED_HIT, 7),
    ("A1? 0<A B3 A5? x1 T<0 hA", COVERED_HIT, 7),
    ("A1? 0<A x1 uA A5? T<0 hA", COVERED_HIT, 7),
    ("A1? 0<A x1 B3 A5? T<0 hA x*", COVERED_HIT, 7),
    ("A1? 0<A T<0 x1 B3 A5? T<0 hA", COVERED_HIT, 8),
    ("A1? 0<A x1 A5? T<0 hA", COVERED_HIT, 6),
    ("A3? 0<A A5? x3? T<0 eA", STALE, 2),
    ("A3? 0<A A5? x3 T<0 eA", COVERED_END, 6),
    ("A3? 0<A A5w? x3? T<0 eA", STALE, 2),
    ("A3? 0<A A5w? x3 T<0 eA", COVERED_END, 6),
    ("A3? 0<A T<0 A5? x3? T<0 eA", LOST, 2),
    ("A1? 0<A x1 A5 T<0 rA", PASS, 0),
    ("A1? 0<A A2w T<0 rA", LIVE_ONLY, 5),
    ("A3? 0<A x3? A5? T<0 eA", STALE, 2),
    ("A3? 0<A x3 A5? T<0 eA", COVERED_END, 6),
    ("A3? 0<A x3? T<0 A5? eA", STALE, 2),
    ("A3? 0<A x3 T<0 A5? eA", COVERED_END, 6),
    ("A3? 0<A (1x* A5? )1 T<0 eA", COVERED_END, 7),
    ("A3? 0<A x3-5? A7? T<0 eA", STALE, 2),
    ("A3? 0<A (1hA x3? )1 A5? T<0 eA", STALE, 2),
    ("A3? 0<A (1x3? hA )1 A5? T<0 eA", STALE, 2),
    ("A3? 0<A x3? A5? T<0 x5 eA", STALE, 2),
    ("A3? 0<A A5w? A7? x7 x3-5? T<0 eA", STALE, 2),
    ("A3? 0<A x3? A5? T<0 eA x5", STALE, 2),
    ("A3? C1 0<A 0<C x3 A5w? T<0 fB (1eA rC pB6! )1", COVERED_END, 9),
    ("A3? C1 0<A 0<C x3 A5? T<0 fB (1eA rC pB6! )1", COVERED_END, 9),
    ("A3? C1 0<A 0<C x3 A5w? T<0 rC eA", COVERED_END, 9),
    ("A3? C1 0<A 0<C x3 A5w? T<0 (1eA rC )1", COVERED_END, 8),
    // Two takeovers, and one, whose rows need one joint order.
    ("A3? 0<A T<0 A5? x3-4? rA B4? 1<A 1<B T<1 nxB", LOST, 9),
    ("A3? 0<A T<0 A5? x3-4? rA B4? 1<A 1<B T<1", LOST, 9),
    ("A3? 0<A T<0 x3-4? rA B4? 1<A 1<B T<1 nxB", LOST, 8),
    ("A3? 0<A T<0 A5? x3-4? rA B4? 1<A 1<B eB T<1 nxB", PASS, 0),
    ("A3? 0<A T<0 B2w? B4? x3-4? 1<B T<1 rB", LIVE_ONLY, 9),
    ("A3? 0<A T<0 B4? x3-4? 1<B T<1 rB", LOST, 2),
    ("A3? B2? 0<A 0<B T<0 A5? x2-3? rA T<0 nxB", LOST, 4),
    // The cover takes B's landing out ahead of its capture, and a capture proves a
    // landing and no more. B's end then only reports.
    ("A3? 0<A T<0 A5? x3-4? B4w? 1<A 1<B T<1 nxB", PASS, 0),
    ("A3? B2? 0<A 0<B T<0 A5? x2-3? nxB T<0 rA", LOST, 4),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB T<0 rB eA", COVERED_END, 11),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB eA", COVERED_END, 9),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 eA rB T<0 rB eA", COVERED_END, 8),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB eA T<0 rB eA", COVERED_END, 9),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB T<0 eA rB", COVERED_END, 10),
    ("B1 A3? 0<A 0<B x3 A5w? T<0 rB T<0 eA", COVERED_END, 10),
    ("A3? 0<A x3? A5w? T<0 A7? hA", LOST, 2),
    ("A3? 0<A x3? T<0 A7? hA", LOST, 2),
    ("A3? 0<A x3? A5w? T<0 A7? 1<A T<1 rA", LOST, 2),
    ("A3? 0<A x3? A5w? T<0 A7w? hA", LOST, 2),
    ("A3? 0<A x3? A7? x7? T<0 hA", LOST, 2),
    ("A3? 0<A x3 A5w? hA T<0", COVERED_HIT, 5),
    ("A3? 0<A x3 A5w? hA T<0 eA", COVERED_HIT, 5),
    ("(1x* A3? fA 0<A pA7? )1 T<0 hA", LOST, 4),
    ("A3? 0<A x3? A7? (1eA T<0 )1", NO_VERDICT, 0),
    ("A3? 0<A x3 A5w? T<0 A7? hA", COVERED_HIT, 7),
    ("A3? 0<A x3 A5w? T<0 A7? 1<A T<1 rA", COVERED_RESTORE, 9),
    ("A3? 0<A x3? A5w? T<0 hA", LOST, 2),
    ("A3? 0<A x3 A5w? T<0 1<A T<1 rA", COVERED_RESTORE, 8),
    ("A3? 0<A x3 A5w? T<0 T<0 hA", COVERED_HIT, 7),
    // The rows of an attempt behind a removal of its own label fit two runs. In one it did
    // nothing, the capture holds the first landing, and the omission is right. In the other it
    // landed, the capture holds that, and the omission is a loss. The first two twins are those
    // runs: with no second attempt, and with a second label. A first attempt that was
    // acknowledged refuses the second one, and a capture ahead of it holds the first landing
    // alone. So it is where the second attempt stands in no tenure below the loss. With a hit in
    // place of the removal nobody can tell.
    ("A1? 0<A x1 A2? T<0", PASS, 0),
    // With a binding the entry is a member whichever attempt gave it, and the omission fails.
    ("A1? 0<A x1 A2? bA T<0", LOST, 2),
    ("A1? 0<A bA x1 T<0 A2w? m", LOST, 2),
    ("A1? hA 0<A x1 A2? bA T<0", LOST, 3),
    ("A1? 0<A x1 A2? x2 bA T<0", PASS, 0),
    // The tenure answered on the key ahead of the cover, so that is no reason that it had left A
    // out. In the twins the cover can lie ahead of the answer. With one attempt the older rule
    // stands.
    ("A1? 0<A T<0 m x1 A2?", LOST, 2),
    ("A1? 0<A T<0 m A2? x1", LOST, 2),
    ("A1? 0<A A2? T<0 m x1", LOST, 2),
    ("A1? 0<A T<0 m eA x1 A2?", STALE, 2),
    ("A1? 0<A T<0 A2? m x1?", LOST, 2),
    ("A1? 0<A T<0 m A2? x1?", LOST, 2),
    ("A1? 0<A A2? T<0 m x1?", LOST, 2),
    ("A3? 0<A T<0 A7? m x3?", LOST, 2),
    ("A1? 0<A T<0 A2? hA x1", LOST, 2),
    ("A1? 0<A T<0 (1m@1 m@2 x1 )1 A2?", LOST, 2),
    ("A1? 0<A T<0 x1 m A2?", PASS, 0),
    ("A1? 0<A T<0 (1m x1 )1 A2?", PASS, 0),
    ("A1 0<A T<0 m x1", PASS, 0),
    ("A3? hA x3 A5? 0<A T<0", NO_VERDICT, 0),
    ("A3? hA x3 0<A T<0", PASS, 0),
    ("A3? hA x3 B5? 0<B T<0", LOST, 5),
    ("A3 hA x3 A5? 0<A T<0", PASS, 0),
    ("A3? 0<A x3 A5? T<0", PASS, 0),
    ("A3? hA A5? 0<A x3 T<0", NO_VERDICT, 0),
    // The same where the tenure left a live-only entry out.
    ("A1w? 0<A T<0 A2? 1<A T<1", NO_VERDICT, 0),
    ("A1w? 0<A T<0 1<A T<1", PASS, 0),
    ("A1w? 0<A T<0 B2? 1<B T<1", LOST, 5),
    // A label that is attempted again behind its own landing.
    ("A3? hA B4 A5? 0<A T<0", NO_VERDICT, 0),
    ("A3w B4 A5? 0<A T<0 rA", LIVE_ONLY, 6),
    ("A3w B4 A5? 0<A T<0 hA", LIVE_ONLY, 6),
    ("A3? hA B4? A5? 0<A T<0", NO_VERDICT, 0),
    ("B1 A2 0<A B3? T<0", LOST, 3),
    ("A3w? eA A5? 0<A C1w? eC C2? 0<C T<0 rA rC", LIVE_ONLY, 10),
    ("C1 2<C A3? 0<A T<0 rA eA A5? 1<A B6 T<1", PASS, 0),
    ("A2w? hA A3? x3 A5? 0<A T<0", NO_VERDICT, 0),
    ("A3 0<A T<0 A5? eA A7? 1<A x3-5 T<1", PASS, 0),
    ("A3? 0<A T<0 rA eA A5? 1<A x3 T<1", NO_VERDICT, 0),
    ("A3? 0<A T<0 rA eA A5? 1<A x3 T<1 nxA", NO_VERDICT, 0),
    ("A3? 0<A T<0 rA eA A5? x5? 1<A x3 T<1", PASS, 0),
    ("A3? 0<A T<0 rA eA A5? 1<A x3-5 T<1", PASS, 0),
    ("A3w? hA 0<A T<0 A5? 1<A T<1 rA", LIVE_ONLY, 8),
    ("(1x3 A3? hA )1 A5? 0<A T<0", NO_VERDICT, 0),
    ("(1x3? A3? hA )1 A5? 0<A T<0", NO_VERDICT, 0),
    ("(1x* A3? hA )1 A5? 0<A T<0", NO_VERDICT, 0),
    ("A3? eA A5? 0<A x3 x5? T<0", PASS, 0),
    ("A3 C1 0<C T<0 rC rA eA A5? T<0 rC", UNCAPTURED, 6),
    ("A3? 0<A eA A5? T<0 rA T<0 rA", PASS, 0),
    ("A1? hA A2? B3? 0<B T<0 rB", PASS, 0),
    ("x3-7? A3w? eA A5? 0<A T<0", NO_VERDICT, 0),
    ("A3w? x3-7? eA A5? 0<A T<0", NO_VERDICT, 0),
    ("x3-7? A3? eA A5? 0<A x3 T<0", NO_VERDICT, 0),
    ("x3-7? A3w? hA x3 A5? 0<A T<0", NO_VERDICT, 0),
    ("A3w? (1x3-7? eA )1 A5? 0<A T<0", PASS, 0),
    ("A3w? eA x5? A5? 0<A T<0", PASS, 0),
    ("(1A3 eA A5?@4 0<A B4@5 )1 0<B x3-4? T<0 rA", LOST, 7),
    // The place of an end against the capture, the activation, a restore and a
    // current fill. A visibility end of any cause takes the entry out of the cut.
    ("A1 0<A neA T<0", PASS, 0),
    ("A1<5 0<A dA@9 T<0", PASS, 0),
    ("A1 0<A ngA T<0", PASS, 0),
    ("A1 0<A ncA T<0", PASS, 0),
    ("A1 0<A ngA T<0 rA T<0", LOST, 2),
    ("A1 eA 0<A T<0", LOST, 3),
    // A cover ahead of its version's publication, a collision ahead of the takeover,
    // damage ahead of the cut and a restore of a label that the cut lacks.
    ("x1 A1 0<A T<0", PASS, 0),
    ("A1 x3 B3 0<B T<0", PASS, 0),
    ("A1w? jA A2? 0<A T<0", NO_VERDICT, 0),
    ("A1 uA 0<A T<0", LOST, 3),
    ("A1 B2 0<B T<0 rB rA", UNCAPTURED, 6),
    // Each capture row is an obligation of its own, through an end and through
    // damage of the units that it names.
    ("A1 0<A eA 0<A T<0", LOST, 4),
    ("A1 0<A 0<A eA T<0", PASS, 0),
    ("A1 0<A 0<A T<0", LOST, 2),
    ("A1 0<A uA 0<A T<0", LOST, 4),
    ("A1 0<A 0<A uA T<0", PASS, 0),
    ("A1 0<A 0<A+ uA T<0", LOST, 3),
    // A reply that refuses the lookup closes the time for damage, and no reply
    // leaves it open.
    ("A1 0<A T<0 m! qA", LOST, 2),
    ("A1 0<A T<0 m? qA", PASS, 0),
    // A miss that read second 1 looked ahead of the other key's publication, which read
    // second 2 and was answered ahead of the damage. Equal seconds order nothing, and the
    // earlier tenure has a clock of its own.
    ("A1 0<A T<0 (1m@1 C3@2 qA )1", LOST, 2),
    ("A1 0<A T<0 (1m@1 C3@1 qA )1", PASS, 0),
    ("A1 0<A T<0 (1m@1 0'C3@2 qA )1", PASS, 0),
    // A clock that read unavailable: no publication and no unanswered invalidation
    // takes hold by it.
    ("A1@-<10 hA", UNSAMPLED, 1),
    ("A1w? A2?@- 0<A T<0", PASS, 0),
    ("A1 0<A x1?@- T<0", LOST, 2),
    ("A1 0<A x1@- T<0", PASS, 0),
    // A restore retires the damage ahead of it on the row units that it can have
    // read, where each of them, were it the one read, leaves a capture that nothing
    // excuses. Damage of a payload unit stays, and so does that of a row unit that
    // only a capture behind the restoring tenure's activation names.
    ("A1 0<A qA T<0 rA T<0", LOST, 2),
    ("A1 0<A uA T<0 rA T<0", PASS, 0),
    ("A1 0<A T<0 (1rA qA )1 T<0", PASS, 0),
    ("A1 0<A T<0 qA rA T<0", LOST, 2),
    // A restore that is open across the later activation retires nothing for it. Each
    // stands with the same restore answered ahead of that activation.
    ("A1 0<A T<0 qA (1rA T<0 )1", PASS, 0),
    ("A1 0<A T<0 qA (1rA m )1 T<0", LOST, 2),
    ("A1 0<A qA T<0 (1rA T<0 )1", PASS, 0),
    ("A1 0<A qA T<0 (1rA m )1 T<0", LOST, 2),
    ("A1 0<A qA T<0 rA T<0 m qA", LOST, 2),
    ("A1 0<A 0<A+ qA qA+ T<0 rA T<0", LOST, 2),
    ("A1 0<A 0<A+ qA T<0 rA qA+ T<0", PASS, 0),
    ("A1 0<A uA T<0 0<A+ qA+ rA T<0", PASS, 0),
    ("A1 0<A uA T<0 0<A+ qA+ 0<A rA T<0", LOST, 7),
    // A unit whose captures all stay excused leaves a doubt: the restore may have read
    // that one, and then it says nothing of the other.
    ("A1 0<A uA 0<A+ T<0 qA+ rA T<0", PASS, 0),
    ("A1 0<A 0<A+ T<0 qA+ rA uA T<0", PASS, 0),
    // A capture that a cover took out is owed no longer, so it says nothing of the unit that
    // the restore read. The first capture stands ahead of its label's landing, and no cover
    // takes that one out. Without the cover both are owed, and the restore read one of them
    // whole behind the damage.
    ("0<A A1 0<A+ qA qA+ T<0 rA x1 T<0", PASS, 0),
    ("0<A A1 0<A+ qA qA+ T<0 rA T<0", LOST, 1),
    // The restore undid the eviction, so the later activation is held to both captures.
    ("A1 0<A eA 0<A+ qA+ T<0 rA qA T<0", PASS, 0),
    ("A1 0<A eA 0<A+ qA+ T<0 rA T<0", LOST, 2),
    // An earlier tenure's restore stands ahead of a later tenure's eviction, also where
    // it answered behind that one. So the eviction ended the first two captures for good,
    // and the restore may have read the row unit that the last capture does not name. It may
    // have read the one that it names as well, whole and behind the damage, and then nothing
    // excuses the loss. The twins are those two runs: the first has the cut on the other unit
    // where the restore read it, and the second has one row unit.
    ("A1 0<A 0<A+ 1<A+ T<0 T<1 eA 0<A+ qA+ 1'rA T<0", NO_VERDICT, 0),
    ("A1 0<A 1<A+ T<0 T<1 eA 0<A+ qA+ 1'rA T<0", PASS, 0),
    ("A1 0<A 1<A T<0 T<1 eA 0<A qA 1'rA T<0", LOST, 7),
    // So it is where a refusal names the block of the first capture alone.
    ("A1 0<A J 0<A+ qA+ T<0 rA T<0 L0", NO_VERDICT, 0),
    // One capture of a unit that nothing excuses is enough, wherever it stands.
    ("A1 0<A uA 0<A qA T<0 rA T<0", LOST, 4),
    ("A1 0<A uA T<0 0<A qA rA T<0", LOST, 5),
    ("A1 0<A 0<A+ qA+ T<0 rA qA 0<A T<0", LOST, 3),
    // The restore has to name the judged cut: the one from cut 1 retires nothing of
    // cut 0.
    ("A1 0<A qA 1<A T<1 rA T<0", PASS, 0),
    ("A3 (1eA fB 0<A )1 pB5! T<0", LOST, 4),
    ("A3 (1eA fB 0<A pB5! )1 T<0", PASS, 0),
    ("A1 eA (1neA 0<A )1 T<0", LOST, 4),
    ("A1 0<A eA (1neA T<0 rA )1 T<0", LOST, 2),
    ("A1? eA A3?<5 0<A nxA T<0", LOST, 4),
    ("A1 0<A T<0 rA (1ngA rA )1 hA T<0", LOST, 2),
    ("A1 0<A T<0 rA eA (1rA hA ngA )1 T<0", NO_VERDICT, 0),
    ("A1 0<A eA T<0 rA T<0", LOST, 2),
    // A notice behind an eviction and a restore can tell of the copy that was evicted. Then
    // nothing took the restored one out, and the next load lost it. With no notice it did.
    ("A1 0<A T<0 rA eA rA 1<A ngA T<1", NO_VERDICT, 0),
    ("A1 0<A T<0 rA eA rA 1<A ngA T<1 m", NO_VERDICT, 0),
    ("A1 0<A T<0 rA eA rA 1<A T<1", LOST, 7),
    ("A1 0<A T<0 rA eA rA neA T<0", NO_VERDICT, 0),
    ("A3 0<A T<0 rA eA rA (1eA T<0 )1", NO_VERDICT, 0),
    ("A3 0<A T<0 rA (1eA T<0 )1", NO_VERDICT, 0),
    ("A3 (1eA 0<A T<0 )1", NO_VERDICT, 0),
    ("A3 0<A (1eA T<0 0'hA )1", LOST, 2),
    ("A3 0<A T<0 rA eA rA (1eA fB T<0 )1 1'pB5!", PASS, 0),
    // An end by expiry reads no second that its order has yet to reach. In the first three
    // the one sample past the deadline stands behind the activation, so an end that read it
    // does too. In the twins the sample stands ahead of the activation. There the end can have
    // taken hold on either side of it, as an eviction that is open across it can, so one order
    // loses the entry and one does not. With the sample beside the end alone it is out.
    ("A1<5 0<A (1nxA T<0 0'm@9 )1", LOST, 2),
    ("A1<5 0<A (1nxA T<0 0'm@1 0'm@9 )1", LOST, 2),
    ("A1<5 0<A (1nxA T<0 0'C3@9 )1", LOST, 2),
    ("A1<5 0<A (1nxA 0'm@9 T<0 )1", NO_VERDICT, 0),
    ("A1<5 0<A (1nxA 0'C3@9 T<0 )1", NO_VERDICT, 0),
    ("A1<5 0<A (1nxA m@9 )1 T<0", PASS, 0),
    ("A1<5 0<A (1nxA nxA m@9 )1", EARLY_END, 4),
    // The other key's sample: one that is open beside an end, and one that alone orders a
    // row against the capture or the restore that it is open across. The first fits two runs:
    // the end read the deadline's second from the same clock, or came a moment ahead of it.
    // Where the sample is answered ahead of the end's own answer, it bears the second out.
    ("A1<5 0<A (1C3@9 nxA )1 T<0", NO_VERDICT, 0),
    ("A1<5 0<A (1nxA C3@9 )1 T<0", PASS, 0),
    ("A1<5 0<A C3@9 nxA T<0", PASS, 0),
    ("A1<5 0<A nxA C3@9 T<0", EARLY_END, 3),
    // The end is answered ahead of the later hit of second 1, and that one comes ahead of the
    // hit of second 9. So the end stands ahead of second 9 and has not read it. Without the
    // later hit it can have, and need not.
    ("A1<5 C2 0<A (1hC@9 nxA hC@1 )1 T<0", EARLY_END, 5),
    ("A1<5 C2 0<A (1hC@9 nxA )1 T<0", NO_VERDICT, 0),
    // What the end read of the other key's sample holds for each row behind the end, and a
    // sample answered ahead of an attempt whose tenure no row records for that attempt.
    ("A1<5 0<A (1C3@9 nxA B2<5 )1 T<0", LATE_PUBLICATION, 5),
    ("A1<5 0<A (1C3@9 nxA B2<10 )1 T<0", NO_VERDICT, 0),
    ("B1 0<B fA (1hA@1 C3@9 pA2?~ )1", UNPUBLISHED_HIT, 4),
    ("B1 0<B fA (1hA@1 C3@1 pA2?~ )1", PASS, 0),
    ("A1<5 (1dA@9 C3@10 0<A )1 T<0", LOST, 4),
    ("A1<5 (1eA C3@10 0<A )1 T<0", PASS, 0),
    ("A1 0<A T<0 eA (1hA C3@9 rA )1", REMOVED_HIT, 5),
    ("A1<5 0<A T<0 nxA (1hA C3@9 rA )1", REMOVED_HIT, 5),
    // Attempts whose samples each stand in the tenure that their rows record. The same rows
    // with no tenure on record are those of `UNDECIDED`, and the last two tell what the
    // fourth of those rests on: with second 10 alone the second attempt came too late, and
    // with second 13 beside it the first one had expired.
    (
        "(1C3?@10 T<0 A1<5 C2?@6 nxA )1 B4?<9 1<B T<1 rB",
        PASS,
        0,
    ),
    ("A1<5 0<A (1C2?@10 nxA T<0 )1 B3?<9 1<B T<1 rB", NO_VERDICT, 0),
    // A key with no end by expiry needs the sample nowhere, so it can have been read in the
    // earlier tenure.
    ("A1w 0<A (1C2?~@10 T<0 )1 B3?<9 1<B T<1 rB", PASS, 0),
    (
        "B1w 0<B T<0 A4?<12 (1m@9 C5?@10 A2?<9 nxA )1",
        EARLY_END,
        8,
    ),
    (
        "B1w 0<B T<0 A4?<12 (1m@9 C5?@10 C6?@13 A2?<9 nxA )1",
        PASS,
        0,
    ),
    // A counted drop, and one that does not count since the tenure used its cut. A later
    // start from the cut fails, and one from no cut stands until the next capture.
    ("A1 0<A T<0 D0", PASS, 0),
    ("A1 0<A T<0 D0 hA", LOST, 2),
    ("A1 C2 0<A 0<C T<0 rC D0", LOST, 3),
    ("A1 0<A T<0 D0 T", PASS, 0),
    ("A1 0<A T<0 D0 T<0", UNRECORDED_CUT, 5),
    ("A1 0<A T", COLD_START, 3),
    ("A1 0<A T<0 D0 1<A T", COLD_START, 6),
    // Above the drop a hit needs a landing there or a restore that holds the label from
    // behind it. An end or an expired lookup needs none.
    ("A1 0<A T<0 D0 T hA", REVIVED, 6),
    ("A1 0<A T<0 D0 T eA", PASS, 0),
    ("A1<5 0<A T<0 D0 T oA@9", PASS, 0),
    ("A1? 0<A T<0 D0 T A2? hA", PASS, 0),
    // The second attempt explains the hit where the end can have read its deadline's second,
    // from a sample of the other key that is answered inside it, and may where the sample is
    // still open at the end's answer. One
    // second less explains nothing, and neither does a sample that begins behind the end.
    ("A1?<1 0<A T<0 D0 T A2?<3 hA@1 (1nxA (2C3@3 )1 )2", NO_VERDICT, 0),
    ("A1?<1 0<A T<0 D0 T A2?<3 hA@1 (1nxA C3@3 )1", PASS, 0),
    ("A1?<1 0<A T<0 D0 T A2?<3 hA@1 (1nxA (2C3@2 )1 )2", REVIVED, 7),
    ("A1?<1 0<A T<0 D0 T A2?<3 hA@1 nxA (2C3@3 )2", REVIVED, 7),
    ("A1 0<A 1<A T<0 D0 T<1 rA hA", PASS, 0),
    ("A1 0<A 1<A T<0 D0 T<1 hA rA", REVIVED, 7),
    // A tenure below the one that dropped the cut holds nothing from behind the drop, so
    // what it captures behind the drop hands nothing on. A second drop asks the same again.
    // Each twin captures ahead of that drop. In the last no one capture answers both drops.
    ("A1 0<A T<0 rA T<0 D0 1'1<A T<1 rA hA", REVIVED, 10),
    ("A1 0<A T<0 rA 1'1<A T<0 D0 T<1 rA hA", PASS, 0),
    ("A1 0<A 1<A T<0 D0 T<1 rA T<1 D1 2'2<A T<2 rA hA", REVIVED, 13),
    ("A1 0<A 1<A T<0 D0 T<1 rA 2'2<A T<1 D1 T<2 rA hA", PASS, 0),
    ("A1 0<A 1<A T<0 D0 T<1 2'2<A rA T<1 D1 2'2<A T<2 rA hA", REVIVED, 14),
    // No capture bars the attempt above the drop. Where it lands, the first one did not,
    // and the capture ahead of it is no landing of it that the earlier tenure could lose.
    ("A1w? 0<A T<0 T<0 D0 T A2?", PASS, 0),
    // A later cut that did capture the second landing is owed it all the same.
    ("A1w? 0<A T<0 T<0 D0 T A2? 1<A T<1", LOST, 8),
    ("A1w? 0<A T<0 T<0 D0 T 1<A T<1", PASS, 0),
    // The drop frees the attempt above it and not the restore: the older cut captured
    // nothing that landed there. In the last the restore supplies the hit.
    ("A1w? 0<A 1<A T<0 D0 T<1 A2? rA", LIVE_ONLY, 8),
    ("A1? 0<A 1<A T<0 D0 T<1 A2? rA", PASS, 0),
    ("A1? 0<A 1<A T<0 D0 T<1 A2 rA", UNCAPTURED, 8),
    ("A1? 0<A 1<A T<0 D0 T<1 A2? hA rA", UNCAPTURED, 9),
    ("A1? 0<A 1<A T<0 D0 T<1 A2? rA hA", PASS, 0),
    // A tenure that dropped its cut beside an invalidation of unknown outcome.
    ("A1 0<A x1? T<0 D0", PASS, 0),
    // The same where B's end shows that the invalidation landed, so that no order is left
    // beside a binding of A.
    ("B1<5 A2 0<A x1-2? nxB T<0 D0", PASS, 0),
    // What ends a hold, in frames where the tenure restores nothing that landed in it. An
    // early end by expiry stands behind a cover that may have landed, and a restore in the
    // next tenure shows that it did not.
    ("A1<3 0<A (1x1? nxA T<0 )1", PASS, 0),
    ("A1<3 0<A (1x1? nxA T<0 rA )1", COVERED_RESTORE, 6),
    // It stands as well behind an eviction, which it then reports.
    ("A1? 0<A T<0 D0 T A2?<3 hA@1 eA nxA", PASS, 0),
    ("A1? 0<A T<0 D0 T A2?<3 hA@1 nxA", REVIVED, 7),
    // A cover of the attempt that the later capture needs, and of the other one.
    ("A1? 0<A T<0 D0 T A2? 1<A T<1 x2 rA hA", REVIVED, 11),
    ("A1? 0<A T<0 D0 T A2? 1<A T<1 x1 rA hA", PASS, 0),
    // An expiry at second 2 needs the attempt with that deadline, so the other one did not
    // land. Its cover bars the hit behind the restore.
    ("A1?<9 A2?<2 dA@2 0<A T<0 rA x2 hA", COVERED_HIT, 8),
    ("A1?<9 A2?<2 dA@2 0<A T<0 rA x1 hA", PASS, 0),
    // A removal that is open across a restore takes what that restore gave, unless an
    // earlier restore supplies it. Two removals take two.
    ("A1? 0<A 1<A T<0 D0 T<1 (1dA rA )1 2<A T<2 rA hA", REVIVED, 13),
    ("A1? 0<A 1<A T<0 D0 T<1 rA (1dA rA )1 2<A T<2 rA hA", PASS, 0),
    ("A1? 0<A 1<A T<0 D0 T<1 rA dA (1dA rA )1 2<A T<2 rA hA", REVIVED, 15),
    // An eviction waits for the key's current fill, so it stands behind the restore.
    ("A1? 0<A 1<A T<0 D0 T<1 rA fB (1eA rA pB3 )1 2<A T<2 rA hA", REVIVED, 16),
    ("A1? 0<A 1<A T<0 D0 T<1 rA (1eA rA B3 )1 2<A T<2 rA hA", PASS, 0),
    // A fill that an invalidation revoked is current no longer, so the eviction needs not
    // wait for it. An invalidation behind the eviction comes too late.
    ("fB x*? A1 eA pB2!", PASS, 0),
    ("fB A1 eA x*? pB2!", FILL_CURRENT, 3),
    // An invalidation of no named version, above the tenure that the label landed in.
    ("A1? 0<A T<0 D0 T A2? 1<A T<1 rA T<1 rA hA", PASS, 0),
    ("A1? 0<A T<0 D0 T A2? 1<A T<1 rA x* T<1 rA hA", COVERED_RESTORE, 12),
    // The invalidation leaves an attempt behind it alone to supply the capture's tenure, and
    // that one is too late to vouch for the capture. Without it the earlier one does.
    (
        "A1? 0<A T<0 D0 T A2? 1<A uA T<1 x* A3? T<1 rA hA",
        REVIVED,
        14,
    ),
    ("A1? 0<A T<0 D0 T A2? 1<A uA T<1 A3? T<1 rA hA", PASS, 0),
    // A refused load with damage on the unit that it names, recorded behind the capture and
    // ahead of the refusal, while the tenure made no use of the cut.
    ("A1 0<A J T<0 L0", PASS, 0),
    ("A1 0<A T<0 L0 J", LOST, 2),
    ("A1 J 0<A T<0 L0", LOST, 3),
    ("A1 0<A J T<0", LOST, 2),
    ("A1 0<A J T<0 L0 m", LOST, 2),
    ("A1 0<A J T<0 L0 T<0", LOST, 2),
    ("A1 0<A J T<0 L0 T<0 L0", PASS, 0),
    // The first tenure omits A and answers nothing. Damage that it records behind the next
    // one's reply still excuses that, since the reply is no lookup of its own.
    ("A1 0<A T<0 T<0 rA m 1'uA", PASS, 0),
    // A label lands once, so a second publication of it in the tenure refuses the attempt that
    // the capture would hold. No order explains the entry, and a restore of it fails as the
    // order that gets furthest has it: with no capture, or of a covered version where a cover
    // of the second publication landed.
    ("A1w? 0<A T<0 A2 rA", UNCAPTURED, 5),
    ("A1w? 0<A T<0 (1rA A2 )1", UNCAPTURED, 4),
    ("A1w? 0<A T<0 A2 x2 rA", COVERED_RESTORE, 6),
    ("A1w? 0<A T<0 A2 B3<5 x2-3? nxB rA", COVERED_RESTORE, 8),
    // Damage of the block behind both captures excuses both. Ahead of them it excuses neither,
    // also not where the earlier restore's unit is asked: each unit has a capture that nothing
    // excuses, so the restore retires the damage of the first one's row unit.
    ("A1 0<A 0<A+ qA J T<0 rA T<0 L0", PASS, 0),
    ("A1 J 0<A 0<A+ qA T<0 rA T<0 L0", LOST, 3),
];

/// How many memberships the account and the definition part on, over the histories that
/// the check passes: as the rows stand, and with the binding of each entry that settles
/// the key's unanswered invalidations. `told` counts the whole accounts that are asked, as the
/// rows stand and with a binding of either label ahead of the first activation, and
/// `told_parted` those that say another thing than the definition ([`tells`]).
#[derive(Debug, Default, PartialEq, Eq)]
struct Accounts {
    histories: usize,
    parted: usize,
    bound: usize,
    bound_parted: usize,
    told: usize,
    told_parted: usize,
    /// Accounts of a history whose rows fit a right run and a wrong one, and those that say
    /// another thing than that or than the failure of another entry.
    open: usize,
    open_parted: usize,
}

impl Accounts {
    /// Counts the account of `rows`, and of them with a binding of each label. A history with a
    /// binding of its own is held by the check's cases.
    fn take(&mut self, steps: &[Step], rows: &[Row]) {
        if rows.iter().any(Row::is_binding) {
            return;
        }
        let joined = match check_keeping(&stored(rows)) {
            (Verdict::Pass(_), Some(joined)) => joined,
            (Verdict::Inconclusive(reason), Some(joined)) if joined.doubts(reason) => {
                self.open += 1;
                self.open_parted += usize::from(!tells(rows, None));
                return;
            }
            _ => return,
        };
        self.histories += 1;
        let claims: Vec<Member> = joined.retained_set().copied().collect();
        let due = [K, J].map(|key| memberships(rows, key, None).unwrap_or_default());
        self.parted += usize::from(sorted(&claims) != sorted_due(due.concat()));
        let all = in_order(rows.iter());
        let log = ActivationLog::of(&all).expect("a history that passes");
        let unanswered: Vec<&Row> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Invalidate && row.pending_effect())
            .collect();
        let captured = |label| {
            let of = |row: &&&Row| row.kind == ActionKind::Captured && row.label == Some(label);
            all.iter().find(of).copied()
        };
        for entry in [A, B].into_iter().filter_map(captured) {
            if unanswered.is_empty() {
                continue;
            }
            self.bound += 1;
            let settled = |row: &Row| unanswered.iter().any(|of| of.op == row.op);
            let said = sparing(&all, &log, entry, &settled).expect("a search within its bound");
            let label = entry.label.expect("a captured entry names its label");
            let ops = unanswered.iter().map(|row| row.op).collect();
            let due = memberships(rows, K, Some((label, ops)));
            let said = said.map(|said| sorted(&said));
            self.bound_parted += usize::from(said != due.map(sorted_due));
        }
        self.told += 1;
        self.told_parted += usize::from(!tells(rows, None));
        let start = |step: &Step| matches!(step, Step::Whole(op) if op.act == Act::Activate);
        let settled = |step: &Step| match step {
            Step::Whole(op) => !op.unplaced,
            _ => false,
        };
        let Some(at) = steps.iter().position(start) else {
            return;
        };
        if !steps[..at].iter().all(settled) {
            return;
        }
        for (label, bind) in [(A, "bA"), (B, "bB")] {
            let bind = super::retention_notation::steps(bind);
            let bound = [&steps[..at], &bind, &steps[at..]].concat();
            let bound = super::retention_notation::rows(&bound).expect("a script");
            self.told += 1;
            self.told_parted += usize::from(!tells(&bound, Some(label)));
        }
    }
}

/// Whether the account of `rows` is the one that the definition has due, where a binding of
/// `bound` settles the invalidations invoked ahead of it. A member that no damage accounts for
/// is unserved, since no delivery stands among the letters, and the first one names the
/// failure. Else the first open membership is an unknown exclusion. Else there is one account
/// for each activation that names a cut, with its tenure, its members, each excused, and its
/// dropped entries. An activation that dropped its cut has no member, and no doubt either.
fn tells(rows: &[Row], bound: Option<Label>) -> bool {
    let ahead = |row: &&Row| {
        let read = rows.iter().find(|row| row.kind == ActionKind::Persistence);
        row.kind == ActionKind::Invalidate
            && row.pending_effect()
            && row.key() == Some(K)
            && read.is_some_and(|read| row.invoked < read.responded)
    };
    if let Some(fault) = judged(rows, &[K, J]) {
        // The binding can make a loss of what the history passes without it.
        let due = (fault.text, fault.op);
        return matches!(preserved(&stored(rows)), Err(Verdict::Violation(said))
            if (said.rule.text(), said.op) == due);
    }
    let settled: Vec<OpId> = rows.iter().filter(ahead).map(|row| row.op).collect();
    let spared = bound.filter(|_| !settled.is_empty());
    let spared = spared.map(|label| (label, memberships(rows, K, Some((label, settled)))));
    let captured = |at: u32| {
        let mut rows = rows.iter();
        rows.find(|row| row.responded.is_some_and(|of| of.0 == at))
            .expect("a capture of the history")
    };
    let (mut members, mut doubts) = (Vec::new(), Vec::new());
    for key in [K, J] {
        for of in memberships(rows, key, None).unwrap_or_default() {
            let label = captured(of.at).label;
            let doubt = !of.always && (of.ever || was_open(rows, key, (of.by, of.at)));
            let (member, doubt) = match &spared {
                Some((bound, _)) if of.always || Some(*bound) != label => (of.always, doubt),
                Some((_, None)) => (true, false),
                Some((_, Some(left))) => {
                    let held = left
                        .iter()
                        .any(|by| (by.by, by.at, by.always) == (of.by, of.at, true));
                    (held, !held && doubt)
                }
                None => (of.always, doubt),
            };
            doubts.extend(doubt.then_some((of.by, false, of.at)));
            members.extend(member.then_some((of.by, of.at)));
        }
    }
    members.sort_unstable();
    let named = |at: u32| captured(at).key().zip(captured(at).label);
    let unserved = members.iter().find(|&&of| {
        let (key, _) = named(of.1).expect("an entry");
        !excuses(rows, key, of, &members, false)
    });
    // A member that damage excuses in one reading of a restore alone.
    doubts.extend(members.iter().filter_map(|&of| {
        let (key, _) = named(of.1).expect("an entry");
        let sure = excuses(rows, key, of, &members, true);
        // Nor does the account say anything of one that was restored while an unanswered cover
        // of it was open, though no order has the cover ahead.
        let label = captured(of.1).label;
        let publishes = |row: &&Row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
        let landings = rows
            .iter()
            .filter(publishes)
            .filter(|row| row.label == label);
        let versions: Vec<_> = landings.map(|row| row.version).collect();
        let restores = rows.iter().filter(|row| {
            row.kind == ActionKind::Restore && row.key() == Some(key) && row.label == label
        });
        let starts = rows.iter().filter(|row| row.kind == ActionKind::Restart);
        let starts: Vec<u32> = starts.map(|row| row.interval().1).collect();
        let since = |row: &Row| starts.iter().filter(|at| **at < row.interval().1).count();
        let open = restores.filter(|row| since(row) == of.0).any(|restore| {
            let (from, to) = restore.interval();
            rows.iter().any(|row| {
                let names = row
                    .covers
                    .is_none_or(|cover| versions.iter().any(|&version| cover.contains(version)));
                let (began, ended) = row.interval();
                let cover = row.kind == ActionKind::Invalidate && row.pending_effect();
                cover && names && row.key() == Some(key) && began < to && from < ended
            })
        });
        (!sure || open).then_some((of.0, true, of.1))
    }));
    let judged = preserved(&stored(rows));
    let fails = |at: u32| {
        let due = (Obligation::Restart, NEVER_SERVED, captured(at).op);
        let told = |said: &Violation| (said.obligation, said.rule.text(), said.op) == due;
        matches!(&judged, Err(Verdict::Violation(said)) if told(said))
    };
    if let Some(&(_, at)) = unserved {
        return fails(at);
    }
    // No one member is left in every order, and each order leaves one.
    let of_orders = [K, J].into_iter().filter_map(|key| {
        let first = |mut set: Vec<(usize, u32)>| {
            set.sort_unstable();
            let left = |&of: &(usize, u32)| !excuses(rows, key, of, &set, false);
            set.iter().copied().find(left)
        };
        let firsts: Option<Vec<_>> = of_each_order(rows, key).into_iter().map(first).collect();
        firsts?.into_iter().max()
    });
    if let Some((_, at)) = of_orders.min() {
        return fails(at);
    }
    if is_doubted(rows, &[K, J]) {
        return matches!(judged, Err(Verdict::Inconclusive(reason)) if fits_both(reason));
    }
    if let Some(&(_, _, at)) = doubts.iter().min() {
        let op = captured(at).op;
        return judged == Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { op }));
    }
    let given_up = given_up(rows);
    let starts = rows.iter().filter(|row| row.kind == ActionKind::Restart);
    let mut last = Tenure::INITIAL;
    let mut due = Vec::new();
    for (by, start) in (1..).zip(starts) {
        last = start.tenure.unwrap_or_else(|| Tenure {
            g: last.g + 1,
            a: 0,
        });
        if start.cut.is_none() {
            continue;
        }
        let mut excused: Vec<(KeyId, Label)> = Vec::new();
        for entry in members.iter().filter(|of| of.0 == by).map(|of| named(of.1)) {
            let entry = entry.expect("an entry");
            if !excused.contains(&entry) {
                excused.push(entry);
            }
        }
        let dropped = given_up.iter().find(|of| of.0 == by);
        due.push(Preserved {
            tenure: last,
            members: excused.len() as u32,
            served: 0,
            served_bytes: 0,
            excused,
            dropped: dropped.map_or(0, |of| of.1 as u32),
        });
    }
    judged == Ok(due)
}

fn sorted(claims: &[Member]) -> Vec<Membership> {
    let of = |of: &Member| Membership {
        by: of.activation,
        at: of.capture.map_or(0, |at| at.0),
        always: of.always,
        ever: of.ever,
    };
    sorted_due(claims.iter().map(of).collect())
}

fn sorted_due(mut due: Vec<Membership>) -> Vec<Membership> {
    due.sort_unstable();
    due
}

#[test]
fn the_account_against_the_definition_over_every_history_of_four_operations() {
    let mut accounts = Accounts::default();
    each(4, &mut |steps| {
        accounts.take(steps, &rows(steps).expect("a script"));
    });
    let registered = Accounts {
        histories: 42_544,
        parted: 0,
        bound: 8_888,
        bound_parted: 0,
        told: 67_244,
        told_parted: 0,
        open: 1_028,
        open_parted: 0,
    };
    assert_eq!(accounts, registered);
}

#[test]
fn the_account_against_the_definition_one_edit_away_from_each_named_history() {
    let mut accounts = Accounts::default();
    let mut met = HashSet::new();
    for &(history, ..) in NAMED.iter().chain(&ACKNOWLEDGED_BEHIND_ITS_CAPTURE) {
        each_edit(&steps(history), &mut |edited| {
            if let Some(rows) = rows(edited)
                && met.insert(format!("{rows:?}"))
            {
                accounts.take(edited, &rows);
            }
        });
    }
    let registered = Accounts {
        histories: 2_222,
        parted: 0,
        bound: 548,
        bound_parted: 0,
        told: 5_678,
        told_parted: 0,
        open: 381,
        open_parted: 0,
    };
    assert_eq!(accounts, registered);
}
