//! The witness of a span over answers of the storage that the case gives.

use super::witness::{Shown, Witness};
use crate::storage::CaptureError;

/// The witness sees in flight the time from the first of a run of answers that show a pass to the one three ahead of the
/// last, and no other time:
///
/// - The last three answers that show a pass can stand behind the adoption of its Publish, so the turns ahead of them
///   count for none. A pass with three answers or fewer shows no time.
/// - What lies between that instant and the next pass's first answer is a stretch in which no pass is seen, and so is what
///   lies between the span's begin and the first answer, and between the last such instant and the span's close. The
///   longest of them is stated.
/// - A turn whose try found the mutex held shows nothing, and the pass can have ended there. So the next answer begins a
///   run of its own, and none of the time between is seen, though the storage names the same pass. Such turns are counted
///   apart.
/// - Behind a pass that ended the next question is of the next capture, which is superseded until it starts. A pass that
///   the storage abandoned is seen no longer.
/// - The longest time from the first to the last answer of one capture is stated apart, across a held question too. It
///   is a distance between two answers, by which no row stands, and the length of no pass: the pass of the first
///   capture here can have started at any instant behind 32, and the adoption of its Publish can stand on either side
///   of the answer at 66.
///
/// An answer that the storage gives behind its captures' end is handed back, and shows nothing.
#[test]
fn a_witness_sees_in_flight_the_time_from_a_pass_s_first_answer_to_the_one_ahead_of_its_last() {
    type Answer = Result<(), CaptureError>;
    const IDLE: Answer = Err(CaptureError::Idle);
    const NONE: Answer = Err(CaptureError::Superseded);
    const HELD: Answer = Err(CaptureError::Unavailable);
    const ENDED: Answer = Err(CaptureError::Abandoned);
    let mut witness = Witness::begun(30);
    let answers = [
        (32, NONE, 0, 2, 0),
        (35, Ok(()), 0, 5, 0),
        (40, Ok(()), 0, 5, 0),
        (45, HELD, 0, 10, 1),
        (47, HELD, 0, 12, 2),
        (60, Ok(()), 0, 25, 2),
        (62, Ok(()), 0, 25, 2),
        (66, Ok(()), 0, 25, 2),
        (70, IDLE, 0, 25, 2),
        (80, NONE, 0, 25, 2),
        (90, Ok(()), 0, 30, 2),
        (95, HELD, 0, 30, 3),
        (100, IDLE, 0, 30, 3),
        (120, Ok(()), 0, 30, 3),
        (150, Ok(()), 0, 30, 3),
        (155, Ok(()), 0, 35, 3),
        (160, ENDED, 0, 40, 3),
        (202, ENDED, 0, 82, 3),
        (203, IDLE, 0, 83, 3),
        (204, Ok(()), 0, 84, 3),
        (205, Ok(()), 0, 84, 3),
        (206, Ok(()), 0, 84, 3),
        (207, Ok(()), 0, 84, 3),
        (208, Ok(()), 1, 84, 3),
        (209, Ok(()), 2, 84, 3),
    ];
    // The longest time between the first and the last answer of one capture, from the row at which it grew: none ahead of
    // the first answer that shows a capture.
    let lengths = [(35, 0), (40, 5), (60, 25), (62, 27), (66, 31), (155, 35)];
    for (asked, (at_us, answer, flown_us, unseen_us, held)) in (1..).zip(answers) {
        assert_eq!(witness.read(at_us, answer), Ok(()), "at {at_us} us");
        let shown_us = lengths.iter().rev().find(|(from_us, _)| *from_us <= at_us);
        let expected = Shown {
            flown_us,
            unseen_us,
            shown_us: shown_us.map(|(_, shown_us)| *shown_us),
            asked,
            held,
        };
        assert_eq!(witness.shown(at_us), expected, "at {at_us} us");
    }
    for last in [CaptureError::Poisoned, CaptureError::Closed] {
        assert_eq!(witness.read(210, Err(last)), Err(last));
        assert_eq!(witness.shown(210).flown_us, 2);
    }
}

/// The witness sees no time behind the adoption of a pass's Publish, also where the owner's try to end the pass loses the
/// capture mutex to the lane in two turns whose questions find the mutex free. Here the Publish is adopted at 25: the
/// tries at 30 and at 40 are lost, both questions show the pass, and the try at 50 ends it. The pass was in flight for
/// 15 of the time behind its first answer at most. Ten answers of one pass, from 110 to 200, show the time up to the one
/// three ahead of the last, 60. A witness that counts up to the answer ahead of the last sees 20 and 80.
#[test]
fn a_witness_sees_no_time_behind_an_adoption_that_costed_tries_hide() {
    let mut witness = Witness::begun(0);
    for at_us in [10, 20, 30, 40] {
        assert_eq!(witness.read(at_us, Ok(())), Ok(()));
    }
    assert_eq!(witness.read(50, Err(CaptureError::Idle)), Ok(()));
    let seen_us = witness.shown(50).flown_us;
    assert!(seen_us <= 15, "{seen_us} us seen of 15 in flight");
    for at_us in (110..=200).step_by(10) {
        assert_eq!(witness.read(at_us, Ok(())), Ok(()));
    }
    assert_eq!(witness.read(210, Err(CaptureError::Idle)), Ok(()));
    assert_eq!(witness.shown(210).flown_us, seen_us + 60);
}

/// The witness follows the owner's report past a pass whose end a held mutex hid. The tenure's captures count from one,
/// and the report names capture 2 when the span opens, so the witness asks capture 3. That capture flies from 10 to 45
/// and is the last to start until 60, when capture 4 starts. The question at 50 finds the mutex held, so no answer reads
/// the pass's end, and from 60 on a question of capture 3 reads superseded. The report names capture 3 by then, and the
/// witness asks capture 4: it sees that pass from 60 to the answer three ahead of the last, 70, and the longest time
/// that one capture was shown is capture 4's 40, and not the 90 from capture 3's first answer. A witness that waits for
/// the storage's own word of a pass's end asks capture 3 for ever, and sees nothing behind 40.
#[test]
fn a_witness_follows_the_report_past_a_pass_whose_end_a_held_question_hid() {
    let storage = |at_us: u64| {
        move |capture: u32| match (capture, at_us) {
            (_, 50) => Err(CaptureError::Unavailable),
            (3, 10..=45) | (4, 60..) => Ok(()),
            (3, 46..=59) => Err(CaptureError::Idle),
            _ => Err(CaptureError::Superseded),
        }
    };
    let mut witness = Witness::begun(0);
    for at_us in [10, 20, 30, 40, 50] {
        assert_eq!(witness.turn(at_us, 2, storage(at_us)), Ok(()));
    }
    for at_us in [60, 70, 80, 90, 100] {
        assert_eq!(witness.turn(at_us, 3, storage(at_us)), Ok(()));
    }
    let expected = Shown {
        flown_us: 10,
        unseen_us: 50,
        shown_us: Some(40),
        asked: 10,
        held: 1,
    };
    assert_eq!(witness.shown(100), expected);
}
