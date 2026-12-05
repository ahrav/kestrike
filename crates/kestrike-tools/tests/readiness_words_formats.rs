//! A hand case holds the root block's version literals in the indexed runbooks to the committed
//! source; further cases hold its two scans, `root_version` and `stray_root_versions`, to texts
//! written here. The stray scan reads each runbook's text with its comments, and the check that a
//! named runbook writes the sealed literal reads the runbook through `readiness_words::document`.
//!
//! Each word the hand case compares with a committed file stands in the hand row `committed` of the
//! word table `formats`; the walking cases of the word tables check that table's other rows.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};

use kestrike_tools::classes::is_word;
use kestrike_tools::json::{self, Value};
use kestrike_tools::readiness as rd;
use kestrike_tools::text::Text;

use crate::readiness_access::scans::{
    array, committed, indexed_files, indexed_runbooks, member, pairs, string,
};
use crate::readiness_words::{
    Region, Table, cut, document, hand, hand_rows, table, without_comments,
};

const CASE: &str =
    "every_runbook_literal_of_a_root_version_above_this_builds_is_the_sealed_encodings";
const LABEL: &str = "committed";

/// The words of the hand row `committed`. `source` is the root block's source by its path from the
/// tree's top, `version` and `sealed` name its constants of this build's version and of the sealed
/// encoding, and `runbooks` are the file names under [`rd::RUNBOOKS`] that the hand case requires to
/// write the sealed literal in a code span; the moved-constant check expects the first of them.
struct HandRow {
    source: String,
    version: String,
    sealed: String,
    runbooks: Vec<String>,
}

fn formats() -> Table {
    table("formats").unwrap_or_else(|refused| panic!("{}", refused.join("\n")))
}

fn hand_row() -> HandRow {
    let formats = formats();
    let words = hand(&formats, CASE, LABEL).unwrap_or_else(|refused| panic!("{refused}"));
    let text = |key: &str| string(member(words, key, LABEL), LABEL).to_owned();
    let runbooks = array(member(words, "runbooks", LABEL), LABEL);
    assert!(
        !runbooks.is_empty(),
        "the hand row {LABEL} names no runbook"
    );
    HandRow {
        source: text("source"),
        version: text("version"),
        sealed: text("sealed"),
        runbooks: runbooks
            .iter()
            .map(|name| string(name, LABEL).to_owned())
            .collect(),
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
            hexadecimal.then_some(digits)?;
            u32::from_str_radix(digits, 16).ok()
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
    names: &HandRow,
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

/// `unsealed` returns the path of each runbook of `names` whose text, as `read` gives it, lacks
/// `literal` in a code span.
///
/// # Errors
///
/// `unsealed` returns the first error of `read` with the runbook's path.
fn unsealed(
    names: &[String],
    literal: &str,
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let mut lacking = Vec::new();
    for name in names {
        let path = format!("{}{name}", rd::RUNBOOKS);
        let text = read(&path).map_err(|reason| format!("{path}: {reason}"))?;
        if !text.contains(&format!("`{literal}`")) {
            lacking.push(path);
        }
    }
    Ok(lacking)
}

#[test]
fn every_runbook_literal_of_a_root_version_above_this_builds_is_the_sealed_encodings() {
    let names = hand_row();
    let source = committed(&names.source);
    let runbooks = indexed_runbooks(&indexed_files());
    assert_eq!(
        stray_root_versions(&source, &runbooks, &names),
        Ok(Vec::new())
    );
    let sealed = root_version(&source, &names.sealed).unwrap_or_else(|error| panic!("{error}"));
    let literal = format!("0x{sealed:04x}");
    for name in &names.runbooks {
        let path = format!("{}{name}", rd::RUNBOOKS);
        assert!(runbooks.contains_key(&path), "the index names no {path}");
    }
    assert_eq!(
        unsealed(&names.runbooks, &literal, &document),
        Ok(Vec::new())
    );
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

/// A sealed literal that stands only inside a comment of a runbook is absent from the text the
/// word tables' reader returns, so `unsealed` names the runbook. The literal in plain text and in a
/// fenced block satisfies the check, and a refusal of the reader reaches the caller with the path.
#[test]
fn a_sealed_literal_that_stands_in_a_comment_alone_leaves_its_runbook_unsealed() {
    let names = ["a.md".to_owned()];
    let path = format!("{}a.md", rd::RUNBOOKS);
    let over = |text: &str| {
        let text = text.to_owned();
        unsealed(&names, "0x8006", &move |read: &str| {
            without_comments(read, text.clone())
        })
    };
    for hidden in [
        "<!-- `0x8006` -->\n",
        "<!--\n`0x8006`\n-->\n",
        "The block\n<!-- `0x8006` -->\nis sealed.\n",
    ] {
        assert_eq!(over(hidden), Ok(vec![path.clone()]), "{hidden:?}");
    }
    for shown in [
        "`0x8006`\n",
        "```text\n<!-- `0x8006` -->\n```\n",
        "<!-- a note -->\nThe block `0x8006` is sealed.\n",
    ] {
        assert_eq!(over(shown), Ok(Vec::new()), "{shown:?}");
    }
    for beside in [
        "`0x8006` <!-- opens\ncloses -->\n",
        "The block <!-- `0x8006` --> is sealed.\n",
    ] {
        let refused = over(beside).expect_err("the reader refuses");
        assert!(
            refused.starts_with(&format!(
                "{path}: line 1 holds a comment's opener beside other text"
            )),
            "{refused}"
        );
    }
}

fn declarations(names: &HandRow, version: &str, sealed: &str) -> String {
    format!(
        "pub(crate) const {}: u16 = 0x{version};\npub(crate) const {}: u16 = 0x{sealed};\n",
        names.version, names.sealed
    )
}

fn written(texts: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs(texts).into_iter().collect()
}

#[test]
fn a_literal_above_the_version_is_stray_unless_it_is_the_sealed_one() {
    let names = hand_row();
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
    let lettered = declarations(&names, "800a", "800c");
    let spelled = written(&[("a.md", "0x800C 0x800b 0x800A 0x8009")]);
    assert_eq!(
        stray_root_versions(&lettered, &spelled, &names),
        Ok(pairs(&[("a.md", "0x800b")]))
    );
}

#[test]
fn a_literal_is_four_digits_behind_0x_that_no_word_character_follows() {
    let names = hand_row();
    let source = declarations(&names, "0001", "0002");
    let runbooks = written(&[
        (
            "a.md",
            "0x800e1 x0x8009, 0X8008 0x8007 0x8007 0x800A 0x800a_ 0x800c\u{e9} 0x800d\u{2192} 0x800b",
        ),
        ("b.md", "0x000b"),
        (
            "c.md",
            "0x000c\u{1c89} 0x0010\u{301} 0x0011\u{b2} 0x0012\u{203f}",
        ),
        (
            "d.md",
            "0x80g1 0x+801 0x801. 0x800\u{e9} 0x8000x801A 0x801a 0x000b 0x80",
        ),
    ]);
    let found = [
        ("a.md", "0x8007"),
        ("a.md", "0x8009"),
        ("a.md", "0x800A"),
        ("a.md", "0x800b"),
        ("a.md", "0x800d"),
        ("b.md", "0x000b"),
        ("c.md", "0x0010"),
        ("c.md", "0x0012"),
        ("d.md", "0x000b"),
        ("d.md", "0x801A"),
        ("d.md", "0x801a"),
    ];
    assert_eq!(
        stray_root_versions(&source, &runbooks, &names),
        Ok(pairs(&found))
    );
}

#[test]
fn a_root_version_is_the_first_whole_line_that_declares_its_constant() {
    let names = hand_row();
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
    let unsealed = format!("{head}8004;\n");
    let runbooks = written(&[("a.md", "0x8006")]);
    let unsealed = stray_root_versions(&unsealed, &runbooks, &names);
    assert!(unsealed.is_err_and(|error| error.contains(&names.sealed)));
}

#[test]
fn the_source_region_of_the_records_entries_row_gives_a_text_that_opens_with_its_mark() {
    let path = "crates/kestrike-tools/tests/readiness_words/tables/formats.json";
    let table = json::parse_unique(&committed(path)).expect("the table is JSON");
    let row = array(member(&table, "rows", path), path)
        .iter()
        .find(|row| {
            matches!(row, Value::Object(row) if row.get("each").is_some())
                && string(member(row, "document", path), path) == rd::RECORD
        })
        .expect("an entries row reads the readiness record");
    let region = member(row, "region", path);
    let mark = string(&array(member(row, "in", path), path)[0], path).to_owned();
    let source = |value: Value| {
        let mut item = json::Object::new();
        item.insert("source", value);
        cut(&json::line(&Value::Object(item)), region)
    };
    let text = |words: &str| Value::String(Text::from(words));
    assert_eq!(source(text(&mark)), Ok(Region::Text(mark.clone())));
    let longer = format!("{mark}0");
    assert_eq!(source(text(&longer)), Ok(Region::Text(longer.clone())));
    assert!(source(text(&format!("x {mark}"))).is_err());
    assert!(source(Value::Array(vec![text(&mark)])).is_err());
    assert!(source(Value::Null).is_err());
}
