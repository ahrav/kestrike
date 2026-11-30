use std::io;
use std::path::PathBuf;

use super::{Ended, bound, custody_failure, stopped};
use crate::fis_controller::episode::Stopped;
use crate::fis_controller::error::{Error, Rejected};
use crate::fis_controller::failure::{Failure, SystemError};
use crate::hardware_host::CustodyError;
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

#[test]
fn each_custody_error_is_rejected_input_under_its_class() {
    let rows = [
        (
            CustodyError::Listing(io::Error::from_raw_os_error(libc::EIO)),
            "OSError: the custody directory cannot be listed: ",
        ),
        (
            CustodyError::Listing(io::Error::from_raw_os_error(libc::ENOENT)),
            "FileNotFoundError: the custody directory cannot be listed: ",
        ),
        (
            CustodyError::Processes(io::Error::other("no errno")),
            "OSError: the process table cannot be listed: no errno",
        ),
        (
            CustodyError::Undecodable(PathBuf::from("/proc/7/stat")),
            "UnicodeDecodeError: /proc/7/stat is no UTF-8",
        ),
        (
            CustodyError::Number(Text::from("99999999999999999999999")),
            "ValueError: '99999999999999999999999' reads as no integer",
        ),
    ];
    for (error, line) in rows {
        let shown = error.to_string();
        let Ended::Rejected(classed) = custody_failure(&error) else {
            panic!("{shown} is rejected input");
        };
        let classed = classed.to_string();
        assert!(classed.starts_with(line), "{shown}: {classed}");
        assert!(classed.ends_with(&shown), "{shown}: {classed}");
    }
}
