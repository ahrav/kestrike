//! The witness of a span over answers of the storage that the case gives.

use super::witness::{Shown, Witness};
use crate::storage::CaptureError;

/// The witness sees in flight the time from the first answer that shows a pass to the question ahead of the last one that
/// shows it, and no other time:
///
/// - The last answer that shows a pass can stand behind its end, so the turn ahead of that answer counts for none. A pass
///   with one answer shows no time.
/// - What lies between that instant and the next pass's first answer is a stretch in which no pass is seen, and so is what
///   lies between the span's begin and the first answer, and between the last such instant and the span's close. The
///   longest of them is stated.
/// - A turn whose try found the mutex held shows nothing. Between two answers of one pass it takes nothing off the time
///   seen, since the pass was in flight at both, and at a pass's start or end it lengthens the stretch beside it. Such
///   turns are counted apart.
/// - Behind a pass that ended the next question is of the next capture, which is superseded until it starts. A pass that
///   the storage abandoned is seen no longer.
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
        (60, Ok(()), 5, 20, 2),
        (70, IDLE, 5, 30, 2),
        (80, NONE, 5, 40, 2),
        (90, Ok(()), 5, 50, 2),
        (95, HELD, 5, 50, 3),
        (100, IDLE, 5, 50, 3),
        (120, Ok(()), 5, 50, 3),
        (150, Ok(()), 5, 50, 3),
        (155, Ok(()), 35, 50, 3),
        (160, ENDED, 35, 50, 3),
        (202, ENDED, 35, 52, 3),
        (203, IDLE, 35, 53, 3),
        (204, Ok(()), 35, 54, 3),
        (205, Ok(()), 35, 54, 3),
        (206, Ok(()), 36, 54, 3),
    ];
    for (asked, (at_us, answer, flown_us, unseen_us, held)) in (1..).zip(answers) {
        assert_eq!(witness.read(at_us, answer), Ok(()), "at {at_us} us");
        let expected = Shown {
            flown_us,
            unseen_us,
            asked,
            held,
        };
        assert_eq!(witness.shown(at_us), expected, "at {at_us} us");
    }
    for last in [CaptureError::Poisoned, CaptureError::Closed] {
        assert_eq!(witness.read(210, Err(last)), Err(last));
        assert_eq!(witness.shown(210).flown_us, 36);
    }
}
