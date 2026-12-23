use std::cell::{Cell, RefCell};
use std::io;
use std::thread;
use std::time::{Duration, Instant};

use super::{paused, polled, polled_on};

const HANG: Duration = Duration::from_secs(60);

/// Each thread's filter answers `clock_nanosleep` with one error. A pause of ten minutes returns
/// `Ok` at once for `EINTR` and the error at once for `EPERM`.
#[test]
fn a_pause_returns_at_an_interrupted_call_and_fails_at_a_refused_one() {
    let ends = [libc::EINTR, libc::EPERM].map(|errno| {
        let filtered = thread::spawn(move || {
            crate::process_support::call_answered(libc::SYS_clock_nanosleep, errno);
            let began = Instant::now();
            let answer = paused(Duration::from_secs(600));
            (
                answer.map_err(|error| error.raw_os_error()),
                began.elapsed(),
            )
        });
        filtered.join().expect("the filtered thread returns")
    });
    let [(interrupted, first), (refused, second)] = ends;
    assert_eq!(interrupted, Ok(()));
    assert_eq!(refused, Err(Some(libc::EPERM)));
    assert!(first < HANG && second < HANG, "{first:?} {second:?}");
}

#[test]
fn a_pause_lasts_its_time() {
    let began = Instant::now();
    paused(Duration::from_millis(50)).expect("the pause returns");
    assert!(began.elapsed() >= Duration::from_millis(50));
}

/// The scripted pause returns at once, as a call that a signal interrupts does. The wait still
/// ends at its limit, with one step at or behind it, and at `ended`.
#[test]
fn a_wait_whose_pauses_return_at_once_ends_at_its_limit_and_at_its_caller_s_end() {
    let limit = Duration::from_millis(200);
    let (began, last) = (Instant::now(), Cell::new(Duration::ZERO));
    let waited = polled(limit, limit, &|| false, &|_| Ok(()), || {
        last.set(began.elapsed());
        Ok(None::<()>)
    });
    assert_eq!(waited.expect("no step fails"), None);
    assert!(last.get() >= limit, "{:?}", last.get());
    assert!(began.elapsed() < HANG, "{:?}", began.elapsed());
    let steps = Cell::new(0);
    let ended = || steps.get() == 3;
    let waited = polled(HANG, limit, &ended, &|_| Ok(()), || {
        steps.set(steps.get() + 1);
        Ok(None::<()>)
    });
    assert_eq!((waited.expect("no step fails"), steps.get()), (None, 3));
}

/// The test requires `polled_on` to call `step` again immediately when the first step advances
/// the clock to the deadline.
#[test]
fn a_wait_whose_limit_passes_during_a_step_takes_one_more_step_behind_the_limit() {
    let limit = Duration::from_secs(5);
    let began = Instant::now();
    let clock = Cell::new(began);
    let mut steps = Vec::new();
    let pause = |time: Duration| -> io::Result<()> { panic!("a pause of {time:?}") };
    let waited = polled_on(
        &|| clock.get(),
        Some(began + limit),
        HANG,
        &|| false,
        &pause,
        || {
            assert!(steps.len() < 2, "a third step");
            steps.push(clock.get() - began);
            clock.set(began + limit);
            Ok(None::<()>)
        },
    );
    assert_eq!(waited.expect("no step fails"), None);
    assert_eq!(steps, [Duration::ZERO, limit]);
}

#[test]
fn a_step_s_value_or_error_at_the_limit_and_at_its_caller_s_end_is_the_wait_s_result() {
    let limit = Duration::from_secs(5);
    let pause = |time: Duration| -> io::Result<()> { panic!("a pause of {time:?}") };
    for (fails, result) in [(false, Ok(Some(7))), (true, Err(Some(libc::EIO)))] {
        let began = Instant::now();
        let clock = Cell::new(began);
        let mut steps = 0;
        let waited = polled_on(
            &|| clock.get(),
            Some(began + limit),
            HANG,
            &|| false,
            &pause,
            || {
                steps += 1;
                assert!(steps <= 2, "a third step");
                clock.set(began + limit);
                match (steps, fails) {
                    (1, _) => Ok(None),
                    (_, false) => Ok(Some(7)),
                    (_, true) => Err(io::Error::from_raw_os_error(libc::EIO)),
                }
            },
        );
        assert_eq!(waited.map_err(|error| error.raw_os_error()), result);
        assert_eq!(steps, 2);
    }
    let valued = polled(HANG, HANG, &|| true, &pause, || Ok(Some(7)));
    assert_eq!(valued.expect("the first step answers"), Some(7));
}

#[test]
fn a_wait_s_pauses_double_to_its_cap_and_are_cut_to_the_time_left_behind_a_step() {
    let micros = Duration::from_micros;
    let began = Instant::now();
    let clock = Cell::new(began);
    let (mut steps, pauses) = (Vec::new(), RefCell::new(Vec::new()));
    let pause = |time: Duration| {
        assert!(pauses.borrow().len() < 5, "a sixth pause");
        pauses.borrow_mut().push(time);
        clock.set(clock.get() + time);
        Ok(())
    };
    let (limit, cap) = (micros(6100), micros(2000));
    let waited = polled_on(
        &|| clock.get(),
        Some(began + limit),
        cap,
        &|| false,
        &pause,
        || {
            assert!(steps.len() < 6, "a seventh step");
            steps.push(clock.get() - began);
            clock.set(clock.get() + micros(100));
            Ok(None::<()>)
        },
    );
    assert_eq!(waited.expect("no step fails"), None);
    assert_eq!(
        pauses.into_inner(),
        [500, 1000, 2000, 2000, 100].map(micros)
    );
    assert_eq!(steps, [0, 600, 1700, 3800, 5900, 6100].map(micros));
}

#[test]
fn a_wait_under_the_largest_cap_doubles_its_pause_without_overflow() {
    let began = Instant::now();
    let mut steps = 0;
    let waited = polled_on(
        &|| began,
        Some(began + HANG),
        Duration::MAX,
        &|| false,
        &|_| Ok(()),
        || {
            steps += 1;
            Ok((steps > 80).then_some(steps))
        },
    );
    assert_eq!(waited.expect("no step fails"), Some(81));
}

/// A step's value ends the wait ahead of any pause, and a failed pause ends it with the words
/// that name the pause.
#[test]
fn a_wait_returns_a_step_s_value_and_the_error_of_a_failed_pause() {
    let refused = |_| Err(io::Error::from_raw_os_error(libc::EPERM));
    let valued = polled(HANG, HANG, &|| false, &refused, || Ok(Some(7)));
    assert_eq!(valued.expect("the first step answers"), Some(7));
    let failed = polled(HANG, HANG, &|| false, &refused, || Ok(None::<()>));
    let error = failed.expect_err("the pause fails");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(
        error.to_string(),
        "the pause between two readings failed: Operation not permitted (os error 1)"
    );
}
