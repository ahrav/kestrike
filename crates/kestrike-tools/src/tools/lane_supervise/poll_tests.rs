use std::cell::{Cell, RefCell};
use std::io;
use std::thread;
use std::time::{Duration, Instant};

use super::{FIRST_PAUSE, paused, polled, polled_on};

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

/// The wait uses the pre-step clock reading to size the pause, then runs its final step at the
/// deadline.
#[test]
fn a_wait_whose_limit_passes_during_a_step_takes_one_more_step_behind_the_limit() {
    let limit = FIRST_PAUSE / 2;
    let began = Instant::now();
    let clock = Cell::new(began);
    let (steps, pauses) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let pause = |time: Duration| {
        pauses.borrow_mut().push(time);
        Ok(())
    };
    let waited = polled_on(&|| clock.get(), limit, HANG, &|| false, &pause, || {
        steps.borrow_mut().push(clock.get() - began);
        clock.set(began + limit);
        Ok(None::<()>)
    });
    assert_eq!(waited.expect("no step fails"), None);
    assert_eq!(steps.into_inner(), [Duration::ZERO, limit]);
    assert_eq!(pauses.into_inner(), [limit]);
}

/// The wait caps each pause at the time remaining when the preceding step began: 200
/// microseconds for the last pause, though only 100 remain when the pause begins.
#[test]
fn a_wait_s_pauses_double_to_its_cap_and_are_cut_to_the_time_left_ahead_of_a_step() {
    let micros = Duration::from_micros;
    let began = Instant::now();
    let clock = Cell::new(began);
    let (steps, pauses) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let pause = |time: Duration| {
        pauses.borrow_mut().push(time);
        clock.set(clock.get() + time);
        Ok(())
    };
    let (limit, cap) = (micros(4000), micros(2000));
    let waited = polled_on(&|| clock.get(), limit, cap, &|| false, &pause, || {
        steps.borrow_mut().push(clock.get() - began);
        clock.set(clock.get() + micros(100));
        Ok(None::<()>)
    });
    assert_eq!(waited.expect("no step fails"), None);
    assert_eq!(pauses.into_inner(), [500, 1000, 2000, 200].map(micros));
    assert_eq!(steps.into_inner(), [0, 600, 1700, 3800, 4100].map(micros));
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
