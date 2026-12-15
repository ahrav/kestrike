use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rustix::fs::{CWD, FileType, Mode, mknodat};

use super::super::answer;
use super::{Found, TAKEN, found, held, killed, said};
use crate::paths::tests::Scratch;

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

fn read(file: &Path) -> String {
    killed(OsStr::new("step"), file.as_os_str())
}

fn node(path: &Path, kind: FileType) {
    mknodat(CWD, path, kind, Mode::from_raw_mode(0o600), 0)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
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

/// The FIFO holds a line that reads as the command's end, and the test holds both of its ends, so
/// a read of the FIFO would return that line at once.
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
    assert_eq!(read(&at("directory")), unread("it is no regular file"));
    node(&at("socket"), FileType::Socket);
    assert_eq!(
        read(&at("socket")),
        unread("[Errno 6] No such device or address")
    );
    node(&at("fifo"), FileType::Fifo);
    let mut both = (File::options().read(true).write(true))
        .open(at("fifo"))
        .expect("the FIFO opens for reading and writing");
    both.write_all(b"signal 9\n")
        .expect("the FIFO takes the line");
    assert_eq!(read(&at("fifo")), unread("it is no regular file"));
    let mut left = [0u8; 9];
    both.read_exact(&mut left)
        .expect("the FIFO still holds the line");
    assert_eq!(&left, b"signal 9\n");
}

/// Opening the FIFO's write end unblocks a reader waiting in `open`.
#[test]
fn a_fifo_with_no_writer_does_not_hold_the_reading() {
    let scratch = Scratch::new("killed-fifo");
    let fifo = scratch.0.join("fifo");
    node(&fifo, FileType::Fifo);
    let (handed, taken) = mpsc::channel();
    let named = fifo.clone();
    let reader = thread::spawn(move || handed.send(read(&named)));
    let answer = taken.recv_timeout(Duration::from_secs(10));
    drop(
        File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo),
    );
    reader
        .join()
        .expect("the reader's thread ends")
        .expect("the answer is handed over");
    assert_eq!(answer, Ok(unread("it is no regular file")));
}

#[test]
fn an_open_that_fails_on_an_entry_that_may_stand_reads_as_unknown_with_the_error() {
    let scratch = Scratch::new("killed-unopened");
    fs::write(scratch.0.join("file"), b"").expect("the file is planted");
    assert_eq!(
        read(&scratch.0.join("file/end")),
        unread("[Errno 20] Not a directory")
    );
    let long: PathBuf = scratch.0.join("e".repeat(256));
    assert_eq!(read(&long), unread("[Errno 36] File name too long"));
    assert_eq!(read(&scratch.0.join("absent/end")), ABSENT);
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
    let scratch = Scratch::new("killed-taken");
    let path = scratch.0.join("end");
    fs::write(&path, [b'9'; 1 << 20]).expect("the end file is planted");
    assert_eq!(found(path.as_os_str()), Found::Bytes(vec![b'9'; 12]));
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
