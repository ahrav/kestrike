//! The pointer rule's readers of the forms by which an entry names its record, of a path below
//! the checkout's top and of a project file's frozen paths, its comparison of two lists of
//! items, the option reader's abbreviations with the option `--ledger` in its table, and the
//! rule's reads of a commit through a stand-in for Git.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use super::arguments::{KEYED, parse};
use super::contract_tests::{blob_id, crash, stand_in};
use super::fault::Fault;
use super::pointer::{judgment, shown};
use super::pointer_frozen::frozen_paths;
use super::pointer_items::{
    Item, Items, LINKED, Registered, differing, property_items, record_items, rest_items, row_items,
};
use super::pointer_links::{
    JUDGE_FORM, Selection, assumed, check, judge, judge_of, linked, names_catalog,
};
use super::pointer_sides::{Tree, below, plain};
use super::quint_cases::Runner;
use super::report::Refusal;
use super::shared::READ_LIMIT;
use super::starts::Starts;
use super::test_support::{ROOM, wide};
use crate::args::Parsed;
use crate::chaos_contract::yaml_list;
use crate::environ::Environ;
use crate::json::{self, Object, Text, Value};
use crate::measurement_frame::test_support::shell_word;
use crate::measurement_frame::tracked_tree::{commit, environ, git, repository, starts};
use crate::paths::tests::Scratch;

fn object(text: &str) -> Object {
    match json::parse(text) {
        Ok(Value::Object(members)) => members,
        other => panic!("{text} is no object: {other:?}"),
    }
}

/// A judge names its ledger, row, job and selection in the one form of words, one space apart:
/// a form without the ledger, a further word, another order, an empty word, a word with a tab
/// or a control character, a word the command's reader takes as an option and a value that is
/// no text name nothing. The form a refusal states is a form the reader takes, for a job that
/// no module keys and, with the module's word, for each keyed job it names, which are the jobs
/// of the options' check. A judge names a module in one place, behind its job, and gives it
/// back there in its words: a module ahead of the job or behind the selection, a second
/// module, a module with no value and one that the command's reader takes as an option name
/// nothing. The reader takes a module behind any job,
/// and the rule beside it says which fits. The literal words of three standing judges, a
/// record's and exact tests' of the `workspace` lane and a record's of the `quint` lane, are
/// the words the reader gives back, which a receipt holds as its `command`. Each value is a
/// word of `[A-Za-z0-9_./:-]`, so a value that holds a character a shell reads names nothing.
/// An operand is a value where the command's own reader takes it as one: `-` and a negative
/// number are values, and an option, a prefix of one, an unknown option and `--` are none. A
/// selection is one record or, behind a package and a target, exact tests of
/// `[A-Za-z0-9_:]+`, each once; a project file stands behind the ledger alone.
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
    for standing in [
        "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one",
        "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-units-pass --job workspace --package replay --target lib --test unit::two --test unit::one",
        "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --project verification/models.yaml --row e-release-restores-the-network --job quint --record binder-unlink-only-after-restores-model",
    ] {
        let words: Vec<&str> = standing.split(' ').collect();
        let read = judge_of(standing).map(|named| named.words());
        assert_eq!(read, Some(words), "{standing}");
    }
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
    let filled = |words: String, lane: &str| {
        words
            .replace("<ledger path>", "a/l.json")
            .replace("<row id>", "r")
            .replace("<lane>", lane)
            .replace("<module>", "a_model")
            .replace("<record id>", "m")
    };
    let (module, record) = (stated[3], stated[13]);
    assert_eq!(
        filled(format!("{opening} {record}"), "quint"),
        form,
        "the form a refusal states is a form the reader takes"
    );
    let keyed = [stated[5], stated[7], stated[9], stated[11]];
    assert_eq!(keyed, KEYED, "the form names the jobs a module keys");
    for job in keyed {
        let stated = filled(format!("{opening} {module} {record}"), job);
        let named = judge_of(&stated).expect("the stated form of a keyed job reads");
        assert_eq!((named.job, named.module), (job, Some("a_model")));
        assert_eq!(
            named.words().join(" "),
            stated,
            "a keyed judge's round trip"
        );
        assert_eq!(named.unfit("its judge names"), None, "{job}");
        let bare = filled(format!("{opening} {record}"), job);
        let bare = judge_of(&bare).expect("a judge with no module reads");
        assert!(
            bare.unfit("its judge names").is_some(),
            "{job} with no module"
        );
    }
    let spare = filled(format!("{opening} {module} {record}"), "quint");
    let spare = judge_of(&spare).expect("a judge with a module reads behind any job");
    assert!(
        spare.unfit("its judge names").is_some(),
        "quint with a module"
    );
    let fits = judge_of(form).and_then(|named| named.unfit("its judge names"));
    assert_eq!(fits, None);
    let exact = "scripts/tool.sh verify-receipts row --ledger a/l.json --project a/p.yaml --row r --job kani --module pr --package p --target lib --test a::b";
    let named = judge_of(exact).expect("a keyed judge of exact tests reads");
    assert_eq!(named.words().join(" "), exact);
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
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --module a_model --job loom --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --module a_model --row r --job loom --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job loom --record m --module a_model",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job loom --package p --target lib --module a_model --test a",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job loom --module a_model --module a_model --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job loom --module a_model --module b_model --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job loom --module --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job loom --module --mutant --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job loom --module  --record m",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job loom --module",
        "scripts/tool.sh verify-receipts row --ledger a/l.json --row r --job loom --module a;id --record m",
    ] {
        assert_eq!(read(other), None, "{other}");
    }
    assert_eq!(judge(&object(r#"{"judge": 7}"#)), None);
    let named = |row: &str| form.replace("--row r", &format!("--row {row}"));
    for value in ["-1", "-", "-0.5", "r-1"] {
        let expected = format!("a/l.json - {value} quint record m m");
        assert_eq!(read(&named(value)), Some(expected), "{value}");
    }
    for option in ["--", "--base", "--ledger", "--l", "--unknown", "-x", "-h"] {
        assert_eq!(read(&named(option)), None, "{option}");
    }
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
/// the word `record`, and names an id of one word behind them. An id that holds white space or
/// a control character, a line feed or U+0001 among them, is no one word and links none.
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
        r"verification/obligations.json, record a\u0001record",
        "verification/obligations.json record a-record",
        "see verification/obligations.json, record a-record",
        "the owner's statement",
    ] {
        assert_eq!(linked_by(other), None, "{other}");
    }
    assert_eq!(linked(&object(r#"{"intent": "a text"}"#)), None);
}

/// A row names a record it assumes among its `assumptions` by the words that open a property's
/// `intent.ref`. Each such assumption gives the id behind those words, in the member's order
/// and as it is written; an assumption in other words names none; a row with no such member
/// assumes none; and a member that is no list of texts is read as no list, never as a row that
/// assumes none. Each assumed record is an item of the row's links under its own name, behind
/// the record the judge names, and one the catalog lacks is an item with no bytes.
#[test]
fn a_row_s_assumed_records_are_read_in_one_form_and_compared_under_their_own_names() {
    let read = |assumptions: &str| {
        let row = object(&format!(r#"{{"assumptions": {assumptions}}}"#));
        assumed(&row).map(|ids| ids.join("|"))
    };
    assert_eq!(assumed(&object("{}")), Some(Vec::new()));
    for (assumptions, ids) in [
        ("[]", Some("")),
        (r#"["one caller"]"#, Some("")),
        (
            r#"["verification/obligations.json, record a", "one caller",
 "verification/obligations.json, record b c"]"#,
            Some("a|b c"),
        ),
        (
            r#"["see verification/obligations.json, record a"]"#,
            Some(""),
        ),
        (r#""verification/obligations.json, record a""#, None),
        (r#"["verification/obligations.json, record a", 1]"#, None),
        ("null", None),
    ] {
        assert_eq!(read(assumptions).as_deref(), ids, "{assumptions}");
    }
    let scratch = Scratch::new("pointer-assumed");
    let catalog = r#"{"records": [{"id": "r", "job": "workspace"}, {"id": "a", "job": "miri"}]}"#;
    let catalog = json::parse(catalog).unwrap();
    let environ = environ();
    let side = Registered::tree(Tree::new(&scratch.0, &environ).side, &catalog);
    let row = object(
        r#"{"judge": "scripts/tool.sh verify-receipts row --ledger l.json --row x --job workspace --record r",
 "assumptions": ["verification/obligations.json, record a", "one caller",
  "verification/obligations.json, record gone"]}"#,
    );
    let items = row_items(&side, &row).unwrap();
    let held = |id: &str| Item::Bytes(Some(format!(r#"{{"id": "{id}", "job": "miri"}}"#).into()));
    let named: Vec<&str> = items.iter().map(|(name, _)| name.as_str()).collect();
    let names = [
        LINKED,
        r#"the assumed record "a""#,
        r#"the assumed record "gone""#,
    ];
    assert_eq!(named, names);
    assert_eq!(items[1].1, held("a"));
    assert_eq!(items[2].1, Item::Bytes(None));
    let formless = object(r#"{"assumptions": "verification/obligations.json, record a"}"#);
    let items = row_items(&side, &formless).unwrap();
    assert_eq!(items, vec![(LINKED.to_owned(), Item::Bytes(None))]);
}

/// The judge of a row that names the workspace record `r`, and the assumption that names the
/// record `id`.
const JUDGE_R: &str =
    "scripts/tool.sh verify-receipts row --ledger l.json --row x --job workspace --record r";
fn assumption(id: &str) -> String {
    format!(r#""verification/obligations.json, record {id}""#)
}

/// The block of a case of a record that a row assumes is read from the `blocked` mapping as the
/// lane validates it on the working tree's side: a mapping that is no object, or that names a
/// case the declaration lacks, is the lane's own fault there and never a mapping that holds no
/// block of the case, and a mapping the lane validates gives the case's gate.
#[test]
fn a_working_tree_s_blocked_mapping_that_the_lane_refuses_is_the_lane_s_fault_of_a_block() {
    let scratch = Scratch::new("pointer-assumed-block");
    let top = &scratch.0;
    let expected = top.join("verification/quint/expected.json");
    fs::create_dir_all(expected.parent().unwrap()).unwrap();
    let catalog = r#"{"records": [{"id": "r", "job": "workspace"},
 {"id": "q", "job": "quint", "tests": ["good"], "controls": []}]}"#;
    let catalog = json::parse(catalog).unwrap();
    let environ = environ();
    let row = object(&format!(
        r#"{{"judge": "{JUDGE_R}", "assumptions": [{}]}}"#,
        assumption("q")
    ));
    let read = |blocked: &str| {
        let declared = format!(
            r#"{{"tests": ["good"], "cases": {{"good": {{"outcome": "ok"}}}}, "blocked": {blocked}}}"#
        );
        fs::write(&expected, declared).unwrap();
        let side = Registered::tree(Tree::new(top, &environ).side, &catalog);
        row_items(&side, &row)
    };
    let block = |items: Items| items.into_iter().next_back().map(|(_, block)| block);
    let gate = Item::Bytes(Some(br#""a gate""#.to_vec()));
    assert_eq!(read(r#"{"good": "a gate"}"#).map(block), Ok(Some(gate)));
    assert_eq!(read("{}").map(block), Ok(Some(Item::Bytes(None))));
    let refused = "the blocked mapping names an undeclared case or empty gate";
    for blocked in ["[]", "null", r#""good""#, r#"{"other": "a gate"}"#] {
        let fault = read(blocked).unwrap_err();
        let said = (fault.class(), fault.reason().to_string());
        assert_eq!(said, ("Crash", refused.to_owned()), "{blocked}");
    }
}

/// `names` is the name of each item of `items`, in their order.
fn names(items: &Items) -> Vec<&str> {
    items.iter().map(|(name, _)| name.as_str()).collect()
}

/// A record that a row's assumptions name more than once is expanded once on a side, at its
/// first place: its own item and, for a Quint record, the expected outcome and the block of
/// each of its cases stand once, so a row's items grow with the records it assumes and not
/// with the length of the member. The member is compared whole among the row's own members,
/// so a row that names a record once and one that names it again still differ.
#[test]
fn a_record_that_a_row_assumes_more_than_once_is_expanded_once_a_side() {
    let scratch = Scratch::new("pointer-assumed-again");
    let top = &scratch.0;
    let expected = top.join("verification/quint/expected.json");
    fs::create_dir_all(expected.parent().unwrap()).unwrap();
    let declared = r#"{"tests": ["good"], "cases": {"good": {"outcome": "ok"}},
 "blocked": {"good": "a gate"}}"#;
    fs::write(&expected, declared).unwrap();
    let catalog = r#"{"records": [{"id": "r", "job": "workspace"}, {"id": "a", "job": "miri"},
 {"id": "q", "job": "quint", "tests": ["good"], "controls": []}]}"#;
    let catalog = json::parse(catalog).unwrap();
    let environ = environ();
    let side = Registered::tree(Tree::new(top, &environ).side, &catalog);
    let row = |assumptions: &[String]| {
        let assumptions = assumptions.join(", ");
        object(&format!(
            r#"{{"judge": "{JUDGE_R}", "assumptions": [{assumptions}]}}"#
        ))
    };
    let (q, a, caller) = (
        assumption("q"),
        assumption("a"),
        r#""one caller""#.to_owned(),
    );
    let once = row(&[q.clone(), a.clone()]);
    let again = row(&[q.clone(), a.clone(), caller, q.clone(), a, q]);
    let items = row_items(&side, &again).unwrap();
    let stated = [
        LINKED,
        r#"the assumed record "q""#,
        "the expected outcome of the case good",
        "the block of the case good",
        r#"the assumed record "a""#,
    ];
    assert_eq!(names(&items), stated);
    assert_eq!(row_items(&side, &once).unwrap(), items);
    let (once, again) = (rest_items(&once), rest_items(&again));
    assert_eq!(unread(&once, &again), Some("its assumptions"));
}

/// The expected outcome and the block of a case stand once among the items of a row's links on
/// a side, at the first record that cites the case: the record the row's judge names, or the
/// first record its assumptions name that does. Each record's own item stays, and it holds
/// every place the record names the case at, so a change of either record, of the shared
/// outcome or of the shared block is still the item that differs. A held property's items are
/// counted apart from a row's: the cases of its record stand among them whatever a row of
/// the same side held.
#[test]
fn a_case_that_several_records_of_a_row_cite_is_expanded_once_for_the_row_and_a_side() {
    let scratch = Scratch::new("pointer-shared-case");
    let top = &scratch.0;
    let expected = top.join("verification/quint/expected.json");
    fs::create_dir_all(expected.parent().unwrap()).unwrap();
    let environ = environ();
    let sampled = object(&format!(
        r#"{{"judge": "{JUDGE_R}", "strength": "sampled", "assumptions": [{}, {}]}}"#,
        assumption("p"),
        assumption("s")
    ));
    let direct = object(&format!(
        r#"{{"judge": "scripts/tool.sh verify-receipts row --ledger l.json --row x --job quint --record p",
 "strength": "sampled", "assumptions": [{}]}}"#,
        assumption("s")
    ));
    // The items of `row` on a side of its own, whose declaration gates the shared case by
    // `gate`, pins `outcome` for it and whose catalog holds `more` in each Quint record.
    let read = |row: &Object, gate: &str, outcome: &str, more: [&str; 2]| {
        let declared = format!(
            r#"{{"tests": ["shared", "first", "second"], "blocked": {{"shared": "{gate}"}},
 "cases": {{"shared": {{"outcome": "{outcome}"}}, "first": {{"outcome": "ok"}},
  "second": {{"outcome": "ok"}}}}}}"#
        );
        fs::write(&expected, declared).unwrap();
        let catalog = format!(
            r#"{{"records": [{{"id": "r", "job": "workspace"}},
 {{"id": "p", "job": "quint", "tests": ["shared", "first"], "controls": []{}}},
 {{"id": "s", "job": "quint", "tests": ["second"], "controls": [{{"test": "shared"}}]{}}}]}}"#,
            more[0], more[1]
        );
        let catalog = json::parse(&catalog).unwrap();
        let side = Registered::tree(Tree::new(top, &environ).side, &catalog);
        let items = row_items(&side, row).unwrap();
        let property = object(
            r#"{"intent": {"ref": "verification/obligations.json, record s"}, "target": "t"}"#,
        );
        let held = property_items(&side, &Value::Null, &property).unwrap();
        let cited = |(name, _): &&(String, Item)| name.ends_with(" of the case shared");
        assert_eq!(held.iter().filter(cited).count(), 2, "{held:?}");
        items
    };
    let was = read(&sampled, "a gate", "ok", ["", ""]);
    let cases = [
        "the expected outcome of the case shared",
        "the block of the case shared",
        "the expected outcome of the case first",
        "the block of the case first",
    ];
    let behind = [
        r#"the assumed record "s""#,
        "the expected outcome of the case second",
        "the block of the case second",
    ];
    let stated = [
        &[LINKED, r#"the assumed record "p""#],
        &cases[..],
        &behind[..],
    ]
    .concat();
    assert_eq!(names(&was), stated);
    let stated = [&[LINKED], &cases[..], &behind[..]].concat();
    assert_eq!(names(&read(&direct, "a gate", "ok", ["", ""])), stated);
    for (gate, outcome, more, named) in [
        ("a gate", "ok", ["", ""], None),
        ("another gate", "ok", ["", ""], Some(cases[1])),
        ("a gate", "violation", ["", ""], Some(cases[0])),
        (
            "a gate",
            "ok",
            [r#", "reference": "a""#, ""],
            Some(r#"the assumed record "p""#),
        ),
        (
            "a gate",
            "ok",
            ["", r#", "reference": "a""#],
            Some(behind[0]),
        ),
    ] {
        let is = read(&sampled, gate, outcome, more);
        assert_eq!(unread(&was, &is), named, "{gate} {outcome} {more:?}");
    }
}

/// A text names the catalog where it holds the catalog's path as a path of its own, with or
/// without a run of `./` that opens it, and not where that path is a part of another file's
/// path or name: a file of another directory, of a parent directory or of an address, an
/// absolute path, a path with a `~`, a `+` or a `@` ahead of it, and a name that goes on with a
/// letter of any script, a `~` or a `+`. A `=` or a `@` behind the path still names the catalog:
/// there the rule errs to the refusal. A surrogate beside the path joins it to nothing.
#[test]
fn a_text_names_the_catalog_by_its_whole_path_alone() {
    for named in [
        "verification/obligations.json",
        "verification/obligations.json record a-record",
        "see verification/obligations.json, record a-record",
        "the catalog (verification/obligations.json).",
        "verification/obligations.json.",
        "verification/obligations.json.md and verification/obligations.json",
        "./verification/obligations.json",
        "././verification/obligations.json",
        "see ././verification/obligations.json, record a-record",
        "verification/obligations.json@draft",
        "verification/obligations.json=draft",
        "see ./verification/obligations.json, record a-record",
        "(./verification/obligations.json)",
        "\u{e9} verification/obligations.json",
        "\u{ab}verification/obligations.json\u{bb}",
        "verification/obligations.json\u{2014}the catalog",
    ] {
        assert!(names_catalog(&Text::from(named)), "{named}");
    }
    for beside in [
        r#""\ud800verification/obligations.json""#,
        r#""verification/obligations.json\ud800""#,
        r#""\ud800./verification/obligations.json""#,
    ] {
        let Value::String(named) = json::parse(beside).unwrap() else {
            panic!("{beside} is a text");
        };
        assert!(names_catalog(&named), "{beside}");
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
        "../verification/obligations.json",
        "docs/./verification/obligations.json",
        "docs/././verification/obligations.json",
        ".././verification/obligations.json",
        "docs@verification/obligations.json",
        "docs@./verification/obligations.json",
        "docs./verification/obligations.json",
        ".../verification/obligations.json",
        "https://example.com/verification/obligations.json",
        "https://example.com/repository/blob/main/verification/obligations.json",
        "file:///srv/verification/obligations.json",
        "/verification/obligations.json",
        "/srv/verification/obligations.json",
        "verification/obligations.json~",
        "verification/obligations.json+old",
        "verification/obligations.json.~1~",
        "verification/obligations.json.+",
        "~verification/obligations.json",
        "a+verification/obligations.json",
        "\u{e9}verification/obligations.json",
        "verification/obligations.json\u{e9}",
        "verification/obligations.json.\u{e9}",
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

/// `unread` is the first differing item of two lists that the comparison finds with no file
/// read: a read of a file fails the case.
fn unread<'a>(left: &'a Items, right: &'a Items) -> Option<&'a str> {
    differing(left, right, |path| panic!("the file {path} is read")).unwrap()
}

/// Two lists of items differ at the first place that holds another item or that one of them
/// lacks, or past the shorter list's end. An item is its name with what it holds, so one value
/// under two names at a place is two items, and the comparison names the lesser name. A pair of
/// files is asked of the two sides only where the comparison reaches it, so a file behind a
/// differing item is not read.
#[test]
fn two_lists_of_items_differ_at_the_first_place_that_holds_another_item() {
    let item = |name: &str, bytes: &[u8]| (name.to_owned(), Item::Bytes(Some(bytes.to_vec())));
    let file = |path: &str| (format!("the file {path}"), Item::File(path.to_owned()));
    let (one, other) = (item("one", b"1"), item("other", b"2"));
    let both = || vec![item("one", b"1"), item("other", b"2")];
    assert_eq!(unread(&both(), &both()), None);
    assert_eq!(
        unread(&both(), &vec![item("one", b"1"), item("other", b"3")]),
        Some("other")
    );
    assert_eq!(
        unread(
            &vec![item("one", b"0"), item("other", b"2"), file("a")],
            &vec![item("one", b"1"), item("other", b"3"), file("a")]
        ),
        Some("one")
    );
    let absent = vec![item("one", b"1"), ("other".to_owned(), Item::Bytes(None))];
    assert_eq!(unread(&both(), &absent), Some("other"));
    assert_eq!(
        unread(&vec![item("one", b"1")], &vec![item("other", b"1")]),
        Some("one")
    );
    assert_eq!(unread(&vec![one], &both()), Some("other"));
    assert_eq!(unread(&both(), &vec![other]), Some("one"));
    let filed = || vec![item("one", b"1"), file("a"), file("b")];
    let mut asked = Vec::new();
    let same = |path: &str| {
        asked.push(path.to_owned());
        Ok(path == "a")
    };
    assert_eq!(
        differing(&filed(), &filed(), same).unwrap(),
        Some("the file b")
    );
    assert_eq!(asked, ["a", "b"]);
    let moved = vec![item("one", b"1"), file("c")];
    assert_eq!(unread(&filed(), &moved), Some("the file a"));
}

/// A row is compared whole without its status, member by member in the order of the names: the
/// order of its keys and of a member's own keys does not count, its status is no item, and a
/// member that one of two rows holds alone is the item named.
#[test]
fn a_row_is_compared_whole_without_its_status_member_by_member() {
    let row = |text: &str| rest_items(&object(text));
    let base =
        row(r#"{"id": "r", "status": "credited", "statement": "s", "bounds": {"n": 1, "m": 2}}"#);
    let names: Vec<&str> = base.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["its bounds", "its id", "its statement"]);
    let moved =
        row(r#"{"bounds": {"m": 2, "n": 1}, "statement": "s", "status": "open", "id": "r"}"#);
    assert_eq!(unread(&base, &moved), None);
    for (other, named) in [
        (
            r#"{"id": "r", "statement": "t", "bounds": {"n": 1, "m": 2}}"#,
            "its statement",
        ),
        (
            r#"{"id": "r", "statement": "s", "bounds": {"n": 1, "m": 3}}"#,
            "its bounds",
        ),
        (
            r#"{"id": "r", "statement": "s", "bounds": {"n": 1, "m": 2}, "oracle": "o"}"#,
            "its oracle",
        ),
        (r#"{"id": "r", "statement": "s"}"#, "its bounds"),
        (
            r#"{"id": "r", "bounds": {"n": 1, "m": 2}}"#,
            "its statement",
        ),
    ] {
        assert_eq!(unread(&base, &row(other)), Some(named), "{other}");
        assert_eq!(unread(&row(other), &base), Some(named), "{other}");
    }
}

/// A held property's `text`, `form`, `intent.kind` and `statement` are compared items under
/// their own names, behind its `target`. A member of the four that a property lacks and one
/// that it writes as `null` are one item, on either side, so a ledger that writes the `null`
/// out and one that leaves the member out compare equal, and an `intent` that is no object
/// holds no kind. A member with any other value, an empty text and a value that is no text
/// among them, is the item named against both and against another value. The reading is the
/// four members' alone: a `name` that a property lacks differs from one that reads `null`. The
/// members by which an intent cites its source, `path`, `line` and `quote`, are no items.
#[test]
fn the_members_that_state_a_held_property_are_items_and_an_absent_one_reads_as_null() {
    let scratch = Scratch::new("pointer-stated-members");
    let environ = environ();
    let catalog = json::parse(r#"{"records": []}"#).unwrap();
    let side = Registered::tree(Tree::new(&scratch.0, &environ).side, &catalog);
    let items = |property: &str| property_items(&side, &Value::Null, &object(property)).unwrap();
    let absent = items(r#"{"name": "n", "target": "t", "intent": {"ref": "r"}}"#);
    let stated = [
        "its intent.ref",
        "its name",
        "its target",
        "its text",
        "its form",
        "its intent.kind",
        "its statement",
    ];
    assert_eq!(names(&absent)[..stated.len()], stated);
    let null = items(
        r#"{"name": "n", "target": "t", "text": null, "form": null, "statement": null,
 "intent": {"ref": "r", "kind": null}}"#,
    );
    assert_eq!(unread(&absent, &null), None);
    assert_eq!(unread(&null, &absent), None);
    let unkinded = [r#"{"intent": "r"}"#, r#"{"intent": {"kind": null}}"#, "{}"];
    for pair in unkinded.windows(2) {
        assert_eq!(unread(&items(pair[0]), &items(pair[1])), None, "{pair:?}");
    }
    let cited = r#"{"name": "n", "target": "t",
 "intent": {"ref": "r", "path": "p", "line": 1, "quote": "q"}}"#;
    assert_eq!(unread(&absent, &items(cited)), None);
    let (unnamed, nulled) = (r#"{"target": "t"}"#, r#"{"name": null, "target": "t"}"#);
    assert_eq!(unread(&items(unnamed), &items(nulled)), Some("its name"));
    let bare = items("{}");
    for (member, written, other) in [
        (
            "text",
            r#"{"text": "a text"}"#,
            r#"{"text": "another text"}"#,
        ),
        ("form", r#"{"form": "always"}"#, r#"{"form": false}"#),
        (
            "intent.kind",
            r#"{"intent": {"kind": "doc"}}"#,
            r#"{"intent": {"kind": "owner"}}"#,
        ),
        (
            "statement",
            r#"{"statement": ""}"#,
            r#"{"statement": {"a": 1}}"#,
        ),
    ] {
        let (held, other) = (items(written), items(other));
        let named = format!("its {member}");
        for (left, right) in [(&bare, &held), (&bare, &other), (&held, &other)] {
            assert_eq!(unread(left, right), Some(named.as_str()), "{written}");
            assert_eq!(unread(right, left), Some(named.as_str()), "{written}");
        }
    }
}

/// A record's cases are compared one by one. A test whose name is no text of the language hides
/// the outcome of no other case, and each named case brings its expected outcome and its block.
#[test]
fn a_test_name_that_is_no_text_hides_no_other_case_s_outcome() {
    let scratch = Scratch::new("pointer-items");
    let top = &scratch.0;
    let expected = top.join("verification/quint/expected.json");
    fs::create_dir_all(expected.parent().unwrap()).unwrap();
    let cases = r#"{"tests": ["good"], "cases": {"good": {"outcome": "ok"}, "\ud800": {"outcome": "ok"}},
 "blocked": {"good": "a gate"}}"#;
    fs::write(&expected, cases).unwrap();
    let catalog = r#"{"records": [{"id": "r", "job": "quint", "tests": ["good", "\ud800"],
 "controls": []}]}"#;
    let catalog = json::parse(catalog).unwrap();
    let environ = environ();
    let tree = Tree::new(top, &environ);
    let side = Registered::tree(tree.side, &catalog);
    let mut items = Vec::new();
    record_items(&side, Some("r"), LINKED, &mut HashSet::new(), &mut items).unwrap();
    let held = |name: &str| {
        items
            .iter()
            .find(|(held, _)| held == name)
            .map(|(_, item)| item)
    };
    let outcome = Item::Bytes(Some(br#"{"outcome": "ok"}"#.to_vec()));
    assert_eq!(
        held("the expected outcome of the case good"),
        Some(&outcome)
    );
    let gate = Item::Bytes(Some(br#""a gate""#.to_vec()));
    assert_eq!(held("the block of the case good"), Some(&gate));
    assert_eq!(items.len(), 5, "{items:?}");
    // A case that the record names again, among its tests or as a control's test, adds no
    // item: the record's own item holds each place it is named at.
    let again = r#"{"records": [{"id": "r", "job": "quint", "tests": ["good", "good"],
 "controls": [{"test": "good"}]}]}"#;
    let again = json::parse(again).unwrap();
    let side = Registered::tree(tree.side, &again);
    let mut items = Vec::new();
    record_items(&side, Some("r"), LINKED, &mut HashSet::new(), &mut items).unwrap();
    assert_eq!(items.len(), 3, "{items:?}");
    // The working tree's side crashes on a case with no expected outcome whichever way it was
    // made: a side with no commit is the working tree's, with or without a catalog lent to it.
    fs::write(
        top.join("verification/obligations.json"),
        json::line(&again),
    )
    .unwrap();
    let unlent = Registered::at(tree.side);
    let lacked = r#"{"cases": {}}"#;
    fs::write(&expected, lacked).unwrap();
    let lacking = record_items(
        &unlent,
        Some("r"),
        LINKED,
        &mut HashSet::new(),
        &mut Vec::new(),
    );
    assert!(lacking.is_err());
}

/// The cases the lane withholds from credit are read from the rule's own copy of the
/// expected-outcome file under the lane's validation of its `blocked` mapping: a block of a case
/// the record names is found with its count, and a mapping that names a case the file does not
/// declare, or a gate that is empty or no text, is a crash where the rule's copy alone read it
/// as no block or as a block.
#[test]
fn a_blocked_mapping_the_lane_refuses_is_a_crash_of_the_rule_s_own_reading() {
    let scratch = Scratch::new("pointer-blocked");
    let top = &scratch.0;
    let expected = top.join("verification/quint/expected.json");
    fs::create_dir_all(expected.parent().unwrap()).unwrap();
    let record = object(r#"{"tests": ["good"], "controls": []}"#);
    let (catalog, environ) = (Value::Null, environ());
    let blocked = |declared: &str| {
        fs::write(&expected, declared).unwrap();
        let side = Registered::tree(Tree::new(top, &environ).side, &catalog);
        let found = side.blocked(&record);
        found.map(|found| found.map(|(case, count)| (case.to_string(), count)))
    };
    let gated = blocked(r#"{"tests": ["good"], "blocked": {"good": "a gate"}}"#);
    assert_eq!(gated.unwrap(), Some(("good".to_owned(), 1)));
    let open = blocked(r#"{"tests": ["good", "other"], "blocked": {"other": "a gate"}}"#);
    assert_eq!(open.unwrap(), None);
    for refused in [
        r#"{"tests": ["good"], "blocked": {"other": "a gate"}}"#,
        r#"{"tests": ["good"], "blocked": {"good": ""}}"#,
        r#"{"tests": ["good"], "blocked": {"good": 7}}"#,
    ] {
        assert!(blocked(refused).is_err(), "{refused}");
    }
}

/// What one query of a record's blocked cases asks of the allocator does not grow with the
/// catalog. With the declaration and the queried record fixed, a side whose catalog holds
/// three hundred further records that name the same gated case asks for the bytes that a side
/// with the one record asks for, the side's one read of the declaration among them, so no
/// copy of the catalog and no gate kept for another record stays behind the query.
#[test]
fn a_block_query_asks_for_no_byte_more_beside_a_larger_catalog() {
    let scratch = Scratch::new("pointer-block-bytes");
    let top = &scratch.0;
    let expected = top.join("verification/quint/expected.json");
    fs::create_dir_all(expected.parent().unwrap()).unwrap();
    let declared = r#"{"tests": ["good"], "blocked": {"good": "a gate"}}"#;
    fs::write(&expected, declared).unwrap();
    const NAMED: &str = r#""job": "quint", "tests": ["good"], "controls": []"#;
    let record = object(&format!(r#"{{"id": "r", {NAMED}}}"#));
    let environ = environ();
    let asked = |others: usize| {
        let other = |at: usize| format!(r#", {{"id": "r{at}", {NAMED}}}"#);
        let others: String = (0..others).map(other).collect();
        let catalog = format!(r#"{{"records": [{{"id": "r", {NAMED}}}{others}]}}"#);
        let catalog = json::parse(&catalog).unwrap();
        let side = Registered::tree(Tree::new(top, &environ).side, &catalog);
        let counted = || {
            side.blocked(&record)
                .map(|found| found.map(|(_, count)| count))
        };
        let (found, bytes) = crate::heap::asked(counted);
        assert_eq!(found.unwrap(), Some(1));
        bytes
    };
    let (alone, among) = (asked(0), asked(300));
    assert!(
        alone > 0 && among == alone,
        "{alone} bytes beside no other record and {among} beside 300"
    );
}

/// The list is read where both of its readers give the same entries, each as it is written, and
/// is refused in each form they read differently, where Git would read an item as a pattern,
/// where it reads empty and past its bounds. A key that only holds the list's key in its name
/// opens no list.
#[test]
fn the_frozen_paths_are_read_only_in_a_form_both_list_readers_give_alike() {
    let project =
        "scope:\n  - x\nfrozen_paths:\n  - a/b.rs\n  - c/d/\n\n  # kept\ntools:\n  - t 1\n";
    assert_eq!(
        frozen_paths(project),
        Ok(vec!["a/b.rs".to_owned(), "c/d/".to_owned()])
    );
    let other = "not_frozen_paths:\n  - x\nfrozen_paths:\n  - a\nfrozen_paths_old:\n  - y\n";
    assert_eq!(frozen_paths(other), Ok(vec!["a".to_owned()]));
    // A quoted key that only holds the list's key, with a space or a colon inside its quotes,
    // is another key to both readers and opens no second list.
    let quoted =
        "' frozen_paths ':\n  - x\nfrozen_paths:\n  - a\n\"frozen_paths: previous\":\n  - y\n";
    assert_eq!(frozen_paths(quoted), Ok(vec!["a".to_owned()]));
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
        (many.as_str(), "holds over 512 items"),
        ("frozen_paths:\n", "reads empty"),
        ("frozen_paths:\ntools:\n  - a\n", "reads empty"),
        ("tools:\n  - a\n", "on 0 lines"),
        ("frozen_paths:\n  - a\nfrozen_paths:\n  - b\n", "on 2 lines"),
        (
            "frozen_paths:\n  - a\n\"frozen_paths\":\n  - b\n",
            "on 2 lines",
        ),
        (
            "frozen_paths:\n  - a\n'frozen_paths':\n  - b\n",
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
        (
            "frozen_paths:\n  - a\n\u{1f}# c\n  - b\n",
            "white space other than a space",
        ),
        (
            "frozen_paths:\n  - a\n\u{1f}key: v\n  - b\n",
            "white space other than a space",
        ),
        ("frozen_paths:\n  - a\n    b\n", "a line that is no item"),
    ] {
        let refused = frozen_paths(text).unwrap_err();
        assert!(refused.contains(part), "{text:?}: {refused}");
    }
}

/// Each item of the list stands at the first item's indentation. A dash line that stands
/// deeper than the item above it is a part of that item's text to a YAML reader and an item of
/// its own to the chaos contract's reader, and one that stands less deep is no entry of the
/// same sequence, so the list is refused by the sentence that names the line. A blank line and
/// a comment are held to no indentation, and the items of another key are none of the list.
/// The two project files of the tree read as the lists the chaos contract's reader gives.
#[test]
fn a_frozen_list_whose_items_stand_at_more_than_one_indentation_is_refused() {
    for (text, line) in [
        ("frozen_paths:\n  - a\n    - b\n", "    - b"),
        ("frozen_paths:\n    - a\n  - b\n", "  - b"),
        (
            "frozen_paths:\n  - a\n\n      # deeper\n  - b\n   - c\n  - d\n",
            "   - c",
        ),
    ] {
        let stated = format!(
            "its item line {line:?} stands at another indentation than the list's first item, which the list's two readers read differently"
        );
        assert_eq!(frozen_paths(text), Err(stated), "{text:?}");
    }
    let parted = "scope:\n - x\nfrozen_paths:\n    - a\n\n# c\n        # deeper\n \n    - b\ntools:\n  - t\n";
    assert_eq!(
        frozen_paths(parted),
        Ok(vec!["a".to_owned(), "b".to_owned()])
    );
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for project in [
        "chaos/project.yaml",
        "crates/kestrike-tools/tests/chaos_contract_streams/project.yaml",
    ] {
        let text = fs::read_to_string(top.join(project)).unwrap();
        let shared = yaml_list(&Text::from(text.as_str()), "frozen_paths", None);
        let shared: Vec<String> = shared.iter().map(Text::to_string).collect();
        assert!(!shared.is_empty(), "{project}");
        assert_eq!(frozen_paths(&text), Ok(shared), "{project}");
    }
}

/// A line of the list holds no white space but spaces, and no item is a dash alone. A YAML
/// reader takes a space alone as indentation and as the blank behind an item's dash, so a
/// line that opens with a space and a no-break space is a text to it and no item, and an
/// item that ends in a no-break space names another file than the one the chaos contract's
/// reader gives, which strips it; a tab is refused with it, ahead of the dash, behind it and
/// at the line's end, and so is such a character in a comment's line or in a line that reads
/// blank. An item that is a dash alone is a list inside the list to a YAML reader and the
/// path `-` to the chaos contract's. Each is refused by the sentence that names the line or
/// the item. A line outside the list that is white space throughout and holds such a
/// character is a text to a YAML reader, which then finds no mapping with the list's key,
/// and blank to the chaos contract's: it is refused as a line that opens with white space
/// other than a space. Spaces at a line's end, a blank line of spaces and a path that opens with a dash
/// stay, and the two project files of the tree read as the lists the chaos contract's reader
/// gives.
#[test]
fn a_frozen_list_s_line_with_white_space_other_than_a_space_and_a_dash_alone_are_refused() {
    let spaced = [
        ("frozen_paths:\n \u{a0}- a\n \u{a0}- b\n", " \u{a0}- a"),
        ("frozen_paths:\n \t- a\n \t- b\n", " \t- a"),
        ("frozen_paths:\n  - a\n  -\u{a0}b\n", "  -\u{a0}b"),
        ("frozen_paths:\n  - a\n  -\tb\n", "  -\tb"),
        ("frozen_paths:\n  - a\u{a0}\n", "  - a\u{a0}"),
        ("frozen_paths:\n  - a\t\n", "  - a\t"),
        ("frozen_paths:\n  - a\u{2003}\n", "  - a\u{2003}"),
        ("frozen_paths:\n \u{a0}# c\n  - a\n", " \u{a0}# c"),
        ("frozen_paths:\n  - a\n \u{a0}\n  - b\n", " \u{a0}"),
    ];
    let dashes = ["frozen_paths:\n  - -\n", "frozen_paths:\n  - a\n  -  -  \n"];
    let texts = spaced.iter().map(|(text, _)| *text).chain(dashes);
    let read = |text: &str| Some(format!("{text:?} reads as {:?}", frozen_paths(text).ok()?));
    let taken: Vec<String> = texts.filter_map(read).collect();
    assert_eq!(taken, Vec::<String>::new());
    for (text, line) in spaced {
        let stated = format!(
            "its list's line {line:?} holds white space other than a space, which the list's two readers read differently"
        );
        assert_eq!(frozen_paths(text), Err(stated), "{text:?}");
    }
    for text in dashes {
        let stated = "its list holds an item that is a dash alone, which one of the list's two readers reads as a list inside the list";
        assert_eq!(frozen_paths(text), Err(stated.to_owned()), "{text:?}");
    }
    for (text, line) in [
        ("\u{a0}\nfrozen_paths:\n  - a\n", "\u{a0}"),
        ("\u{1f}\nfrozen_paths:\n  - a\n", "\u{1f}"),
        ("frozen_paths:\n  - a\nb: c\n\u{2003}\n", "\u{2003}"),
        ("a: b\n  \u{a0} \nfrozen_paths:\n  - a\n", "  \u{a0} "),
        ("\t\nfrozen_paths:\n  - a\n", "\t"),
    ] {
        let stated = format!(
            "its line {line:?} opens with white space other than a space, which the list's two readers read differently"
        );
        assert_eq!(frozen_paths(text), Err(stated), "{text:?}");
    }
    let spaces = "  \na: b\n \nfrozen_paths:\n  - a\nb: c\n   \n";
    assert_eq!(frozen_paths(spaces), Ok(vec!["a".to_owned()]));
    let kept = "frozen_paths:\n  - a  \n    \n  # c\n  - -b\n  - c/\ntools:\n  - t\u{a0}\n";
    let kept = frozen_paths(kept).expect("spaces alone stand in the list's lines");
    assert_eq!(kept, ["a", "-b", "c/"]);
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for project in [
        "chaos/project.yaml",
        "crates/kestrike-tools/tests/chaos_contract_streams/project.yaml",
    ] {
        let text = fs::read_to_string(top.join(project)).unwrap();
        let shared = yaml_list(&Text::from(text.as_str()), "frozen_paths", None);
        let shared: Vec<String> = shared.iter().map(Text::to_string).collect();
        assert!(!shared.is_empty(), "{project}");
        assert_eq!(frozen_paths(&text), Ok(shared), "{project}");
    }
}

/// The list's opening line holds nothing behind the key but spaces. A YAML reader takes a
/// key's colon only with a blank or the line's end behind it, and reads a no-break space, a
/// wider space or a control character there as a part of a text, so the line names no key
/// to it, where the chaos contract's reader takes each as a blank and gives the list. A tab
/// is refused with them, as in a line of the list. Spaces behind the key stay.
#[test]
fn a_frozen_list_s_opening_line_holds_nothing_behind_the_key_but_spaces() {
    let behind = ["\u{a0}", "\u{1f}", "\t", " \u{a0} ", "\u{2003}"];
    let text = |behind: &str| format!("frozen_paths:{behind}\n  - a\n");
    let read = |behind: &&str| {
        let read = frozen_paths(&text(behind)).ok()?;
        Some(format!("{:?} reads as {read:?}", text(behind)))
    };
    let taken: Vec<String> = behind.iter().filter_map(read).collect();
    assert_eq!(taken, Vec::<String>::new());
    for behind in behind {
        let line = format!("frozen_paths:{behind}");
        let stated = format!(
            "its line {line:?} holds text behind the key or spells it otherwise, which the list's two readers read differently"
        );
        assert_eq!(frozen_paths(&text(behind)), Err(stated), "{behind:?}");
    }
    assert_eq!(frozen_paths(&text("  ")), Ok(vec!["a".to_owned()]));
}

const LIST: &str = "verification/ledgers.txt";
const LINE: &str = "verification/e/ledger.json";

/// `said` is what the rule says of a head against the commit `base`, with the ledgers `named`
/// or, with none named, the list's: each refusal as its code and its reason.
fn said(top: &Path, environ: &Environ, named: &[&str], base: &str) -> Result<Vec<String>, Fault> {
    let quint = Runner::new(Starts::own(top));
    let named: Vec<OsString> = named.iter().map(OsString::from).collect();
    let pointed = judgment(
        top,
        environ,
        &Value::Null,
        &Value::Null,
        &quint,
        &named,
        Some(base),
    )?;
    let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
    Ok(pointed.refusals.iter().map(said).collect())
}

/// The rule reads a file of a commit only as the one blob its path names, and a read that fails
/// is a crash and never an absence, which would pass a line dropped from the base's list and a
/// ledger the head deletes. For each of the two reads, the base's list file and a named ledger
/// that the base holds and the head lacks, the stand-in for Git gives the listing of the file a
/// second entry, another file's blob, an annotated tag of the blob, no size and a size past the
/// read limit, and fails the listing and the print of the blob. A path the base lacks is an
/// absence under Git's own listing and a crash under a failed one.
#[test]
fn a_commit_s_file_is_read_as_the_one_blob_its_path_names_or_is_a_crash() {
    const ABSENT: &str = "verification/n/ledger.json";
    let files: [(&str, &[u8]); 3] = [
        (LIST, b"verification/e/ledger.json\n"),
        (LINE, br#"{"rows": []}"#),
        ("other.txt", b"another file\n"),
    ];
    let scratch = repository("pointer-bound", &files);
    let top = &scratch.0;
    let base = commit(top, "base");
    fs::write(top.join(LIST), "").unwrap();
    fs::remove_file(top.join(LINE)).unwrap();
    let other = blob_id(top, &base, "other.txt");
    let bin = Scratch::new("pointer-bound-bin");
    let (log, listed, named, failing) = (
        bin.0.join("git.log"),
        bin.0.join("listing"),
        bin.0.join("named"),
        bin.0.join("failing"),
    );
    let asked = |path: &str| {
        let line = format!("rev-parse --verify --quiet --end-of-options {base}:{path}");
        shell_word(&line)
    };
    let answers = format!(
        "*) if /usr/bin/grep -q -x -F -e \"$line\" {failing}; then exit 3; fi\ncase \"$line\" in\n'--literal-pathspecs ls-tree '*) if [ -s {listed} ]; then exec /usr/bin/cat {listed}; fi;;\n{list}|{ledger}) if [ -s {named} ]; then exec /usr/bin/cat {named}; fi;;\nesac;;",
        failing = shell_word(&failing),
        listed = shell_word(&listed),
        list = asked(LIST),
        ledger = asked(LINE),
        named = shell_word(&named),
    );
    let environ = stand_in(&bin.0, &log, &answers);
    let read = |names: &[&str], listing: &str, answer: &str, fails: &str| {
        fs::write(&listed, listing).unwrap();
        fs::write(&named, answer).unwrap();
        fs::write(&failing, format!("{fails}\n")).unwrap();
        said(top, &environ, names, &base)
    };
    let listing =
        |path: &str| format!("--literal-pathspecs ls-tree -z -l --full-tree {base} -- {path}");
    let deleted = format!(
        "ledger-deleted: {LINE}: the base holds this ledger and the head holds no file there"
    );
    let dropped =
        format!("ledger-list: {LIST}: the base's list names {LINE} and the head's does not");
    let reads: [(&str, &[&str], String); 2] = [(LIST, &[], dropped), (LINE, &[LINE], deleted)];
    for (path, names, sound) in reads {
        let read = |listing: &str, answer: &str, fails: &str| read(names, listing, answer, fails);
        let held = blob_id(top, &base, path);
        let size = fs::metadata(top.join("other.txt")).unwrap().len();
        let author = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
        let name = format!("tagged-{}", held.get(..8).unwrap());
        let tagging = ["tag", "-a", "-m", "note", name.as_str(), held.as_str()];
        git(top, &[&author[..], &tagging[..]].concat());
        let tag = String::from_utf8(git(top, &["rev-parse", name.as_str()]).stdout).unwrap();
        let tag = tag.trim();
        let record = |id: &str, size: &str| format!("100644 blob {id} {size}\t{path}\0");
        let unreadable = |reason: &str| format!("Crash: unreadable {path} at {base}{reason}");

        assert_eq!(read("", "", "").unwrap(), [sound], "{path}");
        let twice = [record(&held, "27"), record(&held, "27")].concat();
        let reason = ": the tree lists it twice";
        assert_eq!(crash(read(&twice, "", "")), unreadable(reason));
        let reason = ": its path names another object than its listed entry";
        assert_eq!(
            crash(read(&record(&other, &size.to_string()), "", "")),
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
        assert_eq!(crash(read("", "", &listing(path))), unreadable(""));
        let printing = format!("cat-file blob {held}");
        assert_eq!(crash(read("", "", &printing)), unreadable(""));
    }
    let lacked = read(&[ABSENT], "", "", "").unwrap();
    let argument = format!(
        "ledger-argument: {ABSENT}: --ledger names it, and it is no regular file below the top of the tree and no ledger of the base"
    );
    assert_eq!(lacked, [argument]);
    let failed = read(&[ABSENT], "", "", &listing(ABSENT));
    assert_eq!(
        crash(failed),
        format!("Crash: unreadable {ABSENT} at {base}")
    );
}

/// The rule's Git children name each path as it is written, whatever pathspec mode the
/// environment of the run sets. Git refuses the literal mode beside the glob mode and beside the
/// mode that folds case, so under either variable the rule's read of a commit's file, here the
/// base's list of ledgers, would end in a crash; the rule hands neither variable to a child.
#[test]
fn a_pathspec_mode_of_the_environment_reaches_no_git_child_of_the_rule() {
    let files: [(&str, &[u8]); 2] = [
        (LIST, b"verification/e/ledger.json\n"),
        (LINE, br#"{"rows": []}"#),
    ];
    let scratch = repository("pointer-modes", &files);
    let top = &scratch.0;
    let base = commit(top, "base");
    fs::write(
        top.join("verification/e/project.yaml"),
        "frozen_paths:\n  - a\n",
    )
    .unwrap();
    let bin = Scratch::new("pointer-modes-bin");
    for mode in crate::git::PATHSPEC_MODES {
        let mut given = stand_in(&bin.0, &bin.0.join("git.log"), "");
        given.push((mode.into(), "1".into()));
        assert_eq!(said(top, &given, &[], &base).unwrap(), [""; 0], "{mode}");
    }
}

/// A record's case is resolved to the one case the Quint runner lists under its name: a name
/// the runner lists more than once stands for no model and no exhaustive check, since its first
/// case would give the model and any of them the check, and the property that links the record
/// is refused by the case's name. The same record with the name's one case passes. Each model
/// that a case reads is asked of the target's paths, by the names of the case's input files
/// that are files of the models' directory: a target without one is refused by the model's
/// path, and a case whose inputs the runner does not list refuses the link, where the family's
/// model alone would pass it.
#[test]
fn a_case_the_runner_lists_more_than_once_resolves_to_no_case() {
    use super::quint_cases_tests::{case, listing};
    let scratch = Scratch::new("pointer-cases");
    let top = scratch.0.as_path();
    let files = [
        (
            "formal/ledger.json",
            r#"{"targets": [{"id": "t", "backend": "quint", "artifact": "quint", "bounds": "b",
              "paths": ["quint/a.qnt", "crates/kestrike-tools/src/quint_check/a.rs"]}],
             "properties": [{"id": "p", "target": "t", "name": "P", "status": "unchecked",
              "bounds": null, "check": null,
              "intent": {"ref": "verification/obligations.json, record m"}}]}"#,
        ),
        ("quint/a.qnt", "module a {}\n"),
        ("quint/read.qnt", "module read {}\n"),
        ("crates/kestrike-tools/src/quint_check/a.rs", "\n"),
    ];
    for (path, text) in files {
        let place = top.join(path);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(place, text).unwrap();
    }
    let catalog = json::parse(
        r#"{"records": [{"id": "m", "job": "quint", "tests": ["kept"],
            "controls": [{"test": "twice"}]}]}"#,
    )
    .unwrap();
    let said = |cases: &[String], second: &str| {
        let listed = Scratch::new("pointer-cases-runner");
        let quint = listing(&listed, &format!("[{}]", cases.join(", ")));
        if !second.is_empty() {
            fs::write(listed.0.join("supervisor.case.2"), second).unwrap();
        }
        let named = [OsString::from("formal/ledger.json")];
        let pointed = judgment(
            top,
            &Environ::new(),
            &catalog,
            &Value::Null,
            &quint,
            &named,
            None,
        )
        .unwrap();
        let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
        pointed.refusals.iter().map(said).collect::<Vec<_>>()
    };
    let head = "ledger-link: formal/ledger.json: property p: ";
    let (kept, twice) = (case("kept", "a", ""), case("twice", "a", ""));
    assert_eq!(said(&[kept.clone(), twice.clone()], ""), [""; 0]);
    let other = case("twice", "b", r#""command": "simulate""#);
    let reason =
        r#"its record names the case "twice", which the Quint runner lists more than once"#;
    let refused = said(&[kept.clone(), twice.clone(), other], "");
    assert_eq!(refused, [format!("{head}{reason}")]);
    let reads = r#""inputs": {"a.qnt": "", "case.qnt": "", "read.qnt": ""}"#;
    let reason =
        "its target's paths hold no quint/read.qnt, a model that a case of its record reads";
    let refused = said(&[kept.clone(), case("twice", "a", reads)], "");
    assert_eq!(refused, [format!("{head}{reason}")]);
    // An input that names a model the tree lacks is asked of the target's paths as well: only
    // the instance the runner generates is left out, by its one name.
    let gone = r#""inputs": {"a.qnt": "", "case.qnt": "", "gone.qnt": ""}"#;
    let reason =
        "its target's paths hold no quint/gone.qnt, a model that a case of its record reads";
    let refused = said(&[kept.clone(), case("twice", "a", gone)], "");
    assert_eq!(refused, [format!("{head}{reason}")]);
    let reason =
        r#"its record names the case "twice", whose inputs the Quint runner does not list"#;
    let refused = said(&[kept, twice], r#"{"name": "another", "inputs": {}}"#);
    assert_eq!(refused, [format!("{head}{reason}")]);
}

/// The rule asks the Quint runner for the inputs of a record's cases in one start and judges
/// that start by its own end. A reply that is a listing of the cases whose parse finds no room
/// ends the run as the crash of that read, on one refused request, where the same reply read
/// with room passes the link. A start by which the runner refuses the listing, at exit 2 with
/// no output and one line on its standard error, refuses the property's link with the runner's
/// line. An end that is no such refusal is the start's crash: the listing's own status for a
/// read of a model that found no room, an output
/// beside the line, two lines, a line no line feed closes, no line, an empty line, a line that
/// is no UTF-8. A listing that gave that read the refusal's status would refuse the link for
/// it. A reading that takes an empty line as a sentence, or that reads the standard
/// error with a replacement for what is no UTF-8, refuses the link for the last two. Each row
/// makes one start with `--case` pairs behind the fields listing: no second start is asked
/// which answer the first one gave. The fields listing holds the wide member of the reply and
/// is read with room ahead of the rule, so the reply to the named start is the one read under
/// the limit.
#[test]
fn the_named_listing_is_judged_by_the_end_of_its_one_start() {
    use super::quint_cases_tests::{case, start, starts};
    use super::test_support::no_room;
    use crate::heap::{limited, refusals};
    use crate::quint_check::listing::NO_ROOM;
    const STAND_IN: &str = r#"echo "$*" >> "$0.starts"
case "$*" in *--case*) . "$0.named" ;; *) cat "$0.cases" ;; esac
"#;
    const NAMED: &str = "--case kept --case twice";
    let scratch = Scratch::new("pointer-named-start");
    let top = scratch.0.as_path();
    let files = [
        (
            "formal/ledger.json",
            r#"{"targets": [{"id": "t", "backend": "quint", "artifact": "quint", "bounds": "b",
              "paths": ["quint/a.qnt", "crates/kestrike-tools/src/quint_check/a.rs"]}],
             "properties": [{"id": "p", "target": "t", "name": "P", "status": "unchecked",
              "bounds": null, "check": null,
              "intent": {"ref": "verification/obligations.json, record m"}}]}"#,
        ),
        ("quint/a.qnt", "module a {}\n"),
        ("crates/kestrike-tools/src/quint_check/a.rs", "\n"),
    ];
    for (path, text) in files {
        let place = top.join(path);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(place, text).unwrap();
    }
    let catalog = json::parse(
        r#"{"records": [{"id": "m", "job": "quint", "tests": ["kept"],
            "controls": [{"test": "twice"}]}]}"#,
    )
    .unwrap();
    let sampled = format!(r#""samples": {}"#, wide("0", "0"));
    let (kept, twice) = (case("kept", "a", &sampled), case("twice", "a", ""));
    let fields = format!("[{kept}, {twice}]");
    // What the rule says where the stand-in answers a start with `--case` pairs by `named`, a
    // text of the shell, under `limit` where one is given, with the starts it made.
    let judged = |named: &str, limit: Option<usize>| {
        let listed = Scratch::new("pointer-named-start-runner");
        let file = |name: &str| listed.0.join(format!("supervisor.{name}"));
        fs::write(file("cases"), &fields).unwrap();
        fs::write(file("named"), named).unwrap();
        let quint = Runner::new(super::starts_tests::stand_in(&listed, STAND_IN));
        assert!(quint.cases().is_ok(), "the fields listing reads with room");
        let ledgers = [OsString::from("formal/ledger.json")];
        let environ = Environ::new();
        let said = || {
            let pointed = judgment(
                top,
                &environ,
                &catalog,
                &Value::Null,
                &quint,
                &ledgers,
                None,
            );
            let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
            match pointed {
                Ok(pointed) => Ok(pointed.refusals.iter().map(said).collect::<Vec<_>>()),
                Err(fault) => Err(fault.to_string()),
            }
        };
        let (said, refused) = match limit {
            Some(limit) => refusals(|| limited(limit, said)),
            None => (said(), 0),
        };
        (said, refused, starts(&listed))
    };
    let one_start = vec![start("--fields"), start(NAMED)];

    // The reply to the named start is the listing the fields form holds.
    let printed = "cat \"$0.cases\"\n";
    let no_room = format!(
        "Crash: quint-check cases {NAMED} printed an output whose read found no room: {}",
        no_room(&fields)
    );
    assert_eq!(
        judged(printed, Some(ROOM)),
        (Err(no_room), 1, one_start.clone())
    );
    assert_eq!(
        judged(printed, None),
        (Ok(Vec::new()), 0, one_start.clone())
    );

    let head = "ledger-link: formal/ledger.json: property p: ";
    let line = "quint-check: cannot read quint/gone.qnt";
    let refusal = format!(
        r#"{head}the Quint runner refuses to list the inputs of the cases its record names: "{line}""#
    );
    let refuses = format!("echo '{line}' >&2; exit 2\n");
    assert_eq!(
        judged(&refuses, None),
        (Ok(vec![refusal]), 0, one_start.clone())
    );

    let ended = |code: u8, said: &str| {
        format!("Crash: quint-check cases {NAMED} ended with exit {code} and standard error {said}")
    };
    let line_fed = format!(r"'{line}\n'");
    let others = [
        (
            format!("echo '{line}' >&2; exit {NO_ROOM}\n"),
            ended(NO_ROOM, &line_fed),
        ),
        (
            format!("echo '[]'; echo '{line}' >&2; exit 2\n"),
            ended(2, &line_fed),
        ),
        (
            format!("echo '{line}' >&2; echo more >&2; exit 2\n"),
            ended(2, &format!(r"'{line}\nmore\n'")),
        ),
        (
            format!("printf '%s' '{line}' >&2; exit 2\n"),
            ended(2, &format!("'{line}'")),
        ),
        ("exit 2\n".to_owned(), ended(2, "''")),
        ("echo >&2; exit 2\n".to_owned(), ended(2, r"'\n'")),
        (
            "printf '\\377\\n' >&2; exit 2\n".to_owned(),
            ended(2, "'\u{fffd}\\n'"),
        ),
    ];
    for (named, crash) in others {
        assert_eq!(
            judged(&named, None),
            (Err(crash), 0, one_start.clone()),
            "{named}"
        );
    }
}

/// `held` makes a repository whose one commit holds a formal ledger with the property `p`,
/// which reads `unchecked` over the Quint record `m` with the one test `twice`, and whose
/// working tree holds the property as `held-bounded` with its check at that commit and its
/// record file. It returns the repository with the catalog and the commit's id.
fn held(label: &str) -> (Scratch, Value, String) {
    const CATALOG: &str =
        r#"{"records": [{"id": "m", "job": "quint", "tests": ["twice"], "controls": []}]}"#;
    let ledger = |status: &str, bounds: &str, check: &str| {
        format!(
            r#"{{"targets": [{{"id": "t", "backend": "quint", "artifact": "quint", "bounds": "b",
              "paths": ["quint/a.qnt", "crates/kestrike-tools/src/quint_check/a.rs"]}}],
             "properties": [{{"id": "p", "target": "t", "name": "P", "status": {status},
              "bounds": {bounds}, "check": {check},
              "intent": {{"ref": "verification/obligations.json, record m"}}}}]}}"#
        )
    };
    let unchecked = ledger(r#""unchecked""#, "null", "null");
    let files: [(&str, &[u8]); 5] = [
        ("formal/ledger.json", unchecked.as_bytes()),
        ("quint/a.qnt", b"module a {}\n"),
        ("crates/kestrike-tools/src/quint_check/a.rs", b"\n"),
        ("verification/obligations.json", CATALOG.as_bytes()),
        (
            "verification/quint/expected.json",
            br#"{"cases": {"twice": {"outcome": "ok Inv", "distinct": 1}}}"#,
        ),
    ];
    let scratch = repository(label, &files);
    let base = commit(&scratch.0, "base");
    let check = format!(r#""quint:m@{base}""#);
    let held = ledger(r#""held-bounded""#, r#""b""#, &check);
    fs::write(scratch.0.join("formal/ledger.json"), held).unwrap();
    let filed = scratch.0.join("formal/records/properties");
    fs::create_dir_all(&filed).unwrap();
    let record = format!(r#"{{"status": "held-bounded", "bounds": "b", "check": {check}}}"#);
    fs::write(filed.join("p.json"), record).unwrap();
    (scratch, json::parse(CATALOG).unwrap(), base)
}

/// `held_judged` is what the rule says of the ledger of [`held`] under `environ`, where the
/// Quint runner lists `cases`: its refusals, or the fault that ended the judgment.
fn held_judged(
    top: &Path,
    catalog: &Value,
    environ: &Environ,
    cases: &[String],
) -> Result<Vec<String>, Fault> {
    let listed = Scratch::new("pointer-held-runner");
    let quint = super::quint_cases_tests::listing(&listed, &format!("[{}]", cases.join(", ")));
    let named = [OsString::from("formal/ledger.json")];
    let pointed = judgment(top, environ, catalog, &Value::Null, &quint, &named, None)?;
    let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
    Ok(pointed.refusals.iter().map(said).collect())
}

/// `held_said` is the refusals of [`held_judged`] for a judgment that ends in no fault.
fn held_said(top: &Path, catalog: &Value, environ: &Environ, cases: &[String]) -> Vec<String> {
    held_judged(top, catalog, environ, cases).unwrap()
}

/// A held property's test that the Quint runner lists twice, once as an exhaustive check and
/// once as a sampled one, is refused for the repeated name in either order of the two entries:
/// neither entry's check stands for the name. The name's one exhaustive entry is the control,
/// under which the held status passes, and its one sampled entry is no exhaustive check.
#[test]
fn a_held_property_s_test_that_the_runner_lists_twice_is_refused_in_either_order() {
    use super::quint_cases_tests::case;
    let (scratch, catalog, _) = held("pointer-held-twice");
    let environ = environ();
    let said = |cases: &[String]| held_said(&scratch.0, &catalog, &environ, cases);
    let checked = case("twice", "a", r#""invariant": "Inv""#);
    let sampled = case("twice", "a", r#""command": "simulate", "invariant": "Inv""#);
    assert_eq!(said(std::slice::from_ref(&checked)), [""; 0]);
    let head = "formal/ledger.json: property p: ";
    let twice = format!(
        r#"ledger-link: {head}its record names the case "twice", which the Quint runner lists more than once"#
    );
    for listed in [
        [checked.clone(), sampled.clone()],
        [sampled.clone(), checked],
    ] {
        assert_eq!(said(&listed), [twice.as_str()]);
    }
    let unchecked = format!(
        "ledger-held: {head}its record m names no test that the Quint runner lists as an exhaustive check"
    );
    let refused = said(&[sampled]);
    assert!(
        refused.len() == 1 && refused[0].starts_with(&unchecked),
        "{refused:?}"
    );
}

/// The rule reads a held property's expected outcomes through no link: with the file moved
/// aside and a link to it in its place, the judgment ends in the rule's own crash, whether or
/// not the `blocked` mapping of the linked file names the record's case. A reader of the
/// file's ordinary pathname would pass the held status through the first link, and through the
/// second refuse it for a blocked case.
#[test]
fn a_held_property_s_expected_outcomes_behind_a_link_are_the_rule_s_own_crash() {
    use std::os::unix::fs::symlink;

    use super::quint_cases_tests::case;
    let checked = case("twice", "a", r#""invariant": "Inv""#);
    let gated = r#", "tests": ["twice"], "blocked": {"twice": "a gate"}"#;
    for gate in ["", gated] {
        let (scratch, catalog, _) = held("pointer-held-link");
        let file = scratch.0.join("verification/quint/expected.json");
        let outcomes = r#""cases": {"twice": {"outcome": "ok Inv", "distinct": 1}}"#;
        let aside = file.with_file_name("aside");
        fs::write(aside, format!("{{{outcomes}{gate}}}")).unwrap();
        fs::remove_file(&file).unwrap();
        symlink("aside", &file).unwrap();
        let listed = std::slice::from_ref(&checked);
        let judged = held_judged(&scratch.0, &catalog, &environ(), listed);
        let fault = judged.err().map(|fault| fault.to_string());
        let crash = "Crash: unreadable verification/quint/expected.json in the working tree";
        assert_eq!(fault.as_deref(), Some(crash), "{gate}");
    }
}

/// The rule reads the cases that the lane withholds from a credited row through no link below
/// the checkout's top, as it
/// reads a held property's expected outcomes. A verification ledger's row reads `credited` over
/// the Quint record `m`. With the expected-outcome file in its place the judgment passes the row
/// where the file's `blocked` mapping is empty and refuses it where the mapping names the
/// record's case. With the file moved aside and a link to it in its place, both judgments end
/// in the rule's own crash. A rule that took the `blocked` mapping from the file's ordinary
/// pathname would refuse the row through the second link for its blocked case; through the
/// first it would end in the same crash, at its read of the case's pinned outcome.
#[test]
fn a_credited_row_s_blocked_cases_behind_a_link_are_the_rule_s_own_crash() {
    use std::os::unix::fs::symlink;

    use super::quint_cases_tests::{case, listing};
    const CATALOG: &str =
        r#"{"records": [{"id": "m", "job": "quint", "tests": ["twice"], "controls": []}]}"#;
    let catalog = json::parse(CATALOG).unwrap();
    let listed = Scratch::new("pointer-row-link-runner");
    let checked = case("twice", "a", r#""invariant": "Inv""#);
    let quint = listing(&listed, &format!("[{checked}]"));
    let row = format!(
        r#"{{"rows": [{{"id": "r", "status": "credited", "judge": "scripts/tool.sh verify-receipts row --ledger {LINE} --row r --job quint --record m", "statement": {{"path": "s.md"}}, "mutant": {{"path": "t.rs", "old": "a", "new": "b", "expect": "c"}}}}]}}"#
    );
    let withheld = format!(
        r#"ledger-link: {LINE}: row r: its record m holds a blocked case, which the lane withholds from credit: "twice" of 1 such cases"#
    );
    let crash = "Crash: unreadable verification/quint/expected.json in the working tree";
    for (gate, direct) in [
        ("{}", Vec::new()),
        (r#"{"twice": "a gate"}"#, vec![withheld]),
    ] {
        let scratch = Scratch::new("pointer-row-link");
        let top = scratch.0.as_path();
        let file = top.join("verification/quint/expected.json");
        let declared = format!(
            r#"{{"tests": ["twice"], "cases": {{"twice": {{"outcome": "ok Inv", "distinct": 1}}}}, "blocked": {gate}}}"#
        );
        let written = [
            (file.clone(), declared.as_str()),
            (top.join(LINE), row.as_str()),
            (
                top.join("verification/e/project.yaml"),
                "frozen_paths:\n  - a\n",
            ),
        ];
        for (place, text) in written {
            fs::create_dir_all(place.parent().unwrap()).unwrap();
            fs::write(place, text).unwrap();
        }
        let judged = || {
            let named = [OsString::from(LINE)];
            let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
            match judgment(
                top,
                &environ(),
                &catalog,
                &Value::Null,
                &quint,
                &named,
                None,
            ) {
                Ok(pointed) => Ok(pointed.refusals.iter().map(said).collect::<Vec<_>>()),
                Err(fault) => Err(fault.to_string()),
            }
        };
        assert_eq!(judged(), Ok(direct), "{gate}, the file");
        fs::rename(&file, file.with_file_name("aside")).unwrap();
        symlink("aside", &file).unwrap();
        assert_eq!(judged(), Err(crash.to_owned()), "{gate}, a link");
    }
}

/// A held property whose one exhaustive test counts under a step earns no credit where the
/// rule holds no file that states a step for the test's family: the fields listing states the
/// search of the case whole, as a site of the family `a` would, and no file is held to the
/// check's commit for that family, so nothing binds what the runner declared of the case when
/// the check was made. The control is the same case with no step, which counts by its
/// declaration alone. A rule that binds the files of the families it knows and passes every
/// other family's stepped test credits this one.
#[test]
fn a_held_property_s_stepped_test_of_a_family_with_no_stating_file_earns_no_credit() {
    use super::quint_cases_tests::case;
    const WHOLE: &str = r#"{"step": "rooted", "turns": [], "count": 0, "action": "step", "model_init": true, "reduced": false, "pinned": true}"#;
    let (scratch, catalog, _) = held("pointer-held-stepped-family");
    let environ = environ();
    let said = |members: &str| {
        held_said(
            &scratch.0,
            &catalog,
            &environ,
            &[case("twice", "a", members)],
        )
    };
    assert_eq!(said(r#""invariant": "Inv""#), [""; 0]);
    let stepped = format!(r#""invariant": "Inv", "step": "rooted", "stepped": {WHOLE}"#);
    let unknown = r#"ledger-held: formal/ledger.json: property p: the rule knows no file of the Quint runner that states the step of the case "twice", of the family "a""#;
    assert_eq!(said(&stepped), [unknown]);
}

/// The read of a held property's files at the commit its check names stands under each
/// variable that sets Git's pathspec mode: the judgment is the one without the variable, a
/// pass where the files stand as at that commit and the refusal that names the file where one
/// differs from that commit's.
#[test]
fn a_held_property_is_judged_at_its_check_s_commit_alike_under_each_pathspec_mode() {
    use super::quint_cases_tests::case;
    let (scratch, catalog, base) = held("pointer-held-modes");
    let top = scratch.0.as_path();
    let listed = [case("twice", "a", r#""invariant": "Inv""#)];
    let said = |mode: Option<&str>| {
        let mut given = environ();
        given.extend(mode.map(|mode| (mode.into(), "1".into())));
        held_said(top, &catalog, &given, &listed)
    };
    let modes = crate::git::PATHSPEC_MODES.map(Some);
    for mode in [None].into_iter().chain(modes) {
        assert_eq!(said(mode), [""; 0], "{mode:?}");
    }
    fs::write(top.join("quint/a.qnt"), "module a { }\n").unwrap();
    let differs = format!(
        "ledger-held: formal/ledger.json: property p: the file quint/a.qnt at the commit {base} its check names differs from the working tree's"
    );
    for mode in [None].into_iter().chain(modes) {
        assert_eq!(said(mode), [differs.as_str()], "{mode:?}");
    }
}

/// The comparison of the frozen paths with a base stands under each variable that sets Git's
/// pathspec mode: beside a credited row the judgment is the one without the variable, a pass
/// where each frozen file stands as the base holds it and the refusal that names the file
/// where one differs.
#[test]
fn the_frozen_paths_are_compared_with_a_base_alike_under_each_pathspec_mode() {
    const CATALOG: &str =
        r#"{"records": [{"id": "unit-one", "job": "workspace", "tests": [], "controls": []}]}"#;
    const FROZEN: &str = "verification/e/statements/one.md";
    let row = br#"{"rows": [{"id": "r", "status": "credited", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row r --job workspace --record unit-one", "statement": {"path": "s.md"}, "mutant": {"path": "t.rs", "old": "a", "new": "b", "expect": "c"}}]}"#;
    let files: [(&str, &[u8]); 4] = [
        (LINE, row),
        (
            "verification/e/project.yaml",
            b"frozen_paths:\n  - verification/e/statements/\n",
        ),
        (FROZEN, b"the statement\n"),
        ("verification/obligations.json", CATALOG.as_bytes()),
    ];
    let scratch = repository("pointer-frozen-modes", &files);
    let top = scratch.0.as_path();
    let base = commit(top, "base");
    let catalog = json::parse(CATALOG).unwrap();
    let said = |mode: Option<&str>| {
        let mut given = environ();
        given.extend(mode.map(|mode| (mode.into(), "1".into())));
        let quint = Runner::new(Starts::own(top));
        let named = [OsString::from(LINE)];
        let pointed = judgment(
            top,
            &given,
            &catalog,
            &Value::Null,
            &quint,
            &named,
            Some(&base),
        )
        .unwrap();
        let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
        pointed.refusals.iter().map(said).collect::<Vec<_>>()
    };
    let modes = crate::git::PATHSPEC_MODES.map(Some);
    for mode in [None].into_iter().chain(modes) {
        assert_eq!(said(mode), [""; 0], "{mode:?}");
    }
    fs::write(top.join(FROZEN), "another statement\n").unwrap();
    let differs = format!(
        "ledger-change: {LINE}: \"{FROZEN}\", under the base's frozen_paths, differs from the base, and these rows read credited: r"
    );
    for mode in [None].into_iter().chain(modes) {
        assert_eq!(said(mode), [differs.as_str()], "{mode:?}");
    }
}

/// The frozen comparison holds each regular file the base lists to the id of its entry, the
/// digest of the blob's bytes, and starts no Git child for the file: no child of a run names a
/// frozen file's blob or its path at the base, however many files the base lists. The working
/// file's own bytes are what is held: behind a clean filter that gives Git's comparison the
/// base's bytes for a rewritten file, the file is refused by name, with no child for it.
#[test]
fn the_frozen_comparison_starts_no_git_child_for_a_listed_file() {
    const CATALOG: &str =
        r#"{"records": [{"id": "unit-one", "job": "workspace", "tests": [], "controls": []}]}"#;
    const NAMES: [&str; 3] = ["one.md", "two words.md", "three.md"];
    let row = br#"{"rows": [{"id": "r", "status": "credited", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row r --job workspace --record unit-one", "statement": {"path": "s.md"}, "mutant": {"path": "t.rs", "old": "a", "new": "b", "expect": "c"}}]}"#;
    let frozen = NAMES.map(|name| format!("verification/e/statements/{name}"));
    let mut files: Vec<(&str, &[u8])> = vec![
        (LINE, row),
        (
            "verification/e/project.yaml",
            b"frozen_paths:\n  - verification/e/statements/\n",
        ),
        (".gitattributes", b"*.md filter=kept\n"),
        ("verification/obligations.json", CATALOG.as_bytes()),
    ];
    let statement = &b"the statement\n"[..];
    files.extend(frozen.iter().map(|path| (path.as_str(), statement)));
    let scratch = repository("pointer-frozen-children", &files);
    let top = scratch.0.as_path();
    let base = commit(top, "base");
    let catalog = json::parse(CATALOG).unwrap();
    let bin = Scratch::new("pointer-frozen-children-bin");
    let log = bin.0.join("git.log");
    let given = stand_in(&bin.0, &log, "");
    let stored = blob_id(top, &base, &frozen[0]);
    let said = || {
        let _ = fs::remove_file(&log);
        let quint = Runner::new(Starts::own(top));
        let named = [OsString::from(LINE)];
        let pointed = judgment(
            top,
            &given,
            &catalog,
            &Value::Null,
            &quint,
            &named,
            Some(&base),
        )
        .unwrap();
        let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
        let said: Vec<String> = pointed.refusals.iter().map(said).collect();
        let at_base = |line: &String, path: &String| line.ends_with(&format!("{base}:{path}"));
        let names =
            |line: &String| line.contains(&stored) || frozen.iter().any(|path| at_base(line, path));
        let started = starts(&log);
        assert!(started.iter().any(|line| line.contains("ls-tree -r")));
        let children: Vec<String> = started.into_iter().filter(names).collect();
        (said, children)
    };
    assert_eq!(said(), (Vec::new(), Vec::new()));

    let clean = "printf 'the statement\\n'";
    git(top, &["config", "filter.kept.clean", clean]);
    fs::write(top.join(&frozen[1]), "another statement\n").unwrap();
    let differs = format!(
        "ledger-change: {LINE}: \"{}\", under the base's frozen_paths, is not held with the bytes and the execute bit of the base's entry: the working tree lacks it, holds no regular file there, or holds other bytes or another execute bit, and these rows read credited: r",
        frozen[1]
    );
    assert_eq!(said(), (vec![differs], Vec::new()));
}

/// A read whose parser finds no room is a fault of the run and never a side with no document:
/// a standing credit leaves the comparison only where its ledger is truly absent. The base
/// holds a valid ledger with a credited row and a wide member, and the thread's limit refuses
/// the reservation of that member's array. Under the limit the read of the file's bytes asks
/// for nothing the allocator refuses, the typed reader returns the parser's own error on
/// exactly one refused request, and each of the rule's two reads of that file returns a crash
/// on exactly one refused request: the one parse found no room, a second parse would have been
/// refused once more, and the crash's line found its room. The crash names the file, its side
/// and the parser's error. With the limit lifted the same reads give the ledger, and the
/// comparison is made: it refuses a head that drops the credited row and one that rewrites it,
/// the first of which the rule passed under the limit while that read gave no ledger. The
/// controls are three texts that are no ledger. One that is no strict JSON ahead of its wide
/// member and one that is strict JSON of neither kind read as no ledger under the limit and
/// without it, on no refused request. One whose fault of form stands behind its wide member
/// reads as no ledger without the limit and is a crash under it, where the read ended before
/// it reached the fault.
#[test]
fn a_ledger_whose_parse_finds_no_room_is_a_crash_and_never_a_side_with_no_ledger() {
    use super::contract::try_held_json;
    use super::pointer_ledgers::{Kind, shaped};
    use crate::heap::{limited, refusals};
    const CATALOG: &str =
        r#"{"records": [{"id": "unit-one", "job": "workspace", "tests": [], "controls": []}]}"#;
    const NO_JSON: &str = "verification/e/no-json.json";
    const NO_KIND: &str = "verification/e/no-kind.json";
    const CUT: &str = "verification/e/cut.json";
    let row = format!(
        r#"{{"id": "r", "status": "credited", "judge": "scripts/tool.sh verify-receipts row --ledger {LINE} --row r --job workspace --record unit-one", "statement": {{"path": "s.md"}}, "mutant": {{"path": "t.rs", "old": "a", "new": "b", "expect": "c"}}}}"#
    );
    let ledger = format!(r#"{{"rows": [{row}], "samples": {}}}"#, wide("0", "0"));
    let no_json = format!(r#"{{"rows": [{row}], "samples": {}}}"#, wide("NaN", "0"));
    let cut = format!(r#"{{"rows": [{row}], "samples": {}"#, wide("0", "0"));
    let files: [(&str, &[u8]); 6] = [
        (LINE, ledger.as_bytes()),
        (NO_JSON, no_json.as_bytes()),
        (NO_KIND, br#"{"targets": []}"#),
        (CUT, cut.as_bytes()),
        (
            "verification/e/project.yaml",
            b"frozen_paths:\n  - verification/e/statements/\n",
        ),
        ("verification/obligations.json", CATALOG.as_bytes()),
    ];
    let scratch = repository("pointer-no-room", &files);
    let top = scratch.0.as_path();
    let base = commit(top, "base");
    let (environ, catalog) = (environ(), json::parse(CATALOG).unwrap());
    let tree = Tree::new(top, &environ);
    let then = tree.at(&base);
    let kind =
        |read: Result<Option<(Kind, Value)>, Fault>| read.map(|read| read.map(|(kind, _)| kind));
    let held = |read: Result<Option<Value>, Fault>| read.map(|read| read.is_some());
    let said = || {
        let quint = Runner::new(Starts::own(top));
        let named = [OsString::from(LINE)];
        let pointed = judgment(
            top,
            &environ,
            &catalog,
            &Value::Null,
            &quint,
            &named,
            Some(&base),
        )?;
        let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
        Ok::<_, Fault>(pointed.refusals.iter().map(said).collect::<Vec<_>>())
    };

    // The file's bytes are read under the limit on no refused request, and the typed reader
    // returns the parser's error on one.
    let (bytes, refused) = refusals(|| limited(ROOM, || then.file(LINE)));
    let bytes = bytes.unwrap().expect("the base holds the ledger");
    assert_eq!((bytes.as_slice(), refused), (ledger.as_bytes(), 0));
    assert!(2 * bytes.len() < ROOM, "a buffer of twice the file's bytes");
    let (typed, refused) = refusals(|| limited(ROOM, || try_held_json(&bytes).map(drop)));
    let unfit = typed.expect_err("the parser finds no room");
    assert_eq!(refused, 1, "the parser's one refused reservation");
    assert!(matches!(try_held_json(&bytes), Ok(Ok(Value::Object(_)))));
    assert!(matches!(try_held_json(no_json.as_bytes()), Ok(Err(_))));

    // The rule's two reads of the file: a crash under the limit, the document without it.
    let crash = |place: &str| Fault::new("Crash", format!("unreadable {LINE} {place}: {unfit}"));
    let at = format!("at {base}");
    let (read, refused) = refusals(|| limited(ROOM, || kind(shaped(&then, LINE))));
    assert_eq!((read, refused), (Err(crash(&at)), 1), "the base's ledger");
    let (read, refused) = refusals(|| limited(ROOM, || held(then.json(LINE))));
    assert_eq!((read, refused), (Err(crash(&at)), 1), "the base's file");
    let (read, refused) = refusals(|| limited(ROOM, || kind(shaped(&tree.side, LINE))));
    let working = crash("in the working tree");
    assert_eq!((read, refused), (Err(working.clone()), 1), "the tree's");
    assert_eq!(kind(shaped(&then, LINE)), Ok(Some(Kind::Verification)));
    assert_eq!(held(then.json(LINE)), Ok(true));

    // The controls: a text that is no ledger is none under the limit and without it, and a
    // read that ended ahead of a text's fault says nothing of the text.
    for control in [NO_JSON, NO_KIND] {
        let (read, refused) = refusals(|| limited(ROOM, || kind(shaped(&then, control))));
        assert_eq!((read, refused), (Ok(None), 0), "{control} under the limit");
        assert_eq!(kind(shaped(&then, control)), Ok(None), "{control}");
    }
    let (read, refused) = refusals(|| limited(ROOM, || held(then.json(NO_JSON))));
    assert_eq!((read, refused), (Ok(false), 0));
    assert_eq!(held(then.json(NO_JSON)), Ok(false));
    let (read, refused) = refusals(|| limited(ROOM, || kind(shaped(&then, CUT))));
    assert!(read.is_err() && refused == 1, "{read:?} on {refused}");
    assert_eq!(kind(shaped(&then, CUT)), Ok(None));

    // The comparison: the head that holds the ledger as the base holds it passes, and its read
    // under the limit is a crash; the head that drops the credited row and the head that
    // rewrites it are refused, and under the limit the base's ledger is a crash where it read
    // as a base with no ledger, under which the head that drops the row passed.
    assert_eq!(said(), Ok(Vec::new()));
    let (judged, refused) = refusals(|| limited(ROOM, said));
    assert_eq!((judged, refused), (Err(working), 1));
    let rewritten = row.replace(r#""path": "s.md""#, r#""path": "another.md""#);
    let heads = [
        (r#"{"rows": []}"#.to_owned(), "the head holds no such row"),
        (
            format!(r#"{{"rows": [{rewritten}]}}"#),
            "its statement differs from the base's",
        ),
    ];
    for (head, gap) in heads {
        fs::write(top.join(LINE), head).unwrap();
        let refusal = format!(
            "ledger-change: {LINE}: row r: {gap}, where the row reads credited, and the head's row does not read open"
        );
        assert_eq!(said(), Ok(vec![refusal]), "{gap}");
        let (judged, refused) = refusals(|| limited(ROOM, said));
        assert_eq!((judged, refused), (Err(crash(&at)), 1), "{gap}");
    }
}

/// A credited row's members are compared under their exact names. A refusal shows a name with
/// an unpaired surrogate by the six characters of its escape, so that name and the name that
/// holds those six characters are shown alike; they stand at one place of two rows' items, and
/// they are two members: the comparison names the member, where the shown name alone made the
/// two rows equal. The order of a row's keys still counts for nothing.
#[test]
fn a_row_s_member_is_compared_under_its_exact_name_whatever_a_refusal_shows_of_it() {
    let row = |text: &str| rest_items(&object(text));
    let lone = row(r#"{"id": "r", "z\ud800": 1}"#);
    let escaped = row(r#"{"id": "r", "z\\ud800": 1}"#);
    let names = |items: &Items| -> Vec<String> {
        let names = items.iter().map(|(name, _)| name.clone());
        names.collect()
    };
    assert_eq!(names(&lone), names(&escaped));
    assert_eq!(names(&lone), ["its id", r"its z\ud800"]);
    assert_eq!(unread(&lone, &escaped), Some(r"its z\ud800"));
    assert_eq!(unread(&lone, &row(r#"{"z\ud800": 1, "id": "r"}"#)), None);
}

/// A double-quoted key reads its escapes, so such a key with a backslash may spell the list's
/// key to a YAML reader, which then reads a second `frozen_paths`, where the guard on a second
/// key knows the key by its three written spellings alone. A top-level double-quoted key with a
/// backslash is refused by a sentence of its own, beside the list's own key and alone. A key in
/// single quotes reads no escape, and a key below the top level opens no list of the file, so
/// neither is refused.
#[test]
fn a_top_level_double_quoted_key_with_a_backslash_is_refused_by_a_sentence_of_its_own() {
    let part = "holds a double-quoted key with a backslash";
    for key in [
        r#""frozen\x5fpaths""#,
        r#""frozen\u005fpaths""#,
        r#""\x66rozen_paths""#,
        r#""another\\key""#,
    ] {
        for text in [
            format!("frozen_paths:\n  - a\n{key}:\n  - b\n"),
            format!("{key}:\n  - b\nfrozen_paths:\n  - a\n"),
            format!("{key}:\n  - b\n"),
        ] {
            let refused = frozen_paths(&text).unwrap_err();
            assert!(refused.contains(part), "{text:?}: {refused}");
        }
    }
    let single = "frozen_paths:\n  - a\n'frozen\\x5fpaths':\n  - b\n";
    assert_eq!(frozen_paths(single), Ok(vec!["a".to_owned()]));
    let nested = "tools:\n  \"frozen\\x5fpaths\": b\nfrozen_paths:\n  - a\n";
    assert_eq!(frozen_paths(nested), Ok(vec!["a".to_owned()]));
}

/// A key behind a tag or an anchor, an alias key and the explicit-key indicator each spell the
/// list's key to a YAML reader, which then reads a second `frozen_paths`, and none of them is a
/// key the guard on a second key knows. So is a merge key, a flow collection, a document marker
/// and a quoted key whose backslash stands behind a colon. A top-level line that is no plain
/// key with its colon is refused by a sentence of its own, wherever it stands. A word, a text
/// in single quotes and a text in double quotes with no backslash are plain keys, and pass.
#[test]
fn a_top_level_line_that_is_no_plain_key_is_refused_by_a_sentence_of_its_own() {
    let part = "is no plain key with its colon directly behind it";
    let mut passed = Vec::new();
    for (lines, named) in [
        ("!!str frozen_paths:\n  - b\n", "!!str frozen_paths:"),
        ("&k frozen_paths:\n  - b\n", "&k frozen_paths:"),
        ("? frozen_paths\n:\n  - b\n", "? frozen_paths"),
        ("*k :\n  - b\n", "*k :"),
        ("<<: *k\n", "<<: *k"),
        ("{frozen_paths: [b]}\n", "{frozen_paths: [b]}"),
        ("---\nfrozen_paths:\n  - b\n", "---"),
        ("\"a:\\x62\":\n  - b\n", "\"a:\\x62\":"),
        ("tools :\n  - b\n", "tools :"),
    ] {
        for text in [
            format!("k: &k frozen_paths\nfrozen_paths:\n  - a\n{lines}"),
            format!("k: &k frozen_paths\n{lines}frozen_paths:\n  - a\n"),
        ] {
            let read = frozen_paths(&text);
            let line = format!("{named:?}");
            let refused = |reason: &String| reason.contains(part) && reason.contains(&line);
            if !read.as_ref().is_err_and(refused) {
                passed.push(format!("{text:?} reads {read:?}"));
            }
        }
    }
    assert!(passed.is_empty(), "{}", passed.join("\n"));
    let plain = "frozen_paths:\n  - a\nkey-1.b_c: v\n'q \\x': v\n\"q: r\": v\n# c\n\n";
    assert_eq!(frozen_paths(plain), Ok(vec!["a".to_owned()]));
}

/// No row passes the admission with a module that misfits its job or is not its record's own.
/// Behind the refusal of a record that is not of the judge's job, which stands first for a
/// judge whose module misfits as well, the rule refuses a keyed job's judge with no module
/// and another job's judge with one, for a record and for exact tests, and then a keyed
/// job's judge whose module is another than its record's own or whose record states none: a
/// `scheduled` profile over a `pr` record is another module for each profiled checker,
/// though a run of it would credit the record, and a module that is only the opening of its
/// record's own is another as well. Each is a link that does not resolve and names the
/// module, a record's own
/// quoted, so that a module of two lines in the catalog is one line of the refusal.
/// Ahead of them all stands the refusal of a judge that holds an absolute
/// path, which reads the judge's words and so the module's: a module that opens with `/` is
/// no link, whatever its job and its record. The rule asks the module of a row whatever its
/// status: each row is refused by the same line where it reads `credited`. So is a row over a
/// record of the job `quint`, which no module keys: under both statuses its module is the
/// misfit of its job, in the words the row `spare` holds for the job `workspace`. A rule
/// whose arm for a credited Quint record stood ahead of the module's would read that row's
/// record for its withheld and unpinned cases, and refuse the credited row otherwise or
/// pass it.
#[test]
fn a_row_s_module_is_held_to_its_job_and_to_its_record_s_own_behind_its_record_s_job() {
    const CATALOG: &str = r#"{"records": [
        {"id": "model", "job": "loom", "module": "credit_model", "tests": [], "controls": []},
        {"id": "bare", "job": "loom", "tests": [], "controls": []},
        {"id": "torn", "job": "loom", "module": "credit\nmodel", "tests": [], "controls": []},
        {"id": "proof", "job": "kani", "module": "pr", "tests": [], "controls": []},
        {"id": "weak", "job": "genmc", "module": "pr", "tests": [], "controls": []},
        {"id": "trace", "job": "tlc", "module": "pr", "tests": [], "controls": []},
        {"id": "paused", "job": "quint", "tests": [], "controls": []},
        {"id": "unit", "job": "workspace", "tests": [], "controls": []}]}"#;
    const EXACT: &str = "--package p --target lib --test a";
    let lacked = |job: &str| {
        format!(
            "the job {job:?} takes --module with a value, the module that keys its records, and its judge names none"
        )
    };
    let spare = "the job \"workspace\" takes no --module, which keys the records of another job, and its judge names the module \"credit_model\"";
    let unread = "the rule reads no link of a row to a record of the job genmc";
    let tests = |job: &str| format!("--job {job} {EXACT}");
    let linked = |id: &'static str, words: &str, reason: &str| {
        (id, words.to_owned(), "ledger-link", reason.to_owned())
    };
    let rows = [
        linked("none", "--job loom --record model", &lacked("loom")),
        linked("none-of-tests", &tests("tlc"), &lacked("tlc")),
        linked(
            "another",
            "--job loom --module grace_model --record model",
            "its judge names the module \"grace_model\", and its record model states the module \"credit_model\"",
        ),
        linked(
            "covering",
            "--job kani --module scheduled --record proof",
            "its judge names the module \"scheduled\", and its record proof states the module \"pr\"",
        ),
        linked(
            "covering-of-genmc",
            "--job genmc --module scheduled --record weak",
            "its judge names the module \"scheduled\", and its record weak states the module \"pr\"",
        ),
        linked(
            "covering-of-tlc",
            "--job tlc --module scheduled --record trace",
            "its judge names the module \"scheduled\", and its record trace states the module \"pr\"",
        ),
        linked(
            "opening",
            "--job loom --module credit --record model",
            "its judge names the module \"credit\", and its record model states the module \"credit_model\"",
        ),
        linked(
            "torn",
            "--job loom --module credit_model --record torn",
            "its judge names the module \"credit_model\", and its record torn states the module \"credit\\nmodel\"",
        ),
        linked(
            "stateless",
            "--job loom --module credit_model --record bare",
            "its judge names the module \"credit_model\", and its record bare states no module",
        ),
        linked(
            "spare",
            "--job workspace --module credit_model --record unit",
            spare,
        ),
        linked(
            "spare-of-tests",
            &tests("workspace --module credit_model"),
            spare,
        ),
        linked(
            "spare-of-quint",
            "--job quint --module credit_model --record paused",
            &spare.replace("workspace", "quint"),
        ),
        linked("own", "--job genmc --module pr --record weak", unread),
        linked(
            "own-of-tests",
            &tests("genmc --module pr"),
            "its judge selects exact tests, which the rule reads for the jobs workspace and loom alone",
        ),
        linked(
            "own-of-loom-tests",
            &tests("loom --module credit_model"),
            "scripts/test-inventory.json declares no Loom module credit_model with a target",
        ),
        linked(
            "elsewhere",
            "--job workspace --module credit_model --record model",
            "verification/obligations.json holds no record model of the job workspace, which its judge names",
        ),
        linked(
            "elsewhere-with-none",
            "--job kani --record model",
            "verification/obligations.json holds no record model of the job kani, which its judge names",
        ),
        (
            "rooted",
            "--job workspace --module /credit_model --record model".to_owned(),
            "ledger-no-link",
            "its judge holds an absolute path, /credit_model, which no receipt's key holds, so the command row gives no verdict on the row".to_owned(),
        ),
    ];
    let scratch = Scratch::new("pointer-module");
    let top = scratch.0.as_path();
    let write = |path: &str, text: &str| {
        let place = top.join(path);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(place, text).unwrap();
    };
    let project = "frozen_paths:\n  - verification/e/statements/\n";
    write("verification/e/project.yaml", project);
    let catalog = json::parse(CATALOG).unwrap();
    let quint = Runner::new(Starts::own(top));
    let named = [OsString::from(LINE)];
    let environ = Environ::new();
    let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
    let expected = |(id, _, code, reason): &(&str, String, &str, String)| {
        format!("{code}: {LINE}: row {id}: {reason}")
    };
    let expected: Vec<String> = rows.iter().map(expected).collect();
    for status in ["open", "credited"] {
        let row = |(id, words, ..): &(&str, String, &str, String)| {
            format!(
                r#"{{"id": "{id}", "status": "{status}", "judge": "scripts/tool.sh verify-receipts row --ledger {LINE} --row {id} {words}", "statement": {{"path": "s.md"}}, "mutant": {{"path": "t.rs", "old": "a", "new": "b", "expect": "c"}}}}"#
            )
        };
        let ledger = rows.iter().map(row).collect::<Vec<_>>().join(", ");
        write(LINE, &format!(r#"{{"rows": [{ledger}]}}"#));
        let pointed = judgment(top, &environ, &catalog, &Value::Null, &quint, &named, None);
        let said: Vec<String> = pointed.unwrap().refusals.iter().map(said).collect();
        assert_eq!(said, expected, "rows that read {status}");
    }
}

/// A judge's value names an absolute path where it, or a part of it directly behind a `:`,
/// opens with `/`, whatever follows the `/`: the rule refuses a row by name whose judge holds
/// such a value as its record's id or as its own, and a row that assumes a record by such an
/// id. `/:x`, `/`, `a:/` and `/a` are each refused in the three places, and `crates/a`,
/// `a/b:c` and `a:b/c`, which hold a `/` at no start and directly behind no `:`, pass in each. A rule that read a
/// value as a detail line is read, cut at each `:` with a `/` that stands alone passed,
/// would pass the first three values in each place, and one that refused each `/` behind a
/// `:` would refuse the last.
#[test]
fn a_judge_s_value_that_opens_with_a_slash_or_holds_one_behind_a_colon_is_refused_by_name() {
    const CATALOG: &str = r#"{"records": [
        {"id": "unit", "job": "workspace", "tests": [], "controls": []},
        {"id": "crates/a", "job": "workspace", "tests": [], "controls": []},
        {"id": "a/b:c", "job": "workspace", "tests": [], "controls": []},
        {"id": "a:b/c", "job": "workspace", "tests": [], "controls": []}]}"#;
    const FORM: &str =
        "word of [A-Za-z0-9_./:-] that holds no absolute path, at its start or behind a :";
    let rooted = ["/:x", "/", "a:/", "/a"];
    let judge = |row: &str, record: &str| {
        format!(
            "scripts/tool.sh verify-receipts row --ledger {LINE} --row {row} --job workspace --record {record}"
        )
    };
    let (mut rows, mut expected) = (Vec::new(), Vec::new());
    for (at, value) in rooted
        .into_iter()
        .chain(["crates/a", "a/b:c", "a:b/c"])
        .enumerate()
    {
        let path = format!(
            "its judge holds an absolute path, {value}, which no receipt's key holds, so the command row gives no verdict on the row"
        );
        let assumed = format!(
            "its assumptions name a record by the id {value:?}, which is no {FORM}, so the rule reads no record of it"
        );
        let (record, assumes) = (format!("record-{at}"), format!("assumes-{at}"));
        let places = [
            (record.as_str(), judge(&record, value), String::new(), &path),
            (value, judge(value, "unit"), String::new(), &path),
            (
                assumes.as_str(),
                judge(&assumes, "unit"),
                format!(
                    r#", "strength": "sampled", "assumptions": ["verification/obligations.json, record {value}"]"#
                ),
                &assumed,
            ),
        ];
        for (id, judge, members, reason) in places {
            rows.push(format!(
                r#"{{"id": "{id}", "status": "open", "judge": "{judge}", "statement": {{"path": "s.md"}}, "mutant": {{"path": "t.rs", "old": "a", "new": "b", "expect": "c"}}{members}}}"#
            ));
            if rooted.contains(&value) {
                expected.push(format!("ledger-no-link: {LINE}: row {id}: {reason}"));
            }
        }
    }
    let scratch = Scratch::new("pointer-rooted");
    let top = scratch.0.as_path();
    let place = top.join(LINE);
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    fs::write(place, format!(r#"{{"rows": [{}]}}"#, rows.join(", "))).unwrap();
    let project = "frozen_paths:\n  - verification/e/statements/\n";
    fs::write(top.join("verification/e/project.yaml"), project).unwrap();
    let catalog = json::parse(CATALOG).unwrap();
    let quint = Runner::new(Starts::own(top));
    let named = [OsString::from(LINE)];
    let pointed = judgment(
        top,
        &Environ::new(),
        &catalog,
        &Value::Null,
        &quint,
        &named,
        None,
    );
    let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
    let said: Vec<String> = pointed.unwrap().refusals.iter().map(said).collect();
    assert_eq!(said, expected);
}

#[test]
fn the_rule_reads_a_loom_row_s_link_and_holds_its_exact_tests_to_the_module_s_library() {
    const CATALOG: &str = r#"{"records": [
        {"id": "model", "job": "loom", "module": "credit_model", "tests": [], "controls": []}]}"#;
    const INVENTORY: &str = r#"{"loom": {"credit_model": {"target": "replay"}},
        "ordinary": {"replay": {"targets": ["replay"]}, "other": {"targets": ["other"]}}}"#;
    let rows = [
        ("linked", "--record model", None),
        (
            "of-the-library",
            "--package replay --target lib --test a",
            None,
        ),
        (
            "of-another-package",
            "--package other --target lib --test a",
            Some("names other lib"),
        ),
        (
            "of-another-target",
            "--package replay --target replay_it --test a",
            Some("names replay replay_it"),
        ),
    ];
    let scratch = Scratch::new("pointer-loom");
    let top = scratch.0.as_path();
    let write = |path: &str, text: &str| {
        let place = top.join(path);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(place, text).unwrap();
    };
    write(
        "verification/e/project.yaml",
        "frozen_paths:\n  - verification/e/statements/\n",
    );
    let row = |(id, words, _): &(&str, &str, Option<&str>)| {
        format!(
            r#"{{"id": "{id}", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger {LINE} --row {id} --job loom --module credit_model {words}", "statement": {{"path": "s.md"}}, "mutant": {{"path": "t.rs", "old": "a", "new": "b", "expect": "c"}}}}"#
        )
    };
    let ledger = rows.iter().map(row).collect::<Vec<_>>().join(", ");
    write(LINE, &format!(r#"{{"rows": [{ledger}]}}"#));
    let (catalog, inventory) = (
        json::parse(CATALOG).unwrap(),
        json::parse(INVENTORY).unwrap(),
    );
    let quint = Runner::new(Starts::own(top));
    let named = [OsString::from(LINE)];
    let pointed = judgment(
        top,
        &Environ::new(),
        &catalog,
        &inventory,
        &quint,
        &named,
        None,
    );
    let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
    let said: Vec<String> = pointed.unwrap().refusals.iter().map(said).collect();
    let library = "the lane's run of the module credit_model reports the library of the package replay alone, and its judge";
    let refused = rows.iter().filter_map(|(id, _, named)| {
        named.map(|named| format!("ledger-link: {LINE}: row {id}: {library} {named}"))
    });
    assert_eq!(said, refused.collect::<Vec<_>>());
}

#[test]
fn the_rule_reads_a_link_to_a_record_of_the_tlc_the_kani_or_the_long_run_lane_and_no_exact_tests_of_one()
 {
    const CATALOG: &str = r#"{"records": [
        {"id": "trace", "job": "tlc", "module": "pr", "tests": [], "controls": []},
        {"id": "proof", "job": "kani", "module": "pr", "tests": [], "controls": []},
        {"id": "churn", "job": "long-run", "tests": [], "controls": []}]}"#;
    let rows = [
        ("linked", "--job tlc --module pr --record trace", None),
        (
            "linked-to-a-proof",
            "--job kani --module pr --record proof",
            None,
        ),
        (
            "of-proofs",
            "--job kani --module pr --package p --target lib --test a",
            Some(
                "its judge selects exact tests, which the rule reads for the jobs workspace and loom alone",
            ),
        ),
        (
            "of-another-profile",
            "--job tlc --module scheduled --record trace",
            Some(
                "its judge names the module \"scheduled\", and its record trace states the module \"pr\"",
            ),
        ),
        (
            "linked-with-no-module",
            "--job long-run --record churn",
            None,
        ),
        (
            "of-long-run-tests",
            "--job long-run --package p --target t --test a",
            Some(
                "its judge selects exact tests, which the rule reads for the jobs workspace and loom alone",
            ),
        ),
        (
            "of-tests",
            "--job tlc --module pr --package p --target lib --test a",
            Some(
                "its judge selects exact tests, which the rule reads for the jobs workspace and loom alone",
            ),
        ),
    ];
    let scratch = Scratch::new("pointer-tlc-long-run");
    let top = scratch.0.as_path();
    let write = |path: &str, text: &str| {
        let place = top.join(path);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(place, text).unwrap();
    };
    write(
        "verification/e/project.yaml",
        "frozen_paths:\n  - verification/e/statements/\n",
    );
    let row = |(id, words, _): &(&str, &str, Option<&str>)| {
        format!(
            r#"{{"id": "{id}", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger {LINE} --row {id} {words}", "statement": {{"path": "s.md"}}, "mutant": {{"path": "t.rs", "old": "a", "new": "b", "expect": "c"}}}}"#
        )
    };
    let ledger = rows.iter().map(row).collect::<Vec<_>>().join(", ");
    write(LINE, &format!(r#"{{"rows": [{ledger}]}}"#));
    let catalog = json::parse(CATALOG).unwrap();
    let quint = Runner::new(Starts::own(top));
    let named = [OsString::from(LINE)];
    let undeclared =
        "scripts/test-inventory.json declares no qualified lane long-run with a crate and a target";
    for (inventory, gap) in [
        (
            r#"{"qualified": {"long-run": {"crate": "p", "target": "t"}}}"#,
            None,
        ),
        (
            r#"{"qualified": {"another": {"crate": "p", "target": "t"}}}"#,
            Some(undeclared),
        ),
    ] {
        let inventory = json::parse(inventory).unwrap();
        let pointed = judgment(
            top,
            &Environ::new(),
            &catalog,
            &inventory,
            &quint,
            &named,
            None,
        );
        let said = |refusal: &Refusal| format!("{}: {}", refusal.code, refusal.reason);
        let said: Vec<String> = pointed.unwrap().refusals.iter().map(said).collect();
        let refused = rows.iter().filter_map(|(id, _, reason)| {
            let reason = match *id {
                "linked-with-no-module" => gap,
                _ => *reason,
            };
            reason.map(|reason| format!("ledger-link: {LINE}: row {id}: {reason}"))
        });
        assert_eq!(said, refused.collect::<Vec<_>>());
    }
}

/// A long-run record's items hold what the inventory declares of its cases: a change of a witness
/// of a row that holds one of them, a control's among them, or of the lane's own target, differs,
/// and a change of a row that holds none does not. A record that a row assumes brings its own
/// rows, and a lane that the working tree does not declare is a crash.
#[test]
fn a_long_run_record_s_items_hold_the_lane_s_settings_and_the_rows_of_its_own_cases() {
    let scratch = Scratch::new("pointer-long-run-items");
    let top = &scratch.0;
    let environ = environ();
    let row = object(&format!(
        r#"{{"judge": "scripts/tool.sh verify-receipts row --ledger l.json --row x --job long-run --record r", "assumptions": [{}]}}"#,
        assumption("a")
    ));
    let catalog = json::parse(
        r#"{"records": [
 {"id": "r", "job": "long-run", "tests": ["c::one", "c::two"], "controls": [{"test": "c::five"}]},
 {"id": "a", "job": "long-run", "tests": ["c::three"], "controls": []}]}"#,
    )
    .unwrap();
    const LANES: &str = r#"{"qualified": {"campaigns": {"target": "other"},
 "long-run": {"crate": "p", "target": "t", "ignored": true, "rows": [
  {"id": "pair", "tests": ["c::zero", "c::two"], "witnesses": ["^two$"]},
  {"id": "assumed", "tests": ["c::three"], "witnesses": ["^three$"]},
  {"id": "control", "tests": ["c::five"], "witnesses": ["^five$"]},
  {"id": "apart", "tests": ["c::four"], "witnesses": ["^four$"]}]}}}"#;
    let place = top.join("scripts/test-inventory.json");
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    let read = |old: &str, new: &str| {
        assert_eq!(LANES.matches(old).count(), 1, "{old}");
        fs::write(&place, LANES.replace(old, new)).unwrap();
        let side = Registered::tree(Tree::new(top, &environ).side, &catalog);
        row_items(&side, &row).map_err(|fault| fault.reason().to_string())
    };
    let was = read("^four$", "^four$").unwrap();
    let (own, assumed) = (
        "the qualified rows of the obligation record",
        r#"the qualified rows of the assumed record "a""#,
    );
    assert_eq!(
        names(&was),
        [LINKED, own, r#"the assumed record "a""#, assumed]
    );
    for (old, new, differs) in [
        ("^four$", "^4$", None),
        (r#""target": "other""#, r#""target": "u""#, None),
        ("^two$", "^2$", Some(own)),
        ("^five$", "^5$", Some(own)),
        (r#""target": "t""#, r#""target": "u""#, Some(own)),
        ("^three$", "^3$", Some(assumed)),
    ] {
        assert_eq!(unread(&was, &read(old, new).unwrap()), differs, "{old}");
    }
    let undeclared = read("\"long-run\"", "\"another\"").unwrap_err();
    assert!(
        undeclared.contains("declares no qualified lane long-run"),
        "{undeclared}"
    );
}

/// A Kani record's items hold what the lane declares of its harnesses, a control's among them: a
/// change of a cover count, of an unreachable pin, of the family of a band or of the lane's own
/// release, package or CBMC arguments differs, and a change of another harness, of another family or
/// of the family's other bands does not.
#[test]
fn a_kani_record_s_items_hold_the_lane_s_settings_and_the_declared_counts_of_its_own_harnesses() {
    let scratch = Scratch::new("pointer-kani-items");
    let top = &scratch.0;
    let environ = environ();
    let row = object(
        r#"{"judge": "scripts/tool.sh verify-receipts row --ledger l.json --row x --job kani --module pr --record r", "assumptions": []}"#,
    );
    let catalog = json::parse(
        r#"{"records": [{"id": "r", "job": "kani", "module": "pr",
 "tests": ["m::one", "n::tiles_units_0_4", "n::tile_units_whole"], "controls": [{"test": "m::planted"}]}]}"#,
    )
    .unwrap();
    const DECLARED: &str = r#"{"kani": "0.68.0", "package": "p", "cbmc": ["--size", "128"],
 "weights": {"m::one": 14}, "singles": {"m::one": 11, "m::planted": 3, "m::other": 5, "n::tile_units_whole": 1},
 "unreachable": {"m::one": 7, "m::other": 2},
 "families": {"tiles": {"module": "n", "covers": 21, "check": "tile", "bands": [[0, 4], [4, 8]]},
  "tile": {"module": "n", "covers": 31, "check": "other", "bands": [[0, 4]]}}}"#;
    let place = top.join("verification/kani/expected.json");
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    let read = |old: &str, new: &str| {
        assert_eq!(DECLARED.matches(old).count(), 1, "{old}");
        fs::write(&place, DECLARED.replace(old, new)).unwrap();
        let side = Registered::tree(Tree::new(top, &environ).side, &catalog);
        row_items(&side, &row).map_err(|fault| fault.reason().to_string())
    };
    let was = read("0.68.0", "0.68.0").unwrap();
    let own = "the declared harnesses of the obligation record";
    assert_eq!(names(&was), [LINKED, own]);
    for (old, new, differs) in [
        (r#""m::other": 5"#, r#""m::other": 6"#, None),
        (r#""m::other": 2"#, r#""m::other": 3"#, None),
        (r#""covers": 31"#, r#""covers": 32"#, None),
        ("[4, 8]", "[4, 9]", None),
        ("[[0, 4], [4, 8]]", r#"[[0, "4"], [4, 8]]"#, Some(own)),
        ("[[0, 4], [4, 8]]", "[[0, 5], [4, 8]]", Some(own)),
        (r#""weights": {"m::one": 14}"#, r#""weights": {}"#, None),
        (r#""m::one": 11"#, r#""m::one": 12"#, Some(own)),
        (r#""m::planted": 3"#, r#""m::planted": 4"#, Some(own)),
        (r#""m::one": 7"#, r#""m::one": 8"#, Some(own)),
        (r#""covers": 21"#, r#""covers": 22"#, Some(own)),
        (r#""check": "tile""#, r#""check": "none""#, Some(own)),
        ("0.68.0", "0.69.0", Some(own)),
        (r#""package": "p""#, r#""package": "q""#, Some(own)),
        ("128", "256", Some(own)),
    ] {
        assert_eq!(unread(&was, &read(old, new).unwrap()), differs, "{old}");
    }
    fs::remove_file(&place).unwrap();
    let side = Registered::tree(Tree::new(top, &environ).side, &catalog);
    let absent = row_items(&side, &row).unwrap_err().reason().to_string();
    assert!(
        absent.contains("verification/kani/expected.json"),
        "{absent}"
    );
}

#[test]
fn a_tlc_record_s_items_hold_the_declared_entry_of_each_of_its_cases_apart_from_a_quint_case() {
    let scratch = Scratch::new("pointer-tlc-items");
    let top = &scratch.0;
    let environ = environ();
    let row = object(&format!(
        r#"{{"judge": "scripts/tool.sh verify-receipts row --ledger l.json --row x --job tlc --module pr --record t", "assumptions": [{}]}}"#,
        assumption("q")
    ));
    let catalog = json::parse(
        r#"{"records": [
 {"id": "t", "job": "tlc", "module": "pr", "tests": ["shared"], "controls": [{"test": "killed"}]},
 {"id": "q", "job": "quint", "tests": ["shared"], "controls": []}]}"#,
    )
    .unwrap();
    let read = |distinct: u64, killed: &str| {
        let quint =
            r#"{"tests": ["shared"], "blocked": {}, "cases": {"shared": {"outcome": "ok"}}}"#;
        let tlc = format!(
            r#"{{"cases": {{"shared": {{"outcome": "done", "distinct": {distinct}}}{killed}}}}}"#
        );
        for (lane, declared) in [("quint", quint), ("tlc", &tlc)] {
            let place = top.join("verification").join(lane);
            fs::create_dir_all(&place).unwrap();
            fs::write(place.join("expected.json"), declared).unwrap();
        }
        let side = Registered::tree(Tree::new(top, &environ).side, &catalog);
        row_items(&side, &row).map_err(|fault| fault.reason().to_string())
    };
    let killed = r#", "killed": {"outcome": "violated"}"#;
    let shared = "the expected outcome of the case shared";
    let was = read(7, killed).unwrap();
    let stated = [
        LINKED,
        shared,
        "the expected outcome of the case killed",
        r#"the assumed record "q""#,
        shared,
        "the block of the case shared",
    ];
    assert_eq!(names(&was), stated);
    assert_eq!(unread(&was, &read(7, killed).unwrap()), None);
    assert_eq!(unread(&was, &read(8, killed).unwrap()), Some(shared));
    let other = read(7, r#", "killed": {"outcome": "done"}"#).unwrap();
    assert_eq!(unread(&was, &other), Some(stated[2]));
    let undeclared = read(7, "").unwrap_err();
    assert!(
        undeclared.contains("no outcome of the case killed"),
        "{undeclared}"
    );
}
