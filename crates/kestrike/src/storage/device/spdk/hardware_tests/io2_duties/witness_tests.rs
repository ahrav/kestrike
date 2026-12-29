//! The witness of a span over answers of the storage that the case gives.

use super::witness::{Shown, Witness};
use crate::storage::CaptureError;

/// The witness sees in flight the time from the first of a run of answers that show a pass to the one ahead of the last,
/// and no other time:
///
/// - The last answer that shows a pass can stand behind its end, so the turn ahead of that answer counts for none. A pass
///   with one answer shows no time.
/// - What lies between that instant and the next pass's first answer is a stretch in which no pass is seen, and so is what
///   lies between the span's begin and the first answer, and between the last such instant and the span's close. The
///   longest of them is stated.
/// - A turn whose try found the mutex held shows nothing, and the pass can have ended there. So the next answer begins a
///   run of its own, and none of the time between is seen, though the storage names the same pass. Such turns are counted
///   apart.
/// - Behind a pass that ended the next question is of the next capture, which is superseded until it starts. A pass that
///   the storage abandoned is seen no longer.
/// - The longest time from the first to the last answer of one capture is stated apart, across a held question too: the
///   length of a pass, by which no row stands.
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
        (66, Ok(()), 2, 25, 2),
        (70, IDLE, 2, 25, 2),
        (80, NONE, 2, 25, 2),
        (90, Ok(()), 2, 28, 2),
        (95, HELD, 2, 28, 3),
        (100, IDLE, 2, 28, 3),
        (120, Ok(()), 2, 30, 3),
        (150, Ok(()), 2, 30, 3),
        (155, Ok(()), 32, 30, 3),
        (160, ENDED, 32, 30, 3),
        (202, ENDED, 32, 52, 3),
        (203, IDLE, 32, 53, 3),
        (204, Ok(()), 32, 54, 3),
        (205, Ok(()), 32, 54, 3),
        (206, Ok(()), 33, 54, 3),
    ];
    // The longest time between two answers of one capture, from the row at which it grew.
    let lengths = [(40, 5), (60, 25), (62, 27), (66, 31), (155, 35)];
    for (asked, (at_us, answer, flown_us, unseen_us, held)) in (1..).zip(answers) {
        assert_eq!(witness.read(at_us, answer), Ok(()), "at {at_us} us");
        let expected = Shown {
            flown_us,
            unseen_us,
            pass_us: (lengths.iter().rev())
                .find(|(from_us, _)| *from_us <= at_us)
                .map_or(0, |(_, pass_us)| *pass_us),
            asked,
            held,
        };
        assert_eq!(witness.shown(at_us), expected, "at {at_us} us");
    }
    for last in [CaptureError::Poisoned, CaptureError::Closed] {
        assert_eq!(witness.read(210, Err(last)), Err(last));
        assert_eq!(witness.shown(210).flown_us, 33);
    }
}
