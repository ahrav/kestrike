use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{HELP, command};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;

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
fn bytes(spec: &Value) -> Vec<u8> {
    match spec {
        Value::String(_) => utf8(spec).as_bytes().to_vec(),
        Value::Object(spec) => {
            if let Some(hex) = spec.get("hex") {
                let hex = utf8(hex).as_bytes();
                hex.chunks(2)
                    .map(|pair| {
                        let pair = std::str::from_utf8(pair).expect("hex digits are ASCII");
                        u8::from_str_radix(pair, 16).expect("a pair of hex digits")
                    })
                    .collect()
            } else {
                items(at(spec, "parts"))
                    .iter()
                    .flat_map(|part| {
                        let part = items(part);
                        utf8(&part[0]).repeat(count(&part[1])).into_bytes()
                    })
                    .collect()
            }
        }
        other => panic!("a file's content, not {other:?}"),
    }
}

/// `place` requests mode 0700 for each missing parent of `path`, then creates the file, directory or
/// link that `spec` records at `path`.
fn place(path: &Path, spec: &Value) {
    let parent = path.parent().expect("a placed file has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .expect("the parents are made");
    if let Value::Object(form) = spec {
        if let Some(target) = form.get("link") {
            symlink(utf8(target), path).expect("the link is made");
            return;
        }
        if form.get("directory").is_some() {
            DirBuilder::new()
                .mode(0o700)
                .create(path)
                .expect("the directory is made");
            return;
        }
    }
    let (content, mode) = match spec {
        Value::Object(form) if form.get("mode").is_some() => {
            (bytes(at(form, "text")), count(at(form, "mode")))
        }
        _ => (bytes(spec), 0o600),
    };
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    file.write_all(&content).expect("the file is written");
    let mode = u32::try_from(mode).expect("a mode fits a u32");
    fs::set_permissions(path, Permissions::from_mode(mode)).expect("the mode is set");
}

fn with_top(text: &[u8], top: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.windows(5).position(|window| window == b"{top}") {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(top.as_os_str().as_bytes());
        rest = &rest[at + 5..];
    }
    out.extend_from_slice(rest);
    out
}

/// `edited` applies the recorded edits, which rename the program in the recorded usage and help texts.
fn edited(text: &[u8]) -> Vec<u8> {
    let mut text = String::from_utf8(text.to_vec()).expect("a usage text is UTF-8");
    for edit in items(at(members(at(&RECORDED, "recorded")), "edits")) {
        let pair = items(edit);
        text = text.replace(utf8(&pair[0]), utf8(&pair[1]));
    }
    text.into_bytes()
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
/// arguments, and returns the entry's result beside the recorded one under that top.
fn entered(row: &Object) -> (Ended, Ended, PathBuf) {
    let scratch = Scratch::new("genmc-command");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    if let Some(expected) = row.get("expected") {
        place(&top.join("verification/genmc/expected.json"), expected);
    }
    if let Some(evidence) = row.get("evidence") {
        let directory = top.join("evidence");
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .expect("the evidence directory is made");
        for (name, spec) in members(evidence).iter() {
            place(
                &directory.join(name.to_str().expect("a file name is UTF-8")),
                spec,
            );
        }
    }
    let args: Vec<OsString> = items(at(row, "args"))
        .iter()
        .map(|arg| OsString::from_vec(with_top(utf8(arg).as_bytes(), &top)))
        .collect();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(&top, &args, &Vec::new(), &mut stdout, &mut stderr);
    let recorded = ended(at(row, "exit"), at(row, "stdout"), at(row, "stderr"), &top);
    (
        Ended {
            exit,
            stdout,
            stderr,
        },
        recorded,
        top,
    )
}

fn one_line(stderr: &[u8], kept: &[u8]) -> bool {
    stderr.starts_with(kept)
        && stderr.len() > kept.len() + 1
        && stderr.ends_with(b"\n")
        && stderr.iter().filter(|&&byte| byte == b'\n').count() == 1
}

fn mismatch(row: &Object) -> Option<String> {
    let (entry, recorded, top) = entered(row);
    let held = match row.get("differs").map(utf8) {
        None => entry == recorded,
        Some("u" | "h") => {
            entry
                == Ended {
                    exit: recorded.exit,
                    stdout: edited(&recorded.stdout),
                    stderr: edited(&recorded.stderr),
                }
        }
        Some("t") => {
            recorded.exit == 1
                && recorded.stderr.starts_with(b"Traceback")
                && entry.exit == 1
                && entry.stdout == recorded.stdout
                && one_line(&entry.stderr, b"judge-genmc: ")
        }
        Some("w" | "o") => {
            let kept = utf8(at(row, "kept")).as_bytes();
            let kept = with_top(kept, &top);
            let errno = String::from_utf8_lossy(&recorded.stderr)
                .split_once("[Errno ")
                .and_then(|(_, rest)| rest.split_once(']'))
                .map(|(number, _)| format!("(os error {number})\n"));
            entry.exit == recorded.exit
                && entry.stdout == recorded.stdout
                && recorded.stderr.starts_with(&kept)
                && one_line(&entry.stderr, &kept)
                && errno.is_none_or(|errno| entry.stderr.ends_with(errno.as_bytes()))
        }
        Some("v") => {
            let stated = members(at(row, "entry"));
            let stated = ended(
                at(stated, "exit"),
                at(stated, "stdout"),
                at(stated, "stderr"),
                &top,
            );
            entry == stated && entry != recorded
        }
        Some(other) => panic!("a stated difference of letter {other}"),
    };
    (!held).then(|| format!("{}: {entry:?}", utf8(at(row, "name"))))
}

#[test]
fn the_entry_holds_every_recorded_row() {
    let failed: Vec<String> = rows().iter().map(members).filter_map(mismatch).collect();
    assert!(failed.is_empty(), "{} rows fail: {failed:#?}", failed.len());
}

#[test]
fn the_document_names_its_recording_and_each_stated_difference() {
    let head = members(at(&RECORDED, "recorded"));
    assert_eq!(utf8(at(head, "commit")).len(), 40);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    assert_eq!(utf8(at(head, "locale")), "en_US.UTF-8");
    let scripts = members(at(head, "scripts"));
    for script in ["scripts/judge-genmc.py", "scripts/judge-rc11.py"] {
        assert_eq!(utf8(at(scripts, script)).len(), 40, "{script}");
    }
    assert!(utf8(at(head, "command")).contains("--no-replace-objects"));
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
}

struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("the stream is closed"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Short;

impl Write for Short {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Ok(0)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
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
        assert!(
            stderr.starts_with(b"judge-genmc: standard output: "),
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
fn judge_is_parsed_and_not_served() {
    let (_scratch, top) = declared();
    for words in [
        vec!["judge"],
        vec!["judge", "--evidence", "/nowhere", "--toolchain", "/nowhere"],
    ] {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        assert_eq!(
            command(
                &top,
                &arguments(&words),
                &Vec::new(),
                &mut stdout,
                &mut stderr
            ),
            2
        );
        assert!(stdout.is_empty());
        let line = "judge-genmc: the command judge is not served yet\n";
        assert_eq!(String::from_utf8(stderr).expect("UTF-8"), line);
    }
}

#[test]
fn the_help_is_the_text_the_usage_opens_with() {
    let (_scratch, top) = declared();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    assert_eq!(
        command(
            &top,
            &arguments(&["--help"]),
            &Vec::new(),
            &mut stdout,
            &mut stderr
        ),
        0
    );
    assert_eq!(stdout, HELP.as_bytes());
    assert!(stderr.is_empty());
}
