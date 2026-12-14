use std::cell::Cell;
use std::io;
use std::thread;
use std::time::{Duration, Instant};

use super::{paused, polled};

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
