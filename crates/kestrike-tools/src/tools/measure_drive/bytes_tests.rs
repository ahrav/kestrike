//! P2 VERIFIED-BYTES in the steady and the saturation phase: one wrong byte, a short body or a long
//! body of a hit ends the run with the rows that had ended, the failed line that names the phase,
//! the key and the first differing offset, and no closing line. The control runs the driver
//! compiled beside a comparison that is a constant false and shows the check fire.

use super::support_tests::{Asked, Case, Change, POPULATION, Rig, differences, drive, stops_at};
use super::{Cause, Stop, planted_compare_tests};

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
    let (clean, _) = case.run(&mut Rig::default(), drive);
    let (at, row, in_steady) = steady_hit(&case);
    let steady = (in_steady.key, case.steady_gets(in_steady.key, at));
    let steady_rows = clean.lines[..clean.line_of("steady", row)].to_vec();
    // A client busy from ahead of the fourth steady request's time until behind the seventh's
    // admits the four in one turn and decides them in the next: the fifth differs, and the rows
    // of the fourth, the sixth and the seventh stand in the file.
    let begin_us = clean.span("steady").begin_us;
    let busy_us = begin_us + 90_000..begin_us + 215_000;
    let mut waiting = Rig::default();
    waiting.busy_us = busy_us.clone();
    let (waited, _) = case.run(&mut waiting, drive);
    // The first seven steady requests read loaded keys, so each has one row and no fill.
    assert!(case.steady[..7].iter().all(|asked| asked.key < POPULATION));
    let in_turn = case.steady[4];
    let turn = (in_turn.key, case.steady_gets(in_turn.key, 4));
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
    for (phase, busy_us, (key, place), asked, rows) in [
        ("steady", 0..0, steady, in_steady, &steady_rows),
        ("steady", busy_us, turn, in_turn, &turn_rows),
        (
            "saturation",
            0..0,
            saturation,
            in_saturation,
            &saturation_rows,
        ),
    ] {
        for (change, offset) in differences(&asked) {
            let mut rig = Rig::get(key, place, change.clone());
            rig.busy_us = busy_us.clone();
            let (file, ended) = case.run(&mut rig, drive);
            let differs = Cause::Differs(offset as u64);
            assert!(
                matches!(ended, Err(Stop::Failed { key, cause, .. }) if key == asked.key && cause == differs),
                "{phase}, {change:?}: {ended:?}"
            );
            stops_at(&file, phase, asked.key, offset);
            // The rows ahead of the failed line are the rows of a run with no fault that ended by
            // the turn of the stop, less the row of the hit that differs.
            let ended = &file.lines[..file.lines.len() - 1];
            assert_eq!(ended, &rows[..], "{phase}, {change:?}");
        }
    }
}

#[test]
fn the_first_of_two_differing_hits_of_one_turn_is_the_run_s_failed_line() {
    let case = Case::new();
    let (clean, _) = case.run(&mut Rig::default(), drive);
    // The second saturation turn decides the fourth, the fifth and the sixth request: the fourth
    // and the sixth differ, and the fifth's row stands in the file between them.
    let ((first, first_place), (second, second_place)) =
        (case.saturation_get(3), case.saturation_get(5));
    assert_ne!(first, second, "the two hits read two keys");
    let mut rig = Rig::get(first, first_place, Change::Flip(2)).and_get(
        second,
        second_place,
        Change::Flip(1),
    );
    let (file, ended) = case.run(&mut rig, drive);
    assert!(ended.is_err(), "{ended:?}");
    assert_eq!(rig.changed, 2, "both wrong bytes reached the driver");
    stops_at(&file, "saturation", first, 2);
    let at = clean.line_of("saturation", 3);
    let mut rows = clean.lines[..at].to_vec();
    rows.push(clean.lines[at + 1].clone());
    assert_eq!(file.lines[..file.lines.len() - 1], rows[..]);
}

/// Plants the comparison replaced by a constant false: the driver takes the wrong byte as a hit
/// and closes the file.
#[test]
#[should_panic(expected = "the file closes where a failed line of phase steady is due")]
fn control_a_comparison_that_is_a_constant_false_fails_the_stop_check() {
    let case = Case::new();
    let (at, _, asked) = steady_hit(&case);
    let mut rig = Rig::get(asked.key, case.steady_gets(asked.key, at), Change::Flip(1));
    let (planted, _) = case.run(&mut rig, planted_compare_tests::drive);
    assert_eq!(rig.changed, 1, "the wrong byte reached the driver");
    stops_at(&planted, "steady", asked.key, 1);
}
