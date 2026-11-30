use std::io;

use super::{Ended, bound, stopped};
use crate::fis_controller::episode::Stopped;
use crate::fis_controller::error::{Error, Rejected};
use crate::fis_controller::failure::{Failure, SystemError};
use crate::host_stop::{Interrupted, Signal};
use crate::text::Text;

#[test]
fn each_error_of_an_episode_ends_the_run_as_the_script_s_handler_or_its_traceback_does() {
    let system = SystemError::of(&io::Error::from_raw_os_error(libc::ENOSPC), &[]);
    let rows = [
        (
            Stopped::Rejected(Rejected::new(Text::from("the receipt path x is a symlink"))),
            Ended::Rejected(Text::from("Rejected: the receipt path x is a symlink")),
        ),
        (
            Stopped::Failed(Failure::System(system)),
            Ended::Rejected(Text::from("OSError: [Errno 28] No space left on device")),
        ),
        (
            Stopped::Failed(Failure::Unreadable(Text::from(
                "the FIS profiles file holds no action",
            ))),
            Ended::Rejected(Text::from(
                "Unreadable: the FIS profiles file holds no action",
            )),
        ),
        (
            Stopped::Bound(Error::Overflow),
            Ended::Uncaught(Text::from(
                "a whole number of seconds is too large for a float",
            )),
        ),
        (
            Stopped::Failed(Failure::Refused(Text::from(
                "a sleep past the clock's range",
            ))),
            Ended::Uncaught(Text::from("Stop: a sleep past the clock's range")),
        ),
        (
            Stopped::Failed(Failure::Overflow(Text::from(
                "a sleep of 1e10 s passes the range of the clock's sleep",
            ))),
            Ended::Uncaught(Text::from(
                "OverflowError: a sleep of 1e10 s passes the range of the clock's sleep",
            )),
        ),
        (
            Stopped::Failed(Failure::Interrupted(Interrupted(Signal::Terminate))),
            Ended::Uncaught(Text::from("KeyboardInterrupt: SIGTERM arrived")),
        ),
    ];
    for (given, ended) in rows {
        assert_eq!(stopped(given.clone()), ended, "{given:?}");
    }
    assert_eq!(
        bound(Error::OutOfRange),
        Ended::Uncaught(Text::from(
            "the lane names no item of a list or a string of the hardware manifest"
        ))
    );
}
