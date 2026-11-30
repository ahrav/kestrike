use std::fs;
use std::io;

use super::{behind_close, remove_mark};
use crate::fis_controller::{Failure, SystemError};
use crate::text::Text;

fn ordered(
    started: Result<&'static str, Failure>,
    closed: io::Result<()>,
) -> (Result<(), Failure>, Option<&'static str>) {
    let mut held = None;
    let returned = behind_close(&mut held, started, closed);
    (returned, held)
}

/// A close of the case's log that fails returns its error with the started case stored, or in
/// place of a failed start's error; a close that succeeds stores the case or returns that error.
#[test]
fn a_failed_close_of_the_case_log_returns_its_error_with_the_started_case_stored() {
    let eio = || Err(io::Error::from_raw_os_error(libc::EIO));
    let failed = Failure::System(SystemError::of(
        &io::Error::from_raw_os_error(libc::EIO),
        &[],
    ));
    let refused = || Failure::Refused(Text::from("the start failed"));
    assert_eq!(
        ordered(Ok("the case"), eio()),
        (Err(failed.clone()), Some("the case"))
    );
    assert_eq!(ordered(Err(refused()), eio()), (Err(failed), None));
    assert_eq!(ordered(Ok("the case"), Ok(())), (Ok(()), Some("the case")));
    assert_eq!(ordered(Err(refused()), Ok(())), (Err(refused()), None));
}

/// A start a signal interrupted stays the interruption behind a close of the case's log that fails,
/// as behind one that succeeds, and stores no case; the caller records the interruption.
#[test]
fn an_interrupted_start_stays_the_interruption_behind_a_failed_close() {
    use crate::host_stop::{Interrupted, Signal};
    let eio = Err(io::Error::from_raw_os_error(libc::EIO));
    let interrupted = Failure::Interrupted(Interrupted(Signal::Terminate));
    assert_eq!(
        ordered(Err(interrupted.clone()), eio),
        (Err(interrupted.clone()), None)
    );
    assert_eq!(
        ordered(Err(interrupted.clone()), Ok(())),
        (Err(interrupted), None)
    );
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
