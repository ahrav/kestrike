//! These tests check `judge_fleet_scenarios`, `closing_line` and `counts_of` against the rows of
//! `fleet_scenarios_recorded.json`. Its head names the commit, the interpreter's release, the machine, the
//! recorder's command and each file the recorder loaded with its blob. The document holds the row and its
//! passing lines once. Each judge row gives its lines whole under `given` or as edits of the passing lines
//! under `lines`, which an empty list leaves as they are, and may edit the row under `row`; it holds the
//! script's reasons or the class of the exception it raised.
//!
//! The recording predates the situation names and the digest rows, so the cases judge each row and
//! its lines, with their edits, as [`head_form`] writes them. A row whose result then differs from
//! the script's says how under `stated` and holds the library's result under `library`: its reasons,
//! or its fault's sentence.

use std::panic::AssertUnwindSafe;
use std::slice;
use std::sync::LazyLock;

use super::{closing_line, counts_of, judge_fleet_scenarios};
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

/// The most situations a count names: the recorded row's member expression holds a run line to nine.
const MOST_NAMED: usize = 9;

/// `head_form` writes a `fleet-scenarios` row of a recording and the lines of a run of it in the form
/// the head's rules read. The recording predates the situation names and the digest rows.
///
/// The recorded row holds one count of situations for a group and for a hostile entry. Each scenario
/// of a group of `judged` takes a group of its own with its group's other members, and each scenario of
/// either table takes as many names as its count: the names of the row's situations witness behind the
/// first, each given once in the tables' order, and the first name for every count left once those are
/// given. A run of the recorded row on 16 roots then requires each name behind the first 16 times and
/// the first name for the rest, which is what the recorded passing run's situations line counts.
///
/// The recorded lines hold the digests line and no digest row. Ahead of each digests line the rule
/// writes, with one value, the digest row of each scenario the row's members name and of the drawn
/// cycles on root 1: as the lane's own process prints it, and under the label of each of the two fresh
/// processes. Every other line stays as it is.
///
/// A case's edits stand in the recording's form, so the cases write the edited row and lines. A row
/// without a situations witness takes the one name `situation`. What the rule cannot name stays as it
/// is: a row or a table of another type, a group or an entry that is no object, and `situations` other
/// than a count of at most [`MOST_NAMED`]. A group whose `scenarios` are no list, or an empty one, stays
/// one group, and a row whose `members` are no list takes no digest row.
pub(crate) fn head_form(row: &Value, lines: &[Text]) -> (Value, Vec<Text>) {
    const WITNESS: &str = "^fleet: situations reached: ";
    const DIGESTS: &str = " scenario digests of root 1 reported alike by two fresh processes";
    let Value::Object(recorded) = row else {
        return (row.clone(), lines.to_vec());
    };
    let witness = match recorded.get("witnesses") {
        Some(Value::Array(witnesses)) => witnesses.iter().find_map(|witness| match witness {
            Value::String(witness) => witness.to_str()?.strip_prefix(WITNESS),
            _ => None,
        }),
        _ => None,
    };
    let mut names = witness
        .unwrap_or("situation")
        .split(", ")
        .map(|item| item.split(' ').next().expect("a split gives an item"));
    let first = names.next().expect("a split gives an item");
    let mut named = |holder: &Object| {
        let count = match holder.get("situations") {
            Some(Value::Integer(count)) => count.to_string().parse::<usize>().ok(),
            _ => None,
        };
        let mut own = holder.clone();
        if let Some(count) = count.filter(|count| *count <= MOST_NAMED) {
            let taken = (0..count).map(|_| Text::from(names.next().unwrap_or(first)));
            own.insert(
                "situations",
                Value::Array(taken.map(Value::String).collect()),
            );
        }
        own
    };
    let mut head = recorded.clone();
    if let Some(Value::Array(groups)) = recorded.get("judged") {
        let mut judged = Vec::new();
        for group in groups {
            match group {
                Value::Object(group) => match group.get("scenarios") {
                    Some(Value::Array(scenarios)) if !scenarios.is_empty() => {
                        for scenario in scenarios {
                            let mut own = named(group);
                            own.insert("scenarios", Value::Array(vec![scenario.clone()]));
                            judged.push(Value::Object(own));
                        }
                    }
                    _ => judged.push(Value::Object(named(group))),
                },
                other => judged.push(other.clone()),
            }
        }
        head.insert("judged", Value::Array(judged));
    }
    if let Some(Value::Object(entries)) = recorded.get("hostile") {
        let mut hostile = Object::new();
        for (name, entry) in entries.iter() {
            let entry = match entry {
                Value::Object(entry) => Value::Object(named(entry)),
                other => other.clone(),
            };
            hostile.insert(name.clone(), entry);
        }
        head.insert("hostile", Value::Object(hostile));
    }
    let mut scenarios: Vec<&str> = Vec::new();
    if let Some(Value::Array(members)) = recorded.get("members") {
        for member in members {
            let Value::String(member) = member else {
                continue;
            };
            let Some(member) = member.to_str() else {
                continue;
            };
            let scenario = member
                .rsplit_once(" root ")
                .map_or(member, |(name, _)| name);
            if !scenarios.contains(&scenario) {
                scenarios.push(scenario);
            }
        }
        scenarios.push("cycles");
    }
    let (closing, digest) = (Text::from(DIGESTS), "5a".repeat(32));
    let mut written = Vec::with_capacity(lines.len());
    for line in lines {
        if line.ends_with(&closing) {
            for label in ["", "process 1 ", "process 2 "] {
                written.extend(scenarios.iter().map(|scenario| {
                    Text::from(format!(
                        "fleet: {label}scenario-digest {scenario} root 1: pass; digest {digest}"
                    ))
                }));
            }
        }
        written.push(line.clone());
    }
    (Value::Object(head), written)
}

/// `head_inventory` is `inventory` with each `fleet-scenarios` row of its qualified lanes as
/// [`head_form`] writes it. An inventory, a qualified entry, a lane or a rows member of another type
/// stays as it is.
pub(crate) fn head_inventory(inventory: Value) -> Value {
    let mut top = match inventory {
        Value::Object(top) => top,
        other => return other,
    };
    let Some(Value::Object(lanes)) = top.get("qualified") else {
        return Value::Object(top);
    };
    let scenarios = Value::String(Text::from("fleet-scenarios"));
    let mut named = Object::new();
    for (name, lane) in lanes.iter() {
        let lane = match lane {
            Value::Object(lane) => match lane.get("rows") {
                Some(Value::Array(rows)) => {
                    let rows = rows.iter().map(|row| match row {
                        Value::Object(held) if held.get("id") == Some(&scenarios) => {
                            head_form(row, &[]).0
                        }
                        _ => row.clone(),
                    });
                    let mut lane = lane.clone();
                    lane.insert("rows", Value::Array(rows.collect()));
                    Value::Object(lane)
                }
                _ => Value::Object(lane.clone()),
            },
            other => other.clone(),
        };
        named.insert(name.clone(), lane);
    }
    top.insert("qualified", Value::Object(named));
    Value::Object(top)
}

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
    let (row, lines) = head_form(&edited_row(entry), &lines_of(entry));
    judge_fleet_scenarios(&row, &lines)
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

/// The `stated` word of a row that the situation names move: the library reads the names a scenario
/// requires and compares the situations line with the runs name by name, where the script reads one
/// count for a group and compares one sum.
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
    assert_eq!((compared, moved), (191 - 3 - 28 - 69, 69));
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
    let mut each: Vec<Text> = (1..=16)
        .map(|root| Text::from(format!("stall root {root} is no legal scenario of the row")))
        .collect();
    // No run requires the three situations of the unnamed scenario on its 16 roots.
    each.push(Text::from(
        "the situations line counts 3440 of attach-deferred, 3392 runs require it",
    ));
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
fn the_situations_line_counts_for_each_name_the_runs_that_require_it() {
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
            Text::from("the situations line counts 15 of veto, 16 runs require it"),
            Text::from("the situations line counts 17 of withdrawn, 16 runs require it"),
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
    assert_eq!(
        judge_fleet_scenarios(&Value::Array(Vec::new()), &lines),
        fault(419)
    );
    let ended = |line: &str, code: u32| {
        Text::from_code_points(line.chars().map(u32::from).chain([code])).expect("code points")
    };
    let count = "fleet: scenarios: 1 legal runs passed and 0 hostile runs ended in their required outcome on roots 1 to 1, ";
    let hostile = PASSING[548].to_str().expect("a line of scalar values");
    let row = &*ROW;
    let situations = "fleet: situations reached: veto 1";
    for second in [count, hostile, situations, "other"] {
        let lines = [Text::from("other \u{fffd}"), ended(second, 0xd800)];
        assert_eq!(judge_fleet_scenarios(row, &lines), fault(2), "{second}");
        let lines = [Text::from("other \u{fffd}"), ended(second, 0xfffd)];
        assert!(judge_fleet_scenarios(row, &lines).is_ok(), "{second}");
    }
    let lines = [Text::from("other"), ended(count, 0xfffd)];
    assert_eq!(
        judge_fleet_scenarios(row, &lines),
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
    for (row, lines, sentence) in &cases {
        let (found, bytes) = crate::heap::asked(|| judge_fleet_scenarios(row, lines));
        assert_eq!(found, Err(Error::Fault(Text::from(*sentence))));
        assert!(bytes < 4096, "{sentence}: {bytes} bytes");
    }
    let item = "s".repeat(1 << 22);
    let lines = [Text::from(format!("fleet: situations reached: {item} 1"))];
    let whole = &*ROW;
    let (found, bytes) = crate::heap::asked(|| judge_fleet_scenarios(whole, &lines));
    assert_eq!(
        found,
        Ok(vec![Text::from(format!(
            "the situations line counts 1 of {item}, 0 runs require it"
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
        "the situations line counts 3440 of attach-deferred, 3437 runs require it",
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
