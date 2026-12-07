use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::command;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;

/// The largest file a row's `parts` spell, in bytes.
const PARTS_BUDGET: usize = 1 << 20;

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
/// `bytes` requires each part to be a `[text, count]` pair, and panics where a part breaks that form or
/// the expanded parts exceed [`PARTS_BUDGET`] bytes.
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
        }
        other => panic!("a file's content, not {other:?}"),
    }
}

fn name(name: &str) -> &str {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => name,
        _ => panic!("a recorded file name is one component, not {name:?}"),
    }
}

/// `place` requests mode 0700 for each missing parent of `path`, then creates the file, directory or
/// link that `spec` records at `path`, and sets a file's mode through its open handle.
fn place(path: &Path, spec: &Value) {
    let parent = path.parent().expect("a placed file has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .expect("the parents are made");
    if let Value::Object(form) = spec {
        if let Some(target) = form.get("link") {
            symlink(name(utf8(target)), path).expect("the link is made");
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

/// `edited` applies the recorded edits, which rename the program, to `text`.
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
fn entered(row: &Object) -> Option<(Ended, Ended, PathBuf)> {
    let scratch = Scratch::new("genmc-command");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let mut closed = Vec::new();
    if let Some(expected) = row.get("expected") {
        let path = top.join("verification/genmc/expected.json");
        place(&path, expected);
        closed.push((path, expected));
    }
    if let Some(evidence) = row.get("evidence") {
        let directory = top.join("evidence");
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .expect("the evidence directory is made");
        for (file, spec) in members(evidence).iter() {
            let path = directory.join(name(file.to_str().expect("a file name is UTF-8")));
            place(&path, spec);
            closed.push((path, spec));
        }
    }
    let unreadable = |(path, spec): &(PathBuf, &Value)| match spec {
        Value::Object(form) if form.get("mode").is_some_and(|mode| count(mode) == 0) => {
            fs::File::open(path).is_ok()
        }
        _ => false,
    };
    if closed.iter().any(unreadable) {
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
    out.extend_from_slice(&last[prefix.len() - 1..]);
    out
}

fn stated(row: &Object, top: &Path) -> Ended {
    let stated = members(at(row, "entry"));
    ended(
        at(stated, "exit"),
        at(stated, "stdout"),
        at(stated, "stderr"),
        top,
    )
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
    let held = match row.get("differs").map(utf8) {
        None => entry == recorded,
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
        Some("v" | "p" | "x") => entry == stated(row, &top) && entry != recorded,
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
    let mut letters = std::collections::BTreeMap::new();
    for row in rows().iter().map(members) {
        let letter = row.get("differs").map_or("-", utf8);
        *letters.entry(letter).or_insert(0) += 1;
    }
    let letters: Vec<(&str, usize)> = letters.into_iter().collect();
    assert_eq!(
        (count, letters),
        (
            124,
            vec![
                ("-", 59),
                ("h", 3),
                ("o", 1),
                ("p", 1),
                ("t", 20),
                ("u", 23),
                ("v", 4),
                ("w", 11),
                ("x", 2)
            ]
        ),
        "the rows and their stated differences are the reviewed set"
    );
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
