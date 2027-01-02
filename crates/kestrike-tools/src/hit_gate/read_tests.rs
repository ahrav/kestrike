//! Each expected value of a read through `read_file` or `read_open` is the script's at the base under
//! Python 3.9.25 (`python3 -I`), the read called
//! with the same path in the same form, its limit and `what` of `file`. Where the open fails, the script
//! writes the interpreter's text of the error after `is unreadable: ` and the read writes the system's
//! text there; a row holds both, and the two sentences agree up to that place. The cases of an
//! unassigned code point and of a surrogate spelling hold the library's sentence, and their comments
//! give the script's. A case that calls `read_at_most`, `read_in_blocks`, `block_of` or `read_open_with`
//! with a planted source, status, read or close holds the library's own requests, blocks and fault
//! sentences.

use std::cell::{Cell, RefCell};
use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, mpsc};
use std::time::Duration;

use super::{
    Form, ReadStep, Status, Steps, Watch, block_of, read_at_most, read_file, read_in_blocks,
    read_open, read_open_with, status_of,
};
use crate::fixtures::close;
use crate::genmc::case::tests::socket_at;
use crate::heap::{limited, refusals};
use crate::hit_gate::run_support::as_object;
use crate::hit_gate::test_support::plain_scratch;
use crate::hit_gate::{Kind, READ_LIMIT, Refusal};
use crate::json;
use crate::paths::tests::{Scratch, names_in};
use crate::text::Text;

static RECORDED_READ: LazyLock<json::Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("read_guard_recorded.json"))
        .expect("the read recording has unique keys")
});

fn recorded_read(name: &str) -> &'static json::Object {
    let rows = as_object(
        as_object(&RECORDED_READ)
            .get("rows")
            .expect("the read rows stand"),
    );
    as_object(
        rows.get(name)
            .unwrap_or_else(|| panic!("missing read row {name}")),
    )
}

fn fail_close(opened: File) -> io::Result<()> {
    close(opened)?;
    Err(io::Error::from_raw_os_error(libc::EIO))
}

fn file() -> Text {
    Text::from("file")
}

/// The steps of a read with the opened file's own status and the given read and close.
fn steps<'s>(read: ReadStep<'s>, close: &'s dyn Fn(File) -> io::Result<()>) -> Steps<'s> {
    Steps {
        status: &status_of,
        read,
        close,
    }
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
    let scratch = plain_scratch("hit-gate-read");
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

#[test]
fn the_read_guards_return_the_recorded_bytes_or_named_refusal() {
    let (scratch, regular) = sixty_four();
    let top = &scratch.0;
    let sparse_path = top.join("sparse");
    let sparse = File::create_new(&sparse_path).expect("the sparse file is created");
    crate::hit_gate::test_support::sparse(&sparse, READ_LIMIT + 1);
    drop(sparse);
    let fifo =
        CString::new(top.join("fifo").as_os_str().as_bytes()).expect("the FIFO name encodes");
    // SAFETY: The NUL-terminated name lives across the call, which reads it alone.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let before = names_in(top);
    for (name, path, form, limit, open) in [
        ("at limit", regular.clone(), Form::Path, Some(64), false),
        ("over limit", regular.clone(), Form::Path, Some(63), false),
        ("open at limit", regular.clone(), Form::Path, Some(64), true),
        (
            "open over limit",
            regular.clone(),
            Form::Path,
            Some(63),
            true,
        ),
        ("absent", top.join("absent"), Form::Text, None, false),
        ("fifo", top.join("fifo"), Form::Text, None, false),
        (
            "default limit",
            sparse_path.clone(),
            Form::Text,
            None,
            false,
        ),
        ("directory", top.clone(), Form::Path, Some(0), false),
        (
            "growth",
            PathBuf::from("/proc/self/status"),
            Form::Text,
            None,
            false,
        ),
    ] {
        let found = within(move || {
            if open {
                let opened = File::open(&path).expect("the fixture is open");
                read_open(opened, &path, form, &file(), limit)
            } else {
                read_file(&path, form, &file(), limit)
            }
        });
        let row = recorded_read(name);
        let as_text = crate::hit_gate::run_support::as_text;
        match (row.get("bytes"), row.get("refused")) {
            (Some(bytes), None) => {
                assert_eq!(found, Ok(as_text(bytes).as_bytes().to_vec()), "{name}")
            }
            (None, Some(sentence)) => {
                let expected = as_text(sentence);
                let expected = if name == "absent" {
                    assert_eq!(
                        expected,
                        "file '{dir}/absent' is unreadable: [Errno 2] No such file or directory: '{dir}/absent'"
                    );
                    "file '{dir}/absent' is unreadable: No such file or directory"
                } else {
                    expected
                };
                let got =
                    refused(found).replace(top.to_str().expect("a UTF-8 scratch path"), "{dir}");
                assert_eq!(got, expected, "{name}");
            }
            _ => panic!("{name}: one outcome is required"),
        }
        crate::hit_gate::test_support::replay_support::used("read", name);
    }
    assert_eq!(names_in(top), before);
    assert_eq!(fs::read(regular).expect("the bytes stay"), [b'x'; 64]);
    assert_eq!(
        fs::metadata(sparse_path)
            .expect("the sparse file stays")
            .len(),
        READ_LIMIT + 1
    );
}

#[test]
fn a_failed_close_returns_reference_bytes_and_faults_in_rust() {
    let name = "failed close";
    let expected = recorded_read(name);
    let bytes = crate::hit_gate::run_support::as_text(
        expected.get("bytes").expect("the reference returned bytes"),
    );
    let (scratch, path) = sixty_four();
    let read = |opened: &File, most, block| read_at_most(opened, most, block);
    let reported = |closed: &dyn Fn(File) -> io::Result<()>| {
        read_open_with(
            File::open(&path).expect("the fixture is open"),
            &path,
            Form::Path,
            &file(),
            None,
            &steps(&read, closed),
        )
    };
    assert_eq!(reported(&close), Ok(bytes.as_bytes().to_vec()));
    let fault = reported(&fail_close).expect_err("the Rust guard reports the failed close");
    assert_eq!(fault.kind(), Kind::Fault);
    assert_eq!(
        fault.to_string(),
        format!(
            "file PosixPath('{}/f') cannot be closed: Input/output error",
            scratch.0.display()
        )
    );
    assert_eq!(
        fs::read(&path).expect("the input stays unchanged"),
        bytes.as_bytes()
    );
    crate::hit_gate::test_support::replay_support::used("read", name);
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
    let made = File::create(&sparse).expect("the sparse file is made");
    crate::hit_gate::test_support::sparse(&made, READ_LIMIT + 1);
    drop(made);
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
/// never called. The control arm differs in the limit alone, 64, and there the same reader is called once,
/// asked for one byte past the size, and its bytes returned.
#[test]
fn a_read_refuses_a_file_over_its_callers_limit_before_reading_it() {
    let (scratch, path) = sixty_four();
    let asked = Cell::new(Vec::new());
    let counted = |opened: &File, most: u64, block: usize| {
        let mut calls = asked.take();
        calls.push(most);
        asked.set(calls);
        read_at_most(opened, most, block)
    };
    let opened = File::open(&path).expect("the file opens");
    let read = read_open_with(
        opened,
        &path,
        Form::Path,
        &file(),
        Some(64),
        &steps(&counted, &close),
    );
    assert_eq!(read, Ok(vec![b'x'; 64]));
    assert_eq!(
        asked.take(),
        [65],
        "the control arm reads the size and one byte"
    );
    let opened = File::open(&path).expect("the file opens");
    let read = read_open_with(
        opened,
        &path,
        Form::Path,
        &file(),
        Some(63),
        &steps(&counted, &close),
    );
    assert_eq!(
        refused(read),
        format!(
            "file PosixPath('{}/f') exceeds 63 bytes",
            scratch.0.display()
        )
    );
    assert_eq!(
        asked.take(),
        Vec::<u64>::new(),
        "the file over the limit was read"
    );
}

#[test]
fn a_directory_is_refused_by_name() {
    let scratch = plain_scratch("hit-gate-read");
    assert_eq!(
        refused(read_file(&scratch.0, Form::Text, &file(), None)),
        format!("file '{}' is not a regular file", scratch.0.display())
    );
}

/// A path's name under the case's directory, the limit, the script's sentence with `{top}` for the
/// directory, and the read's where it differs after `is unreadable: `. Run as root, the row of a file of
/// mode 0 expects its bytes, which the script also reads as root.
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
    let scratch = plain_scratch("hit-gate-read");
    let top = &scratch.0;
    fs::write(top.join("closed"), "abc").expect("the file is written");
    fs::set_permissions(top.join("closed"), fs::Permissions::from_mode(0o000))
        .expect("the mode is set");
    fs::create_dir(top.join("dir")).expect("the directory is made");
    fs::write(top.join("dir/entry"), "").expect("the entry is written");
    assert!(
        fs::metadata(top.join("dir"))
            .expect("the directory has a status")
            .len()
            > 0,
        "the directory's size passes a limit of 0, so its row shows the kind read before the size"
    );
    let fifo = CString::new(top.join("fifo").as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `fifo` is a NUL-terminated path that lives across the call.
    assert_eq!(
        unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) },
        0,
        "the fifo is made"
    );
    socket_at(&top.join("socket"));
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
            let read = read_file(&top.join(name), Form::Text, &file(), limit);
            assert_eq!(read, Ok(b"abc".to_vec()), "root reads a file of mode 0");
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
/// returns the bytes it gets. The script returned `b'0-31\n'` for it on the recording host.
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

/// A path object stands in its pure POSIX form, which the open and the sentence both use: a `//` inside the
/// path and a `.` component drop, a trailing `/` drops so a regular file named with one opens, a root of two
/// slashes stays and one of three becomes `/`, a `..` component stays, the empty path is `.`, and a name that
/// holds `'` is written between double quotes. A string stands as given. Each row is the script's read at a
/// limit of 63, as a string and as a path object, recorded under Python 3.9.25; the script writes `[Errno N]
/// <reason>: <path>` after `is unreadable: ` where the read writes the system's reason.
#[test]
fn a_path_object_is_read_and_named_in_its_pure_form() {
    let (scratch, _) = sixty_four();
    let top = scratch.0.display().to_string();
    fs::create_dir(scratch.0.join("sub")).expect("the directory is made");
    fs::write(scratch.0.join("a'b"), [b'x'; 64]).expect("the file is written");
    assert!(
        !Path::new("/x-absent").exists(),
        "the rows at the root read a name the host lacks"
    );
    #[rustfmt::skip]
    let rows: [(String, &str, &str); 8] = [
        (format!("{top}//sub/./f"), "file '{top}//sub/./f' is unreadable: No such file or directory",
            "file PosixPath('{top}/sub/f') is unreadable: No such file or directory"),
        (format!("{top}/f/"), "file '{top}/f/' is unreadable: Not a directory",
            "file PosixPath('{top}/f') exceeds 63 bytes"),
        (format!("{top}/sub//"), "file '{top}/sub//' is not a regular file",
            "file PosixPath('{top}/sub') is not a regular file"),
        (String::new(), "file '' is unreadable: No such file or directory", "file PosixPath('.') is not a regular file"),
        ("//x-absent".to_owned(), "file '//x-absent' is unreadable: No such file or directory",
            "file PosixPath('//x-absent') is unreadable: No such file or directory"),
        ("///x-absent".to_owned(), "file '///x-absent' is unreadable: No such file or directory",
            "file PosixPath('/x-absent') is unreadable: No such file or directory"),
        (format!("{top}/sub/../f"), "file '{top}/sub/../f' exceeds 63 bytes",
            "file PosixPath('{top}/sub/../f') exceeds 63 bytes"),
        (format!("{top}/a'b"), "file \"{top}/a'b\" exceeds 63 bytes", "file PosixPath(\"{top}/a'b\") exceeds 63 bytes"),
    ];
    for (path, text, object) in rows {
        let path = PathBuf::from(path);
        for (form, expected) in [(Form::Text, text), (Form::Path, object)] {
            assert_eq!(
                refused(read_file(&path, form, &file(), Some(63))),
                expected.replace("{top}", &top),
                "read_file({}, {form:?})",
                path.display()
            );
        }
    }
}

/// A reader that returns one byte past the size gives the refusal of a file that grew, in either form,
/// and the same reader one byte short of it gives its bytes.
#[test]
fn a_file_that_reads_longer_than_its_size_is_refused() {
    let (scratch, path) = sixty_four();
    let longer =
        |_: &File, most: u64, _: usize| Ok(vec![b'x'; usize::try_from(most).expect("a size fits")]);
    let shorter = |_: &File, most: u64, _: usize| {
        Ok(vec![b'x'; usize::try_from(most - 1).expect("a size fits")])
    };
    let top = scratch.0.display();
    for (form, shown) in [
        (Form::Text, format!("'{top}/f'")),
        (Form::Path, format!("PosixPath('{top}/f')")),
    ] {
        let opened = File::open(&path).expect("the file opens");
        assert_eq!(
            refused(read_open_with(
                opened,
                &path,
                form,
                &file(),
                None,
                &steps(&longer, &close)
            )),
            format!("file {shown} grew while it was read")
        );
        let opened = File::open(&path).expect("the file opens");
        assert_eq!(
            read_open_with(opened, &path, form, &file(), None, &steps(&shorter, &close)),
            Ok(vec![b'x'; 64])
        );
    }
}

/// The read a row of a failed close takes: the file's own, one that gives a byte past the size, or one
/// that fails.
#[derive(Clone, Copy)]
enum Reading {
    Own,
    Longer,
    Failing,
}

/// A path, the limit, the read, and the outcome of a close that succeeds.
type CloseRow<'a> = (
    &'a Path,
    Option<u64>,
    Reading,
    Result<Vec<u8>, (Kind, String)>,
);

/// A failed close stands in place of each outcome after the open: a read's bytes, a refusal by kind, a
/// refusal by size, a file that grew and a failed read. The control arm closes with `close(2)` itself and
/// gets each outcome as it stands.
#[test]
fn a_failed_close_replaces_every_outcome_after_the_open() {
    let (scratch, path) = sixty_four();
    let own = |opened: &File, most: u64, block: usize| read_at_most(opened, most, block);
    let longer =
        |_: &File, most: u64, _: usize| Ok(vec![b'x'; usize::try_from(most).expect("a size fits")]);
    let broken = |_: &File, _: u64, _: usize| Err(std::io::Error::from_raw_os_error(libc::EIO));
    let top = scratch.0.display().to_string();
    let rows: [CloseRow<'_>; 5] = [
        (&path, None, Reading::Own, Ok(vec![b'x'; 64])),
        (
            &scratch.0,
            None,
            Reading::Own,
            Err((Kind::Refused, format!("file '{top}' is not a regular file"))),
        ),
        (
            &path,
            Some(63),
            Reading::Own,
            Err((Kind::Refused, format!("file '{top}/f' exceeds 63 bytes"))),
        ),
        (
            &path,
            None,
            Reading::Longer,
            Err((
                Kind::Refused,
                format!("file '{top}/f' grew while it was read"),
            )),
        ),
        (
            &path,
            None,
            Reading::Failing,
            Err((
                Kind::Fault,
                format!("file '{top}/f' cannot be read: Input/output error"),
            )),
        ),
    ];
    for (at, limit, reading, outcome) in rows {
        let read: ReadStep<'_> = match reading {
            Reading::Own => &own,
            Reading::Longer => &longer,
            Reading::Failing => &broken,
        };
        let opened = File::open(at).expect("the path opens");
        let found = read_open_with(opened, at, Form::Text, &file(), limit, &steps(read, &close));
        assert_eq!(
            found.map_err(|refusal| (refusal.kind(), refusal.to_string())),
            outcome,
            "{}",
            at.display()
        );
        let opened = File::open(at).expect("the path opens");
        let refusal = read_open_with(
            opened,
            at,
            Form::Text,
            &file(),
            limit,
            &steps(read, &fail_close),
        )
        .expect_err("a failed close is a fault");
        assert_eq!(refusal.kind(), Kind::Fault);
        let shown = if at == path {
            format!("'{top}/f'")
        } else {
            format!("'{top}'")
        };
        assert_eq!(
            refusal.to_string(),
            format!("file {shown} cannot be closed: Input/output error")
        );
    }
}

/// A reservation of room for more bytes than the address space holds fails as an error of its own kind,
/// which the read gives as a fault that names the file.
#[test]
fn a_read_whose_bytes_do_not_fit_in_memory_is_a_fault() {
    let (scratch, path) = sixty_four();
    let opened = File::open(&path).expect("the file opens");
    let error = read_at_most(&opened, u64::MAX, 4096).expect_err("no room is reserved");
    assert_eq!(error.kind(), std::io::ErrorKind::OutOfMemory);
    let whole = |opened: &File, _: u64, block: usize| read_at_most(opened, u64::MAX, block);
    let opened = File::open(&path).expect("the file opens");
    let refusal = read_open_with(
        opened,
        &path,
        Form::Text,
        &file(),
        None,
        &steps(&whole, &close),
    )
    .expect_err("the read is a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.to_string(),
        format!(
            "file '{}/f' cannot be read: the bytes do not fit in memory",
            scratch.0.display()
        )
    );
}

/// The variable that names the start of a case that [`apart`] runs in a process of its own.
const APART: &str = "KESTRIKE_HIT_GATE_READ_APART";

/// `apart` returns true in the process that runs the case `name` of this module alone, and starts
/// that process otherwise, with a new scratch directory as its working directory. A case that
/// runs its body there names its files by relative paths, which open them whatever the scratch
/// directory's own path holds, and meets no watch of another case.
fn apart(name: &str) -> bool {
    if crate::restart::started_again(APART).is_some() {
        return true;
    }
    let scratch = Scratch::new("hit-gate-read-apart");
    let executable = std::env::current_exe().expect("the test executable is named");
    let mut launcher = std::process::Command::new(executable);
    launcher.current_dir(&scratch.0);
    crate::restart::rerun(launcher, module_path!(), name, APART);
    false
}

/// Where the allocator refuses the room for a file's bytes and each request behind it, the read is
/// the marked fault. `read_sized` makes two requests, for the bytes' room and for the first bytes of
/// the sentence, and the limit refuses both. `read_open_with`, over the file's path of one byte
/// and under a limit of that byte, makes the same two refused requests and asks for no place of
/// the refused read: a watch stands, so a place would ask for the working directory's path, and
/// that request would end the test executable.
#[test]
fn a_read_whose_bytes_and_sentence_find_no_room_is_the_marked_fault() {
    if !apart("a_read_whose_bytes_and_sentence_find_no_room_is_the_marked_fault") {
        return;
    }
    let path = Path::new("f");
    fs::write(path, [b'x'; 64]).expect("the file is written");
    let what = file();
    let own = |opened: &File, most: u64, block: usize| read_at_most(opened, most, block);
    let steps = steps(&own, &close);
    let opened = File::open(path).expect("the file opens");
    let name = || super::try_named(path, Form::Text, &what);
    let (outcome, asks) = limited(0, || {
        refusals(|| super::read_sized(&opened, &name, READ_LIMIT, &steps))
    });
    assert_eq!(outcome, Err(Refusal::unfit()));
    assert_eq!(asks, 2, "requests the limit refused");
    let home = fs::canonicalize(".").expect("the working directory resolves");
    let watch = Watch::over(&home);
    let (outcome, asks) = limited(1, || {
        refusals(|| read_open_with(opened, path, Form::Text, &what, None, &steps))
    });
    drop(watch);
    assert_eq!(outcome, Err(Refusal::unfit()));
    assert_eq!(
        asks, 2,
        "requests the limit refused behind the path's one byte"
    );
}

/// The read asks nothing for its path ahead of the file's bytes. Under a limit that refuses every
/// request, a file under its whole path is the marked fault in either form, behind two refused
/// requests: for the bytes' room and for the first request of the sentence. The text form borrows
/// the path and is refused the copy of it that the sentence takes; the pure form is refused the
/// room of its spelling. A read that spelled its path ahead of the bytes by a request that ends
/// the process, to hold it across the read, would end the test executable at that request.
#[test]
fn a_read_under_its_whole_path_asks_nothing_for_the_path_ahead_of_its_bytes() {
    let scratch = Scratch::new("hit-gate-read-whole");
    let path = scratch.0.join("f");
    fs::write(&path, [b'x'; 64]).expect("the file is written");
    let what = file();
    let own = |opened: &File, most: u64, block: usize| read_at_most(opened, most, block);
    let steps = steps(&own, &close);
    for (form, label) in [(Form::Text, "the text form"), (Form::Path, "the pure form")] {
        let opened = File::open(&path).expect("the file opens");
        let (outcome, asks) = limited(0, || {
            refusals(|| read_open_with(opened, &path, form, &what, None, &steps))
        });
        assert_eq!(outcome, Err(Refusal::unfit()), "{label}");
        assert_eq!(asks, 2, "requests the limit refused: {label}");
    }
}

/// When the read asks for the file's bytes it has been refused nothing, so of the two refused
/// requests of the case above the bytes' is the first. The file's name takes 200 bytes, and the
/// limit refuses a request of that length and grants the few bytes that an unwinding takes. The
/// read step unwinds at its entry, so the refused requests counted are those ahead of it: none, in
/// either form. A read that asked for its path's spelling ahead of the bytes and kept the refusal
/// for its sentence would count two behind the whole read as well, and one here.
#[test]
fn a_read_has_been_refused_nothing_for_its_path_when_it_asks_for_its_bytes() {
    const UNWINDS: usize = 128;
    let scratch = Scratch::new("hit-gate-read-order");
    let path = scratch.0.join("f".repeat(200));
    fs::write(&path, [b'x'; 64]).expect("the file is written");
    let what = file();
    for (form, label) in [(Form::Text, "the text form"), (Form::Path, "the pure form")] {
        let entered = Cell::new(false);
        let unwinds = |_: &File, _: u64, _: usize| -> io::Result<Vec<u8>> {
            entered.set(true);
            resume_unwind(Box::new(()))
        };
        let steps = steps(&unwinds, &close);
        let opened = File::open(&path).expect("the file opens");
        let read = AssertUnwindSafe(|| read_open_with(opened, &path, form, &what, None, &steps));
        let (unwound, asks) = limited(UNWINDS, || refusals(|| catch_unwind(read)));
        assert!(unwound.is_err() && entered.get(), "{label}");
        assert_eq!(asks, 0, "requests refused ahead of the bytes: {label}");
    }
}

/// A read that returns its bytes builds no table of its path's parts and spells the path only
/// for a watch. The path reaches the file through 256 repetitions of `d/..`, so a table of its 513
/// parts, at sixteen bytes a part, takes a request above [`PARTS`] bytes, while the file's bytes,
/// the read's one block, the pure spelling and each request of a place stay within them. The read
/// gives its bytes with no watch and under one, which holds the read under the file's own name.
/// A read that spelled the path through a table of its parts would end the test executable at the
/// table's request.
///
/// The case runs in a process of its own, where no watch of another case lives. With no watch the
/// read asks nothing for the path: under [`BLOCK`], which refuses the room of the spelling, it
/// gives its bytes and is refused no request. A read that asked for the spelling ahead of the
/// watch and dropped the refusal would be refused one.
#[test]
fn a_read_by_the_pure_form_of_a_path_of_many_parts_builds_no_table_of_them() {
    const HELLO: &str = "ce013625030ba8dba906f756967f9e9ca394464a";
    const PARTS: usize = 1 << 13;
    const BLOCK: usize = 512;
    if !apart("a_read_by_the_pure_form_of_a_path_of_many_parts_builds_no_table_of_them") {
        return;
    }
    let home = fs::canonicalize(".").expect("the working directory resolves");
    fs::create_dir("d").expect("the directory is made");
    fs::write("f", b"hello\n").expect("the file is written");
    let path = PathBuf::from(format!("{}f", "d/../".repeat(256)));
    assert!(path.as_os_str().len() > BLOCK && 2 * path.as_os_str().len() <= PARTS);
    let what = file();
    let own = |opened: &File, most: u64, _: usize| read_at_most(opened, most, BLOCK);
    let steps = steps(&own, &close);
    let read = |limit: usize| {
        let opened = File::open(&path).expect("the file opens");
        limited(limit, || {
            refusals(|| read_open_with(opened, &path, Form::Path, &what, None, &steps))
        })
    };
    let hello = || Ok(b"hello\n".to_vec());
    assert_eq!(read(PARTS), (hello(), 0), "with no watch");
    assert_eq!(read(BLOCK), (hello(), 0), "with no watch and no room");
    let watch = Watch::over(&home);
    assert_eq!(read(PARTS).0, hello(), "under a watch");
    assert_eq!(watch.seen(), [(PathBuf::from("f"), Some(HELLO.to_owned()))]);
}

/// Under a watch, a read whose place finds no room for its path's spelling is the marked fault
/// and notes nothing: a watch's record holds each read that gave bytes, so such a read gives
/// none. The limit grants the file's bytes and the read's one block and refuses the one request
/// of the pure spelling, behind which the read asks for nothing more and closes the file once.
/// With room the same read gives its bytes, and the watch holds it. The case runs in a process
/// of its own, so its watch asks no read of another case for a place.
#[test]
fn a_read_under_a_watch_whose_spelling_finds_no_room_is_the_marked_fault_and_notes_nothing() {
    const HELLO: &str = "ce013625030ba8dba906f756967f9e9ca394464a";
    const BLOCK: usize = 512;
    if !apart(
        "a_read_under_a_watch_whose_spelling_finds_no_room_is_the_marked_fault_and_notes_nothing",
    ) {
        return;
    }
    let home = fs::canonicalize(".").expect("the working directory resolves");
    fs::create_dir("d").expect("the directory is made");
    fs::write("f", b"hello\n").expect("the file is written");
    let path = PathBuf::from(format!("{}f", "d/../".repeat(256)));
    assert!(path.as_os_str().len() > BLOCK);
    let what = file();
    let own = |opened: &File, most: u64, _: usize| read_at_most(opened, most, BLOCK);
    let closes = Cell::new(0);
    let counted = |opened: File| {
        closes.set(closes.get() + 1);
        close(opened)
    };
    let steps = steps(&own, &counted);
    let watch = Watch::over(&home);
    let opened = File::open(&path).expect("the file opens");
    let (outcome, asks) = limited(BLOCK, || {
        refusals(|| read_open_with(opened, &path, Form::Path, &what, None, &steps))
    });
    assert_eq!(outcome, Err(Refusal::unfit()));
    assert_eq!((asks, closes.get()), (1, 1), "refused requests and closes");
    assert_eq!(watch.seen(), []);
    let opened = File::open(&path).expect("the file opens");
    let roomy = read_open_with(opened, &path, Form::Path, &what, None, &steps);
    assert_eq!(roomy, Ok(b"hello\n".to_vec()));
    assert_eq!(watch.seen(), [(PathBuf::from("f"), Some(HELLO.to_owned()))]);
}

/// The sentence of a read whose bytes find no room takes the room of the path's pure spelling
/// and not of the path as given. The path is `./` a thousand times over ahead of `f`, which names
/// the file in the working directory of the case's own process, and the limit refuses the room
/// for the file's bytes and a request of the given path's length, while it grants each request of
/// the sentence that names `f`. A spelling that asked for the given path's length would be
/// refused, and the read would be the marked fault with no sentence.
#[test]
fn the_sentence_of_a_read_takes_the_room_of_its_pure_spelling_and_not_of_the_path_given() {
    const SENTENCE: usize = 512;
    if !apart(
        "the_sentence_of_a_read_takes_the_room_of_its_pure_spelling_and_not_of_the_path_given",
    ) {
        return;
    }
    let given = PathBuf::from(format!("{}f", "./".repeat(1000)));
    fs::write(&given, vec![b' '; 8 * SENTENCE]).expect("the file is written");
    let what = file();
    let own = |opened: &File, most: u64, block: usize| read_at_most(opened, most, block);
    let steps = steps(&own, &close);
    let opened = File::open(&given).expect("the file opens");
    let refusal = limited(SENTENCE, || {
        read_open_with(opened, &given, Form::Path, &what, None, &steps)
    })
    .expect_err("the bytes find no room");
    assert_eq!(
        (refusal.kind(), refusal.found_no_room(), refusal.to_string()),
        (
            Kind::Fault,
            true,
            "file PosixPath('f') cannot be read: the bytes do not fit in memory".to_owned()
        )
    );
}

/// The sentence of a read whose bytes find no room spells the path as the form holds it, also
/// where the pure form is written with a fallible reservation: a `.` component stays in the text
/// form and is dropped from the pure one. The path is `./f` in the working directory of the
/// case's own process, so each sentence is worked by hand. The limit refuses the room for the
/// file's bytes and grants each request of the sentence, and the fault answers for the refused
/// reservation.
#[test]
fn the_sentence_of_a_read_that_finds_no_room_spells_the_path_in_its_form() {
    if !apart("the_sentence_of_a_read_that_finds_no_room_spells_the_path_in_its_form") {
        return;
    }
    let given = Path::new("./f");
    crate::hit_gate::test_support::file(given, &vec![b' '; 2 * WORDS]);
    let what = file();
    let own = |opened: &File, most: u64, block: usize| read_at_most(opened, most, block);
    let steps = steps(&own, &close);
    for (form, spelled) in [(Form::Text, "'./f'"), (Form::Path, "PosixPath('f')")] {
        let opened = File::open(given).expect("the file opens");
        let refusal = limited(WORDS, || {
            read_open_with(opened, given, form, &what, None, &steps)
        })
        .expect_err("the bytes find no room");
        assert_eq!(
            (refusal.kind(), refusal.found_no_room(), refusal.to_string()),
            (
                Kind::Fault,
                true,
                format!("file {spelled} cannot be read: the bytes do not fit in memory")
            )
        );
    }
}

/// A limit that refuses the room for a file of twice as many bytes and grants each request of a
/// sentence that names the file.
const WORDS: usize = 1 << 14;

/// The pure form that a sentence spells with a fallible reservation is the one `spelled` gives,
/// byte for byte: empty and `.` components dropped, `..` kept, exactly two leading slashes kept,
/// `.` for a relative path that leaves no component, and a name that is no UTF-8 as it stands.
/// The text form is the path's own bytes. Each row holds a path with its pure form, worked by
/// hand. Two paths that differ in their bytes can compare equal as paths, as `//a` and `/a` do,
/// so the case compares bytes.
#[test]
fn the_fallible_spelling_of_a_path_is_its_spelling() {
    let rows: [(&[u8], &[u8]); 22] = [
        (b"", b"."),
        (b".", b"."),
        (b"./", b"."),
        (b"a", b"a"),
        (b"a/", b"a"),
        (b"./a", b"a"),
        (b"a/./b", b"a/b"),
        (b"a//b", b"a/b"),
        (b"a/../b", b"a/../b"),
        (b"../a", b"../a"),
        (b"/", b"/"),
        (b"/a", b"/a"),
        (b"/a/", b"/a"),
        (b"//", b"//"),
        (b"//a", b"//a"),
        (b"///", b"/"),
        (b"///a//b/./c/", b"/a/b/c"),
        (b"/./.", b"/"),
        (b"/..", b"/.."),
        (b"\xff", b"\xff"),
        (b"a/./\xff//b", b"a/\xff/b"),
        (b"//./\xc3/.", b"//\xc3"),
    ];
    for (given, pure) in rows {
        let shown = given.escape_ascii();
        let given = Path::new(OsStr::from_bytes(given));
        for (form, spelling) in [
            (Form::Text, given.as_os_str().as_bytes()),
            (Form::Path, pure),
        ] {
            let fallible = super::try_spelled(given, form).expect("the spelling finds room");
            assert_eq!(fallible.as_os_str().as_bytes(), spelling, "{shown}");
            let spelled = super::spelled(given, form);
            assert_eq!(spelled.as_os_str().as_bytes(), spelling, "{shown}");
        }
    }
}

/// A source of bytes that records each request's length. It refuses a length that is no multiple of
/// `multiple`, gives at most `per_read` bytes a request, fails with `fails` once `at` reaches its
/// position, would block once `at` reaches `blocks_after`, interrupts the request whose index is
/// `interrupts` once, and with `scribble` writes 0xAA over the whole buffer after its bytes. `zeroed`
/// records whether each buffer it was handed held only zero bytes.
struct Source {
    bytes: Vec<u8>,
    at: usize,
    multiple: usize,
    asked: Vec<usize>,
    blocks_after: Option<usize>,
    per_read: usize,
    fails: Option<(usize, i32)>,
    interrupts: Option<usize>,
    scribble: bool,
    zeroed: Vec<bool>,
}

impl Source {
    fn new(bytes: Vec<u8>, multiple: usize) -> Self {
        Self {
            bytes,
            at: 0,
            multiple,
            asked: Vec::new(),
            blocks_after: None,
            per_read: usize::MAX,
            fails: None,
            interrupts: None,
            scribble: false,
            zeroed: Vec::new(),
        }
    }
}

impl io::Read for &mut Source {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.asked.push(buffer.len());
        self.zeroed.push(buffer.iter().all(|&byte| byte == 0));
        if self.interrupts == Some(self.asked.len() - 1) {
            self.interrupts = None;
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        if self.blocks_after.is_some_and(|after| self.at >= after) {
            return Err(io::Error::from(io::ErrorKind::WouldBlock));
        }
        if let Some((at, code)) = self.fails
            && self.at >= at
        {
            return Err(io::Error::from_raw_os_error(code));
        }
        if !buffer.len().is_multiple_of(self.multiple) {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        let got = buffer
            .len()
            .min(self.per_read)
            .min(self.bytes.len() - self.at);
        buffer[..got].copy_from_slice(&self.bytes[self.at..self.at + got]);
        if self.scribble {
            buffer[got..].fill(0xAA);
        }
        self.at += got;
        Ok(got)
    }
}

/// Bytes that differ by position, so a byte copied to the wrong place shows.
fn counted_bytes(count: usize) -> Vec<u8> {
    (0..count)
        .map(|at| u8::try_from(at % 251).expect("a remainder of 251 fits a byte"))
        .collect()
}

/// A short read in the whole-block phase is followed by a request for the whole blocks still wanted,
/// into space the first request zeroed and a later one leaves as it stands; an interrupted request is
/// asked again at its length.
#[test]
fn short_and_interrupted_requests_take_every_byte_in_order() {
    let bytes = counted_bytes(20_000);
    let mut source = Source::new(bytes.clone(), 1);
    source.per_read = 3000;
    source.scribble = true;
    let data = read_at_most(&mut source, 10_000, 4096).expect("the read");
    assert_eq!(data, bytes[..10_000]);
    assert_eq!(source.asked, [8192, 4096, 4096, 1096]);
    assert_eq!(source.zeroed, [true, false, true, false]);
    let mut source = Source::new(bytes.clone(), 1);
    source.interrupts = Some(1);
    let data = read_at_most(&mut source, 10_000, 4096).expect("the read");
    assert_eq!(data, bytes[..10_000]);
    assert_eq!(source.asked, [8192, 4096, 4096]);
    let mut source = Source::new(bytes.clone(), 1);
    source.interrupts = Some(0);
    let data = read_at_most(&mut source, 10_000, 4096).expect("the read");
    assert_eq!(data, bytes[..10_000]);
    assert_eq!(source.asked, [8192, 8192, 4096]);
}

/// An error other than an interruption or a would-block stays an error after bytes, in the whole-block
/// phase and in the final block; a would-block after the same bytes returns them.
#[test]
fn an_error_after_bytes_stays_an_error() {
    let bytes = counted_bytes(20_000);
    for after in [3000, 9000] {
        let mut source = Source::new(bytes.clone(), 1);
        source.per_read = 3000;
        source.fails = Some((after, libc::EIO));
        let error = read_at_most(&mut source, 10_000, 4096).expect_err("the read fails");
        assert_eq!(error.raw_os_error(), Some(libc::EIO), "{after}");
        let mut source = Source::new(bytes.clone(), 1);
        source.per_read = 3000;
        source.blocks_after = Some(after);
        assert_eq!(
            read_at_most(&mut source, 10_000, 4096).expect("the read"),
            bytes[..after],
            "{after}"
        );
    }
}

/// A source that gives every byte asked in whole blocks gets no further request and no final buffer:
/// the read returns its bytes though the final buffer's reservation fails. In the control arm one byte
/// more is wanted, a remainder, and the same failing reservation fails the read.
#[test]
fn a_read_that_fills_in_whole_blocks_asks_no_more() {
    let bytes = counted_bytes(9000);
    let no_tail = |length: usize| -> io::Result<Vec<u8>> {
        Err(io::Error::other(format!("a buffer of {length} bytes")))
    };
    let mut source = Source::new(bytes.clone(), 1);
    assert_eq!(
        read_in_blocks(&mut source, 8192, 4096, &no_tail).expect("the read"),
        bytes[..8192]
    );
    assert_eq!(source.asked, [8192]);
    let mut source = Source::new(bytes.clone(), 1);
    let error = read_in_blocks(&mut source, 8193, 4096, &no_tail).expect_err("a remainder");
    assert_eq!(error.to_string(), "a buffer of 4096 bytes");
    assert_eq!(source.asked, [8192]);
    let mut source = Source::new(bytes.clone(), 1);
    assert_eq!(
        read_at_most(&mut source, 8193, 4096).expect("the read"),
        bytes[..8193]
    );
    assert_eq!(source.asked, [8192, 4096]);
}

/// A source that ends inside the whole-block requests gives the bytes it held: the request after its
/// last byte returns none, and the read asks for no final block.
#[test]
fn a_source_that_ends_among_the_whole_blocks_gives_its_bytes() {
    let bytes = counted_bytes(3000);
    let mut source = Source::new(bytes.clone(), 1);
    assert_eq!(
        read_at_most(&mut source, 10_000, 4096).expect("the read"),
        bytes
    );
    assert_eq!(source.asked, [8192, 4096]);
}

/// The block is the reported block size, or 8192 bytes where the file reports at most 1, a negative
/// size in its 64-bit extension included, and a block above 8 MiB is accepted and read as 8 MiB. A reported size of 2³¹, or of 2³² − 1, is an error that
/// names it, and 2³² is accepted again. Every request is at most 8 MiB: the whole blocks still wanted,
/// up to the largest multiple of the block within 8 MiB, then the final buffer of one block. The last two
/// rows answer each request with at most 5,000,000 bytes and with at most 5 MiB, so a request of 8 MiB is
/// answered short. In the last row, the final request of 3 MiB fills the rest of the 8 MiB buffer after
/// an answer of 5 MiB.
#[test]
fn the_block_follows_the_reported_size_within_its_bounds() {
    const MOST: usize = 8 << 20;
    for (reported, block) in [
        (0, 8192),
        (1, 8192),
        (0xffff_ffff_8000_0000, 8192),
        (u64::MAX, 8192),
        (2, 2),
        (1024, 1024),
        (4096, 4096),
        (16 << 20, 16 << 20),
        ((1 << 31) - 1, (1 << 31) - 1),
        (1 << 32, 1 << 32),
    ] {
        assert_eq!(super::block_of(reported).ok(), Some(block), "{reported}");
    }
    for reported in [1_u64 << 31, (1 << 32) - 1] {
        let error = super::block_of(reported).expect_err("a refused block size");
        assert_eq!(
            error.to_string(),
            format!("a block size of {reported} bytes is no length of a buffer")
        );
    }
    let bytes = counted_bytes(20 << 20);
    let above = super::block_of(16 << 20).expect("an accepted block");
    const WHOLE: usize = usize::MAX;
    #[rustfmt::skip]
    let rows: [(usize, usize, usize, usize, &[usize]); 7] = [
        (10, 11, above, WHOLE, &[MOST, MOST - 10]),
        (20 << 20, (16 << 20) + 1, above, WHOLE, &[MOST, MOST, MOST]),
        (20 << 20, (16 << 20) + 4097, 4096, WHOLE, &[MOST, MOST, 4096, 4096]),
        (20 << 20, (8 << 20) + 1, 4096, WHOLE, &[MOST, 4096]),
        (20 << 20, (9 << 20) + 1, 3000, WHOLE, &[MOST - MOST % 3000, 1_047_000, 3000]),
        (20 << 20, (16 << 20) + 1, 4096, 5_000_000, &[MOST, MOST, 6_774_784, 1_773_568, 4096]),
        (20 << 20, (16 << 20) + 1, above, 5 << 20, &[MOST, MOST, MOST, 3 << 20]),
    ];
    for (held, most, block, per_read, asked) in rows {
        let mut source = Source::new(bytes[..held].to_vec(), 1);
        source.per_read = per_read;
        let data = read_at_most(&mut source, most as u64, block).expect("the read");
        assert_eq!(data, bytes[..held.min(most)], "{most} at {block}");
        assert_eq!(source.asked, asked, "{most} at {block}");
        assert!(source.asked.iter().all(|&length| length <= MOST));
    }
}

/// The control and the second rejection both pass `most = 11` to `read_at_most`, so the two differ
/// only in block size: the control passes 2 and the second rejection passes 0.
#[test]
fn a_block_of_zero_is_an_error_before_any_request() {
    let bytes = counted_bytes(10);
    for most in [0, 11] {
        let mut source = Source::new(bytes.clone(), 1);
        let error = read_at_most(&mut source, most, 0).expect_err("a block of 0");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{most}");
        assert_eq!(
            error.to_string(),
            "a block size of 0 bytes is no length of a buffer",
            "{most}"
        );
        assert_eq!(source.asked, Vec::<usize>::new(), "{most}");
    }
    let mut source = Source::new(bytes.clone(), 1);
    assert_eq!(read_at_most(&mut source, 11, 2).expect("the read"), bytes);
    assert_eq!(source.asked, [10, 2]);
}

/// `/proc/self/pagemap` reports a size of zero but requires read counts divisible by 8. A block-sized
/// request lets `read_at_most` probe for one byte.
#[test]
fn a_file_of_size_zero_is_asked_for_one_block() {
    let mut source = Source::new(vec![7; 4096], 8);
    assert_eq!(read_at_most(&mut source, 1, 1024).expect("the read"), [7]);
    assert_eq!(source.asked, [1024]);
    if fs::metadata("/proc/self/pagemap")
        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    {
        return;
    }
    for (form, shown) in [
        (Form::Text, "'/proc/self/pagemap'"),
        (Form::Path, "PosixPath('/proc/self/pagemap')"),
    ] {
        assert_eq!(
            refused(read_file(
                Path::new("/proc/self/pagemap"),
                form,
                &file(),
                None
            )),
            format!("file {shown} grew while it was read")
        );
    }
}

/// After a short read, `read_at_most` requests the unused portion of the block to check for the end.
#[test]
fn the_read_asks_for_whole_blocks_then_fills_one_block() {
    let mut source = Source::new(vec![1; 9_999], 1);
    let data = read_at_most(&mut source, 10_000, 4096).expect("the read");
    assert_eq!(data.len(), 9_999);
    assert_eq!(source.asked, [8192, 4096, 2289]);
    let mut source = Source::new(vec![1; 100], 1);
    let data = read_at_most(&mut source, 65, 4096).expect("the read");
    assert_eq!(data, [1; 65]);
    assert_eq!(source.asked, [4096]);
}

/// `read_at_most` treats `WouldBlock` as partial success after the first byte, including within the
/// final block, and as an error before it.
#[test]
fn a_read_that_would_block_after_bytes_returns_them() {
    for most in [10_000, 100] {
        let mut source = Source::new(vec![3; 20_000], 1);
        source.blocks_after = Some(0);
        let error = read_at_most(&mut source, most, 4096).expect_err("nothing was read");
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    }
    let mut source = Source::new(vec![3; 20_000], 1);
    source.blocks_after = Some(8192);
    assert_eq!(
        read_at_most(&mut source, 10_000, 4096).expect("the read"),
        vec![3; 8192]
    );
    let mut source = Source::new(vec![3; 5], 1);
    source.blocks_after = Some(5);
    assert_eq!(
        read_at_most(&mut source, 100, 4096).expect("the read"),
        [3; 5]
    );
}

#[test]
fn the_files_own_read_finds_growth_and_a_shorter_file() {
    let (scratch, path) = sixty_four();
    let grow = |opened: &File, most: u64, block: usize| {
        fs::OpenOptions::new()
            .append(true)
            .open(scratch.0.join("f"))
            .and_then(|mut more| io::Write::write_all(&mut more, b"yz"))?;
        let data = read_at_most(opened, most, block)?;
        let mut kept = vec![b'x'; 64];
        kept.push(b'y');
        assert_eq!(data, kept, "the read keeps one byte past the size");
        Ok(data)
    };
    let opened = File::open(&path).expect("the file opens");
    assert_eq!(
        refused(read_open_with(
            opened,
            &path,
            Form::Text,
            &file(),
            None,
            &steps(&grow, &close)
        )),
        format!("file '{}/f' grew while it was read", scratch.0.display())
    );
    fs::write(&path, [b'x'; 64]).expect("the file is written again");
    let cut = |opened: &File, most: u64, block: usize| {
        opened.set_len(63)?;
        read_at_most(opened, most, block)
    };
    let opened = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .expect("the file opens");
    assert_eq!(
        read_open_with(
            opened,
            &path,
            Form::Text,
            &file(),
            None,
            &steps(&cut, &close)
        ),
        Ok(vec![b'x'; 63])
    );
}

#[test]
fn a_failed_status_is_a_fault_and_reads_no_byte() {
    let (scratch, path) = sixty_four();
    let reads = Cell::new(0);
    let closes = Cell::new(0);
    let status = |_: &File| Err(io::Error::from_raw_os_error(libc::EIO));
    let read = |opened: &File, most: u64, block: usize| {
        reads.set(reads.get() + 1);
        read_at_most(opened, most, block)
    };
    let counted = |opened: File| {
        closes.set(closes.get() + 1);
        close(opened)
    };
    let failing = |opened: File| {
        counted(opened)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let top = scratch.0.display();
    for (closer, expected) in [
        (
            &counted as &dyn Fn(File) -> io::Result<()>,
            format!("file '{top}/f' has no status to read: Input/output error"),
        ),
        (
            &failing,
            format!("file '{top}/f' cannot be closed: Input/output error"),
        ),
    ] {
        let steps = Steps {
            status: &status,
            read: &read,
            close: closer,
        };
        let opened = File::open(&path).expect("the file opens");
        let before = closes.get();
        let refusal = read_open_with(opened, &path, Form::Text, &file(), None, &steps)
            .expect_err("the status fails");
        assert_eq!(refusal.kind(), Kind::Fault);
        assert_eq!(refusal.to_string(), expected);
        assert_eq!(closes.get(), before + 1, "{expected}");
    }
    assert_eq!(reads.get(), 0);
}

/// A status that reports a block size of 2³¹ or of 2³² − 1 gives a fault that names the file and the
/// size. With either block size, a nonregular status of 65 bytes yields the kind's refusal at a limit
/// of 64, and a regular one of 65 bytes yields the limit's.
/// Each of the six arms closes the file once without calling `read`. The control keeps
/// the third row's `regular` and `size` values and changes `block` to 4,096, and `read_open_with` calls
/// `read` once with `block` equal to 4,096.
#[test]
fn a_refused_block_size_is_a_fault_behind_the_kind_and_the_limit() {
    let (scratch, path) = sixty_four();
    let top = scratch.0.display();
    let blocks = RefCell::new(Vec::new());
    let closes = Cell::new(0);
    let read = |opened: &File, most: u64, block: usize| {
        blocks.borrow_mut().push(block);
        read_at_most(opened, most, block)
    };
    let counted = |opened: File| {
        closes.set(closes.get() + 1);
        close(opened)
    };
    let found = |status: Status| {
        let steps = Steps {
            status: &|_| Ok(status),
            read: &read,
            close: &counted,
        };
        let opened = File::open(&path).expect("the file opens");
        let before = closes.get();
        let outcome = read_open_with(opened, &path, Form::Text, &file(), Some(64), &steps);
        assert_eq!(closes.get(), before + 1, "{status:?}");
        outcome.map_err(|refusal| (refusal.kind(), refusal.to_string()))
    };
    for block in [1_u64 << 31, (1 << 32) - 1] {
        #[rustfmt::skip]
        let rows = [
            (Status { regular: false, size: 65, block }, Kind::Refused, format!("file '{top}/f' is not a regular file")),
            (Status { regular: true, size: 65, block }, Kind::Refused, format!("file '{top}/f' exceeds 64 bytes")),
            (Status { regular: true, size: 64, block }, Kind::Fault,
                format!("file '{top}/f' cannot be read: a block size of {block} bytes is no length of a buffer")),
        ];
        for (status, kind, sentence) in rows {
            assert_eq!(found(status), Err((kind, sentence)), "{status:?}");
        }
    }
    assert_eq!(*blocks.borrow(), Vec::<usize>::new());
    let accepted = Status {
        regular: true,
        size: 64,
        block: 4096,
    };
    assert_eq!(found(accepted), Ok(vec![b'x'; 64]));
    assert_eq!(*blocks.borrow(), [4096]);
}

/// The two sign-extended negative values map to an 8,192-byte read block: `i32::MIN` extended to 64 bits
/// and `u64::MAX`. A reported size of 4,096 passes through unchanged.
/// For both paths in the final loop, `status_of` supplies the descriptor status: where `block_of`
/// accepts the block size the opened descriptor reports, `read` gets that block, and where `block_of`
/// refuses it, the read is a fault and `read` gets no call.
#[test]
fn the_read_step_gets_the_block_of_the_reported_block_size() {
    let scratch = Scratch::new("hit-gate-read");
    let path = scratch.0.join("f");
    fs::write(&path, [b'x'; 64]).expect("the file is written");
    let blocks = RefCell::new(Vec::new());
    let read = |opened: &File, most: u64, block: usize| {
        blocks.borrow_mut().push(block);
        read_at_most(opened, most, block)
    };
    for (reported, block) in [
        (0xffff_ffff_8000_0000, 8192),
        (u64::MAX, 8192),
        (4096, 4096),
    ] {
        let status = Status {
            regular: true,
            size: 64,
            block: reported,
        };
        let steps = Steps {
            status: &|_| Ok(status),
            read: &read,
            close: &close,
        };
        let opened = File::open(&path).expect("the file opens");
        assert_eq!(
            read_open_with(opened, &path, Form::Text, &file(), None, &steps),
            Ok(vec![b'x'; 64]),
            "{reported}"
        );
        assert_eq!(blocks.take(), [block], "{reported}");
    }
    for real in [path.as_path(), Path::new("/proc/self/status")] {
        let opened = File::open(real).expect("the file opens");
        let reported = opened.metadata().expect("the file has a status").blksize();
        let outcome = read_open_with(
            opened,
            real,
            Form::Text,
            &file(),
            None,
            &steps(&read, &close),
        );
        match block_of(reported) {
            Ok(block) => {
                assert_eq!(blocks.take(), [block], "{}: {reported}", real.display());
                if real == path {
                    assert_eq!(outcome, Ok(vec![b'x'; 64]));
                }
            }
            Err(error) => {
                let refusal = outcome.expect_err("a refused block size is a fault");
                assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
                let sentence = refusal.to_string();
                assert!(
                    sentence.ends_with(&format!(" cannot be read: {error}")),
                    "{sentence}"
                );
                assert_eq!(blocks.take(), Vec::<usize>::new(), "{sentence}");
            }
        }
    }
}

#[test]
fn a_read_takes_the_opened_file_and_not_its_path() {
    let (scratch, path) = sixty_four();
    let opened = File::open(&path).expect("the file opens");
    fs::rename(&path, scratch.0.join("g")).expect("the file is renamed");
    fs::write(&path, [b'z'; 65]).expect("another file stands at the path");
    assert_eq!(
        read_open(opened, &path, Form::Text, &file(), Some(64)),
        Ok(vec![b'x'; 64])
    );
}

/// The sentence holds U+0378, a code point Unicode 13.0 leaves unassigned, as itself. Python 3.9.25
/// writes it as the six ASCII characters `\u0378`: `file '{top}/x\u0378' is unreadable: ...`, and
/// `file PosixPath('{top}/x\u0378') is unreadable: ...` for a path object.
#[test]
fn an_unassigned_code_point_stands_in_the_sentence_as_itself() {
    let scratch = plain_scratch("hit-gate-read");
    let path = scratch.0.join("x\u{378}");
    let top = scratch.0.display();
    for (form, shown) in [
        (Form::Text, format!("'{top}/x\u{378}'")),
        (Form::Path, format!("PosixPath('{top}/x\u{378}')")),
    ] {
        assert_eq!(
            refused(read_file(&path, form, &file(), None)),
            format!("file {shown} is unreadable: No such file or directory")
        );
    }
}

/// A string whose surrogates U+DCC3 U+DCA9 spell the UTF-8 bytes of U+00E9 opens those bytes, and the
/// sentence names the file by the text the bytes decode to, `é`. Python 3.9.25 writes the string as
/// given: `file '{top}/x\udcc3\udca9' is unreadable: ...`, and the same inside `PosixPath(...)`.
#[test]
fn a_surrogate_spelling_of_utf8_is_named_by_its_decoded_text() {
    let scratch = plain_scratch("hit-gate-read");
    let mut name = Text::from(scratch.0.to_str().expect("the scratch path is text"));
    name.push_str("/x");
    name.push_code_point(0xdcc3).expect("a code point");
    name.push_code_point(0xdca9).expect("a code point");
    let path = PathBuf::from(name.to_os().expect("the surrogates escape bytes"));
    assert_eq!(path, scratch.0.join("x\u{e9}"));
    let top = scratch.0.display();
    for (form, shown) in [
        (Form::Text, format!("'{top}/x\u{e9}'")),
        (Form::Path, format!("PosixPath('{top}/x\u{e9}')")),
    ] {
        assert_eq!(
            read_file(&path, form, &file(), None),
            Err(Refusal::refused(Text::from(format!(
                "file {shown} is unreadable: No such file or directory"
            ))))
        );
    }
}

#[test]
fn a_watch_records_the_blob_id_of_each_read_that_returns_bytes_from_below_its_directory() {
    const HELLO: &str = "ce013625030ba8dba906f756967f9e9ca394464a";
    let scratch = Scratch::new("hit-gate-watch");
    let home = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let (top, beside) = (home.join("top"), home.join("beside"));
    for directory in [&top.join("below"), &beside] {
        fs::create_dir_all(directory).expect("the directory is made");
    }
    let inside = top.join("below/a");
    for path in [&inside, &beside.join("a")] {
        fs::write(path, b"hello\n").expect("the file is written");
    }
    let read = |path: &Path, form| read_file(path, form, &file(), None);
    assert_eq!(read(&inside, Form::Path), Ok(b"hello\n".to_vec()));
    let watch = Watch::over(&top);
    assert_eq!(watch.seen(), []);
    assert!(read(&inside, Form::Path).is_ok());
    assert!(read(&beside.join("a"), Form::Path).is_ok());
    assert!(read(&top.join("absent"), Form::Path).is_err());
    let once = [(PathBuf::from("below/a"), Some(HELLO.to_owned()))];
    assert_eq!(watch.seen(), once);
    fs::write(&inside, b"other\n").expect("the file is written again");
    assert_eq!(watch.seen(), once);
    assert!(read(&top.join("below/./a"), Form::Text).is_ok());
    assert!(std::thread::scope(|scope| scope.spawn(|| read(&inside, Form::Path)).join()).is_ok());
    assert!(crate::selector::read(&inside).is_ok());
    let seen = watch.seen();
    assert_eq!(seen.len(), 4);
    assert!(seen.iter().all(|(path, _)| path == Path::new("below/a")));
    assert!(
        seen[1..]
            .iter()
            .all(|(_, blob)| blob.as_deref() != Some(HELLO))
    );
    assert_eq!(seen[1].1, seen[3].1);
    drop(watch);
    assert_eq!(Watch::over(&top).seen(), []);
}

#[test]
fn each_watch_over_one_directory_keeps_its_own_record_until_its_own_drop() {
    const HELLO: &str = "ce013625030ba8dba906f756967f9e9ca394464a";
    let scratch = Scratch::new("hit-gate-watches");
    let home = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let path = home.join("a");
    fs::write(&path, b"hello\n").expect("the file is written");
    let read = || read_file(&path, Form::Path, &file(), None);
    let once = [(PathBuf::from("a"), Some(HELLO.to_owned()))];
    let first = Watch::over(&home);
    assert!(read().is_ok());
    let second = Watch::over(&home);
    assert_eq!((first.seen(), second.seen()), (once.to_vec(), Vec::new()));
    assert!(read().is_ok());
    assert_eq!(second.seen(), once);
    drop(second);
    assert_eq!(first.seen(), [once.clone(), once.clone()].concat());
    assert!(read().is_ok());
    assert_eq!(first.seen().len(), 3);
}

/// A link inside the watched directory and a link that is the last name hold the two rules of a
/// place apart: the directory stands under its resolved name, whether or not the spelled path is
/// below the watched directory, and the last name stands as spelled, whether or not the directory
/// was resolved.
#[test]
fn a_watch_records_a_read_under_its_directory_s_resolved_name_and_its_last_name_as_spelled() {
    const HELLO: &str = "ce013625030ba8dba906f756967f9e9ca394464a";
    let scratch = Scratch::new("hit-gate-watch-names");
    let home = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let (top, beside) = (home.join("top"), home.join("beside"));
    for directory in [&top.join("below"), &beside] {
        fs::create_dir_all(directory).expect("the directory is made");
    }
    for path in [&top.join("below/a"), &beside.join("a")] {
        fs::write(path, b"hello\n").expect("the file is written");
    }
    symlink(&top, home.join("link")).expect("the link to the top is made");
    let watch = Watch::over(&top);
    let read = |path: PathBuf| read_file(&path, Form::Text, &file(), None);
    assert!(read(home.join("link/below/a")).is_ok());
    assert!(read(top.join("below/../below/a")).is_ok());
    assert!(read(beside.join("../top/below/a")).is_ok());
    assert!(crate::selector::read(&home.join("link/below/a")).is_ok());
    assert!(read(top.join("../beside/a")).is_ok());
    assert!(read(home.join("link/../beside/a")).is_ok());
    let named = (PathBuf::from("below/a"), Some(HELLO.to_owned()));
    assert_eq!(watch.seen(), vec![named.clone(); 4]);
    symlink("below", top.join("inner")).expect("the link to the directory is made");
    assert!(read(top.join("inner/a")).is_ok());
    assert_eq!(watch.seen()[4..], [named]);
    symlink("a", top.join("below/linked")).expect("the link to the file is made");
    assert!(read(home.join("link/below/linked")).is_ok());
    assert!(read(top.join("inner/linked")).is_ok());
    assert!(read(top.join("below/linked")).is_ok());
    let linked = (PathBuf::from("below/linked"), Some(HELLO.to_owned()));
    assert_eq!(watch.seen()[5..], vec![linked; 3]);
}

/// The first read's close removes the alias its path goes through, as a writer beside the reader
/// can: a place taken behind the close does not resolve, and the read leaves no record. The second
/// read's path goes through the alias that is gone, so its directory does not resolve by its name,
/// and the open file's own name gives the record.
#[test]
fn a_read_s_place_is_taken_ahead_of_its_close_and_from_the_open_file_where_its_name_does_not_resolve()
 {
    const HELLO: &str = "ce013625030ba8dba906f756967f9e9ca394464a";
    let scratch = Scratch::new("hit-gate-watch-place");
    let home = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let top = home.join("top");
    fs::create_dir_all(top.join("below")).expect("the directory is made");
    fs::write(top.join("below/a"), b"hello\n").expect("the file is written");
    symlink(&top, home.join("link")).expect("the link to the top is made");
    let through = home.join("link/below/a");
    let watch = Watch::over(&top);
    let read = |file: &File, most, block| read_at_most(file, most, block);
    let unlinking = |opened: File| close(opened).and_then(|()| fs::remove_file(home.join("link")));
    let opened = File::open(&through).expect("the file opens through the alias");
    assert_eq!(
        read_open_with(
            opened,
            &through,
            Form::Text,
            &file(),
            None,
            &steps(&read, &unlinking)
        ),
        Ok(b"hello\n".to_vec())
    );
    let named = (PathBuf::from("below/a"), Some(HELLO.to_owned()));
    assert_eq!(watch.seen(), std::slice::from_ref(&named));
    let opened = File::open(top.join("below/a")).expect("the file opens");
    assert_eq!(
        read_open_with(
            opened,
            &through,
            Form::Text,
            &file(),
            None,
            &steps(&read, &close)
        ),
        Ok(b"hello\n".to_vec())
    );
    assert_eq!(watch.seen(), vec![named; 2]);
}
