//! The tests exercise two timing boundaries: an effect timeout at or below one poll period, and a
//! deadline equal to the effect timeout plus the observation period.

use kestrike_tools::host_stop::POLL_SECONDS;

use super::plane::{STATUS, STOP};
use super::stop_run::{int, names};
use super::{Case, set};
use crate::host_stop_support::value;

const ALL: [&str; 4] = ["roles", "stop", "stopped", "abort"];
const STOPPING: [&str; 3] = ["roles", "stop", "abort"];
const SHOWN: [&str; 3] = ["roles", "stop", "stopped"];

fn status_reads_behind_the_stop(case: &Case) -> usize {
    let ops = case.ops();
    let stop = ops
        .iter()
        .position(|op| op == STOP)
        .expect("the run sent a stop request");
    ops[stop + 1..].iter().filter(|op| *op == STATUS).count()
}

/// The first status poll after the stop request reports `stopping`; the second reports `stopped`
/// one poll period later. The timeout ends the wait after the first poll reports `stopping`, so the
/// run aborts with `stop-not-shown`. An effect timeout of 8 s reaches the second poll.
#[test]
fn an_effect_timeout_of_one_poll_period_sends_the_stop_and_aborts_with_the_stop_not_shown() {
    for effect in ["2", "4.9", "5"] {
        let mut case = Case::new(&format!("one-poll-{effect}"));
        set(
            &mut case.operator,
            &["effect_timeout_seconds"],
            value(effect),
        );
        assert!(effect.parse::<f64>().expect("seconds") <= POLL_SECONDS as f64);
        case.assert_aborted(
            "stop-not-shown",
            &STOPPING,
            None,
            Some("the stop request was sent and answered"),
        );
        assert_eq!(case.stops().len(), 1, "{effect}: {:?}", case.ops());
        assert_eq!(
            status_reads_behind_the_stop(&case),
            2,
            "{effect}: {:?}",
            case.ops()
        );
    }

    let mut case = Case::new("two-polls");
    set(&mut case.operator, &["effect_timeout_seconds"], int(8));
    let code = case.run();
    assert_eq!(code, 0, "{}", case.output());
    assert_eq!(names(&case), SHOWN);
    assert_eq!(case.stops().len(), 1);
}

/// Each call takes 0.9 s, and the third status poll after the stop request reports `stopped`. The
/// deadline of 26 s equals the effect timeout of 20 s plus the observation of 6 s. The stop is
/// shown inside the effect timeout, and the deadline passes during the observation. A deadline of
/// 60 s covers the same run.
#[test]
fn a_deadline_that_equals_the_other_two_passes_behind_a_shown_stop_when_calls_take_time() {
    let bounds = |case: &mut Case, deadline: i64| {
        set(&mut case.operator, &["effect_timeout_seconds"], int(20));
        set(&mut case.operator, &["observe_seconds"], int(6));
        set(&mut case.operator, &["deadline_seconds"], int(deadline));
        let mut plane = case.plane.borrow_mut();
        plane.call_seconds = 0.9;
        plane.stop_after = Some(3);
    };

    let mut case = Case::new("deadline-equals-the-sum");
    bounds(&mut case, 26);
    case.assert_aborted(
        "deadline",
        &ALL,
        None,
        Some("the stop request was sent and answered"),
    );
    assert_eq!(case.stops().len(), 1, "{:?}", case.ops());

    let mut case = Case::new("deadline-with-room");
    bounds(&mut case, 60);
    let code = case.run();
    assert_eq!(code, 0, "{}", case.output());
    assert_eq!(names(&case), SHOWN);
}
