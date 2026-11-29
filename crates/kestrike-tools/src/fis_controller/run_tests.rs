use std::fs;
use std::io;

use super::{behind_close, remove_mark};
use crate::fis_controller::{Failure, SystemError};
use crate::text::Text;

/// A close of the case's log that fails returns its error in place of the started case, and in
/// place of the start's own error; a close that succeeds returns the start's result.
#[test]
fn a_failed_close_of_the_case_log_takes_the_place_of_the_started_case() {
    let eio = || Err(io::Error::from_raw_os_error(libc::EIO));
    let failed = Failure::System(SystemError::of(
        &io::Error::from_raw_os_error(libc::EIO),
        &[],
    ));
    let refused = || Failure::Refused(Text::from("the start failed"));
    assert_eq!(behind_close(Ok("the case"), eio()), Err(failed.clone()));
    assert_eq!(behind_close::<&str>(Err(refused()), eio()), Err(failed));
    assert_eq!(behind_close(Ok("the case"), Ok(())), Ok("the case"));
    assert_eq!(behind_close::<&str>(Err(refused()), Ok(())), Err(refused()));
}

/// A start a signal interrupted stays the interruption behind a close of the case's log that fails,
/// as behind one that succeeds, so the caller records the interruption the start's record read took.
#[test]
fn an_interrupted_start_stays_the_interruption_behind_a_failed_close() {
    use crate::host_stop::{Interrupted, Signal};
    let eio = Err(io::Error::from_raw_os_error(libc::EIO));
    let interrupted = Failure::Interrupted(Interrupted(Signal::Terminate));
    assert_eq!(
        behind_close::<&str>(Err(interrupted.clone()), eio),
        Err(interrupted.clone())
    );
    assert_eq!(
        behind_close::<&str>(Err(interrupted.clone()), Ok(())),
        Err(interrupted)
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
