//! The pointer rule's readers of the forms by which an entry names its record, of a path below
//! the checkout's top and of a project file's frozen paths, its comparison of two lists of
//! items, and the option reader's abbreviations with the option `--ledger` in its table.

use std::ffi::{OsStr, OsString};

use super::arguments::parse;
use super::pointer_frozen::frozen_paths;
use super::pointer_items::differing;
use super::pointer_links::{check, judge, linked};
use super::pointer_sides::plain;
use crate::args::Parsed;
use crate::json::{self, Object, Value};

fn object(text: &str) -> Object {
    match json::parse(text) {
        Ok(Value::Object(members)) => members,
        other => panic!("{text} is no object: {other:?}"),
    }
}

/// A judge names its ledger, row, job and record in the one form of words, one space apart: a
/// form without the ledger, a further word, another order, an empty word, a word with a tab or
/// a control character and a value that is no text name nothing.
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
    for other in [
        "scripts/tool.sh verify-receipts row --row r --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m --mutant",
        "scripts/tool.sh verify-receipts row --row r --ledger a/l.json --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record  m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record ",
        "bash scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m",
        r"scripts/tool.sh verify-receipts row --ledger a/l.json --row r\tx --job quint --record m",
        r"scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m\u0001",
        r"scripts/tool.sh verify-receipts row --ledger a/l.json --row r\u00a0x --job quint --record m",
    ] {
        assert_eq!(read(other), None, "{other}");
    }
    assert_eq!(judge(&object(r#"{"judge": 7}"#)), None);
}

/// A check names its job, record and commit in the lane form alone: a commit of 39, 41 or 64
/// digits or with a digit outside `0` to `9` and `a` to `f`, a missing part and a value that is
/// no text name nothing.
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
    for other in [
        &whole[..whole.len() - 1],
        &format!("{whole}0"),
        &whole.replace('f', "g"),
        &whole.to_uppercase(),
        &format!("quint:a-record@{commit}{}", &commit[..24]),
        &format!("quint@{commit}"),
        &format!(":a-record@{commit}"),
        &format!("quint:@{commit}"),
        "quint:a-record",
    ] {
        assert_eq!(read(other), None, "{other}");
    }
    assert_eq!(check(Some(&Value::Null)), None);
    assert_eq!(check(None), None);
}

/// A property links a record where its `intent.ref` opens with the catalog's path, a comma and
/// the word `record`, and names an id behind them.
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
        "verification/obligations.json record a-record",
        "see verification/obligations.json, record a-record",
        "the owner's statement",
    ] {
        assert_eq!(linked_by(other), None, "{other}");
    }
    assert_eq!(linked(&object(r#"{"intent": "a text"}"#)), None);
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

/// Two lists of items differ at the first place that holds another item or that one of them
/// lacks, or past the shorter list's end.
#[test]
fn two_lists_of_items_differ_at_the_first_place_that_holds_another_item() {
    let item = |name: &str, bytes: &[u8]| (name.to_owned(), Some(bytes.to_vec()));
    let (one, other) = (item("one", b"1"), item("other", b"2"));
    let both = vec![one.clone(), other.clone()];
    assert_eq!(differing(&both, &both), None);
    assert_eq!(
        differing(&both, &vec![one.clone(), item("other", b"3")]),
        Some("other")
    );
    assert_eq!(
        differing(
            &vec![item("one", b"0"), other.clone()],
            &vec![one.clone(), item("other", b"3")]
        ),
        Some("one")
    );
    assert_eq!(
        differing(&both, &vec![one.clone(), ("other".to_owned(), None)]),
        Some("other")
    );
    assert_eq!(differing(&vec![one.clone()], &both), Some("other"));
    assert_eq!(differing(&both, &vec![one]), Some("other"));
}

/// The list is read where both of its readers give the same paths, each without the `/` behind
/// a directory, and is refused in each form they read differently, where Git would read an item
/// as a pattern, where it reads empty and past its bounds.
#[test]
fn the_frozen_paths_are_read_only_in_a_form_both_list_readers_give_alike() {
    let project =
        "scope:\n  - x\nfrozen_paths:\n  - a/b.rs\n  - c/d/\n\n  # kept\ntools:\n  - t 1\n";
    assert_eq!(
        frozen_paths(project),
        Ok(vec!["a/b.rs".to_owned(), "c/d".to_owned()])
    );
    let long = format!("frozen_paths:\n  - {}\n", "a".repeat(1025));
    let many = format!("frozen_paths:\n{}", "  - a\n".repeat(513));
    for (text, part) in [
        (
            "frozen_paths: # the list\n  - a\n",
            "holds text behind the key",
        ),
        ("frozen_paths: [a]\n", "holds text behind the key"),
        ("frozen_paths:\n  - \"a\"\n", "takes a form"),
        ("frozen_paths:\n  - 'a'\n", "takes a form"),
        ("frozen_paths:\n  - a # the file\n", "takes a form"),
        ("frozen_paths:\n  - ../a\n", "takes a form"),
        ("frozen_paths:\n  - /a\n", "takes a form"),
        ("frozen_paths:\n  - a/*.md\n", "takes a form"),
        ("frozen_paths:\n  - :/a\n", "takes a form"),
        ("frozen_paths:\n  - :(exclude)a\n", "takes a form"),
        (long.as_str(), "takes a form"),
        (many.as_str(), "holds more than 512 items"),
        ("frozen_paths:\n", "reads empty"),
        ("frozen_paths:\ntools:\n  - a\n", "reads empty"),
        ("tools:\n  - a\n", "on 0 lines"),
        ("frozen_paths:\n  - a\nfrozen_paths:\n  - b\n", "on 2 lines"),
        (
            "frozen_paths:\n  - a\n\"frozen_paths\":\n  - b\n",
            "on 2 lines",
        ),
        ("frozen_paths :\n  - a\n", "spells it otherwise"),
        (
            "frozen_paths:\n  - a\n\t# c\n  - b\n",
            "white space other than a space",
        ),
        (
            "frozen_paths:\n  - a\n\tkey: v\n  - b\n",
            "white space other than a space",
        ),
        ("frozen_paths:\n  - a\n    b\n", "a line that is no item"),
    ] {
        let refused = frozen_paths(text).unwrap_err();
        assert!(refused.contains(part), "{text:?}: {refused}");
    }
}
