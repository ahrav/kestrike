use std::io;

use super::behind_close;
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
