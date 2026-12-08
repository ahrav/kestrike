use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::{
    Document, Given, check_inventory, checked, digested, named as source_named, read_document,
    read_later, scanned_sources, shape, source_digests, sources, text as source_held, trusted,
};
use crate::environ::Environ;
use crate::genmc::refusal::Error;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;
use crate::verus::command::command;
use crate::verus::command::tests::{CUT, at, bytes, count, items, members, script_blob, utf8};
use crate::verus::declaration::source_names;

/// The commit whose scripts the recorder ran to write the rows.
const RECORDED_AT: &str = "abdebca490414bdcab5b85ce606e2915a0f6ac1e";

/// The files the recorder takes from [`RECORDED_AT`], in the order the document's head names them.
const SCRIPTS: [&str; 2] = ["scripts/judge-verus.py", "scripts/judge-rc11.py"];

const DECLARATION: &str = "verification/verus/expected.json";
const INVENTORY: &str = "verification/verus/inventory.json";
const OWNERS: &str = "verification/verus/src/owners.rs";

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("inventory_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn bytes_of<'d>(documents: &[&'d Document]) -> Given<'d> {
    documents
        .iter()
        .filter_map(|document| document.held())
        .collect()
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
    let (top, parent) = (top.display().to_string(), parent.display().to_string());
    text.replace("{top}", &top).replace("{parent}", &parent)
}

/// `content` returns the bytes of a file spec: a text with `{top}` and `{parent}` filled, an object
/// whose one member `hex` spells the bytes, or one whose member `parts` repeats each text its count of
/// times.
fn content(spec: &Value, top: &Path, parent: &Path) -> Vec<u8> {
    if let Value::String(_) = spec {
        let text = utf8(spec);
        let shown = parent.display().to_string();
        assert!(
            !(text.contains("{top}") || text.contains("{parent}"))
                || !shown.contains(|c: char| c == '"' || c == '\\' || u32::from(c) < 0x20),
            "{shown} holds a character that a JSON string escapes"
        );
        return filled(text, top, parent).into_bytes();
    }
    bytes(spec)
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

/// `raised` is the start of the last line of the traceback a row records: the symlink loop of the
/// package root for a `reads-` row, and the interpreter's recursion limit for a nested document.
fn raised(name: &str) -> &'static str {
    if name.starts_with("reads-") {
        "RuntimeError: Symlink loop from "
    } else {
        "RecursionError: "
    }
}

/// The escape the script's `repr` writes for U+0378, which Unicode 13.0 leaves unassigned.
const UNASSIGNED: &str = "\\u0378";

/// `held` uses the row's `differs` value to compare `entry` with the recorded result: `o` and `l`
/// compare the converted OS error; `w` requires both lines to start with `kept` and the entry's standard error to
/// equal `line`; `t` requires a recorded traceback that ends in the exception [`raised`] names and the
/// entry's standard error equal to `line`, both with exit 1 and empty standard output; `n` requires
/// that traceback with exit 1 and the entry's refusal `line` with exit 2; `v` requires the row's
/// `entry` member to differ from the recorded result and to equal `entry`; `r` requires the recorded
/// standard error to hold [`UNASSIGNED`] and `entry` to equal the recorded result with U+0378 in its
/// place.
fn held(row: &Object, entry: &Ended) -> bool {
    let recorded = ended(row);
    let raised = recorded.exit == 1
        && recorded.stdout.is_empty()
        && recorded.stderr.starts_with(TRACEBACK)
        && recorded
            .stderr
            .lines()
            .last()
            .is_some_and(|last| last.starts_with(raised(utf8(at(row, "name")))));
    let refused = |stderr: String| Ended {
        exit: 2,
        stdout: String::new(),
        stderr,
    };
    match row.get("differs").map(utf8) {
        None => *entry == recorded,
        Some("o" | "l") => {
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
            raised
                && *entry
                    == Ended {
                        exit: 1,
                        stdout: String::new(),
                        stderr: utf8(at(row, "line")).to_owned(),
                    }
        }
        Some("n") => raised && *entry == refused(utf8(at(row, "line")).to_owned()),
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
/// beyond what the row's `differs` value permits. Where [`OPENS_MODE_000`] holds, a row that sets a
/// mode prints a note and passes, since the recorded refusal of its read needs a process that a mode
/// of 000 stops.
fn mismatch(row: &Object) -> Option<String> {
    let moded = files(row)
        .iter()
        .any(|(_, spec)| matches!(spec, Value::Object(spec) if spec.get("mode").is_some()));
    if moded && *OPENS_MODE_000 {
        eprintln!(
            "{}: this process opens a file of mode 000",
            utf8(at(row, "name"))
        );
        return None;
    }
    let entry = entered(row);
    (!held(row, &entry)).then(|| format!("{}: {entry:?}", utf8(at(row, "name"))))
}

/// `OPENS_MODE_000` is whether this process opens for reading a file it made with mode 000, as a
/// process of root or with `CAP_DAC_OVERRIDE` does.
static OPENS_MODE_000: LazyLock<bool> = LazyLock::new(|| {
    let scratch = Scratch::new("verus-inventory-mode");
    let path = scratch.0.join("closed");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o000)
        .open(&path)
        .expect("the file is made");
    fs::File::open(&path).is_ok()
});

macro_rules! rules {
    ($($case:ident: [$($pattern:literal),* $(,)?],)*) => {
        const RULES: &[(&str, &[&str])] = &[$((stringify!($case), &[$($pattern),*])),*];
        $(
            #[test]
            fn $case() {
                holds(&[$($pattern),*]);
            }
        )*
    };
}

rules! {
    the_inventory_has_its_shape: ["shape-*"],
    each_declared_source_has_a_digest_and_each_digest_a_row: ["rows-declared-source-without-a-digest", "rows-least-undigested-declared-source", "rows-digest-no-row-names", "rows-least-orphaned-digest", "reads-dotted-name-undigested"],
    each_digested_source_is_a_regular_file_of_its_digest: ["inventory-stale-*", "inventory-digested-source-*", "inventory-two-names-of-one-path-*", "rows-stale-digest-of-the-trusted-source", "reads-dotted-name-stale", "reads-digested-source-a-looping-link", "reads-absolute-digested-name", "utf8-digested-source-no-row-scans", "names-digested-*", "reads-digested-source-unreadable", "reads-declaration-with-*"],
    each_row_has_a_known_class_and_a_digested_source: ["rows-trusted-unknown-class", "rows-row-names-an-undigested-source", "rows-class-checked-ahead-of-the-digest", "rows-class-in-another-case", "rows-class-unassigned"],
    a_trusted_quote_names_one_occurrence_of_its_text: ["rows-trusted-quotes-*", "quotes-text-occurs-twice", "quotes-one-of-two-escapes-quoted", "quotes-the-one-occurrence-passes", "quotes-occurrences-counted-without-overlap", "quotes-a-quote-across-lines-and-a-crlf", "quotes-a-quote-that-holds-a-surrogate", "quotes-span-of-another-source-exempts-nothing", "quotes-unquoted-escape-ahead-of-a-quoted-one", "quotes-ending-inside-an-escape", "quotes-starting-inside-an-escape"],
    a_span_counts_code_points_of_the_decoded_text: ["quotes-span-counts-*"],
    every_escape_form_outside_a_trusted_row_is_refused: ["forms-*"],
    a_strict_form_is_refused_inside_a_trusted_quote: ["quotes-package-*", "quotes-nested-*", "quotes-production-*", "words-strict-*", "words-quoted-form-at-the-end-of-the-text"],
    comments_are_no_code_and_literals_keep_their_reading: ["comments-*", "literals-*", "returns-*", "lexer-*"],
    an_escape_stands_at_a_word_boundary_of_python_3_9: ["words-letter-*", "words-underscore-ahead", "words-digit-ahead", "words-accented-letter-ahead", "words-superscript-*", "words-combining-*", "words-refused-candidate-resumes-behind-its-start", "words-refused-candidate-holds-a-standing-form"],
    white_space_is_that_of_python: ["words-no-break-space-inside-axiom-fn", "words-file-separator-ahead-of-the-bracket", "words-line-separator-inside-not", "words-zero-width-space-is-no-space", "words-next-line-inside-verifier", "words-line-stripped-of-next-lines", "words-left-to-right-mark-inside-verifier-passes", "words-right-to-left-mark-inside-axiom-fn-passes", "words-space-inside-verifier"],
    a_source_outside_utf8_is_refused_by_its_joined_path: ["utf8-scanned-source", "utf8-trusted-source", "utf8-production-source", "utf8-trusted-source-ahead-of-a-stale-text", "reads-dotted-name-outside-utf8", "names-declared-by-surrogates-outside-utf8"],
    the_declaration_is_checked_first: ["declaration-*"],
    the_credited_names_are_checked_over_the_scanned_texts: ["names-absent-function", "names-missing-module", "map-*", "names-package-root-absent", "names-a-prefix-of-a-function"],
    the_scanned_sources_are_the_package_s_and_the_declared_ones: ["reads-dotted-name-passes", "reads-declared-*", "reads-package-*", "reads-absolute-declared-name-scanned", "reads-walk-*", "names-package-source-byte-outside-utf8", "names-declared-by-surrogates-escape", "names-declared-by-surrogates-unclosed-comment"],
    the_checks_refuse_in_the_script_s_order: ["order-*"],
    spans_and_sources_are_keyed_by_the_resolved_path: ["keys-*"],
    a_document_nested_past_256_levels_is_refused: ["nesting-*", "deep-*"],
    a_matching_tree_passes_with_one_line_on_standard_output: ["inventory-base-tree-passes", "inventory-digested-declaration-read-once-passes", "rows-each-class-passes"],
}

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

fn rule(patterns: &[&str]) -> Vec<&'static Object> {
    patterns.iter().flat_map(|pattern| named(pattern)).collect()
}

fn holds(patterns: &[&str]) {
    let failed: Vec<String> = rule(patterns).into_iter().filter_map(mismatch).collect();
    assert!(failed.is_empty(), "{} rows fail: {failed:#?}", failed.len());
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
        .flat_map(|(_, patterns)| rule(patterns))
        .map(|row| utf8(at(row, "name")))
        .collect();
    assert_eq!(ruled, names);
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
            "deep-declaration-repeated-995-levels",
            &[(
                "stderr",
                replaced(
                    "deep-declaration-repeated-995-levels",
                    "stderr",
                    "RecursionError: ",
                    "ValueError: ",
                ),
            )],
        ),
        altered(
            "deep-inventory-unclosed-995-levels",
            &[(
                "stderr",
                replaced(
                    "deep-inventory-unclosed-995-levels",
                    "stderr",
                    "RecursionError: ",
                    "ValueError: ",
                ),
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
    assert!(utf8(at(head, "annotator")).contains("doc[\"recorded\"][\"differs\"]"));
    assert!(utf8(at(head, "invocation")).starts_with("env -i /usr/bin/python3 -I -B RECORDER"));
    assert!(utf8(at(head, "invocation")).contains(" ANNOTATOR RAW > DOCUMENT"));
    let letters: Vec<&str> = members(at(head, "differs"))
        .iter()
        .map(|(letter, _)| letter.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(letters, ["o", "w", "t", "r", "n", "v", "l"]);
    let mut counts = BTreeMap::new();
    for row in rows() {
        let letter = row.get("differs").map_or("", utf8);
        assert!(letter.is_empty() || letters.contains(&letter), "{row:?}");
        *counts.entry(letter).or_insert(0_usize) += 1;
    }
    assert_eq!(
        counts.into_iter().collect::<Vec<_>>(),
        [
            ("", 307),
            ("l", 1),
            ("n", 4),
            ("o", 8),
            ("r", 2),
            ("t", 22),
            ("v", 22),
            ("w", 11)
        ]
    );
}

/// While `scripts/judge-verus.py` stands, `scripts/judge-rc11.py` stands too, with the blob the
/// document's head names.
#[test]
fn each_recorded_script_is_the_checkout_s_script_while_it_stands() {
    let scripts = members(at(head(), "scripts"));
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

/// `digested` takes the declaration's digest from the bytes its `Document` holds, and `trusted` and
/// `text` take a kept source's text from the bytes `digested` read. After both files are replaced, a
/// second `digested` over the same documents passes the declaration and refuses the changed trusted
/// source, and `trusted` still finds the quote the first read held. The control arm keeps no bytes, so
/// `trusted` reads the replaced source and refuses its quote.
#[test]
fn each_digest_quote_and_scan_is_of_the_bytes_of_one_read() {
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let declaration = read_document(&top.join(DECLARATION)).expect("the declaration reads");
    let inventory = read_document(&top.join(INVENTORY)).expect("the inventory reads");
    let (digests, rows) = shape(inventory.value()).expect("the inventory has its shape");
    let names: HashSet<&Text> = digests.iter().map(|(name, _)| name).collect();
    let documents = [&declaration, &inventory];
    let (mut texts, _) =
        digested(&top, digests, &bytes_of(&documents), |_| true).expect("the digests match");
    let (mut unkept, _) =
        digested(&top, digests, &bytes_of(&documents), |_| false).expect("the digests match");
    for (name, replacement) in [
        (
            DECLARATION,
            declaration
                .text
                .replace("\"verified\": 1", "\"verified\": 2"),
        ),
        (OWNERS, "pub fn handoff() {}\n".to_owned()),
    ] {
        fs::remove_file(top.join(name)).expect("the file is removed");
        place(
            &top,
            &Text::from(name),
            &text(&replacement),
            &top,
            &placed.scratch.0,
        );
    }
    let changed = |name: &str| {
        Err(format!(
            "inventory source {name} changed since its digest was reviewed"
        ))
    };
    let again = |documents: &[&Document]| {
        digested(&top, digests, &bytes_of(documents), |_| true)
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    assert_eq!(again(&documents), changed(OWNERS));
    let fresh = read_document(&top.join(DECLARATION)).expect("the declaration reads");
    assert_eq!(again(&[&fresh, &inventory]), changed(DECLARATION));
    assert!(trusted(&top, &names, &rows, &mut texts).is_ok());
    let owners = source_named(&top, &Text::from(OWNERS)).expect("the name encodes");
    assert_eq!(
        source_held(&mut texts, &owners).expect("the text is held"),
        "#[verifier::external]\npub fn handoff() {}\n"
    );
    assert_eq!(
        trusted(&top, &names, &rows, &mut unkept)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Err(format!(
            "trusted row owners::handoff quotes text absent from {OWNERS}"
        ))
    );
}

/// Where `Document::regular` is false, `digested` looks the declaration's name up under `top` again,
/// and with the file removed it refuses the digest. The control arm, the same document with `regular`
/// true as read, passes.
#[test]
fn a_document_gives_its_bytes_only_from_a_regular_file() {
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let mut declaration = read_document(&top.join(DECLARATION)).expect("the declaration reads");
    let inventory = read_document(&top.join(INVENTORY)).expect("the inventory reads");
    let (digests, _) = shape(inventory.value()).expect("the inventory has its shape");
    fs::remove_file(top.join(DECLARATION)).expect("the declaration is removed");
    let checked = |declaration: &Document| {
        digested(&top, digests, &bytes_of(&[declaration, &inventory]), |_| {
            true
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
    };
    assert_eq!(checked(&declaration), Ok(()));
    declaration.regular = false;
    assert_eq!(
        checked(&declaration),
        Err(format!(
            "inventory source {DECLARATION} changed since its digest was reviewed"
        ))
    );
    place(
        &top,
        &Text::from(DECLARATION),
        &text(&declaration.text),
        &top,
        &placed.scratch.0,
    );
    assert_eq!(checked(&declaration), Ok(()));
}

/// `read_document` parses a pipe's text and sets `Document::regular` to false; a regular file with the
/// same text gives the same value with `regular` true.
#[test]
fn read_document_marks_a_document_read_from_a_pipe() {
    let (reader, mut writer) = std::io::pipe().expect("the pipe is made");
    writer
        .write_all(b"{\"rows\": []}\n")
        .expect("the pipe takes the text");
    drop(writer);
    let path = PathBuf::from(format!("/proc/self/fd/{}", reader.as_raw_fd()));
    let piped = read_document(&path).expect("the pipe reads");
    assert!(!piped.regular);
    drop(reader);
    let scratch = Scratch::new("verus-inventory");
    place(
        &scratch.0,
        &Text::from("inventory.json"),
        &text("{\"rows\": []}\n"),
        &scratch.0,
        &scratch.0,
    );
    let file = read_document(&scratch.0.join("inventory.json")).expect("the file reads");
    assert!(file.regular);
    assert_eq!(piped.value(), file.value());
}

/// The value parses from the packet's first 32 bytes alone, so the refusal of the `x` behind it shows
/// that `read_document` read the whole packet.
#[cfg(target_os = "linux")]
#[test]
fn read_document_reads_a_packet_of_a_pipe_whole() {
    use std::os::fd::{FromRawFd, OwnedFd};
    let mut ends = [0; 2];
    // SAFETY: `pipe2` writes two descriptors into `ends`, an array of two `c_int` that outlives the call.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_DIRECT | libc::O_CLOEXEC) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `pipe2` returned 0, so each of `ends` is an open descriptor that nothing else owns.
    let (reader, writer) =
        unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    let document = format!("{{\"sources\": {{}}, \"rows\": []}}{}x", " ".repeat(10));
    fs::File::from(writer)
        .write_all(document.as_bytes())
        .expect("the packet is written");
    let path = PathBuf::from(format!("/proc/self/fd/{}", reader.as_raw_fd()));
    assert_eq!(
        read_document(&path)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Err(format!(
            "unreadable {}: text after the value at byte 37",
            path.display()
        ))
    );
    drop(reader);
}

#[test]
fn checked_takes_the_declaration_s_digest_from_its_one_read() {
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let listed = fs::read_to_string(top.join(INVENTORY)).expect("the inventory reads");
    let quoted = listed.replacen(
        "\"rows\": [",
        r#""rows": [{"item": "the declaration's count", "class": "trusted", "source": "verification/verus/expected.json", "text": "\"verified\": 1"},"#,
        1,
    );
    assert_ne!(quoted, listed);
    fs::remove_file(top.join(INVENTORY)).expect("the file is removed");
    place(
        &top,
        &Text::from(INVENTORY),
        &text(&quoted),
        &top,
        &placed.scratch.0,
    );
    let declaration = read_document(&top.join(DECLARATION)).expect("the declaration reads");
    let inventory = read_document(&top.join(INVENTORY)).expect("the inventory reads");
    let replacement = declaration
        .text
        .replace("\"verified\": 1", "\"verified\": 2");
    fs::remove_file(top.join(DECLARATION)).expect("the file is removed");
    place(
        &top,
        &Text::from(DECLARATION),
        &text(&replacement),
        &top,
        &placed.scratch.0,
    );
    assert_eq!(
        checked(&top, &declaration, &inventory).map_err(|error| error.to_string()),
        Ok(())
    );
    assert_eq!(
        check_inventory(&top).map_err(|error| error.to_string()),
        Err("inventory source verification/verus/expected.json changed since its digest was reviewed".to_owned())
    );
}

/// The write lease on `crates/kestrike/src/arithmetic.rs`, the first digested name that `checked`
/// opens, holds `checked` at that open until the case makes `late.rs` under the package and drops the
/// lease, so `late.rs` stands in the package's listing for the scan and in none made before the open.
/// The lease stands 100 ms past `late.rs`, ten retries of `leased`, so `checked` passes only by
/// opening the file again. `F_SETOWN` with owner 0 suppresses lease-break signal delivery.
#[cfg(target_os = "linux")]
#[test]
fn the_scan_lists_the_package_again_behind_a_digest_s_wait() {
    use std::os::fd::AsRawFd;
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let declaration = read_document(&top.join(DECLARATION)).expect("the declaration reads");
    let inventory = read_document(&top.join(INVENTORY)).expect("the inventory reads");
    let held =
        fs::File::open(top.join("crates/kestrike/src/arithmetic.rs")).expect("the source opens");
    let fd = held.as_raw_fd();
    // SAFETY: `fd` is the open descriptor of `held`, which outlives each `fcntl` call on it.
    unsafe {
        assert_eq!(
            libc::fcntl(fd, libc::F_SETLEASE, libc::F_WRLCK),
            0,
            "{}",
            std::io::Error::last_os_error()
        );
        assert_eq!(
            libc::fcntl(fd, libc::F_SETOWN, 0),
            0,
            "{}",
            std::io::Error::last_os_error()
        );
    }
    let result = std::thread::scope(|scope| {
        let checking = scope
            .spawn(|| checked(&top, &declaration, &inventory).map_err(|error| error.to_string()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        // SAFETY: `fd` is the open descriptor of `held`, which outlives this `fcntl` call.
        while unsafe { libc::fcntl(fd, libc::F_GETLEASE) } == libc::F_WRLCK {
            assert!(
                std::time::Instant::now() < deadline,
                "the open breaks the lease within 10 s"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        place(
            &top,
            &Text::from("verification/verus/src/late.rs"),
            &text("fn late() { assume(false); }\n"),
            &top,
            &placed.scratch.0,
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
        // SAFETY: `fd` is the open descriptor of `held`, which outlives this `fcntl` call.
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETLEASE, libc::F_UNLCK) },
            0
        );
        checking.join().expect("the check returns")
    });
    drop(held);
    assert_eq!(
        result,
        Err(format!(
            "{}/verification/verus/src/late.rs:1 escapes verification outside the trust inventory: fn late() {{ assume(false); }}",
            top.display()
        ))
    );
}

/// The test creates `late.rs` after `broken(&first)` returns and replaces its contents after
/// `broken(&second)` returns. `checked` rejects the replacement because its bytes differ from the
/// reviewed digest.
#[test]
fn a_source_the_scan_lists_late_is_read_against_its_checked_digest() {
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let late = "verification/verus/src/late.rs";
    let digest = crate::python::hexdigest(b"fn late() {}\n");
    let document = fs::read_to_string(top.join(INVENTORY)).expect("the inventory reads");
    let document = document
        .replacen(
            "\"sources\": {\n",
            &format!("\"sources\": {{\n  \"{late}\": \"{digest}\",\n"),
            1,
        )
        .replacen(
            "\"rows\": [\n",
            &format!(
                "\"rows\": [\n  {{\"item\": \"late::late\", \"class\": \"tested\", \"source\": \"{late}\"}},\n"
            ),
            1,
        );
    fs::remove_file(top.join(INVENTORY)).expect("the inventory is removed");
    fs::write(top.join(INVENTORY), document).expect("the inventory is written");
    let declaration = read_document(&top.join(DECLARATION)).expect("the declaration reads");
    let inventory = read_document(&top.join(INVENTORY)).expect("the inventory reads");
    let leased = |name: &str| {
        let held = fs::File::open(top.join(name)).expect("the source opens");
        // SAFETY: the descriptor is that of `held`, which outlives each `fcntl` call on it.
        unsafe {
            assert_eq!(
                libc::fcntl(held.as_raw_fd(), libc::F_SETLEASE, libc::F_WRLCK),
                0,
                "{}",
                std::io::Error::last_os_error()
            );
            assert_eq!(libc::fcntl(held.as_raw_fd(), libc::F_SETOWN, 0), 0);
        }
        held
    };
    let broken = |held: &fs::File| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        // SAFETY: the descriptor is that of `held`, which outlives this `fcntl` call.
        while unsafe { libc::fcntl(held.as_raw_fd(), libc::F_GETLEASE) } == libc::F_WRLCK {
            assert!(
                std::time::Instant::now() < deadline,
                "the open breaks the lease within 10 s"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let released = |held: fs::File| {
        // SAFETY: the descriptor is that of `held`, which outlives this `fcntl` call.
        let unlocked = unsafe { libc::fcntl(held.as_raw_fd(), libc::F_SETLEASE, libc::F_UNLCK) };
        assert_eq!(unlocked, 0);
    };
    let first = leased("crates/kestrike/src/arithmetic.rs");
    let second = leased("verification/verus/src/proof.rs");
    let written = |body: &str| {
        let path = top.join(late);
        if fs::symlink_metadata(&path).is_ok() {
            fs::remove_file(&path).expect("the source is removed");
        }
        place(
            &top,
            &Text::from(late),
            &text(body),
            &top,
            &placed.scratch.0,
        );
    };
    let result = std::thread::scope(|scope| {
        let checking = scope
            .spawn(|| checked(&top, &declaration, &inventory).map_err(|error| error.to_string()));
        broken(&first);
        written("fn late() {}\n");
        released(first);
        broken(&second);
        written("fn late() { assume(false); }\n");
        released(second);
        checking.join().expect("the check returns")
    });
    assert_eq!(
        result,
        Err(format!(
            "inventory source {late} changed since its digest was reviewed"
        ))
    );
}

#[test]
fn digested_keeps_the_bytes_of_the_listed_sources_alone() {
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let hidden = placed.scratch.0.join("hidden");
    DirBuilder::new()
        .mode(0o700)
        .create(&hidden)
        .expect("the directory is made");
    let large = "\n".repeat(65_537);
    place(
        &hidden,
        &Text::from("x.rs"),
        &text(&large),
        &top,
        &placed.scratch.0,
    );
    symlink(&hidden, top.join("verification/verus/src/linked")).expect("the link is made");
    let declaration = read_document(&top.join(DECLARATION)).expect("the declaration reads");
    let inventory = read_document(&top.join(INVENTORY)).expect("the inventory reads");
    let (_, rows) = shape(inventory.value()).expect("the inventory has its shape");
    let names = source_names(declaration.value()).expect("the declaration names its sources");
    let listed = sources(&top, declaration.value(), false).expect("the sources list");
    let kept = read_later(&top, &names, &rows, &listed);
    let behind = top.join("verification/verus/src/linked/x.rs");
    let proof = top.join("verification/verus/src/proof.rs");
    assert!(!kept.contains(behind.as_os_str()));
    assert!(kept.contains(proof.as_os_str()));
    let digests_of = |behind_digest: String| {
        json::parse(&format!(
            r#"{{"verification/verus/src/linked/x.rs": "{behind_digest}", "verification/verus/src/proof.rs": "{}"}}"#,
            crate::python::hexdigest(&fs::read(&proof).expect("the source reads"))
        ))
        .expect("JSON")
    };
    let digests = digests_of(crate::python::hexdigest(large.as_bytes()));
    let (texts, unkept) = digested(&top, members(&digests), &Given::new(), |path| {
        kept.contains(path.as_os_str())
    })
    .expect("the digests match");
    assert!(!texts.contains_key(behind.as_os_str()));
    assert_eq!(
        unkept.get(behind.as_os_str()),
        Some(&(
            crate::python::hexdigest(large.as_bytes()),
            Text::from("verification/verus/src/linked/x.rs")
        ))
    );
    assert!(texts.contains_key(proof.as_os_str()));
    let first_block = digests_of(crate::python::hexdigest(&large.as_bytes()[..65_536]));
    assert_eq!(
        digested(&top, members(&first_block), &Given::new(), |path| {
            kept.contains(path.as_os_str())
        })
        .map(|_| ())
        .map_err(|error| error.to_string()),
        Err(
            "inventory source verification/verus/src/linked/x.rs changed since its digest was reviewed"
                .to_owned()
        )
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
    let names: Vec<(String, String)> = source_digests(&inventory)
        .expect("the inventory has its shape")
        .iter()
        .map(|(name, digest)| (name.to_string(), utf8(digest).to_owned()))
        .collect();
    let recorded = members(at(row("inventory-base-tree-passes"), "files"));
    let recorded = json::parse(utf8(at(recorded, "verification/verus/inventory.json")))
        .expect("the recorded inventory is JSON");
    let spelled: Vec<(String, String)> = members(at(members(&recorded), "sources"))
        .iter()
        .map(|(name, digest)| (name.to_string(), utf8(digest).to_owned()))
        .collect();
    assert_eq!(
        names
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            DECLARATION,
            "verification/verus/src/lib.rs",
            "verification/verus/src/proof.rs",
            OWNERS,
            "crates/kestrike/src/arithmetic.rs",
        ]
    );
    assert_eq!(names, spelled);
    let path = top.join(INVENTORY);
    fs::remove_file(&path).expect("the inventory is removed");
    place(
        &top,
        &Text::from(INVENTORY),
        &text("[]\n"),
        &top,
        &placed.scratch.0,
    );
    let kept: Vec<(String, String)> = source_digests(&inventory)
        .expect("the inventory has its shape")
        .iter()
        .map(|(name, digest)| (name.to_string(), utf8(digest).to_owned()))
        .collect();
    assert_eq!(kept, spelled);
    let listed = read_document(&path).expect("the inventory reads");
    assert_eq!(
        source_digests(&listed)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Err("the inventory needs a sources map of digests and a rows list".to_owned())
    );
}

/// `scanned_sources` lists the package sources in Python's order of paths and then the declared names,
/// sorted, a repeated name twice and a package source again where the declaration names it.
#[test]
fn scanned_sources_lists_the_package_and_then_the_sorted_declared_names() {
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let declared = json::parse(
        r#"{"sources": ["crates/b.rs", "verification/verus/src/proof.rs", "crates/a.rs", "crates/b.rs"]}"#,
    )
    .expect("JSON");
    let listed: Vec<String> = scanned_sources(&top, &declared)
        .expect("the sources list")
        .into_iter()
        .map(|(path, spelled)| {
            assert_eq!(Text::from_os(path.as_os_str()), spelled);
            path.strip_prefix(&top)
                .expect("under the top")
                .to_str()
                .expect("UTF-8")
                .to_owned()
        })
        .collect();
    assert_eq!(
        listed,
        [
            "verification/verus/src/lib.rs",
            OWNERS,
            "verification/verus/src/proof.rs",
            "crates/a.rs",
            "crates/b.rs",
            "crates/b.rs",
            "verification/verus/src/proof.rs",
        ]
    );
}

/// A declared name that holds a surrogate outside U+DC80 to U+DCFF encodes to no bytes, and
/// `scanned_sources` refuses it with [`Error::Value`].
#[test]
fn scanned_sources_refuses_a_declared_name_that_encodes_to_no_bytes() {
    let placed = placed(row("inventory-base-tree-passes"));
    let top = placed.scratch.0.join("top");
    let declared = json::parse(r#"{"sources": ["\ud800.rs"]}"#).expect("JSON");
    match scanned_sources(&top, &declared) {
        Err(Error::Value(words)) => assert_eq!(words, "'\\ud800.rs' names no file"),
        other => panic!("{:?}", other.map(|_| ())),
    }
}
