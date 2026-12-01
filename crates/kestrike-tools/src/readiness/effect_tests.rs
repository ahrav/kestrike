//! The tests check stated effects, routes and live rungs against the values that
//! `effect_recorded.json` records.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::{
    BLANK, Effect, HEADER, HEADER_ROW, HEADER_ROWS, INLINE, MARKUP, MILD_ROW, ODD, OTHER, RISKY,
    folded, holds_name, live_rungs, plain, plainly, read_lines, readings, routed, shown,
    stated_effect, unlived,
};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::readiness::documents_support::{self, admitted, document, text, text_of};
use crate::readiness::{README, RUNBOOKS, lines};
use crate::text::Text;

const VALUES: &str = include_str!("effect_recorded.json");

static RECORDED: LazyLock<Object> =
    LazyLock::new(|| admitted(VALUES).unwrap_or_else(|why| panic!("{why}")));

fn member<'v>(object: &'v Object, name: &str) -> &'v Value {
    object
        .get(name)
        .unwrap_or_else(|| panic!("{object:?} holds {name}"))
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is an array"),
    }
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is an object"),
    }
}

fn texted(value: &Value) -> &str {
    text_of(Some(value)).unwrap_or_else(|| panic!("{value:?} is a text"))
}

fn content(value: &Value) -> &str {
    match value {
        Value::Object(named) => document(texted(member(named, "document"))),
        other => texted(other),
    }
}

fn raised(recorded: &Value) -> bool {
    matches!(recorded, Value::Object(named) if named.get("raises").is_some())
}

/// `holds` accepts `Ok` when its value equals `recorded`, and `Err` only of [`Kind::Fault`] when
/// `recorded` holds a `raises` key.
fn holds(found: Result<Value, Refusal>, recorded: &Value, what: &str) {
    match found {
        Ok(found) => assert_eq!(&found, recorded, "{what}"),
        Err(refusal) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{what}: {refusal}");
            assert!(
                raised(recorded),
                "{what}: {refusal} where {recorded:?} stands"
            );
        }
    }
}

fn effect(found: Option<Effect>) -> Value {
    match found {
        Some(Effect::Risky) => text("risky"),
        Some(Effect::Mild) => text("mild"),
        Some(Effect::Marked) => text("marked"),
        None => Value::Null,
    }
}

fn texts(items: impl IntoIterator<Item = impl AsRef<str>>) -> Value {
    Value::Array(items.into_iter().map(|item| text(item.as_ref())).collect())
}

fn files() -> Vec<Text> {
    ["hold-device.md", "other.md", "a a"]
        .map(|name| Text::from(format!("{RUNBOOKS}{name}")))
        .to_vec()
}

fn matched(found: bool) -> Result<Value, Refusal> {
    Ok(Value::Bool(found))
}

fn used(used: &str, input: &str) -> Result<Value, Refusal> {
    let alarm = |id: &str| Text::from(id);
    match used {
        "stated_effect" => stated_effect(input).map(effect),
        "plainly" => plainly(input, &lines(input)).map(Value::Bool),
        "header_row" => Ok(HEADER_ROW
            .captures(input)
            .map_or(Value::Null, |found| text(&found[1]))),
        "mild_row" => matched(MILD_ROW.is_match(input)),
        "risky" => matched(RISKY.is_match(input)),
        "inline" => Ok(text(&INLINE.replace_all(input, ""))),
        "markup" => Ok(text(&MARKUP.replace_all(input, ""))),
        "other" => matched(OTHER.is_match(input)),
        "odd" => matched(ODD.is_match(input)),
        "plain" => plain(input).map(|found| text(&found)),
        "shown" => shown(input).map(|found| text(&found)),
        "readings" => readings(input).map(texts),
        "read_lines" => read_lines(input).map(|(lines, read, plain)| {
            Value::Array(vec![
                texts(lines),
                Value::Array(read.into_iter().map(texts).collect()),
                Value::Bool(plain),
            ])
        }),
        "routed" => routed(input, &alarm("volume-impaired"), &files()).map(listed),
        "routed_spaced" => routed(input, &alarm("volume impaired"), &files()).map(listed),
        "routed_accented" => {
            let files = [Text::from("docs/runbooks/f\u{e4}ilover/x.md")];
            routed(input, &alarm("volume-impaired"), &files).map(listed)
        }
        "routed_short" => {
            routed(input, &alarm("volume-impaired"), &[Text::from("short")]).map(listed)
        }
        "unlived" => {
            let (name, status) = input.split_once('\t').unwrap_or((input, ""));
            Ok(Value::String(unlived(
                &Text::from(name),
                &Text::from(status),
            )))
        }
        other => panic!("a row of the effect has no use {other}"),
    }
}

fn listed(files: impl IntoIterator<Item = Text>) -> Value {
    Value::Array(files.into_iter().map(Value::String).collect())
}

fn keyed(members: impl IntoIterator<Item = (Text, Value)>) -> Value {
    let mut found = Object::new();
    for (key, value) in members {
        found.insert(key, value);
    }
    Value::Object(found)
}

fn needs(found: BTreeMap<Text, Text>) -> Value {
    keyed(
        found
            .into_iter()
            .map(|(id, need)| (id, Value::String(need))),
    )
}

/// `sorted` orders the members of a recorded needs object by id, the order in which [`needs`] writes
/// them.
fn sorted(recorded: &Value) -> Value {
    match recorded {
        Value::Object(found) if !raised(recorded) => {
            let mut members: Vec<(Text, Value)> = found.iter().cloned().collect();
            members.sort_by(|one, other| one.0.cmp(&other.0));
            keyed(members)
        }
        other => other.clone(),
    }
}

fn arranged(used: &str, arrangement: &Object) -> Result<Value, Refusal> {
    match used {
        "stated_effect" => stated_effect(content(member(arrangement, "content"))).map(effect),
        "routed" => {
            let files: Vec<Text> = array(member(arrangement, "files"))
                .iter()
                .map(|file| Text::from(texted(file)))
                .collect();
            let alarm = Text::from(texted(member(arrangement, "alarm")));
            routed(content(member(arrangement, "content")), &alarm, &files).map(listed)
        }
        "live_rungs" => {
            let texts: BTreeMap<Text, String> = object(member(arrangement, "texts"))
                .iter()
                .map(|(path, value)| (path.clone(), content(value).to_owned()))
                .collect();
            let alarms = match member(arrangement, "alarms") {
                Value::Null => None,
                other => Some(object(other)),
            };
            live_rungs(array(member(arrangement, "entries")), &texts, alarms).map(needs)
        }
        other => panic!("an arrangement has no use {other}"),
    }
}

fn listed_in(name: &str) -> &'static [Value] {
    array(member(&RECORDED, name))
}

/// `carried` checks each recorded arrangement whose case is `case` and returns the count of those
/// arrangements with the sum of their `calls` members.
fn carried(case: &str) -> (usize, usize) {
    let calls: Vec<&Object> = listed_in("carried")
        .iter()
        .map(object)
        .filter(|call| texted(member(call, "case")) == case)
        .collect();
    for call in &calls {
        let used = texted(member(call, "use"));
        let found = arranged(used, object(member(call, "arrangement")));
        holds(
            found,
            &sorted(member(call, "result")),
            &format!("{case}: {call:?}"),
        );
    }
    let made = calls
        .iter()
        .map(|call| match member(call, "calls") {
            Value::Integer(count) => count.to_string().parse::<usize>().unwrap_or_default(),
            other => panic!("{other:?} is a count"),
        })
        .sum();
    (calls.len(), made)
}

#[test]
fn the_values_are_recorded_at_the_documents_commit() {
    let head = object(member(&RECORDED, "recorded"));
    assert_eq!(
        texted(member(head, "commit")),
        documents_support::head("commit")
    );
    assert_eq!(
        texted(member(head, "script")),
        documents_support::head("script")
    );
    assert_eq!(texted(member(head, "python")), "3.9.25");
}

#[test]
fn each_row_gives_the_script_s_recorded_result() {
    for row in documents_support::rows(&RECORDED) {
        holds(
            used(row.used, row.input),
            row.result,
            &format!("{}: {:?}", row.name, row.input),
        );
    }
}

#[test]
fn each_paired_row_differs_from_its_pair_in_one_character() {
    let rows = documents_support::rows(&RECORDED);
    assert_eq!(documents_support::pairs_hold(&rows), 81);
}

#[test]
fn each_form_and_function_has_rows() {
    for pattern in [
        "STATED",
        "PLAINLY",
        "RISKY",
        "HEADER_ROW",
        "MILD_ROW",
        "INLINE",
        "MARKUP",
        "OTHER",
        "ODD",
        "PLAIN",
        "SHOWN",
        "READINGS",
        "READ_LINES",
        "ROUTED",
        "UNLIVED",
    ] {
        let count = listed_in("rows")
            .iter()
            .filter(|row| text_of(object(row).get("pattern")) == Some(pattern))
            .count();
        assert!(count >= 2, "{pattern} has {count} rows");
    }
}

const NUMBERED: &str = "an entry whose id is a number";

#[test]
fn each_arrangement_gives_the_script_s_recorded_result() {
    for arrangement in listed_in("arrangements").iter().map(object) {
        let name = texted(member(arrangement, "name"));
        if name == NUMBERED {
            continue;
        }
        let found = arranged(
            texted(member(arrangement, "use")),
            object(member(arrangement, "arrangement")),
        );
        holds(found, &sorted(member(arrangement, "result")), name);
    }
}

/// An entry whose `id` is a number is a fault of [`live_rungs`], whose needs are keyed by text, where
/// the recorded result keys the entry's need by that number.
#[test]
fn an_entry_whose_id_is_no_text_is_a_fault() {
    let arrangement = listed_in("arrangements")
        .iter()
        .map(object)
        .find(|arrangement| texted(member(arrangement, "name")) == NUMBERED)
        .unwrap_or_else(|| panic!("the arrangement {NUMBERED} is recorded"));
    let recorded = member(arrangement, "result");
    assert!(!raised(recorded), "{recorded:?}");
    let found = arranged("live_rungs", object(member(arrangement, "arrangement")));
    assert_eq!(found.map_err(|refusal| refusal.kind()), Err(Kind::Fault));
}

#[test]
fn a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate() {
    let case = "test_a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate";
    assert_eq!(carried(case), (2, 6));
}

#[test]
fn a_runbook_with_an_irreversible_or_high_blast_radius_step_needs_a_live_rung() {
    let case = "test_a_runbook_with_an_irreversible_or_high_blast_radius_step_needs_a_live_rung";
    assert_eq!(carried(case), (3, 5));
}

#[test]
fn a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line() {
    let case = "test_a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line";
    assert_eq!(carried(case), (278, 514));
}

#[test]
fn a_procedure_a_paging_row_reaches_through_its_guide_needs_a_live_rung() {
    let case = "test_a_procedure_a_paging_row_reaches_through_its_guide_needs_a_live_rung";
    assert_eq!(carried(case), (104, 123));
}

#[test]
fn the_header_rows_the_check_reads_are_the_rows_of_the_readmes_header_contract() {
    let readme = document(README);
    let at = readme
        .find(HEADER[0])
        .unwrap_or_else(|| panic!("the README holds {}", HEADER[0]));
    let table: Vec<&str> = readme[at..]
        .split("\n\n")
        .next()
        .unwrap_or_default()
        .lines()
        .collect();
    assert_eq!(table[..2], HEADER);
    let names: Vec<&str> = table[2..]
        .iter()
        .map(|line| line.split('|').nth(1).unwrap_or_default().trim())
        .collect();
    assert_eq!(names, HEADER_ROWS);
}

#[test]
fn every_committed_runbook_states_its_effect_in_the_header_table_under_its_title() {
    let case = "test_every_committed_runbook_states_its_effect_in_the_header_table_under_its_title";
    assert_eq!(carried(case), (28, 33));
    let committed = object(member(&RECORDED, "committed"));
    let effects = object(member(committed, "effects"));
    let mut stated: BTreeMap<&str, Value> = BTreeMap::new();
    for entry in listed_in("index").iter().map(object) {
        let file = texted(member(entry, "file"));
        let found = stated_effect(document(file)).map(effect);
        holds(found.clone(), member(effects, file), file);
        assert_ne!(found, Ok(Value::Null), "{file} states its effect");
        stated.insert(file, found.unwrap_or(Value::Null));
    }
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for found in stated.values() {
        *counts.entry(texted(found)).or_default() += 1;
    }
    assert_eq!(array(member(committed, "unstated")), []);
    for (name, count) in object(member(committed, "counts")).iter() {
        let expected = match count {
            Value::Integer(count) => count.to_string(),
            other => panic!("{other:?} is a count"),
        };
        let name = name.to_str().unwrap_or_default();
        let found = counts.get(name).copied().unwrap_or_default();
        assert_eq!(found.to_string(), expected, "{name}");
    }
}

#[test]
fn the_committed_guides_route_each_paging_alarm_to_the_procedures_its_decision_row_links() {
    let case = "test_the_committed_guides_route_each_paging_alarm_to_the_procedures_its_decision_row_links";
    assert_eq!(carried(case), (12, 12));
    let entries: Vec<&Object> = listed_in("index").iter().map(object).collect();
    let by_id: BTreeMap<&str, &Object> = entries
        .iter()
        .map(|entry| (texted(member(entry, "id")), *entry))
        .collect();
    let files: Vec<Text> = entries
        .iter()
        .filter(|entry| texted(member(entry, "kind")) == "procedure")
        .map(|entry| Text::from(texted(member(entry, "file"))))
        .collect();
    let mut pairs = Vec::new();
    for row in listed_in("catalog").iter().map(object) {
        let guide = by_id[texted(member(row, "runbook"))];
        if texted(member(row, "severity")) != "page"
            || texted(member(guide, "kind")) != "investigation"
        {
            continue;
        }
        let alarm = Text::from(texted(member(row, "id")));
        let text = document(texted(member(guide, "file")));
        let reached = routed(text, &alarm, &files).unwrap_or_else(|why| panic!("{why}"));
        pairs.extend(reached.into_iter().map(|file| (alarm.clone(), file)));
    }
    pairs.sort();
    let committed = object(member(&RECORDED, "committed"));
    let recorded: Vec<(Text, Text)> = array(member(committed, "pairs"))
        .iter()
        .map(|pair| match array(pair) {
            [alarm, file] => (Text::from(texted(alarm)), Text::from(texted(file))),
            other => panic!("{other:?} is a pair"),
        })
        .collect();
    assert_eq!(pairs, recorded);
    let alarms: std::collections::BTreeSet<&Text> = pairs.iter().map(|(alarm, _)| alarm).collect();
    let counted = Value::Array(vec![
        Value::Integer(alarms.len().into()),
        Value::Integer(pairs.len().into()),
    ]);
    assert_eq!(&counted, member(committed, "routed"));
}

#[test]
fn a_name_of_one_dot_is_held_behind_a_long_run_of_dots_and_a_blank_alone() {
    let dots = ".".repeat(200_000);
    assert!(!holds_name(&format!("{dots}a"), "."));
    assert!(holds_name(&format!("{dots} "), "."));
}

#[test]
fn each_letter_s_class_matches_the_code_points_the_interpreter_folds_to_it() {
    let every: String = ('\0'..=char::MAX).collect();
    for (letter, recorded) in object(member(&RECORDED, "folds")).iter() {
        let letter = letter.to_str().unwrap_or_default();
        let class = crate::classes::compiled(&folded(letter));
        let found: Vec<Value> = class
            .find_iter(&every)
            .flat_map(|matched| matched.as_str().chars())
            .map(|character| Value::Integer(u64::from(u32::from(character)).into()))
            .collect();
        assert_eq!(&Value::Array(found), recorded, "{letter}");
    }
}

#[test]
fn the_blank_between_two_words_is_each_code_point_the_interpreter_reads_as_one() {
    let every: String = ('\0'..=char::MAX).collect();
    let found: Vec<Value> = crate::classes::compiled(BLANK)
        .find_iter(&every)
        .flat_map(|matched| matched.as_str().chars())
        .map(|character| Value::Integer(u64::from(u32::from(character)).into()))
        .collect();
    assert_eq!(&Value::Array(found), member(&RECORDED, "blanks"));
}
