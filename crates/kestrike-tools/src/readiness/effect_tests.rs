//! The tests check stated effects, routes and live rungs against the values that
//! `effect_recorded.json` records.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::{
    BLANK, Effect, HEADER, HEADER_ROW, HEADER_ROWS, INLINE, MARKUP, MILD_ROW, ODD, OTHER, RISKY,
    UNCLOSED, UNSTATED_NEED, folded, holds_name, live_rungs, plain, plainly, read_lines, readings,
    routed, shown, stated_effect, unlived, unmarked,
};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Integer, Object, Value};
use crate::readiness::documents_support::{self, admitted, document, text, text_of};
use crate::readiness::{README, RUNBOOKS, lines, unescape};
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

const RAISED: [&str; 3] = ["ValueError", "KeyError", "TypeError"];

fn raised(recorded: &Value) -> bool {
    let Value::Object(named) = recorded else {
        return false;
    };
    named.len() == 1 && text_of(named.get("raises")).is_some_and(|class| RAISED.contains(&class))
}

/// `holds` accepts `Ok` when its value equals `recorded`, and `Err` only of [`Kind::Fault`] when
/// [`raised`] accepts `recorded`.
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
        "markup" => Ok(text(&unmarked(input))),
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

fn arrangement(name: &str) -> &'static Object {
    let mut found = listed_in("arrangements")
        .iter()
        .map(object)
        .filter(|arrangement| texted(member(arrangement, "name")) == name);
    let first = found
        .next()
        .unwrap_or_else(|| panic!("the arrangement {name} is recorded"));
    assert!(
        found.next().is_none(),
        "the arrangement {name} is recorded once"
    );
    first
}

fn unique(arrangements: &[Value]) -> usize {
    let names: BTreeSet<&str> = arrangements
        .iter()
        .map(|arrangement| texted(member(object(arrangement), "name")))
        .collect();
    assert_eq!(
        names.len(),
        arrangements.len(),
        "each arrangement's name is its own"
    );
    names.len()
}

const CARRIED: [&str; 6] = [
    "test_a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate",
    "test_a_runbook_with_an_irreversible_or_high_blast_radius_step_needs_a_live_rung",
    "test_a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line",
    "test_every_committed_runbook_states_its_effect_in_the_header_table_under_its_title",
    "test_a_procedure_a_paging_row_reaches_through_its_guide_needs_a_live_rung",
    "test_the_committed_guides_route_each_paging_alarm_to_the_procedures_its_decision_row_links",
];

fn each_carried(records: &[Value]) -> usize {
    for record in records.iter().map(object) {
        let case = texted(member(record, "case"));
        assert!(CARRIED.contains(&case), "{case} is a carried case");
        assert!(counted(member(record, "calls")).is_some(), "{record:?}");
    }
    records.len()
}

fn counted(count: &Value) -> Option<usize> {
    match count {
        Value::Integer(count) => count.to_string().parse().ok().filter(|&count| count > 0),
        _ => None,
    }
}

/// `carried` checks each recorded arrangement whose case is `case` and returns the count of those
/// arrangements with the sum of their `calls` members, each a positive integer.
fn carried(case: &str) -> (usize, usize) {
    assert!(CARRIED.contains(&case), "{case} is a carried case");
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
    let made = calls.iter().fold(0_usize, |made, call| {
        counted(member(call, "calls"))
            .and_then(|count| made.checked_add(count))
            .unwrap_or_else(|| panic!("{case} holds positive counts that sum within usize"))
    });
    (calls.len(), made)
}

#[test]
fn each_carried_record_names_a_carried_case_and_a_positive_count() {
    assert_eq!(each_carried(listed_in("carried")), 427);
    let known = listed_in("carried")[0].clone();
    let altered = |name: &str, value: Value| {
        let mut record = object(&known).clone();
        record.insert(Text::from(name), value);
        let mut records = listed_in("carried").to_vec();
        records.push(Value::Object(record));
        std::panic::catch_unwind(|| each_carried(&records)).is_err()
    };
    assert!(!altered("calls", Value::Integer(1_u64.into())));
    assert!(altered("case", text("test_another_case")));
    assert!(altered("calls", Value::Integer(0_u64.into())));
    assert!(altered("calls", Value::Null));
}

#[test]
fn a_count_of_calls_is_a_positive_integer() {
    let count = |negative, digits| Integer::from_digits(negative, digits).map(Value::Integer);
    assert_eq!(count(false, "6").as_ref().and_then(counted), Some(6));
    assert_eq!(count(false, "0").as_ref().and_then(counted), None);
    assert_eq!(count(true, "1").as_ref().and_then(counted), None);
    let large = count(false, "340282366920938463463374607431768211456");
    assert!(large.is_some());
    assert_eq!(large.as_ref().and_then(counted), None);
    assert_eq!(counted(&text("6")), None);
}

#[test]
fn a_recorded_fault_is_one_member_that_names_an_exception() {
    let named = |members: &[(&str, &str)]| {
        keyed(
            members
                .iter()
                .map(|(key, value)| (Text::from(*key), text(value))),
        )
    };
    for class in RAISED {
        assert!(raised(&named(&[("raises", class)])), "{class}");
    }
    assert!(!raised(&named(&[("raises", "paging alarm a asks of it")])));
    assert!(!raised(&named(&[("raises", "KeyError"), ("P", "x")])));
    assert_eq!(
        sorted(&named(&[("raises", "x"), ("P", "y")])),
        named(&[("P", "y"), ("raises", "x")])
    );
    let fault = Err(Refusal::fault(Text::from("a fault")));
    let refused = std::panic::catch_unwind(|| {
        holds(fault, &named(&[("raises", "a reason")]), "a need");
    });
    assert!(refused.is_err());
}

#[test]
fn the_values_are_recorded_under_python_3_9_25() {
    let head = object(member(&RECORDED, "recorded"));
    assert_eq!(texted(member(head, "python")), "3.9.25");
}

#[test]
fn each_form_compiles() {
    for form in [
        &HEADER_ROW,
        &MILD_ROW,
        &RISKY,
        &INLINE,
        &MARKUP,
        &UNCLOSED,
        &OTHER,
        &ODD,
    ] {
        assert!(!form.as_str().is_empty());
    }
}

#[test]
fn each_row_gives_the_script_s_recorded_result() {
    let rows = documents_support::rows(&RECORDED);
    assert_eq!(rows.len(), 243);
    for row in rows {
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
    assert_eq!(documents_support::pairs_hold(&rows), 101);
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
    assert_eq!(unique(listed_in("arrangements")), 45);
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

#[test]
fn a_copied_arrangement_name_is_refused() {
    let mut copied = listed_in("arrangements").to_vec();
    let numbered = Value::Object(arrangement(NUMBERED).clone());
    copied[0] = numbered;
    assert_eq!(copied.len(), 45);
    assert!(std::panic::catch_unwind(|| unique(&copied)).is_err());
}

fn numbered(recorded: &Value) -> bool {
    let mut need = Object::new();
    need.insert(Text::from("1"), text(UNSTATED_NEED));
    recorded == &Value::Object(need)
}

/// An entry whose `id` is a number is a fault of [`live_rungs`], whose needs are keyed by text, where
/// the recorded result keys the entry's need by that number.
#[test]
fn an_entry_whose_id_is_no_text_is_a_fault() {
    let arrangement = arrangement(NUMBERED);
    let recorded = member(arrangement, "result");
    assert!(numbered(recorded), "{recorded:?}");
    assert!(!numbered(&Value::Null));
    let mut raised = Object::new();
    raised.insert(Text::from("raises"), Value::Null);
    assert!(!numbered(&Value::Object(raised)));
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
    assert_eq!(listed_in("index").len(), 33);
    let mut stated: BTreeMap<&str, Value> = BTreeMap::new();
    for entry in listed_in("index").iter().map(object) {
        let file = texted(member(entry, "file"));
        let found = stated_effect(document(file)).map(effect);
        holds(found.clone(), member(effects, file), file);
        assert_ne!(found, Ok(Value::Null), "{file} states its effect");
        stated.insert(file, found.unwrap_or(Value::Null));
    }
    assert_eq!(stated.len(), effects.len());
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for found in stated.values() {
        *counts.entry(texted(found)).or_default() += 1;
    }
    assert_eq!(array(member(committed, "unstated")), []);
    counts_hold(object(member(committed, "counts")), &counts);
    let mut emptied = counts.clone();
    emptied.clear();
    let empty = Object::new();
    assert!(std::panic::catch_unwind(|| counts_hold(&empty, &counts)).is_err());
    assert!(
        std::panic::catch_unwind(|| counts_hold(object(member(committed, "counts")), &emptied))
            .is_err()
    );
}

/// `counts_hold` panics unless `recorded` holds the three members `mild`, `risky` and `marked` alone,
/// each an integer equal to its entry in `counts`, or to zero where `counts` holds no entry for it.
fn counts_hold(recorded: &Object, counts: &BTreeMap<&str, usize>) {
    const EFFECTS: [&str; 3] = ["mild", "risky", "marked"];
    assert_eq!(recorded.len(), EFFECTS.len(), "{recorded:?}");
    for name in EFFECTS {
        let expected = match member(recorded, name) {
            Value::Integer(count) => count.to_string(),
            other => panic!("{other:?} is a count"),
        };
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
    assert_eq!(listed_in("catalog").len(), 63);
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
    let alarms: BTreeSet<&Text> = pairs.iter().map(|(alarm, _)| alarm).collect();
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
fn an_empty_name_is_held_ahead_of_leading_dots_and_a_blank_alone() {
    assert!(!holds_name(".x", ""));
    assert!(holds_name(". x", ""));
    assert!(holds_name(",x", ""));
}

#[test]
fn the_removal_by_line_gives_the_whole_form_s_result() {
    const PARTS: [&str; 12] = [
        "<!--", "-->", "<", ">", "-", "x", "*", "_", "~", "`", "\r", "\n",
    ];
    let mut texts = vec![String::new()];
    let mut from = 0;
    for _ in 0..5 {
        let upto = texts.len();
        for at in from..upto {
            for part in PARTS {
                texts.push(format!("{}{part}", texts[at]));
            }
        }
        from = upto;
    }
    for text in &texts {
        assert_eq!(unmarked(text), MARKUP.replace_all(text, ""), "{text:?}");
    }
}

#[test]
fn a_megabyte_line_of_comment_openers_left_open_loses_each_as_a_tag() {
    let line = "<!--x>".repeat((1 << 20) / 6);
    assert_eq!(unmarked(&line), "");
    assert_eq!(unmarked(&format!("a<!-- -->b{line}c")), "abc");
}

#[test]
fn each_decoding_function_returns_the_fault_of_unescape() {
    let long = format!("e&#{};", "0".repeat(4301));
    let fault = unescape(&long).err();
    assert!(fault.is_some());
    assert_eq!(stated_effect(&long).err(), fault);
    assert_eq!(plainly(&long, &lines(&long)).err(), fault);
    assert_eq!(plain(&long).err(), fault);
    assert_eq!(shown(&long).err(), fault);
    assert_eq!(readings(&long).err(), fault);
    assert_eq!(read_lines(&long).err(), fault);
    let alarm = Text::from("volume-impaired");
    assert_eq!(routed(&long, &alarm, &files()).err(), fault);
    let risky = arrangement("a risky guide whose text holds a long reference");
    let found = arranged("live_rungs", object(member(risky, "arrangement")));
    assert_eq!(found.err(), fault);
    let unnamed = arrangement("a text no entry names holds a long reference");
    let found = arranged("live_rungs", object(member(unnamed, "arrangement")));
    assert_eq!(found.err(), fault);
    let split = format!("a&#{}65*0;", "0".repeat(4298));
    assert!(super::decoded(&split, false).is_ok());
    let joined = unescape(&split.replace('*', "")).err();
    assert!(joined.is_some());
    assert_eq!(readings(&split).err(), joined);
    let shortened = format!("&#{}. <a id=\"x\"></a>", "0".repeat(4301));
    assert_eq!(read_lines(&shortened).err(), unescape(&shortened).err());
    let wide = |opener: &str| {
        format!(
            "| `volume-impaired` | page | x | {opener}x hold-device.md &#{}65`{}. <a id=\"x\"></a>` ;\n",
            "0".repeat(4298),
            "0".repeat(9)
        )
    };
    let (_, _, plain) = read_lines(&wide("[")).unwrap_or_else(|why| panic!("{why}"));
    assert!(plain);
    let whole = unescape(&format!("&#{}. ", "0".repeat(4309))).err();
    assert!(whole.is_some());
    assert_eq!(routed(&wide("["), &alarm, &files()).err(), whole);
    let held = routed(&wide("("), &alarm, &files());
    assert_eq!(held, Ok(BTreeSet::from([files()[0].clone()])));
}

#[test]
fn a_lone_surrogate_in_a_name_reaches_nothing_and_in_an_alarm_every_file() {
    let marred = |text: &str| {
        Text::from_code_points(text.chars().map(u32::from).chain([0xd800]))
            .unwrap_or_else(|| panic!("{text} takes a surrogate"))
    };
    let guide = "| volume-impaired | hold-device.md , |\n";
    let clean = Text::from(format!("{RUNBOOKS}hold-device.md"));
    let files = [clean.clone(), marred(RUNBOOKS)];
    let reached = routed(guide, &Text::from("volume-impaired"), &files);
    assert_eq!(reached, Ok(BTreeSet::from([clean])));
    let every = routed(guide, &marred("volume-impaired"), &files);
    assert_eq!(every, Ok(files.iter().cloned().collect()));
}

#[test]
fn each_letter_s_class_matches_the_code_points_the_interpreter_folds_to_it() {
    let every: String = ('\0'..=char::MAX).collect();
    let folds = object(member(&RECORDED, "folds"));
    assert_eq!(folds.len(), 26);
    for letter in 'a'..='z' {
        let letter = letter.to_string();
        let recorded = member(folds, &letter);
        let class = crate::classes::compiled(&folded(&letter));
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

/// The page reads a closed anchor and a line end as written and the escape and the character reference
/// beside them decoded. An anchor whose `id` holds a percent escape or a backslash, or whose tag holds
/// a tab, shows nothing, and a lone carriage return ends a line, so the words of a risky class join
/// over both where a backslash or a character reference stands in the name behind them. Each text
/// stands behind the mild header of the row `the mild header over plain text` and reads risky, and the
/// entry of that runbook then needs a live rung, as the carried row of the quoted paragraph records.
/// The last text holds its anchor in capitals and reads marked.
#[test]
fn the_words_of_a_risky_class_join_over_an_anchor_and_a_line_end_as_written() {
    let rows = documents_support::rows(&RECORDED);
    let mild = rows
        .iter()
        .find(|row| row.used == "stated_effect" && row.name == "the mild header over plain text")
        .expect("the mild header is recorded")
        .input;
    assert_eq!(stated_effect(mild).expect("it reads"), Some(Effect::Mild));
    let quoted = format!("{mild}\n> Step 1: Effect is HIGH\n> BLAST RADIUS.\n");
    let carried = listed_in("carried")
        .iter()
        .map(object)
        .find(|record| {
            texted(member(record, "use")) == "live_rungs"
                && object(member(object(member(record, "arrangement")), "texts"))
                    .iter()
                    .any(|(_, text)| texted(text) == quoted)
        })
        .expect("the quoted paragraph is carried");
    let arrangement = object(member(carried, "arrangement"));
    let entries = array(member(arrangement, "entries"));
    let alarms = object(member(arrangement, "alarms"));
    let (path, _) = object(member(arrangement, "texts"))
        .iter()
        .next()
        .expect("the arrangement holds one text");
    let mut bodies: Vec<String> = [
        "Step 1: Effect is HIGH\n<a id=\"step%221\"></a>BLAST\\-RADIUS.\n",
        "Step 1: Effect is HIGH\n<a\tid=\"step-1\"></a>BLAST\\-RADIUS.\n",
        "Step 1: Effect is HIGH\n<a id=\"\\\\\"></a>BLAST\\-RADIUS.\n",
        "Step 1: Effect is HIGH\n<a id=\"step%221\"></a>&#66;LAST RADIUS.\n",
    ]
    .iter()
    .map(|text| format!("{mild}\n{text}"))
    .collect();
    for ending in ["\r", "\r\n"] {
        bodies.push(
            format!("{mild}\n> Step 1: Effect is HIGH\n> BLAST\\-RADIUS.\n").replace('\n', ending),
        );
    }
    for body in bodies {
        assert_eq!(
            stated_effect(&body).expect("it reads"),
            Some(Effect::Risky),
            "{body:?}"
        );
        let texts = BTreeMap::from([(path.clone(), body.clone())]);
        let found = live_rungs(entries, &texts, Some(alarms)).map(needs);
        assert_eq!(
            &found.expect("the rungs read"),
            member(carried, "result"),
            "{body:?}"
        );
    }
    // The third reading settles a closed anchor as its pattern writes it, in lower case, where the
    // words' own pattern reads an anchor in any case. An anchor in capitals whose `id` holds a percent
    // escape therefore stays standing in that reading, its escape decodes to a character that closes
    // no anchor, and the words do not join: the text reads as a mild header over markup.
    let capitals =
        format!("{mild}\nStep 1: Effect is HIGH\n<A ID=\"step%221\"></A>BLAST\\-RADIUS.\n");
    assert_eq!(
        stated_effect(&capitals).expect("it reads"),
        Some(Effect::Marked)
    );
}

/// Behind the mild header of the row `the mild header over plain text`, a line whose two readings of
/// a code span differ in plain form reads marked: an anchor behind a span that leads its line, which
/// leads the line only with the span taken out, and two brackets that a span parts, which form a
/// link only with the span taken out. The script reads the second line mild; here it reads marked,
/// as it did with the span's two sides joined.
#[test]
fn a_line_whose_two_readings_differ_reads_marked_under_a_mild_header() {
    let rows = documents_support::rows(&RECORDED);
    let mild = rows
        .iter()
        .find(|row| row.used == "stated_effect" && row.name == "the mild header over plain text")
        .expect("the mild header is recorded")
        .input;
    for text in [
        "`IRRE`<a id=\"x\"></a>VERSIBLE\n",
        "Read [the note]`<dir>`[again] now.\n",
    ] {
        let found = stated_effect(&format!("{mild}\n{text}")).expect("it reads");
        assert_eq!(found, Some(Effect::Marked), "{text:?}");
    }
    let found = stated_effect(&format!("{mild}\nRead [the note] and `<dir>` now.\n"));
    assert_eq!(found.expect("it reads"), Some(Effect::Mild));
}

/// The mild header of the row `the mild header over plain text`, and a decision table that links one
/// procedure to `volume-impaired`. A mark of a figure above either table changes neither the effect nor the
/// route. A comment that resembles a mark, a mark with a word behind it and a mark between two rows stay what
/// any comment is: above the header the page states no effect, and elsewhere it reads marked, and each of them
/// gives back every file.
#[test]
fn a_mark_of_a_figure_above_a_table_changes_neither_the_effect_nor_a_route() {
    let rows = documents_support::rows(&RECORDED);
    let mild = rows
        .iter()
        .find(|row| row.used == "stated_effect" && row.name == "the mild header over plain text")
        .expect("the mild header is recorded")
        .input;
    let decision = "| Alarm | Procedure |\n| --- | --- |\n\
                    | `volume-impaired` | [Hold](hold-device.md) |\n| `other` | [Other](other.md) |\n";
    let header = "| Row | Content |\n";
    let page = format!("{mild}\n## Decision table\n\n{decision}");
    let all: BTreeSet<Text> = files().into_iter().collect();
    let hold = BTreeSet::from([files().swap_remove(0)]);
    let read = |page: &str| {
        let reached = routed(page, &Text::from("volume-impaired"), &files());
        (
            stated_effect(page).expect("it reads"),
            reached.expect("it reads"),
        )
    };
    let above = |table: &str, line: &str| page.replacen(table, &format!("{line}\n{table}"), 1);
    let plain = (Some(Effect::Mild), hold);
    assert_eq!(read(&page), plain);
    for mark in [
        "<!-- figures: bound -->",
        "<!-- figures: simulated host::a_case -->",
    ] {
        assert_eq!(read(&above(header, mark)), plain, "{mark}");
        assert_eq!(read(&above(decision, mark)), plain, "{mark}");
    }
    for other in [
        "<!-- figure: bound -->",
        "<!-- figures: measured -->",
        "<!-- figures: bound --> so",
    ] {
        assert_eq!(read(&above(header, other)), (None, all.clone()), "{other}");
        let marked = (Some(Effect::Marked), all.clone());
        assert_eq!(read(&above(decision, other)), marked, "{other}");
    }
    let mark = "<!-- figures: bound -->";
    let held = above("| Revision | x |", mark);
    assert_eq!(read(&held), (None, all.clone()));
    let held = above("| `other` |", mark);
    assert_eq!(read(&held), (Some(Effect::Marked), all));
}
