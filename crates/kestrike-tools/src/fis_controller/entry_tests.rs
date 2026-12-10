use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use super::{Ended, NESTING, Tracked, bound, custody_failure, input, nested, parsed, stopped};
use crate::fis_controller::episode::Stopped;
use crate::fis_controller::error::{Error, Rejected};
use crate::fis_controller::failure::{Failure, SystemError};
use crate::fixtures::close;
use crate::hardware_host::CustodyError;
use crate::host_stop::{Interrupted, Signal};
use crate::paths::tests::Scratch;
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
            Stopped::Failed(Failure::Value(Text::from(
                "cannot convert float NaN to integer",
            ))),
            Ended::Rejected(Text::from(
                "ValueError: cannot convert float NaN to integer",
            )),
        ),
        (
            Stopped::Bound(Error::Overflow),
            Ended::Uncaught(Text::from(
                "a number of seconds is outside the range of a finite float",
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

/// The depth counts each `[` and `{` that is open outside a string: a bracket in a string, behind
/// an escaped quote or an escaped backslash included, and a bracket that has closed count for
/// nothing.
#[test]
fn the_nesting_counts_the_brackets_that_are_open_outside_strings() {
    let open = |count: usize| "[".repeat(count);
    assert_eq!(NESTING, 992);
    assert_eq!(nested(open(991).as_bytes()), None);
    assert_eq!(nested(open(992).as_bytes()), Some(991));
    let mixed = format!("{}{{", "[{\"a\":".repeat(495));
    assert_eq!(nested(format!("{mixed}[").as_bytes()), Some(mixed.len()));
    assert_eq!(nested(mixed.as_bytes()), None);
    let closed = format!("{}][", open(991));
    assert_eq!(nested(closed.as_bytes()), None);
    assert_eq!(nested(format!("{closed}[").as_bytes()), Some(993));
    let quoted = format!(
        "[\"{}\\\"{}\\\\\",{}",
        open(992),
        "{".repeat(992),
        open(990)
    );
    assert_eq!(nested(quoted.as_bytes()), None);
    assert_eq!(nested(format!("{quoted}[").as_bytes()), Some(quoted.len()));
}

/// A document's depth is judged up to the reader's first error: a text that opens its 992nd
/// bracket ahead of the error is the uncaught error, and one whose error comes first is rejected
/// input, a text nested past the reader's own depth included.
#[test]
fn a_document_is_refused_for_its_nesting_ahead_of_a_later_error_alone() {
    let open = |count: usize| "[".repeat(count);
    let uncaught = |at: usize| {
        Ended::Uncaught(Text::from(format!(
            "RecursionError: an array or an object is nested 992 deep at byte {at}"
        )))
    };
    assert_eq!(parsed(&open(992)), Err(uncaught(991)));
    assert_eq!(parsed(&open(2000)), Err(uncaught(991)));
    assert_eq!(parsed(&format!(" {}x", open(992))), Err(uncaught(992)));
    let Err(Ended::Rejected(early)) = parsed(&format!("[x{}", open(992))) else {
        panic!("an error ahead of the 992nd bracket is rejected input");
    };
    assert_eq!(
        early,
        Text::from("JSONDecodeError: expected a value at byte 1")
    );
    let Err(Ended::Rejected(shallow)) = parsed(&format!("{}x", open(991))) else {
        panic!("an error behind 991 open brackets is rejected input");
    };
    assert_eq!(
        shallow,
        Text::from("JSONDecodeError: expected a value at byte 991")
    );
    let taken = format!("{}{}", open(991), "]".repeat(991));
    assert!(parsed(&taken).is_ok());
}

/// The directory opens but reading it fails. `input` returns the read error if `close` succeeds
/// and the close error if `close` fails.
#[test]
fn an_input_is_read_only_where_its_read_and_its_close_both_succeed() {
    let failing = |file: fs::File| {
        close(file)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let scratch = Scratch::new("fis-entry-close");
    let refused = |class: &str, reason: &str, path: &std::path::Path| {
        let shown = Text::from_os(path.as_os_str()).repr();
        Err(Ended::Rejected(Text::from(format!(
            "{class}: {reason}: {shown}"
        ))))
    };
    for name in ["profiles.json", "operator.json"] {
        let path = scratch.0.join(name);
        fs::write(&path, b"{}").expect("the input is written");
        assert_eq!(input(&path, close), Ok(b"{}".to_vec()), "{name}");
        let unclosed = refused("OSError", "[Errno 5] Input/output error", &path);
        assert_eq!(input(&path, failing), unclosed, "{name}");
    }
    let unread = refused("IsADirectoryError", "[Errno 21] Is a directory", &scratch.0);
    assert_eq!(input(&scratch.0, close), unread);
    let unclosed = refused("OSError", "[Errno 5] Input/output error", &scratch.0);
    assert_eq!(input(&scratch.0, failing), unclosed);
}

/// A writer that takes `room` bytes over its writes and then returns each error of `errors` in
/// turn, and takes every write behind them. Its flush fails where `unflushed` is set.
struct Short {
    room: usize,
    errors: Vec<io::ErrorKind>,
    unflushed: bool,
    taken: Vec<u8>,
}

impl Write for Short {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = bytes.len().min(self.room);
        if count == 0 && !self.errors.is_empty() {
            return Err(io::Error::from(self.errors.remove(0)));
        }
        let count = if self.errors.is_empty() {
            bytes.len()
        } else {
            count
        };
        self.room -= count.min(self.room);
        self.taken.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.unflushed {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        Ok(())
    }
}

#[test]
fn the_record_of_standard_error_passes_each_write_on_and_keeps_a_failure_that_no_retry_takes() {
    let short = |errors: &[io::ErrorKind]| Short {
        room: 3,
        errors: errors.to_vec(),
        unflushed: false,
        taken: Vec::new(),
    };
    let mut sink = short(&[io::ErrorKind::BrokenPipe]);
    let mut tracked = Tracked {
        err: &mut sink,
        failed: false,
    };
    assert_eq!(tracked.write(b"abcdef").ok(), Some(3), "the short count");
    assert!(!tracked.failed, "a short write is no failure");
    let suffix = tracked.write(b"def").map_err(|error| error.kind());
    assert_eq!(suffix, Err(io::ErrorKind::BrokenPipe));
    assert!(tracked.failed, "the suffix's error is kept");
    assert!(tracked.write_all(b"ghi").is_ok());
    assert!(
        tracked.failed,
        "a write that succeeds later leaves the record"
    );
    assert_eq!(sink.taken, b"abcghi", "each byte reached the writer once");

    let mut sink = short(&[io::ErrorKind::Interrupted]);
    let mut tracked = Tracked {
        err: &mut sink,
        failed: false,
    };
    assert_eq!(tracked.write(b"abc").ok(), Some(3));
    let again = tracked.write(b"def").map_err(|error| error.kind());
    assert_eq!(again, Err(io::ErrorKind::Interrupted));
    assert!(
        !tracked.failed,
        "an interrupted write is the caller's to retry"
    );
    assert!(
        tracked.flush().is_ok() && !tracked.failed,
        "a flush that succeeds"
    );

    let mut sink = short(&[io::ErrorKind::Interrupted]);
    let mut tracked = Tracked {
        err: &mut sink,
        failed: false,
    };
    let suffix = "def";
    assert!(writeln!(tracked, "abc{suffix}").is_ok());
    assert!(
        !tracked.failed,
        "the writer's own retry took the interruption"
    );
    assert_eq!(sink.taken, b"abcdef\n");

    let mut sink = short(&[io::ErrorKind::BrokenPipe]);
    let mut tracked = Tracked {
        err: &mut sink,
        failed: false,
    };
    assert!(tracked.write_all(b"abcdef").is_err());
    assert!(tracked.failed, "a whole write that fails behind a prefix");
    assert_eq!(sink.taken, b"abc");
}

#[test]
fn a_flush_that_fails_behind_a_line_the_writer_took_is_a_failure_of_the_line() {
    let mut sink = Short {
        room: 0,
        errors: Vec::new(),
        unflushed: true,
        taken: Vec::new(),
    };
    let mut tracked = Tracked {
        err: &mut sink,
        failed: false,
    };
    let line = writeln!(tracked, "abc").map_err(|error| error.kind());
    assert_eq!(line, Err(io::ErrorKind::BrokenPipe));
    assert!(tracked.failed, "the flush behind the line is kept");
    tracked.failed = false;
    assert!(tracked.flush().is_err() && tracked.failed, "a flush alone");
    assert_eq!(sink.taken, b"abc\n", "the writer took the line once");
}
