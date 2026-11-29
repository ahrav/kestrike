//! Each expected value is the script's at the base under Python 3.9.25 (`python3 -I`), the read called
//! with the same path in the same form, its limit and `what` of `file`. Where the open fails, the script
//! writes the interpreter's text of the error after `is unreadable: ` and the read writes the system's
//! text there; a row holds both, and the two sentences agree up to that place.

use std::cell::Cell;
use std::ffi::CString;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use super::{Form, read_at_most, read_file, read_open, read_open_with};
use crate::hit_gate::{Kind, READ_LIMIT, Refusal};
use crate::paths::tests::Scratch;
use crate::text::Text;

fn file() -> Text {
    Text::from("file")
}

/// The result of `read` on a thread of its own, which fails the case where it does not return within ten
/// seconds, as a read that waits on a named pipe would.
fn within<T: Send + 'static>(read: impl FnOnce() -> T + Send + 'static) -> T {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(read());
    });
    receive
        .recv_timeout(Duration::from_secs(10))
        .expect("the read returns within ten seconds")
}

/// A scratch directory holding the regular file `f` of 64 bytes.
fn sixty_four() -> (Scratch, PathBuf) {
    let scratch = Scratch::new("hit-gate-read");
    let path = scratch.0.join("f");
    fs::write(&path, [b'x'; 64]).expect("the file is written");
    (scratch, path)
}

/// The sentence of a refusal of kind [`Kind::Refused`], or a panic naming the outcome.
fn refused(outcome: Result<Vec<u8>, Refusal>) -> String {
    match outcome {
        Err(refusal) if refusal.kind() == Kind::Refused => refusal.to_string(),
        other => panic!("a refusal, not {other:?}"),
    }
}

/// The file reads whole at a limit of its size and is refused one byte below it, the path written as a
/// path object, and a sparse file one byte over [`READ_LIMIT`] is refused where the caller names no limit.
#[test]
fn a_read_stops_at_the_limit() {
    let (scratch, path) = sixty_four();
    let top = scratch.0.display();
    assert_eq!(
        read_file(&path, Form::Path, &file(), Some(64)),
        Ok(vec![b'x'; 64])
    );
    assert_eq!(
        refused(read_file(&path, Form::Path, &file(), Some(63))),
        format!("file PosixPath('{top}/f') exceeds 63 bytes")
    );
    let sparse = scratch.0.join("sparse");
    File::create(&sparse)
        .and_then(|made| made.set_len(READ_LIMIT + 1))
        .expect("the sparse file is made");
    assert_eq!(
        refused(read_file(&sparse, Form::Path, &file(), None)),
        format!("file PosixPath('{top}/sparse') exceeds 1073741824 bytes")
    );
    assert_eq!(
        refused(read_file(&sparse, Form::Text, &file(), None)),
        format!("file '{top}/sparse' exceeds 1073741824 bytes")
    );
}

/// The size check reads the opened file's status alone: at a limit of 63 the reader of the file's bytes is
/// never called. The control arm differs in the limit alone, 64, and there the same reader is called and
/// its bytes returned.
#[test]
fn a_read_refuses_a_file_over_its_callers_limit_before_reading_it() {
    let (scratch, path) = sixty_four();
    let calls = Cell::new(0);
    let counted = |opened: &File, most: u64| {
        calls.set(calls.get() + 1);
        read_at_most(opened, most)
    };
    let opened = File::open(&path).expect("the file opens");
    let read = read_open_with(opened, &path, Form::Path, &file(), Some(64), &counted);
    assert_eq!(read, Ok(vec![b'x'; 64]));
    assert_eq!(calls.get(), 1, "the control arm reads the file");
    let opened = File::open(&path).expect("the file opens");
    let read = read_open_with(opened, &path, Form::Path, &file(), Some(63), &counted);
    assert_eq!(
        refused(read),
        format!(
            "file PosixPath('{}/f') exceeds 63 bytes",
            scratch.0.display()
        )
    );
    assert_eq!(calls.get(), 1, "the file over the limit was read");
}

#[test]
fn a_directory_is_refused_by_name() {
    let scratch = Scratch::new("hit-gate-read");
    assert_eq!(
        refused(read_file(&scratch.0, Form::Text, &file(), None)),
        format!("file '{}' is not a regular file", scratch.0.display())
    );
}

/// A path's name under the case's directory, the limit, the script's sentence with `{top}` for the
/// directory, and the read's where it differs after `is unreadable: `.
type Row = (
    &'static str,
    Option<u64>,
    &'static str,
    Option<&'static str>,
);

/// Each state of a path that the read refuses, each alone in its row. The open follows links, so a link
/// to a directory, a named pipe or a device is refused as that entry is; the kind is read before the
/// size, so a directory is refused as no regular file at a limit of 0. `/proc/self/status` is a regular
/// file of size 0 whose read gives bytes, so it grew while it was read.
#[test]
fn each_state_of_a_path_is_refused_with_the_scripts_sentence() {
    let scratch = Scratch::new("hit-gate-read");
    let top = &scratch.0;
    fs::write(top.join("closed"), "abc").expect("the file is written");
    fs::set_permissions(top.join("closed"), fs::Permissions::from_mode(0o000))
        .expect("the mode is set");
    fs::create_dir(top.join("dir")).expect("the directory is made");
    let fifo = CString::new(top.join("fifo").as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `fifo` is a NUL-terminated path that lives across the call.
    assert_eq!(
        unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) },
        0,
        "the fifo is made"
    );
    let _socket = UnixListener::bind(top.join("socket")).expect("the socket is bound");
    symlink("dir", top.join("dir-link")).expect("linked");
    symlink("fifo", top.join("fifo-link")).expect("linked");
    symlink("/dev/null", top.join("device-link")).expect("linked");
    fs::write(top.join("empty"), "").expect("the file is written");
    // SAFETY: `geteuid` takes no argument and always succeeds.
    let root = unsafe { libc::geteuid() } == 0;
    #[rustfmt::skip]
    let rows: &[Row] = &[
        ("absent", None, "file '{top}/absent' is unreadable: [Errno 2] No such file or directory: '{top}/absent'",
            Some("file '{top}/absent' is unreadable: No such file or directory")),
        ("closed", None, "file '{top}/closed' is unreadable: [Errno 13] Permission denied: '{top}/closed'",
            Some("file '{top}/closed' is unreadable: Permission denied")),
        ("socket", None, "file '{top}/socket' is unreadable: [Errno 6] No such device or address: '{top}/socket'",
            Some("file '{top}/socket' is unreadable: No such device or address")),
        ("a\0b", None, "file '{top}/a\\x00b' is unreadable: embedded null byte",
            Some("file '{top}/a\\x00b' is unreadable: file name contained an unexpected NUL byte")),
        ("dir", None, "file '{top}/dir' is not a regular file", None),
        ("dir", Some(0), "file '{top}/dir' is not a regular file", None),
        ("fifo", None, "file '{top}/fifo' is not a regular file", None),
        ("/dev/null", None, "file '/dev/null' is not a regular file", None),
        ("dir-link", None, "file '{top}/dir-link' is not a regular file", None),
        ("fifo-link", None, "file '{top}/fifo-link' is not a regular file", None),
        ("device-link", None, "file '{top}/device-link' is not a regular file", None),
        ("/proc/self/status", None, "file '/proc/self/status' grew while it was read", None),
    ];
    for &(name, limit, script, tool) in rows {
        if name == "closed" && root {
            continue;
        }
        let path = if name.starts_with('/') {
            PathBuf::from(name)
        } else {
            top.join(name)
        };
        let shown = |sentence: &str| sentence.replace("{top}", &top.display().to_string());
        let expected = shown(tool.unwrap_or(script));
        if tool.is_some() {
            let stated = |sentence: &str| {
                let (before, _) = sentence
                    .split_once(" is unreadable: ")
                    .expect("a row that differs differs after `is unreadable: `");
                before.to_owned()
            };
            assert_eq!(stated(&shown(script)), stated(&expected), "{name}");
        }
        let found = within(move || read_file(&path, Form::Text, &file(), limit));
        assert_eq!(
            refused(found),
            expected,
            "read_file({name:?}, 'file', {limit:?})"
        );
    }
    assert_eq!(
        read_file(&top.join("empty"), Form::Text, &file(), Some(0)),
        Ok(Vec::new()),
        "an empty file reads at a limit of 0"
    );
}

/// The process's memory reads as a regular file of size 0 whose read at offset 0 fails: the script raises
/// the system's error, and the read gives a fault that names the file.
#[test]
fn a_failed_read_is_a_fault() {
    let outcome = read_file(Path::new("/proc/self/mem"), Form::Text, &file(), None);
    let refusal = outcome.expect_err("the read fails");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.to_string(),
        "file '/proc/self/mem' cannot be read: Input/output error"
    );
}

/// A file of the system's device tree reads as 4,096 bytes in its status and holds fewer: the read
/// returns the bytes it gets, as the script does (it returned `b'0-31\n'` on the recording host).
#[test]
fn a_read_shorter_than_the_size_is_returned() {
    let path = Path::new("/sys/devices/system/cpu/online");
    let size = fs::metadata(path).expect("the file has a status").len();
    let expected = fs::read(path).expect("the file reads");
    assert!(
        u64::try_from(expected.len()).expect("a length fits a u64") < size,
        "the file holds fewer bytes than its size"
    );
    assert_eq!(read_file(path, Form::Text, &file(), None), Ok(expected));
}

/// A caller that opened the file itself reads it through [`read_open`] with the same rules: a regular
/// file reads whole, and a directory it opened is refused by kind.
#[test]
fn a_file_its_caller_opened_reads_by_the_same_rules() {
    let (scratch, path) = sixty_four();
    let opened = File::open(&path).expect("the file opens");
    assert_eq!(
        read_open(opened, &path, Form::Text, &file(), None),
        Ok(vec![b'x'; 64])
    );
    let opened = File::open(&scratch.0).expect("the directory opens");
    assert_eq!(
        refused(read_open(opened, &scratch.0, Form::Path, &file(), None)),
        format!(
            "file PosixPath('{}') is not a regular file",
            scratch.0.display()
        )
    );
}
