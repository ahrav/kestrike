use std::ffi::OsStr;
use std::io::{self, Read};

use super::{Found, TAKEN, held, said};

const COMMAND: &str =
    "step ended with 137: SIGKILL ended the command, and its supervisor stated that end\n";

const OWN: &str =
    "step ended with 137: the command exited 137, and its supervisor stated that end\n";

const UNSTATED: &str = "step ended with 137 and no end of its command stated: SIGKILL ended the \
                        supervisor, and the command may still run\n";

const ABSENT: &str = "step ended with 137 and no end file: SIGKILL ended the supervisor ahead of \
                      its command's start\n";

const UNKNOWN: &str = "step ended with 137, and its end file states no end: which of the command \
                       and its supervisor SIGKILL ended is unknown\n";

fn behind(end: &str) -> String {
    format!(
        "step ended with 137 behind the stated end {end} of its command: SIGKILL ended the \
         supervisor behind that statement\n"
    )
}

fn unread(reason: &str) -> String {
    format!(
        "step ended with 137, and its end file was not read ({reason}): which of the command \
         and its supervisor SIGKILL ended is unknown\n"
    )
}

#[test]
fn each_finding_at_an_end_file_s_name_has_its_line() {
    let bytes = |bytes: &[u8]| Found::Bytes(bytes.to_vec());
    let rows = [
        (Found::Absent, ABSENT.to_owned()),
        (Found::Unread("a reason".to_owned()), unread("a reason")),
        (bytes(b""), UNSTATED.to_owned()),
        (bytes(b"signal 9\n"), COMMAND.to_owned()),
        (bytes(b"exit 137\n"), OWN.to_owned()),
        (bytes(b"signal 15\n"), behind("signal 15")),
        (bytes(b"exit 0\n"), behind("exit 0")),
        (bytes(b"signal 9"), UNKNOWN.to_owned()),
        (bytes(b"signal 9\n\0\0\0"), UNKNOWN.to_owned()),
    ];
    for (found, line) in rows {
        assert_eq!(said(OsStr::new("step"), &found), line, "{found:?}");
    }
}

struct Counted(usize);

impl Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = buffer.len().min(4096 - self.0);
        buffer[..count].fill(b'9');
        self.0 += count;
        Ok(count)
    }
}

#[test]
fn the_read_takes_one_byte_more_than_the_longest_line() {
    let mut source = Counted(0);
    assert_eq!(held(&mut source), Found::Bytes(vec![b'9'; 12]));
    assert_eq!((source.0, TAKEN), (12, 12));
}

struct Failing(Option<&'static [u8]>);

impl Read for Failing {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.0.take() {
            Some(bytes) => {
                buffer[..bytes.len()].copy_from_slice(bytes);
                Ok(bytes.len())
            }
            None => Err(io::Error::from_raw_os_error(libc::EIO)),
        }
    }
}

#[test]
fn a_failed_read_reads_as_unknown_with_the_error_whatever_bytes_came_first() {
    let failed = Found::Unread("[Errno 5] Input/output error".to_owned());
    assert_eq!(held(Failing(None)), failed);
    assert_eq!(held(Failing(Some(b"signal 9\n"))), failed);
    assert_eq!(
        said(OsStr::new("step"), &failed),
        unread("[Errno 5] Input/output error")
    );
}

#[cfg(target_os = "linux")]
#[path = "killed_file_tests.rs"]
mod files;
