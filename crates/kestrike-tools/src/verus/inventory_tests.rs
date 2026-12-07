use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::{check_inventory, read_document, source_digests};
use crate::environ::Environ;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;
use crate::verus::command::command;
use crate::verus::command::tests::script_blob;

/// The commit whose scripts the recorder ran to write the rows.
const RECORDED_AT: &str = "abdebca490414bdcab5b85ce606e2915a0f6ac1e";

/// The files the recorder takes from [`RECORDED_AT`], in the order the document's head names them.
const SCRIPTS: [&str; 2] = ["scripts/judge-verus.py", "scripts/judge-rc11.py"];

const DECLARATION: &str = "verification/verus/expected.json";

/// The largest file a row's `parts` spell, in bytes.
const PARTS_BUDGET: usize = 1 << 20;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("inventory_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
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

fn head() -> &'static Object {
    members(at(&RECORDED, "recorded"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "rows")).iter().map(members)
}

fn row(name: &str) -> &'static Object {
    rows()
        .find(|row| utf8(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document records the row {name}"))
}

/// `relative` checks that `name` encodes to bytes and holds normal path components alone, so the path
/// joined to a row's top stays lexically under it.
fn relative(name: &Text) -> PathBuf {
    let path = PathBuf::from(name.to_os().expect("a file name encodes to bytes"));
    assert!(
        path.components()
            .all(|part| matches!(part, Component::Normal(_))),
        "{name:?} is a relative path of plain names"
    );
    path
}

fn filled(text: &str, top: &Path, parent: &Path) -> String {
    text.replace("{top}", &top.display().to_string())
        .replace("{parent}", &parent.display().to_string())
}

fn hex(digits: &str) -> Vec<u8> {
    assert!(
        digits.len().is_multiple_of(2)
            && digits
                .bytes()
                .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')),
        "a hex spec is pairs of lowercase hex digits, not {digits:?}"
    );
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("two hex digits"))
        .collect()
}

fn parts(parts: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    for part in items(parts) {
        let [text, times] = items(part) else {
            panic!("a part is a text and a count, not {part:?}");
        };
        let (text, times) = (utf8(text), count(times));
        assert!(
            text.len()
                .checked_mul(times)
                .and_then(|size| size.checked_add(out.len()))
                .is_some_and(|total| total <= PARTS_BUDGET),
            "the parts fit {PARTS_BUDGET} bytes"
        );
        out.extend_from_slice(text.repeat(times).as_bytes());
    }
    out
}

/// `content` returns the bytes of a file spec: a text with `{top}` and `{parent}` filled, an object
/// whose one member `hex` spells the bytes, or one whose member `parts` repeats each text its count of
/// times.
fn content(spec: &Value, top: &Path, parent: &Path) -> Vec<u8> {
    if let Value::String(_) = spec {
        return filled(utf8(spec), top, parent).into_bytes();
    }
    let spec = members(spec);
    match (spec.get("hex"), spec.get("parts")) {
        (Some(digits), None) if spec.len() == 1 => hex(utf8(digits)),
        (None, Some(spelled)) if spec.len() == 1 => parts(spelled),
        _ => panic!("a file spec holds hex or parts alone, not {spec:?}"),
    }
}

/// `place` writes `spec` at `name` under `root`, requesting mode 0700 for each missing parent. A spec
/// with a `link` member makes a link to its target with the placeholders filled and returns `None`. A
/// spec with a `directory` member and no `link` member makes a directory, requesting mode 0700. For
/// every other spec `place` requests mode 0600 for a new file and writes the spec's [`content`], or
/// the [`content`] of its `content` member when the spec holds `mode`. For a file or a directory with
/// a `mode` member, an octal text, `place` applies that mode and returns `Some(path)`; a file or a
/// directory with no `mode` member returns `None`.
fn place(root: &Path, name: &Text, spec: &Value, top: &Path, parent: &Path) -> Option<PathBuf> {
    let path = root.join(relative(name));
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().expect("a placed entry has a parent"))
        .expect("the parents are made");
    let form = match spec {
        Value::Object(form) => Some(form),
        _ => None,
    };
    if let Some(target) = form.and_then(|form| form.get("link")) {
        symlink(filled(utf8(target), top, parent), &path).expect("the link is made");
        return None;
    }
    let mode = form.and_then(|form| form.get("mode"));
    if form.is_some_and(|form| form.get("directory").is_some()) {
        DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .expect("the directory is made");
    } else {
        let bytes = match (form, mode) {
            (Some(form), Some(_)) => content(at(form, "content"), top, parent),
            _ => content(spec, top, parent),
        };
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .expect("the file is made");
        file.write_all(&bytes).expect("the file is written");
    }
    let mode = u32::from_str_radix(utf8(mode?), 8).expect("a mode is octal");
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the mode is set");
    Some(path)
}

/// `files` returns the head's base files with the row's files in place of those of the same name, a
/// null removing one, and the row's other files behind them.
fn files(row: &Object) -> Vec<(&Text, &Value)> {
    let changed = members(at(row, "files"));
    let mut out: Vec<(&Text, &Value)> = members(at(head(), "base"))
        .iter()
        .map(|(name, spec)| (name, changed.get_text(name).unwrap_or(spec)))
        .collect();
    for (name, spec) in changed.iter() {
        if !out.iter().any(|(placed, _)| *placed == name) {
            out.push((name, spec));
        }
    }
    out.retain(|(_, spec)| **spec != Value::Null);
    out
}

/// `Placed` is a row's scratch directory, which holds the row's outside files and, as `top`, its tree.
/// `Placed::drop` requests mode 0700 for each entry whose mode the row set, so the scratch directory's
/// removal can list and remove them.
struct Placed {
    moded: Vec<PathBuf>,
    scratch: Scratch,
}

impl Drop for Placed {
    fn drop(&mut self) {
        for path in &self.moded {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        }
    }
}

fn placed(row: &Object) -> Placed {
    let scratch = Scratch::new("verus-inventory");
    let parent = scratch.0.clone();
    let top = parent.join("top");
    DirBuilder::new()
        .mode(0o700)
        .create(&top)
        .expect("the top is made");
    let mut moded = Vec::new();
    for (name, spec) in files(row) {
        moded.extend(place(&top, name, spec, &top, &parent));
    }
    if let Some(outside) = row.get("outside") {
        for (name, spec) in members(outside).iter() {
            moded.extend(place(&parent, name, spec, &top, &parent));
        }
    }
    Placed { moded, scratch }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Ended {
    exit: u8,
    stdout: String,
    stderr: String,
}

fn stream(spec: &Value) -> String {
    match spec {
        Value::String(_) => utf8(spec).to_owned(),
        other => String::from_utf8(content(other, Path::new(""), Path::new("")))
            .unwrap_or_else(|_| panic!("a recorded stream is UTF-8, not {other:?}")),
    }
}

fn ended(ends: &Object) -> Ended {
    Ended {
        exit: u8::try_from(count(at(ends, "exit"))).expect("an exit fits a u8"),
        stdout: stream(at(ends, "stdout")),
        stderr: stream(at(ends, "stderr")),
    }
}

/// `entered` runs `reconcile` on the row's tree and returns its exit code and both streams, with
/// `{top}` and then `{parent}` in place of those paths.
fn entered(row: &Object) -> Ended {
    let placed = placed(row);
    let top = placed.scratch.0.join("top");
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(
        &top,
        &["reconcile".into()],
        &Environ::new(),
        &mut stdout,
        &mut stderr,
    );
    let (top, parent) = (
        top.display().to_string(),
        placed.scratch.0.display().to_string(),
    );
    let shown = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .expect("the entry writes UTF-8")
            .replace(&top, "{top}")
            .replace(&parent, "{parent}")
    };
    Ended {
        exit,
        stdout: shown(stdout),
        stderr: shown(stderr),
    }
}

/// `system` converts the script's OS error line to the entry's format:
/// `judge-verus: [Errno <n>] <words>: '<path>'` reads `judge-verus: <path>: <words> (os error <n>)`,
/// and after `unreadable <path>: ` `system` writes `<words> (os error <n>)`.
fn system(stderr: &str) -> Option<String> {
    let line = stderr.strip_prefix("judge-verus: ")?.strip_suffix("'\n")?;
    let (kept, rest) = line.split_at(line.find("[Errno ")?);
    let (errno, rest) = rest.strip_prefix("[Errno ")?.split_once("] ")?;
    let (words, path) = rest.split_once(": '")?;
    errno.parse::<u32>().ok()?;
    Some(if kept.is_empty() {
        format!("judge-verus: {path}: {words} (os error {errno})\n")
    } else {
        format!("judge-verus: {kept}{words} (os error {errno})\n")
    })
}

const TRACEBACK: &str = "Traceback (most recent call last):\n";

/// The escape the script's `repr` writes for U+0378, which Unicode 13.0 leaves unassigned.
const UNASSIGNED: &str = "\\u0378";

/// `held` uses the row's `differs` value to compare `entry` with the recorded result: `o` compares the
/// converted OS error; `w` requires both lines to start with `kept` and the entry's standard error to
/// equal `line`; `t` requires a recorded traceback and the entry's standard error equal to `line`,
/// both with exit 1 and empty standard output; `v` requires the row's `entry` member to differ from
/// the recorded result and to equal `entry`; `r` requires the recorded standard error to hold
/// [`UNASSIGNED`] and `entry` to equal the recorded result with U+0378 in its place.
fn held(row: &Object, entry: &Ended) -> bool {
    let recorded = ended(row);
    let refused = |stderr: String| Ended {
        exit: 2,
        stdout: String::new(),
        stderr,
    };
    match row.get("differs").map(utf8) {
        None => *entry == recorded,
        Some("o") => {
            recorded.exit == 2
                && recorded.stdout.is_empty()
                && system(&recorded.stderr).is_some_and(|line| *entry == refused(line))
        }
        Some("w") => {
            let (kept, line) = (utf8(at(row, "kept")), utf8(at(row, "line")));
            recorded.exit == 2
                && recorded.stdout.is_empty()
                && recorded.stderr.starts_with(kept)
                && line.starts_with(kept)
                && *entry == refused(line.to_owned())
        }
        Some("t") => {
            recorded.exit == 1
                && recorded.stdout.is_empty()
                && recorded.stderr.starts_with(TRACEBACK)
                && *entry
                    == Ended {
                        exit: 1,
                        stdout: String::new(),
                        stderr: utf8(at(row, "line")).to_owned(),
                    }
        }
        Some("v") => {
            let stated = ended(members(at(row, "entry")));
            stated != recorded && *entry == stated
        }
        Some("r") => {
            recorded.stderr.contains(UNASSIGNED)
                && *entry
                    == Ended {
                        stderr: recorded.stderr.replace(UNASSIGNED, "\u{378}"),
                        ..recorded
                    }
        }
        Some(other) => panic!("a stated difference of letter {other}"),
    }
}

/// `mismatch` returns the row's name with the entry's result where it departs from the recorded result
/// beyond what the row's `differs` value permits.
fn mismatch(row: &Object) -> Option<String> {
    let entry = entered(row);
    (!held(row, &entry)).then(|| format!("{}: {entry:?}", utf8(at(row, "name"))))
}

/// `RULES` pairs each rule's case with its rows; a name that ends in `*` stands for every row whose
/// name starts with the text ahead of it.
const RULES: &[(&str, &[&str])] = &[
    ("the_inventory_has_its_shape", &["shape-*"]),
    (
        "each_declared_source_has_a_digest_and_each_digest_a_row",
        &[
            "rows-declared-source-without-a-digest",
            "rows-least-undigested-declared-source",
            "rows-digest-no-row-names",
            "rows-least-orphaned-digest",
            "reads-dotted-name-undigested",
        ],
    ),
    (
        "each_digested_source_is_a_regular_file_of_its_digest",
        &[
            "inventory-*",
            "rows-stale-digest-of-the-trusted-source",
            "reads-dotted-name-stale",
            "reads-digested-source-a-looping-link",
            "reads-absolute-digested-name",
            "utf8-digested-source-no-row-scans",
            "names-digested-*",
            "reads-digested-source-unreadable",
            "reads-declaration-with-*",
        ],
    ),
    (
        "each_row_has_a_known_class_and_a_digested_source",
        &[
            "rows-trusted-unknown-class",
            "rows-row-names-an-undigested-source",
            "rows-class-checked-ahead-of-the-digest",
            "rows-each-class-passes",
            "rows-class-in-another-case",
            "rows-class-unassigned",
        ],
    ),
    (
        "a_trusted_quote_names_one_occurrence_of_its_text",
        &[
            "rows-trusted-quotes-*",
            "quotes-text-occurs-twice",
            "quotes-one-of-two-escapes-quoted",
            "quotes-the-one-occurrence-passes",
            "quotes-occurrences-counted-without-overlap",
            "quotes-a-quote-across-lines-and-a-crlf",
            "quotes-a-quote-that-holds-a-surrogate",
            "quotes-span-of-another-source-exempts-nothing",
        ],
    ),
    (
        "a_span_counts_code_points_of_the_decoded_text",
        &["quotes-span-counts-*"],
    ),
    (
        "every_escape_form_outside_a_trusted_row_is_refused",
        &["forms-*"],
    ),
    (
        "a_strict_form_is_refused_inside_a_trusted_quote",
        &[
            "quotes-package-*",
            "quotes-nested-*",
            "quotes-production-*",
            "words-strict-*",
            "words-quoted-form-at-the-end-of-the-text",
        ],
    ),
    (
        "comments_are_no_code_and_literals_keep_their_reading",
        &["comments-*", "literals-*", "returns-*"],
    ),
    (
        "an_escape_stands_at_a_word_boundary_of_python_3_9",
        &[
            "words-letter-*",
            "words-underscore-ahead",
            "words-digit-ahead",
            "words-accented-letter-ahead",
            "words-superscript-*",
            "words-combining-*",
            "words-refused-candidate-resumes-behind-its-start",
        ],
    ),
    (
        "white_space_is_that_of_python",
        &[
            "words-no-break-space-inside-axiom-fn",
            "words-file-separator-ahead-of-the-bracket",
            "words-line-separator-inside-not",
            "words-zero-width-space-is-no-space",
            "words-next-line-inside-verifier",
            "words-line-stripped-of-next-lines",
        ],
    ),
    (
        "a_source_outside_utf8_is_refused_by_its_joined_path",
        &[
            "utf8-scanned-source",
            "utf8-trusted-source",
            "utf8-production-source",
            "utf8-trusted-source-ahead-of-a-stale-text",
            "reads-dotted-name-outside-utf8",
        ],
    ),
    ("the_declaration_is_checked_first", &["declaration-*"]),
    (
        "the_credited_names_are_checked_over_the_scanned_texts",
        &["names-absent-function", "names-missing-module", "map-*"],
    ),
    (
        "the_scanned_sources_are_the_package_s_and_the_declared_ones",
        &[
            "reads-dotted-name-passes",
            "reads-declared-*",
            "reads-package-*",
            "reads-absolute-declared-name-scanned",
            "reads-walk-*",
            "names-package-source-byte-outside-utf8",
        ],
    ),
    ("the_checks_refuse_in_the_script_s_order", &["order-*"]),
    (
        "spans_and_sources_are_keyed_by_the_resolved_path",
        &["keys-*"],
    ),
    (
        "a_document_nested_past_256_levels_is_refused",
        &["nesting-*"],
    ),
    (
        "a_matching_tree_passes_with_one_line_on_standard_output",
        &[
            "inventory-base-tree-passes",
            "inventory-digested-declaration-read-once-passes",
            "rows-each-class-passes",
        ],
    ),
];

fn named(pattern: &str) -> Vec<&'static Object> {
    let found: Vec<&'static Object> = match pattern.strip_suffix('*') {
        Some(prefix) => rows()
            .filter(|row| utf8(at(row, "name")).starts_with(prefix))
            .collect(),
        None => vec![row(pattern)],
    };
    assert!(!found.is_empty(), "{pattern} names a row");
    found
}

fn rule(name: &str) -> Vec<&'static Object> {
    let (_, patterns) = RULES
        .iter()
        .find(|(rule, _)| *rule == name)
        .unwrap_or_else(|| panic!("the rule map names {name}"));
    patterns.iter().flat_map(|pattern| named(pattern)).collect()
}

fn holds(name: &str) {
    let failed: Vec<String> = rule(name).into_iter().filter_map(mismatch).collect();
    assert!(failed.is_empty(), "{} rows fail: {failed:#?}", failed.len());
}

#[test]
fn the_inventory_has_its_shape() {
    holds("the_inventory_has_its_shape");
}

#[test]
fn each_declared_source_has_a_digest_and_each_digest_a_row() {
    holds("each_declared_source_has_a_digest_and_each_digest_a_row");
}

#[test]
fn each_digested_source_is_a_regular_file_of_its_digest() {
    holds("each_digested_source_is_a_regular_file_of_its_digest");
}

#[test]
fn each_row_has_a_known_class_and_a_digested_source() {
    holds("each_row_has_a_known_class_and_a_digested_source");
}

#[test]
fn a_trusted_quote_names_one_occurrence_of_its_text() {
    holds("a_trusted_quote_names_one_occurrence_of_its_text");
}

#[test]
fn a_span_counts_code_points_of_the_decoded_text() {
    holds("a_span_counts_code_points_of_the_decoded_text");
}

#[test]
fn every_escape_form_outside_a_trusted_row_is_refused() {
    holds("every_escape_form_outside_a_trusted_row_is_refused");
}

#[test]
fn a_strict_form_is_refused_inside_a_trusted_quote() {
    holds("a_strict_form_is_refused_inside_a_trusted_quote");
}

#[test]
fn comments_are_no_code_and_literals_keep_their_reading() {
    holds("comments_are_no_code_and_literals_keep_their_reading");
}

#[test]
fn an_escape_stands_at_a_word_boundary_of_python_3_9() {
    holds("an_escape_stands_at_a_word_boundary_of_python_3_9");
}

#[test]
fn white_space_is_that_of_python() {
    holds("white_space_is_that_of_python");
}

#[test]
fn a_source_outside_utf8_is_refused_by_its_joined_path() {
    holds("a_source_outside_utf8_is_refused_by_its_joined_path");
}

#[test]
fn the_declaration_is_checked_first() {
    holds("the_declaration_is_checked_first");
}

#[test]
fn the_credited_names_are_checked_over_the_scanned_texts() {
    holds("the_credited_names_are_checked_over_the_scanned_texts");
}

#[test]
fn the_scanned_sources_are_the_package_s_and_the_declared_ones() {
    holds("the_scanned_sources_are_the_package_s_and_the_declared_ones");
}

#[test]
fn the_checks_refuse_in_the_script_s_order() {
    holds("the_checks_refuse_in_the_script_s_order");
}

#[test]
fn spans_and_sources_are_keyed_by_the_resolved_path() {
    holds("spans_and_sources_are_keyed_by_the_resolved_path");
}

#[test]
fn a_document_nested_past_256_levels_is_refused() {
    holds("a_document_nested_past_256_levels_is_refused");
}

#[test]
fn a_matching_tree_passes_with_one_line_on_standard_output() {
    holds("a_matching_tree_passes_with_one_line_on_standard_output");
}

#[test]
fn every_row_stands_in_a_rule_and_every_rule_has_a_case() {
    let names: BTreeSet<&str> = rows().map(|row| utf8(at(row, "name"))).collect();
    assert_eq!(
        names.len(),
        rows().count(),
        "each row has a name of its own"
    );
    let ruled: BTreeSet<&str> = RULES
        .iter()
        .flat_map(|(name, _)| rule(name))
        .map(|row| utf8(at(row, "name")))
        .collect();
    assert_eq!(ruled, names);
    let source = include_str!("inventory_tests.rs");
    for (name, _) in RULES {
        assert!(
            source.contains(&format!("#[test]\nfn {name}() {{\n    holds(\"{name}\");")),
            "{name} has a case"
        );
    }
}

fn altered(name: &str, changes: &[(&str, Value)]) -> Object {
    let mut row = row(name).clone();
    for (key, value) in changes {
        if *value == Value::Null {
            row.remove(key);
        } else {
            row.insert(*key, value.clone());
        }
    }
    row
}

fn text(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn replaced(name: &str, key: &str, from: &str, to: &str) -> Value {
    let spelled = utf8(at(row(name), key));
    assert!(spelled.contains(from), "{name}'s {key} holds {from}");
    text(&spelled.replacen(from, to, 1))
}

#[test]
fn a_row_altered_beyond_its_letter_fails() {
    let walk = "reads-walk-past-its-depth";
    let looped = "reads-package-directory-a-link-to-itself";
    let copies = [
        altered(
            "inventory-base-tree-passes",
            &[("exit", Value::Integer(Integer::from(2_u64)))],
        ),
        altered(
            "forms-package-01",
            &[("stderr", replaced("forms-package-01", "stderr", ":3 ", ":4 "))],
        ),
        altered(
            "shape-inventory-absent",
            &[(
                "stderr",
                replaced("shape-inventory-absent", "stderr", "[Errno 2]", "[Errno 13]"),
            )],
        ),
        altered("shape-inventory-absent", &[("differs", Value::Null)]),
        altered(
            "utf8-scanned-source",
            &[("line", replaced("utf8-scanned-source", "line", "48", "47"))],
        ),
        altered(
            "utf8-scanned-source",
            &[("kept", text("judge-verus: {top}/elsewhere.rs is not UTF-8: "))],
        ),
        altered(looped, &[("exit", Value::Integer(Integer::from(2_u64)))]),
        altered(looped, &[("line", replaced(looped, "line", "lib.rs", "proof.rs"))]),
        altered(
            walk,
            &[(
                "entry",
                json::parse(r#"{"exit": 0, "stdout": "judge-verus: the trust inventory matches its sources\n", "stderr": ""}"#)
                    .expect("JSON"),
            )],
        ),
        altered(
            "rows-class-unassigned",
            &[(
                "stderr",
                replaced("rows-class-unassigned", "stderr", UNASSIGNED, "x"),
            )],
        ),
        altered(
            "nesting-declaration-256-levels",
            &[
                ("differs", text("v")),
                ("entry", at(row("nesting-declaration-257-levels"), "entry").clone()),
            ],
        ),
    ];
    for copy in copies {
        let entry = entered(&copy);
        assert!(!held(&copy, &entry), "{copy:?}");
    }
}

#[test]
fn the_document_names_its_recording_and_each_stated_difference() {
    let head = head();
    assert_eq!(utf8(at(head, "commit")), RECORDED_AT);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    let scripts: Vec<&str> = members(at(head, "scripts"))
        .iter()
        .map(|(script, _)| script.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(scripts, SCRIPTS);
    assert!(utf8(at(head, "recorder")).contains("--no-replace-objects"));
    assert!(utf8(at(head, "invocation")).starts_with("env -i /usr/bin/python3 -I -B RECORDER"));
    let letters: Vec<&str> = members(at(head, "differs"))
        .iter()
        .map(|(letter, _)| letter.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(letters, ["o", "w", "t", "r", "v"]);
    for row in rows() {
        if let Some(letter) = row.get("differs") {
            assert!(letters.contains(&utf8(letter)), "{row:?}");
        }
    }
}

/// While `scripts/judge-verus.py` stands, its blob and that of `scripts/judge-rc11.py` beside it are
/// the blobs the document's head names.
#[test]
fn each_recorded_script_is_the_checkout_s_script_while_it_stands() {
    let scripts = members(at(head(), "scripts"));
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(top.join("scripts").is_dir());
    let mut present = Vec::new();
    for script in SCRIPTS {
        let blob = script_blob(&top, script).unwrap_or_else(|error| panic!("{script}: {error}"));
        if let Some(blob) = &blob {
            assert_eq!(blob, utf8(at(scripts, script)), "{script}");
        }
        present.push(blob.is_some());
    }
    assert!(!present[0] || present[1], "{SCRIPTS:?}: {present:?}");
}

/// Replacing the declaration after `read_document` returns preserves the successful check of the
/// original bytes. After a fresh read, `check_inventory` rejects the replacement because its digest
/// differs from the reviewed digest.
#[test]
fn the_declaration_s_digest_is_of_the_bytes_its_one_read_parsed() {
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let path = top.join(DECLARATION);
    let declaration = read_document(&path).expect("the declaration reads");
    let replaced = fs::read_to_string(&path)
        .expect("the declaration reads")
        .replace("\"verified\": 1", "\"verified\": 2");
    fs::remove_file(&path).expect("the declaration is removed");
    place(
        &top,
        &Text::from(DECLARATION),
        &text(&replaced),
        &top,
        &placed.scratch.0,
    );
    assert!(check_inventory(&top, &declaration).is_ok());
    let again = read_document(&path).expect("the declaration reads");
    assert_eq!(
        check_inventory(&top, &again).map_err(|error| error.to_string()),
        Err("inventory source verification/verus/expected.json changed since its digest was reviewed".to_owned())
    );
}

/// A byte outside UTF-8 in a document's path reads as its surrogate escape in `unreadable <path>: `.
#[test]
fn an_unreadable_document_names_its_path_as_python_decodes_it() {
    let scratch = Scratch::new("verus-inventory");
    let directory = scratch.0.join(OsStr::from_bytes(b"u\x80"));
    DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .expect("the directory is made");
    let path = directory.join("inventory.json");
    place(
        &directory,
        &Text::from("inventory.json"),
        &text("{\n"),
        &directory,
        &scratch.0,
    );
    let refused = read_document(&path)
        .map(|_| ())
        .map_err(|error| error.to_string());
    let shown = format!("{}/u\\udc80/inventory.json", scratch.0.display());
    assert_eq!(
        refused,
        Err(format!("unreadable {shown}: expected a key at byte 2"))
    );
}

/// `source_digests` returns the `sources` map of the inventory it is handed and refuses an inventory
/// of another shape with `the inventory needs a sources map of digests and a rows list`.
#[test]
fn source_digests_reads_the_digests_of_the_document_it_is_handed() {
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let inventory =
        read_document(&top.join("verification/verus/inventory.json")).expect("the inventory reads");
    let names: Vec<String> = source_digests(&inventory)
        .expect("the inventory has its shape")
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    assert_eq!(
        names,
        [
            DECLARATION,
            "verification/verus/src/lib.rs",
            "verification/verus/src/proof.rs",
            "verification/verus/src/owners.rs",
            "crates/kestrike/src/arithmetic.rs",
        ]
    );
    let path = top.join("verification/verus/inventory.json");
    fs::remove_file(&path).expect("the inventory is removed");
    place(
        &top,
        &Text::from("verification/verus/inventory.json"),
        &text("[]\n"),
        &top,
        &placed.scratch.0,
    );
    let listed = read_document(&path).expect("the inventory reads");
    assert_eq!(
        source_digests(&listed)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Err("the inventory needs a sources map of digests and a rows list".to_owned())
    );
}
