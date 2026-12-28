//! In the steady and the saturation phase, one wrong byte, a short body or a long body of a hit
//! ends the run with the rows that had ended, the failed line that names the phase,
//! the key and the first differing offset, and no closing line. In the steady phase a hit of each
//! class of the plan, the class with no metadata among them, is held to each way the fixture
//! makes a hit differ, and to the lower offset where it differs twice. The control runs the driver
//! compiled beside a comparison that is a constant false and shows the check fire.

use std::collections::BTreeSet;

use super::support_tests::{
    Asked, CONCURRENCY, Case, Change, POPULATION, Rig, WORKLOAD, differences, drive, stops_at,
};
use super::{Cause, Phase, Stop, planted_compare_tests};

/// The first steady request of a loaded key that stands behind a miss, so GET rows and fill rows
/// stand ahead of it: its place among the steady requests, its row among the phase's rows in a
/// run with no fault, and its tape row.
fn steady_hit(case: &Case) -> (usize, usize, Asked) {
    let missed = |asked: &Asked| asked.key >= POPULATION;
    let first_miss = case.steady.iter().position(missed).expect("a miss");
    let behind = case.steady[first_miss..]
        .iter()
        .position(|asked| !missed(asked));
    let at = first_miss + behind.expect("a loaded key is read behind the miss");
    let misses_ahead = case.steady[..at].iter().filter(|asked| missed(asked));
    (at, at + misses_ahead.count(), case.steady[at])
}

#[test]
fn a_wrong_byte_a_short_body_and_a_long_body_end_the_run_in_steady_and_in_saturation() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    let (at, row, in_steady) = steady_hit(&case);
    let steady = (in_steady.key, case.steady_place(at));
    let steady_rows = clean.lines[..clean.line_of("steady", row)].to_vec();
    // A client busy from ahead of the fourth steady request's time until behind the seventh's
    // admits the four in one turn and decides them in the next: the fifth differs, and the rows
    // of the fourth, the sixth and the seventh stand in the file.
    let begin_us = clean.span("steady").begin_us;
    let busy_us = begin_us + 90_000..begin_us + 215_000;
    let mut waiting = Rig::default();
    waiting.busy_us = busy_us.clone();
    let waited = case.closes(&mut waiting);
    // The first seven steady requests read loaded keys, so each has one row and no fill.
    assert!(case.steady[..7].iter().all(|asked| asked.key < POPULATION));
    let in_turn = case.steady[4];
    let turn = (in_turn.key, case.steady_place(4));
    let turn_at = waited.line_of("steady", 4);
    let mut turn_rows = waited.lines[..turn_at].to_vec();
    turn_rows.extend_from_slice(&waited.lines[turn_at + 1..turn_at + 3]);
    // The fifth saturation request is decided in the second turn, between the fourth and the
    // sixth: the fourth's row and the sixth's stand in the file, and the fifth's does not.
    let in_saturation = case.saturation[4];
    let saturation = case.saturation_get(4);
    let saturation_at = clean.line_of("saturation", 4);
    let mut saturation_rows = clean.lines[..saturation_at].to_vec();
    saturation_rows.push(clean.lines[saturation_at + 1].clone());
    let alone = ("steady", 0..0, steady, in_steady, &steady_rows);
    let among_four = ("steady", busy_us, turn, in_turn, &turn_rows);
    let among_three = (
        "saturation",
        0..0,
        saturation,
        in_saturation,
        &saturation_rows,
    );
    for (scenario, (phase, busy_us, (key, place), asked, rows)) in [
        ("a steady hit alone in its turn", alone),
        ("a steady hit in a turn of four", among_four),
        ("a saturation hit in a turn of three", among_three),
    ] {
        for (change, offset) in differences(&asked) {
            let mut rig = Rig::get(key, place, change.clone());
            rig.busy_us = busy_us.clone();
            let (file, ended) = case.run(&mut rig, drive);
            assert_eq!(rig.changed, 1, "{scenario}, {change:?}");
            let differs = Cause::Differs(offset as u64);
            let stopped = matches!(
                ended,
                Err(Stop::Failed { key: found, cause, .. }) if found == asked.key && cause == differs
            );
            assert!(stopped, "{scenario}, {change:?}: {ended:?}");
            stops_at(&file, phase, asked.key, offset);
            // The rows ahead of the failed line are the rows of a run with no fault that ended by
            // the turn of the stop, less the row of the hit that differs.
            let ended = &file.lines[..file.lines.len() - 1];
            assert_eq!(ended, &rows[..], "{scenario}, {change:?}");
        }
    }
}

/// [`WORKLOAD`] with a body of seven bytes in its first class: the fixture's wrong byte of the
/// body, its tenth, stands past such a body's end and is planted at its last byte.
fn short_bodied() -> String {
    let found = WORKLOAD.split_once("\"object_bytes\": [64,");
    let (ahead, behind) = found.expect("the first class holds a body of 64 bytes");
    format!("{ahead}\"object_bytes\": [7,{behind}")
}

#[test]
fn a_steady_hit_of_each_class_is_held_to_every_byte_and_to_both_lengths() {
    // The classes of the cases' workload: three with metadata, whose bodies end on a word of the
    // content's stream and off one, the largest past a thousand bytes, and one with no metadata.
    // A second workload holds a body of seven bytes in its first class.
    for workload in [WORKLOAD.to_owned(), short_bodied()] {
        each_difference_of_each_class_stops(&Case::of(&workload));
    }
}

/// Runs `case` once for each way a steady hit of each of its classes differs from its content,
/// and holds each run to its stop at the first differing offset.
fn each_difference_of_each_class_stops(case: &Case) {
    let sizes = case.load.iter().map(|asked| (asked.metadata, asked.body));
    let sizes: BTreeSet<(usize, usize)> = sizes.collect();
    assert_eq!(sizes.len(), 4, "the load holds a key of each class");
    for (metadata, body) in sizes {
        // The first steady request of a loaded key of the class.
        let of_class = |asked: &Asked| {
            asked.key < POPULATION && (asked.metadata, asked.body) == (metadata, body)
        };
        let at = case.steady.iter().position(of_class);
        let at = at.expect("the steady phase reads a loaded key of each class");
        let asked = case.steady[at];
        let once = differences(&asked)
            .into_iter()
            .map(|(change, offset)| (vec![change], offset));
        // A hit that differs twice stops the run at the lower of its two offsets: a wrong first
        // byte of the body beside a wrong last byte, and beside a body one byte short.
        let (first, last) = (Change::Flip(metadata), Change::Flip(metadata + body - 1));
        let twice = [last, Change::Short].map(|second| (vec![first.clone(), second], metadata));
        for (changes, offset) in once.chain(twice) {
            let place = case.steady_place(at);
            let named = |rig: Rig, change: &Change| rig.and_get(asked.key, place, change.clone());
            let mut rig = changes.iter().fold(Rig::default(), named);
            let (file, ended) = case.run(&mut rig, drive);
            assert_eq!(rig.changed, 1, "{changes:?} of {asked:?}");
            let differs = Cause::Differs(offset as u64);
            let stopped = matches!(
                ended,
                Err(Stop::Failed { phase: Phase::Steady, key, cause })
                    if key == asked.key && cause == differs
            );
            assert!(stopped, "{changes:?} of {asked:?}: {ended:?}");
            stops_at(&file, "steady", asked.key, offset);
        }
    }
}

#[test]
fn the_first_of_two_differing_hits_of_one_turn_is_the_run_s_failed_line() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    // The second saturation turn decides the fourth, the fifth and the sixth request: the fourth
    // and the sixth differ, and the fifth's row stands in the file between them.
    let (fourth, sixth) = (case.saturation_get(3), case.saturation_get(5));
    assert_ne!(fourth.0, sixth.0, "the two hits read two keys");
    let at = clean.line_of("saturation", 3);
    let mut rows = clean.lines[..at].to_vec();
    rows.push(clean.lines[at + 1].clone());
    // The run's failed line is that of the first decision the client hands over: the fourth
    // request's in the order of admission, and the sixth's where the client hands the turn's
    // decisions over in the reverse of it.
    for (reversed, key, offset) in [(false, fourth.0, 2), (true, sixth.0, 1)] {
        let wrong = Rig::get(fourth.0, fourth.1, Change::Flip(2));
        let mut rig = wrong.and_get(sixth.0, sixth.1, Change::Flip(1));
        rig.reversed = reversed;
        let (file, ended) = case.run(&mut rig, drive);
        assert!(ended.is_err(), "{ended:?}");
        assert_eq!(rig.changed, 2, "both wrong bytes reached the driver");
        stops_at(&file, "saturation", key, offset);
        assert_eq!(file.lines[..file.lines.len() - 1], rows[..]);
    }
}

#[test]
fn a_request_in_flight_at_the_stop_gets_no_row_and_the_driver_offers_and_turns_no_further() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    // The second saturation turn decides the fifth and the sixth request, and the client holds
    // the fourth's decision back: the fifth differs, and the fourth is in flight at the stop.
    let (held, wrong) = (case.saturation_get(3), case.saturation_get(4));
    assert_ne!(held.0, wrong.0, "the two requests read two keys");
    let holds = Rig::get(held.0, held.1, Change::Hold(5));
    let mut rig = holds.and_get(wrong.0, wrong.1, Change::Flip(1));
    let (file, ended) = case.run(&mut rig, drive);
    assert!(ended.is_err(), "{ended:?}");
    assert_eq!(
        rig.changed, 2,
        "the hold and the wrong byte reached the driver"
    );
    stops_at(&file, "saturation", wrong.0, 1);
    // The sixth request's row stands behind the rows of the first three, and the fourth has none.
    let at = clean.line_of("saturation", 3);
    let mut rows = clean.lines[..at].to_vec();
    rows.push(clean.lines[at + 2].clone());
    assert_eq!(file.lines[..file.lines.len() - 1], rows[..]);
    // The turn of the stop is the run's last: the driver waits for no request in flight.
    let begin_us = file.span("saturation").begin_us;
    let turns = rig.turns().iter().filter(|(at_us, _)| *at_us >= begin_us);
    assert_eq!(turns.count(), 2);
    // It offers no request behind that turn either: the turn that handed the wrong byte over
    // is the driver's last offer or turn, and the phase's GETs are the two full loops ahead
    // of its two turns.
    assert_eq!(rig.changed_at, Some(rig.calls), "no offer behind the stop");
    let admitted = rig.gets_in(&(begin_us..u64::MAX)).len();
    assert_eq!(admitted, 2 * CONCURRENCY, "no GET behind the stop");
}

/// Plants the comparison replaced by a constant false: the driver takes the wrong byte as a hit
/// and closes the file.
#[test]
#[should_panic(expected = "the file closes where a failed line of phase steady is due")]
fn control_a_comparison_that_is_a_constant_false_fails_the_stop_check() {
    let case = Case::new();
    let (at, _, asked) = steady_hit(&case);
    let mut rig = Rig::get(asked.key, case.steady_place(at), Change::Flip(1));
    let (planted, _) = case.run(&mut rig, planted_compare_tests::drive);
    assert_eq!(rig.changed, 1, "the wrong byte reached the driver");
    stops_at(&planted, "steady", asked.key, 1);
}
