//! The pointer rule's readers of the forms by which an entry names its record and of a path
//! below the checkout's top, and the option reader's abbreviations with the option `--ledger` in
//! its table.

use std::ffi::{OsStr, OsString};

use super::arguments::parse;
use super::pointer_links::{Selection, check, judge, linked};
use super::pointer_sides::plain;
use crate::args::Parsed;
use crate::json::{self, Object, Value};

fn object(text: &str) -> Object {
    match json::parse(text) {
        Ok(Value::Object(members)) => members,
        other => panic!("{text} is no object: {other:?}"),
    }
}

/// A judge names its ledger, row, job and selection in the one form of words, one space apart:
/// a form without the ledger, a further word, another order, an empty word, a word with a tab
/// or a control character and a value that is no text name nothing. Each value is a word of
/// `[A-Za-z0-9_./:-]` that opens with no `-`, so a value that reads as an option or holds a
/// character a shell reads names nothing. A selection is one record or, behind a package and
/// a target, exact tests of `[A-Za-z0-9_:]+`, each once; a project file stands behind the
/// ledger alone.
#[test]
fn a_judge_is_read_in_its_forms_alone() {
    let form =
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m";
    let read = |text: &str| {
        let row = object(&format!(r#"{{"judge": "{text}"}}"#));
        let named = judge(&row)?;
        assert_eq!(
            named.words().join(" "),
            text,
            "a judge's words are its text"
        );
        let selection = match &named.selection {
            Selection::Record(record) => format!("record {record}"),
            Selection::Exact {
                package,
                target,
                tests,
            } => format!("{package} {target} {}", tests.join(",")),
        };
        assert_eq!(named.record().is_some(), selection.starts_with("record "));
        let parts = [
            named.ledger,
            named.project.unwrap_or("-"),
            named.row,
            named.job,
            &selection,
            &named.subject(),
        ];
        Some(parts.join(" "))
    };
    assert_eq!(read(form).as_deref(), Some("a/l.json - r quint record m m"));
    let opening = "scripts/tool.sh verify-receipts row --ledger a/l.json";
    let tests = format!(
        "{opening} --project a/p.yaml --row r --job workspace --package p --target lib --test a::b --test c_1"
    );
    assert_eq!(
        read(&tests).as_deref(),
        Some("a/l.json a/p.yaml r workspace p lib a::b,c_1 p lib")
    );
    for other in [
        "scripts/tool.sh verify-receipts row --row r --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m --mutant",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record --mutant",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m;id",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row $(id) --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json>x --row r --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job workspace --package -p --target lib --test a",
        "scripts/tool.sh verify-receipts row --row r --ledger a/l.json --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record  m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record ",
        "bash scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m",
        r"scripts/tool.sh verify-receipts row --ledger a/l.json --row r\tx --job quint --record m",
        r"scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record m\u0001",
        r"scripts/tool.sh verify-receipts row --ledger a/l.json --row r\u00a0x --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --project a/p.yaml --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job workspace --package p --target lib",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job workspace --package p --test a",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job workspace --target lib --test a",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job workspace --package p --target lib --test a --test a",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job workspace --package p --target lib --test a-b",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job workspace --package p --target lib --test a --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job workspace --record m --package p --target lib --test a",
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
/// which keeps each of its values in order and belongs to `admit` and `row` alone. The options
/// of `row` change two more abbreviations on every command: `--rec`, which named `--receipt`,
/// and `--m`, which named `--module`, each name two options and are refused. An option of
/// `row` alone is refused on each other command, and `row` refuses an option of another.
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
        (
            &["gate", "--rec", "x"],
            "ambiguous option: --rec could match --receipt, --record",
        ),
        (
            &["gate", "--m", "x"],
            "ambiguous option: --m could match --module, --mutant",
        ),
        (&["admit", "--row", "x"], "--row is an option of row alone"),
        (
            &[
                "credit",
                "--job",
                "workspace",
                "--evidence",
                "e",
                "--mutant",
            ],
            "--mutant is an option of row alone",
        ),
        (
            &["row", "--ledger", "a", "--evidence", "e"],
            "--evidence is no option of row; the variable EVIDENCE names a stored lane run",
        ),
        (
            &["row", "--ledger", "a", "--base", "main"],
            "--base names the commit admit compares the catalog with",
        ),
        (
            &["row", "--ledger", "a", "--read-only"],
            "--read-only is no option of row",
        ),
    ] {
        let Parsed::Refused { code: 2, text } = parsed(line) else {
            panic!("{line:?} is refused");
        };
        assert!(text.contains(part), "{text}");
    }
}
