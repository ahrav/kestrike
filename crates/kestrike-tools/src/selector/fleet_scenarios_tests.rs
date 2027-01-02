//! These tests check `judge_fleet_scenarios`, `closing_line` and `counts_of` against the rows of
//! `fleet_scenarios_recorded.json`. Its head names the commit, the interpreter's release, the machine, the
//! recorder's command and each file the recorder loaded with its blob. The document holds the row and its
//! passing lines once. Each judge row gives its lines whole under `given` or as edits of the passing lines
//! under `lines`, which an empty list leaves as they are, and may edit the row under `row`; it holds the
//! script's reasons or the class of the exception it raised.
//!
//! The recording predates the situation names, the names on a run line and the digest rows, so the
//! cases judge each row and its lines, with their edits, as [`head_form`] writes them. A row whose
//! result then differs from the script's says how under `stated` and holds the library's result under
//! `library`: its reasons, or its fault's sentence.

use std::panic::AssertUnwindSafe;
use std::slice;
use std::sync::LazyLock;

use super::{DIGEST_CASE, SWEEP, closing_line, counts_of, judge_fleet_scenarios, printer};
use crate::json::{self, Integer, Object, Value};
use crate::python;
use crate::selector::Error;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("fleet_scenarios_recorded.json"))
        .expect("the recorded document is JSON")
});

static PASSING: LazyLock<Vec<Text>> = LazyLock::new(|| {
    array(at(&RECORDED, "lines"))
        .iter()
        .map(|line| text_of(line).clone())
        .collect()
});

/// The recorded row as the head's rules read it.
static ROW: LazyLock<Value> = LazyLock::new(|| head_form(at(&RECORDED, "row"), &[]).0);

#[path = "../../tests/recorded_support/head_form.rs"]
mod head;

pub(crate) use head::{closing_read, head_form, head_inventory};

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object
        .get(key)
        .unwrap_or_else(|| panic!("{key} in {value:?}"))
}

fn has(value: &Value, key: &str) -> bool {
    matches!(value, Value::Object(object) if object.get(key).is_some())
}

fn text_of(value: &Value) -> &Text {
    let Value::String(text) = value else {
        panic!("a text, not {value:?}");
    };
    text
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(items) = value else {
        panic!("an array, not {value:?}");
    };
    items
}

fn rows(table: &str) -> &'static [Value] {
    array(at(&RECORDED, table))
}

fn row(table: &str, name: &str) -> &'static Value {
    rows(table)
        .iter()
        .find(|row| *text_of(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the recorded document holds the row {name} of {table}"))
}

/// `MAX_PIECE_BYTES` bounds the encoded length of one piece; it holds the run line of 40,000 credits.
const MAX_PIECE_BYTES: usize = 512 * 1024;

fn piece(value: &Value) -> Text {
    piece_within(value, MAX_PIECE_BYTES)
}

/// `piece_within` reads a string, or a list of strings and `[unit, times]` pairs joined in order, and
/// panics before it copies a part that takes the piece's encoded length past `budget` bytes.
fn piece_within(value: &Value, budget: usize) -> Text {
    let parts = match value {
        Value::String(_) => std::slice::from_ref(value),
        parts => array(parts),
    };
    let (mut joined, mut size) = (Text::new(), 0usize);
    for part in parts {
        let (unit, times) = match part {
            Value::String(text) => (text, 1),
            repeat => {
                let [unit, Value::Integer(times)] = array(repeat) else {
                    panic!("a unit and a count, not {repeat:?}");
                };
                let times: usize = times.to_string().parse().expect("a count fits in usize");
                assert!(times <= 100_000, "a repeat of {times} units");
                (text_of(unit), times)
            }
        };
        size = unit
            .as_bytes()
            .len()
            .checked_mul(times)
            .and_then(|bytes| bytes.checked_add(size))
            .filter(|&size| size <= budget)
            .unwrap_or_else(|| panic!("a piece past {budget} bytes"));
        if !unit.is_empty() {
            for _ in 0..times {
                joined.push_text(unit);
            }
        }
    }
    joined
}

fn find(haystack: &[u32], needle: &[u32]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn from_codes(codes: &[u32]) -> Text {
    Text::from_code_points(codes.iter().copied()).expect("code points of a text")
}

/// `replaced_once` writes `new` in place of the first `old` of `line`, or returns `line` without one.
fn replaced_once(line: &Text, old: &Text, new: &Text) -> Text {
    let (codes, old_codes): (Vec<u32>, Vec<u32>) =
        (line.code_points().collect(), old.code_points().collect());
    let Some(start) = find(&codes, &old_codes) else {
        return line.clone();
    };
    let mut out = from_codes(&codes[..start]);
    out.push_text(new);
    out.push_text(&from_codes(&codes[start + old_codes.len()..]));
    out
}

fn member_text(op: &Value, key: &str) -> Text {
    if has(op, key) {
        piece(at(op, key))
    } else {
        Text::new()
    }
}

/// `applied` returns `lines` with the edits of `ops` made in order. On every edit it refuses an `all`
/// other than a boolean and an `unless` of null, as the recorder asserts them.
fn applied(ops: &[Value], lines: &[Text]) -> Vec<Text> {
    let mut lines = lines.to_vec();
    for op in ops {
        let before = lines.clone();
        let all = match object(op).get("all") {
            None | Some(Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            Some(other) => panic!("`all` of the edit {op:?} is {other:?}"),
        };
        assert!(
            !matches!(object(op).get("unless"), Some(Value::Null)),
            "`unless` of the edit {op:?} is null"
        );
        let place = member_text(op, "at");
        if has(op, "drop") {
            let (dropped, unless) = (
                piece(at(op, "drop")),
                has(op, "unless").then(|| piece(at(op, "unless"))),
            );
            lines.retain(|line| {
                !line.contains(&dropped) || unless.as_ref().is_some_and(|kept| line.contains(kept))
            });
        } else if has(op, "replace") {
            let (old, new) = (piece(at(op, "replace")), piece(at(op, "with")));
            assert!(!old.is_empty(), "the edit {op:?} replaces a text");
            for line in lines.iter_mut().filter(|line| line.contains(&place)) {
                *line = if all {
                    line.replace(&old, &new)
                } else {
                    replaced_once(line, &old, &new)
                };
            }
        } else if has(op, "cut") {
            let (cut, run) = (piece(at(op, "cut")), Text::from("fleet: scenario "));
            let profile: Vec<u32> = Text::from(" profile ").code_points().collect();
            for line in lines
                .iter_mut()
                .filter(|line| line.contains(&cut) && line.starts_with(&run))
            {
                let codes: Vec<u32> = line.code_points().collect();
                *line = from_codes(&codes[..find(&codes, &profile).unwrap_or(codes.len())]);
            }
        } else if has(op, "append") {
            lines.extend(array(at(op, "append")).iter().map(piece));
        } else if has(op, "prepend") {
            let mut front: Vec<Text> = array(at(op, "prepend")).iter().map(piece).collect();
            front.extend(lines);
            lines = front;
        } else {
            panic!("no such edit {op:?}");
        }
        assert_ne!(lines, before, "the edit {op:?} changes the lines");
    }
    lines
}

fn listed<'a>(edit: &'a Value, key: &str) -> &'a [Value] {
    if has(edit, key) {
        array(at(edit, key))
    } else {
        &[]
    }
}

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object
}

fn without(object: &Object, dropped: &[Value]) -> Object {
    let mut kept = Object::new();
    for (key, value) in object.iter() {
        if !dropped.iter().any(|name| text_of(name) == key) {
            kept.insert(key.clone(), value.clone());
        }
    }
    kept
}

fn edited_row(entry: &Value) -> Value {
    let base = at(&RECORDED, "row");
    if !has(entry, "row") {
        return base.clone();
    }
    let edit = at(entry, "row");
    if has(edit, "whole") {
        return at(edit, "whole").clone();
    }
    let mut row = without(object(base), listed(edit, "without"));
    if has(edit, "set") {
        for (key, value) in object(at(edit, "set")).iter() {
            row.insert(key.clone(), value.clone());
        }
    }
    let groups = |row: &Object| array(row.get("judged").expect("the row holds `judged`")).to_vec();
    if has(edit, "group") {
        let change = at(edit, "group");
        let of = at(change, "of");
        let judged = groups(&row).into_iter().map(|group| {
            if !array(at(&group, "scenarios")).contains(of) {
                return group;
            }
            let mut changed = without(object(&group), listed(change, "without"));
            if has(change, "set") {
                for (key, value) in object(at(change, "set")).iter() {
                    changed.insert(key.clone(), value.clone());
                }
            }
            Value::Object(changed)
        });
        row.insert("judged", Value::Array(judged.collect()));
    }
    if has(edit, "unname") {
        let unnamed = at(edit, "unname");
        let judged = groups(&row).into_iter().map(|group| {
            let mut changed = object(&group).clone();
            let kept = array(at(&group, "scenarios"))
                .iter()
                .filter(|name| !python::equal(name, unnamed))
                .cloned();
            changed.insert("scenarios", Value::Array(kept.collect()));
            Value::Object(changed)
        });
        row.insert("judged", Value::Array(judged.collect()));
    }
    if has(edit, "add_group") {
        let mut judged = groups(&row);
        judged.push(at(edit, "add_group").clone());
        row.insert("judged", Value::Array(judged));
    }
    if has(edit, "entry") {
        let mut hostile = object(row.get("hostile").expect("the row holds `hostile`")).clone();
        for (key, value) in object(at(edit, "entry")).iter() {
            hostile.insert(key.clone(), value.clone());
        }
        row.insert("hostile", Value::Object(hostile));
    }
    let row = Value::Object(row);
    assert_ne!(row, *base, "the edit {edit:?} changes the row");
    row
}

type Judged = Result<Vec<Text>, Error>;

fn judge_row(name: &str) -> &'static Value {
    row("judge_fleet_scenarios", name)
}

fn lines_of(entry: &Value) -> Vec<Text> {
    if has(entry, "given") {
        array(at(entry, "given")).iter().map(piece).collect()
    } else {
        applied(array(at(entry, "lines")), &PASSING)
    }
}

fn judged(name: &str) -> Judged {
    judged_entry(judge_row(name))
}

fn judged_entry(entry: &Value) -> Judged {
    let (row, swept, own) = head_form(&edited_row(entry), &lines_of(entry));
    judged_cases(&row, &swept, &own)
}

/// `judged_cases` judges a run of the row's two tests in which the sweep printed `swept` and the digest
/// case `own`.
fn judged_cases(row: &Value, swept: &[Text], own: &[Text]) -> Judged {
    let (sweep, digests) = (Text::from(SWEEP), Text::from(DIGEST_CASE));
    judge_fleet_scenarios(row, &[(&sweep, swept), (&digests, own)])
}

/// `judged_sweep` judges a run in which the sweep printed `lines` and the digest case no line.
fn judged_sweep(row: &Value, lines: &[Text]) -> Judged {
    judged_cases(row, lines, &[])
}

/// `judged_lines` judges `lines` as a run of the row's two tests prints them: each digest row with no
/// label as a line of the digest case, and every other line as a line of the sweep.
pub(crate) fn judged_lines(row: &Value, lines: &[Text]) -> Judged {
    let (own, swept): (Vec<Text>, Vec<Text>) = lines
        .iter()
        .cloned()
        .partition(|line| printer(line.as_bytes()) == DIGEST_CASE);
    judged_cases(row, &swept, &own)
}

fn texts(values: &[Value]) -> Vec<Text> {
    values.iter().map(|value| text_of(value).clone()).collect()
}

fn script_reasons(name: &str) -> Vec<Text> {
    entry_reasons(judge_row(name))
}

fn entry_reasons(entry: &Value) -> Vec<Text> {
    texts(array(at(at(entry, "script"), "reasons")))
}

fn stated(entry: &Value) -> Option<&Text> {
    has(entry, "stated").then(|| text_of(at(entry, "stated")))
}

/// The `stated` word of a row that the situation names move: the library holds the names on a run line
/// to the names its scenario requires and compares the situations line with the run lines name by
/// name, where the script reads one count for a group and compares one sum.
const NAMES: &str = "names";

/// `library` is the result that a row's `library` member holds for the judge: its reasons, or its
/// fault's sentence.
fn library(entry: &Value) -> Option<Judged> {
    if !has(entry, "library") {
        return None;
    }
    let held = at(entry, "library");
    Some(if has(held, "fault") {
        Err(Error::Fault(text_of(at(held, "fault")).clone()))
    } else {
        Ok(texts(array(at(held, "reasons"))))
    })
}

/// `expected` is the judge's result of the row `name`: the library's where the row holds one, and
/// otherwise the script's reasons.
fn expected(name: &str) -> Judged {
    let entry = judge_row(name);
    library(entry).unwrap_or_else(|| Ok(entry_reasons(entry)))
}

fn holds(blocked: &[&str], sentence: &str, credited: &[&str]) {
    for name in blocked {
        let found = judged(name).unwrap_or_else(|fault| panic!("the row {name} faults: {fault}"));
        assert_eq!(Ok(&found), expected(name).as_ref(), "the row {name}");
        assert!(
            found
                .iter()
                .any(|reason| reason.contains(&Text::from(sentence))),
            "the row {name} gives no reason with {sentence:?}: {found:?}"
        );
    }
    for name in credited {
        assert_eq!(judged(name), Ok(Vec::new()), "the row {name}");
        assert_eq!(expected(name), Ok(Vec::new()), "the row {name}");
    }
}

#[test]
fn each_recorded_row_gives_the_script_s_reasons() {
    let mut names: Vec<&Text> = rows("judge_fleet_scenarios")
        .iter()
        .map(|entry| text_of(at(entry, "name")))
        .collect();
    names.sort();
    names.dedup();
    assert_eq!(
        names.len(),
        rows("judge_fleet_scenarios").len(),
        "each row's name is its own"
    );
    let (mut compared, mut moved) = (0, 0);
    for entry in rows("judge_fleet_scenarios") {
        let name = text_of(at(entry, "name"))
            .to_str()
            .expect("a name of scalar values");
        let script = object(at(entry, "script"));
        let raised = script.get("raised");
        assert_eq!(script.len(), 1, "the row {name}");
        if let Some(class) = raised {
            assert!(!text_of(class).is_empty(), "the row {name}");
            assert_eq!(
                stated(entry).map(Text::to_str),
                Some(Some("fault")),
                "the row {name}"
            );
        }
        if let Some(library) = library(entry) {
            assert_eq!(
                stated(entry).map(Text::to_str),
                Some(Some(NAMES)),
                "the row {name}"
            );
            assert_ne!(library, Ok(entry_reasons(entry)), "the row {name}");
            assert_eq!(judged_entry(entry), library, "the row {name}");
            moved += 1;
            continue;
        }
        if stated(entry).is_some() {
            continue;
        }
        assert_eq!(
            judged_entry(entry),
            Ok(entry_reasons(entry)),
            "the row {name}"
        );
        compared += 1;
    }
    assert_eq!(rows("judge_fleet_scenarios").len(), 191);
    assert_eq!((compared, moved), (191 - 3 - 28 - 57, 57));
}

/// `LOADED` holds each file the recorder loaded at commit `4798111d36` with its blob, in the order of the
/// recorded head.
const LOADED: [(&str, &str); 7] = [
    (
        "scripts/test-select-tests.py",
        "90f8d3d03a5f3b6c3329306b9ad2fe54a11a14ab",
    ),
    (
        "scripts/select-tests.py",
        "84629a5c5fe63e1706d18a49f043febe83d628e3",
    ),
    (
        "scripts/verify-receipts.py",
        "8fff930e2d2b78ac0d9b951514e846dfb4b4e927",
    ),
    (
        "scripts/test-inventory.json",
        "1f2cbda455125d9f6ae4ee1ec1dea054e6effdb6",
    ),
    (
        "scripts/rust-lane.sh",
        "03f305a445f1439798f896cec43edd0c4b0200f5",
    ),
    (
        "scripts/test-registry.json",
        "ebb4c627ebae623cd59336bcc70fc7532ed17f5a",
    ),
    (
        "verification/obligations.json",
        "ed65450863e9f17837dd5171281cbec33f544023",
    ),
];

#[test]
fn the_tree_s_script_is_the_blob_the_rows_were_recorded_from() {
    let head = at(&RECORDED, "recorded");
    let loaded: Vec<(&Text, &Text)> = object(at(head, "loaded"))
        .iter()
        .map(|(path, blob)| (path, text_of(blob)))
        .collect();
    let pinned: Vec<(Text, Text)> = LOADED
        .iter()
        .map(|(path, blob)| (Text::from(*path), Text::from(*blob)))
        .collect();
    assert_eq!(
        loaded,
        pinned
            .iter()
            .map(|(path, blob)| (path, blob))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        *text_of(at(head, "commit")),
        "4798111d36066368b860132e8888a044171b79b2"
    );
    assert_eq!(*text_of(at(head, "python")), "3.9.25");
    assert_eq!(*text_of(at(head, "machine")), "aarch64");
    assert!(text_of(at(head, "command")).starts_with(&Text::from("python3 -I -B -c ")));
}

#[test]
fn the_passing_lines_and_the_edits_other_rules_block_give_no_reason() {
    holds(
        &[],
        "",
        &[
            "the passing lines",
            "a foreign run with an unrun verdict",
            "an unrun credit",
            "no line",
            "a row without its hostile table, with neither line",
            "no fresh processes",
            "a count line whose legal count has more digits than an integer conversion takes",
        ],
    );
}

#[test]
fn a_legal_run_of_a_scenario_in_no_group_is_no_legal_scenario() {
    holds(
        &[
            "a table that lacks a scenario the lines run",
            "a hostile scenario under the legal profile",
            "a judged table that is an empty string",
            "a judged table that is an empty object",
            "a group whose scenarios are a string",
            "a group whose scenarios are a string of two names, with a run of each name and of the whole string",
        ],
        " is no legal scenario of the row",
        &[
            "a group whose scenarios are an object",
            "a group that names a number and null beside its scenario",
        ],
    );
    let found = judged("a table that lacks a scenario the lines run").expect("the row is judged");
    // Each run line names what it reached, so the situations line counts the unnamed scenario's runs.
    let each: Vec<Text> = (1..=16)
        .map(|root| Text::from(format!("stall root {root} is no legal scenario of the row")))
        .collect();
    assert_eq!(found, each);
    assert_eq!(
        judged(
            "a group whose scenarios are a string of two names, with a run of each name and of the whole string"
        ),
        Ok(vec![Text::from(
            "ab root 3 is no legal scenario of the row"
        )])
    );
}

#[test]
fn a_legal_run_names_its_group_s_verdicts_in_order_and_requires_its_count() {
    holds(
        &[
            "a verdict removed",
            "another scenario's verdict",
            "a legal verdict without its word",
            "fewer situations required than the scenario's, and counted so",
            "fewer situations required than the scenario's",
            "a legal run that names its verdicts out of order",
            "a failed verdict",
            "a zone-paused run that fails the zone rule",
            "a group whose verdicts are a string",
            "a later group that names the scenario again",
            "a legal run that requires more than its group",
            "a legal run that judges and reaches short of its count",
            "a legal root with a leading zero and a verdict removed",
            "a legal verdict with a word behind its pass",
        ],
        " situations, the row ",
        &[
            "a group with no scenario and no other member",
            "a legal root written with a leading zero",
        ],
    );
}

#[test]
fn situations_that_are_no_list_of_names_are_a_fault_that_names_their_holder() {
    const GROUP: &str = "a group of `judged`";
    const ENTRY: &str = "the hostile entry page-regressed";
    let cases = [
        ("five runs whose situations sum past 32 bits", GROUP, "int"),
        (
            "five runs whose situations line counts their sum modulo 32 bits",
            GROUP,
            "int",
        ),
        ("a group whose situations are a float", GROUP, "float"),
        ("a group whose situations are a string", GROUP, "str"),
        ("a group whose situations are true", GROUP, "bool"),
        (
            "a group whose situations are past nine digits",
            GROUP,
            "int",
        ),
        (
            "a hostile entry whose situations are a float",
            ENTRY,
            "float",
        ),
        (
            "a hostile entry whose situations are a fraction",
            ENTRY,
            "float",
        ),
        (
            "a hostile entry whose situations are a string",
            ENTRY,
            "str",
        ),
        ("a hostile entry whose situations are true", ENTRY, "bool"),
    ];
    for (name, holder, kind) in cases {
        let sentence =
            format!("the judge cannot read `situations` of {holder}: it is of type {kind}");
        let fault = Err(Error::Fault(Text::from(sentence)));
        assert_eq!(judged(name), fault, "the row {name}");
        assert_eq!(expected(name), fault, "the row {name}");
    }
    let faults = rows("judge_fleet_scenarios")
        .iter()
        .filter(|entry| matches!(library(entry), Some(Err(_))));
    assert_eq!(faults.count(), 10);
}

#[test]
fn a_hostile_run_ends_under_its_entry_s_profile_in_its_credit() {
    holds(
        &[
            "a hostile run of a scenario outside the row's table in another's place",
            "a hostile run that passed",
            "a hostile run under another profile",
            "a renamed hostile scenario",
            "an undeclared hostile run",
            "a hostile run that passes",
            "a foreign run under the hostile credit",
            "a hostile profile",
            "a hostile credit with words after its outcome",
            "a hostile failure with words after its place",
            "a hostile failure at another place",
            "a hostile entry that is null",
            "a hostile entry under another profile and without its credit",
            "a hostile entry whose profile is a number",
            "a hostile entry whose profile is a number that the line prints as its profile",
            "a hostile entry whose credit is a number that the line prints as its credit",
            "a hostile entry under another profile and without its situations",
            "a hostile run with a wrong credit and a wrong count",
            "an undeclared hostile run that reaches short of its count",
            "a hostile run under its entry's profile in another credit, beside an entry without its situations",
            "a legal run under a longer profile that starts with legal",
        ],
        ", not its required outcome",
        &[],
    );
}

#[test]
fn a_hostile_run_requires_its_entry_s_count_of_situations() {
    holds(
        &[
            "a hostile run that requires fewer situations than the row's, and counted so",
            "a hostile run that requires and reaches no situation, with the situations line lowered to agree",
            "a hostile run that requires more than its entry",
            "a hostile entry whose situations differ and without its verdicts",
            "a hostile run with a wrong count and wrong names",
        ],
        " requires ",
        &[],
    );
}

#[test]
fn a_hostile_run_names_its_entry_s_verdicts_each_with_its_word() {
    holds(
        &[
            "a hostile run that names one verdict fewer",
            "a hostile verdict without its word",
            "a store-kill run with two credits",
            "a hostile run with a verdict removed",
            "a hostile run with two verdicts swapped",
            "a hostile run with a verdict renamed",
            "a hostile run with a word between a verdict's name and its pass",
            "a hostile entry whose verdicts are a string",
            "a hostile verdict with a word behind its pass",
            "a hostile verdict behind a character outside its name",
            "a hostile unrun word without its bracket",
            "a hostile failure word without its bracket",
            "a hostile run with wrong names and a failure its credit does not name",
            "a hostile verdict name that holds a digit",
        ],
        " judges ",
        &["a hostile root written with a leading zero"],
    );
}

#[test]
fn a_hostile_run_s_first_failed_verdict_reads_its_credit() {
    holds(
        &[
            "a hostile run that fails a verdict beside its unrun credit",
            "a store-kill run that fails a verdict",
            "a foreign run that fails an earlier verdict ahead of its credit",
            "a foreign run that fails its verdict at another place than its credit",
        ],
        " fails a verdict by ",
        &[
            "a foreign run that fails a later verdict beside its credit",
            "a hostile unrun verdict that holds a failure inside its bracket",
            "a hostile credit that holds a failure inside its bracket",
        ],
    );
    holds(
        &["a foreign run that keeps its volume"],
        " fails no verdict, not by its credit ",
        &[],
    );
}

#[test]
fn each_run_reaches_the_situations_it_requires() {
    holds(
        &[
            "fewer situations reached than required, and counted so",
            "a hostile run that reached fewer situations, and counted so",
            "a store-kill run short of a situation",
            "a foreign run short of its witness",
            "fewer situations reached than required",
            "a legal run that judges and reaches short of its count",
            "an undeclared hostile run that reaches short of its count",
            "a legal run that reaches more than it requires",
            "a hostile reason ahead of a legal reason",
            "a legal reason ahead of a hostile reason",
        ],
        " reached ",
        &[],
    );
    for (name, at) in [
        ("a store-kill run short of a situation", 0),
        ("a legal run that judges and reaches short of its count", 1),
        (
            "an undeclared hostile run that reaches short of its count",
            1,
        ),
    ] {
        let found = judged(name).expect("the row is judged");
        assert!(
            found[at].contains(&Text::from(" reached "))
                && found[at].ends_with(&Text::from(" situations")),
            "{name}: {found:?}"
        );
    }
    let found = judged("a legal root with a leading zero and a verdict removed")
        .expect("the row is judged");
    assert!(
        found[0].starts_with(&Text::from("stall root 03 judges ")),
        "{found:?}"
    );
}

#[test]
fn a_scenario_line_outside_the_run_line_s_form_is_counted() {
    holds(
        &[
            "a run line of 40000 credits",
            "a verdict after the credit",
            "a run line cut to its key",
            "a hostile run line cut to its key",
            "every run line cut to its key",
            "a second line for a member with an identity of 15 digits",
            "a hostile line whose root has more digits than an integer conversion takes",
            "a run line with a situations count of ten digits",
            "a profile that holds a unit separator",
            "a profile that holds a no-break space",
            "a legal root of ten digits",
            "a hostile root of ten digits",
            "a required count of ten digits",
            "an identity of 17 digits",
            "an identity that holds a letter past f",
            "a scenario name in upper case",
        ],
        " scenario lines are outside the run line's form",
        &[],
    );
}

#[test]
fn the_count_line_counts_the_legal_and_hostile_run_lines() {
    holds(
        &[
            "a skipped root",
            "a short legal count",
            "a short hostile count",
            "a skipped hostile root",
            "a skipped hostile run",
            "a repeated hostile run",
            "a skipped zone-paused run",
            "a skipped scenario",
            "a second line for a legal member, under another credit, with the situations line raised to agree",
            "a hostile table that is a list, with a count line",
            "a run line behind other text",
            "a short legal count with another tail",
        ],
        "the count line names ",
        &[
            "no count line",
            "a count line outside its form",
            "a count line that holds a disagreeing tally behind its start",
            "a count line's legal count of ten digits",
            "a count line's hostile count of ten digits",
            "a count line's first root of ten digits",
            "a count line's last root of ten digits",
            "a count line outside its form that counts wrong",
            "a row without its hostile table beside a count line outside its form",
            "a short legal count whose last root has no comma behind it",
            "a short legal count whose hostile words differ",
        ],
    );
}

#[test]
fn each_hostile_scenario_stands_once_on_each_root_of_the_count_line_s_range() {
    holds(
        &[
            "a hostile root run twice in another's place",
            "a hostile root past the count line's range in another's place",
            "a hostile run of a scenario outside the row's table in another's place",
            "nine strays",
            "a count line over fewer roots than the hostile runs",
            "a count line whose first root is past its last",
            "a hostile table that is a string, with a count line",
            "one hostile run over one root of the count line",
            "a count line over roots 1 to 999999999",
            "a hostile root run again with a leading zero",
        ],
        " among those repeated or outside roots ",
        &[],
    );
    let nine = judged("nine strays").expect("the row is judged");
    let listed = "[('foreign', 2), ('foreign', 17), ('foreign', 25), ('page-regressed', 18), ('page-regressed', 19), \
                  ('record-regressed', 17), ('record-regressed', 20), ('restart-lost-write', 0)]";
    assert!(nine[1].contains(&Text::from(listed)), "{nine:?}");
}

#[test]
fn the_situations_line_counts_for_each_name_the_run_lines_that_name_it() {
    holds(
        &[
            "a situations line that disagrees with its lines",
            "an unreached situation",
            "a situations line with a reach moved between two names",
            "fewer situations reached than required, and counted so",
            "a skipped scenario",
        ],
        "the situations line counts ",
        &["no situations line"],
    );
    holds(
        &[
            "a situations item with no count",
            "a situations item of ten digits",
            "a situations line with a count of more digits than an integer conversion takes",
        ],
        "the situations line holds an item outside its form",
        &[],
    );
    let moved = "a situations line with a reach moved between two names";
    assert!(script_reasons(moved).is_empty());
    assert_eq!(
        judged(moved),
        Ok(vec![
            Text::from("the situations line counts 15 of veto, 16 runs reach it"),
            Text::from("the situations line counts 17 of withdrawn, 16 runs reach it"),
        ])
    );
}

#[test]
fn a_closing_line_that_stands_twice_is_read_by_neither_reader() {
    holds(
        &[
            "a second situations line",
            "a second count line after the witness's",
            "a second count line ahead of the witness's, over one root of hostile runs",
            "a well-formed first count line and situations line ahead of the witness's",
            "a run reason, a line outside the form and a second count line",
            "a count line's reason beside a second situations line",
            "a count line's two reasons beside a second situations line",
        ],
        " lines start with ",
        &[],
    );
    assert_eq!(
        judged("a second count line ahead of the witness's, over one root of hostile runs")
            .expect("the row is judged")
            .len(),
        2
    );
}

#[test]
fn closing_line_returns_the_one_line_of_its_start_and_names_several() {
    for entry in rows("closing_line") {
        let lines = texts(array(at(entry, "lines")));
        let mut reasons = texts(array(at(entry, "reasons")));
        let start = text_of(at(entry, "start"))
            .to_str()
            .expect("a start of scalar values");
        let found = closing_line(&lines, start, &mut reasons).cloned();
        let script = at(entry, "script");
        let returned = match at(script, "returns") {
            Value::Null => None,
            line => Some(text_of(line).clone()),
        };
        assert_eq!(found, returned, "the row {:?}", at(entry, "name"));
        assert_eq!(
            reasons,
            texts(array(at(script, "reasons"))),
            "the row {:?}",
            at(entry, "name")
        );
    }
    assert_eq!(rows("closing_line").len(), 10);
}

#[test]
fn counts_of_reads_each_item_s_count_or_none() {
    for entry in rows("counts_of") {
        let prefix = text_of(at(entry, "prefix"))
            .to_str()
            .expect("a prefix of scalar values");
        let found = counts_of(text_of(at(entry, "line")), prefix).map(|counts| {
            Value::Array(
                counts
                    .into_iter()
                    .map(|count| Value::Integer(Integer::from(u64::from(count))))
                    .collect(),
            )
        });
        assert_eq!(
            found.unwrap_or(Value::Null),
            *at(entry, "script"),
            "the row {:?}",
            at(entry, "name")
        );
    }
    assert_eq!(rows("counts_of").len(), 22);
}

#[test]
fn a_row_member_the_script_raises_on_is_a_fault_that_names_it() {
    let sentences = [
        (
            "a row that is a list",
            "TypeError",
            "the judge cannot read the row: it is of type list",
        ),
        (
            "a row without its judged table",
            "KeyError",
            "the judge cannot read `judged` of the row: it is absent",
        ),
        (
            "a row without its judged table and no line",
            "KeyError",
            "the judge cannot read `judged` of the row: it is absent",
        ),
        (
            "a row without its judged and hostile tables beside a hostile line",
            "KeyError",
            "the judge cannot read `judged` of the row: it is absent",
        ),
        (
            "a judged table that is a number",
            "TypeError",
            "the judge cannot read the row's `judged`: it is of type int",
        ),
        (
            "a judged table that is an object",
            "TypeError",
            "the judge cannot read the row's `judged`: it is of type dict",
        ),
        (
            "a judged table that is a list of strings",
            "TypeError",
            "the judge cannot read a group of `judged`: it is of type str",
        ),
        (
            "a group without its scenarios",
            "KeyError",
            "the judge cannot read `scenarios` of a group of `judged`: it is absent",
        ),
        (
            "a group whose scenarios are a number",
            "TypeError",
            "the judge cannot read the `scenarios` of a group: it is of type int",
        ),
        (
            "a group that names an object",
            "TypeError",
            "the judge cannot read a scenario of a group: it is of type dict",
        ),
        (
            "a group that names a list",
            "TypeError",
            "the judge cannot read a scenario of a group: it is of type list",
        ),
        (
            "a group without its verdicts",
            "KeyError",
            "the judge cannot read `verdicts` of a group of `judged`: it is absent",
        ),
        (
            "a group without its situations",
            "KeyError",
            "the judge cannot read `situations` of a group of `judged`: it is absent",
        ),
        (
            "a row without its hostile table, with a hostile line",
            "KeyError",
            "the judge cannot read `hostile` of the row: it is absent",
        ),
        (
            "a row without its hostile table, with a count line",
            "KeyError",
            "the judge cannot read `hostile` of the row: it is absent",
        ),
        (
            "a hostile table that is a list, with a hostile line",
            "AttributeError",
            "the judge cannot read the row's `hostile`: it is of type list",
        ),
        (
            "a hostile table that is a number, with a count line",
            "TypeError",
            "the judge cannot read the row's `hostile`: it is of type int",
        ),
        (
            "a hostile entry that is a list",
            "TypeError",
            "the judge cannot read the hostile entry page-regressed: it is of type list",
        ),
        (
            "a hostile entry that is a string",
            "TypeError",
            "the judge cannot read the hostile entry page-regressed: it is of type str",
        ),
        (
            "a hostile entry without its profile",
            "KeyError",
            "the judge cannot read `profile` of the hostile entry page-regressed: it is absent",
        ),
        (
            "a hostile entry without its credit",
            "KeyError",
            "the judge cannot read `credit` of the hostile entry page-regressed: it is absent",
        ),
        (
            "a hostile entry without its situations",
            "KeyError",
            "the judge cannot read `situations` of the hostile entry page-regressed: it is absent",
        ),
        (
            "a hostile entry without its verdicts",
            "KeyError",
            "the judge cannot read `verdicts` of the hostile entry page-regressed: it is absent",
        ),
        (
            "a group that names a number alone and lacks its verdicts",
            "KeyError",
            "the judge cannot read `verdicts` of a group of `judged`: it is absent",
        ),
        (
            "a group that names a number alone and lacks its situations",
            "KeyError",
            "the judge cannot read `situations` of a group of `judged`: it is absent",
        ),
        (
            "a judged table that is a string",
            "TypeError",
            "the judge cannot read the row's `judged`: it is of type str",
        ),
        (
            "a group that names a list first and lacks its verdicts",
            "KeyError",
            "the judge cannot read `verdicts` of a group of `judged`: it is absent",
        ),
        (
            "a group that names a list first and lacks its situations",
            "KeyError",
            "the judge cannot read `situations` of a group of `judged`: it is absent",
        ),
    ];
    let faults: Vec<&Value> = rows("judge_fleet_scenarios")
        .iter()
        .filter(|entry| stated(entry).and_then(Text::to_str) == Some("fault"))
        .collect();
    assert_eq!(faults.len(), sentences.len());
    for entry in faults {
        let name = text_of(at(entry, "name"))
            .to_str()
            .expect("a name of scalar values");
        let mut found = sentences.iter().filter(|(row, ..)| *row == name);
        let (_, class, sentence) = found
            .next()
            .unwrap_or_else(|| panic!("a sentence for the row {name}"));
        assert!(found.next().is_none(), "one sentence for the row {name}");
        assert_eq!(
            *text_of(at(at(entry, "script"), "raised")),
            *class,
            "the row {name}"
        );
        assert_eq!(
            judged_entry(entry),
            Err(Error::Fault(Text::from(*sentence))),
            "the row {name}"
        );
    }
}

#[test]
fn a_line_that_holds_a_lone_surrogate_is_a_fault_that_names_its_number() {
    let name = "a lone surrogate in a legal verdict and in a hostile credit";
    assert_eq!(
        stated(judge_row(name)).map(Text::to_str),
        Some(Some("surrogate"))
    );
    assert_eq!(script_reasons(name).len(), 2);
    let fault = |line: usize| {
        Err(Error::Fault(Text::from(format!(
            "the judge cannot read line {line}: it holds a lone surrogate"
        ))))
    };
    assert_eq!(judged(name), fault(419));
    let lines = lines_of(judge_row(name));
    assert_eq!(judged_sweep(&Value::Array(Vec::new()), &lines), fault(419));
    let ended = |line: &str, code: u32| {
        Text::from_code_points(line.chars().map(u32::from).chain([code])).expect("code points")
    };
    let count = "fleet: scenarios: 1 legal runs passed and 0 hostile runs ended in their required outcome on roots 1 to 1, ";
    let hostile = PASSING[548].to_str().expect("a line of scalar values");
    let row = &*ROW;
    let situations = "fleet: situations reached: veto 1";
    for second in [count, hostile, situations, "other"] {
        let lines = [Text::from("other \u{fffd}"), ended(second, 0xd800)];
        assert_eq!(judged_sweep(row, &lines), fault(2), "{second}");
        let lines = [Text::from("other \u{fffd}"), ended(second, 0xfffd)];
        assert!(judged_sweep(row, &lines).is_ok(), "{second}");
    }
    let lines = [Text::from("other"), ended(count, 0xfffd)];
    assert_eq!(
        judged_sweep(row, &lines),
        Ok(vec![
            Text::from("the count line names 1 legal and 0 hostile runs, the lines 0 and 0"),
            Text::from(
                "0 hostile runs, [] among those repeated or outside roots 1 to 1, where the row's hostile scenarios need 5"
            ),
        ])
    );
}

#[test]
fn a_long_member_or_many_lines_ahead_of_a_fault_ask_no_memory_for_each_item() {
    let long = Value::String(Text::from("s".repeat(1 << 20)));
    let mut keys = Object::new();
    for at in 0..1 << 14 {
        keys.insert(format!("s{at}"), Value::Null);
    }
    let keys = Value::Object(keys);
    let base = object(&ROW);
    let with = |judged: Value| {
        let mut row = base.clone();
        row.insert("judged", judged);
        Value::Object(row)
    };
    let group = |scenarios: &Value| {
        let mut group = Object::new();
        group.insert("scenarios", scenarios.clone());
        Value::Array(vec![Value::Object(group)])
    };
    let unread = "the judge cannot read `verdicts` of a group of `judged`: it is absent";
    let without = Value::Object(without(base, &[Value::String(Text::from("judged"))]));
    let many = vec![Text::new(); 1 << 14];
    let names = Value::Array(vec![Value::String(Text::from("s")); 1 << 14]);
    let runs = vec![Text::from("fleet: scenario s root 1"); 1 << 14];
    let cases = [
        (
            with(long.clone()),
            &[][..],
            "the judge cannot read the row's `judged`: it is of type str",
        ),
        (
            with(keys.clone()),
            &[][..],
            "the judge cannot read the row's `judged`: it is of type dict",
        ),
        (with(group(&long)), &[][..], unread),
        (with(group(&keys)), &[][..], unread),
        (with(group(&names)), &[][..], unread),
        (
            without.clone(),
            &many[..],
            "the judge cannot read `judged` of the row: it is absent",
        ),
        (
            without,
            &runs[..],
            "the judge cannot read `judged` of the row: it is absent",
        ),
    ];
    let sweep = Text::from(SWEEP);
    for (row, lines, sentence) in &cases {
        let (found, bytes) = crate::heap::asked(|| judge_fleet_scenarios(row, &[(&sweep, *lines)]));
        assert_eq!(found, Err(Error::Fault(Text::from(*sentence))));
        assert!(bytes < 4096, "{sentence}: {bytes} bytes");
    }
    let item = "s".repeat(1 << 22);
    let lines = [Text::from(format!("fleet: situations reached: {item} 1"))];
    let whole = &*ROW;
    let (found, bytes) =
        crate::heap::asked(|| judge_fleet_scenarios(whole, &[(&sweep, &lines[..])]));
    assert_eq!(
        found,
        Ok(vec![Text::from(format!(
            "the situations line counts 1 of {item}, 0 runs reach it"
        ))])
    );
    // The reason names the item, and the judge copies the item nowhere else.
    assert!(
        bytes < (1 << 22) + (1 << 20),
        "a situations item of 4 MiB: {bytes} bytes"
    );
}

#[test]
fn a_piece_past_its_budget_or_with_a_unit_other_than_a_text_is_refused() {
    let parsed = |text: &str| json::parse_unique(text).expect("JSON");
    let refused = |value: &Value| {
        std::panic::catch_unwind(AssertUnwindSafe(|| piece_within(value, 5))).is_err()
    };
    assert_eq!(
        piece_within(&parsed(r#"["ab", ["c", 3], ["d", 0]]"#), 5),
        Text::from("abccc")
    );
    for refusal in [
        r#"[["ab", 3]]"#,
        r#"["abc", "def"]"#,
        r#"[[1, 0]]"#,
        r#""abcdef""#,
    ] {
        assert!(refused(&parsed(refusal)), "{refusal}");
    }
}

#[test]
fn a_piece_s_budget_counts_encoded_bytes_and_a_piece_holds_512_kib() {
    let parsed = |text: &str| json::parse_unique(text).expect("JSON");
    let refused =
        |piece: &dyn Fn() -> Text| std::panic::catch_unwind(AssertUnwindSafe(piece)).is_err();
    let at_budget = parsed(r#"["\u00e9", ["\u00e9", 1]]"#);
    assert_eq!(
        piece_within(&at_budget, 4),
        Text::from("\u{e9}\u{e9}"),
        "two code points of two bytes each fill a budget of four bytes"
    );
    let a_byte_past = parsed(r#"["\u00e9", ["\u00e9", 1], "a"]"#);
    assert!(
        refused(&|| piece_within(&a_byte_past, 4)),
        "three code points of five bytes pass a budget of four bytes"
    );
    let full = parsed(r#"[["abcdefgh", 65536]]"#);
    assert_eq!(piece(&full).as_bytes().len(), MAX_PIECE_BYTES);
    let past = parsed(r#"[["abcdefgh", 65536], "i"]"#);
    assert!(refused(&|| piece(&past)), "a piece of 512 KiB and a byte");
}

#[test]
fn a_replacement_takes_the_first_old_text_or_with_all_every_one() {
    let lines = [Text::from("a x x")];
    let parsed = |text: &str| json::parse_unique(text).expect("JSON");
    for (op, line) in [
        (r#"{"replace": "x", "with": "y"}"#, "a y x"),
        (r#"{"replace": "x", "with": "y", "all": false}"#, "a y x"),
        (r#"{"replace": "x", "with": "y", "all": true}"#, "a y y"),
    ] {
        let op = parsed(op);
        assert_eq!(
            applied(slice::from_ref(&op), &lines),
            [Text::from(line)],
            "{op:?}"
        );
    }
    for op in [
        r#"{"replace": "x", "with": "y", "all": 1}"#,
        r#"{"replace": "", "with": "y"}"#,
        r#"{"drop": "x", "unless": null}"#,
    ] {
        let op = parsed(op);
        let replayed =
            std::panic::catch_unwind(AssertUnwindSafe(|| applied(slice::from_ref(&op), &lines)));
        assert!(replayed.is_err(), "{op:?}");
    }
}

#[test]
fn every_edit_refuses_an_all_other_than_a_boolean_and_an_unless_of_null() {
    let lines = [Text::from("a x x")];
    let parsed = |text: &str| json::parse_unique(text).expect("JSON");
    let replayed = |op: &str| {
        let op = parsed(op);
        std::panic::catch_unwind(AssertUnwindSafe(|| applied(slice::from_ref(&op), &lines)))
    };
    let texts = |lines: &[&str]| lines.iter().map(|line| Text::from(*line)).collect();
    for (op, after) in [
        (r#"{"drop": "x"}"#, &[][..]),
        (r#"{"drop": "x", "all": true}"#, &[][..]),
        (
            r#"{"replace": "x", "with": "y", "unless": "z"}"#,
            &["a y x"][..],
        ),
        (r#"{"append": ["z"]}"#, &["a x x", "z"][..]),
        (
            r#"{"append": ["z"], "all": false, "unless": "q"}"#,
            &["a x x", "z"][..],
        ),
        (r#"{"prepend": ["z"]}"#, &["z", "a x x"][..]),
    ] {
        let expected: Vec<Text> = texts(after);
        assert_eq!(replayed(op).ok(), Some(expected), "{op}");
    }
    for op in [
        r#"{"drop": "x", "all": 1}"#,
        r#"{"replace": "x", "with": "y", "unless": null}"#,
        r#"{"append": ["z"], "all": "true"}"#,
        r#"{"append": ["z"], "unless": null}"#,
        r#"{"prepend": ["z"], "all": null}"#,
        r#"{"prepend": ["z"], "unless": null}"#,
    ] {
        assert!(replayed(op).is_err(), "{op}");
    }
}

#[test]
fn a_run_line_that_ends_in_a_line_feed_is_outside_the_run_line_s_form() {
    let name = "a run line that ends in a line feed";
    assert_eq!(
        stated(judge_row(name)).map(Text::to_str),
        Some(Some("line feed"))
    );
    assert!(script_reasons(name).is_empty());
    let found = judged(name).expect("the row is judged");
    let expected = [
        "1 scenario lines are outside the run line's form",
        "the count line names 1872 legal and 80 hostile runs, the lines 1871 and 80",
        "the situations line counts 3440 of attach-deferred, 3437 runs reach it",
    ];
    assert_eq!(found, expected.map(Text::from));
}

#[test]
fn a_name_that_holds_a_code_point_unicode_13_0_leaves_unassigned_is_written_as_it_is() {
    let name = "a legal verdict name that holds an unassigned code point";
    assert_eq!(
        stated(judge_row(name)).map(Text::to_str),
        Some(Some("Unicode 13.0"))
    );
    let unassigned = Text::from("\u{378}");
    let escaped: Vec<Text> = script_reasons(name)
        .iter()
        .map(|reason| reason.replace(&Text::from(r"\u0378"), &unassigned))
        .collect();
    assert_ne!(escaped, script_reasons(name));
    assert_eq!(judged(name), Ok(escaped));
}

/// The recorded passing run as the head's rules read it: the sweep's lines, then the digest case's.
fn passing_cases() -> (Vec<Text>, Vec<Text>) {
    let (_, swept, own) = head_form(at(&RECORDED, "row"), &PASSING);
    (swept, own)
}

/// `moved` takes the one line of `from` that starts with `start` and puts it at the end of `to`.
fn moved(from: &mut Vec<Text>, to: &mut Vec<Text>, start: &str) {
    let start = Text::from(start);
    let mut places = (0..from.len()).filter(|at| from[*at].starts_with(&start));
    let (Some(at), None) = (places.next(), places.next()) else {
        panic!("one line starts with {start}");
    };
    to.push(from.remove(at));
}

/// The judge reads a line from the test that prints it alone. The row's witnesses and its member
/// expression search the joined lines of the row's tests, so a run that moves a line from one of the
/// row's two tests into the other keeps every line they search. The judge refuses such a run by the
/// line that stands in the output of another test of the row, with one reason for each pair of such
/// a test and the test whose lines it printed, and holds that line to no other rule of its own: a
/// digest row that moved is a row its process did not report, a digests line that moved closes no
/// digest row, and a run line that moved is no run. Where the digests line moves from the sweep's
/// output into the digest case's and a row of the lane's own process from the digest case's into the
/// sweep's, the judge gives two reasons and no other, one for each test, which prints a line of the
/// other: a judge that took a digests line from the digest case's output as well as from the
/// sweep's would add the reason of a row the lane's process did not report.
///
/// The recorded row lists those two tests alone; the third, `fleet::another`, is one the case itself
/// hands to the judge. The judge takes a count line, a situations line and a digest row in that
/// test's output as no count line, situations line or digest row of the run, though they contradict
/// the run. A digests line there starts no comparison of the digest rows: with a row of the lane's
/// own process moved beside it, a judge that started the comparison would add the reason of a row
/// that process did not report, and the judge gives the reasons of the two lines in another test's
/// output alone. Where the sweep prints neither a count line nor a situations line, the judge takes
/// none from the digest case's output: two such lines that contradict the run lines give the reason
/// of the lines in another test's output and none that rests on what they count.
#[test]
fn a_line_in_the_output_of_another_test_of_the_row_counts_for_no_other_rule_of_the_judge() {
    let row = &*ROW;
    let (swept, own) = passing_cases();
    assert_eq!(own.len(), 123);
    assert_eq!(judged_cases(row, &swept, &own), Ok(Vec::new()));
    let misplaced = |test: &str, lines: usize, owner: &str| {
        Text::from(format!("{test} prints {lines} lines that {owner} prints"))
    };
    let unlabelled = "fleet: scenario-digest restarts-six root 1: ";
    let labelled = "fleet: process 1 scenario-digest restarts-six root 1: ";
    let closing = "fleet: 123 scenario digests of root 1 ";

    let (mut sweep, mut case) = (swept.clone(), own.clone());
    moved(&mut case, &mut sweep, unlabelled);
    assert_eq!(
        judged_cases(row, &sweep, &case),
        Ok(vec![
            Text::from("the lane's process reports no digest row of restarts-six root 1"),
            misplaced(SWEEP, 1, DIGEST_CASE),
        ])
    );

    let (mut sweep, mut case) = (swept.clone(), own.clone());
    moved(&mut sweep, &mut case, labelled);
    assert_eq!(
        judged_cases(row, &sweep, &case),
        Ok(vec![
            Text::from("process 1 reports no digest row of restarts-six root 1"),
            misplaced(DIGEST_CASE, 1, SWEEP),
        ])
    );

    let (mut sweep, mut case) = (swept.clone(), own.clone());
    moved(&mut sweep, &mut case, closing);
    assert_eq!(
        judged_cases(row, &sweep, &case),
        Ok(vec![misplaced(DIGEST_CASE, 1, SWEEP)])
    );

    let (mut sweep, mut case) = (swept.clone(), own.clone());
    moved(&mut sweep, &mut case, "fleet: scenarios: ");
    moved(&mut sweep, &mut case, "fleet: situations reached: ");
    assert_eq!(
        judged_cases(row, &sweep, &case),
        Ok(vec![misplaced(DIGEST_CASE, 2, SWEEP)])
    );

    // A run line in the digest case's output is no run: the count line and the situations line, which
    // stay in the sweep, count it, and the judge does not.
    let short = "the count line names 1872 legal and 80 hostile runs, the lines 1871 and 80";
    let unnamed = "the situations line counts 3440 of attach-deferred, 3437 runs reach it";
    let (mut sweep, mut case) = (swept.clone(), own.clone());
    moved(&mut sweep, &mut case, "fleet: scenario stall root 3 ");
    let member_moved = vec![
        Text::from(short),
        Text::from(unnamed),
        misplaced(DIGEST_CASE, 1, SWEEP),
    ];
    assert_eq!(judged_cases(row, &sweep, &case), Ok(member_moved.clone()));

    // A third test, which the case hands to the judge beside the two the recorded row lists, prints a
    // count line and a situations line that contradict the run lines and a digest row of another
    // value, while the sweep and the digest case hold every line of theirs, the digests line among
    // them: the judge takes none of the three as a count line, a situations line or a digest row of
    // the run, and counts each among the lines in another test's output.
    let third = [
        "fleet: scenarios: 1 legal runs passed and 0 hostile runs ended in their required outcome on roots 1 to 1, each replayed to an equal report".to_owned(),
        "fleet: situations reached: veto 1".to_owned(),
        format!("{unlabelled}pass; digest {}", "6b".repeat(32)),
    ]
    .map(Text::from);
    let names = [SWEEP, DIGEST_CASE, "fleet::another"].map(Text::from);
    let another = vec![
        misplaced("fleet::another", 2, SWEEP),
        misplaced("fleet::another", 1, DIGEST_CASE),
    ];
    let printed = [
        (&names[0], &swept[..]),
        (&names[1], &own[..]),
        (&names[2], &third[..]),
    ];
    assert_eq!(judge_fleet_scenarios(row, &printed), Ok(another.clone()));

    // The judge reads a test's lines by the test's name, in whatever order the tests stand.
    let turned = [
        (&names[2], &third[..]),
        (&names[1], &own[..]),
        (&names[0], &swept[..]),
    ];
    assert_eq!(judge_fleet_scenarios(row, &turned), Ok(another));
    let turned = [(&names[1], &case[..]), (&names[0], &sweep[..])];
    assert_eq!(judge_fleet_scenarios(row, &turned), Ok(member_moved));
    let turned = [(&names[1], &own[..]), (&names[0], &swept[..])];
    assert_eq!(judge_fleet_scenarios(row, &turned), Ok(Vec::new()));

    // The digests line stands in the output of `fleet::another`, and beside it the `restarts-six` row
    // of the lane's own process, which the digest case then lacks. A digests line outside the sweep's
    // output starts no comparison of the digest rows, so the judge gives the reasons of the two lines
    // in another test's output and none of a row the lane's process did not report.
    let (mut sweep, mut case, mut other) = (swept.clone(), own.clone(), Vec::new());
    moved(&mut sweep, &mut other, closing);
    moved(&mut case, &mut other, unlabelled);
    let printed = [
        (&names[0], &sweep[..]),
        (&names[1], &case[..]),
        (&names[2], &other[..]),
    ];
    assert_eq!(
        judge_fleet_scenarios(row, &printed),
        Ok(vec![
            misplaced("fleet::another", 1, SWEEP),
            misplaced("fleet::another", 1, DIGEST_CASE),
        ])
    );

    // The sweep prints neither a count line nor a situations line, and the digest case prints the two
    // of `third`, which contradict the run lines. The judge takes neither from the digest case's
    // output: it gives the reason of the two lines in another test's output and none that rests on
    // what they count.
    let (mut sweep, mut case, mut dropped) = (swept.clone(), own.clone(), Vec::new());
    moved(&mut sweep, &mut dropped, "fleet: scenarios: ");
    moved(&mut sweep, &mut dropped, "fleet: situations reached: ");
    case.extend_from_slice(&third[..2]);
    assert_eq!(
        judged_cases(row, &sweep, &case),
        Ok(vec![misplaced(DIGEST_CASE, 2, SWEEP)])
    );

    // The digests line moves from the sweep's output into the digest case's, and the `restarts-six`
    // row of the lane's own process from the digest case's into the sweep's. A digests line in the
    // digest case's output starts no comparison of the digest rows either: the judge gives the
    // reason of each test that prints a line of the other and none of a row the lane's process did
    // not report, which a judge that took the digests line from either test of the row would add.
    let (mut sweep, mut case) = (swept.clone(), own.clone());
    moved(&mut sweep, &mut case, closing);
    moved(&mut case, &mut sweep, unlabelled);
    assert_eq!(
        judged_cases(row, &sweep, &case),
        Ok(vec![
            misplaced(SWEEP, 1, DIGEST_CASE),
            misplaced(DIGEST_CASE, 1, SWEEP),
        ])
    );
}

/// The recording holds two cases with no line at all: the whole row, which gives no reason, and the row
/// without its `judged` table, which is a fault. [`head_form`] hands each of the two the rows of the
/// digest case, so neither judges a run that printed nothing. These assertions hold the
/// judge to both recorded results on two tests that printed no line, and on no test.
#[test]
fn the_two_recorded_cases_without_a_line_give_their_results_where_nothing_is_printed() {
    let absent = "the judge cannot read `judged` of the row: it is absent";
    let results: [(&str, Judged); 2] = [
        ("no line", Ok(Vec::new())),
        (
            "a row without its judged table and no line",
            Err(Error::Fault(Text::from(absent))),
        ),
    ];
    for (name, result) in results {
        let entry = judge_row(name);
        assert!(lines_of(entry).is_empty(), "{name}");
        let (row, swept, own) = head_form(&edited_row(entry), &[]);
        assert!(swept.is_empty(), "{name}");
        assert_eq!(own.len(), 123, "{name}");
        assert_eq!(judged_cases(&row, &[], &[]), result, "{name}");
        assert_eq!(judge_fleet_scenarios(&row, &[]), result, "{name}");
    }
    assert_eq!(script_reasons("no line"), Vec::<Text>::new());
}

/// `corrupted` is `lines` with the first `old` of the one line that holds `at` replaced by `new`. The
/// line holds its names in brackets ahead of its identity.
fn corrupted(lines: &[Text], at: &str, old: &str, new: &str) -> Vec<Text> {
    let holds = |line: &Text, part: &str| line.to_str().is_some_and(|line| line.contains(part));
    let places = lines.iter().filter(|line| holds(line, at)).count();
    assert_eq!(places, 1, "one line holds {at}");
    let changed = |line: &Text| {
        let line = line.to_str().expect("a line of scalar values");
        assert!(line.contains("]; identity "), "{line}");
        assert!(line.contains(old), "{line}");
        Text::from(line.replacen(old, new, 1))
    };
    let each = lines.iter().map(|line| match holds(line, at) {
        true => changed(line),
        false => line.clone(),
    });
    each.collect()
}

/// Two recorded faults on a run line that holds its names. The recording's run lines hold no name, and
/// [`head_form`] gives none to a line that counts more than nine situations reached or that stands
/// behind other text, so in the recorded cases of those two faults the line lacks its brackets as
/// well. These controls start from the passing run in the head's form and make the one change. A count
/// of reached situations of ten digits puts the line outside the run line's form, where nine digits
/// leave a run line that miscounts. The text `x ` ahead of a whole run line leaves no scenario line,
/// so the judge counts neither a run nor a line outside the form.
#[test]
fn a_ten_digit_count_and_a_run_line_behind_other_text_are_refused_with_their_names_in_place() {
    let row = &*ROW;
    let (swept, own) = passing_cases();
    let (at, counted) = (" stall root 3 ", "; situations 3 of 3 [");
    let short = "the count line names 1872 legal and 80 hostile runs, the lines 1871 and 80";
    let unnamed = "the situations line counts 3440 of attach-deferred, 3437 runs reach it";

    let ten = corrupted(&swept, at, counted, "; situations 1234567890 of 3 [");
    let outside = "1 scenario lines are outside the run line's form";
    assert_eq!(
        judged_cases(row, &ten, &own),
        Ok([outside, short, unnamed].map(Text::from).to_vec())
    );
    assert_eq!(
        judged_cases(row, &ten, &own),
        expected("a run line with a situations count of ten digits")
    );
    let nine = corrupted(&swept, at, counted, "; situations 123456789 of 3 [");
    assert_eq!(
        judged_cases(row, &nine, &own),
        Ok([
            "stall root 3 counts 123456789 situations reached and names 3",
            "stall root 3 reached 123456789 of 3 situations",
        ]
        .map(Text::from)
        .to_vec())
    );

    let behind = corrupted(&swept, at, "fleet: scenario ", "x fleet: scenario ");
    assert_eq!(
        judged_cases(row, &behind, &own),
        Ok([short, unnamed].map(Text::from).to_vec())
    );
    assert_eq!(
        judged_cases(row, &behind, &own),
        expected("a run line behind other text")
    );
}
