//! A hand case holds the root block's version literals in the indexed runbooks to the committed
//! source; further cases hold its two scans, `root_version` and `stray_root_versions`, to texts
//! written here.
//!
//! Each word the hand case compares with a committed file stands in the hand row `committed` of the
//! word table `formats`; the walking cases of the word tables check that table's other rows.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};

use kestrike_tools::classes::is_word;
use kestrike_tools::json::Value;
use kestrike_tools::readiness as rd;

use crate::readiness_access::scans::{indexed_files, indexed_runbooks};
use crate::readiness_words::{Table, document, hand, hand_rows, table};

const CASE: &str =
    "every_runbook_literal_of_a_root_version_above_this_builds_is_the_sealed_encodings";
const LABEL: &str = "committed";

/// The words of the hand row `committed`. `source` is the root block's source by its path from the
/// tree's top, `version` and `sealed` name its constants of this build's version and of the sealed
/// encoding, and `runbooks` are the file names under [`rd::RUNBOOKS`] that write the sealed literal.
struct Committed {
    source: String,
    version: String,
    sealed: String,
    runbooks: Vec<String>,
}

fn formats() -> Table {
    table("formats").unwrap_or_else(|refused| panic!("{}", refused.join("\n")))
}

fn committed() -> Committed {
    let formats = formats();
    let words = hand(&formats, CASE, LABEL).unwrap_or_else(|refused| panic!("{refused}"));
    let member = |key: &str| match words {
        Value::Object(words) => words
            .get(key)
            .unwrap_or_else(|| panic!("the hand row {LABEL} holds no {key}")),
        _ => panic!("the hand row {LABEL} holds no object"),
    };
    let text = |value: &Value| match value {
        Value::String(text) => text
            .to_str()
            .unwrap_or_else(|| panic!("{value:?} holds a lone surrogate"))
            .to_owned(),
        _ => panic!("{value:?} is no text"),
    };
    let runbooks = match member("runbooks") {
        Value::Array(names) if !names.is_empty() => names.iter().map(text).collect(),
        other => panic!("the runbooks {other:?} are no list of names"),
    };
    Committed {
        source: text(member("source")),
        version: text(member("version")),
        sealed: text(member("sealed")),
        runbooks,
    }
}

/// `root_version` parses the four hexadecimal digits of the first line of `source`, split at line
/// feeds, that equals `pub(crate) const <name>: u16 = 0x<digits>;`.
///
/// # Errors
///
/// `root_version` returns an error naming `name` if no line matches.
fn root_version(source: &str, name: &str) -> Result<u32, String> {
    let head = format!("pub(crate) const {name}: u16 = 0x");
    source
        .split('\n')
        .find_map(|line| {
            let digits = line.strip_prefix(head.as_str())?.strip_suffix(';')?;
            let hexadecimal =
                digits.len() == 4 && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
            hexadecimal.then(|| u32::from_str_radix(digits, 16).ok())?
        })
        .ok_or_else(|| format!("no line of the source declares {name} as `{head}<four digits>;`"))
}

/// `literals` returns the distinct texts of `0x` and four hexadecimal digits in `text` that no
/// [`is_word`] character follows, in byte order. A literal starts at any `0x`, whatever precedes it.
fn literals(text: &str) -> BTreeSet<&str> {
    text.match_indices("0x")
        .filter_map(|(at, _)| {
            let literal = text.get(at..at + 6)?;
            let digits = literal[2..].bytes().all(|byte| byte.is_ascii_hexdigit());
            let ended = !text[at + 6..].chars().next().is_some_and(is_word);
            (digits && ended).then_some(literal)
        })
        .collect()
}

/// `stray_root_versions` returns, for each runbook of `runbooks` in path order, each literal of
/// [`literals`] whose value is above the constant `names.version` of `source` and differs from the
/// constant `names.sealed`, as a `(path, literal)` pair.
///
/// # Errors
///
/// `stray_root_versions` returns the error of [`root_version`] for either constant.
fn stray_root_versions(
    source: &str,
    runbooks: &BTreeMap<String, String>,
    names: &Committed,
) -> Result<Vec<(String, String)>, String> {
    let version = root_version(source, &names.version)?;
    let sealed = root_version(source, &names.sealed)?;
    let stray = |literal: &&str| {
        u32::from_str_radix(&literal[2..], 16).is_ok_and(|value| value > version && value != sealed)
    };
    Ok(runbooks
        .iter()
        .flat_map(|(file, text)| {
            let found = literals(text).into_iter().filter(stray);
            found.map(|literal| (file.clone(), literal.to_owned()))
        })
        .collect())
}

#[test]
fn every_runbook_literal_of_a_root_version_above_this_builds_is_the_sealed_encodings() {
    let names = committed();
    let source =
        document(&names.source).unwrap_or_else(|error| panic!("{}: {error}", names.source));
    let runbooks = indexed_runbooks(&indexed_files());
    assert_eq!(
        stray_root_versions(&source, &runbooks, &names),
        Ok(Vec::new())
    );
    let sealed = root_version(&source, &names.sealed).unwrap_or_else(|error| panic!("{error}"));
    let literal = format!("0x{sealed:04x}");
    for name in &names.runbooks {
        let path = format!("{}{name}", rd::RUNBOOKS);
        let text = (runbooks.get(&path)).unwrap_or_else(|| panic!("the index names no {path}"));
        assert!(text.contains(&format!("`{literal}`")), "{path}: {literal}");
    }
    let declared = |value: u32| format!("const {}: u16 = 0x{value:04x};", names.sealed);
    let moved = source.replace(&declared(sealed), &declared(sealed + 1));
    assert_ne!(moved, source);
    let first = format!("{}{}", rd::RUNBOOKS, names.runbooks[0]);
    let stray =
        stray_root_versions(&moved, &runbooks, &names).unwrap_or_else(|error| panic!("{error}"));
    assert!(stray.contains(&(first, literal)), "{stray:?}");
}

#[test]
fn the_hand_rows_of_the_formats_table_are_the_ones_this_file_reads() {
    assert_eq!(hand_rows(&formats()), [(CASE, LABEL)]);
}

fn declarations(names: &Committed, version: &str, sealed: &str) -> String {
    format!(
        "pub(crate) const {}: u16 = 0x{version};\npub(crate) const {}: u16 = 0x{sealed};\n",
        names.version, names.sealed
    )
}

fn written(texts: &[(&str, &str)]) -> BTreeMap<String, String> {
    let pairs = texts
        .iter()
        .map(|(file, text)| ((*file).to_owned(), (*text).to_owned()));
    pairs.collect()
}

fn pairs(found: &[(&str, &str)]) -> Vec<(String, String)> {
    let pairs = found
        .iter()
        .map(|(file, literal)| ((*file).to_owned(), (*literal).to_owned()));
    pairs.collect()
}

#[test]
fn a_literal_above_the_version_is_stray_unless_it_is_the_sealed_one() {
    let names = committed();
    let source = declarations(&names, "8004", "8005");
    let runbooks = written(&[("a.md", "`0x8003`, `0x8004`, `0x8005` and `0x8006`")]);
    assert_eq!(
        stray_root_versions(&source, &runbooks, &names),
        Ok(pairs(&[("a.md", "0x8006")]))
    );
    let sealed = declarations(&names, "8004", "8006");
    assert_eq!(
        stray_root_versions(&sealed, &runbooks, &names),
        Ok(pairs(&[("a.md", "0x8005")]))
    );
}

#[test]
fn a_literal_is_four_digits_behind_0x_that_no_word_character_follows() {
    let names = committed();
    let source = declarations(&names, "0001", "0002");
    let runbooks = written(&[
        ("b.md", "0x000b"),
        ("c.md", "0x000c\u{1c89}"),
        (
            "a.md",
            "0x80071 x0x8007, 0x8007 0x800A 0x800a_ 0x800c\u{e9} 0x800d\u{2192} 0x800b",
        ),
    ]);
    let found = [
        ("a.md", "0x8007"),
        ("a.md", "0x800A"),
        ("a.md", "0x800b"),
        ("a.md", "0x800d"),
        ("b.md", "0x000b"),
    ];
    assert_eq!(
        stray_root_versions(&source, &runbooks, &names),
        Ok(pairs(&found))
    );
}

#[test]
fn a_root_version_is_the_first_whole_line_that_declares_its_constant() {
    let names = committed();
    let head = format!("pub(crate) const {}: u16 = 0x", names.version);
    let lines = [
        format!(" {head}8001;"),
        format!("{head}8002; "),
        format!("{head}803;"),
        format!("{head}80003;"),
        format!("{head}80aF;"),
        format!("{head}8004;"),
    ];
    assert_eq!(root_version(&lines.join("\n"), &names.version), Ok(0x80af));
    let refused = root_version(&lines[..4].join("\n"), &names.version);
    assert!(refused.is_err_and(|error| error.contains(&names.version)));
    let unwritten = stray_root_versions("", &BTreeMap::new(), &names);
    assert!(unwritten.is_err_and(|error| error.contains(&names.version)));
}
