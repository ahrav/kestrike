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
        (60, Ok(()), 12, 13, 2),
        (70, IDLE, 12, 23, 2),
        (80, NONE, 12, 33, 2),
        (90, Ok(()), 12, 43, 2),
        (95, HELD, 12, 43, 3),
        (100, IDLE, 12, 43, 3),
        (120, Ok(()), 12, 43, 3),
        (150, Ok(()), 12, 43, 3),
        (155, Ok(()), 42, 43, 3),
        (160, ENDED, 42, 43, 3),
        (195, ENDED, 42, 45, 3),
        (196, IDLE, 42, 46, 3),
        (197, Ok(()), 42, 47, 3),
        (198, Ok(()), 42, 47, 3),
        (199, Ok(()), 43, 47, 3),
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
        assert_eq!(witness.read(200, Err(last)), Err(last));
        assert_eq!(witness.shown(200).flown_us, 43);
    }
}
