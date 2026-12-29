//! The witness of a span over answers of the storage that the case gives.

use super::witness::Witness;
use crate::storage::CaptureError;

/// The witness counts the time between two answers that show one capture in flight, and no other time:
///
/// - The first answer of a pass begins its time, so what lies between the last answer of no pass and it counts for none,
///   and so does what lies between a pass's last answer and the one that shows it ended.
/// - A turn whose try found the mutex held gives no answer. Between two answers of one pass it breaks nothing, at a
///   pass's edge it adds nothing, and it is counted.
/// - Behind a pass that ended the next question is of the next capture, which is superseded until it starts. An answer of
///   a pass that the storage abandoned is an answer of none.
///
/// The span begins at a turn that gave no answer, and the time ahead of it counts for nothing.
#[test]
fn a_witness_counts_the_time_between_two_answers_of_one_pass_alone() {
    const IDLE: Result<(), CaptureError> = Err(CaptureError::Idle);
    const NONE: Result<(), CaptureError> = Err(CaptureError::Superseded);
    const HELD: Result<(), CaptureError> = Err(CaptureError::Unavailable);
    const ENDED: Result<(), CaptureError> = Err(CaptureError::Abandoned);
    let mut witness = Witness::default();
    for (at_us, answer) in [(5, NONE), (10, Ok(())), (20, Ok(())), (30, HELD)] {
        witness.read(at_us, answer);
    }
    assert_eq!(witness.shown(), (10, 1));
    witness.begin(30);
    for (at_us, answer, shown_us, contended) in [
        (40, Ok(()), 10, 0),
        (45, HELD, 10, 1),
        (47, HELD, 10, 2),
        (60, Ok(()), 30, 2),
        (70, IDLE, 30, 2),
        (80, NONE, 30, 2),
        (90, Ok(()), 30, 2),
        (95, HELD, 30, 3),
        (100, IDLE, 30, 3),
        (110, HELD, 30, 4),
        (120, Ok(()), 30, 4),
        (150, Ok(()), 60, 4),
        (160, ENDED, 60, 4),
        (170, Ok(()), 60, 4),
        (171, Ok(()), 61, 4),
    ] {
        witness.read(at_us, answer);
        assert_eq!(witness.shown(), (shown_us, contended), "at {at_us} us");
    }
}
