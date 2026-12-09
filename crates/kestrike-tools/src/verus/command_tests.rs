use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Component, Path};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{ARGUMENTS, EXPECTED, WORDS, command};
use crate::args::Kind;
use crate::environ::Environ;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;
use crate::verus::commits_support::{OBJECTS, blob_at};
use crate::verus::source_names;

/// The largest file a row's `parts` spell, in bytes.
const PARTS_BUDGET: usize = 1 << 20;

/// The commit whose scripts the recorder ran to write the rows.
const RECORDED_AT: &str = "ae046691fcc2cc6f92bfa35e0c4aa0830c8c1bc8";

/// The files the recorder takes from [`RECORDED_AT`], in the order the document's head names them.
const SCRIPTS: [&str; 2] = [CUT, "scripts/judge-rc11.py"];

/// The cases use `CUT`'s presence to require `scripts/judge-rc11.py` and compare the blob of every
/// other script with the document's head.
pub(in crate::verus) const CUT: &str = "scripts/judge-verus.py";

/// The edits from the script's usage and help to the entry's, applied in order: the indent of the
/// usage block's continuation lines, then the program's name.
const EDITS: [(&str, &str); 2] = [
    ("\n                      ", "\n                   "),
    ("judge-verus.py", "judge-verus"),
];

const UNREADABLE: &str = "judge-verus: unreadable {top}/verification/verus/expected.json: ";

/// The words the `entry` members of the recorded rows name in a usage block and a word's refusal, which
/// `stated` replaces with the entry's current [`WORDS`].
const ANNOTATED: [&str; 3] = ["command", "identity", "reconcile"];
const INVENTORY_UNREADABLE: &str =
    "judge-verus: unreadable {top}/verification/verus/inventory.json: ";
const RECURSION: &[u8] =
    b"RecursionError: maximum recursion depth exceeded while decoding a JSON array \
                           from a unicode string\n";
const CHOICE_FAULT: &[u8] = b"argument command: invalid choice: ";

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(in crate::verus) fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

pub(in crate::verus) fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

pub(in crate::verus) fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

pub(in crate::verus) fn utf8(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

pub(in crate::verus) fn count(value: &Value) -> usize {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count fits a usize"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn head() -> &'static Object {
    members(at(&RECORDED, "recorded"))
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

fn hex(digits: &[u8]) -> Result<Vec<u8>, String> {
    if !digits.len().is_multiple_of(2)
        || !digits
            .iter()
            .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(format!(
            "a hex spec is pairs of lowercase hex digits, not {digits:?}"
        ));
    }
    Ok(digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let pair = std::str::from_utf8(pair).expect("hex digits are ASCII");
            u8::from_str_radix(pair, 16).expect("a pair of hex digits")
        })
        .collect())
}

fn parts(parts: &Value) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for part in items(parts) {
        let [Value::String(text), Value::Integer(times)] = items(part) else {
            return Err(format!("a part is a text and a count, not {part:?}"));
        };
        let text = text.to_str().ok_or("a part's text is UTF-8")?;
        let times: usize = times
            .to_string()
            .parse()
            .map_err(|_| "a part's count fits a usize")?;
        text.len()
            .checked_mul(times)
            .and_then(|size| size.checked_add(out.len()))
            .filter(|&total| total <= PARTS_BUDGET)
            .ok_or(format!("the parts fit {PARTS_BUDGET} bytes"))?;
        out.extend_from_slice(text.repeat(times).as_bytes());
    }
    Ok(out)
}

/// `spec_bytes` returns the bytes of a recorded file or stream. It encodes a text as UTF-8, and reads
/// an object of one member: `hex`, an even count of lowercase hexadecimal digits, or `parts`, each a
/// `[text, count]` pair whose text it repeats count times, at most [`PARTS_BUDGET`] bytes in all. Every
/// other spec is an error.
fn spec_bytes(spec: &Value) -> Result<Vec<u8>, String> {
    let Value::Object(spec) = spec else {
        return match spec {
            Value::String(text) => Ok(text.to_str().ok_or("a text is UTF-8")?.as_bytes().to_vec()),
            other => Err(format!("a file's content, not {other:?}")),
        };
    };
    let form: Vec<&(Text, Value)> = spec.iter().collect();
    match form.as_slice() {
        [(key, Value::String(digits))] if *key == "hex" => {
            hex(digits.to_str().ok_or("hex is ASCII")?.as_bytes())
        }
        [(key, value)] if *key == "parts" => parts(value),
        _ => Err(format!("a spec holds hex or parts alone, not {spec:?}")),
    }
}

pub(in crate::verus) fn bytes(spec: &Value) -> Vec<u8> {
    spec_bytes(spec).unwrap_or_else(|error| panic!("{error}"))
}

fn name(name: &str) -> &str {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => name,
        _ => panic!("a recorded file name is one component, not {name:?}"),
    }
}

/// `place` decodes `spec` ahead of every write, so a malformed spec creates no file. An object whose
/// one member is `link` names a target of one component; every other spec is a file's content. `place`
/// then requests mode 0700 for each missing parent of `path` and creates the link at `path`, or else a
/// new file with the mode 0600 requested and that content.
fn place(path: &Path, spec: &Value) {
    let link = match spec {
        Value::Object(form) => match form.iter().collect::<Vec<_>>().as_slice() {
            [(key, target)] if *key == "link" => Some(name(utf8(target))),
            _ => None,
        },
        _ => None,
    };
    let content = link.is_none().then(|| bytes(spec));
    let parent = path.parent().expect("a placed file has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .expect("the parents are made");
    if let Some(target) = link {
        symlink(target, path).expect("the link is made");
        return;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    file.write_all(&content.unwrap_or_default())
        .expect("the file is written");
}

fn with_top(text: &[u8], top: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.windows(5).position(|window| window == b"{top}") {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(top);
        rest = &rest[at + 5..];
    }
    out.extend_from_slice(rest);
    out
}

fn raw(top: &Path) -> &[u8] {
    top.as_os_str().as_bytes()
}

/// `shown` spells `top` as the entry's diagnostics write a path, with U+FFFD for a byte outside UTF-8.
fn shown(top: &Path) -> Vec<u8> {
    top.display().to_string().into_bytes()
}

fn usage_choices(words: &[&str]) -> String {
    format!("{{{}}}", words.join(","))
}

fn refusal_choices(words: &[&str]) -> String {
    let quoted: Vec<String> = words.iter().map(|word| Text::from(*word).repr()).collect();
    format!("(choose from {})", quoted.join(", "))
}

fn recorded_choices() -> Vec<&'static str> {
    items(at(head(), "choices")).iter().map(utf8).collect()
}

/// `edited` applies [`EDITS`] to `text`, then puts the entry's [`WORDS`] in place of the script's
/// recorded choices between braces.
fn edited(text: &[u8]) -> Vec<u8> {
    let mut text = String::from_utf8(text.to_vec()).expect("a usage text is UTF-8");
    for (from, to) in EDITS {
        text = text.replace(from, to);
    }
    text.replace(&usage_choices(&recorded_choices()), &usage_choices(&WORDS))
        .into_bytes()
}

/// `usage_fault` splits `stderr` at the first `judge-verus.py: error: ` prefix that follows a line
/// feed into the usage block ahead of the prefix and the reason behind it.
fn usage_fault(stderr: &[u8]) -> Option<(&[u8], &[u8])> {
    let prefix = b"\njudge-verus.py: error: ";
    let at = stderr
        .windows(prefix.len())
        .position(|window| window == prefix)?;
    Some((&stderr[..=at], &stderr[at + prefix.len()..]))
}

fn chose(stderr: &[u8]) -> bool {
    usage_fault(stderr).is_some_and(|(_, reason)| reason.starts_with(CHOICE_FAULT))
}

fn usage_edited(stderr: &[u8]) -> Vec<u8> {
    let (block, reason) =
        usage_fault(stderr).expect("a usage fault holds the program's error prefix");
    let mut out = edited(block);
    out.extend_from_slice(b"judge-verus: error: ");
    let recorded = format!("{}\n", refusal_choices(&recorded_choices()));
    match reason.strip_suffix(recorded.as_bytes()) {
        Some(word) if reason.starts_with(CHOICE_FAULT) => {
            out.extend_from_slice(word);
            out.extend_from_slice(format!("{}\n", refusal_choices(&WORDS)).as_bytes());
        }
        _ => out.extend_from_slice(reason),
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Ended {
    exit: u8,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn ended(exit: &Value, stdout: &Value, stderr: &Value, top: &[u8]) -> Ended {
    Ended {
        exit: u8::try_from(count(exit)).expect("an exit fits a u8"),
        stdout: with_top(&bytes(stdout), top),
        stderr: with_top(&bytes(stderr), top),
    }
}

fn arguments(row: &Object, top: &Path) -> Vec<OsString> {
    items(at(row, "args"))
        .iter()
        .map(|arg| OsString::from_vec(with_top(utf8(arg).as_bytes(), raw(top))))
        .collect()
}

/// `placed` writes the row's declaration and the files beside it into a new scratch top.
fn placed(row: &Object) -> Scratch {
    let scratch = Scratch::new("verus-command");
    let top = &scratch.0;
    let directory = top.join(EXPECTED).parent().expect("a parent").to_owned();
    if let Some(beside) = row.get("beside") {
        for (file, spec) in members(beside).iter() {
            let file = name(file.to_str().expect("a file name is UTF-8"));
            place(&directory.join(file), spec);
        }
    }
    if let Some(expected) = row.get("expected") {
        place(&top.join(EXPECTED), expected);
    }
    scratch
}

/// `entered` calls the entry on the row's arguments with an empty environment in the top of
/// [`placed`], and returns the entry's result beside the recorded one under that top. Dropping the
/// returned [`Scratch`] removes the top.
fn entered(row: &Object) -> (Ended, Ended, Scratch) {
    let scratch = placed(row);
    let top = &scratch.0;
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(
        top,
        &arguments(row, top),
        &Environ::new(),
        &mut stdout,
        &mut stderr,
    );
    let recorded = ended(
        at(row, "exit"),
        at(row, "stdout"),
        at(row, "stderr"),
        raw(top),
    );
    let entry = Ended {
        exit,
        stdout,
        stderr,
    };
    (entry, recorded, scratch)
}

fn stated(row: &Object, top: &Path) -> Ended {
    let stated = members(at(row, "entry"));
    let mut ended = ended(
        at(stated, "exit"),
        at(stated, "stdout"),
        at(stated, "stderr"),
        &shown(top),
    );
    let stderr = String::from_utf8(ended.stderr).expect("a stated stream is UTF-8");
    ended.stderr = stderr
        .replace(&usage_choices(&ANNOTATED), &usage_choices(&WORDS))
        .replace(&refusal_choices(&ANNOTATED), &refusal_choices(&WORDS))
        .into_bytes();
    ended
}

fn traceback(ended: &Ended, last: &[u8]) -> bool {
    ended.exit == 1
        && ended.stdout.is_empty()
        && ended
            .stderr
            .starts_with(b"Traceback (most recent call last):\n")
        && ended.stderr.ends_with(last)
}

/// `levels` reads `N` from a row named `declaration-nested-N-levels` followed by `suffix`, where `N`
/// lies in the band 994 to 1,000 that the guide states for Python 3.9.25.
fn levels(name: &str, suffix: &str) -> Option<usize> {
    let levels: usize = name
        .strip_prefix("declaration-nested-")?
        .strip_suffix(suffix)?
        .strip_suffix("-levels")?
        .parse()
        .ok()?;
    (994..=1000).contains(&levels).then_some(levels)
}

fn nested_level(name: &str) -> Option<usize> {
    name.strip_prefix("declaration-nested-")?
        .strip_suffix("-levels")?
        .parse()
        .ok()
}

fn spells_nested(row: &Object, levels: usize) -> bool {
    spells(
        row,
        &[None, Some(("[", levels - 1)), Some(("]", levels - 1)), None],
    )
}

fn part(part: &Value, text: &str, times: usize) -> bool {
    matches!(items(part), [Value::String(spelled), Value::Integer(_)] if *spelled == text)
        && count(&items(part)[1]) == times
}

/// `spells` holds where the row's declaration is `parts` of exactly the shape `shape` names.
fn spells(row: &Object, shape: &[Option<(&str, usize)>]) -> bool {
    let Some(Value::Object(expected)) = row.get("expected") else {
        return false;
    };
    let Some(Value::Array(parts)) = expected.get("parts") else {
        return false;
    };
    parts.len() == shape.len()
        && parts
            .iter()
            .zip(shape)
            .all(|(spelled, shape)| shape.is_none_or(|(text, times)| part(spelled, text, times)))
}

fn line(row: &Object, top: &Path) -> Vec<u8> {
    with_top(utf8(at(row, "line")).as_bytes(), &shown(top))
}

fn refusal_line(entry: &Ended, row: &Object, top: &Path) -> bool {
    let (line, kept) = (line(row, top), utf8(at(row, "kept")));
    [UNREADABLE, INVENTORY_UNREADABLE].contains(&kept)
        && line.starts_with(&with_top(kept.as_bytes(), &shown(top)))
        && *entry
            == Ended {
                exit: 2,
                stdout: Vec::new(),
                stderr: line,
            }
}

fn usage_held(letter: &str, entry: &Ended, recorded: &Ended) -> bool {
    recorded.exit == 2
        && recorded.stdout.is_empty()
        && recorded.stderr.starts_with(b"usage: judge-verus.py ")
        && usage_fault(&recorded.stderr).is_some()
        && chose(&recorded.stderr) == (letter == "c")
        && *entry
            == Ended {
                exit: 2,
                stdout: Vec::new(),
                stderr: usage_edited(&recorded.stderr),
            }
}

fn help_held(entry: &Ended, recorded: &Ended) -> bool {
    recorded.exit == 0
        && recorded.stderr.is_empty()
        && recorded.stdout.starts_with(b"usage: judge-verus.py ")
        && recorded
            .stdout
            .windows(23)
            .any(|window| window == b"\npositional arguments:\n")
        && *entry
            == Ended {
                exit: 0,
                stdout: edited(&recorded.stdout),
                stderr: Vec::new(),
            }
}

/// `word_refusal` is the entry's last line for a word outside [`WORDS`].
fn word_refusal(word: &str) -> String {
    format!(
        "judge-verus: error: argument command: invalid choice: {} {}\n",
        Text::from(word).repr(),
        refusal_choices(&WORDS)
    )
}

/// `unassigned_held` derives the entry's result from the recorded one: the usage edits for an argument
/// row, then U+0378 in place of the one `\u0378` escape.
fn unassigned_held(row: &Object, entry: &Ended, recorded: &Ended, top: &Path) -> bool {
    let derived = if utf8(at(row, "name")).starts_with("arguments-") {
        usage_edited(&recorded.stderr)
    } else {
        recorded.stderr.clone()
    };
    let escape = b"\\u0378";
    let Some(at) = derived.windows(6).position(|window| window == escape) else {
        return false;
    };
    let once = derived.windows(6).filter(|window| window == escape).count() == 1;
    let mut expected = derived[..at].to_vec();
    expected.extend_from_slice("\u{378}".as_bytes());
    expected.extend_from_slice(&derived[at + 6..]);
    recorded.exit == 2
        && recorded.stdout.is_empty()
        && once
        && *entry
            == Ended {
                exit: 2,
                stdout: Vec::new(),
                stderr: expected,
            }
        && *entry == stated(row, top)
}

/// `mismatch` returns the row's name and the entry's result where the entry departs from the recorded
/// result beyond the row's stated difference, or where the recorded result is not of the kind the
/// row's letter states, and `None` where the row holds.
fn mismatch(row: &Object) -> Option<String> {
    let name = utf8(at(row, "name"));
    let (entry, recorded, scratch) = entered(row);
    let top = &scratch.0;
    let held = match row.get("differs").map(utf8) {
        None => entry == recorded,
        Some(letter @ ("u" | "c")) => usage_held(letter, &entry, &recorded),
        Some("h") => help_held(&entry, &recorded),
        Some("t") => {
            nested_level(name)
                .is_none_or(|levels| (994..=1001).contains(&levels) && spells_nested(row, levels))
                && traceback(&recorded, RECURSION)
                && entry
                    == Ended {
                        exit: 1,
                        stdout: Vec::new(),
                        stderr: line(row, top),
                    }
        }
        Some("w") => {
            recorded.exit == 2
                && recorded.stdout.is_empty()
                && recorded
                    .stderr
                    .starts_with(&with_top(utf8(at(row, "kept")).as_bytes(), raw(top)))
                && refusal_line(&entry, row, top)
        }
        Some("n") => {
            levels(name, "-unclosed").is_some_and(|levels| spells(row, &[Some(("[", levels))]))
                && traceback(&recorded, RECURSION)
                && refusal_line(&entry, row, top)
        }
        Some("s") => usage_held("u", &entry, &recorded),
        Some("b") => {
            nested_level(name)
                .is_some_and(|levels| (257..=993).contains(&levels) && spells_nested(row, levels))
                && recorded
                    == Ended {
                        exit: 0,
                        stdout: bytes(at(self::row("declaration-admitted"), "stdout")),
                        stderr: Vec::new(),
                    }
                && entry == stated(row, top)
                && entry.exit == 1
                && entry.stdout.is_empty()
        }
        Some("p") => {
            traceback(&recorded, b"IndexError: string index out of range\n")
                && entry == stated(row, top)
                && entry.exit == 2
                && entry.stdout.is_empty()
        }
        Some("r") => unassigned_held(row, &entry, &recorded, top),
        Some(other) => panic!("a stated difference of letter {other}"),
    };
    (!held).then(|| format!("{name}: {entry:?}"))
}

#[test]
fn the_entry_holds_every_recorded_row() {
    let failed: Vec<String> = rows().iter().map(members).filter_map(mismatch).collect();
    assert!(failed.is_empty(), "{} rows fail: {failed:#?}", failed.len());
}

fn text(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn integer(integer: usize) -> Value {
    Value::Integer(Integer::from(integer))
}

fn altered(name: &str, changes: Vec<(&str, Value)>) -> Object {
    let mut row = row(name).clone();
    for (key, value) in changes {
        row.insert(key, value);
    }
    row
}

/// `bracketed` is the declaration of the row `name` with `levels - 1` brackets in each bracket part.
fn bracketed(name: &str, levels: usize) -> Value {
    let mut expected = members(at(row(name), "expected")).clone();
    let parts: Vec<Value> = items(at(&expected, "parts"))
        .iter()
        .map(|part| match items(part) {
            [Value::String(bracket), _] if *bracket == "[" || *bracket == "]" => {
                Value::Array(vec![part_text(part), integer(levels - 1)])
            }
            _ => part.clone(),
        })
        .collect();
    expected.insert("parts", Value::Array(parts));
    Value::Object(expected)
}

fn part_text(part: &Value) -> Value {
    items(part)[0].clone()
}

fn stderr_with(name: &str, from: &str, to: &str) -> Value {
    text(&utf8(at(row(name), "stderr")).replacen(from, to, 1))
}

#[test]
fn a_row_altered_beyond_its_letter_fails() {
    let nested = "declaration-nested-994-levels";
    let unassigned = "declaration-command-runs-an-unassigned-code-point";
    let parser = "arguments-help-with-an-empty-attached-value";
    let copies = [
        altered(nested, vec![("exit", integer(2))]),
        altered(nested, vec![("expected", bracketed(nested, 993))]),
        altered(
            nested,
            vec![
                ("name", text("declaration-nested-993-levels")),
                ("expected", bracketed(nested, 993)),
            ],
        ),
        altered(
            "declaration-nested-993-levels",
            vec![
                ("differs", text("t")),
                ("line", at(row(nested), "line").clone()),
            ],
        ),
        altered(
            "declaration-nested-994-levels-unclosed",
            vec![(
                "expected",
                json::parse(r#"{"parts": [["[", 993]]}"#).expect("JSON"),
            )],
        ),
        altered("arguments-word-identity", vec![("exit", integer(1))]),
        altered(
            "arguments-word-reconcile",
            vec![(
                "stderr",
                stderr_with(
                    "arguments-word-reconcile",
                    "unreadable {top}/verification/verus/inventory.json",
                    "unreadable {top}/verification/verus/expected.json",
                ),
            )],
        ),
        altered("arguments-no-word", vec![("differs", text("c"))]),
        altered("arguments-unknown-word", vec![("differs", text("u"))]),
        altered(parser, vec![("stderr", text("usage: x\n"))]),
        altered(
            unassigned,
            vec![("stderr", stderr_with(unassigned, "\\u0378", "x"))],
        ),
        altered(
            unassigned,
            vec![("stderr", stderr_with(unassigned, "declared", "Declared"))],
        ),
        altered("arguments-unassigned-word", vec![("stdout", text("x"))]),
        altered("arguments-help", vec![("exit", integer(2))]),
        altered("declaration-a-list", vec![("differs", text("h"))]),
        altered("declaration-admitted", vec![("differs", text("h"))]),
        altered(
            "declaration-nested-past-limits",
            vec![(
                "stderr",
                text("Traceback (most recent call last):\nMemoryError\n"),
            )],
        ),
        altered("declaration-absent", vec![("kept", text(""))]),
        altered(
            "declaration-absent",
            vec![(
                "stderr",
                text("judge-verus: the declaration must be a JSON object\n"),
            )],
        ),
    ];
    for copy in copies {
        let name = utf8(at(&copy, "name")).to_owned();
        assert!(mismatch(&copy).is_some(), "{name}: {copy:?}");
    }
}

#[test]
fn a_spec_outside_its_form_is_refused() {
    let spec = |text: &str| json::parse(text).expect("JSON");
    assert_eq!(
        spec_bytes(&spec(r#"{"hex": "ff0a"}"#)),
        Ok(vec![0xff, 0x0a])
    );
    for refused in [
        r#"{"hex": "ffa"}"#,
        r#"{"hex": "+f"}"#,
        r#"{"hex": "FF"}"#,
        r#"{"hex": "ff", "parts": [["x", 1]]}"#,
        r#"{"parts": [["x", 1]], "other": 1}"#,
        r#"{"parts": [["x"]]}"#,
        r#"{"link": "a.json"}"#,
        r#"{}"#,
        r#"7"#,
    ] {
        assert!(spec_bytes(&spec(refused)).is_err(), "{refused}");
    }
    let scratch = Scratch::new("verus-command");
    let path = scratch.0.join("made/declaration.json");
    let link = spec(r#"{"link": "a.json", "hex": "ff"}"#);
    assert!(std::panic::catch_unwind(|| place(&path, &link)).is_err());
    assert!(!scratch.0.join("made").exists());
}

/// `refused_alike` requires each named row to carry no stated difference, the script to end with exit
/// 2, an empty standard output and a standard error that starts with `judge-verus: the declar` and
/// holds one line feed, and the entry to end with the same exit and the same bytes on both streams.
fn refused_alike(names: &[&str]) {
    for name in names {
        let row = row(name);
        assert!(row.get("differs").is_none(), "{name}");
        let (entry, recorded, _scratch) = entered(row);
        assert_eq!(recorded.exit, 2, "{name}");
        assert!(recorded.stdout.is_empty(), "{name}");
        assert!(
            recorded.stderr.starts_with(b"judge-verus: the declar"),
            "{name}"
        );
        assert_eq!(
            recorded
                .stderr
                .iter()
                .filter(|&&byte| byte == b'\n')
                .count(),
            1,
            "{name}"
        );
        assert_eq!(entry, recorded, "{name}");
    }
}

fn held(names: &[&str]) {
    let failed: Vec<String> = names
        .iter()
        .filter_map(|name| mismatch(row(name)))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn the_word_help_and_the_faults_end_the_parse_in_the_order_given() {
    held(&[
        "arguments-unknown-word-ahead-of-a-fault",
        "arguments-unknown-word-ahead-of-help",
        "arguments-help-ahead-of-an-unknown-word",
        "arguments-ambiguous-option-behind-an-unknown-word",
        "arguments-help-prefix-ahead-of-two-values",
        "arguments-short-help-ahead-of-two-values",
        "arguments-option-taking-an-option-ahead-of-an-unknown-word",
        "arguments-unknown-option-ahead-of-an-unknown-word-and-help",
        "arguments-attached-value-ahead-of-an-unknown-word-and-help",
        "arguments-value-ahead-of-an-unknown-word-and-help",
        "arguments-extra-word-naming-the-program",
        "arguments-extra-word-naming-the-choices",
        "arguments-extra-word-naming-the-choice-fault",
        "arguments-unknown-word-naming-the-program",
        "arguments-option-taking-an-option-and-a-value-ahead-of-an-unknown-word",
        "arguments-option-taking-an-unknown-option-ahead-of-an-unknown-word",
        "arguments-unknown-word-ahead-of-help-and-an-ambiguous-literal",
        "arguments-option-spelled-behind-the-end-ahead-of-an-unknown-word",
        "arguments-unknown-word-and-an-extra-word-behind-the-end",
    ]);
}

/// Each row omits `expected`, and the recorded result is the parse's help, usage fault or unknown word.
#[test]
fn the_parse_outcome_stands_over_an_absent_declaration() {
    let names = [
        "arguments-help-without-a-declaration",
        "arguments-no-word-without-a-declaration",
        "arguments-unknown-word-without-a-declaration",
        "arguments-unknown-option-without-a-declaration",
    ];
    for name in names {
        assert!(row(name).get("expected").is_none(), "{name}");
    }
    held(&names);
}

/// The script ends `-h=` with a traceback and exit 1, where the entry refuses it as a usage fault with
/// exit 2; `--help=` is a usage fault on both sides. The script's refusals write U+0378, which Unicode
/// 13.0 leaves unassigned, as `\u0378`, and the entry writes that code point as it is.
#[test]
fn the_parser_and_the_unassigned_code_point_differ_as_stated() {
    let rows = [
        ("arguments-help-with-an-empty-attached-value", Some("p")),
        (
            "arguments-help-with-an-empty-attached-value-behind-word",
            Some("p"),
        ),
        (
            "arguments-long-help-with-an-empty-attached-value",
            Some("u"),
        ),
        ("arguments-unassigned-word", Some("r")),
        (
            "declaration-command-runs-an-unassigned-code-point",
            Some("r"),
        ),
    ];
    for (name, letter) in rows {
        assert_eq!(row(name).get("differs").map(utf8), letter, "{name}");
    }
    held(&rows.map(|(name, _)| name));
}

#[test]
fn a_declaration_that_is_no_object_is_refused() {
    refused_alike(&[
        "declaration-a-list",
        "arguments-unread-options-on-a-refused-declaration",
    ]);
}

/// The row `declaration-pins-ahead-of-the-command` breaks the pins and the command, and its refusal
/// names the pins.
#[test]
fn the_pins_must_be_strings() {
    refused_alike(&[
        "declaration-verus-null",
        "declaration-verus-absent",
        "declaration-verus-pin-null",
        "declaration-verus-pin-version-null",
        "declaration-verus-pin-commit-null",
        "declaration-verus-pin-toolchain-null",
        "declaration-verus-pin-platform-null",
        "declaration-verus-pin-z3-null",
        "declaration-verus-pin-absent",
        "declaration-verus-pin-a-number",
        "declaration-pins-ahead-of-the-command",
    ]);
}

#[test]
fn the_command_must_be_a_list_of_strings_that_holds_no_cheating() {
    refused_alike(&[
        "declaration-command-null",
        "declaration-command-absent",
        "declaration-command-a-text",
        "declaration-command-a-number-member",
        "declaration-command-without-no-cheating",
        "declaration-no-cheating-ahead-of-the-first-argument",
    ]);
}

#[test]
fn the_command_must_run_verus() {
    refused_alike(&[
        "declaration-command-runs-empty",
        "declaration-command-runs-a-path",
        "declaration-command-runs-an-assignment",
        "declaration-first-argument-ahead-of-a-nul",
    ]);
}

/// `declaration-utf8-fault-ahead-of-a-nul` holds an argument outside UTF-8 ahead of one that holds a
/// NUL, so its reason names the first: the two rules run on each argument in turn.
#[test]
fn each_argument_must_hold_no_nul_or_line_break_and_then_be_utf8() {
    refused_alike(&[
        "declaration-command-argument-holds-nul",
        "declaration-command-argument-holds-line-feed",
        "declaration-command-argument-holds-return",
        "declaration-command-argument-holds-vertical-tab",
        "declaration-command-argument-holds-next-line",
        "declaration-command-argument-holds-line-separator",
        "declaration-command-argument-lone-high-surrogate",
        "declaration-command-argument-lone-low-surrogate",
        "declaration-utf8-fault-ahead-of-a-nul",
        "declaration-nul-ahead-of-utf8-in-one-argument",
        "declaration-unlisted-option-ahead-of-a-nul",
    ]);
}

/// `declaration-operand-ahead-of-an-unlisted-option` names a wrong operand ahead of an unlisted option
/// and is refused for the option: the operand rule runs after every option is read.
#[test]
fn each_option_must_be_listed_and_take_its_value() {
    refused_alike(&[
        "declaration-command-unlisted-verify-module",
        "declaration-command-unlisted-verify-module-attached",
        "declaration-command-unlisted-verify-only-module",
        "declaration-command-unlisted-verify-only-module-attached",
        "declaration-command-unlisted-verify-root",
        "declaration-command-unlisted-verify-function",
        "declaration-command-unlisted-verify-function-attached",
        "declaration-command-unlisted-no-verify",
        "declaration-command-unlisted-no-lifetime",
        "declaration-command-unlisted-no-trait-conflicts",
        "declaration-command-unlisted-option-ahead-of-no-cheating",
        "declaration-command-value-is-no-cheating",
        "declaration-command-value-is-a-short-option",
        "declaration-command-option-without-value",
        "declaration-command-flag-with-value",
        "declaration-command-double-dash",
        "declaration-command-short-option",
        "declaration-unlisted-option-ahead-of-the-operand",
        "declaration-operand-ahead-of-an-unlisted-option",
    ]);
}

#[test]
fn the_one_operand_must_be_the_package_root() {
    refused_alike(&[
        "declaration-command-operand-main",
        "declaration-command-second-operand",
        "declaration-command-extra-operand",
        "declaration-command-no-operand",
        "declaration-command-root-twice",
        "declaration-operand-ahead-of-the-tests",
    ]);
}

#[test]
fn the_tests_must_be_an_object() {
    refused_alike(&[
        "declaration-tests-null",
        "declaration-tests-absent",
        "declaration-tests-a-list",
        "declaration-tests-a-text",
        "declaration-tests-ahead-of-the-sources",
    ]);
}

#[test]
fn the_sources_must_be_a_list_of_paths() {
    refused_alike(&[
        "declaration-sources-null",
        "declaration-sources-a-number-member",
        "declaration-sources-name-with-nul",
        "declaration-sources-ahead-of-the-count",
    ]);
}

/// A repeated key takes its last value, so the row `declaration-repeated-key-last-refused` with its
/// `verified` of 0 behind 243 is refused.
#[test]
fn the_verified_count_must_be_a_positive_integer() {
    refused_alike(&[
        "declaration-verified-a-text",
        "declaration-verified-absent",
        "declaration-verified-null",
        "declaration-verified-negative",
        "declaration-verified-true",
        "declaration-verified-zero",
        "declaration-verified-a-float",
        "declaration-repeated-key-last-refused",
    ]);
}

/// The non-ASCII row's standard output carries the UTF-8 bytes of its argument, the link row reads the
/// file its link names, the repeated-key row's final `verified` value, 243, overrides its 0, and an
/// attached value holds a second `=` or opens with `-`.
#[test]
fn an_admitted_declaration_prints_its_command_one_argument_to_a_line() {
    for name in [
        "declaration-admitted",
        "declaration-admitted-non-ascii-value",
        "declaration-admitted-attached-value-holding-an-equals-sign",
        "declaration-admitted-attached-value-opening-with-a-dash",
        "declaration-admitted-other-spellings-and-an-empty-value",
        "declaration-verified-4300-digits",
        "declaration-repeated-key-last-admitted",
        "declaration-a-link",
        "arguments-unread-options",
        "declaration-verified-one",
        "declaration-minimal-admitted",
    ] {
        let row = row(name);
        assert!(row.get("differs").is_none(), "{name}");
        let (entry, recorded, _scratch) = entered(row);
        assert_eq!(recorded.exit, 0, "{name}");
        assert!(recorded.stderr.is_empty(), "{name}");
        assert!(recorded.stdout.starts_with(b"verus\n"), "{name}");
        assert!(recorded.stdout.ends_with(b"\nsrc/lib.rs\n"), "{name}");
        assert_eq!(entry, recorded, "{name}");
    }
    let spelled = bytes(at(
        row("declaration-admitted-other-spellings-and-an-empty-value"),
        "stdout",
    ));
    assert!(
        spelled.windows(9).any(|window| window == b"\n--emit\n\n"),
        "the empty value stands on a line of its own"
    );
}

fn unreadable_head(top: &Path) -> Vec<u8> {
    let mut head = b"judge-verus: unreadable ".to_vec();
    head.extend_from_slice(&shown(&top.join(EXPECTED)));
    head.extend_from_slice(b": ");
    head
}

/// An absent, empty, non-UTF-8 or non-JSON declaration, one whose integer holds 4,301 digits, and a run
/// of 993 opening brackets end with exit 2 and write one line to standard error that begins
/// `judge-verus: unreadable <path>: `.
#[test]
fn an_unreadable_declaration_ends_with_one_line() {
    for name in [
        "declaration-absent",
        "declaration-empty",
        "declaration-no-utf8",
        "declaration-no-json",
        "declaration-byte-order-mark",
        "declaration-a-dangling-link",
        "declaration-verified-4301-digits",
        "declaration-nested-993-levels-unclosed",
    ] {
        let row = row(name);
        assert_eq!(row.get("differs").map(utf8), Some("w"), "{name}");
        let (entry, recorded, scratch) = entered(row);
        assert_eq!((recorded.exit, entry.exit), (2, 2), "{name}");
        assert!(entry.stdout.is_empty(), "{name}");
        assert!(
            entry.stderr.starts_with(&unreadable_head(&scratch.0)),
            "{name}"
        );
        assert_eq!(
            entry.stderr.iter().filter(|&&byte| byte == b'\n').count(),
            1
        );
        assert!(entry.stderr.ends_with(b"\n"), "{name}");
    }
    held(&["declaration-nested-993-levels-unclosed"]);
}

#[test]
fn a_top_outside_utf8_reads_as_the_replacement_character() {
    let scratch = Scratch::new("verus-command");
    let top = scratch.0.join(OsString::from_vec(b"top-\xff".to_vec()));
    DirBuilder::new()
        .mode(0o700)
        .create(&top)
        .expect("the top is made");
    let mut shown_head = unreadable_head(&top);
    assert!(String::from_utf8_lossy(&shown_head).contains("top-\u{fffd}/"));
    shown_head.truncate(shown_head.len() - 2);
    for (declaration, words) in [
        (None, ": No such file or directory (os error 2)\n"),
        (Some("not json\n"), ": expected a value at byte 0\n"),
    ] {
        if let Some(declaration) = declaration {
            place(&top.join(EXPECTED), &text(declaration));
        }
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let exit = command(
            &top,
            &words_of(&["command"]),
            &Environ::new(),
            &mut stdout,
            &mut stderr,
        );
        let mut line = shown_head.clone();
        line.extend_from_slice(words.as_bytes());
        assert_eq!((exit, stdout, stderr), (2, Vec::new(), line), "{words}");
    }
}

/// The script ends a run of 994 or 1,000 opening brackets with a traceback and exit 1, where the entry
/// reads the run to its end and refuses it as unreadable with exit 2.
#[test]
fn an_unclosed_declaration_in_the_nesting_band_differs_as_stated() {
    let names = [
        "declaration-nested-994-levels-unclosed",
        "declaration-nested-1000-levels-unclosed",
    ];
    for name in names {
        assert_eq!(row(name).get("differs").map(utf8), Some("n"), "{name}");
    }
    held(&names);
}

/// For a word outside [`WORDS`], the entry prints its usage followed by
/// `argument command: invalid choice: ` with the word and the entry's [`WORDS`], exit 2.
#[test]
fn a_word_outside_the_list_is_refused_with_the_words_the_entry_holds() {
    for (name, word) in [
        ("arguments-unknown-word", "listing"),
        ("arguments-unknown-word-ahead-of-a-fault", "listing"),
    ] {
        let (entry, _recorded, _scratch) = entered(row(name));
        assert_eq!(entry.exit, 2, "{name}");
        assert!(entry.stdout.is_empty(), "{name}");
        let stderr = String::from_utf8(entry.stderr).expect("UTF-8");
        assert!(stderr.starts_with("usage: judge-verus "), "{name}");
        assert!(stderr.ends_with(&word_refusal(word)), "{name}: {stderr}");
    }
}

#[test]
fn source_names_reads_a_list_of_strings_without_a_nul() {
    let parsed = |text: &str| json::parse(text).expect("JSON");
    let names = parsed(r#"{"sources": ["a.rs", "b/c.rs"]}"#);
    let found: Option<Vec<String>> =
        source_names(&names).map(|names| names.iter().map(ToString::to_string).collect());
    assert_eq!(found, Some(vec!["a.rs".to_owned(), "b/c.rs".to_owned()]));
    assert_eq!(
        source_names(&parsed(r#"{"sources": []}"#)),
        Some(Vec::new())
    );
    for refused in [
        r#"{"sources": ["a\u0000b"]}"#,
        r#"{"sources": ["a.rs", 7]}"#,
        r#"{"sources": "a.rs"}"#,
        r#"{"sources": null}"#,
        r#"{}"#,
        r#"[{"sources": ["a.rs"]}]"#,
    ] {
        assert_eq!(source_names(&parsed(refused)), None, "{refused}");
    }
}

/// Each row of [`ARGUMENTS`] other than help and the word takes one value, the form the search for
/// the word reads.
#[test]
fn each_option_of_the_table_is_help_the_word_or_one_value() {
    for option in &ARGUMENTS {
        assert!(
            matches!(
                option.kind,
                Kind::Help | Kind::Positional | Kind::Value { .. }
            ),
            "{:?}",
            option.names
        );
    }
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

/// `Unflushed` takes every byte it is given and refuses the flush.
struct Unflushed;

impl Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("the flush fails"))
    }
}

fn words_of(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// In the control arm `command` writes to a vector, returns 0 and leaves standard error empty.
#[test]
fn a_failed_or_short_write_to_standard_output_ends_with_120() {
    let admitted = placed(row("declaration-admitted"));
    let top = &admitted.0;
    let environ = Environ::new();
    for args in [&["command"][..], &["-h"]] {
        let args = words_of(args);
        let mut stderr = Vec::new();
        assert_eq!(
            command(top, &args, &environ, &mut Refusing, &mut stderr),
            120
        );
        assert_eq!(
            stderr, b"judge-verus: standard output: the stream is closed\n",
            "{args:?}"
        );
        let mut stderr = Vec::new();
        assert_eq!(command(top, &args, &environ, &mut Short, &mut stderr), 120);
        assert!(
            stderr.starts_with(b"judge-verus: standard output: "),
            "{args:?}"
        );
        let (mut prefix, mut stderr) = (Prefix(Vec::new()), Vec::new());
        assert_eq!(command(top, &args, &environ, &mut prefix, &mut stderr), 120);
        assert_eq!(prefix.0.len(), 3, "{args:?}");
        let mut stderr = Vec::new();
        assert_eq!(
            command(top, &args, &environ, &mut Unflushed, &mut stderr),
            120
        );
        assert_eq!(
            stderr, b"judge-verus: standard output: the flush fails\n",
            "{args:?}"
        );
    }
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    assert_eq!(
        command(
            top,
            &words_of(&["command"]),
            &environ,
            &mut stdout,
            &mut stderr
        ),
        0
    );
    assert!(stderr.is_empty());
    assert_eq!(stdout, bytes(at(row("declaration-admitted"), "stdout")));
}

#[test]
fn a_failed_write_of_a_refusal_ends_with_120() {
    let admitted = placed(row("declaration-admitted"));
    let nested = placed(row("declaration-nested-past-limits"));
    let refused = placed(row("arguments-unread-options-on-a-refused-declaration"));
    let environ = Environ::new();
    for (top, args, exit) in [
        (&admitted.0, &["listing"][..], 2),
        (&admitted.0, &["command", "--verbose"], 2),
        (&refused.0, &["command"], 2),
        (&nested.0, &["command"], 1),
    ] {
        let args = words_of(args);
        let mut stdout = Vec::new();
        assert_eq!(
            command(top, &args, &environ, &mut stdout, &mut Refusing),
            120,
            "{args:?}"
        );
        assert!(stdout.is_empty(), "{args:?}");
        let mut stdout = Vec::new();
        assert_eq!(
            command(top, &args, &environ, &mut stdout, &mut Unflushed),
            120,
            "{args:?}"
        );
        assert!(stdout.is_empty(), "{args:?}");
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        assert_eq!(
            command(top, &args, &environ, &mut stdout, &mut stderr),
            exit,
            "{args:?}"
        );
        assert!(!stderr.is_empty(), "{args:?}");
    }
}

fn hex_id(id: &str) -> bool {
    id.len() == 40
        && id
            .bytes()
            .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
}

#[test]
fn the_document_names_its_recording_and_each_stated_difference() {
    let head = head();
    let commit = utf8(at(head, "commit"));
    assert!(hex_id(commit), "{commit}");
    assert_eq!(commit, RECORDED_AT);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    let scripts: Vec<(&str, &str)> = members(at(head, "scripts"))
        .iter()
        .map(|(script, blob)| (script.to_str().expect("UTF-8"), utf8(blob)))
        .collect();
    assert_eq!(
        scripts
            .iter()
            .map(|(script, _)| *script)
            .collect::<Vec<_>>(),
        SCRIPTS
    );
    for (script, blob) in scripts {
        assert!(hex_id(blob), "{script}: {blob}");
    }
    assert!(utf8(at(head, "command")).contains("--no-replace-objects"));
    let edits: Vec<(&str, &str)> = items(at(head, "edits"))
        .iter()
        .map(|edit| match items(edit) {
            [from, to] => (utf8(from), utf8(to)),
            other => panic!("an edit is a pair of texts, not {other:?}"),
        })
        .collect();
    assert_eq!(edits, EDITS);
    let differs = members(at(head, "differs"));
    let mut names: Vec<&str> = Vec::new();
    let mut letters = BTreeMap::new();
    for row in rows().iter().map(members) {
        let letter = row.get("differs").map_or("-", utf8);
        assert!(letter == "-" || differs.get(letter).is_some(), "{letter}");
        *letters.entry(letter).or_insert(0) += 1;
        names.push(utf8(at(row, "name")));
    }
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "each row has a name of its own");
    let letters: Vec<(&str, usize)> = letters.into_iter().collect();
    assert_eq!(
        (count, letters),
        (
            159,
            vec![
                ("-", 93),
                ("b", 5),
                ("c", 14),
                ("h", 6),
                ("n", 2),
                ("p", 2),
                ("r", 2),
                ("s", 1),
                ("t", 9),
                ("u", 16),
                ("w", 9)
            ]
        ),
        "the rows and their stated differences are the reviewed set"
    );
}

/// `script_blob` returns the blob id of the regular file `script` under `top`, read through the one
/// descriptor it checks, or `None` where no entry stands at that name. A link, a dangling one included,
/// and every entry other than a regular file are errors.
pub(in crate::verus) fn script_blob(top: &Path, script: &str) -> Result<Option<String>, String> {
    let path = top.join(script);
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path);
    let mut file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let status = file.metadata().map_err(|error| error.to_string())?;
    if !status.is_file() {
        return Err(format!("{} is no regular file", path.display()));
    }
    let mut content = Vec::new();
    file.read_to_end(&mut content)
        .map_err(|error| error.to_string())?;
    Ok(Some(blob_id::<Sha1>(&content)))
}

#[test]
fn a_script_is_read_as_a_regular_file_or_found_absent() {
    let scratch = Scratch::new("verus-command");
    let top = &scratch.0;
    place(&top.join("scripts/kept.py"), &text("print()\n"));
    symlink("kept.py", top.join("scripts/linked.py")).expect("the link is made");
    symlink("gone.py", top.join("scripts/dangling.py")).expect("the link is made");
    assert_eq!(
        script_blob(top, "scripts/kept.py"),
        Ok(Some(blob_id::<Sha1>(b"print()\n")))
    );
    assert_eq!(script_blob(top, "scripts/absent.py"), Ok(None));
    for refused in ["scripts/linked.py", "scripts/dangling.py", "scripts"] {
        assert!(script_blob(top, refused).is_err(), "{refused}");
    }
}

pub(in crate::verus) fn committed_blob(commit: &str, script: &str) -> String {
    blob_at(OBJECTS, commit, script).unwrap_or_else(|fault| panic!("{commit}:{script}: {fault}"))
}

#[test]
fn the_objects_fix_each_script_s_blob_and_a_changed_object_fails_the_lookup() {
    let blob = |objects: &str, commit: &str, path: &str| blob_at(objects, commit, path);
    assert_eq!(
        SCRIPTS.map(|script| blob(OBJECTS, RECORDED_AT, script)),
        [
            Ok("d6910c58708ad5207449b7c8a6c921ebf93de044".to_owned()),
            Ok("760007728e15658de02779c576dee08de4b85a9a".to_owned())
        ]
    );
    let off = RECORDED_AT.replacen('a', "b", 1);
    assert_eq!(blob(OBJECTS, &off, CUT), Err(format!("no commit {off}")));
    let absent = "0".repeat(40);
    assert!(blob(OBJECTS, &absent, CUT).is_err());
    let lines: Vec<&str> = OBJECTS.lines().collect();
    assert!(lines[0].starts_with("commit ") && lines[1].starts_with("tree "));
    let altered = |line: usize| {
        let mut lines: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
        let last = lines[line].pop().expect("a line holds digits");
        lines[line].push(if last == '0' { '1' } else { '0' });
        lines.join("\n")
    };
    for line in 0..3 {
        assert!(
            blob(&altered(line), RECORDED_AT, CUT).is_err_and(|fault| fault.starts_with("no ")),
            "line {line}"
        );
    }
    let cut = &OBJECTS[..OBJECTS.find('\n').expect("a line ends") - 1];
    assert_eq!(
        blob(cut, RECORDED_AT, CUT),
        Err("line 1: an odd count of digits".to_owned())
    );
    let twice = format!("{OBJECTS}{}\n", lines[0]);
    assert!(blob(&twice, RECORDED_AT, CUT).is_err_and(|fault| fault.ends_with("stands twice")));
    for (path, fault) in [
        (
            "scripts/judge-verus.p",
            "a tree holds no entry judge-verus.p",
        ),
        ("scripts", "scripts is no regular file"),
        ("scripts/judge-verus.py/x", "judge-verus.py is no directory"),
    ] {
        assert_eq!(blob(OBJECTS, RECORDED_AT, path), Err(fault.to_owned()));
    }
}

/// Each recorded blob is the blob of its path at the commit the head names. While
/// `scripts/judge-verus.py` stands, the file it loads, `scripts/judge-rc11.py`, stands too, with the
/// blob the document's head names.
#[test]
fn each_recorded_script_is_the_checkout_s_script() {
    let scripts = members(at(head(), "scripts"));
    let names: Vec<&str> = scripts
        .iter()
        .map(|(script, _)| script.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(names, SCRIPTS);
    for script in SCRIPTS {
        let committed = committed_blob(utf8(at(head(), "commit")), script);
        assert_eq!(committed, utf8(at(scripts, script)), "{script}");
    }
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(top.join("scripts").is_dir());
    let mut present = Vec::new();
    for script in SCRIPTS {
        let blob = script_blob(&top, script).unwrap_or_else(|error| panic!("{script}: {error}"));
        if let Some(blob) = blob.as_ref().filter(|_| script != CUT) {
            assert_eq!(blob, utf8(at(scripts, script)), "{script}");
        }
        present.push(blob.is_some());
    }
    assert!(!present[0] || present[1], "{SCRIPTS:?}: {present:?}");
}
