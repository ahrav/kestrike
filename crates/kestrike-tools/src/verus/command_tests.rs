use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{EXPECTED, WORDS, command};
use crate::environ::Environ;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;
use crate::verus::source_names;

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
/// `bytes` requires `hex` to be an even count of lowercase hexadecimal digits and each part to be a
/// `[text, count]` pair, and panics where a spec breaks that form or the expanded parts exceed
/// [`PARTS_BUDGET`] bytes.
fn bytes(spec: &Value) -> Vec<u8> {
    match spec {
        Value::String(_) => utf8(spec).as_bytes().to_vec(),
        Value::Object(spec) => {
            if let Some(hex) = spec.get("hex") {
                let hex = utf8(hex).as_bytes();
                assert!(
                    hex.len().is_multiple_of(2)
                        && hex
                            .iter()
                            .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')),
                    "a hex spec is pairs of lowercase hex digits, not {hex:?}"
                );
                hex.as_chunks::<2>()
                    .0
                    .iter()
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

/// `place` requests mode 0700 for each missing parent of `path`, then creates the link that `spec`
/// records at `path`, or else a new file with the mode 0600 requested and the bytes `spec` records.
fn place(path: &Path, spec: &Value) {
    let parent = path.parent().expect("a placed file has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .expect("the parents are made");
    if let Value::Object(form) = spec
        && let Some(target) = form.get("link")
    {
        symlink(name(utf8(target)), path).expect("the link is made");
        return;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    file.write_all(&bytes(spec)).expect("the file is written");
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

/// `listed` writes `words` as the script's usage lists its choices, between braces and joined by
/// commas, or as its refusal of a word lists them, each quoted and joined by a comma and a space.
fn listed(words: &[&str], braced: bool) -> String {
    if braced {
        return format!("{{{}}}", words.join(","));
    }
    let quoted: Vec<String> = words.iter().map(|word| Text::from(*word).repr()).collect();
    format!("(choose from {})", quoted.join(", "))
}

/// `edited` applies the recorded edits, which rename the program, to `text`, and puts the entry's
/// [`WORDS`] in place of the script's recorded choices between braces.
fn edited(text: &[u8]) -> Vec<u8> {
    let head = members(at(&RECORDED, "recorded"));
    let mut text = String::from_utf8(text.to_vec()).expect("a usage text is UTF-8");
    for edit in items(at(head, "edits")) {
        let [from, to] = items(edit) else {
            panic!("an edit is a pair of texts, not {edit:?}");
        };
        text = text.replace(utf8(from), utf8(to));
    }
    text.replace(&listed(&recorded_choices(), true), &listed(&WORDS, true))
        .into_bytes()
}

fn recorded_choices() -> Vec<&'static str> {
    let head = members(at(&RECORDED, "recorded"));
    items(at(head, "choices")).iter().map(utf8).collect()
}

const CHOICE_FAULT: &[u8] = b"argument command: invalid choice: ";

/// `usage_fault` splits `stderr` at the first `judge-verus.py: error: ` prefix that follows a line
/// feed into the usage block ahead of the prefix and the reason behind it.
fn usage_fault(stderr: &[u8]) -> (&[u8], &[u8]) {
    let prefix = b"\njudge-verus.py: error: ";
    let at = stderr
        .windows(prefix.len())
        .position(|window| window == prefix)
        .expect("a usage fault holds the program's error prefix");
    (&stderr[..=at], &stderr[at + prefix.len()..])
}

/// `usage_edited` applies [`edited`] to the usage block of `stderr`, writes `judge-verus: error: ` in
/// place of the script's prefix, and copies the reason behind it. Where the reason starts with
/// [`CHOICE_FAULT`] and ends with the recorded choices in parentheses and a line feed, `usage_edited`
/// writes the entry's [`WORDS`] in place of those choices; every other byte of the reason is copied as
/// it stands.
fn usage_edited(stderr: &[u8]) -> Vec<u8> {
    let (block, reason) = usage_fault(stderr);
    let mut out = edited(block);
    out.extend_from_slice(b"judge-verus: error: ");
    let recorded = format!("{}\n", listed(&recorded_choices(), false));
    match reason.strip_suffix(recorded.as_bytes()) {
        Some(word) if reason.starts_with(CHOICE_FAULT) => {
            out.extend_from_slice(word);
            out.extend_from_slice(format!("{}\n", listed(&WORDS, false)).as_bytes());
        }
        _ => out.extend_from_slice(reason),
    }
    out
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

fn arguments(row: &Object, top: &Path) -> Vec<OsString> {
    items(at(row, "args"))
        .iter()
        .map(|arg| OsString::from_vec(with_top(utf8(arg).as_bytes(), top)))
        .collect()
}

/// `entered` writes the row's declaration and the files beside it into a scratch top, calls the entry
/// on the row's arguments with an empty environment, and returns the entry's result beside the recorded
/// one under that top.
fn entered(row: &Object) -> (Ended, Ended, PathBuf, Scratch) {
    let scratch = Scratch::new("verus-command");
    let top = scratch.0.clone();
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
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(
        &top,
        &arguments(row, &top),
        &Environ::new(),
        &mut stdout,
        &mut stderr,
    );
    let recorded = ended(at(row, "exit"), at(row, "stdout"), at(row, "stderr"), &top);
    let entry = Ended {
        exit,
        stdout,
        stderr,
    };
    (entry, recorded, top, scratch)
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

/// `mismatch` returns the row's name and the entry's result where the entry departs from the recorded
/// result beyond the row's stated difference, or where the recorded result is not of the kind the
/// row's letter states, and `None` where the row holds.
fn mismatch(row: &Object) -> Option<String> {
    let name = utf8(at(row, "name"));
    let (entry, recorded, top, _scratch) = entered(row);
    let line = || with_top(utf8(at(row, "line")).as_bytes(), &top);
    let choices = |stderr: &[u8]| usage_fault(stderr).1.starts_with(CHOICE_FAULT);
    let traceback = |ended: &Ended, last: &[u8]| {
        ended.exit == 1
            && ended.stdout.is_empty()
            && ended
                .stderr
                .starts_with(b"Traceback (most recent call last):\n")
            && ended.stderr.ends_with(last)
    };
    let held = match row.get("differs").map(utf8) {
        None => entry == recorded,
        Some(letter @ ("u" | "c")) => {
            choices(&recorded.stderr) == (letter == "c")
                && entry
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
        Some("w") => {
            let kept = with_top(utf8(at(row, "kept")).as_bytes(), &top);
            entry.exit == recorded.exit
                && entry.stdout == recorded.stdout
                && recorded.stderr.starts_with(&kept)
                && entry.stderr.starts_with(&kept)
                && entry.stderr == line()
        }
        Some("s") => {
            let reason = match name {
                "arguments-word-identity" => b"identity needs --evidence\n".to_vec(),
                "arguments-word-judge" => b"judge needs --evidence\n".to_vec(),
                "arguments-word-reconcile" => with_top(
                    b"judge-verus: unreadable {top}/verification/verus/inventory.json: ",
                    &top,
                ),
                other => panic!("{other} is no word the script runs and the entry refuses"),
            };
            let shown = if name == "arguments-word-reconcile" {
                recorded.stderr.starts_with(&reason)
            } else {
                usage_fault(&recorded.stderr).1 == reason
            };
            let word = name.trim_start_matches("arguments-word-");
            let refusal = format!(
                "judge-verus: error: argument command: invalid choice: '{word}' {}\n",
                listed(&WORDS, false)
            );
            recorded.exit == 2
                && recorded.stdout.is_empty()
                && shown
                && entry == stated(row, &top)
                && entry.stderr.ends_with(refusal.as_bytes())
        }
        Some("v") => {
            let admitted = bytes(at(self::row("declaration-admitted"), "stdout"));
            traceback(
                &recorded,
                b"RecursionError: maximum recursion depth exceeded while decoding a JSON array from a \
                  unicode string\n",
            ) && entry == stated(row, &top)
                && entry
                    == Ended {
                        exit: 0,
                        stdout: admitted,
                        stderr: Vec::new(),
                    }
        }
        Some("p") => {
            traceback(&recorded, b"IndexError: string index out of range\n")
                && entry == stated(row, &top)
                && entry.exit == 2
                && entry.stdout.is_empty()
        }
        Some("r") => {
            let escaped = |stderr: &[u8]| stderr.windows(6).any(|window| window == b"\\u0378");
            let verbatim = |stderr: &[u8]| {
                String::from_utf8_lossy(stderr).contains('\u{378}') && !escaped(stderr)
            };
            recorded.exit == 2
                && escaped(&recorded.stderr)
                && entry == stated(row, &top)
                && entry.exit == 2
                && verbatim(&entry.stderr)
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

/// `refused_alike` requires each named row to carry no stated difference, the script to end with exit
/// 2, an empty standard output and a standard error that starts with `judge-verus: the declar` and
/// holds one line feed, and the entry to end with the same exit and the same bytes on both streams.
fn refused_alike(names: &[&str]) {
    for name in names {
        let row = row(name);
        assert!(row.get("differs").is_none(), "{name}");
        let (entry, recorded, _top, _scratch) = entered(row);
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
        "arguments-unknown-word-naming-the-program",
    ]);
}

/// Each row's top is empty, so a read of `verification/verus/expected.json` ahead of the parse turns
/// its help, usage fault or unknown word into the refusal of an absent file.
#[test]
fn the_arguments_are_parsed_ahead_of_the_read() {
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
/// exit 2. The script's refusals write U+0378, which Unicode 13.0 leaves unassigned, as `\u0378`, and
/// the entry writes that code point as it is.
#[test]
fn the_parser_and_the_unassigned_code_point_differ_as_stated() {
    let rows = [
        ("arguments-help-with-an-empty-attached-value", "p"),
        (
            "arguments-help-with-an-empty-attached-value-behind-word",
            "p",
        ),
        ("arguments-unassigned-word", "r"),
        ("declaration-command-runs-an-unassigned-code-point", "r"),
    ];
    for (name, letter) in rows {
        assert_eq!(row(name).get("differs").map(utf8), Some(letter), "{name}");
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

/// The last row breaks the pins and the command, and its refusal names the pins.
#[test]
fn the_pins_must_be_strings() {
    refused_alike(&[
        "declaration-verus-null",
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
        "declaration-command-option-without-value",
        "declaration-command-flag-with-value",
        "declaration-command-double-dash",
        "declaration-command-short-option",
        "declaration-unlisted-option-ahead-of-the-operand",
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
        "declaration-tests-a-list",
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

/// A repeated key takes its last value, so the last row's `verified` of 0 behind 243 is refused.
#[test]
fn the_verified_count_must_be_a_positive_integer() {
    refused_alike(&[
        "declaration-verified-a-text",
        "declaration-verified-negative",
        "declaration-verified-true",
        "declaration-verified-zero",
        "declaration-verified-a-float",
        "declaration-repeated-key-last-refused",
    ]);
}

/// The non-ASCII row's standard output carries the UTF-8 bytes of its argument, the link row reads the
/// file its link names, and the repeated-key row's final `verified` value, 243, overrides its 0.
#[test]
fn an_admitted_declaration_prints_its_command_one_argument_to_a_line() {
    for name in [
        "declaration-admitted",
        "declaration-admitted-non-ascii-value",
        "declaration-verified-4300-digits",
        "declaration-repeated-key-last-admitted",
        "declaration-a-link",
        "arguments-unread-options",
        "declaration-verified-one",
        "declaration-minimal-admitted",
    ] {
        let row = row(name);
        assert!(row.get("differs").is_none(), "{name}");
        let (entry, recorded, _top, _scratch) = entered(row);
        assert_eq!(recorded.exit, 0, "{name}");
        assert!(recorded.stderr.is_empty(), "{name}");
        assert!(recorded.stdout.starts_with(b"verus\n"), "{name}");
        assert!(recorded.stdout.ends_with(b"\nsrc/lib.rs\n"), "{name}");
        assert_eq!(entry, recorded, "{name}");
    }
}

/// An absent, empty, non-UTF-8 or non-JSON declaration, and one whose integer holds 4,301 digits, ends
/// with exit 2 and writes one line to standard error that begins `judge-verus: unreadable <path>: `.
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
    ] {
        let row = row(name);
        assert_eq!(row.get("differs").map(utf8), Some("w"), "{name}");
        let (entry, recorded, top, _scratch) = entered(row);
        assert_eq!((recorded.exit, entry.exit), (2, 2), "{name}");
        assert!(entry.stdout.is_empty(), "{name}");
        let mut line = b"judge-verus: unreadable ".to_vec();
        line.extend_from_slice(top.join(EXPECTED).as_os_str().as_bytes());
        line.extend_from_slice(b": ");
        assert!(entry.stderr.starts_with(&line), "{name}");
        assert_eq!(
            entry.stderr.iter().filter(|&&byte| byte == b'\n').count(),
            1
        );
        assert!(entry.stderr.ends_with(b"\n"), "{name}");
    }
}

/// For a word outside [`WORDS`], the entry prints its usage followed by
/// `argument command: invalid choice: ` with the word and the entry's [`WORDS`], exit 2.
#[test]
fn a_word_outside_the_list_is_refused_with_the_words_the_entry_holds() {
    for (name, word) in [
        ("arguments-unknown-word", "listing"),
        ("arguments-unknown-word-ahead-of-a-fault", "listing"),
        ("arguments-word-identity", "identity"),
        ("arguments-word-judge", "judge"),
        ("arguments-word-reconcile", "reconcile"),
    ] {
        let (entry, _recorded, _top, _scratch) = entered(row(name));
        assert_eq!(entry.exit, 2, "{name}");
        assert!(entry.stdout.is_empty(), "{name}");
        let last = format!(
            "judge-verus: error: argument command: invalid choice: '{word}' {}\n",
            listed(&WORDS, false)
        );
        let stderr = String::from_utf8(entry.stderr).expect("UTF-8");
        assert!(stderr.starts_with("usage: judge-verus "), "{name}");
        assert!(stderr.ends_with(&last), "{name}: {stderr}");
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

fn declared() -> (Scratch, PathBuf) {
    let scratch = Scratch::new("verus-command");
    let top = scratch.0.clone();
    place(
        &top.join(EXPECTED),
        at(row("declaration-admitted"), "expected"),
    );
    (scratch, top)
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// In the control arm `command` writes to a vector, returns 0 and leaves standard error empty.
#[test]
fn a_failed_or_short_write_to_standard_output_ends_with_120() {
    let (_scratch, top) = declared();
    let environ = Environ::new();
    for args in [&["command"][..], &["-h"]] {
        let args = words(args);
        let mut stderr = Vec::new();
        assert_eq!(
            command(&top, &args, &environ, &mut Refusing, &mut stderr),
            120
        );
        assert_eq!(
            stderr, b"judge-verus: standard output: the stream is closed\n",
            "{args:?}"
        );
        let mut stderr = Vec::new();
        assert_eq!(command(&top, &args, &environ, &mut Short, &mut stderr), 120);
        assert!(
            stderr.starts_with(b"judge-verus: standard output: "),
            "{args:?}"
        );
        let (mut prefix, mut stderr) = (Prefix(Vec::new()), Vec::new());
        assert_eq!(
            command(&top, &args, &environ, &mut prefix, &mut stderr),
            120
        );
        assert_eq!(prefix.0.len(), 3, "{args:?}");
        let mut stderr = Vec::new();
        assert_eq!(
            command(&top, &args, &environ, &mut Unflushed, &mut stderr),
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
            &top,
            &words(&["command"]),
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
    let (_scratch, top) = declared();
    let environ = Environ::new();
    let nested = Scratch::new("verus-command");
    let deep = nested.0.clone();
    place(
        &deep.join(EXPECTED),
        at(row("declaration-nested-past-limits"), "expected"),
    );
    let listed = Scratch::new("verus-command");
    let refused = listed.0.clone();
    place(
        &refused.join(EXPECTED),
        &json::parse(r#""[]\n""#).expect("a JSON text"),
    );
    for (top, args, exit) in [
        (&top, &["listing"][..], 2),
        (&top, &["command", "--verbose"], 2),
        (&refused, &["command"], 2),
        (&deep, &["command"], 1),
    ] {
        let args = words(args);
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

#[test]
fn the_document_names_its_recording_and_each_stated_difference() {
    let head = members(at(&RECORDED, "recorded"));
    assert_eq!(utf8(at(head, "commit")).len(), 40);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    let scripts = members(at(head, "scripts"));
    for script in ["scripts/judge-verus.py", "scripts/judge-rc11.py"] {
        assert_eq!(utf8(at(scripts, script)).len(), 40, "{script}");
    }
    assert!(utf8(at(head, "command")).contains("--no-replace-objects"));
    let edits: Vec<Vec<&str>> = items(at(head, "edits"))
        .iter()
        .map(|edit| items(edit).iter().map(utf8).collect())
        .collect();
    assert_eq!(
        edits,
        [
            vec!["\n                      ", "\n                   "],
            vec!["judge-verus.py", "judge-verus"]
        ]
    );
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
            136,
            vec![
                ("-", 85),
                ("c", 11),
                ("h", 6),
                ("p", 2),
                ("r", 2),
                ("s", 3),
                ("t", 2),
                ("u", 11),
                ("v", 7),
                ("w", 7)
            ]
        ),
        "the rows and their stated differences are the reviewed set"
    );
}

#[test]
fn each_recorded_script_is_the_checkout_s_script() {
    let head = members(at(&RECORDED, "recorded"));
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (script, blob) in members(at(head, "scripts")).iter() {
        let script = script.to_str().expect("a script's name is UTF-8");
        let content = match fs::read(top.join(script)) {
            Ok(content) => content,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => panic!("{script}: {error}"),
        };
        assert_eq!(blob_id::<Sha1>(&content), utf8(blob), "{script}");
    }
}
