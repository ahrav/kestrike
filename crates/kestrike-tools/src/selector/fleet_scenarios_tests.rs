//! These tests check `judge_fleet_scenarios`, `closing_line` and `counts_of` against the rows of
//! `fleet_scenarios_recorded.json`. Its head names the commit, the interpreter's release, the machine, the
//! recorder's command and each file the recorder loaded with its blob. The document holds the row and its
//! passing lines once. Each judge row gives its lines whole under `given` or as edits of the passing lines
//! under `lines`, which an empty list leaves as they are, and may edit the row under `row`; it holds the
//! script's reasons or the class of the exception it raised.

use std::path::Path;
use std::sync::LazyLock;
use std::{fs, io};

use sha1::Sha1;

use super::{closing_line, counts_of, judge_fleet_scenarios};
use crate::json::{self, Integer, Object, Value};
use crate::red_green::tree::blob_id;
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

fn at_or_null<'a>(value: &'a Value, key: &str) -> &'a Value {
    if has(value, key) {
        at(value, key)
    } else {
        &Value::Null
    }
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

/// `piece` reads a string, or a list of strings and `[unit, times]` pairs joined in order.
fn piece(value: &Value) -> Text {
    match value {
        Value::String(text) => text.clone(),
        parts => {
            let mut joined = Text::new();
            for part in array(parts) {
                match part {
                    Value::String(text) => joined.push_text(text),
                    repeat => {
                        let [unit, Value::Integer(times)] = array(repeat) else {
                            panic!("a unit and a count, not {repeat:?}");
                        };
                        let times: usize =
                            times.to_string().parse().expect("a count fits in usize");
                        assert!(times <= 100_000, "a repeat of {times} units");
                        for _ in 0..times {
                            joined.push_text(text_of(unit));
                        }
                    }
                }
            }
            joined
        }
    }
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

/// `applied` returns `lines` with the edits of `ops` made in order.
fn applied(ops: &[Value], lines: &[Text]) -> Vec<Text> {
    let mut lines = lines.to_vec();
    for op in ops {
        let before = lines.clone();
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
            for line in lines.iter_mut().filter(|line| line.contains(&place)) {
                *line = if matches!(at_or_null(op, "all"), Value::Bool(true)) {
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
                .filter(|name| *name != unnamed)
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
    let entry = judge_row(name);
    judge_fleet_scenarios(&edited_row(entry), &lines_of(entry))
}

fn texts(values: &[Value]) -> Vec<Text> {
    values.iter().map(|value| text_of(value).clone()).collect()
}

fn script_reasons(name: &str) -> Vec<Text> {
    texts(array(at(at(judge_row(name), "script"), "reasons")))
}

fn stated(entry: &Value) -> Option<&Text> {
    has(entry, "stated").then(|| text_of(at(entry, "stated")))
}

fn holds(blocked: &[&str], sentence: &str, credited: &[&str]) {
    for name in blocked {
        let found = judged(name).unwrap_or_else(|fault| panic!("the row {name} faults: {fault}"));
        assert_eq!(found, script_reasons(name), "the row {name}");
        assert!(
            found
                .iter()
                .any(|reason| reason.contains(&Text::from(sentence))),
            "the row {name} gives no reason with {sentence:?}: {found:?}"
        );
    }
    for name in credited {
        assert_eq!(judged(name), Ok(Vec::new()), "the row {name}");
        assert!(
            script_reasons(name).is_empty(),
            "the script's reasons for the row {name}"
        );
    }
}

#[test]
fn each_recorded_row_gives_the_script_s_reasons() {
    let mut compared = 0;
    for entry in rows("judge_fleet_scenarios") {
        let name = text_of(at(entry, "name"))
            .to_str()
            .expect("a name of scalar values");
        if has(at(entry, "script"), "raised") {
            assert_eq!(
                stated(entry).map(Text::to_str),
                Some(Some("fault")),
                "the row {name}"
            );
        }
        if stated(entry).is_some() {
            continue;
        }
        assert_eq!(judged(name), Ok(script_reasons(name)), "the row {name}");
        compared += 1;
    }
    assert_eq!(rows("judge_fleet_scenarios").len(), 169);
    assert_eq!(compared, 169 - 3 - 23);
}

#[test]
fn the_tree_s_script_is_the_blob_the_rows_were_recorded_from() {
    let head = at(&RECORDED, "recorded");
    let loaded = object(at(head, "loaded"));
    let script = loaded
        .get("scripts/select-tests.py")
        .expect("the head names the script's blob");
    assert_eq!(
        *text_of(at(head, "commit")),
        "4798111d36066368b860132e8888a044171b79b2"
    );
    assert_eq!(*text_of(at(head, "python")), "3.9.25");
    assert_eq!(*text_of(at(head, "machine")), "aarch64");
    let paths: Vec<&Text> = loaded.iter().map(|(path, _)| path).collect();
    assert_eq!(
        paths,
        [
            "scripts/test-select-tests.py",
            "scripts/select-tests.py",
            "scripts/verify-receipts.py",
            "scripts/test-inventory.json",
            "scripts/rust-lane.sh",
            "scripts/test-registry.json",
            "verification/obligations.json",
        ]
        .map(Text::from)
        .iter()
        .collect::<Vec<_>>()
    );
    assert!(text_of(at(head, "command")).starts_with(&Text::from("python3 -I -B -c ")));
    let tree =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/select-tests.py"));
    let tree = match tree {
        Ok(bytes) => blob_id::<Sha1>(&bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => panic!("the script reads: {error}"),
    };
    assert_eq!(*text_of(script), tree.as_str());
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
        ],
        " is no legal scenario of the row",
        &[
            "a group whose scenarios are an object",
            "a group that names a number and null beside its scenario",
        ],
    );
    let found = judged("a table that lacks a scenario the lines run").expect("the row is judged");
    let each: Vec<Text> = (1..=16)
        .map(|root| Text::from(format!("stall root {root} is no legal scenario of the row")))
        .collect();
    assert_eq!(found, each);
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
            "a group whose situations are a string",
            "a group whose verdicts are a string",
            "a group whose situations are past nine digits",
            "a later group that names the scenario again",
            "a legal run that requires more than its group",
            "a legal run that judges and reaches short of its count",
            "a legal root with a leading zero and a verdict removed",
        ],
        " situations, the row ",
        &[
            "a group whose situations are a float",
            "a group whose situations are true",
            "a group with no scenario and no other member",
            "a legal root written with a leading zero",
        ],
    );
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
            "a hostile entry under another profile and without its situations",
            "a hostile run with a wrong credit and a wrong count",
            "an undeclared hostile run that reaches short of its count",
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
            "a hostile entry whose situations are a fraction",
            "a hostile entry whose situations are a string",
            "a hostile run that requires more than its entry",
            "a hostile entry whose situations differ and without its verdicts",
            "a hostile run with a wrong count and wrong names",
        ],
        " requires ",
        &[
            "a hostile entry whose situations are a float",
            "a hostile entry whose situations are true",
        ],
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
        &["a foreign run that fails a later verdict beside its credit"],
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
fn the_situations_line_sums_the_situations_the_run_lines_reached() {
    holds(
        &[
            "a situations line that disagrees with its lines",
            "a situations item with no count",
            "a situations item of ten digits",
            "an unreached situation",
            "a situations line with a count of more digits than an integer conversion takes",
            "five runs whose situations line counts their sum modulo 32 bits",
        ],
        "the situations line counts ",
        &[
            "a situations line with a reach moved between two names",
            "no situations line",
            "five runs whose situations sum past 32 bits",
        ],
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
    assert_eq!(rows("closing_line").len(), 9);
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
    assert_eq!(rows("counts_of").len(), 20);
}

#[test]
fn a_row_member_the_script_raises_on_is_a_fault_that_names_it() {
    let sentences = [
        (
            "a row that is a list",
            "the judge cannot read the row: it is of type list",
        ),
        (
            "a row without its judged table",
            "the judge cannot read `judged` of the row: it is absent",
        ),
        (
            "a row without its judged table and no line",
            "the judge cannot read `judged` of the row: it is absent",
        ),
        (
            "a row without its judged and hostile tables beside a hostile line",
            "the judge cannot read `judged` of the row: it is absent",
        ),
        (
            "a judged table that is a number",
            "the judge cannot read the row's `judged`: it is of type int",
        ),
        (
            "a judged table that is an object",
            "the judge cannot read the row's `judged`: it is of type dict",
        ),
        (
            "a judged table that is a list of strings",
            "the judge cannot read a group of `judged`: it is of type str",
        ),
        (
            "a group without its scenarios",
            "the judge cannot read `scenarios` of a group of `judged`: it is absent",
        ),
        (
            "a group whose scenarios are a number",
            "the judge cannot read the `scenarios` of a group: it is of type int",
        ),
        (
            "a group that names an object",
            "the judge cannot read a scenario of a group: it is of type dict",
        ),
        (
            "a group that names a list",
            "the judge cannot read a scenario of a group: it is of type list",
        ),
        (
            "a group without its verdicts",
            "the judge cannot read `verdicts` of a group of `judged`: it is absent",
        ),
        (
            "a group without its situations",
            "the judge cannot read `situations` of a group of `judged`: it is absent",
        ),
        (
            "a row without its hostile table, with a hostile line",
            "the judge cannot read `hostile` of the row: it is absent",
        ),
        (
            "a row without its hostile table, with a count line",
            "the judge cannot read `hostile` of the row: it is absent",
        ),
        (
            "a hostile table that is a list, with a hostile line",
            "the judge cannot read the row's `hostile`: it is of type list",
        ),
        (
            "a hostile table that is a number, with a count line",
            "the judge cannot read the row's `hostile`: it is of type int",
        ),
        (
            "a hostile entry that is a list",
            "the judge cannot read the hostile entry page-regressed: it is of type list",
        ),
        (
            "a hostile entry that is a string",
            "the judge cannot read the hostile entry page-regressed: it is of type str",
        ),
        (
            "a hostile entry without its profile",
            "the judge cannot read `profile` of the hostile entry page-regressed: it is absent",
        ),
        (
            "a hostile entry without its credit",
            "the judge cannot read `credit` of the hostile entry page-regressed: it is absent",
        ),
        (
            "a hostile entry without its situations",
            "the judge cannot read `situations` of the hostile entry page-regressed: it is absent",
        ),
        (
            "a hostile entry without its verdicts",
            "the judge cannot read `verdicts` of the hostile entry page-regressed: it is absent",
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
        assert!(has(at(entry, "script"), "raised"), "the row {name}");
        let (_, sentence) = sentences
            .iter()
            .find(|(row, _)| *row == name)
            .unwrap_or_else(|| panic!("a sentence for the row {name}"));
        assert_eq!(
            judged(name),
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
    let lines = lines_of(judge_row(name));
    let at = lines
        .iter()
        .position(|line| line.to_str().is_none())
        .expect("a line of a lone surrogate");
    let sentence = format!(
        "the judge cannot read line {}: it holds a lone surrogate",
        at + 1
    );
    assert_eq!(judged(name), Err(Error::Fault(Text::from(sentence))));
    let row = Value::Array(Vec::new());
    assert_eq!(
        judge_fleet_scenarios(&row, &lines),
        Err(Error::Fault(Text::from(format!(
            "the judge cannot read line {}: it holds a lone surrogate",
            at + 1
        ))))
    );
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
        "the situations line counts 5200, the lines reached 5197",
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
