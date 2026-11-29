//! The deadline rules on the fake clock: a window, a poll's sleep and a call's limit with and without
//! a run deadline, a deadline already past, a signal in a sleep, the conversions between a reading,
//! seconds and a length, and a loop of polls that ends at its deadline. Each value and each count of
//! readings is the rule's on a clock that starts at 100 s.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::time::Duration;

use kestrike_tools::fis_controller::{
    Deadlines, Failure, Launch, Seam, call, duration, seconds, start,
};
use kestrike_tools::hardware_host::Clocks;
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::{self, Value};

use crate::fis_support::calls::Reply;
use crate::fis_support::case::Case;
use crate::fis_support::clock::{Clock, nanoseconds};
use crate::fis_support::delivered;
use crate::fis_support::plane::Plane;

fn rules(poll: f64, call: f64, run: Option<f64>) -> Deadlines {
    let mut deadlines = Deadlines::new(poll, call).expect("the seconds are admitted");
    deadlines.set_run(run);
    deadlines
}

/// A window ends its length after one reading, cut at the run's deadline while one is set, a run
/// deadline already past included.
#[test]
fn a_window_is_one_reading_plus_its_length_cut_at_the_run_s_deadline() {
    for (run, want) in [
        (None, 130.0),
        (Some(110.0), 110.0),
        (Some(140.0), 130.0),
        (Some(90.0), 90.0),
    ] {
        let clock = Clock::at(100.0);
        let window = rules(2.0, 60.0, run).window(&clock, 30.0);
        assert_eq!(window, Ok(want), "{run:?}");
        assert_eq!(clock.readings(), 1, "{run:?}");
    }
}

/// A poll sleeps its length, cut at the earliest of the deadlines given and the run's, never under
/// zero, with one reading for each deadline that is set; a NaN deadline leaves the poll whole.
#[test]
fn a_poll_sleeps_to_the_earliest_deadline_with_one_reading_for_each() {
    let delivered = Delivered::new();
    for (poll, run, given, slept, readings) in [
        (2.0, None, &[][..], 2.0, 0),
        (2.0, None, &[None][..], 2.0, 0),
        (100.0, None, &[Some(100.2)][..], 0.200_000_000_000_002_84, 1),
        (100.0, Some(100.2), &[][..], 0.200_000_000_000_002_84, 1),
        (
            100.0,
            Some(100.5),
            &[Some(100.2), None, Some(101.0)][..],
            0.200_000_000_000_002_84,
            3,
        ),
        (2.0, None, &[Some(200.0)][..], 2.0, 1),
        (100.0, None, &[Some(95.0)][..], 0.0, 1),
        (100.0, None, &[Some(100.0)][..], 0.0, 1),
        (2.0, Some(99.0), &[Some(150.0)][..], 0.0, 2),
        (2.0, None, &[Some(f64::NAN)][..], 2.0, 1),
    ] {
        let mut clock = Clock::at(100.0);
        let mut record = Record::new(&delivered);
        rules(poll, 60.0, run)
            .nap(&mut clock, &mut record, given)
            .expect("the poll sleeps");
        assert_eq!(
            clock.sleeps(),
            [duration(slept)],
            "{poll} {run:?} {given:?}"
        );
        assert_eq!(clock.readings(), readings, "{poll} {run:?} {given:?}");
    }
}

/// The call of these rows, before the region and output a phase appends.
const GET: &[&str] = &["fis", "get-experiment", "--id", "EXP1"];

/// The words of a call after the AWS command.
fn words() -> Vec<OsString> {
    [
        "fis",
        "get-experiment",
        "--id",
        "EXP1",
        "--region",
        "r-1",
        "--output",
        "json",
    ]
    .iter()
    .map(OsString::from)
    .collect()
}

/// A call's limit is the call's seconds cut at the phase's and the run's deadline, one reading for
/// each; at or past either deadline, or with a limit of zero or less, no call is made and the reply
/// is none.
#[test]
fn a_call_is_cut_at_the_earliest_deadline_and_none_is_made_at_or_past_it() {
    let delivered = Delivered::new();
    let ok = json::parse(r#"{"ok": 1}"#).expect("the reply is JSON");
    for (call_seconds, run, deadline, limit, readings) in [
        (60.0, None, None, Some(60.0), 0),
        (60.0, None, Some(110.0), Some(10.0), 1),
        (60.0, Some(105.0), None, Some(5.0), 1),
        (60.0, Some(130.0), Some(120.0), Some(20.0), 2),
        (60.0, Some(103.0), Some(120.0), Some(3.0), 2),
        (5.0, Some(200.0), Some(300.0), Some(5.0), 2),
        (60.0, None, Some(100.0), None, 1),
        (60.0, Some(90.0), None, None, 1),
        (0.0, None, None, None, 0),
    ] {
        let clock = Clock::at(100.0);
        let mut plane = Plane::new(
            clock.clone(),
            vec![Reply::to(GET, Some(ok.clone()), Duration::ZERO)],
        );
        let mut record = Record::new(&delivered);
        let deadlines = rules(2.0, call_seconds, run);
        let reply =
            call(&mut plane, &deadlines, &mut record, &words(), deadline).expect("the call ends");
        let case = format!("{call_seconds} {run:?} {deadline:?}");
        match limit {
            Some(limit) => {
                assert_eq!(reply, Some(ok.clone()), "{case}");
                assert_eq!(plane.calls.log.len(), 1, "{case}");
                assert_eq!(plane.calls.log[0].limit, duration(limit), "{case}");
                assert_eq!(plane.calls.log[0].words, words());
            }
            None => {
                assert_eq!(reply, None, "{case}");
                assert!(plane.calls.log.is_empty(), "{case}: no call is made");
            }
        }
        assert_eq!(clock.readings(), readings, "{case}");
    }
}

/// A signal 0.1 s into a poll of 0.5 s: under an armed record, as during the run, the sleep ends
/// there with the signal; under an unarmed one, as during cleanup, the sleep runs its length and
/// the signal stays recorded. Control: the same poll with no signal runs its length under an armed
/// record.
#[test]
fn a_signal_in_a_poll_ends_it_while_armed_and_waits_while_unarmed() {
    for (armed, signalled, ends_at, raised) in [
        (true, true, 100.1, true),
        (false, true, 100.5, false),
        (true, false, 100.5, false),
    ] {
        let store = delivered();
        let mut clock = Clock::at(100.0);
        if signalled {
            clock.signal_at(100.1, Signal::Terminate, store);
        }
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let napped = rules(0.5, 60.0, None).nap(&mut clock, &mut record, &[]);
        let case = format!("armed {armed}, signalled {signalled}");
        assert_eq!(
            napped,
            if raised {
                Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
            } else {
                Ok(())
            },
            "{case}"
        );
        assert_eq!(clock.now(), nanoseconds(ends_at), "{case}");
        assert_eq!(
            store.stored(),
            (signalled && !raised).then_some(Signal::Terminate),
            "{case}: an unraised signal stays recorded"
        );
    }
}

/// A failed reading ends a poll and a call before any sleep or call, with the reading's system
/// error. Control: the same deadline on a clock that reads gives a sleep and a call of the 10 s left.
#[test]
fn a_failed_reading_ends_the_step_before_it_sleeps_or_calls() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for failing in [true, false] {
        let mut clock = Clock::at(100.0);
        if failing {
            clock.fail();
        }
        let mut plane = Plane::new(clock.clone(), vec![Reply::to(GET, None, Duration::ZERO)]);
        let called = call(
            &mut plane,
            &rules(20.0, 60.0, None),
            &mut record,
            &words(),
            Some(110.0),
        );
        let napped = rules(20.0, 60.0, None).nap(&mut clock, &mut record, &[Some(110.0)]);
        if failing {
            let Err(Failure::System(error)) = napped else {
                panic!("{napped:?} is a system error");
            };
            assert_eq!(error.to_string(), "[Errno 5] Input/output error");
            assert!(clock.sleeps().is_empty(), "no sleep follows");
            assert!(matches!(called, Err(Failure::System(_))), "{called:?}");
            assert!(plane.calls.log.is_empty(), "no call follows");
        } else {
            assert_eq!(napped, Ok(()));
            assert_eq!(clock.sleeps(), [Duration::from_secs(10)]);
            assert_eq!(called, Ok(None));
            assert_eq!(plane.calls.log.len(), 1, "the control calls");
            assert_eq!(plane.calls.log[0].limit, duration(10.0));
        }
    }
}

/// A second call toward the same deadline gets what the first left of the window: no retry
/// restarts it. A signal delivered during an armed call ends it there.
#[test]
fn a_retry_keeps_its_window_and_a_signal_ends_an_armed_call() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let clock = Clock::at(100.0);
    let reply = |takes| Reply::to(GET, None, takes);
    let mut plane = Plane::new(
        clock.clone(),
        vec![reply(Duration::from_secs(3)), reply(Duration::ZERO)],
    );
    let deadlines = rules(2.0, 60.0, None);
    for _ in 0..2 {
        call(&mut plane, &deadlines, &mut record, &words(), Some(110.0)).expect("the call ends");
    }
    let limits: Vec<Duration> = plane.calls.log.iter().map(|called| called.limit).collect();
    assert_eq!(limits, [duration(10.0), duration(7.0)]);

    let store = crate::fis_support::delivered();
    let clock = Clock::at(100.0);
    clock.signal_at(101.0, Signal::Terminate, store);
    let mut plane = Plane::new(clock.clone(), vec![reply(Duration::from_secs(5))]);
    let mut record = Record::new(store);
    record.arm();
    assert_eq!(
        call(&mut plane, &deadlines, &mut record, &words(), None),
        Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
    );
    assert_eq!(
        clock.now(),
        nanoseconds(101.0),
        "the call ends at the signal"
    );
}

/// A reading converts whole seconds exactly and divides any other count of nanoseconds by 1e9; a
/// length is the seconds times 1e9 rounded up to a whole nanosecond, zero for zero, a negative value
/// and NaN, and [`Duration::MAX`] past the range of `u64` nanoseconds.
#[test]
fn readings_and_lengths_convert_with_the_interpreter_s_rounding() {
    assert_eq!(seconds(100_000_000_000), 100.0);
    assert_eq!(seconds(1_500_000_001), 1_500_000_001_f64 / 1e9);
    assert_eq!(seconds(100_200_000_000), 100.2);
    assert_eq!(
        duration(0.200_000_000_000_002_84),
        Duration::from_nanos(200_000_001)
    );
    assert_eq!(duration(2.0), Duration::from_secs(2));
    assert_eq!(duration(1e-10), Duration::from_nanos(1));
    assert_eq!(duration(0.0), Duration::ZERO);
    assert_eq!(duration(-1.0), Duration::ZERO);
    assert_eq!(duration(f64::NAN), Duration::ZERO);
    assert_eq!(duration(1e300), Duration::MAX);
}

/// The rules refuse a poll that is not finite and above zero and a call's seconds that are not
/// finite and at least zero; a poll above zero and a call of zero are admitted.
#[test]
fn the_rules_refuse_a_poll_or_a_call_that_has_no_finite_length() {
    for (poll, call_seconds, admitted) in [
        (0.0, 60.0, false),
        (-1.0, 60.0, false),
        (f64::NAN, 60.0, false),
        (f64::INFINITY, 60.0, false),
        (2.0, f64::NAN, false),
        (2.0, f64::NEG_INFINITY, false),
        (1e-9, 0.0, true),
        (2.0, -5.0, false),
        (2.0, 0.0, true),
    ] {
        let made = Deadlines::new(poll, call_seconds);
        assert_eq!(made.is_ok(), admitted, "{poll} {call_seconds}");
        if !admitted {
            assert!(
                matches!(made, Err(Failure::Refused(_))),
                "{poll} {call_seconds}"
            );
        }
    }
}

/// A loop that leaves only on a reading past its deadline and polls toward it ends at the deadline
/// when each reading moves the clock by a step: the last poll is cut at the deadline, and the next
/// reading is past it. With no step the clock stands at the deadline, so the case bounds its
/// own loop and sees it go on.
#[test]
fn a_loop_of_polls_ends_at_its_deadline_once_readings_move_the_clock() {
    let delivered = Delivered::new();
    for step in [Duration::from_millis(1), Duration::ZERO] {
        let mut clock = Clock::at(100.0);
        clock.step(step);
        let mut record = Record::new(&delivered);
        let deadlines = rules(2.0, 60.0, None);
        let deadline = deadlines.window(&clock, 5.0).expect("the clock reads");
        let mut polls = 0;
        while clock.monotonic_ns().map(seconds).expect("the clock reads") <= deadline && polls < 100
        {
            deadlines
                .nap(&mut clock, &mut record, &[Some(deadline)])
                .expect("the poll sleeps");
            polls += 1;
        }
        if step.is_zero() {
            assert_eq!(
                polls, 100,
                "a clock that stands at the deadline keeps the loop going"
            );
            assert_eq!(clock.now(), nanoseconds(105.0));
        } else {
            assert_eq!(polls, 3, "three polls end the loop");
            assert!(
                clock.now() > nanoseconds(105.0),
                "the loop ends past its deadline"
            );
            assert_eq!(
                clock.sleeps(),
                [
                    Duration::from_secs(2),
                    Duration::from_secs(2),
                    Duration::from_millis(994)
                ],
                "the last poll is cut at the deadline"
            );
        }
    }
}

/// A reply the plane gives within the call's limit is the call's reply, and one that takes longer is
/// none, the call taking its whole limit.
#[test]
fn a_reply_longer_than_its_limit_is_no_reply() {
    let delivered = Delivered::new();
    let reply = |takes| Reply::to(GET, Some(Value::Bool(true)), takes);
    let clock = Clock::at(100.0);
    let mut plane = Plane::new(
        clock.clone(),
        vec![
            reply(Duration::from_secs(3)),
            reply(Duration::from_secs(30)),
        ],
    );
    let mut record = Record::new(&delivered);
    let deadlines = rules(2.0, 10.0, None);
    assert_eq!(
        call(&mut plane, &deadlines, &mut record, &words(), None),
        Ok(Some(Value::Bool(true)))
    );
    assert_eq!(clock.now(), nanoseconds(103.0));
    assert_eq!(
        call(&mut plane, &deadlines, &mut record, &words(), None),
        Ok(None)
    );
    assert_eq!(clock.now(), nanoseconds(113.0));
}

/// Each cut reads the clock in its order, the phase's deadline first: on a clock each reading moves
/// by 1 s, a phase deadline at 103 s and a run deadline at 101 s leave a sleep of zero and no call,
/// the run's reading coming second. Control: the same deadlines on a clock that stands leave a
/// sleep of 1 s and a call of 1 s.
#[test]
fn the_cuts_read_the_clock_phase_first() {
    let delivered = Delivered::new();
    for step in [Duration::from_secs(1), Duration::ZERO] {
        let mut napped = Clock::at(100.0);
        napped.step(step);
        let mut record = Record::new(&delivered);
        rules(20.0, 60.0, Some(101.0))
            .nap(&mut napped, &mut record, &[Some(103.0)])
            .expect("the poll sleeps");
        let slept = if step.is_zero() {
            Duration::from_secs(1)
        } else {
            Duration::ZERO
        };
        assert_eq!(napped.sleeps(), [slept], "step {step:?}");
        assert_eq!(napped.readings(), 2, "step {step:?}");
        let clock = Clock::at(100.0);
        clock.step(step);
        let mut plane = Plane::new(clock.clone(), vec![Reply::to(GET, None, Duration::ZERO)]);
        call(
            &mut plane,
            &rules(20.0, 60.0, Some(101.0)),
            &mut record,
            &words(),
            Some(103.0),
        )
        .expect("the call ends");
        let limits: Vec<Duration> = plane.calls.log.iter().map(|called| called.limit).collect();
        if step.is_zero() {
            assert_eq!(
                limits,
                [Duration::from_secs(1)],
                "the control calls for 1 s"
            );
        } else {
            assert!(
                limits.is_empty(),
                "the run's cut, read second, leaves no call: {limits:?}"
            );
            assert_eq!(clock.readings(), 2);
        }
    }
}

/// A poll whose sleep passes the clock's range of 2^63 - 1 nanoseconds is refused with no
/// sleep. Control: the same poll cut by a deadline sleeps to it.
#[test]
fn a_sleep_past_the_clock_s_range_is_refused() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for deadline in [None, Some(110.0)] {
        let mut clock = Clock::at(100.0);
        let napped = rules(1e10, 60.0, None).nap(&mut clock, &mut record, &[deadline]);
        match deadline {
            None => {
                assert!(matches!(napped, Err(Failure::Refused(_))), "{napped:?}");
                assert!(clock.sleeps().is_empty(), "no sleep is made");
            }
            Some(_) => {
                assert_eq!(napped, Ok(()));
                assert_eq!(clock.sleeps(), [Duration::from_secs(10)]);
            }
        }
    }
}

/// A reply of JSON `null` is no reply, through `call` and from the plane itself; a reply of `false`
/// is a reply.
#[test]
fn a_null_reply_is_no_reply() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for (reply, read) in [
        (Value::Null, None),
        (Value::Bool(false), Some(Value::Bool(false))),
    ] {
        let mut plane = Plane::new(
            Clock::at(100.0),
            vec![Reply::to(GET, Some(reply), Duration::ZERO)],
        );
        let got = call(
            &mut plane,
            &rules(2.0, 60.0, None),
            &mut record,
            &words(),
            None,
        );
        assert_eq!(got, Ok(read.clone()));
        let mut plane = Plane::new(
            Clock::at(100.0),
            vec![Reply::to(
                GET,
                Some(read.clone().unwrap_or(Value::Null)),
                Duration::ZERO,
            )],
        );
        let raw = plane.call(&mut record, &words(), Duration::from_secs(1));
        assert_eq!(raw, Ok(read), "the plane's own reply");
    }
}

/// A seam whose call and start read no record and count each time they are asked.
struct Unread {
    clock: Clock,
    asked: usize,
    started: usize,
    reply: Option<Value>,
}

impl Unread {
    fn at(seconds: f64) -> Self {
        Self {
            clock: Clock::at(seconds),
            asked: 0,
            started: 0,
            reply: None,
        }
    }
}

impl Seam for Unread {
    type Clocks = Clock;
    type Case = Case;

    fn call(
        &mut self,
        _: &mut Record<'_>,
        _: &[OsString],
        _: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        self.asked += 1;
        Ok(self.reply.clone())
    }

    fn clocks(&mut self) -> &mut Clock {
        &mut self.clock
    }

    fn start(&mut self, _: &Launch<'_>) -> io::Result<Case> {
        self.started += 1;
        Ok(Case::new(self.clock.clone()).0)
    }
}

/// A signal stored under an armed record ends a call before the seam is asked, on a seam that reads
/// no record itself, and also where the deadline already passed, so the limit makes no call; a
/// start through `start` takes no case. Control: with no signal the call is asked and the start
/// made, and the passed deadline gives no reply.
#[test]
fn a_stored_signal_ends_a_call_before_the_seam_is_asked() {
    let log = File::open("/dev/null").expect("the log opens");
    let lane = [OsString::from("lane")];
    let launch = Launch {
        words: &lane,
        environment: &[],
        log: &log,
        reservation: None,
    };
    for signalled in [true, false] {
        let store = crate::fis_support::delivered();
        let arm = |record: &mut Record<'_>| {
            if signalled {
                store.deliver(Signal::Interrupt);
            }
            record.arm();
        };
        let mut record = Record::new(store);
        let mut seam = Unread::at(100.0);
        let interrupted = Err(Failure::Interrupted(Interrupted(Signal::Interrupt)));
        arm(&mut record);
        let got = call(
            &mut seam,
            &rules(2.0, 60.0, None),
            &mut record,
            &words(),
            None,
        );
        if signalled {
            assert_eq!(got, interrupted);
        } else {
            assert_eq!(got, Ok(None));
        }
        assert_eq!(seam.asked, usize::from(!signalled));
        arm(&mut record);
        let passed = call(
            &mut seam,
            &rules(2.0, 60.0, None),
            &mut record,
            &words(),
            Some(90.0),
        );
        if signalled {
            assert_eq!(passed, interrupted, "a passed deadline raises first");
        } else {
            assert_eq!(passed, Ok(None), "a passed deadline makes no call");
        }
        assert_eq!(seam.asked, usize::from(!signalled));
        arm(&mut record);
        let started = start(&mut seam, &mut record, &launch);
        assert_eq!(started.is_err(), signalled);
        assert_eq!(seam.started, usize::from(!signalled));
    }
}

/// A signal stored during the limit's clock read takes precedence over both a request to the seam
/// and deadline expiry.
#[test]
fn a_signal_stored_during_the_limit_s_reading_ends_the_call_unasked() {
    for signalled in [true, false] {
        for (deadline, asked) in [(110.0, 1), (90.0, 0)] {
            let store = crate::fis_support::delivered();
            let clock = Clock::at(100.0);
            clock.step(Duration::from_secs(1));
            if signalled {
                clock.signal_at(100.5, Signal::Interrupt, store);
            }
            assert_eq!(store.stored(), None, "the store is empty at the start");
            let mut record = Record::new(store);
            record.arm();
            let mut seam = Unread::at(100.0);
            seam.clock = clock;
            let got = call(
                &mut seam,
                &rules(2.0, 60.0, None),
                &mut record,
                &words(),
                Some(deadline),
            );
            let case = format!("signalled {signalled}, deadline {deadline}");
            if signalled {
                assert_eq!(
                    got,
                    Err(Failure::Interrupted(Interrupted(Signal::Interrupt))),
                    "{case}"
                );
                assert_eq!(seam.asked, 0, "{case}: the seam is asked nothing");
            } else {
                assert_eq!(got, Ok(None), "{case}");
                assert_eq!(seam.asked, asked, "{case}: the control");
            }
            assert_eq!(seam.clock.readings(), 1, "{case}: one cut, one reading");
        }
    }
}

/// A call whose limit passes 2,147,483,647 ms, the range of the call's timeout, is refused with no
/// call. Control: a limit of exactly that range is asked.
#[test]
fn a_call_past_the_timeout_s_range_is_refused() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for (seconds, asked) in [(2_147_483.647, true), (2_147_483.648, false)] {
        let mut seam = Unread::at(100.0);
        let got = call(
            &mut seam,
            &rules(2.0, seconds, None),
            &mut record,
            &words(),
            None,
        );
        if asked {
            assert_eq!(got, Ok(None), "{seconds}");
        } else {
            assert!(matches!(got, Err(Failure::Refused(_))), "{got:?}");
        }
        assert_eq!(seam.asked, usize::from(asked), "{seconds}");
    }
}

/// A cut call takes its limit and then the time its child takes to be stopped and reaped, so a
/// retry toward one deadline gets less time. Control: with no teardown the retry gets the rest.
#[test]
fn a_cut_call_takes_its_teardown_before_the_retry() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for (teardown, second) in [(Duration::ZERO, 2), (Duration::from_secs(1), 1)] {
        let mut plane = Plane::new(
            Clock::at(100.0),
            vec![
                Reply::to(GET, None, Duration::from_secs(20)).torn_down_in(teardown),
                Reply::to(GET, None, Duration::ZERO),
            ],
        );
        let rules = rules(2.0, 4.0, None);
        for _ in 0..2 {
            call(&mut plane, &rules, &mut record, &words(), Some(106.0)).expect("the call ends");
        }
        let limits: Vec<Duration> = plane.calls.log.iter().map(|called| called.limit).collect();
        assert_eq!(
            limits,
            [Duration::from_secs(4), Duration::from_secs(second)],
            "{teardown:?}"
        );
    }
}

/// On a clock at 100 s with a deadline at 100.2 s, `call` passes the seam a limit of 200000001 ns,
/// credits a reply at 200000000 ns and returns `Ok(None)` at the rounded limit of 200000001 ns.
#[test]
fn a_call_s_limit_is_rounded_up_to_a_whole_nanosecond() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for (takes, credited) in [(200_000_000, true), (200_000_001, false)] {
        let mut plane = Plane::new(
            Clock::at(100.0),
            vec![Reply::to(
                GET,
                Some(Value::Bool(true)),
                Duration::from_nanos(takes),
            )],
        );
        let got = call(
            &mut plane,
            &rules(2.0, 60.0, None),
            &mut record,
            &words(),
            Some(100.2),
        );
        assert_eq!(
            plane.calls.log[0].limit,
            Duration::from_nanos(200_000_001),
            "{takes}"
        );
        assert_eq!(got, Ok(credited.then_some(Value::Bool(true))), "{takes}");
    }
}

#[test]
fn a_null_from_a_seam_that_passes_it_on_is_read_as_none() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for (reply, read) in [
        (Value::Null, None),
        (Value::Bool(false), Some(Value::Bool(false))),
    ] {
        let mut seam = Unread::at(100.0);
        seam.reply = Some(reply.clone());
        let got = call(
            &mut seam,
            &rules(2.0, 60.0, None),
            &mut record,
            &words(),
            None,
        );
        assert_eq!(got, Ok(read), "{reply:?}");
        assert_eq!(seam.asked, 1, "{reply:?}: the seam is asked once");
    }
}

/// For an armed record, `nap` gives a stored signal precedence over an out-of-range poll interval.
#[test]
fn a_stored_signal_ends_a_poll_past_the_clock_s_range_as_an_interruption() {
    for signalled in [true, false] {
        let store = delivered();
        if signalled {
            store.deliver(Signal::Terminate);
        }
        let mut record = Record::new(store);
        record.arm();
        let mut clock = Clock::at(100.0);
        let napped = rules(1e10, 60.0, None).nap(&mut clock, &mut record, &[]);
        if signalled {
            assert_eq!(
                napped,
                Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
            );
        } else {
            assert!(matches!(napped, Err(Failure::Refused(_))), "{napped:?}");
        }
        assert!(clock.sleeps().is_empty(), "signalled {signalled}");
    }
}

/// `Deadlines::limit` admits a call of 2,147,483,647 ms and refuses the next double above it,
/// which `duration` converts to one nanosecond above the cap, and a call one millisecond longer.
#[test]
fn the_call_s_cap_holds_to_the_nanosecond() {
    let cap = 2_147_483.647_f64;
    let above = f64::from_bits(cap.to_bits() + 1);
    let longest = Duration::from_millis(2_147_483_647);
    assert_eq!(duration(cap), longest);
    assert_eq!(duration(above), longest + Duration::from_nanos(1));
    assert_eq!(duration(2_147_483.648), longest + Duration::from_millis(1));
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for (seconds, admitted) in [(cap, true), (above, false), (2_147_483.648, false)] {
        let rules = rules(2.0, seconds, None);
        let limit = rules.limit(&Clock::at(100.0), None);
        if admitted {
            assert_eq!(limit, Ok(Some(longest)), "{seconds}");
        } else {
            assert!(
                matches!(limit, Err(Failure::Refused(_))),
                "{seconds}: {limit:?}"
            );
        }
        let mut seam = Unread::at(100.0);
        let got = call(&mut seam, &rules, &mut record, &words(), None);
        assert_eq!(got.is_ok(), admitted, "{seconds}: {got:?}");
        assert_eq!(seam.asked, usize::from(admitted), "{seconds}");
    }
}
