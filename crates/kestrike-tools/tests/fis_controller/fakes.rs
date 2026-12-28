//! The fakes of the seam behave as the real plane does on the inputs a phase gives them: a case ends
//! when the test sets, a wait within a bound returns at the end or at the bound, SIGKILL ends a case
//! that runs, and a start hands out the cases held in order.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::fis_controller::{self, Case as _, Failure, Launch, Seam};
use kestrike_tools::hardware_host::{Clocks, POLL, System, reserve_host};
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::Value;

use crate::fis_support::calls::Reply;
use crate::fis_support::case::Case;
use crate::fis_support::clock::{Clock, copied, nanoseconds};
use crate::fis_support::delivered;
use crate::fis_support::plane::Plane;
use crate::fis_support::starts::{Gives, Started, added, bases, unlaunchable};

/// A wait returns the case's end once the clock reaches it, else none after its whole bound; a case
/// ended at once reads as ended with no time passing.
#[test]
fn a_case_ends_when_the_test_sets_and_a_wait_stops_at_its_bound() {
    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock.clone());
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    handle.end_at(103.0, 0);
    assert_eq!(case.ended().expect("the check runs"), None);
    assert_eq!(case.wait(&mut record, Duration::from_secs(2)), Ok(None));
    assert_eq!(clock.now(), nanoseconds(102.0), "the wait takes its bound");
    assert_eq!(case.wait(&mut record, Duration::from_secs(5)), Ok(Some(0)));
    assert_eq!(
        clock.now(),
        nanoseconds(103.0),
        "the wait ends at the case's end"
    );
    let (mut other, ended) = Case::new(clock.clone());
    ended.end(2);
    assert_eq!(other.ended().expect("the check runs"), Some(2));
    assert_eq!(other.wait(&mut record, Duration::from_secs(5)), Ok(Some(2)));
    assert_eq!(
        clock.now(),
        nanoseconds(103.0),
        "an ended case's wait takes no time"
    );
}

/// SIGTERM is logged and leaves the case running; SIGKILL ends it with `-9`, and a case that ended
/// first keeps its own code.
#[test]
fn sigkill_ends_a_running_case_and_sigterm_is_logged() {
    let clock = Clock::at(100.0);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let (mut case, handle) = Case::new(clock.clone());
    case.terminate().expect("the signal is sent");
    assert_eq!(
        case.ended().expect("the check runs"),
        None,
        "SIGTERM ends nothing"
    );
    assert_eq!(case.kill(&mut record), Ok(-9));
    assert_eq!(handle.signals(), ["SIGTERM", "SIGKILL"]);
    let (mut done, ended) = Case::new(clock);
    ended.end(0);
    assert_eq!(done.kill(&mut record), Ok(0));
}

/// A signal set inside a wait ends an armed wait at its time and leaves an unarmed one its bound.
#[test]
fn a_signal_in_a_wait_ends_it_while_armed() {
    for armed in [true, false] {
        let store = delivered();
        let clock = Clock::at(100.0);
        clock.signal_at(101.0, Signal::Interrupt, store);
        let (mut case, _) = Case::new(clock.clone());
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let waited = case.wait(&mut record, Duration::from_secs(4));
        if armed {
            assert_eq!(
                waited,
                Err(Failure::Interrupted(Interrupted(Signal::Interrupt)))
            );
            assert_eq!(clock.now(), nanoseconds(101.0));
        } else {
            assert_eq!(waited, Ok(None));
            assert_eq!(clock.now(), nanoseconds(104.0));
        }
    }
}

/// Each start hands out the next case held for its launch and logs its words, environment and
/// reservation; a case writes to its log while it runs and not once it ended; with none held the
/// start fails.
#[test]
fn a_start_hands_out_the_cases_held_in_order() {
    let scratch = crate::fis_support::Folder::new("fakes-starts");
    let clock = Clock::at(100.0);
    let mut plane = Plane::new(clock.clone(), Vec::new());
    let (first, one) = Case::new(clock.clone());
    let (second, two) = Case::new(clock.clone());
    let run = Started::of(&["lane", "run"], &[("KESTRIKE_FIS_STARTED", "/m")], true);
    let plain = Started::of(&["lane", "plain"], &[], false);
    plane.hold(first, run.clone());
    plane.hold(second, plain.clone());
    assert_eq!(plane.starts.left(), 2);
    let log_path = scratch.path().join("case.log");
    let log = File::create(&log_path).expect("the log opens");
    let words: Vec<OsString> = ["lane", "run"].iter().map(OsString::from).collect();
    let plain_words: Vec<OsString> = ["lane", "plain"].iter().map(OsString::from).collect();
    let environment = [(OsString::from("KESTRIKE_FIS_STARTED"), OsString::from("/m"))];
    let reservation = reserve_host(scratch.path())
        .expect("the lock opens")
        .expect("the host is free");
    let reserved = Launch {
        words: &words,
        base: &[],
        environment: &environment,
        log: &log,
        reservation: Some(&reservation),
    };
    let plain_launch = Launch {
        words: &plain_words,
        base: &[],
        environment: &[],
        log: &log,
        reservation: None,
    };
    let mut started = plane.start(&reserved).expect("a case is held");
    let mut next = plane.start(&plain_launch).expect("a second case is held");
    one.output(b"receipt line\n")
        .expect("the case writes its log");
    one.end(4);
    two.end(5);
    assert_eq!(
        started.ended().expect("the check runs"),
        Some(4),
        "the first held is first"
    );
    assert_eq!(next.ended().expect("the check runs"), Some(5));
    let late = one
        .output(b"late\n")
        .expect_err("an ended case writes nothing");
    assert_eq!(late.raw_os_error(), Some(libc::EBADF));
    assert_eq!(
        fs::read_to_string(&log_path).expect("reads"),
        "receipt line\n"
    );
    assert!(plane.start(&plain_launch).is_err(), "no case is left");
    assert_eq!(plane.starts.left(), 0);
    assert_eq!(plane.starts.log, [run, plain.clone(), plain]);
}

/// A start whose launch is not the one the next held case answers stops the case before the case is
/// taken. Control: the same case held for that launch starts.
#[test]
#[should_panic(expected = "the held case answers this start's launch")]
fn a_start_of_another_launch_takes_no_case() {
    let clock = Clock::at(100.0);
    let mut plane = Plane::new(clock.clone(), Vec::new());
    plane.hold(
        Case::new(clock.clone()).0,
        Started::of(&["lane", "run"], &[], false),
    );
    let log = File::open("/dev/null").expect("the log opens");
    let control: Vec<OsString> = ["lane", "run"].iter().map(OsString::from).collect();
    let launch = |words| Launch {
        words,
        base: &[],
        environment: &[],
        log: &log,
        reservation: None,
    };
    plane
        .start(&launch(&control))
        .expect("the held launch starts");
    plane.hold(
        Case::new(clock).0,
        Started::of(&["lane", "run"], &[], false),
    );
    let other: Vec<OsString> = ["lane", "other"].iter().map(OsString::from).collect();
    let _ = plane.start(&launch(&other));
}

/// Each launch of the table the real start's cases share fails before a case is taken, with the
/// real start's error, and takes no case; the control takes the case.
#[test]
fn an_unlaunchable_start_takes_no_case() {
    let log = File::open("/dev/null").expect("the log opens");
    for (label, words, environment, gives) in unlaunchable(&[OsString::from("lane")]) {
        let clock = Clock::at(100.0);
        let mut plane = Plane::new(clock.clone(), Vec::new());
        let expected = Started {
            words: words.clone(),
            environment: environment.clone(),
            reserved: false,
        };
        plane.hold(Case::new(clock).0, expected);
        let started = plane.start(&Launch {
            words: &words,
            base: &[],
            environment: &environment,
            log: &log,
            reservation: None,
        });
        let got = match started {
            Ok(_) => Gives::Starts,
            Err(error) => match error.raw_os_error() {
                Some(errno) => Gives::Errno(errno),
                None => Gives::Kind(error.kind()),
            },
        };
        assert_eq!(got, gives, "{label}");
        assert_eq!(
            plane.starts.left(),
            usize::from(gives != Gives::Starts),
            "{label}"
        );
    }
}

#[test]
fn a_base_the_real_start_refuses_takes_no_case_from_the_fake_start() {
    let log = File::open("/dev/null").expect("the log opens");
    let words = [OsString::from("lane")];
    let added = added();
    for (label, base, starts) in bases() {
        let clock = Clock::at(100.0);
        let mut plane = Plane::new(clock.clone(), Vec::new());
        plane.hold(
            Case::new(clock).0,
            Started {
                words: words.to_vec(),
                environment: added.to_vec(),
                reserved: false,
            },
        );
        let started = plane.start(&Launch {
            words: &words,
            base: &base,
            environment: &added,
            log: &log,
            reservation: None,
        });
        assert_eq!(started.is_ok(), starts, "{label}");
        if !starts {
            let error = started.err().expect("refused");
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{label}");
        }
        assert_eq!(plane.starts.left(), usize::from(!starts), "{label}");
    }
}

/// A start whose words or environment hold a NUL byte fails with `InvalidInput` and hands out no
/// case; a call whose words hold one gives no reply and takes none. Control: the same start and
/// call without the byte succeed.
#[test]
fn a_nul_byte_in_a_start_or_a_call_starts_nothing() {
    for nul in [true, false] {
        let clock = Clock::at(100.0);
        let get = ["fis", "get-experiment", "--id", "EXP1"];
        let mut plane = Plane::new(
            clock.clone(),
            vec![Reply::to(&get, Some(Value::Bool(true)), Duration::ZERO)],
        );
        let word = if nul { "la\0ne" } else { "lane" };
        plane.hold(Case::new(clock).0, Started::of(&[word], &[], false));
        let log = File::open("/dev/null").expect("the log opens");
        let words = [OsString::from(word)];
        let launch = Launch {
            words: &words,
            base: &[],
            environment: &[],
            log: &log,
            reservation: None,
        };
        let started = plane.start(&launch);
        assert_eq!(started.is_err(), nul);
        let id = if nul { "EX\0P1" } else { "EXP1" };
        let words = get_experiment(id);
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let reply = plane.call(&mut record, &words, Duration::from_secs(1));
        assert_eq!(reply, Ok((!nul).then_some(Value::Bool(true))));
        assert_eq!(
            plane.calls.left(),
            usize::from(nul),
            "a NUL call takes no reply"
        );
    }
}

/// Each of a handle's setters, on its own case, leaves a case that ended as it is: an end the clock
/// reached settles first. Control: a setter on a case with no end sets it.
#[test]
fn a_handle_never_rewrites_an_end_that_came() {
    for setter in ["end", "end_at", "close_on_sigterm"] {
        let clock = Clock::at(100.0);
        let (mut case, handle) = Case::new(clock.clone());
        handle.end_at(101.0, 0);
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        clock
            .pass(&mut record, Duration::from_secs(2))
            .expect("time passes");
        match setter {
            "end" => handle.end(3),
            "end_at" => handle.end_at(110.0, 4),
            _ => handle.close_on_sigterm(0.0, 5),
        }
        case.terminate().expect("the signal is sent");
        assert_eq!(case.ended().expect("the check runs"), Some(0), "{setter}");
    }
    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock.clone());
    handle.end_at(110.0, 4);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    clock
        .pass(&mut record, Duration::from_secs(11))
        .expect("time passes");
    assert_eq!(
        case.ended().expect("the check runs"),
        Some(4),
        "the control"
    );
}

/// Once SIGKILL is sent, no setter and no SIGTERM changes the case's end: each of `end`, `end_at`
/// and an earlier close on SIGTERM, on its own case after an interrupted kill, leaves `-9` at 101 s.
/// Control: the same setter with no kill sent ends the case its own way.
#[test]
fn a_pending_kill_is_kept_through_every_setter() {
    for setter in ["end", "end_at", "terminate", "closing"] {
        for killed in [true, false] {
            let store = crate::fis_support::delivered();
            let clock = Clock::at(100.0);
            let (mut case, handle) = Case::new(clock.clone());
            handle.die_after_sigkill(1.0);
            if setter == "closing" {
                handle.close_on_sigterm(0.1, 5);
            }
            if killed {
                clock.signal_at(100.5, Signal::Terminate, store);
                let mut record = Record::new(store);
                record.arm();
                assert!(case.kill(&mut record).is_err(), "{setter}: the kill is cut");
            }
            match setter {
                "end" => handle.end(3),
                "end_at" => handle.end_at(100.7, 4),
                "closing" => case.terminate().expect("the signal is sent"),
                _ => {
                    handle.close_on_sigterm(0.1, 5);
                    case.terminate().expect("the signal is sent");
                }
            }
            let mut unarmed = Record::new(store);
            let code = case.wait(&mut unarmed, Duration::from_secs(5));
            let own = match setter {
                "end" => 3,
                "end_at" => 4,
                _ => 5,
            };
            assert_eq!(
                code,
                Ok(Some(if killed { -9 } else { own })),
                "{setter} {killed}"
            );
            if killed {
                assert_eq!(clock.now(), nanoseconds(101.0), "{setter}");
            }
        }
    }
}

/// A kill whose case dies a delay after SIGKILL waits for that end; a signal raised in that wait
/// leaves the case running until the clock reaches it.
#[test]
fn an_interrupted_kill_leaves_a_slow_case_running_until_it_dies() {
    let store = crate::fis_support::delivered();
    let clock = Clock::at(100.0);
    clock.signal_at(100.5, Signal::Terminate, store);
    let (mut case, handle) = Case::new(clock.clone());
    handle.die_after_sigkill(1.0);
    let mut record = Record::new(store);
    record.arm();
    assert_eq!(
        case.kill(&mut record),
        Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
    );
    assert_eq!(
        case.ended().expect("the check runs"),
        None,
        "the case runs on"
    );
    let mut unarmed = Record::new(store);
    assert_eq!(
        case.wait(&mut unarmed, Duration::from_secs(5)),
        Ok(Some(-9))
    );
    assert_eq!(clock.now(), nanoseconds(101.0));
}

/// A delay set after an interrupted kill leaves the end where the first SIGKILL put it: a second
/// kill returns `Ok(-9)` at 105 s. If both delay settings precede the first SIGKILL, the case ends
/// at 101 s.
#[test]
fn a_pending_kill_keeps_the_delay_it_was_sent_under() {
    for killed in [true, false] {
        let store = crate::fis_support::delivered();
        let clock = Clock::at(100.0);
        let (mut case, handle) = Case::new(clock.clone());
        handle.die_after_sigkill(5.0);
        if killed {
            clock.signal_at(100.5, Signal::Terminate, store);
            let mut record = Record::new(store);
            record.arm();
            assert_eq!(
                case.kill(&mut record),
                Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
            );
        }
        handle.die_after_sigkill(1.0);
        let mut unarmed = Record::new(store);
        assert_eq!(case.kill(&mut unarmed), Ok(-9), "killed {killed}");
        let end = if killed { 105.0 } else { 101.0 };
        assert_eq!(clock.now(), nanoseconds(end), "killed {killed}");
    }
}

/// For a cut call, an armed record reports `Interrupted(Signal::Terminate)` after teardown if
/// `Signal::Terminate` arrives during teardown; an unarmed record keeps the signal stored and the
/// call returns `Ok(None)`.
#[test]
fn a_signal_in_a_cut_call_s_teardown_ends_the_call_while_armed() {
    for (armed, signalled) in [(true, true), (false, true), (true, false)] {
        let store = delivered();
        let clock = Clock::at(100.0);
        if signalled {
            clock.signal_at(101.5, Signal::Terminate, store);
        }
        let get = ["fis", "get-experiment", "--id", "EXP1"];
        let reply = Reply::to(&get, None, Duration::from_secs(20));
        let mut plane = Plane::new(
            clock.clone(),
            vec![reply.torn_down_in(Duration::from_secs(1))],
        );
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let words: Vec<OsString> = get
            .iter()
            .chain(&["--region", "r-1", "--output", "json"])
            .map(OsString::from)
            .collect();
        let called = plane.call(&mut record, &words, Duration::from_secs(1));
        let case = format!("armed {armed}, signalled {signalled}");
        let raised = armed && signalled;
        if raised {
            assert_eq!(called, Err(Interrupted(Signal::Terminate)), "{case}");
        } else {
            assert_eq!(called, Ok(None), "{case}");
        }
        assert_eq!(clock.now(), nanoseconds(102.0), "{case}");
        assert_eq!(
            store.stored(),
            (signalled && !raised).then_some(Signal::Terminate),
            "{case}: an unraised signal stays stored"
        );
    }
}

/// A kill ends the case with `-9` at once under the fake's default of no delay after SIGKILL: a later
/// end never replaces it, and a signal raised during the kill's wait leaves that end in place. A real
/// child may still run after an interrupted kill, as the delayed row shows.
#[test]
fn a_killed_case_stays_killed() {
    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock.clone());
    handle.end_at(101.0, 0);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    assert_eq!(case.kill(&mut record), Ok(-9));
    assert_eq!(case.wait(&mut record, Duration::from_secs(5)), Ok(Some(-9)));
    assert_eq!(
        case.ended().expect("the check runs"),
        Some(-9),
        "a later end changes nothing"
    );

    let store = crate::fis_support::delivered();
    store.deliver(Signal::Terminate);
    let (mut case, _) = Case::new(clock);
    let mut record = Record::new(store);
    record.arm();
    assert_eq!(
        case.kill(&mut record),
        Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
    );
    assert_eq!(
        case.ended().expect("the check runs"),
        Some(-9),
        "the interrupted kill stands"
    );
}

/// SIGTERM ends a case the test set to close on it, after the delay; a case that ended gets no
/// signal at all.
#[test]
fn sigterm_closes_a_case_set_to_close_and_an_ended_case_gets_no_signal() {
    let clock = Clock::at(100.0);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let (mut case, handle) = Case::new(clock.clone());
    handle.close_on_sigterm(2.0, 0);
    assert_eq!(
        case.ended().expect("the check runs"),
        None,
        "no SIGTERM, no close"
    );
    case.terminate().expect("the signal is sent");
    assert_eq!(case.wait(&mut record, Duration::from_secs(5)), Ok(Some(0)));
    assert_eq!(clock.now(), nanoseconds(102.0));
    case.terminate().expect("nothing is sent");
    assert_eq!(case.kill(&mut record), Ok(0));
    assert_eq!(
        handle.signals(),
        ["SIGTERM"],
        "an ended case gets no signal"
    );
}

/// A call under an armed record with a signal stored, or set for a time the clock already passed,
/// raises before it is logged or takes a reply; the control with no signal logs the call and takes
/// its reply.
#[test]
fn a_call_under_a_stored_signal_raises_before_it_is_made() {
    for arm in ["stored", "due", "none"] {
        let store = delivered();
        let clock = Clock::at(100.0);
        match arm {
            "stored" => store.deliver(Signal::Interrupt),
            "due" => clock.signal_at(99.0, Signal::Interrupt, store),
            _ => {}
        }
        let get = ["fis", "get-experiment", "--id", "EXP1"];
        let mut plane = Plane::new(clock, vec![Reply::to(&get, None, Duration::ZERO)]);
        let mut record = Record::new(store);
        record.arm();
        let words: Vec<OsString> = get
            .iter()
            .chain(&["--region", "r-1", "--output", "json"])
            .map(OsString::from)
            .collect();
        let called = plane.call(&mut record, &words, Duration::from_secs(1));
        let signalled = arm != "none";
        assert_eq!(called.is_err(), signalled, "{arm}");
        assert_eq!(plane.calls.log.len(), usize::from(!signalled), "{arm}");
        assert_eq!(plane.calls.left(), usize::from(signalled), "{arm}");
    }
}

/// What a clock of a phase does, run over the fake clock and the system's: readings never go back,
/// an unarmed sleep runs at least its length and leaves a stored signal stored, an armed record with
/// a signal stored ends the sleep with it and disarms, and a signal delivered 20 ms into an armed
/// sleep of 10 s ends it no earlier than the delivery and well before its length. `deliver` arranges
/// that delivery for the clock it is given.
fn clocks_contract<C: Clocks>(clocks: &mut C, deliver: impl FnOnce(&mut C, &'static Delivered)) {
    let delivered = crate::fis_support::delivered();
    let mut record = Record::new(delivered);
    let length = Duration::from_millis(20);
    let before = clocks.monotonic_ns().expect("the clock reads");
    delivered.deliver(Signal::Hangup);
    clocks
        .sleep(&mut record, length)
        .expect("an unarmed sleep runs its length");
    let after = clocks.monotonic_ns().expect("the clock reads");
    assert!(after >= before + 20_000_000, "{before} to {after}");
    assert_eq!(
        delivered.stored(),
        Some(Signal::Hangup),
        "the signal stays stored"
    );
    record.arm();
    assert_eq!(
        clocks.sleep(&mut record, length),
        Err(Interrupted(Signal::Hangup))
    );
    assert!(!record.is_armed(), "the raise disarms the record");
    let start = clocks.monotonic_ns().expect("the clock reads");
    assert!(start >= after);
    deliver(clocks, delivered);
    record.arm();
    assert_eq!(
        clocks.sleep(&mut record, Duration::from_secs(10)),
        Err(Interrupted(Signal::Terminate))
    );
    let ended = clocks.monotonic_ns().expect("the clock reads");
    assert!(
        ended >= start + 20_000_000,
        "the sleep ends no earlier than the signal"
    );
    assert!(
        ended < start + 5_000_000_000,
        "the sleep ends well before its length"
    );
}

#[test]
fn the_fake_clock_keeps_the_contract_the_system_s_clock_keeps() {
    clocks_contract(&mut System, |_, delivered| {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            delivered.deliver(Signal::Terminate);
        });
    });
    clocks_contract(&mut Clock::at(100.0), |clock, delivered| {
        let at = clock.now() as f64 / 1e9 + 0.02;
        clock.signal_at(at, Signal::Terminate, delivered);
    });
}

#[test]
fn the_fake_clock_fails_the_one_reading_a_case_chooses() {
    let clock = Clock::at(100.0);
    clock.step(Duration::from_secs(1));
    assert_eq!(clock.monotonic_ns().ok(), Some(nanoseconds(100.0)));
    clock.fail_behind(2);
    assert_eq!(clock.monotonic_ns().ok(), Some(nanoseconds(101.0)));
    assert_eq!(clock.monotonic_ns().ok(), Some(nanoseconds(102.0)));
    let failed = clock.monotonic_ns().expect_err("the chosen reading fails");
    assert_eq!(failed.raw_os_error(), Some(libc::EIO));
    assert_eq!(
        clock.now(),
        nanoseconds(103.0),
        "a failed reading takes no step"
    );
    assert_eq!(clock.monotonic_ns().ok(), Some(nanoseconds(103.0)));
    assert_eq!(clock.monotonic_ns().ok(), Some(nanoseconds(104.0)));
    assert_eq!(clock.readings(), 6);
}

/// What a case of a phase does, run over the fake case and over the real case: a running case is
/// not ended, a wait within a bound it outlives returns none, and a kill under a stored signal and an
/// armed record sends SIGKILL before the record's read raises, so a wait behind it reads `-9`; a
/// case set to exit 7 on SIGTERM does so; a case that ended keeps its own code through a kill, and a
/// wait and a kill read the record first even for a case that ended, the raise disarming the record.
/// Each `C` comes with its arrangement: `case` outlives SIGTERM, `closing` exits 7 on SIGTERM, and
/// `end` makes `ended` end with 3. `limit` bounds the two waits for an end the contract expects: the
/// killed case's and the ended case's.
pub(crate) fn case_contract<C: fis_controller::Case>(
    case: &mut C,
    closing: &mut C,
    ended: &mut C,
    end: impl FnOnce(&mut C),
    limit: Duration,
) {
    let delivered = crate::fis_support::delivered();
    let mut record = Record::new(delivered);
    assert_eq!(case.ended().expect("the check runs"), None);
    assert_eq!(case.wait(&mut record, Duration::from_millis(20)), Ok(None));
    delivered.deliver(Signal::Interrupt);
    record.arm();
    assert_eq!(
        case.kill(&mut record),
        Err(Failure::Interrupted(Interrupted(Signal::Interrupt))),
        "the record's read raises behind the kill"
    );
    assert_eq!(
        case.wait(&mut record, limit),
        Ok(Some(-9)),
        "SIGKILL was sent ahead of the read"
    );
    assert_eq!(case.ended().expect("the check runs"), Some(-9));
    closing.terminate().expect("the signal is sent");
    assert_eq!(closing.wait(&mut record, Duration::MAX), Ok(Some(7)));
    end(ended);
    assert_eq!(ended.wait(&mut record, limit), Ok(Some(3)));
    assert_eq!(
        ended.kill(&mut record),
        Ok(3),
        "a kill keeps an ended case's code"
    );
    delivered.deliver(Signal::Interrupt);
    record.arm();
    assert_eq!(
        ended.wait(&mut record, Duration::from_secs(5)),
        Err(Failure::Interrupted(Interrupted(Signal::Interrupt))),
        "the record is read before an ended case's code"
    );
    delivered.deliver(Signal::Interrupt);
    record.arm();
    assert_eq!(
        ended.kill(&mut record),
        Err(Failure::Interrupted(Interrupted(Signal::Interrupt))),
        "the record is read before an ended case's kill returns its code"
    );
    assert!(!record.is_armed(), "the raise disarms the record");
}

#[test]
fn the_fake_case_keeps_the_case_contract() {
    let clock = Clock::at(100.0);
    let (mut closing, close) = Case::new(clock.clone());
    close.close_on_sigterm(0.0, 7);
    let (mut ended, handle) = Case::new(clock.clone());
    case_contract(
        &mut Case::new(clock).0,
        &mut closing,
        &mut ended,
        |_| handle.end(3),
        Duration::from_secs(20),
    );
}

/// SIGTERM never puts off an end the case was set to reach first: a case set to end at 101 s and to
/// close 5 s after SIGTERM, terminated at 100 s, ends at 101 s. Control: with no earlier end it
/// closes at 105 s.
#[test]
fn sigterm_keeps_an_earlier_end() {
    for earlier in [true, false] {
        let clock = Clock::at(100.0);
        let (mut case, handle) = Case::new(clock.clone());
        if earlier {
            handle.end_at(101.0, 0);
        }
        handle.close_on_sigterm(5.0, 0);
        case.terminate().expect("the signal is sent");
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        assert_eq!(case.wait(&mut record, Duration::from_secs(10)), Ok(Some(0)));
        let at = if earlier { 101.0 } else { 105.0 };
        assert_eq!(clock.now(), nanoseconds(at), "earlier {earlier}");
    }
}

/// A signal set for a time a reading's step reaches is delivered at that reading, with no sleep
/// between. Control: a signal set past the readings stays undelivered.
#[test]
fn a_reading_s_step_delivers_a_signal_it_reaches() {
    for (at, delivered_after) in [(100.5, true), (102.5, false)] {
        let store = crate::fis_support::delivered();
        let clock = Clock::at(100.0);
        clock.step(Duration::from_secs(1));
        clock.signal_at(at, Signal::Terminate, store);
        clock.monotonic_ns().expect("the clock reads");
        clock.monotonic_ns().expect("the clock reads");
        assert_eq!(
            store.stored(),
            delivered_after.then_some(Signal::Terminate),
            "signal at {at}"
        );
    }
}

/// A call whose words differ from the next reply's request in one word stops the case before the
/// reply is taken. Control: the exact request takes its reply.
#[test]
#[should_panic(expected = "the reply answers the call's request")]
fn a_call_with_another_id_takes_no_reply() {
    let request = get_experiment;
    let get = ["fis", "get-experiment", "--id", "EXP1"];
    let mut plane = Plane::new(
        Clock::at(100.0),
        vec![
            Reply::to(&get, None, Duration::ZERO),
            Reply::to(&get, None, Duration::ZERO),
        ],
    );
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    plane
        .call(&mut record, &request("EXP1"), Duration::from_secs(1))
        .expect("the control takes its reply");
    assert_eq!(plane.calls.left(), 1);
    let _ = plane.call(&mut record, &request("EXP2"), Duration::from_secs(1));
}

/// The fake clock stops a loop of sleeps of zero at one time at its 10,000th. Control: 9,999 such
/// sleeps pass.
#[test]
#[should_panic(expected = "10,000 sleeps of zero at one time")]
fn a_loop_of_zero_sleeps_at_one_time_stops() {
    let mut clock = Clock::at(100.0);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for _ in 0..9_999 {
        clock
            .sleep(&mut record, Duration::ZERO)
            .expect("a sleep of zero passes");
    }
    let _ = clock.sleep(&mut record, Duration::ZERO);
}

/// A patient clock's sleep takes its length on the system's clock while a lock that this process
/// took stands in a child's copy alone, the state a lock wait of the observer sleeps in behind
/// another case's fork: here a child that holds the locked description as its standard input,
/// behind the close of this process's descriptor. A patient clock that took no time on the system's
/// clock would end such a wait ahead of the exec that closes the copy. The fake time passes by the
/// whole length.
#[test]
fn a_patient_sleep_takes_its_length_on_the_system_s_clock_while_a_child_alone_holds_a_lock() {
    let scratch = crate::fis_support::Folder::new("fake-patient");
    let holder = File::open(scratch.file("log", b"")).expect("the file opens");
    holder.lock().expect("the lock is taken");
    let mut command = Command::new("sleep");
    command.arg("60").stdin(holder).stdout(Stdio::null());
    let mut child = command.spawn().expect("the child starts");
    // The command held this process's descriptor of the locked description.
    drop(command);
    let mut clock = Clock::at(100.0).patient();
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let began = Instant::now();
    let slept = (0..2).try_for_each(|_| clock.sleep(&mut record, POLL));
    let took = began.elapsed();
    child.kill().expect("the child is ended");
    child.wait().expect("the child is reaped");
    assert_eq!(slept, Ok(()));
    assert!(took >= 2 * POLL, "two sleeps at the copy took {took:?}");
    assert_eq!(clock.now(), nanoseconds(100.1));
}

/// `copied` counts a lock that the listing states under the process's ID and that no descriptor's
/// `fdinfo` holds. The texts are in the forms Linux 6.12 writes; the expected answers are
/// read off them by hand. A lock each descriptor accounts for, a waiter's line, a lock of another
/// process and a part of an ID give no copy; a descriptor on the file without the lock, a
/// descriptor's lock that another process took, and the second of two locks on one file do.
#[test]
fn a_lock_is_copied_where_the_listing_states_it_and_no_descriptor_holds_it() {
    let listing = "1: FLOCK  ADVISORY  WRITE 4242 103:01:77 0 EOF\n\
                   2: FLOCK  ADVISORY  READ 4242 103:01:88 0 EOF\n\
                   3: FLOCK  ADVISORY  WRITE 5151 103:01:99 0 EOF\n\
                   3: -> FLOCK  ADVISORY  WRITE 4242 103:01:99 0 EOF\n";
    let twice = "1: FLOCK  ADVISORY  READ 4242 103:01:77 0 EOF\n\
                 2: FLOCK  ADVISORY  READ 4242 103:01:77 0 EOF\n";
    let waiter = "3: -> FLOCK  ADVISORY  WRITE 4242 103:01:99 0 EOF\n";
    let plain = "pos:\t0\nflags:\t02400002\nmnt_id:\t773\nino:\t77\n";
    let holds = |process: &str, file: &str| {
        format!("{plain}lock:\t1: FLOCK  ADVISORY  WRITE {process} {file} 0 EOF\n")
    };
    let (first, second) = (holds("4242", "103:01:77"), holds("4242", "103:01:88"));
    let rows: [(&str, &[&str], &str, bool); 11] = [
        (listing, &[&first, &second], "4242", false),
        (listing, &[&first], "4242", true),
        (listing, &[plain, &second], "4242", true),
        (listing, &[], "4242", true),
        (
            listing,
            &[&holds("9999", "103:01:77"), &second],
            "4242",
            true,
        ),
        (listing, &[], "5151", true),
        (listing, &[&holds("5151", "103:01:99")], "5151", false),
        (listing, &[], "424", false),
        (waiter, &[], "4242", false),
        (twice, &[&first], "4242", true),
        (twice, &[&first, &first], "4242", false),
    ];
    for (row, (listing, descriptors, process, expected)) in rows.into_iter().enumerate() {
        assert_eq!(copied(listing, descriptors, process), expected, "row {row}");
    }
    assert!(!copied("", &[], "4242"), "an empty listing");
}

/// A start whose added environment holds a NUL byte in a value fails with `InvalidInput` and takes
/// no case. Control: the same value without the byte starts the case.
#[test]
fn a_nul_byte_in_an_environment_value_starts_nothing() {
    let log = File::open("/dev/null").expect("the log opens");
    let lane = [OsString::from("lane")];
    for nul in [true, false] {
        let clock = Clock::at(100.0);
        let mut plane = Plane::new(clock.clone(), Vec::new());
        let value = if nul { "/m\0" } else { "/m" };
        let environment = [(
            OsString::from("KESTRIKE_FIS_STARTED"),
            OsString::from(value),
        )];
        plane.hold(
            Case::new(clock).0,
            Started::of(&["lane"], &[("KESTRIKE_FIS_STARTED", value)], false),
        );
        let started = plane.start(&Launch {
            words: &lane,
            base: &[],
            environment: &environment,
            log: &log,
            reservation: None,
        });
        match started {
            Ok(_) => assert!(!nul),
            Err(error) => {
                assert!(nul);
                assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            }
        }
        assert_eq!(plane.starts.left(), usize::from(nul));
    }
}

/// Posts take effect in the order of their times, whatever order they were set in, and two posts of
/// one time in the order they were set: one advance across all three leaves the bytes of the last.
#[test]
fn the_clock_makes_its_posts_in_the_order_of_their_times() {
    use crate::fis_support::clock::Post;
    let scratch = crate::fis_support::Folder::new("clock-posts");
    let file = scratch.path().join("file");
    let clock = Clock::at(100.0);
    clock.post_at(102.0, file.clone(), Post::Replace(b"later".to_vec()));
    clock.post_at(101.0, file.clone(), Post::Replace(b"earlier".to_vec()));
    clock.post_at(
        102.0,
        file.clone(),
        Post::Append(b", then its tie".to_vec()),
    );
    assert!(crate::fis_support::absent(&file), "no post is due yet");
    let store = Delivered::new();
    clock
        .pass(&mut Record::new(&store), Duration::from_secs(5))
        .expect("no signal stands");
    assert_eq!(
        std::fs::read(&file).expect("the file reads"),
        b"later, then its tie"
    );
}

/// A pass that a signal interrupts has made the posts due up to the signal's time when it returns,
/// and leaves the later ones pending until the clock reaches them.
#[test]
fn an_interrupted_pass_makes_the_posts_due_by_the_signal_s_time() {
    use crate::fis_support::clock::Post;
    let scratch = crate::fis_support::Folder::new("clock-interrupt");
    let (before, after) = (scratch.path().join("before"), scratch.path().join("after"));
    let clock = Clock::at(100.0);
    let delivered = crate::fis_support::delivered();
    clock.post_at(101.0, before.clone(), Post::Replace(b"1".to_vec()));
    clock.post_at(103.0, after.clone(), Post::Replace(b"3".to_vec()));
    clock.signal_at(102.0, Signal::Terminate, delivered);
    let mut record = Record::new(delivered);
    record.arm();
    assert_eq!(
        clock.pass(&mut record, Duration::from_secs(5)),
        Err(Interrupted(Signal::Terminate))
    );
    assert!(before.exists(), "the post ahead of the signal is made");
    assert!(
        crate::fis_support::absent(&after),
        "the post behind the signal stays pending"
    );
    let store = Delivered::new();
    clock
        .pass(&mut Record::new(&store), Duration::from_secs(5))
        .expect("no signal stands");
    assert!(
        after.exists(),
        "the pending post is made once its time comes"
    );
}

/// A case lost at a time fails each look from then with `ECHILD`, is sent no signal, and a wait and
/// a kill return that error behind the record's read; before the time it runs.
#[test]
fn a_lost_fake_case_fails_its_looks_and_gets_no_signal() {
    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock.clone());
    handle.lose_at(101.0);
    assert_eq!(
        case.ended().expect("the look reads"),
        None,
        "before its loss it runs"
    );
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let echild = Failure::System(fis_controller::SystemError::of(
        &io::Error::from_raw_os_error(libc::ECHILD),
        &[],
    ));
    assert_eq!(
        case.wait(&mut record, Duration::from_secs(5)),
        Err(echild.clone()),
        "the wait that reaches the loss fails"
    );
    let error = case.ended().expect_err("a look at a lost case fails");
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
    case.terminate().expect("no signal is sent");
    assert_eq!(case.kill(&mut record), Err(echild));
    assert!(handle.signals().is_empty(), "no signal was sent");
}

#[test]
fn a_fake_wait_s_last_turn_stands_at_its_bound() {
    for ends in [false, true] {
        let clock = Clock::at(100.0);
        clock.step(Duration::from_millis(1));
        let (mut case, handle) = Case::new(clock.clone());
        let reads = clock.clone();
        handle.beside(move |case, _| {
            let now = reads.monotonic_ns().expect("the clock reads");
            if ends && now >= nanoseconds(101.0) {
                case.end(6);
            }
            None
        });
        let delivered = Delivered::new();
        let waited = case.wait(&mut Record::new(&delivered), Duration::from_secs(1));
        assert_eq!(waited, Ok(ends.then_some(6)), "{ends}");
        assert_eq!(clock.now(), nanoseconds(101.0), "{ends}");
    }
}

fn panicked(caught: std::thread::Result<()>) -> String {
    let payload = caught.expect_err("the fake stops the case");
    match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => (*payload
            .downcast::<&str>()
            .expect("a panic carries its message"))
        .to_owned(),
    }
}

fn get_experiment(id: &str) -> Vec<OsString> {
    [
        "fis",
        "get-experiment",
        "--id",
        id,
        "--region",
        "r-1",
        "--output",
        "json",
    ]
    .iter()
    .map(OsString::from)
    .collect()
}

#[test]
fn a_call_of_another_request_leaves_the_replies_as_they_were() {
    let get = ["fis", "get-experiment", "--id", "EXP1"];
    let mut plane = Plane::new(
        Clock::at(100.0),
        vec![Reply::to(&get, Some(Value::Bool(true)), Duration::ZERO)],
    );
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let other = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        plane.call(&mut record, &get_experiment("EXP2"), Duration::from_secs(1))
    }));
    let stopped = panicked(other.map(|_| ()));
    assert!(
        stopped.contains("the reply answers the call's request"),
        "{stopped}"
    );
    assert_eq!(plane.calls.left(), 1, "the reply stays queued");
    let own = plane.call(&mut record, &get_experiment("EXP1"), Duration::from_secs(1));
    assert_eq!(own, Ok(Some(Value::Bool(true))), "the reply's own request");
    assert_eq!(plane.calls.left(), 0);
}

#[test]
fn a_start_of_another_launch_leaves_the_held_cases_as_they_were() {
    let clock = Clock::at(100.0);
    let mut plane = Plane::new(clock.clone(), Vec::new());
    let (held, handle) = Case::new(clock);
    plane.hold(held, Started::of(&["lane", "run"], &[], false));
    let log = File::open("/dev/null").expect("the log opens");
    let launch = |words| Launch {
        words,
        base: &[],
        environment: &[],
        log: &log,
        reservation: None,
    };
    let other: Vec<OsString> = ["lane", "other"].iter().map(OsString::from).collect();
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        plane.start(&launch(&other)).map(|_| ())
    }));
    let stopped = panicked(refused.map(|_| ()));
    assert!(
        stopped.contains("the held case answers this start's launch"),
        "{stopped}"
    );
    assert_eq!(plane.starts.left(), 1, "the case stays held");
    let run: Vec<OsString> = ["lane", "run"].iter().map(OsString::from).collect();
    let mut started = plane.start(&launch(&run)).expect("the held launch starts");
    handle.end(6);
    assert_eq!(started.ended().expect("the check runs"), Some(6));
    assert_eq!(plane.starts.left(), 0);
}

#[test]
fn a_loop_of_9_999_zero_sleeps_at_one_time_passes() {
    let mut clock = Clock::at(100.0);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for _ in 0..9_999 {
        clock
            .sleep(&mut record, Duration::ZERO)
            .expect("a sleep of zero passes");
    }
    assert_eq!(clock.sleeps().len(), 9_999);
}

#[test]
fn a_call_past_the_seam_s_bound_stops_the_case_unlogged() {
    let bound = Duration::from_millis(2_147_483_647);
    let get = ["fis", "get-experiment", "--id", "EXP1"];
    for (limit, taken) in [(bound, true), (bound + Duration::from_nanos(1), false)] {
        let mut plane = Plane::new(
            Clock::at(100.0),
            vec![Reply::to(&get, Some(Value::Bool(true)), Duration::ZERO)],
        );
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let called = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            plane.call(&mut record, &get_experiment("EXP1"), limit)
        }));
        match called {
            Ok(reply) => {
                assert!(taken, "{limit:?} is past the bound");
                assert_eq!(reply, Ok(Some(Value::Bool(true))));
            }
            Err(payload) => {
                assert!(!taken, "{limit:?} is the bound");
                let stopped = panicked(Err(payload));
                assert!(
                    stopped.contains("stands within the seam's bound"),
                    "{stopped}"
                );
            }
        }
        assert_eq!(plane.calls.log.len(), usize::from(taken), "{limit:?}");
        assert_eq!(plane.calls.left(), usize::from(!taken), "{limit:?}");
    }
    let mut plane = Plane::new(
        Clock::at(100.0),
        vec![Reply::to(&get, Some(Value::Bool(true)), Duration::ZERO)],
    );
    let store = delivered();
    store.deliver(Signal::Terminate);
    let mut record = Record::new(store);
    record.arm();
    let past = bound + Duration::from_nanos(1);
    assert_eq!(
        plane.call(&mut record, &get_experiment("EXP1"), past),
        Err(Interrupted(Signal::Terminate)),
        "a stored signal is raised ahead of the bound's check"
    );
    assert!(plane.calls.log.is_empty());
    assert_eq!(plane.calls.left(), 1);
}

#[test]
fn a_reply_that_takes_its_whole_limit_is_cut_with_no_teardown() {
    let get = ["fis", "get-experiment", "--id", "EXP1"];
    for (takes, ends_at) in [(1_000_000_000, 101.0), (1_000_000_001, 103.0)] {
        let store = delivered();
        let clock = Clock::at(100.0);
        clock.signal_at(101.5, Signal::Terminate, store);
        let reply = Reply::to(&get, Some(Value::Bool(true)), Duration::from_nanos(takes));
        let mut plane = Plane::new(
            clock.clone(),
            vec![reply.torn_down_in(Duration::from_secs(2))],
        );
        let mut record = Record::new(store);
        let called = plane.call(&mut record, &get_experiment("EXP1"), Duration::from_secs(1));
        assert_eq!(called, Ok(None), "{takes}");
        assert_eq!(clock.now(), nanoseconds(ends_at), "{takes}");
        let delivered = takes > 1_000_000_000;
        assert_eq!(
            store.stored(),
            delivered.then_some(Signal::Terminate),
            "{takes}: the signal falls inside the teardown alone"
        );
    }
}

#[test]
fn a_bounded_fake_wait_s_hook_turns_leave_the_clock_at_the_wait_s_end() {
    let echild = Failure::System(fis_controller::SystemError::of(
        &io::Error::from_raw_os_error(libc::ECHILD),
        &[],
    ));
    let rows = [
        (0, "exit", 300_000, Ok(None)),
        (0, "loss", 300_000, Ok(None)),
        (400_000, "exit", 700_000, Ok(None)),
        (400_000, "loss", 700_000, Ok(None)),
        (400_000, "exit", 400_000, Ok(Some(5))),
        (400_000, "loss", 400_000, Err(echild)),
    ];
    for (bound, event, after, waited) in rows {
        let clock = Clock::at(100.0);
        clock.step(Duration::from_millis(1));
        let (mut case, handle) = Case::new(clock.clone());
        let at = 100.0 + after as f64 / 1e9;
        if event == "exit" {
            handle.end_at(at, 5);
        } else {
            handle.lose_at(at);
        }
        let reads = clock.clone();
        let turns = std::rc::Rc::new(std::cell::Cell::new(0));
        let turned = std::rc::Rc::clone(&turns);
        handle.beside(move |_, _| {
            reads.monotonic_ns().expect("the clock reads");
            turned.set(turned.get() + 1);
            None
        });
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let row = format!("a bound of {bound} ns, the {event} {after} ns in");
        assert_eq!(
            case.wait(&mut record, Duration::from_nanos(bound)),
            waited,
            "{row}"
        );
        assert_eq!(clock.now(), nanoseconds(100.0) + bound, "{row}");
        assert!(turns.get() > 0, "{row}: the hook ran");
    }

    let clock = Clock::at(100.0);
    clock.step(Duration::from_millis(1));
    let (mut case, handle) = Case::new(clock.clone());
    handle.end_at(100.0007, 5);
    let reads = clock.clone();
    handle.beside(move |_, _| {
        reads.monotonic_ns().expect("the clock reads");
        None
    });
    assert_eq!(
        case.ended().expect("the look runs"),
        Some(5),
        "a look's hook turn moves the clock by its whole step"
    );
    assert_eq!(clock.now(), nanoseconds(100.001));
}

#[test]
fn a_fake_case_s_loss_holds_against_a_later_end_and_an_earlier_end_holds_against_a_loss() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock.clone());
    let scratch = crate::fis_support::Folder::new("fakes-lost-write");
    let log = scratch.path().join("log");
    case.attach(File::create(&log).expect("the log opens"));
    handle.end_at(103.0, 4);
    handle.lose_at(101.0);
    handle
        .output(b"live\n")
        .expect("a case that runs writes to its log");
    let lost = case.wait(&mut record, Duration::from_secs(5));
    assert!(matches!(lost, Err(Failure::System(_))), "{lost:?}");
    assert_eq!(
        clock.now(),
        nanoseconds(101.0),
        "the wait stops at the loss"
    );
    clock.advance(Duration::from_secs(5));
    handle.end(3);
    let error = case
        .ended()
        .expect_err("the loss stands past the scheduled end");
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
    let refused = handle
        .output(b"late\n")
        .expect_err("a lost case writes nothing");
    assert_eq!(refused.raw_os_error(), Some(libc::EBADF));
    assert_eq!(
        fs::read(&log).expect("the log reads"),
        b"live\n",
        "the log holds the live write alone"
    );

    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock.clone());
    handle.lose_at(101.0);
    handle.end_at(103.0, 4);
    clock.advance(Duration::from_secs(5));
    let error = case
        .ended()
        .expect_err("a first look behind the loss and the exit finds the loss");
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
    assert_eq!(clock.now(), nanoseconds(105.0));

    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock.clone());
    handle.end_at(101.0, 4);
    handle.lose_at(102.0);
    clock.advance(Duration::from_millis(1500));
    assert_eq!(case.ended().expect("the end came first"), Some(4));
    clock.advance(Duration::from_secs(5));
    assert_eq!(case.wait(&mut record, Duration::from_secs(1)), Ok(Some(4)));

    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock.clone());
    handle.lose_at(101.0);
    let moved = clock.clone();
    handle.beside(move |case, _| {
        moved.advance(Duration::from_secs(2));
        case.end(0);
        None
    });
    let error = case
        .ended()
        .expect_err("the hook's end comes behind the loss");
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
}

#[test]
fn a_first_signal_to_a_case_reaped_unseen_fails_with_esrch() {
    let esrch = Failure::System(fis_controller::SystemError::of(
        &io::Error::from_raw_os_error(libc::ESRCH),
        &[],
    ));
    let echild = Failure::System(fis_controller::SystemError::of(
        &io::Error::from_raw_os_error(libc::ECHILD),
        &[],
    ));
    for first in ["terminate", "kill"] {
        let clock = Clock::at(100.0);
        let (mut case, handle) = Case::new(clock.clone());
        handle.lose_at(101.0);
        clock.advance(Duration::from_secs(2));
        let store = delivered();
        store.deliver(Signal::Interrupt);
        let mut record = Record::new(store);
        record.arm();
        if first == "terminate" {
            let refused = case.terminate().expect_err("the id names no process");
            assert_eq!(refused.raw_os_error(), Some(libc::ESRCH));
        } else {
            assert_eq!(case.kill(&mut record), Err(esrch.clone()));
            assert!(record.is_armed(), "the failed send reads no record");
        }
        assert_eq!(store.stored(), Some(Signal::Interrupt), "{first}");
        case.terminate().expect("a found loss is sent nothing");
        let looked = case.ended().expect_err("a look at a lost case fails");
        assert_eq!(looked.raw_os_error(), Some(libc::ECHILD), "{first}");
        assert_eq!(
            case.kill(&mut record),
            Err(Failure::Interrupted(Interrupted(Signal::Interrupt))),
            "{first}: a kill of a found loss reads the record first"
        );
        assert_eq!(case.kill(&mut record), Err(echild.clone()), "{first}");
        assert!(handle.signals().is_empty(), "{first}: no signal was sent");
    }
    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock);
    handle.lose_at(101.0);
    case.terminate()
        .expect("the control runs and takes the signal");
    assert_eq!(handle.signals(), ["SIGTERM"]);
}

#[test]
fn a_first_look_behind_an_exit_and_a_loss_finds_the_loss() {
    let delivered = Delivered::new();
    for (exit, loss, between, found) in [
        (100.5, 101.0, true, Ok(Some(0))),
        (100.5, 101.0, false, Err(Some(libc::ECHILD))),
        (103.0, 101.0, false, Err(Some(libc::ECHILD))),
        (101.0, 101.0, false, Err(Some(libc::ECHILD))),
    ] {
        let clock = Clock::at(100.0);
        let (mut case, handle) = Case::new(clock.clone());
        handle.end_at(exit, 0);
        handle.lose_at(loss);
        let mut record = Record::new(&delivered);
        if between {
            clock.advance(Duration::from_millis(700));
            assert_eq!(
                case.ended().map_err(|error| error.raw_os_error()),
                Ok(Some(0)),
                "a look between the exit and the loss collects the code"
            );
        }
        clock
            .pass(&mut record, Duration::from_secs(5))
            .expect("time passes");
        handle.end(3);
        assert!(handle.output(b"late\n").is_err(), "{exit} {loss}");
        let looked = case.ended().map_err(|error| error.raw_os_error());
        assert_eq!(looked, found, "exit {exit}, loss {loss}, between {between}");
        let again = case.ended().map_err(|error| error.raw_os_error());
        assert_eq!(again, found, "the found end stays");
    }
}

#[test]
fn a_lost_fake_case_stays_lost_through_a_later_exit() {
    let echild = Failure::System(fis_controller::SystemError::of(
        &io::Error::from_raw_os_error(libc::ECHILD),
        &[],
    ));
    for (exit, lost) in [(103.0, true), (100.5, false)] {
        let scratch = crate::fis_support::Folder::new("fakes-lost");
        let clock = Clock::at(100.0);
        let (mut case, handle) = Case::new(clock.clone());
        case.attach(File::create(scratch.path().join("log")).expect("the log opens"));
        handle.lose_at(101.0);
        handle.end_at(exit, 0);
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let waited = case.wait(&mut record, Duration::from_secs(5));
        if lost {
            assert_eq!(waited, Err(echild.clone()), "the wait ends at the loss");
            assert_eq!(clock.now(), nanoseconds(101.0));
        } else {
            assert_eq!(waited, Ok(Some(0)), "the exit came first");
            assert_eq!(clock.now(), nanoseconds(100.5));
        }
        clock
            .pass(&mut record, Duration::from_secs(4))
            .expect("time passes");
        handle.end(3);
        handle.end_at(110.0, 4);
        let looked = case.ended().map_err(|error| error.raw_os_error());
        let want = if lost {
            Err(Some(libc::ECHILD))
        } else {
            Ok(Some(0))
        };
        assert_eq!(looked, want, "exit at {exit}: a look past both times");
        assert_eq!(
            case.wait(&mut record, Duration::from_secs(5)).is_err(),
            lost
        );
        let written = handle.output(b"late\n").expect_err("the case is gone");
        assert_eq!(written.raw_os_error(), Some(libc::EBADF), "exit at {exit}");
        case.terminate().expect("nothing is sent");
        assert_eq!(case.kill(&mut record).is_err(), lost, "exit at {exit}");
        assert!(handle.signals().is_empty(), "exit at {exit}: no signal");
    }
}

/// What the descriptor `number` of this process names, as the link under `/proc/self/fd` gives it,
/// or none where the number is vacant or the kernel fails the link's read for its length. The
/// kernels this project runs on write a link's text into `PATH_MAX` bytes and fail the read of a
/// text that exceeds them with its terminator and, for an unlinked file, its ` (deleted)`, with
/// `ENAMETOOLONG`; a kernel whose buffer is one page of another size reads otherwise. A pipe's text
/// is `pipe:[`, its inode number and `]`, which always fits, so a link whose read fails so is no
/// pipe's text.
fn slot(number: std::os::fd::RawFd) -> Option<std::path::PathBuf> {
    match fs::read_link(format!("/proc/self/fd/{number}")) {
        Ok(named) => Some(named),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        // This link's text does not fit `PATH_MAX`, so it is no pipe's text.
        Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => None,
        Err(error) => panic!("the descriptor {number} is read: {error}"),
    }
}

/// The plane's close behind a start that handed out its case returns the error number the case
/// set and releases the log it is given. The log is a pipe's writing end, and the reading end stays
/// open to the case's end, so the pipe keeps its name: the log's number names that pipe until the
/// close, and behind the close the number is vacant or names another file. The row that sets no
/// number is the control, whose close succeeds.
#[test]
fn the_plane_s_close_releases_the_log_it_is_given_and_returns_the_error_a_case_set() {
    use std::os::fd::{AsRawFd, OwnedFd};

    for fails in [Some(libc::EBADF), Some(libc::EIO), None] {
        let clock = Clock::at(100.0);
        let mut plane = Plane::new(clock.clone(), Vec::new());
        plane.hold(
            Case::new(clock).0,
            Started::of(&["lane", "run"], &[], false),
        );
        plane.starts.close_fails = fails;
        let (reader, writer) = io::pipe().expect("the pipe opens");
        let log = File::from(OwnedFd::from(writer));
        let number = log.as_raw_fd();
        let pipe = slot(number).expect("the log's number names its pipe");
        assert_eq!(
            slot(reader.as_raw_fd()).as_ref(),
            Some(&pipe),
            "both ends carry the pipe's name"
        );
        let words: Vec<OsString> = ["lane", "run"].iter().map(OsString::from).collect();
        let launch = Launch {
            words: &words,
            base: &[],
            environment: &[],
            log: &log,
            reservation: None,
        };
        let started = plane.start(&launch);
        assert!(started.is_ok(), "{fails:?}: the start hands out its case");
        assert_eq!(plane.starts.left(), 0, "{fails:?}: the case is taken");
        drop(started);
        assert_eq!(
            slot(number).as_ref(),
            Some(&pipe),
            "{fails:?}: the log stands open until the close"
        );
        let closed = plane.close_log(log);
        assert_ne!(
            slot(number).as_ref(),
            Some(&pipe),
            "{fails:?}: the close released the log"
        );
        assert_eq!(
            closed.map_err(|error| error.raw_os_error()),
            fails.map_or(Ok(()), |number| Err(Some(number))),
            "the close returns what the case set"
        );
        assert_eq!(plane.starts.closed, 1, "{fails:?}: one log is taken");
        drop(reader);
    }
}

#[test]
fn two_one_shot_faults_on_one_reading_fail_that_reading_alone() {
    let clock = Clock::at(100.0);
    clock.fail_once();
    clock.fail_behind(0);
    let failed = clock.monotonic_ns().expect_err("the chosen reading fails");
    assert_eq!(failed.raw_os_error(), Some(libc::EIO));
    assert!(clock.monotonic_ns().is_ok(), "the next reading succeeds");
}
