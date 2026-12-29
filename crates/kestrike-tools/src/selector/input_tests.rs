//! These tests check `read` against the rows `read` of `listing_recorded.json`, whose first member names
//! the commit, the interpreter, the machine, the recorder's command with its program, and each file the
//! recorder loaded with its blob. A row names its input's path and the entries a case makes in a scratch
//! directory before it reads that path, an optional bound that stands for `READ_BYTES`, and the script's
//! result: a text, a refusal's code and reason, whose path the case replaces by the path it reads, or the
//! class and message of a raised exception. A row that holds `fails` was made with a file whose read, close
//! or both fail, and its case uses `read_through` to make the recorded steps fail. The `stated` member
//! names the difference between the result of `read` and the script's.

use std::cell::Cell;
use std::ffi::CString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, symlink};
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use super::{
    DEFAULT_BLOCK, READ_BYTES, Status, anchored, block_of, bytes_of, in_blocks, read, read_bytes,
    read_plain_walked, read_stream, read_through, read_walked, read_within, status_of, walked_with,
    without_ansi, zeroed,
};
use crate::classes::compiled;
use crate::fixtures::close;
use crate::heap;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::selector::Error;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("listing_recorded.json"))
        .expect("the recorded document is JSON")
});

/// `RULES` names, for each rule of `read`, the rows that hold it; each row stands under one rule.
const RULES: [(&str, &[&str]); 8] = [
    (
        "line ends",
        &[
            "both line ends",
            "a return and an ANSI sequence",
            "a byte-order mark",
            "characters past ASCII",
            "an empty file",
        ],
    ),
    (
        "kinds",
        &[
            "a link at the last component",
            "a fifo",
            "a directory",
            "a link in the directories of the path",
            "a link to a directory at the last component",
            "a dangling link",
            "a character device",
        ],
    ),
    (
        "bound",
        &[
            "over the bound",
            "a file at the bound",
            "a file one past the bound",
            "an empty file under a bound of 0",
        ],
    ),
    (
        "utf-8",
        &[
            "bytes that are no utf-8",
            "a cut multibyte sequence",
            "an encoded surrogate",
        ],
    ),
    (
        "ansi",
        &[
            "a colored listing",
            "a colored ignored listing",
            "a colored run",
            "a removal that joins an ANSI sequence",
            "each ANSI form",
        ],
    ),
    ("growth", &["a file that grows while it is read"]),
    (
        "close",
        &[
            "a failed read",
            "a failed close",
            "a failed read and a failed close",
            "a failed close behind a refusal",
            "a failed close of bytes that are no utf-8",
        ],
    ),
    (
        "open",
        &[
            "an absent path",
            "a component that is no directory",
            "a path with a NUL byte",
        ],
    ),
];

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    member(value, key).unwrap_or_else(|| panic!("{key} in {value:?}"))
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object.get(key)
}

fn str_of(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("a text, not {value:?}");
    };
    text.to_str().expect("a text of scalar values")
}

fn number(value: &Value) -> i32 {
    let Value::Integer(integer) = value else {
        panic!("an integer, not {value:?}");
    };
    integer.to_string().parse().expect("a small integer")
}

fn rows() -> &'static [Value] {
    let Value::Array(rows) = at(&RECORDED, "read") else {
        panic!("the recorded document holds the rows read");
    };
    rows
}

fn row(name: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| str_of(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the recorded document holds the row {name}"))
}

fn rule(name: &str) -> &'static [&'static str] {
    RULES
        .iter()
        .find(|(rule, _)| *rule == name)
        .map(|(_, rows)| *rows)
        .unwrap_or_else(|| panic!("the rule {name}"))
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal digits"))
        .collect()
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path with no NUL byte");
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `mkfifo` only reads it.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(
        made,
        0,
        "{}: {}",
        path.display(),
        io::Error::last_os_error()
    );
}

/// `made` makes the row's entries under `scratch` and returns the path the row reads: an absolute path as
/// the row spells it, and a relative one under `scratch`.
fn made(row: &Value, scratch: &Scratch) -> PathBuf {
    let Value::Array(entries) = at(row, "entries") else {
        panic!("the entries of {row:?}");
    };
    for entry in entries {
        let path = scratch.0.join(str_of(at(entry, "name")));
        match str_of(at(entry, "kind")) {
            "regular" => OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .and_then(|mut file| file.write_all(&bytes(str_of(at(entry, "hex")))))
                .expect("the file is made"),
            "directory" => DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .expect("the directory is made"),
            "link" => symlink(str_of(at(entry, "to")), &path).expect("the link is made"),
            "fifo" => fifo(&path),
            kind => panic!("an entry of the kind {kind}"),
        }
    }
    scratch.0.join(str_of(at(row, "path")))
}

fn written(result: &Result<Text, Error>) -> Value {
    let mut out = Object::new();
    match result {
        Ok(text) => out.insert("text", Value::String(text.clone())),
        Err(Error::Refused(refusal)) => {
            let mut refused = Object::new();
            let code =
                u64::try_from(refusal.code()).expect("a refusal's code is no negative number");
            refused.insert("code", Value::Integer(Integer::from(code)));
            refused.insert("reason", Value::String(refusal.reason().clone()));
            out.insert("refused", Value::Object(refused));
        }
        Err(Error::Fault(sentence)) => out.insert("fault", Value::String(sentence.clone())),
    }
    Value::Object(out)
}

/// The recorder read each relative path from inside its scratch directory, so a reason names the path as
/// the row spells it.
fn script_words(row: &Value) -> &str {
    let refused = at(at(row, "script"), "refused");
    assert_eq!(number(at(refused, "code")), 2, "{row:?}");
    let reason = str_of(at(refused, "reason"));
    let start = format!("unreadable input {}: ", str_of(at(row, "path")));
    reason
        .strip_prefix(&start)
        .unwrap_or_else(|| panic!("{reason:?} starts with {start:?}"))
}

fn refusal_at(path: &Path, words: &str) -> Value {
    let mut reason = Text::from("unreadable input ");
    reason.push_text(&Text::from_os(path.as_os_str()));
    reason.push_str(": ");
    reason.push_str(words);
    let mut refused = Object::new();
    refused.insert("code", Value::Integer(Integer::from(2u64)));
    refused.insert("reason", Value::String(reason));
    let mut out = Object::new();
    out.insert("refused", Value::Object(refused));
    Value::Object(out)
}

fn expected(row: &Value, path: &Path) -> Value {
    let script = at(row, "script");
    match member(script, "refused") {
        Some(refused) => {
            assert_eq!(number(at(refused, "code")), 2);
            refusal_at(path, script_words(row))
        }
        None => script.clone(),
    }
}

/// The recorder ran on Linux, so the error numbers of the rows are Linux's; `native` maps each of them to
/// the host's number.
fn native(linux: i32) -> i32 {
    match linux {
        2 => libc::ENOENT,
        5 => libc::EIO,
        9 => libc::EBADF,
        20 => libc::ENOTDIR,
        21 => libc::EISDIR,
        40 => libc::ELOOP,
        other => panic!("no row names the Linux error {other}"),
    }
}

/// `errno` panics unless `words` start with `[Errno N]`, the form of Python's `OSError`.
fn errno(words: &str) -> i32 {
    let code = words
        .strip_prefix("[Errno ")
        .and_then(|rest| rest.split_once(']'))
        .unwrap_or_else(|| panic!("an operating-system error in {words:?}"))
        .0;
    native(code.parse().expect("a code of digits"))
}

fn result_of(row: &Value, path: &Path) -> Result<Text, Error> {
    match member(row, "bound") {
        Some(bound) => read_within(path, u64::try_from(number(bound)).expect("a bound")),
        None => read(path),
    }
}

fn os_words(code: i32) -> String {
    io::Error::from_raw_os_error(code).to_string()
}

/// `holds_stated` expects the library's words in each place where the script's refusal holds the
/// interpreter's: an operating-system error's text for an error the script writes as `[Errno N]`, the
/// decoder's error for bytes that are no UTF-8, and `not a regular file` for a directory. For a path with a
/// NUL byte, where the script raises `ValueError` past `read`, it expects the standard library's error.
fn holds_stated(row: &Value, path: &Path, found: &Result<Text, Error>) {
    if let Some(raised) = member(at(row, "script"), "raised") {
        assert_eq!(str_of(raised), "ValueError");
        assert_eq!(
            str_of(at(at(row, "script"), "message")),
            "embedded null byte"
        );
        let words = "file name contained an unexpected NUL byte";
        assert_eq!(written(found), refusal_at(path, words));
        return;
    }
    let script = script_words(row);
    let stated = str_of(at(row, "stated"));
    let words = if stated.contains("operating-system") {
        os_words(errno(script))
    } else if stated.contains("UTF-8") {
        assert!(script.starts_with("'utf-8' codec can't decode"), "{script}");
        let Value::Array(entries) = at(row, "entries") else {
            panic!("the entries of {row:?}");
        };
        let held = bytes(str_of(at(&entries[0], "hex")));
        String::from_utf8(held)
            .expect_err("bytes that are no UTF-8")
            .utf8_error()
            .to_string()
    } else {
        assert_eq!(errno(script), libc::EISDIR, "{script}");
        "not a regular file".to_owned()
    };
    assert_eq!(written(found), refusal_at(path, &words), "{stated}");
}

fn step_error(fails: &Value, step: &str) -> Option<i32> {
    match at(fails, step) {
        Value::Null => None,
        code => Some(native(number(code))),
    }
}

fn holds_closed(row: &Value, path: &Path) {
    let fails = at(row, "fails");
    let (read_error, close_error) = (step_error(fails, "read"), step_error(fails, "close"));
    let bound = member(row, "bound").map_or(READ_BYTES, |bound| {
        u64::try_from(number(bound)).expect("a bound")
    });
    let found = read_through(
        path,
        bound,
        true,
        |mut file, buffer| match read_error {
            Some(code) => Err(io::Error::from_raw_os_error(code)),
            None => file.read(buffer),
        },
        |file| {
            close(file)?;
            close_error.map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(code)))
        },
    );
    let reported = errno(script_words(row));
    assert_eq!(Some(reported), close_error.or(read_error), "{row:?}");
    assert_eq!(written(&found), refusal_at(path, &os_words(reported)));
}

/// `DEADLINE` bounds the wait for a row's read; the opens of a FIFO's two ends that follow a missed
/// deadline can extend the case beyond it.
const DEADLINE: Duration = Duration::from_secs(10);

/// `deadline_read` runs `read_row` on a thread of its own and fails the case where no result arrives within
/// `DEADLINE`. Where the channel disconnects first, `deadline_read` resumes the reading thread's panic, or
/// panics itself if that thread returned. If the wait times out and `path` names a FIFO, `deadline_read`
/// opens the read end and then the write end, both without blocking, so that an open blocked for a writer
/// returns, and joins the thread where its result arrives within a second `DEADLINE`.
fn deadline_read(
    path: &Path,
    read_row: impl FnOnce() -> Result<Text, Error> + Send + 'static,
) -> Result<Text, Error> {
    let (sender, receiver) = mpsc::channel();
    let reader = thread::spawn(move || {
        let _ = sender.send(read_row());
    });
    match receiver.recv_timeout(DEADLINE) {
        Ok(found) => {
            reader.join().expect("the reading thread ends");
            return found;
        }
        Err(RecvTimeoutError::Disconnected) => match reader.join() {
            Err(panic) => resume_unwind(panic),
            Ok(()) => panic!("the reading thread ended with no result"),
        },
        Err(RecvTimeoutError::Timeout) => {}
    }
    if fs::symlink_metadata(path).is_ok_and(|status| status.file_type().is_fifo()) {
        let rescue = (open_fifo(path, false), open_fifo(path, true));
        if receiver.recv_timeout(DEADLINE).is_ok() {
            let _ = reader.join();
        }
        drop(rescue);
    }
    panic!(
        "the read of {} gave no result within {DEADLINE:?}",
        path.display()
    );
}

/// `holds` checks each row of the rule `name` in a scratch directory of its own, and counts the rows that
/// carry neither `fails` nor `stated`.
fn holds(name: &str) -> usize {
    let mut compared = 0;
    for row_name in rule(name) {
        let row = row(row_name);
        let scratch = Scratch::new("selector-input");
        let path = made(row, &scratch);
        if member(row, "fails").is_some() {
            holds_closed(row, &path);
            continue;
        }
        let found = deadline_read(&path, {
            let path = path.clone();
            move || result_of(row, &path)
        });
        if member(row, "stated").is_some() {
            holds_stated(row, &path, &found);
        } else {
            assert_eq!(written(&found), expected(row, &path), "the row {row_name}");
            compared += 1;
        }
    }
    compared
}

#[test]
fn each_recorded_input_stands_under_one_rule() {
    let named: Vec<&str> = RULES
        .iter()
        .flat_map(|(_, rows)| rows.iter().copied())
        .collect();
    let recorded: Vec<&str> = rows().iter().map(|row| str_of(at(row, "name"))).collect();
    for name in &recorded {
        let count = named.iter().filter(|listed| *listed == name).count();
        assert_eq!(count, 1, "the row {name} stands under {count} rules");
    }
    assert_eq!(named.len(), recorded.len());
}

#[test]
fn both_line_ends_read_as_a_line_feed() {
    assert_eq!(holds("line ends"), rule("line ends").len());
}

#[test]
fn a_link_at_the_last_component_a_fifo_a_device_and_a_directory_are_refused() {
    assert_eq!(holds("kinds"), 3);
}

#[test]
fn a_file_over_the_bound_is_refused() {
    assert_eq!(holds("bound"), rule("bound").len());
}

#[test]
fn bytes_that_are_no_utf_8_are_refused() {
    assert_eq!(holds("utf-8"), 0);
}

#[test]
fn each_ansi_sequence_is_removed_in_one_pass() {
    assert_eq!(holds("ansi"), rule("ansi").len());
}

#[test]
fn a_file_that_grows_while_it_is_read_is_refused() {
    let scratch = Scratch::new("selector-input");
    let path = scratch.0.join("grows");
    fs::write(&path, b"").expect("the file is made");
    let found = changed_at_first_read(&path, |mut file| {
        file.write_all(b"xyz").expect("the file grows");
    });
    let words = script_words(row("a file that grows while it is read"));
    assert_eq!(words, "it grew while it was read");
    assert_eq!(written(&found), refusal_at(&path, words));
}

#[test]
fn a_failed_close_stands_in_place_of_the_outcome() {
    assert_eq!(holds("close"), 0);
}

#[test]
fn an_error_of_the_open_is_refused() {
    assert_eq!(holds("open"), 0);
}

fn sparse(scratch: &Scratch, name: &str, size: u64) -> PathBuf {
    let path = scratch.0.join(name);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|file| file.set_len(size))
        .expect("the sparse file is made");
    path
}

#[test]
fn a_file_at_the_bound_reads_and_one_past_it_is_refused_before_a_byte_is_read() {
    assert_eq!(READ_BYTES, 268_435_456);
    let scratch = Scratch::new("selector-input");
    let at_bound = sparse(&scratch, "at", READ_BYTES);
    let text = read(&at_bound).expect("a file at the bound reads");
    let held = text.to_str().expect("zero bytes decode");
    assert_eq!(
        held.len(),
        usize::try_from(READ_BYTES).expect("the bound fits")
    );
    assert!(held.bytes().all(|byte| byte == 0));
    drop(text);
    let past = sparse(&scratch, "past", READ_BYTES + 1);
    assert_eq!(
        written(&read(&past)),
        refusal_at(&past, "over 268435456 bytes")
    );
    let mut file = File::open(&past).expect("the file opens");
    let status = status_of(&file).expect("the file has a status");
    let found = bytes_of(&past, &status, READ_BYTES, |buffer| (&file).read(buffer));
    assert_eq!(
        written(&found.map(|_| Text::new())),
        refusal_at(&past, "over 268435456 bytes")
    );
    assert_eq!(file.stream_position().expect("the offset reads"), 0);
}

/// `records` answers as a pseudo-file whose reads come in records of 8 bytes: `EINVAL` for a request whose
/// length is no multiple of 8, and the whole request otherwise.
fn records(buffer: &mut [u8]) -> io::Result<usize> {
    if !buffer.len().is_multiple_of(8) {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }
    buffer.fill(1);
    Ok(buffer.len())
}

#[test]
fn a_block_size_of_1_byte_or_less_takes_8192_and_one_past_the_bound_takes_the_bound() {
    let path = Path::new("input");
    for (reported, block) in [
        (0, 8192),
        (1, 8192),
        (2, 2),
        (4096, 4096),
        (268_435_456, 268_435_456),
        (268_435_457, 268_435_456),
        (2_147_483_647, 268_435_456),
        (4_294_967_296, 268_435_456),
        (u64::MAX >> 1, 268_435_456),
        (0xffff_ffff_8000_0000, 8192),
        (u64::MAX, 8192),
    ] {
        assert_eq!(block_of(path, reported), Ok(block), "{reported:#x}");
    }
    for reported in [2_147_483_648_u64, 4_294_967_295] {
        let sentence = format!(
            "unreadable input input: a block size of {reported} bytes is no length of a buffer"
        );
        assert_eq!(
            block_of(path, reported),
            Err(Error::Fault(Text::from(sentence.as_str())))
        );
        let mut reads = 0;
        let (found, asked) = heap::asked(|| {
            bytes_of(path, &regular(100_000, reported), READ_BYTES, |_| {
                reads += 1;
                Ok(0)
            })
        });
        assert_eq!(found, Err(Error::Fault(Text::from(sentence.as_str()))));
        assert_eq!(reads, 0);
        assert!(asked < 100_001, "{asked}");
    }
}

/// The first request of a read of an empty file asks for one block of the file's own status.
#[test]
fn an_empty_file_whose_reads_come_in_records_is_refused_as_grown() {
    let scratch = Scratch::new("selector-input");
    let path = scratch.0.join("empty");
    fs::write(&path, b"").expect("the file is made");
    let block = block_of(
        &path,
        fs::metadata(&path)
            .expect("the file has a status")
            .blksize(),
    )
    .expect("a block size the read takes");
    let mut asked = Vec::new();
    let found = read_through(
        &path,
        READ_BYTES,
        true,
        |_, buffer| {
            asked.push(buffer.len());
            records(buffer)
        },
        close,
    );
    assert_eq!(asked, [block]);
    let words = if block.is_multiple_of(8) {
        "it grew while it was read".to_owned()
    } else {
        os_words(libc::EINVAL)
    };
    assert_eq!(written(&found), refusal_at(&path, &words));
    for wrong in [4097, 12] {
        let mut buffer = vec![0; wrong];
        assert!(records(&mut buffer).is_err(), "{wrong}");
    }
}

/// `bytes_of` reads through the descriptor it is given, so the descriptor's offset counts the bytes read.
#[test]
fn the_offset_shows_whether_bytes_of_read_the_file() {
    let scratch = Scratch::new("selector-input");
    let path = scratch.0.join("five");
    fs::write(&path, b"abcde").expect("the file is made");
    for (bound, offset) in [(4, 0), (5, 5)] {
        let mut file = File::open(&path).expect("the file opens");
        let status = status_of(&file).expect("the file has a status");
        let found = bytes_of(&path, &status, bound, |buffer| (&file).read(buffer));
        assert_eq!(found.is_ok(), bound == 5, "{found:?}");
        assert_eq!(file.stream_position().expect("the offset reads"), offset);
    }
}

/// `open_fifo` opens the FIFO at `path` without blocking or following a link at the last component.
fn open_fifo(path: &Path, write: bool) -> File {
    let file = OpenOptions::new()
        .read(!write)
        .write(write)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .expect("the FIFO opens");
    let status = file.metadata().expect("the FIFO has a status");
    assert!(status.file_type().is_fifo(), "{} is a FIFO", path.display());
    file
}

/// The control arm shows that the held reader detects a read through a second handle of the FIFO.
///
/// The writer stays open through the check, so an empty FIFO reads as `WouldBlock` whether or not a
/// child that another test thread forks holds a copy of the write end. The held reader reads once
/// into a buffer one byte longer than `abc`, so the comparison detects missing and extra bytes.
#[test]
fn a_fifo_is_refused_with_its_bytes_left_unread() {
    for drained in [false, true] {
        let scratch = Scratch::new("selector-input");
        let path = scratch.0.join("pipe");
        fifo(&path);
        let mut held = open_fifo(&path, false);
        let mut writer = open_fifo(&path, true);
        writer.write_all(b"abc").expect("the writer writes");
        if drained {
            let mut other = open_fifo(&path, false);
            let mut taken = [0; 3];
            other
                .read_exact(&mut taken)
                .expect("the second reader reads");
        } else {
            assert_eq!(
                written(&read(&path)),
                refusal_at(&path, "not a regular file")
            );
        }
        let mut left = [0; 4];
        let count = match held.read(&mut left) {
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => 0,
            Err(error) => panic!("the held reader reads: {error}"),
        };
        assert_eq!(&left[..count], if drained { &b""[..] } else { b"abc" });
        drop(writer);
    }
}

/// `changed_at_first_read` reads the file at `path` through `read_through`, and at the read callback's
/// first call, after the file's status is taken, hands `change` a second handle of the file opened for
/// appending.
fn changed_at_first_read(path: &Path, change: impl FnOnce(&File)) -> Result<Text, Error> {
    let mut change = Some(change);
    read_through(
        path,
        READ_BYTES,
        true,
        |mut file, buffer| {
            if let Some(change) = change.take() {
                let other = OpenOptions::new()
                    .append(true)
                    .open(path)
                    .expect("the second handle opens");
                change(&other);
            }
            file.read(buffer)
        },
        close,
    )
}

#[test]
fn a_file_that_ends_short_of_its_size_reads_as_it_ends() {
    let scratch = Scratch::new("selector-input");
    let path = scratch.0.join("shrinks");
    fs::write(&path, b"abcdefghij").expect("the file is made");
    let found = changed_at_first_read(&path, |file| {
        file.set_len(3).expect("the file shrinks");
    });
    assert_eq!(found, Ok(Text::from("abc")));
}

#[test]
fn a_refused_buffer_is_given_behind_the_close_and_a_failed_close_ahead_of_it() {
    let scratch = Scratch::new("selector-input");
    let path = scratch.0.join("large");
    fs::write(&path, vec![b'x'; 2000]).expect("the file is made");
    let spelled = path.to_str().expect("a scratch path of UTF-8");
    for close_error in [None, Some(libc::EBADF)] {
        let closed = Cell::new(false);
        let found = heap::limited(1000, || {
            read_through(
                &path,
                READ_BYTES,
                true,
                |mut file, buffer| file.read(buffer),
                |file| {
                    close(file)?;
                    closed.set(true);
                    close_error.map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(code)))
                },
            )
        });
        assert!(closed.get(), "{close_error:?}");
        let expected = match close_error {
            None => fault_at(spelled, 2001),
            Some(code) => refusal_at(&path, &os_words(code)),
        };
        assert_eq!(written(&found), expected);
    }
}

/// `served` answers each request with the next of `answers`, a count of bytes of `b'x'` or an error number,
/// and with end of file once they run out, and keeps the length of each request in `asked`.
fn served<'a>(
    answers: &'a [Result<usize, i32>],
    asked: &'a mut Vec<usize>,
) -> impl FnMut(&mut [u8]) -> io::Result<usize> + 'a {
    let mut next = answers.iter();
    move |buffer| {
        asked.push(buffer.len());
        match next.next() {
            Some(&Ok(count)) => {
                buffer[..count].fill(b'x');
                Ok(count)
            }
            Some(&Err(code)) => Err(io::Error::from_raw_os_error(code)),
            None => Ok(0),
        }
    }
}

fn regular(size: u64, block: u64) -> Status {
    Status {
        regular: true,
        size,
        block,
    }
}

fn kept(found: Result<Vec<u8>, Error>) -> Value {
    written(&found.map(|bytes| Text::from(String::from_utf8(bytes).expect("bytes of x"))))
}

#[test]
fn a_status_size_past_the_bytes_read_keeps_the_bytes_read() {
    let path = Path::new("input");
    let mut asked = Vec::new();
    let found = bytes_of(
        path,
        &regular(10, 64),
        READ_BYTES,
        served(&[Ok(3)], &mut asked),
    );
    assert_eq!(kept(found), written(&Ok(Text::from("xxx"))));
    assert_eq!(asked, [64, 61]);
}

#[test]
fn the_first_request_takes_the_status_s_block_size() {
    let path = Path::new("input");
    for (block, first) in [
        (12_345, 12_345),
        (READ_BYTES + 1, 268_435_456),
        (u64::MAX, DEFAULT_BLOCK),
    ] {
        let mut asked = Vec::new();
        let found = bytes_of(
            path,
            &regular(0, block),
            READ_BYTES,
            served(&[], &mut asked),
        );
        assert_eq!(kept(found), written(&Ok(Text::new())));
        assert_eq!(asked, [first], "{block}");
    }
}

#[test]
fn bytes_of_keeps_the_size_and_one_byte() {
    let path = Path::new("input");
    let mut asked = Vec::new();
    let found = bytes_of(
        path,
        &regular(5, 64),
        READ_BYTES,
        served(&[Ok(1); 20], &mut asked),
    );
    assert_eq!(kept(found), refusal_at(path, "it grew while it was read"));
    assert_eq!(asked, [64, 63, 62, 61, 60, 59]);
}

/// The reader answers end of file behind `EAGAIN`, so a retry of the error would return the bytes as a
/// text.
#[test]
fn a_read_that_would_block_is_refused() {
    let path = Path::new("input");
    let words = os_words(libc::EAGAIN);
    for answers in [&[Err(libc::EAGAIN)][..], &[Ok(2), Err(libc::EAGAIN)]] {
        let mut asked = Vec::new();
        let found = bytes_of(
            path,
            &regular(10, 64),
            READ_BYTES,
            served(answers, &mut asked),
        );
        assert_eq!(kept(found), refusal_at(path, &words), "{answers:?}");
    }
}

/// A read error on a request of whole blocks refuses the input and drops the bytes read before it.
#[test]
fn a_failed_read_of_whole_blocks_is_refused() {
    let path = Path::new("input");
    let mut asked = Vec::new();
    let answers = [Ok(100), Err(libc::EIO)];
    let found = bytes_of(
        path,
        &regular(2499, 1024),
        READ_BYTES,
        served(&answers, &mut asked),
    );
    assert_eq!(kept(found), refusal_at(path, &os_words(libc::EIO)));
    assert_eq!(asked, [2048, 2048]);
}

/// A short read leaves a buffer of the bytes read; a read that fills the status's size keeps its buffer of
/// the size and one byte.
#[test]
fn a_short_read_returns_a_buffer_of_its_own_length() {
    let path = Path::new("input");
    for (size, answers, length, capacity) in [
        (1 << 20, &[Ok(1)][..], 1, 1),
        (1 << 20, &[][..], 0, 0),
        (10, &[Ok(10)][..], 10, 11),
    ] {
        let mut asked = Vec::new();
        let bytes = bytes_of(
            path,
            &regular(size, 4096),
            READ_BYTES,
            served(answers, &mut asked),
        )
        .expect("the read succeeds");
        assert_eq!(
            (bytes.len(), bytes.capacity()),
            (length, capacity),
            "{size}"
        );
    }
}

fn fault_at(path: &str, bytes: usize) -> Value {
    let sentence =
        format!("unreadable input {path}: a buffer of {bytes} bytes does not fit in memory");
    let mut out = Object::new();
    out.insert("fault", Value::String(Text::from(sentence.as_str())));
    Value::Object(out)
}

/// The control isolates the heap limit as the cause of the fault for the block of 4096 bytes.
#[test]
fn a_refused_buffer_is_a_fault_before_any_read() {
    let path = Path::new("input");
    for (size, bytes) in [(1000, 1001), (10, 4096)] {
        let mut asked = Vec::new();
        let found = heap::limited(1000, || {
            bytes_of(
                path,
                &regular(size, 4096),
                READ_BYTES,
                served(&[], &mut asked),
            )
        });
        assert_eq!(kept(found), fault_at("input", bytes), "{size}");
        assert!(asked.is_empty(), "{asked:?}");
    }
    let mut asked = Vec::new();
    let found = bytes_of(
        path,
        &regular(10, 4096),
        READ_BYTES,
        served(&[], &mut asked),
    );
    assert_eq!(kept(found), written(&Ok(Text::new())));
    assert_eq!(asked, [4096]);
}

#[test]
fn a_refused_or_unbuildable_buffer_is_one_request_or_none_and_a_fault() {
    let path = Path::new("input");
    let (refused, asked) = heap::asked(|| heap::limited(1000, || zeroed(1001)));
    assert_eq!((refused, asked), (None, 1001));
    let (found, asked) = heap::asked(|| {
        heap::limited(1000, || {
            bytes_of(path, &regular(1000, 4096), READ_BYTES, |_| Ok(0))
        })
    });
    assert_eq!(kept(found), fault_at("input", 1001));
    assert!((1001..2002).contains(&asked), "{asked}");
    assert_eq!(heap::asked(|| zeroed(usize::MAX)), (None, 0));
    let past = 1u64 << 63;
    let found = bytes_of(path, &regular(past, 4096), u64::MAX, |_| Ok(0));
    let wanted = usize::try_from(past + 1).expect("a 64-bit length");
    assert_eq!(kept(found), fault_at("input", wanted));
    assert_eq!(heap::asked(|| zeroed(0)), (Some(Vec::new()), 0));
}

/// `mincore` reports the pages of the granted buffer that are resident: `zeroed` takes 64 MiB, past the
/// largest size the system allocator serves from its heap, so the buffer is a fresh mapping whose pages
/// stay out of memory until a byte of them is touched.
#[test]
#[cfg(target_os = "linux")]
fn a_granted_buffer_of_many_pages_reads_as_zero_with_its_pages_untouched() {
    let length = 64 << 20;
    let (bytes, asked) = heap::asked(|| zeroed(length));
    let bytes = bytes.expect("the buffer is granted");
    assert_eq!(asked, length);
    // SAFETY: `sysconf` takes a name constant and reads no memory of the caller.
    let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).expect("a page size");
    let start = (bytes.as_ptr() as usize).next_multiple_of(page);
    let span = (bytes.as_ptr() as usize + length - start) / page * page;
    let mut resident = vec![0u8; span / page];
    // SAFETY: `start` is page-aligned and `start..start + span` lies inside the live allocation of
    // `bytes`; `resident` has room for the `span / page` status bytes that `mincore` writes.
    let status = unsafe { libc::mincore(start as *mut libc::c_void, span, resident.as_mut_ptr()) };
    assert_eq!(status, 0, "{}", io::Error::last_os_error());
    let touched = resident.iter().filter(|&&page| page & 1 == 1).count();
    assert!(
        touched * 2 < resident.len(),
        "{touched} of {} pages",
        resident.len()
    );
    assert!(bytes.iter().all(|&byte| byte == 0));
}

/// The alphabet holds `ESC`, `[`, the members `0`, `9`, `;` and `?` of the first class, `:`, which lies
/// between them and outside the classes, the edges ` ` and `/` of the second class, the edges `@` and `~`
/// of the third, and `\x7f` past them, so each way a sequence can start, run on, end or break off stands in
/// some text of five of its characters.
#[test]
fn without_ansi_removes_what_the_pattern_matches() {
    let pattern = compiled(r"\x1b\[[0-9;?]*[ -/]*[@-~]");
    let alphabet = [
        '\x1b', '[', '0', '9', ';', '?', ':', ' ', '/', '@', '~', '\x7f',
    ];
    let mut texts = vec![String::new()];
    for _ in 0..5 {
        texts = texts
            .iter()
            .flat_map(|text| {
                alphabet.iter().map(move |letter| {
                    let mut longer = text.clone();
                    longer.push(*letter);
                    longer
                })
            })
            .collect();
        for text in &texts {
            assert_eq!(
                without_ansi(text.clone()),
                pattern.replace_all(text, ""),
                "{text:?}"
            );
        }
    }
}

/// `Recording` serves `data` in reads of at most `most` bytes each, after one interrupted read where
/// `interrupt` holds, and keeps the length of each request.
struct Recording {
    data: Vec<u8>,
    at: usize,
    most: usize,
    interrupt: bool,
    asked: Vec<usize>,
}

impl Read for Recording {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.asked.push(buffer.len());
        if std::mem::take(&mut self.interrupt) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let got = buffer.len().min(self.most).min(self.data.len() - self.at);
        buffer[..got].copy_from_slice(&self.data[self.at..self.at + got]);
        self.at += got;
        Ok(got)
    }
}

#[test]
fn in_blocks_asks_for_whole_blocks_and_keeps_at_most_the_bytes_wanted() {
    for (wanted, block, length, most, interrupt, asked, kept) in [
        (1, 1024, 50, usize::MAX, false, &[1024][..], 1),
        (
            2500,
            1000,
            3000,
            700,
            false,
            &[2000, 1000, 1000, 1000],
            2500,
        ),
        (2500, 1024, 3000, usize::MAX, false, &[2048, 1024], 2500),
        (300, 1024, 1000, 100, false, &[1024, 924, 824], 300),
        (2500, 1024, 10, usize::MAX, false, &[2048, 2048], 10),
        (1, 1024, 0, usize::MAX, true, &[1024, 1024], 0),
        (1025, 1024, 5000, usize::MAX, false, &[1024, 1024], 1025),
        (
            2500,
            1024,
            3000,
            usize::MAX,
            true,
            &[2048, 2048, 1024],
            2500,
        ),
        (
            1024,
            1024,
            5000,
            100,
            false,
            &[1024, 1024, 924, 824, 724, 624, 524, 424, 324, 224, 124],
            1024,
        ),
    ] {
        let data: Vec<u8> = (0..length).map(|at| (at % 251) as u8).collect();
        let mut reader = Recording {
            data: data.clone(),
            at: 0,
            most,
            interrupt,
            asked: Vec::new(),
        };
        let mut bytes = vec![0; wanted];
        let Ok(filled) = in_blocks(&mut |buffer| reader.read(buffer), &mut bytes, block) else {
            panic!("the reads of {wanted} wanted from {length} succeed");
        };
        assert_eq!(reader.asked, asked, "{wanted} wanted from {length}");
        assert_eq!(
            bytes[..filled],
            data[..kept],
            "{wanted} wanted from {length}"
        );
    }
}

#[test]
fn whole_blocks_that_fill_the_bytes_wanted_make_no_block_buffer() {
    let data = vec![7; 4096];
    for (wanted, buffer) in [(1024, false), (1025, true)] {
        let mut bytes = vec![0; wanted];
        let mut at = 0;
        let mut reading = |buffer: &mut [u8]| {
            let got = buffer.len().min(data.len() - at);
            buffer[..got].copy_from_slice(&data[at..at + got]);
            at += got;
            Ok(got)
        };
        let (filled, asked) = heap::asked(|| in_blocks(&mut reading, &mut bytes, 1024));
        assert!(matches!(filled, Ok(filled) if filled == wanted), "{wanted}");
        assert_eq!(asked >= 1024, buffer, "{wanted}: {asked}");
    }
}

#[test]
fn a_text_with_no_ansi_sequence_asks_no_memory() {
    for (text, kept, allocates) in [
        ("plain", "plain", false),
        ("a\x1b", "a\x1b", false),
        ("a\x1bxb\x1b[", "a\x1bxb\x1b[", false),
        ("a\x1b[0mb", "ab", true),
    ] {
        let owned = text.to_owned();
        let (out, asked) = heap::asked(|| without_ansi(owned));
        assert_eq!(out, kept);
        assert_eq!(asked > 0, allocates, "{text:?}");
    }
}

/// `<`, `=` and `>` fall between `;` and `?` in ASCII, outside the class `[0-9;?]`; each between `ESC [`
/// and a final byte leaves the text whole.
#[test]
fn the_bytes_between_the_classes_end_no_sequence() {
    let pattern = compiled(r"\x1b\[[0-9;?]*[ -/]*[@-~]");
    for gap in ['<', '=', '>'] {
        for text in [format!("a\x1b[{gap}mb"), format!("a\x1b[1{gap}mb")] {
            assert_eq!(without_ansi(text.clone()), pattern.replace_all(&text, ""));
            assert_eq!(without_ansi(text.clone()), text);
        }
    }
}

#[test]
fn bytes_in_hand_give_the_text_of_a_stream_of_them_and_are_decoded_in_their_buffer() {
    let inputs: [&[u8]; 7] = [
        b"",
        b"test a::one ... ok\n",
        b"one\r\ntwo\rthree\n",
        b"\x1b[32mok\x1b[0m\r\n",
        b"caf\xc3\xa9\n",
        b"\xff",
        b"\xed\xa0\x80",
    ];
    let scratch = Scratch::new("selector-bytes");
    let held = scratch.0.join("held.txt");
    for bytes in inputs {
        fs::write(&held, bytes).expect("the file is written");
        let from_file = read(&held);
        assert_eq!(read_bytes(&held, bytes.to_vec()), from_file, "{bytes:?}");
        assert_eq!(read_stream(&held, bytes), from_file, "{bytes:?}");
    }
    assert_eq!(
        read_bytes("held.txt", inputs[3].to_vec()),
        Ok(Text::from("ok\n"))
    );
    let reason = |refused: Result<Text, Error>| match refused {
        Err(Error::Refused(refusal)) => refusal.reason().to_string(),
        other => panic!("{other:?} is no refusal"),
    };
    assert!(
        reason(read_bytes("held.txt", inputs[5].to_vec()))
            .starts_with("unreadable input held.txt: invalid utf-8 sequence")
    );
    // A text with no `\r` and no ANSI sequence stands in the buffer the caller gave.
    let plain = inputs[1].to_vec();
    let stood = plain.as_ptr();
    let text = read_bytes("held.txt", plain).expect("the bytes are UTF-8");
    assert_eq!(text.as_bytes().as_ptr(), stood);
    // The bound is inclusive, and a buffer past it is refused with no byte of it read: the zeroed
    // pages stay untouched.
    let length = usize::try_from(READ_BYTES).expect("the bound fits");
    let at_bound = zeroed(length).expect("the allocator grants the bound");
    let stood = at_bound.as_ptr();
    let text = read_bytes("held.txt", at_bound).expect("NUL bytes are UTF-8");
    assert_eq!((text.len(), text.as_bytes().as_ptr()), (length, stood));
    drop(text);
    let mut past = zeroed(length + 1).expect("the allocator grants one byte more");
    past[0] = 0xff;
    assert_eq!(
        reason(read_bytes("held.txt", past)),
        "unreadable input held.txt: over 268435456 bytes"
    );
}

/// The successful `read` distinguishes `read_walked`'s symlink refusal from a target lookup failure.
#[test]
fn a_walked_read_refuses_a_linked_directory_below_its_top_and_names_the_link() {
    let row = row("a link in the directories of the path");
    let scratch = Scratch::new("selector-input");
    let path = made(row, &scratch);
    let text = expected(row, &path);
    assert_eq!(written(&read(&path)), text);
    let link = Text::from_os(scratch.0.join("via").as_os_str());
    let words = format!("{} is a symbolic link", link.to_str().expect("UTF-8"));
    for top in [scratch.0.as_path(), Path::new("/"), Path::new("elsewhere")] {
        assert_eq!(
            written(&read_walked(top, &path)),
            refusal_at(&path, &words),
            "{top:?}"
        );
    }
    let real = scratch.0.join("real/input");
    assert_eq!(written(&read_walked(&scratch.0, &real)), text);
    assert_eq!(written(&read_walked(Path::new("elsewhere"), &real)), text);
    assert_eq!(written(&read_walked(Path::new(""), &real)), text);
    assert_eq!(written(&read_walked(&scratch.0.join("via"), &path)), text);
}

#[test]
fn a_walk_starts_at_the_top_the_root_directory_or_the_working_directory() {
    for (top, path, root, name) in [
        (
            "/top",
            "/top/verification/file",
            "/top",
            "verification/file",
        ),
        ("/top/../top", "/top/../top/file", "/top/../top", "file"),
        ("/top", "/topmost/file", "/", "topmost/file"),
        ("/top", "/other/file", "/", "other/file"),
        ("/top", "other/file", ".", "other/file"),
        ("top", "top/file", "top", "file"),
        (".", "./file", ".", "file"),
        ("", "file", ".", "file"),
        ("", "/abs/file", "/", "abs/file"),
        ("/top", "/top", "/top", ""),
    ] {
        assert_eq!(
            anchored(Path::new(top), Path::new(path)),
            (Path::new(root), Path::new(name)),
            "{top:?} {path:?}"
        );
    }
}

#[test]
fn a_walked_path_with_a_parent_component_or_with_no_name_below_its_root_is_refused() {
    let row = row("a link in the directories of the path");
    let scratch = Scratch::new("selector-input");
    made(row, &scratch);
    let top = scratch.0.as_path();
    let below = format!("it names no file below {}", top.to_str().expect("UTF-8"));
    for path in [top.join("real/../real/input"), top.to_owned()] {
        assert_eq!(written(&read_walked(top, &path)), refusal_at(&path, &below));
    }
    let outside = Path::new("../input");
    assert_eq!(
        written(&read_walked(top, outside)),
        refusal_at(outside, "it names no file below .")
    );
}

#[test]
fn a_plain_walked_read_keeps_the_control_sequences_a_walked_read_removes() {
    let scratch = Scratch::new("selector-input");
    let path = scratch.0.join("input");
    fs::write(&path, "a\x1b[0mb\r\n").expect("the file is written");
    let text = |result: Result<Text, Error>| result.expect("the file reads");
    assert_eq!(text(read_walked(&scratch.0, &path)), "ab\n");
    assert_eq!(text(read_plain_walked(&scratch.0, &path)), "a\x1b[0mb\n");
}

/// A reader that resolves `one/input` by name behind the swap reads `second`.
#[test]
fn a_walked_read_keeps_the_directory_and_the_file_it_opened_through_a_swap_of_their_names() {
    for swapped_at in ["one", "one/input"] {
        let scratch = Scratch::new("selector-input");
        let top = scratch.0.as_path();
        for (directory, text) in [("one", "first"), ("two", "second")] {
            fs::create_dir(top.join(directory)).expect("the directory is made");
            fs::write(top.join(directory).join("input"), text).expect("the file is written");
        }
        let path = top.join("one/input");
        let mut swap = |reached: &Path| {
            if reached == Path::new(swapped_at) {
                fs::rename(top.join("one"), top.join("gone")).expect("the directory is moved");
                symlink("two", top.join("one")).expect("the link is made");
            }
        };
        let held = walked_with(top, &path, true, &mut swap).expect("the held file reads");
        assert_eq!(held, "first", "{swapped_at}");
        let joined = fs::read_to_string(&path).expect("the joined path reads");
        assert_eq!(joined, "second", "{swapped_at}");
        let link = Text::from_os(top.join("one").as_os_str());
        let words = format!("{} is a symbolic link", link.to_str().expect("UTF-8"));
        assert_eq!(
            written(&read_walked(top, &path)),
            refusal_at(&path, &words),
            "{swapped_at}"
        );
    }
}

#[test]
fn a_walked_read_refuses_a_fifo_a_directory_and_a_device_and_reports_an_absent_path() {
    for name in ["a fifo", "a directory", "a character device"] {
        let scratch = Scratch::new("selector-input");
        let path = made(row(name), &scratch);
        let found = deadline_read(&path, {
            let (top, path) = (scratch.0.clone(), path.clone());
            move || read_walked(&top, &path)
        });
        assert_eq!(
            written(&found),
            refusal_at(&path, "not a regular file"),
            "{name}"
        );
    }
    let scratch = Scratch::new("selector-input");
    let absent = made(row("an absent path"), &scratch);
    assert_eq!(
        written(&read_walked(&scratch.0, &absent)),
        refusal_at(&absent, &os_words(libc::ENOENT))
    );
}

#[test]
fn a_walked_path_spelled_with_a_trailing_separator_requires_a_directory() {
    let row = row("a link in the directories of the path");
    let scratch = Scratch::new("selector-input");
    made(row, &scratch);
    let top = scratch.0.as_path();
    symlink("input", top.join("real/alias")).expect("the link is made");
    let spelled = |name: &str| {
        let mut path = top.as_os_str().to_owned();
        path.push(name);
        PathBuf::from(path)
    };
    let link = Text::from_os(top.join("real/alias").as_os_str());
    let linked = format!("{} is a symbolic link", link.to_str().expect("UTF-8"));
    for suffix in ["/", "/.", "//", "/./"] {
        let file = spelled(&format!("/real/input{suffix}"));
        for start in [top, Path::new("elsewhere")] {
            assert_eq!(
                written(&read_walked(start, &file)),
                refusal_at(&file, &os_words(libc::ENOTDIR)),
                "{suffix} {start:?}"
            );
        }
        let alias = spelled(&format!("/real/alias{suffix}"));
        assert_eq!(
            written(&read_walked(top, &alias)),
            refusal_at(&alias, &linked),
            "{suffix}"
        );
        let directory = spelled(&format!("/real{suffix}"));
        assert_eq!(
            written(&read_walked(top, &directory)),
            refusal_at(&directory, "not a regular file"),
            "{suffix}"
        );
    }
    let interior = spelled("/real/./input");
    assert_eq!(
        written(&read_walked(top, &interior)),
        expected(row, &interior)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_walked_read_makes_no_data_open_of_a_fifo_and_one_of_a_regular_file() {
    use crate::control_text::roots_tests::{opens, watched};

    let scratch = Scratch::new("selector-input");
    let pipe = made(row("a fifo"), &scratch);
    let plain = scratch.0.join("plain.txt");
    fs::write(&plain, "x\n").expect("the file is written");
    let (mut at_pipe, mut at_plain) = (watched(&pipe), watched(&plain));
    let found = deadline_read(&pipe, {
        let (top, path) = (scratch.0.clone(), pipe.clone());
        move || read_walked(&top, &path)
    });
    assert_eq!(written(&found), refusal_at(&pipe, "not a regular file"));
    assert_eq!(opens(&mut at_pipe), 0);
    let text = read_walked(&scratch.0, &plain).expect("the file reads");
    assert_eq!(text, "x\n");
    assert_eq!(opens(&mut at_plain), 1);
}
