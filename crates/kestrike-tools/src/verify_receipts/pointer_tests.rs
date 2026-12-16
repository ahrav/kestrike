//! The pointer rule's readers of the forms by which an entry names its record and of a path
//! below the checkout's top, and the option reader's abbreviations with the option `--ledger` in
//! its table.

use std::ffi::{OsStr, OsString};

use super::arguments::parse;
use super::pointer_links::{JUDGE_FORM, check, judge, linked, names_catalog, words};
use super::pointer_sides::plain;
use crate::args::Parsed;
use crate::json::{self, Object, Text, Value};

fn object(text: &str) -> Object {
    match json::parse(text) {
        Ok(Value::Object(members)) => members,
        other => panic!("{text} is no object: {other:?}"),
    }
}

/// A judge names its ledger, row, job and record in the one form of words, one space apart: a
/// form without the ledger, a further word, another order, an empty word, a word with a tab or
/// a control character, a word the command's reader takes as an option and a value that is no
/// text name nothing. The form a refusal states is the form the reader takes.
#[test]
fn a_judge_is_read_in_its_one_form_alone() {
    let form =
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m";
    let read = |text: &str| {
        let row = object(&format!(r#"{{"judge": "{text}"}}"#));
        let named = judge(&row)?;
        Some([named.ledger, named.row, named.job, named.record].join(" "))
    };
    assert_eq!(read(form).as_deref(), Some("a/l.json r quint m"));
    let stated = JUDGE_FORM
        .replace("<ledger path>", "a/l.json")
        .replace("<row id>", "r")
        .replace("<lane>", "quint")
        .replace("<record id>", "m");
    assert_eq!(stated, form);
    for other in [
        "scripts/tool.sh verify-receipts row --row r --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m --mutant",
        "scripts/tool.sh verify-receipts row --row r --ledger a/l.json --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record  m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record ",
        "bash scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger --base --row r --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record -m",
        "scripts/tool.sh verify-receipts rows --ledger a/l.json --row r --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --rows r --job quint --record m",
        r"scripts/tool.sh verify-receipts row --ledger a/l.json --row r\tx --job quint --record m",
        r"scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m\u0001",
        r"scripts/tool.sh verify-receipts row --ledger a/l.json --row r\u00a0x --job quint --record m",
    ] {
        assert_eq!(read(other), None, "{other}");
    }
    assert_eq!(judge(&object(r#"{"judge": 7}"#)), None);
}

/// A judge text of many spaces is cut into no more words than a judge holds and one, so its
/// reading costs what a judge's does, and it names nothing.
#[test]
fn a_text_of_many_spaces_is_cut_into_a_judge_s_count_of_words() {
    let spaces = " ".repeat(1 << 16);
    assert_eq!(words(&spaces).len(), 12);
    let form = "scripts/tool.sh verify-receipts row --ledger l --row r --job j --record m";
    assert_eq!(words(form).len(), 11);
    let long = format!("{form}{spaces}");
    assert_eq!(words(&long).len(), 12);
    assert_eq!(judge(&object(&format!(r#"{{"judge": "{long}"}}"#))), None);
}

/// A check names its job, record and commit in the lane form alone: a commit of 39, 41 or 64
/// digits or with a digit outside `0` to `9` and `a` to `f`, a missing part, a job that no
/// workflow's job name spells, a record id of two words and a value that is no text name
/// nothing.
#[test]
fn a_check_is_read_in_the_lane_form_alone() {
    let read = |text: &str| {
        let written = Value::String(text.into());
        let named = check(Some(&written))?;
        Some([named.job, named.record, named.commit].join(" "))
    };
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let whole = format!("quint:a-record@{commit}");
    assert_eq!(read(&whole), Some(format!("quint a-record {commit}")));
    let lane = format!("tag-compare-x86_64:a-record@{commit}");
    assert!(read(&lane).is_some(), "{lane}");
    for other in [
        &whole[..whole.len() - 1],
        &format!("{whole}0"),
        &whole.replace('f', "g"),
        &whole.to_uppercase(),
        &format!("quint:a-record@{commit}{}", &commit[..24]),
        &format!("quint@{commit}"),
        &format!(":a-record@{commit}"),
        &format!("quint:@{commit}"),
        &format!("manual review:a-record@{commit}"),
        &format!("quint.lane:a-record@{commit}"),
        &format!("quint:a record@{commit}"),
        "quint:a-record",
    ] {
        assert_eq!(read(other), None, "{other}");
    }
    assert_eq!(check(Some(&Value::Null)), None);
    assert_eq!(check(None), None);
}

/// A property links a record where its `intent.ref` opens with the catalog's path, a comma and
/// the word `record`, and names an id of one word behind them.
#[test]
fn a_property_links_a_record_by_the_one_form_of_its_intent_ref() {
    let linked_by = |named: &str| {
        let property = object(&format!(r#"{{"intent": {{"ref": "{named}"}}}}"#));
        linked(&property).map(str::to_owned)
    };
    let form = "verification/obligations.json, record a-record";
    assert_eq!(linked_by(form).as_deref(), Some("a-record"));
    for other in [
        "verification/obligations.json, record ",
        "verification/obligations.json, record a record",
        r"verification/obligations.json, record a\nrecord",
        "verification/obligations.json record a-record",
        "see verification/obligations.json, record a-record",
        "the owner's statement",
    ] {
        assert_eq!(linked_by(other), None, "{other}");
    }
    assert_eq!(linked(&object(r#"{"intent": "a text"}"#)), None);
}

/// A text names the catalog where it holds the catalog's path as a path of its own, and not
/// where that path is a part of another file's path or name.
#[test]
fn a_text_names_the_catalog_by_its_whole_path_alone() {
    for named in [
        "verification/obligations.json",
        "verification/obligations.json record a-record",
        "see verification/obligations.json, record a-record",
        "the catalog (verification/obligations.json).",
        "verification/obligations.json.",
        "verification/obligations.json.md and verification/obligations.json",
    ] {
        assert!(names_catalog(&Text::from(named)), "{named}");
    }
    for other in [
        "",
        "the owner's statement",
        "verification/obligations.json.md",
        "verification/obligations.jsonl",
        "verification/obligations.json/part",
        "verification/obligations.json-old",
        "docs/verification/obligations.json",
        "old-verification/obligations.json",
        "verification/obligations.jso",
    ] {
        assert!(!names_catalog(&Text::from(other)), "{other}");
    }
}

/// A path is taken in its one spelling below the checkout's top.
#[test]
fn a_path_below_the_top_has_one_spelling() {
    for path in ["a", "a/b.json", "a-b/c_d.e", ":a"] {
        assert!(plain(path), "{path}");
    }
    for path in [
        "", ".", "..", "/a", "a/", "a//b", "./a", "a/../b", "a b", "a\n", "a\r", "a\u{0}",
        "a\u{1}", "a\u{7f}", "a\u{a0}b",
    ] {
        assert!(!plain(path), "{path:?}");
    }
}

/// With `--ledger` in the option table, `--l` names two options and is refused, where it named
/// `--lanes` before; every longer abbreviation reads as it did, and `--le` reads the new option,
/// which keeps each of its values in order and belongs to `admit` alone.
#[test]
fn an_abbreviation_reads_as_before_except_the_one_the_new_option_shares() {
    let parsed = |words: &[&str]| {
        let words: Vec<OsString> = words.iter().map(OsString::from).collect();
        parse(&words)
    };
    let line = [
        "admit",
        "--la",
        "x",
        "--b",
        "main",
        "--le",
        "a",
        "--ledger=b",
    ];
    let Parsed::Run(values) = parsed(&line) else {
        panic!("the line parses");
    };
    assert_eq!(values.get("--lanes"), Some(OsStr::new("x")));
    assert_eq!(values.get("--base"), Some(OsStr::new("main")));
    assert_eq!(values.all("--ledger"), ["a", "b"]);
    for (line, part) in [
        (
            &["admit", "--l", "x"][..],
            "ambiguous option: --l could match --lanes, --ledger",
        ),
        (
            &["gate", "--ledger", "a"],
            "--ledger names a ledger admit reads",
        ),
        (
            &["admit", "--ledger"],
            "argument --ledger: expected one argument",
        ),
    ] {
        let Parsed::Refused { code: 2, text } = parsed(line) else {
            panic!("{line:?} is refused");
        };
        assert!(text.contains(part), "{text}");
    }
}
