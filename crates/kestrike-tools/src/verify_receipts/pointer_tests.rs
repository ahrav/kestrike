//! The pointer rule's readers of the forms by which an entry names its record and of a path
//! below the checkout's top, the option reader's abbreviations with the option `--ledger` in
//! its table, and the rule's reads of a commit through a stand-in for Git.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use super::arguments::parse;
use super::contract_tests::{blob_id, crash, stand_in};
use super::fault::Fault;
use super::pointer::{judgment, shown};
use super::pointer_links::{JUDGE_FORM, Selection, check, judge, judge_of, linked, names_catalog};
use super::pointer_sides::{below, plain};
use super::quint_cases::Runner;
use super::report::Refusal;
use super::shared::READ_LIMIT;
use super::starts::Starts;
use crate::args::Parsed;
use crate::environ::Environ;
use crate::json::{self, Object, Text, Value};
use crate::measurement_frame::test_support::shell_word;
use crate::measurement_frame::tracked_tree::{commit, git, repository};
use crate::paths::tests::Scratch;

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
    let stated: Vec<&str> = JUDGE_FORM.split('`').collect();
    let opening = stated[1].replace(" [--project <project path>]", "");
    let stated = format!("{opening} {}", stated[3])
        .replace("<ledger path>", "a/l.json")
        .replace("<row id>", "r")
        .replace("<lane>", "quint")
        .replace("<record id>", "m");
    assert_eq!(
        stated, form,
        "the form a refusal states is a form the reader takes"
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
        "scripts/tool.sh verify-receipts row --ledger --base --row r --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job quint --record -m",
        "scripts/tool.sh verify-receipts rows --ledger a/l.json --row r --job quint --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --rows r --job quint --record m",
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

/// A judge text of many spaces names nothing, at its first word and behind a judge's words: the
/// reader stops at the first word that is none of the form's. An option at the text's end
/// with no value is none of the form's, behind a record as behind a test.
#[test]
fn a_text_of_many_spaces_or_with_an_option_left_open_names_nothing() {
    let spaces = " ".repeat(1 << 16);
    assert_eq!(judge_of(&spaces), None);
    let form = "scripts/tool.sh verify-receipts row --ledger l --row r --job j --record m";
    assert!(judge_of(form).is_some());
    assert_eq!(judge_of(&format!("{form}{spaces}")), None);
    assert_eq!(judge_of(&format!("{form} --record")), None);
    let exact = "scripts/tool.sh verify-receipts row --ledger l --row r --job j --package p --target lib --test a";
    assert!(judge_of(exact).is_some());
    for open in [" --test", " --test b --test", " --package", " "] {
        assert_eq!(judge_of(&format!("{exact}{open}")), None, "{open:?}");
    }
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

/// A path is taken in its one spelling below the checkout's top, and names no entry of the
/// repository's own directory. A path of a file may hold a space, which no path of one word does.
#[test]
fn a_path_below_the_top_has_one_spelling() {
    for path in ["a", "a/b.json", "a-b/c_d.e", ":a", ".github/a", "a.git/b"] {
        assert!(plain(path) && below(path), "{path}");
    }
    for path in [
        "",
        ".",
        "..",
        "/a",
        "a/",
        "a//b",
        "./a",
        "a/../b",
        "a\n",
        "a\r",
        "a\u{0}",
        "a\u{1}",
        "a\u{7f}",
        ".git",
        ".git/HEAD",
        "a/.GIT/b",
        "a/.Git",
    ] {
        assert!(!plain(path) && !below(path), "{path:?}");
    }
    for path in ["a b", "a\u{a0}b", "a/b c/d"] {
        assert!(!plain(path) && below(path), "{path:?}");
    }
}

/// A refusal shows a path whole up to 256 characters and cut behind them, with the count of the
/// bytes it leaves out.
#[test]
fn a_refusal_shows_a_long_path_cut() {
    assert_eq!(shown("a/b c"), r#""a/b c""#);
    assert_eq!(shown(&"a".repeat(256)), format!("{:?}", "a".repeat(256)));
    let long = format!("{}{}", "a".repeat(256), "b".repeat(1000));
    let cut = format!("{:?} and 1000 more bytes", "a".repeat(256));
    assert_eq!(shown(&long), cut);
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

const LIST: &str = "verification/ledgers.txt";
const LINE: &str = "verification/e/ledger.json";

/// `dropped` is what the rule says, with no ledger named, of a head whose list is empty where
/// the list of the commit `base` names one path: each refusal as its code and its reason.
fn dropped(top: &Path, environ: &Environ, base: &str) -> Result<Vec<String>, Fault> {
    let quint = Runner::new(Starts::own(top));
    let pointed = judgment(top, environ, &Value::Null, &quint, &[], Some(base))?;
    let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
    Ok(pointed.refusals.iter().map(said).collect())
}

/// The rule reads a file of a commit only as the one blob its path names, and a read that fails
/// is a crash and never an absence, which would pass a line dropped from the base's list. The
/// stand-in for Git gives the listing of the base's list file a second entry, another file's
/// blob, an annotated tag of the blob, no size and a size past the read limit, and fails the
/// listing and the print of the blob.
#[test]
fn a_commit_s_file_is_read_as_the_one_blob_its_path_names_or_is_a_crash() {
    let files: [(&str, &[u8]); 2] = [
        (LIST, b"verification/e/ledger.json\n"),
        ("other.txt", b"another file\n"),
    ];
    let scratch = repository("pointer-bound", &files);
    let top = &scratch.0;
    let base = commit(top, "base");
    fs::write(top.join(LIST), "").unwrap();
    let (held, other) = (blob_id(top, &base, LIST), blob_id(top, &base, "other.txt"));
    let author = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
    let tagging = ["tag", "-a", "-m", "note", "tagged", held.as_str()];
    git(top, &[&author[..], &tagging[..]].concat());
    let tag = String::from_utf8(git(top, &["rev-parse", "tagged"]).stdout).unwrap();
    let tag = tag.trim();
    let bin = Scratch::new("pointer-bound-bin");
    let (log, listed, named, failing) = (
        bin.0.join("git.log"),
        bin.0.join("listing"),
        bin.0.join("named"),
        bin.0.join("failing"),
    );
    let path = format!("rev-parse --verify --quiet --end-of-options {base}:{LIST}");
    let answers = format!(
        "*) if /usr/bin/grep -q -x -F -e \"$line\" {failing}; then exit 3; fi\ncase \"$line\" in\n'--literal-pathspecs ls-tree '*) if [ -s {listed} ]; then exec /usr/bin/cat {listed}; fi;;\n{path}) if [ -s {named} ]; then exec /usr/bin/cat {named}; fi;;\nesac;;",
        failing = shell_word(&failing),
        listed = shell_word(&listed),
        path = shell_word(&path),
        named = shell_word(&named),
    );
    let environ = stand_in(&bin.0, &log, &answers);
    let record = |id: &str, size: &str| format!("100644 blob {id} {size}\t{LIST}\0");
    let read = |listing: &str, answer: &str, fails: &str| {
        fs::write(&listed, listing).unwrap();
        fs::write(&named, answer).unwrap();
        fs::write(&failing, format!("{fails}\n")).unwrap();
        dropped(top, &environ, &base)
    };
    let unreadable = |reason: &str| format!("Crash: unreadable {LIST} at {base}{reason}");

    let sound = read("", "", "").unwrap();
    let refused =
        format!("ledger-list: {LIST}: the base's list names {LINE} and the head's does not");
    assert_eq!(sound, [refused]);
    let twice = [record(&held, "27"), record(&held, "27")].concat();
    let reason = ": the tree lists it twice";
    assert_eq!(crash(read(&twice, "", "")), unreadable(reason));
    let reason = ": its path names another object than its listed entry";
    assert_eq!(
        crash(read(&record(&other, "13"), "", "")),
        unreadable(reason)
    );
    let reason = ": its listed object is no blob";
    assert_eq!(crash(read(&record(tag, "27"), tag, "")), unreadable(reason));
    let reason = ": its entry in the tree lists no size";
    assert_eq!(
        crash(read(&record(&held, "BAD"), "", "")),
        unreadable(reason)
    );
    let past = (READ_LIMIT + 1).to_string();
    let reason = format!(": it holds more than {READ_LIMIT} bytes");
    assert_eq!(
        crash(read(&record(&held, &past), "", "")),
        unreadable(&reason)
    );
    let listing = format!("--literal-pathspecs ls-tree -z -l --full-tree {base} -- {LIST}");
    assert_eq!(crash(read("", "", &listing)), unreadable(""));
    let printing = format!("cat-file blob {held}");
    assert_eq!(crash(read("", "", &printing)), unreadable(""));
}
