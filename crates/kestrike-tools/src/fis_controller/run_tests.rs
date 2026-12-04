use std::cell::Cell;
use std::fs;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::{behind_close, remove_mark};
use crate::fis_controller::{Failure, SystemError};

fn ordered(
    before: Option<&'static str>,
    started: Result<&'static str, Failure>,
    closed: io::Result<()>,
) -> (Result<(), Failure>, Option<&'static str>) {
    let mut held = before;
    let closes = Cell::new(0);
    let returned = behind_close(&mut held, started, || {
        closes.set(closes.get() + 1);
        closed
    });
    assert_eq!(closes.get(), 1, "the close runs once");
    (returned, held)
}

fn system(errno: i32) -> Failure {
    Failure::System(SystemError::of(&io::Error::from_raw_os_error(errno), &[]))
}

/// A close of the case's log that fails returns its error with the started case stored, or in
/// place of a failed start's error; a close that succeeds stores the case or returns that error.
/// A failed start leaves the stored case as it was.
#[test]
fn a_failed_close_of_the_case_log_returns_its_error_with_the_started_case_stored() {
    let eio = || Err(io::Error::from_raw_os_error(libc::EIO));
    let unstarted = || Err(system(libc::ENOENT));
    assert_eq!(
        ordered(None, Ok("the case"), eio()),
        (Err(system(libc::EIO)), Some("the case"))
    );
    assert_eq!(
        ordered(None, Ok("the case"), Ok(())),
        (Ok(()), Some("the case"))
    );
    for before in [None, Some("an earlier case")] {
        assert_eq!(
            ordered(before, unstarted(), eio()),
            (Err(system(libc::EIO)), before)
        );
        assert_eq!(
            ordered(before, unstarted(), Ok(())),
            (Err(system(libc::ENOENT)), before)
        );
    }
}

/// A start a signal interrupted stays the interruption behind a close of the case's log that fails,
/// as behind one that succeeds, and leaves the stored case as it was; the caller records the interruption.
#[test]
fn an_interrupted_start_stays_the_interruption_behind_a_failed_close() {
    use crate::host_stop::{Interrupted, Signal};
    let eio = || Err(io::Error::from_raw_os_error(libc::EIO));
    let interrupted = || Failure::Interrupted(Interrupted(Signal::Terminate));
    for before in [None, Some("an earlier case")] {
        assert_eq!(
            ordered(before, Err(interrupted()), eio()),
            (Err(interrupted()), before)
        );
        assert_eq!(
            ordered(before, Err(interrupted()), Ok(())),
            (Err(interrupted()), before)
        );
    }
}

/// A close that unwinds behind a start that succeeded leaves the started case stored; behind a
/// failed start it leaves the stored case as it was.
#[test]
fn a_close_that_unwinds_leaves_the_started_case_stored() {
    for (before, started, after) in [
        (None, Ok("the case"), Some("the case")),
        (Some("an earlier case"), Ok("the case"), Some("the case")),
        (
            Some("an earlier case"),
            Err(system(libc::ENOENT)),
            Some("an earlier case"),
        ),
    ] {
        let mut held = before;
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            behind_close(&mut held, started, || {
                std::panic::resume_unwind(Box::new("planted"))
            })
        }));
        assert!(unwound.is_err(), "the close's unwinding passes through");
        assert_eq!(held, after);
    }
}

/// A mark that stands as a file is removed and one that stands nowhere passes; a directory at the
/// mark's name is the removal's error, which names the mark, and stays where it is.
#[test]
fn a_mark_is_removed_a_missing_one_passes_and_any_other_error_names_it() {
    let scratch = crate::paths::tests::Scratch::new("remove-mark");
    let file = scratch.0.join("started");
    fs::write(&file, "").expect("the stale mark is written");
    assert_eq!(remove_mark(&file), Ok(()));
    assert!(fs::symlink_metadata(&file).is_err(), "the mark is gone");
    assert_eq!(remove_mark(&file), Ok(()), "a missing mark passes");
    let directory = scratch.0.join("abandoned");
    fs::create_dir(&directory).expect("a directory stands at the name");
    let Err(error) = remove_mark(&directory) else {
        panic!("a directory is no mark the removal takes");
    };
    assert_eq!(error.errno(), Some(libc::EISDIR));
    assert!(error.to_string().contains("abandoned"), "{error}");
    assert!(directory.is_dir(), "the directory stays");
}
