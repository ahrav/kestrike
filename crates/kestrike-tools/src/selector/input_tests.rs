//! These tests check `read` against the rows `read` of `listing_recorded.json`, whose first member names
//! the commit, the interpreter, the machine, the recorder's command with its program, and each file the
//! recorder loaded with its blob. A row names its input's path and the entries a case makes in a scratch
//! directory before it reads that path, an optional bound that stands for `READ_BYTES`, and the script's
//! result: a text, or a refusal's code and reason, whose path the case replaces by the path it reads. A
//! row that holds `fails` was made with a file whose read or close fails, and its case holds `closed` to
//! the error that the script reports. The `stated` member names the difference between the result of
//! `read` and the script's.

use std::ffi::CString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{READ_BYTES, bytes_of, closed, read, read_within, unreadable, without_ansi};
use crate::classes::compiled;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::selector::{Error, TOOL_FAILURE};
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
    let reason = str_of(at(at(at(row, "script"), "refused"), "reason"));
    let start = format!("unreadable input {}: ", str_of(at(row, "path")));
    reason
        .strip_prefix(&start)
        .unwrap_or_else(|| panic!("{reason:?} starts with {start:?}"))
}

fn refusal_at(path: &Path, words: &str) -> Value {
    written(&Err(unreadable(path, words)))
}

fn expected(row: &Value, path: &Path) -> Value {
    let script = at(row, "script");
    match member(script, "refused") {
        Some(refused) => {
            assert_eq!(number(at(refused, "code")), TOOL_FAILURE);
            refusal_at(path, script_words(row))
        }
        None => script.clone(),
    }
}

/// `errno` panics unless `words` start with `[Errno N]`, the form of Python's `OSError`.
fn errno(words: &str) -> i32 {
    let code = words
        .strip_prefix("[Errno ")
        .and_then(|rest| rest.split_once(']'))
        .unwrap_or_else(|| panic!("an operating-system error in {words:?}"))
        .0;
    code.parse().expect("a code of digits")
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
        code => Some(number(code)),
    }
}

/// `holds_closed` builds the read and close errors from `fails`, calls `bytes_of` on the row's file where
/// `fails.read` is null, and expects from `closed` the error of the step whose code the script reports.
fn holds_closed(row: &Value, path: &Path) {
    let fails = at(row, "fails");
    let (read_error, close_error) = (step_error(fails, "read"), step_error(fails, "close"));
    let file = File::open(path).expect("the row's file opens");
    let bound = member(row, "bound").map_or(READ_BYTES, |bound| {
        u64::try_from(number(bound)).expect("a bound")
    });
    let outcome = match read_error {
        Some(code) => Err(unreadable(path, io::Error::from_raw_os_error(code))),
        None => bytes_of(path, &file, bound),
    };
    let close = close_error.map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(code)));
    let found = closed(path, outcome, close).map(|_| Text::new());
    let reported = errno(script_words(row));
    assert_eq!(Some(reported), close_error.or(read_error), "{row:?}");
    assert_eq!(written(&found), refusal_at(path, &os_words(reported)));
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
        let found = result_of(row, &path);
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
    assert_eq!(holds("growth"), 1);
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
    assert_eq!(
        written(&bytes_of(&past, &file, READ_BYTES).map(|_| Text::new())),
        refusal_at(&past, "over 268435456 bytes")
    );
    assert_eq!(file.stream_position().expect("the offset reads"), 0);
}

/// `bytes_of` reads through the descriptor it is given, so the descriptor's offset counts the bytes read.
#[test]
fn the_offset_shows_whether_bytes_of_read_the_file() {
    let scratch = Scratch::new("selector-input");
    let path = scratch.0.join("five");
    fs::write(&path, b"abcde").expect("the file is made");
    for (bound, offset) in [(4, 0), (5, 5)] {
        let mut file = File::open(&path).expect("the file opens");
        let found = bytes_of(&path, &file, bound);
        assert_eq!(found.is_ok(), bound == 5, "{found:?}");
        assert_eq!(file.stream_position().expect("the offset reads"), offset);
    }
}

fn open_fifo(path: &Path, write: bool) -> File {
    OpenOptions::new()
        .read(!write)
        .write(write)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .expect("the FIFO opens")
}

/// The control arm shows that the held reader detects a read through a second handle of the FIFO.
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
        drop(writer);
        let mut left = Vec::new();
        held.read_to_end(&mut left).expect("the held reader reads");
        assert_eq!(left, if drained { &b""[..] } else { b"abc" });
    }
}

#[test]
fn a_file_that_ends_short_of_its_size_reads_as_it_ends() {
    let path = Path::new("/sys/devices/system/cpu/online");
    let held = fs::read_to_string(path).expect("the file reads");
    let size = fs::metadata(path).expect("the file has a status").len();
    assert!(
        u64::try_from(held.len()).expect("a length fits") < size,
        "{size}"
    );
    assert_eq!(read(path), Ok(Text::from(held)));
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
