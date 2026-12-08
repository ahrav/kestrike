use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::command;
use crate::genmc::profile::profile_cases;
use crate::json::{self, Object, Value};
use crate::paths::single;
use crate::paths::tests::Scratch;
use crate::python::repr;

/// The largest file or stream a row spells, in bytes: its `parts` expanded, and a stream with `{top}`
/// replaced.
const PARTS_BUDGET: usize = 1 << 20;

/// These edits align a recorded usage or help text with the shorter `judge-genmc` name: the indent of
/// its continuation lines and the program's name.
const EDITS: [(&str, &str); 2] = [
    ("\n                      ", "\n                   "),
    ("judge-genmc.py", "judge-genmc"),
];

/// The first pair expands the five-command list of a usage block or a help text to the entry's seven
/// commands; the second appends `derive` and `declared-sources` to a refusal's choice list.
pub(crate) const SEVEN: [(&str, &str); 2] = [
    (
        "{options,cases,identity,config,judge}",
        "{options,cases,identity,config,judge,derive,declared-sources}",
    ),
    (
        "'config', 'judge')",
        "'config', 'judge', 'derive', 'declared-sources')",
    ),
];

/// The script refuses `derive` as an unknown word; the entry serves it and reports the usage fault of a
/// `derive` call missing all three required options. The pair's second member holds the text after the
/// error prefix.
const SERVED: [(&str, &str); 1] = [(
    "arguments-derive",
    "derive needs --profile, --evidence and --revision\n",
)];

fn letter_of(row: &Object) -> Option<&str> {
    let name = utf8(at(row, "name"));
    if SERVED.iter().any(|(served, _)| *served == name) {
        return Some("d");
    }
    row.get("differs").map(utf8)
}

/// The members a row may hold. `dashes` marks a row recorded beside a `--/cargo-config.json` in the
/// script's working directory; the replay runs in the test's own working directory, so such a row
/// replays as `config-evidence-dashes` does and holds through the usage fault `parse` gives.
const MEMBERS: [&str; 12] = [
    "name", "expected", "evidence", "dashes", "args", "exit", "stdout", "stderr", "differs",
    "kept", "line", "entry",
];

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn utf8(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

fn count(value: &Value) -> usize {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count fits a usize"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn rows() -> &'static [Value] {
    items(at(&RECORDED, "rows"))
}

fn row(name: &str) -> &'static Object {
    rows()
        .iter()
        .map(members)
        .find(|row| utf8(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document records the row {name}"))
}

/// `bytes` is the content of a recorded file or stream: a text's UTF-8 bytes, the bytes of `hex`, or
/// the texts of `parts`, each repeated its count of times.
///
/// # Panics
///
/// `bytes` requires an object to hold `hex` alone, as pairs of ASCII hex digits, or `parts` alone, each
/// part a `[text, count]` pair, and panics where the spec breaks that form or the expanded parts
/// exceed [`PARTS_BUDGET`] bytes.
fn bytes(spec: &Value) -> Vec<u8> {
    match spec {
        Value::String(_) => utf8(spec).as_bytes().to_vec(),
        Value::Object(spec) => match keys(spec).as_slice() {
            ["hex"] => {
                let hex = utf8(at(spec, "hex")).as_bytes();
                assert!(
                    hex.len().is_multiple_of(2) && hex.iter().all(u8::is_ascii_hexdigit),
                    "a hex spec is pairs of hex digits, not {hex:?}"
                );
                hex.chunks(2)
                    .map(|pair| {
                        let pair = std::str::from_utf8(pair).expect("hex digits are ASCII");
                        u8::from_str_radix(pair, 16).expect("a pair of hex digits")
                    })
                    .collect()
            }
            ["parts"] => {
                let mut out = Vec::new();
                for part in items(at(spec, "parts")) {
                    let [text, times] = items(part) else {
                        panic!("a part is a text and a count, not {part:?}");
                    };
                    let (text, times) = (utf8(text), count(times));
                    let total = text
                        .len()
                        .checked_mul(times)
                        .and_then(|size| size.checked_add(out.len()))
                        .filter(|&total| total <= PARTS_BUDGET);
                    assert!(total.is_some(), "the parts fit {PARTS_BUDGET} bytes");
                    out.extend_from_slice(text.repeat(times).as_bytes());
                }
                out
            }
            other => panic!("a content spec holds hex or parts, not {other:?}"),
        },
        other => panic!("a file's content, not {other:?}"),
    }
}

fn keys(object: &Object) -> Vec<&str> {
    let mut keys: Vec<&str> = object
        .iter()
        .map(|(key, _)| key.to_str().expect("a recorded key is UTF-8"))
        .collect();
    keys.sort_unstable();
    keys
}

fn name(name: &str) -> &str {
    assert!(
        single(OsStr::new(name)),
        "a recorded file name is one component, not {name:?}"
    );
    name
}

/// `place` requests mode 0700 for each missing parent of `path`, then creates the file, directory or
/// link that `spec` records at `path`, and sets a file's mode through its open handle. It returns true
/// where it made a regular file of mode 0.
///
/// # Panics
///
/// `place` panics on an object spec other than `link`, `directory`, `mode` with `text`, `hex` or
/// `parts`.
fn place(path: &Path, spec: &Value) -> bool {
    let parent = path.parent().expect("a placed file has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .expect("the parents are made");
    let (content, mode) = match spec {
        Value::Object(form) => match keys(form).as_slice() {
            ["link"] => {
                symlink(name(utf8(at(form, "link"))), path).expect("the link is made");
                return false;
            }
            ["directory"] => {
                assert_eq!(at(form, "directory"), &Value::Bool(true));
                DirBuilder::new()
                    .mode(0o700)
                    .create(path)
                    .expect("the directory is made");
                return false;
            }
            ["mode", "text"] => (bytes(at(form, "text")), count(at(form, "mode"))),
            ["hex"] | ["parts"] => (bytes(spec), 0o600),
            other => panic!("a file spec of the recorded forms, not {other:?}"),
        },
        _ => (bytes(spec), 0o600),
    };
    assert!(mode == 0 || mode == 0o600, "a recorded mode is 0 or 0600");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    file.write_all(&content).expect("the file is written");
    let mode = u32::try_from(mode).expect("a mode fits a u32");
    file.set_permissions(Permissions::from_mode(mode))
        .expect("the mode is set");
    mode == 0
}

/// `substituted` replaces each `from` in `text` with `to`.
///
/// # Panics
///
/// `substituted` panics where the result exceeds [`PARTS_BUDGET`] bytes.
fn substituted(text: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.windows(from.len()).position(|window| window == from) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(to);
        rest = &rest[at + from.len()..];
    }
    out.extend_from_slice(rest);
    assert!(
        out.len() <= PARTS_BUDGET,
        "a stream fits {PARTS_BUDGET} bytes"
    );
    out
}

fn with_top(text: &[u8], top: &Path) -> Vec<u8> {
    substituted(text, b"{top}", top.as_os_str().as_bytes())
}

fn edited(text: &[u8]) -> Vec<u8> {
    let mut text = String::from_utf8(text.to_vec()).expect("a usage text is UTF-8");
    for (from, to) in EDITS {
        text = text.replace(from, to);
    }
    seven(text.as_bytes())
}

#[derive(Debug, PartialEq, Eq)]
struct Ended {
    exit: u8,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn ended(exit: &Value, stdout: &Value, stderr: &Value, top: &Path) -> Ended {
    Ended {
        exit: u8::try_from(count(exit)).expect("an exit fits a u8"),
        stdout: with_top(&bytes(stdout), top),
        stderr: with_top(&bytes(stderr), top),
    }
}

/// `entered` writes the row's declaration and evidence into a scratch top, calls the entry on the row's
/// arguments, and returns the entry's result beside the recorded one under that top. It returns `None`
/// without calling the entry where a file it made with mode 0 opens under this process's credentials.
///
/// # Panics
///
/// `entered` panics on a row member outside [`MEMBERS`] and on a scratch top that is no UTF-8 path.
fn entered(row: &Object) -> Option<(Ended, Ended, PathBuf)> {
    for key in keys(row) {
        assert!(
            MEMBERS.contains(&key),
            "a row member of the reviewed set, not {key}"
        );
    }
    let scratch = Scratch::new("genmc-command");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    assert!(
        top.to_str().is_some(),
        "the scratch top {top:?} is a UTF-8 path"
    );
    let mut denied = Vec::new();
    if let Some(expected) = row.get("expected") {
        let path = top.join("verification/genmc/expected.json");
        if place(&path, expected) {
            denied.push(path);
        }
    }
    if let Some(evidence) = row.get("evidence") {
        let directory = top.join("evidence");
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .expect("the evidence directory is made");
        for (file, spec) in members(evidence).iter() {
            let path = directory.join(name(file.to_str().expect("a file name is UTF-8")));
            if place(&path, spec) {
                denied.push(path);
            }
        }
    }
    if denied.iter().any(|path| fs::File::open(path).is_ok()) {
        return None;
    }
    let args: Vec<OsString> = items(at(row, "args"))
        .iter()
        .map(|arg| OsString::from_vec(with_top(utf8(arg).as_bytes(), &top)))
        .collect();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(&top, &args, &Vec::new(), &mut stdout, &mut stderr);
    let recorded = ended(at(row, "exit"), at(row, "stdout"), at(row, "stderr"), &top);
    Some((
        Ended {
            exit,
            stdout,
            stderr,
        },
        recorded,
        top,
    ))
}

/// `usage_edited` applies the recorded edits to the usage block of `stderr`, the bytes ahead of the
/// first `judge-genmc.py: error: ` prefix that follows a line feed, and replaces that prefix with
/// `judge-genmc: error: `; the words behind it stay as recorded.
fn usage_edited(stderr: &[u8]) -> Vec<u8> {
    let prefix = b"\njudge-genmc.py: error: ";
    let at = stderr
        .windows(prefix.len())
        .position(|window| window == prefix)
        .expect("a usage fault holds the program's error prefix")
        + 1;
    let (block, last) = stderr.split_at(at);
    let mut out = edited(block);
    out.extend_from_slice(b"judge-genmc: error: ");
    out.extend_from_slice(&seven(&last[prefix.len() - 1..]));
    out
}

fn stated(row: &Object, top: &Path) -> Ended {
    let stated = members(at(row, "entry"));
    let ended = ended(
        at(stated, "exit"),
        at(stated, "stdout"),
        at(stated, "stderr"),
        top,
    );
    Ended {
        exit: ended.exit,
        stdout: seven(&ended.stdout),
        stderr: seven(&ended.stderr),
    }
}

pub(crate) fn seven(text: &[u8]) -> Vec<u8> {
    let mut text = text.to_vec();
    for (from, to) in SEVEN {
        text = substituted(&text, from.as_bytes(), to.as_bytes());
    }
    text
}

fn mismatch(row: &Object) -> Option<String> {
    let name = utf8(at(row, "name"));
    let Some((entry, recorded, top)) = entered(row) else {
        eprintln!(
            "{name}: its mode-0 file opens under this process's credentials; the row is skipped"
        );
        return None;
    };
    let line = || with_top(utf8(at(row, "line")).as_bytes(), &top);
    let held = match letter_of(row) {
        None => entry == recorded,
        Some("d") => {
            let usage = usage_edited(&recorded.stderr);
            let prefix = b"judge-genmc: error: ";
            let cut = usage
                .windows(prefix.len())
                .position(|window| window == prefix)
                .expect("the edited usage fault holds the entry's error prefix")
                + prefix.len();
            let name = utf8(at(row, "name"));
            let (_, words) = SERVED
                .iter()
                .find(|(served, _)| *served == name)
                .expect("a served row");
            let mut stderr = usage[..cut].to_vec();
            stderr.extend_from_slice(words.as_bytes());
            entry
                == Ended {
                    exit: 2,
                    stdout: Vec::new(),
                    stderr,
                }
                && entry != recorded
        }
        Some("u") => {
            entry
                == Ended {
                    exit: recorded.exit,
                    stdout: recorded.stdout.clone(),
                    stderr: usage_edited(&recorded.stderr),
                }
        }
        Some("h") => {
            entry
                == Ended {
                    exit: recorded.exit,
                    stdout: edited(&recorded.stdout),
                    stderr: recorded.stderr.clone(),
                }
        }
        Some("t") => {
            recorded.exit == 1
                && recorded.stderr.starts_with(b"Traceback")
                && entry.exit == 1
                && entry.stdout == recorded.stdout
                && entry.stderr == line()
        }
        Some("w" | "o") => {
            let kept = with_top(utf8(at(row, "kept")).as_bytes(), &top);
            entry.exit == recorded.exit
                && entry.stdout == recorded.stdout
                && recorded.stderr.starts_with(&kept)
                && entry.stderr.starts_with(&kept)
                && entry.stderr == line()
        }
        Some("v" | "p") => entry == stated(row, &top) && entry != recorded,
        Some("x") => {
            let stated = stated(row, &top);
            let unescaped = substituted(&recorded.stderr, br"\u0378", "\u{378}".as_bytes());
            let unescaped = if unescaped.starts_with(b"usage: ") {
                usage_edited(&unescaped)
            } else {
                unescaped
            };
            entry == stated
                && entry != recorded
                && (recorded.exit, &recorded.stdout, &unescaped)
                    == (stated.exit, &stated.stdout, &stated.stderr)
        }
        Some(other) => panic!("a stated difference of letter {other}"),
    };
    (!held).then(|| format!("{name}: {entry:?}"))
}

#[test]
fn the_entry_holds_every_recorded_row() {
    let failed: Vec<String> = rows().iter().map(members).filter_map(mismatch).collect();
    assert!(failed.is_empty(), "{} rows fail: {failed:#?}", failed.len());
}

#[test]
fn the_document_names_its_recording_and_each_stated_difference() {
    let head = members(at(&RECORDED, "recorded"));
    assert_eq!(
        utf8(at(head, "commit")),
        "136091d6ae011f3c48818e71899db04ac3ce4228"
    );
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    assert_eq!(utf8(at(head, "locale")), "en_US.UTF-8");
    let scripts = members(at(head, "scripts"));
    for (script, blob) in [
        (
            "scripts/judge-genmc.py",
            "73aa6e1bcc6fd38f194ab46b798737695c099707",
        ),
        (
            "scripts/judge-rc11.py",
            "760007728e15658de02779c576dee08de4b85a9a",
        ),
    ] {
        assert_eq!(utf8(at(scripts, script)), blob, "{script}");
    }
    assert!(utf8(at(head, "command")).contains("--no-replace-objects"));
    let edits: Vec<(&str, &str)> = items(at(head, "edits"))
        .iter()
        .map(|edit| match items(edit) {
            [from, to] => (utf8(from), utf8(to)),
            other => panic!("an edit is two texts, not {other:?}"),
        })
        .collect();
    assert_eq!(edits, EDITS, "the document's edits are the reviewed pair");
    let differs = members(at(head, "differs"));
    let mut names: Vec<&str> = Vec::new();
    for row in rows().iter().map(members) {
        if let Some(letter) = row.get("differs") {
            assert!(differs.get(utf8(letter)).is_some(), "{letter:?}");
        }
        names.push(utf8(at(row, "name")));
    }
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "each row has a name of its own");
    let mut letters = std::collections::BTreeMap::new();
    for row in rows().iter().map(members) {
        let letter = letter_of(row).unwrap_or("-");
        *letters.entry(letter).or_insert(0) += 1;
    }
    let letters: Vec<(&str, usize)> = letters.into_iter().collect();
    assert_eq!(
        (count, letters),
        (
            139,
            vec![
                ("-", 60),
                ("d", 1),
                ("h", 4),
                ("o", 2),
                ("p", 1),
                ("t", 22),
                ("u", 30),
                ("v", 4),
                ("w", 11),
                ("x", 4)
            ]
        ),
        "the rows and their stated differences are the reviewed set"
    );
    for row in rows().iter().map(members) {
        let read = matches!(row.get("differs").map(utf8), Some("w" | "o"));
        if let Some(errno) = errno(&bytes(at(row, "stderr"))).filter(|_| read) {
            let line = utf8(at(row, "line"));
            assert!(
                line.ends_with(&format!("(os error {errno})\n")),
                "{}: the recorded errno {errno} ends the entry's line {line:?}",
                utf8(at(row, "name"))
            );
        }
    }
}

fn errno(stderr: &[u8]) -> Option<&str> {
    let marker = b"[Errno ";
    let at = stderr
        .windows(marker.len())
        .position(|window| window == marker)?
        + marker.len();
    let digits = stderr[at..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    std::str::from_utf8(&stderr[at..at + digits]).ok()
}

pub(super) struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("the stream is closed"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) struct Short;

impl Write for Short {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Ok(0)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `Prefix` takes the first three bytes it is given and then refuses every write.
struct Prefix(Vec<u8>);

impl Write for Prefix {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let room = 3 - self.0.len().min(3);
        if room == 0 {
            return Err(io::Error::other("the stream is closed"));
        }
        let taken = room.min(bytes.len());
        self.0.extend_from_slice(&bytes[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `Unflushed` takes every byte it is given and refuses every flush.
struct Unflushed;

impl Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("the flush failed"))
    }
}

fn declared() -> (Scratch, PathBuf) {
    let scratch = Scratch::new("genmc-command");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let expected = at(row("options-declared"), "expected");
    place(&top.join("verification/genmc/expected.json"), expected);
    (scratch, top)
}

fn arguments(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

#[test]
fn a_failed_or_short_write_to_standard_output_ends_with_120() {
    let (_scratch, top) = declared();
    for words in [&["options"][..], &["cases", "--profile", "pr"], &["-h"]] {
        let mut stderr = Vec::new();
        let exit = command(
            &top,
            &arguments(words),
            &Vec::new(),
            &mut Refusing,
            &mut stderr,
        );
        assert_eq!(exit, 120, "{words:?}");
        assert_eq!(
            stderr, b"judge-genmc: standard output: the stream is closed\n",
            "{words:?}"
        );
        let mut stderr = Vec::new();
        assert_eq!(
            command(
                &top,
                &arguments(words),
                &Vec::new(),
                &mut Short,
                &mut stderr
            ),
            120
        );
        let short = Short
            .write_all(b"x")
            .expect_err("a write that takes no byte fails");
        assert_eq!(
            stderr,
            format!("judge-genmc: standard output: {short}\n").as_bytes(),
            "{words:?}"
        );
        let mut stderr = Vec::new();
        assert_eq!(
            command(
                &top,
                &arguments(words),
                &Vec::new(),
                &mut Unflushed,
                &mut stderr
            ),
            120
        );
        assert_eq!(
            stderr, b"judge-genmc: standard output: the flush failed\n",
            "{words:?}"
        );
        let (mut prefix, mut stderr) = (Prefix(Vec::new()), Vec::new());
        assert_eq!(
            command(
                &top,
                &arguments(words),
                &Vec::new(),
                &mut prefix,
                &mut stderr
            ),
            120
        );
        assert_eq!(prefix.0.len(), 3, "{words:?}");
        assert_eq!(
            stderr, b"judge-genmc: standard output: the stream is closed\n",
            "{words:?}"
        );
    }
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    assert_eq!(
        command(
            &top,
            &arguments(&["options"]),
            &Vec::new(),
            &mut stdout,
            &mut stderr
        ),
        0
    );
    assert!(stderr.is_empty());
    assert_eq!(stdout, bytes(at(row("options-declared"), "stdout")));
}

#[test]
fn a_failed_write_of_a_refusal_ends_with_120() {
    let (_scratch, top) = declared();
    for words in [
        &["cases", "--profile", "nightly"][..],
        &["listing"],
        &["identity"],
        &["judge"],
        &["options", "--verbose"],
    ] {
        let mut stdout = Vec::new();
        assert_eq!(
            command(
                &top,
                &arguments(words),
                &Vec::new(),
                &mut stdout,
                &mut Refusing
            ),
            120,
            "{words:?}"
        );
        assert!(stdout.is_empty(), "{words:?}");
        let mut stdout = Vec::new();
        assert_eq!(
            command(
                &top,
                &arguments(words),
                &Vec::new(),
                &mut stdout,
                &mut Unflushed
            ),
            120,
            "{words:?}"
        );
        assert!(stdout.is_empty(), "{words:?}");
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        assert_eq!(
            command(
                &top,
                &arguments(words),
                &Vec::new(),
                &mut stdout,
                &mut stderr
            ),
            2,
            "{words:?}"
        );
        assert!(!stderr.is_empty(), "{words:?}");
    }
}

#[test]
fn profile_cases_returns_the_sorted_union_of_any_values() {
    let cases = |declaration: &str, profile: &str| {
        let expected = json::parse(declaration).expect("the declaration is JSON");
        let union = profile_cases(&expected, &Value::String(profile.into()))
            .unwrap_or_else(|error| panic!("{declaration}: {error}"));
        repr(&Value::Array(union))
    };
    assert_eq!(cases(r#"{"profiles": {"pr": [1]}}"#, "pr"), "[1]");
    assert_eq!(
        cases(r#"{"profiles": {"pr": [2, 1, 2], "x": [3, 1]}}"#, "x"),
        "[1, 2, 3]"
    );
    assert_eq!(
        cases(r#"{"profiles": {"pr": [2, NaN, 1], "x": []}}"#, "x"),
        "[2, nan, 1]"
    );
}

#[test]
fn judge_refuses_each_usage_fault_in_the_parsers_order() {
    let (_scratch, top) = declared();
    for (words, fault) in [
        (&["judge"][..], "judge needs --profile and --toolchain"),
        (
            &["judge", "--evidence", "/nowhere", "--toolchain", "/nowhere"],
            "judge needs --profile and --toolchain",
        ),
        (
            &[
                "judge",
                "--profile",
                "pr",
                "--evidence",
                "/nowhere",
                "--toolchain=",
            ],
            "judge needs --profile and --toolchain",
        ),
        (
            &["judge", "--profile", "pr", "--toolchain", "/nowhere"],
            "judge needs --evidence",
        ),
    ] {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let exit = command(
            &top,
            &arguments(words),
            &Vec::new(),
            &mut stdout,
            &mut stderr,
        );
        assert_eq!(exit, 2, "{words:?}");
        assert!(stdout.is_empty(), "{words:?}");
        let ending = format!("judge-genmc: error: {fault}\n");
        assert!(stderr.ends_with(ending.as_bytes()), "{words:?}: {stderr:?}");
    }
}

#[cfg(not(target_os = "linux"))]
#[test]
fn judge_derive_and_declared_sources_are_refused_off_linux() {
    let (_scratch, top) = declared();
    let commands: [&[&str]; 3] = [
        &[
            "judge",
            "--profile",
            "pr",
            "--toolchain",
            "/nowhere",
            "--evidence",
            "/nowhere",
        ],
        &[
            "derive",
            "--profile",
            "pr",
            "--evidence",
            "/nowhere",
            "--revision",
            "0",
        ],
        &["declared-sources"],
    ];
    for words in commands {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let exit = command(
            &top,
            &arguments(words),
            &Vec::new(),
            &mut stdout,
            &mut stderr,
        );
        assert_eq!(exit, 2);
        assert!(stdout.is_empty());
        let line = format!(
            "judge-genmc: the command {} is served on Linux alone\n",
            words[0]
        );
        assert_eq!(stderr, line.as_bytes());
    }
}
