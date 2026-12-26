use std::ffi::{CStr, OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rustix::fs::FileType;

use super::super::super::answer;
use super::super::super::unheld::tests::closing::{node, opened, watched};
use super::super::super::unheld::{Unopened, on_procfs};
use super::super::{Found, found, found_within, killed, reading, said};
use super::{ABSENT, COMMAND, OWN, UNKNOWN, UNSTATED, behind, unread};
use crate::paths::tests::Scratch;

const OTHER: &str = "it is no regular file";

fn read(file: &Path) -> String {
    killed(OsStr::new("step"), file.as_os_str())
}

/// Detaching the reader lets the test continue after the 10-second timeout even if `read` stays
/// blocked.
fn bounded(file: &Path) -> Option<String> {
    let (handed, taken) = mpsc::channel();
    let named = file.to_owned();
    thread::spawn(move || handed.send(read(&named)));
    taken.recv_timeout(Duration::from_secs(10)).ok()
}

#[test]
fn an_end_file_reads_as_the_command_s_end_the_supervisor_s_or_unknown() {
    let rows: [(Option<&[u8]>, String); 22] = [
        (Some(b"signal 9\n"), COMMAND.to_owned()),
        (Some(b"exit 137\n"), OWN.to_owned()),
        (Some(b""), UNSTATED.to_owned()),
        (None, ABSENT.to_owned()),
        (Some(b"exit 0\n"), behind("exit 0")),
        (Some(b"signal 15\n"), behind("signal 15")),
        (Some(b"exit 255\n"), behind("exit 255")),
        (Some(b"signal 255\n"), behind("signal 255")),
        (Some(b"signal 9"), UNKNOWN.to_owned()),
        (Some(b"signal 9\nexit 0\n"), UNKNOWN.to_owned()),
        (Some(b"signal 9\n\n"), UNKNOWN.to_owned()),
        (Some(b"signal 9\n\0"), UNKNOWN.to_owned()),
        (Some(b"\0"), UNKNOWN.to_owned()),
        (Some(b"\n"), UNKNOWN.to_owned()),
        (Some(b"exit 256\n"), UNKNOWN.to_owned()),
        (Some(b"exit 1000\n"), UNKNOWN.to_owned()),
        (Some(b"signal  9\n"), UNKNOWN.to_owned()),
        (Some(b" signal 9\n"), UNKNOWN.to_owned()),
        (Some(b"signal 999\n"), UNKNOWN.to_owned()),
        (Some(b"signal 9\nsignal 9\n"), UNKNOWN.to_owned()),
        (Some(b"signal 255\n\n"), UNKNOWN.to_owned()),
        (Some(&[b'9'; 1 << 20]), UNKNOWN.to_owned()),
    ];
    let scratch = Scratch::new("killed");
    for (index, (planted, line)) in rows.into_iter().enumerate() {
        let path = scratch.0.join(format!("end-{index}"));
        if let Some(bytes) = planted {
            fs::write(&path, bytes).expect("the end file is planted");
        }
        assert_eq!(read(&path), line, "{planted:?}");
    }
}

#[test]
fn a_file_name_that_holds_a_nul_byte_reads_as_an_end_file_that_was_not_read() {
    let file = OsStr::from_bytes(b"kani\0.end");
    assert_eq!(
        killed(OsStr::new("step"), file),
        unread("file name contained an unexpected NUL byte")
    );
}

#[test]
fn the_word_takes_a_name_and_a_file_and_answers_with_the_reading_s_line() {
    let scratch = Scratch::new("killed-word");
    let path = scratch.0.join("kani-1.end");
    fs::write(&path, b"signal 9\n").expect("the end file is planted");
    let words = [
        OsString::from("killed"),
        OsString::from("kani-1"),
        path.into_os_string(),
    ];
    assert_eq!(
        answer(&words, OsStr::new("absent.json")),
        Ok(
            "kani-1 ended with 137: SIGKILL ended the command, and its supervisor stated that \
             end\n"
                .to_owned()
        )
    );
}

/// The final read checks that `bounded` left the valid end record intact.
#[test]
fn an_entry_that_is_no_regular_file_is_not_read() {
    let scratch = Scratch::new("killed-kinds");
    let at = |name: &str| scratch.0.join(name);
    fs::write(at("end"), b"signal 9\n").expect("the end file is planted");
    symlink("end", at("link")).expect("the link is made");
    symlink("absent", at("dangling")).expect("the link is made");
    let looped = unread("[Errno 40] Too many levels of symbolic links");
    assert_eq!(read(&at("link")), looped);
    assert_eq!(read(&at("dangling")), looped);
    fs::create_dir(at("directory")).expect("the directory is made");
    assert_eq!(read(&at("directory")), unread(OTHER));
    node(at("socket").as_os_str(), FileType::Socket);
    assert_eq!(read(&at("socket")), unread(OTHER));
    node(at("fifo").as_os_str(), FileType::Fifo);
    let mut both = (File::options().read(true).write(true))
        .custom_flags(libc::O_NONBLOCK)
        .open(at("fifo"))
        .expect("the FIFO opens for reading and writing");
    both.write_all(b"signal 9\n")
        .expect("the FIFO takes the line");
    assert_eq!(bounded(&at("fifo")), Some(unread(OTHER)));
    let mut left = [0u8; 9];
    let count = both.read(&mut left).map_err(|error| error.kind());
    assert_eq!((count, &left), (Ok(9), b"signal 9\n"));
}

/// The returned path names the pseudoterminal's slave character device.
fn terminal() -> (OwnedFd, PathBuf) {
    // SAFETY: `posix_openpt` takes its flags by value and returns a new descriptor or -1.
    let opened = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };
    assert!(
        opened >= 0,
        "a terminal opens: {}",
        io::Error::last_os_error()
    );
    // SAFETY: `posix_openpt` returned a new open descriptor that this call alone owns.
    let controller = unsafe { OwnedFd::from_raw_fd(opened) };
    let mut name = [0; 64];
    // SAFETY: the three calls take the open descriptor by value, and `ptsname_r` writes at most
    // `name.len()` bytes, the NUL among them, into `name`, which is live for the call.
    let named = unsafe {
        libc::grantpt(controller.as_raw_fd()) == 0
            && libc::unlockpt(controller.as_raw_fd()) == 0
            && libc::ptsname_r(controller.as_raw_fd(), name.as_mut_ptr(), name.len()) == 0
    };
    assert!(
        named,
        "the terminal's node is named: {}",
        io::Error::last_os_error()
    );
    let bytes = name.map(|byte| byte.to_ne_bytes()[0]);
    let node = CStr::from_bytes_until_nul(&bytes).expect("the name ends in a NUL");
    (
        controller,
        PathBuf::from(OsStr::from_bytes(node.to_bytes())),
    )
}

/// A read open of the watched node generates `IN_OPEN`, and an `O_PATH` open generates no event.
/// The read open after `bounded` verifies that the watch detects `IN_OPEN` for that node.
#[test]
fn a_fifo_or_a_character_device_gets_no_read_open() {
    let scratch = Scratch::new("killed-unopened");
    let fifo = scratch.0.join("fifo");
    node(fifo.as_os_str(), FileType::Fifo);
    let (_controller, device) = terminal();
    let mut seen = Vec::new();
    for path in [&fifo, &device] {
        let mut queue = watched(path.as_os_str());
        let line = bounded(path);
        let read = opened(&mut queue);
        let reopened = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path);
        seen.push((line, read, reopened.is_ok() && opened(&mut queue)));
    }
    let unopened = (Some(unread(OTHER)), false, true);
    assert_eq!(seen, [unopened.clone(), unopened]);
}

/// Opening the FIFO's write end unblocks a reader waiting in `open`.
#[test]
fn a_fifo_with_no_writer_does_not_hold_the_reading() {
    let scratch = Scratch::new("killed-fifo");
    let fifo = scratch.0.join("fifo");
    node(fifo.as_os_str(), FileType::Fifo);
    let line = bounded(&fifo);
    drop(
        File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo),
    );
    assert_eq!(line, Some(unread(OTHER)));
}

#[test]
fn an_open_that_fails_on_an_entry_that_may_stand_reads_as_unknown_with_the_error() {
    let scratch = Scratch::new("killed-failed");
    fs::write(scratch.0.join("file"), b"").expect("the file is planted");
    assert_eq!(
        read(&scratch.0.join("file/end")),
        unread("[Errno 20] Not a directory")
    );
    let long = scratch.0.join("e".repeat(256));
    assert_eq!(read(&long), unread("[Errno 36] File name too long"));
    assert_eq!(read(&scratch.0.join("absent/end")), ABSENT);
}

/// `Status` and `Reopened` carry errors from querying metadata on the held `O_PATH` descriptor and
/// from reopening it, so their `ENOENT` leaves the end unknown. `Named` carries the error from
/// opening the name, whose `ENOENT` is a vacant name.
#[test]
fn enoent_reads_as_an_absent_end_file_from_the_open_by_name_alone() {
    let error = || io::Error::from_raw_os_error(libc::ENOENT);
    let line = |unopened: Unopened| said(OsStr::new("step"), &reading(Err(unopened)));
    let unknown = unread("[Errno 2] No such file or directory");
    assert_eq!(line(Unopened::Status(error())), unknown);
    assert_eq!(line(Unopened::Reopened(error())), unknown);
    assert_eq!(line(Unopened::Named(error())), ABSENT);
}

#[test]
fn a_descriptor_directory_that_does_not_serve_the_reopen_reads_as_unknown_with_its_reason() {
    let scratch = Scratch::new("killed-descriptors");
    let end = scratch.0.join("end");
    fs::write(&end, b"signal 9\n").expect("the end file is planted");
    let absent = scratch.0.join("absent");
    assert_eq!(
        found_within(&absent, on_procfs, end.as_os_str()),
        Found::Unread(format!(
            "{} does not resolve, which the read needs",
            absent.display()
        ))
    );
    assert_eq!(
        found_within(&scratch.0, on_procfs, end.as_os_str()),
        Found::Unread(format!(
            "{} is no directory of a procfs, which the read needs",
            scratch.0.display()
        ))
    );
}

#[test]
fn the_read_of_a_file_past_one_line_takes_one_byte_more_than_the_longest_line() {
    let scratch = Scratch::new("killed-taken");
    let path = scratch.0.join("end");
    fs::write(&path, [b'9'; 1 << 20]).expect("the end file is planted");
    assert_eq!(found(path.as_os_str()), Found::Bytes(vec![b'9'; 12]));
}
