use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::measurement_frame::FIXED;
use crate::measurement_frame::records_support::{Edit, build, committed, object as object_mut};
use crate::measurement_frame::test_support::{items, members};
use crate::python::repr;

const WARM: &str = CLASSES[0].0;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_policy.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn rows(name: &str) -> &'static [Value] {
    items(
        RECORDED
            .get(name)
            .unwrap_or_else(|| panic!("the recorded document holds {name}")),
    )
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn boolean(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        other => panic!("a boolean, not {other:?}"),
    }
}

fn apply(document: &mut Value, operations: &[Value], frame: &Value) {
    for operation in operations {
        let parts = items(operation);
        let path: Vec<&str> = items(&parts[1]).iter().map(string).collect();
        let Some((last, head)) = path.split_last() else {
            assert_eq!(string(&parts[0]), "set", "{operation:?}");
            *document = parts[2].clone();
            continue;
        };
        let mut target = &mut *document;
        for key in head {
            target = object_mut(target)
                .get_mut(key)
                .unwrap_or_else(|| panic!("the document holds {key} of {operation:?}"));
        }
        let target = object_mut(target);
        match string(&parts[0]) {
            "set" => target.insert(*last, parts[2].clone()),
            "pop" => {
                target.remove(last).expect("a popped key stands");
            }
            "last" => {
                let value = target.remove(last).expect("a moved key stands");
                target.insert(*last, value);
            }
            "remove" | "append" => {
                let Some(Value::Array(list)) = target.get_mut(last) else {
                    panic!("{last} is a list in {operation:?}");
                };
                if string(&parts[0]) == "append" {
                    list.push(parts[2].clone());
                } else {
                    let at = list.iter().position(|item| equal(item, &parts[2]));
                    list.remove(at.expect("a removed item stands"));
                }
            }
            "float" => {
                let Some(Value::Integer(integer)) = target.get(last) else {
                    panic!("{last} is an integer in {operation:?}");
                };
                let float = integer
                    .to_string()
                    .parse()
                    .expect("an integer reads as a float");
                target.insert(*last, Value::Float(float));
            }
            "unit" => {
                let field = members(
                    members(
                        members(frame)
                            .get("fields")
                            .expect("the frame holds fields"),
                    )
                    .get(last)
                    .unwrap_or_else(|| panic!("the frame holds {last}")),
                );
                let unit = field.get("unit").expect("the field holds a unit").clone();
                object_mut(target.get_mut(last).expect("the row stands")).insert("unit", unit);
            }
            other => panic!("no operation {other}"),
        }
    }
}

fn built(edits: &Value, relog: bool) -> Records {
    let edits = members(edits);
    let operations = |kind: &str| edits.get(kind).map_or(&[][..], items);
    let mut frame = committed().0.get(RecordKind::Frame).document().clone();
    apply(&mut frame, operations("frame"), &Value::Null);
    let frame = &frame;
    let editing =
        |kind: &'static str| move |document: &mut Value| apply(document, operations(kind), frame);
    let (frame, statistics, policy) = (editing("frame"), editing("statistics"), editing("policy"));
    build(Some(&frame), Some(&statistics), Some(&policy), relog).0
}

fn frame_unit(records: &Records, member: &str) -> String {
    let fields = members(
        members(records.get(RecordKind::Frame).document())
            .get("fields")
            .expect("the frame holds fields"),
    );
    let field = members(
        fields
            .get(member)
            .expect("the frame holds the member's field"),
    );
    repr(field.get("unit").expect("the field holds a unit"))
}

fn filled(sentence: &str, records: &Records) -> String {
    let mut sentence = sentence.to_owned();
    for kind in [RecordKind::Frame, RecordKind::Statistics] {
        let marker = format!("<pin {}>", kind.name());
        if sentence.contains(&marker) {
            let pinned = pin(records, kind).expect("the built record holds its version");
            sentence = sentence.replace(&marker, &repr(&pinned));
        }
    }
    for member in FAMILY {
        let marker = format!("<unit {member}>");
        if sentence.contains(&marker) {
            sentence = sentence.replace(&marker, &frame_unit(records, member));
        }
    }
    if sentence.contains("<fixed>") {
        let policy = records.get(RecordKind::Policy).document();
        let found = fixed(RecordKind::Policy, policy).expect("a checked policy gives its digest");
        sentence = sentence.replace("<fixed>", &found);
    }
    let pinned = FIXED[RecordKind::Policy as usize].1;
    let sentence = sentence.replace("<FIXED>", pinned);
    assert!(
        !sentence.contains('<'),
        "every marker is filled: {sentence}"
    );
    sentence
}

fn committed_records_pass() {
    check_policy(&committed().0).expect("the committed records pass");
}

fn refused(name: &str, records: &Records, recorded: &Value) {
    let refusal = check_policy(records).expect_err(name);
    assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
    assert_eq!(
        refusal.sentence().to_str(),
        Some(filled(string(recorded), records).as_str()),
        "{name}"
    );
}

fn refuses_alone(label: &str) {
    committed_records_pass();
    let mut seen = 0;
    for row in rows("refusals") {
        let row = items(row);
        if string(&row[0]) != label {
            continue;
        }
        seen += 1;
        let name = string(&row[1]);
        refused(name, &built(&row[2], boolean(&row[3])), &row[4]);
    }
    assert!(seen > 0, "the condition {label} has a recorded row");
}

macro_rules! conditions {
    ($($name:ident: $label:literal,)*) => {
        $(
            #[test]
            fn $name() {
                refuses_alone($label);
            }
        )*

        const LABELS: &[&str] = &[$($label),*];
    };
}

conditions! {
    a_policy_off_its_keys_record_name_or_version_refuses_alone: "keys",
    a_pin_off_the_committed_frame_or_statistics_refuses_alone: "pins",
    a_family_off_the_member_list_refuses_alone: "family",
    outcome_rows_off_the_family_order_refuse_alone: "outcome_keys",
    a_malformed_outcome_row_refuses_alone: "rows",
    a_unit_off_its_field_without_a_normalization_refuses_alone: "units",
    an_h_row_with_a_normalization_or_an_effect_refuses_alone: "h_row",
    h_off_r6_or_its_keys_refuses_alone: "r6",
    edge_thresholds_off_their_ceilings_refuse_alone: "edge",
    an_f_off_its_shape_refuses_alone: "f",
    an_h_boundary_off_its_outcome_row_refuses_alone: "h_boundary",
    an_f_boundary_off_its_outcome_row_refuses_alone: "f_boundary",
    readiness_inputs_off_their_keys_or_values_refuse_alone: "readiness",
    request_tail_thresholds_off_their_keys_or_values_refuse_alone: "tail",
    a_class_list_off_the_classes_refuses_alone: "class_list",
    cold_retained_hits_off_an_integer_zero_refuse_alone: "cold",
    budgets_off_their_class_and_member_order_refuse_alone: "budget_keys",
    budgets_neither_positive_nor_null_refuse_alone_and_are_listed: "budget_values",
    an_h_or_f_budget_refuses_alone: "h_f_budgets",
    a_cold_retained_hit_budget_refuses_alone: "cold_retained",
    a_cold_held_capacity_budget_refuses_alone: "cold_held",
    other_counting_tickets_refuse_alone: "counted_by",
    a_reservation_outside_the_open_unit_interval_refuses_alone: "reservation",
    a_malformed_campaign_authority_refuses_alone: "authority",
    a_change_of_fixed_content_refuses_alone: "fixed",
}

#[test]
fn the_recorded_document_names_each_condition_and_its_run() {
    assert_eq!(LABELS.len(), 25);
    let recorded = members(
        RECORDED
            .get("recorded")
            .expect("the document names its run"),
    );
    assert_eq!(recorded.get("python").map(string), Some("3.9.25"));
    assert_eq!(recorded.get("unicode").map(string), Some("13.0.0"));
    let mut names = Vec::new();
    for row in rows("refusals") {
        let row = items(row);
        assert!(
            LABELS.contains(&string(&row[0])),
            "{:?} is a condition",
            row[0]
        );
        assert!(
            !names.contains(&string(&row[1])),
            "{:?} is recorded once",
            row[1]
        );
        names.push(string(&row[1]));
    }
}

#[test]
fn of_two_neighbouring_conditions_that_fail_the_earlier_words_the_refusal() {
    let pairs: Vec<(&str, &str)> = rows("order")
        .iter()
        .map(|row| {
            let row = items(row);
            refused(string(&row[1]), &built(&row[2], false), &row[3]);
            (string(&row[0]), string(&row[1]))
        })
        .collect();
    let neighbours: Vec<(&str, &str)> = LABELS.windows(2).map(|pair| (pair[0], pair[1])).collect();
    assert_eq!(pairs, neighbours);
}

fn written_version(name: &str) -> String {
    let row = rows("refusals")
        .iter()
        .map(items)
        .find(|row| string(&row[1]) == name)
        .unwrap_or_else(|| panic!("{name} is recorded"));
    let sentence = filled(string(&row[4]), &built(&row[2], boolean(&row[3])));
    let (_, pinned) = sentence
        .split_once("than the committed one, {'version': ")
        .expect("the sentence writes the pin");
    let (version, rest) = pinned
        .split_once(", 'sha256': '")
        .expect("the pin writes its digest");
    let digest = rest.strip_suffix("'}").expect("the pin ends the sentence");
    assert!(
        digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "{digest}"
    );
    version.to_owned()
}

#[test]
fn a_pin_writes_a_float_version_and_a_null_version_as_python_does() {
    let float = written_version("a frame whose version is written as a float, beside a digest off");
    let whole = float.strip_suffix(".0").expect("the float ends in .0");
    assert!(
        !whole.is_empty() && whole.bytes().all(|b| b.is_ascii_digit()),
        "{float}"
    );
    assert_eq!(
        written_version("a frame whose version is null, without relog"),
        "None"
    );
}

#[test]
fn the_sentence_literals_write_the_vocabulary_as_python_does() {
    let tuple = |items: &[&str]| {
        let list = repr(&texts(items));
        format!("({})", &list[1..list.len() - 1])
    };
    assert_eq!(FAMILY_TEXT, tuple(&FAMILY));
    assert_eq!(READINESS_TEXT, tuple(&READINESS));
    assert_eq!(R6_TEXT, repr(&R6));
    assert_eq!(CLASSES_TEXT, repr(&texts(&classes().collect::<Vec<_>>())));
    let mut cold = Object::new();
    cold.insert(COLD, Value::Integer(Integer::from(0_u64)));
    assert_eq!(COLD_TEXT, repr(&Value::Object(cold)));
}

fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the policy holds {key}"))
}

fn null_keys(value: &Value) -> Vec<String> {
    members(value)
        .iter()
        .filter(|(_, value)| matches!(value, Value::Null))
        .map(|(key, _)| key.to_str().expect("a policy key is UTF-8").to_owned())
        .collect()
}

fn scored(class: &str, name: &str) -> bool {
    name != H && name != F && !(class == COLD && WARM_ONLY.contains(&name))
}

fn unscored_pairs(policy: &Object) -> usize {
    let budgets = members(member(policy, "budgets"));
    CLASSES
        .iter()
        .map(|(class, _)| {
            let rows = members(member(budgets, class));
            FAMILY
                .iter()
                .filter(|name| scored(class, name) && matches!(member(rows, name), Value::Null))
                .count()
        })
        .sum()
}

type Input = (Vec<String>, Value, String);

fn null_inputs(policy: &Object) -> Vec<Input> {
    let mut inputs = Vec::new();
    let mut add = |path: &[&str], value: Value, item: String| {
        let path = path.iter().map(|part| (*part).to_owned()).collect();
        inputs.push((path, value, item));
    };
    let f = members(member(policy, "f"));
    for key in ["percentile", "budget_ms"] {
        if matches!(member(f, key), Value::Null) {
            add(
                &["f", key],
                number(0.5),
                format!("F declares no accepted {key}"),
            );
        }
    }
    for key in null_keys(member(policy, "readiness")) {
        let item = format!("the policy declares no {key}");
        add(&["readiness", &key], number(1.5), item);
    }
    for name in null_keys(member(members(member(policy, "h")), "edge")) {
        let item = format!("H declares no edge threshold for {name}");
        add(&["h", "edge", &name], Value::String("p90_ms".into()), item);
    }
    for name in null_keys(member(policy, "request_tail_edge_ms")) {
        let item = format!("the request tail declares no edge threshold for {name}");
        add(&["request_tail_edge_ms", &name], number(2.0), item);
    }
    let classes = Value::Array(
        CLASSES
            .iter()
            .map(|(class, _)| Value::String((*class).into()))
            .collect(),
    );
    let authority = json::parse(r#"{"approver": "owner", "budget_usd": 100, "host_hours": 10}"#)
        .expect("the authority is JSON");
    for (key, value, item) in [
        (
            "class_list",
            classes,
            "the policy names no readiness-review class list",
        ),
        (
            "foreground_reservation",
            number(0.5),
            "the policy declares no foreground reservation for the calibration's worker slots",
        ),
        (
            "campaign_authority",
            authority,
            "the policy names no campaign authority, budget or host-hour limit",
        ),
    ] {
        if matches!(member(policy, key), Value::Null) {
            add(&[key], value, item.to_owned());
        }
    }
    let outcomes = members(member(policy, "outcomes"));
    for name in FAMILY.iter().filter(|name| **name != H) {
        for key in null_keys(member(outcomes, name)) {
            let value = if key == "smallest_effect" {
                number(1.0)
            } else {
                Value::String("given".into())
            };
            let item = format!("{name} declares no {key}");
            add(&["outcomes", name, &key], value, item);
        }
    }
    inputs
}

fn expected_open(records: &Records) -> Vec<String> {
    let policy = members(records.get(RecordKind::Policy).document());
    let mut open: Vec<String> = null_inputs(policy)
        .into_iter()
        .map(|(_, _, item)| item)
        .collect();
    let unscored = unscored_pairs(policy);
    if unscored > 0 {
        open.push(format!(
            "{unscored} budget rows hold no accepted budget and read unscored"
        ));
    }
    open
}

fn open_items(records: &Records) -> Vec<String> {
    check_policy(records)
        .unwrap_or_else(|refusal| panic!("the records pass: {refusal}"))
        .iter()
        .map(|item| item.to_str().expect("an open item is UTF-8").to_owned())
        .collect()
}

#[test]
fn the_committed_policy_lists_the_open_items_its_nulls_give() {
    let records = &committed().0;
    assert_eq!(open_items(records), expected_open(records));
}

#[test]
fn each_recorded_passing_edit_passes_with_the_open_items_of_its_nulls() {
    for row in rows("passes") {
        let row = items(row);
        let name = string(&row[0]);
        let records = built(&row[1], boolean(&row[2]));
        assert_eq!(open_items(&records), expected_open(&records), "{name}");
    }
}

fn difference<'a>(from: &'a [String], to: &[String]) -> Vec<&'a str> {
    from.iter()
        .filter(|item| !to.contains(item))
        .map(String::as_str)
        .collect()
}

#[test]
fn filling_each_input_removes_the_recorded_items_and_adds_the_recorded_count() {
    for row in rows("fills") {
        let row = items(row);
        let name = string(&row[0]);
        let (before, after) = (built(&row[1], false), built(&row[2], false));
        let (before, after) = (
            (open_items(&before), expected_open(&before)),
            (open_items(&after), expected_open(&after)),
        );
        assert_eq!(before.0, before.1, "{name}");
        assert_eq!(after.0, after.1, "{name}");
        let (before, after) = (before.0, after.0);
        let strings = |at: usize| items(&row[at]).iter().map(string).collect::<Vec<_>>();
        assert_eq!(difference(&before, &after), strings(3), "{name}");
        assert_eq!(difference(&after, &before), strings(4), "{name}");
    }
}

#[test]
fn each_recorded_policy_gives_the_recorded_open_items() {
    for row in rows("open_items") {
        let row = items(row);
        let name = string(&row[0]);
        let records = built(&row[1], false);
        let recorded: Vec<&str> = items(&row[2]).iter().map(string).collect();
        assert_eq!(open_items(&records), recorded, "{name}");
        assert_eq!(expected_open(&records), recorded, "{name}");
    }
}

fn edited(edit: &dyn Fn(&mut Object)) -> Records {
    let edit = |document: &mut Value| edit(object_mut(document));
    build(None, None, Some(&edit), false).0
}

fn inner<'a>(object: &'a mut Object, key: &str) -> &'a mut Object {
    object_mut(
        object
            .get_mut(key)
            .unwrap_or_else(|| panic!("the policy holds {key}")),
    )
}

fn without(open: &[String], item: &str) -> Vec<String> {
    let at = open
        .iter()
        .position(|found| found == item)
        .unwrap_or_else(|| panic!("{item} is an open item"));
    let mut rest = open.to_vec();
    rest.remove(at);
    rest
}

fn number(value: f64) -> Value {
    Value::Float(value)
}

#[test]
fn filling_one_null_input_removes_exactly_its_open_item() {
    let records = &committed().0;
    let open = open_items(records);
    let fills = null_inputs(members(records.get(RecordKind::Policy).document()));
    let counted = usize::from(
        open.last()
            .is_some_and(|item| item.ends_with(" read unscored")),
    );
    assert_eq!(
        fills.len() + counted,
        open.len(),
        "every item but the count has an input to fill"
    );
    for (path, value, item) in fills {
        let (last, head) = path.split_last().expect("a path names a key");
        let records = edited(&|policy| {
            let mut target = &mut *policy;
            for key in head {
                target = inner(target, key);
            }
            target.insert(last.as_str(), value.clone());
        });
        assert!(
            records.get(RecordKind::Policy).sha256()
                != committed().0.get(RecordKind::Policy).sha256(),
            "{item}: the edit moves the digest"
        );
        assert_eq!(open_items(&records), without(&open, &item), "{item}");
    }
}

#[test]
fn a_row_in_another_key_order_lists_its_nulls_in_that_order() {
    let unit = members(
        members(
            members(committed().0.get(RecordKind::Frame).document())
                .get("fields")
                .expect("the frame holds fields"),
        )
        .get("rto")
        .expect("the frame holds rto"),
    )
    .get("unit")
    .expect("the field holds a unit")
    .clone();
    let arranged = move |policy: &mut Object, order: [&str; 3]| {
        let row = inner(inner(policy, "outcomes"), "rto");
        row.remove("unit");
        row.insert("unit", unit.clone());
        for key in order {
            row.remove(key);
            row.insert(key, Value::Null);
        }
    };
    let document = ["normalization", "boundary", "smallest_effect"];
    let rto = |open: &[String]| {
        open.iter()
            .filter(|item| item.starts_with("rto declares no "))
            .cloned()
            .collect::<Vec<_>>()
    };
    let before = rto(&open_items(&edited(&|policy| arranged(policy, document))));
    assert_eq!(before, document.map(|key| format!("rto declares no {key}")));
    let mut reversed = document;
    reversed.reverse();
    let records = edited(&|policy| arranged(policy, reversed));
    let found = open_items(&records);
    assert_eq!(
        rto(&found),
        reversed.map(|key| format!("rto declares no {key}"))
    );
    assert_eq!(found, expected_open(&records));
}

#[test]
fn outcome_gives_the_recorded_verdict_of_each_class_and_member() {
    for row in rows("outcome") {
        let row = items(row);
        let name = string(&row[0]);
        let records = built(&row[1], false);
        let policy = records.get(RecordKind::Policy).document();
        for cell in items(&row[2]) {
            let cell = items(cell);
            let (class, member) = (string(&cell[0]), string(&cell[1]));
            let found = outcome(policy, class, member);
            match &cell[2] {
                Value::Null => {
                    let fault = found.expect_err(name);
                    assert_eq!(fault.kind(), Kind::Fault, "{name} {class} {member}");
                    let path = if member == F {
                        "f.budget_ms".to_owned()
                    } else {
                        format!("budgets.{class}.{member}")
                    };
                    assert_eq!(
                        fault.sentence().to_str(),
                        Some(format!("the policy record holds no {path}").as_str()),
                        "{name} {class} {member}"
                    );
                }
                verdict => assert_eq!(found.ok(), Some(string(verdict)), "{name} {class} {member}"),
            }
        }
    }
}

fn fault(records: &Records) -> String {
    let refusal = check_policy(records).expect_err("the records fault");
    assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
    refusal
        .sentence()
        .to_str()
        .expect("a fault is UTF-8")
        .to_owned()
}

fn fields(frame: &mut Value) -> &mut Object {
    inner(object_mut(frame), "fields")
}

#[test]
fn a_record_without_a_version_faults_where_its_pin_is_read() {
    let keep = |_: &mut Value| {};
    let list = |document: &mut Value| *document = Value::Array(Vec::new());
    let unversioned = |document: &mut Value| {
        object_mut(document).remove("version");
    };
    assert!(check_policy(&build(Some(&keep), Some(&keep), None, false).0).is_ok());
    let cases: [(Edit<'_>, Edit<'_>, &str); 5] = [
        (Some(&list), None, "the frame record holds no version"),
        (
            Some(&unversioned),
            None,
            "the frame record holds no version",
        ),
        (None, Some(&list), "the statistics record holds no version"),
        (
            None,
            Some(&unversioned),
            "the statistics record holds no version",
        ),
        (
            Some(&unversioned),
            Some(&unversioned),
            "the frame record holds no version",
        ),
    ];
    for (frame, statistics, sentence) in cases {
        assert_eq!(fault(&build(frame, statistics, None, false).0), sentence);
    }
}

#[test]
fn a_frame_without_a_members_unit_faults_where_the_unit_is_read() {
    let keep = |_: &mut Value| {};
    assert!(check_policy(&build(Some(&keep), None, Some(&keep), true).0).is_ok());
    let normalized = |policy: &mut Value| {
        let row = inner(inner(object_mut(policy), "outcomes"), "rto");
        row.insert("normalization", Value::String("per object".into()));
    };
    let malformed_rto = |policy: &mut Value| {
        inner(inner(object_mut(policy), "outcomes"), "rto").insert("extra", number(1.0));
    };
    let no_fields = |frame: &mut Value| {
        object_mut(frame).remove("fields");
    };
    let listed = |frame: &mut Value| {
        object_mut(frame).insert("fields", Value::Array(Vec::new()));
    };
    let no_rto = |frame: &mut Value| {
        fields(frame).remove("rto");
    };
    let texted = |frame: &mut Value| {
        fields(frame).insert("rto", Value::String("s".into()));
    };
    let no_unit = |frame: &mut Value| {
        inner(fields(frame), "rto").remove("unit");
    };
    let no_first_unit = |frame: &mut Value| {
        inner(fields(frame), FAMILY[0]).remove("unit");
    };
    let first = format!("the frame record holds no fields.{}.unit", FAMILY[0]);
    let rto = "the frame record holds no fields.rto.unit".to_owned();
    let cases: [(Edit<'_>, Edit<'_>, &String); 8] = [
        (Some(&no_fields), Some(&keep), &first),
        (Some(&listed), Some(&keep), &first),
        (Some(&no_rto), Some(&keep), &rto),
        (Some(&texted), Some(&keep), &rto),
        (Some(&no_unit), Some(&keep), &rto),
        (Some(&no_unit), Some(&normalized), &rto),
        (Some(&no_first_unit), Some(&malformed_rto), &first),
        (Some(&no_first_unit), Some(&normalized), &first),
    ];
    for (frame, policy, sentence) in cases {
        assert_eq!(&fault(&build(frame, None, policy, true).0), sentence);
    }
}

#[test]
fn outcome_faults_on_a_policy_without_the_budget_it_reads() {
    let policy = committed().0.get(RecordKind::Policy).document();
    assert!(outcome(policy, WARM, "rto").is_ok());
    assert!(outcome(policy, WARM, F).is_ok());
    let without = |key: &str| {
        let mut bare = policy.clone();
        object_mut(&mut bare).remove(key);
        bare
    };
    let (no_budgets, no_f) = (without("budgets"), without("f"));
    let sentence = |found: Result<&str, Refusal>| {
        let fault = found.expect_err("the budget is absent");
        assert_eq!(fault.kind(), Kind::Fault);
        fault
            .sentence()
            .to_str()
            .expect("a fault is UTF-8")
            .to_owned()
    };
    assert_eq!(
        sentence(outcome(&no_budgets, WARM, "rto")),
        format!("the policy record holds no budgets.{WARM}.rto")
    );
    assert!(outcome(&no_budgets, WARM, F).is_ok());
    assert_eq!(
        sentence(outcome(&no_f, WARM, F)),
        "the policy record holds no f.budget_ms"
    );
    assert!(outcome(&no_f, WARM, "rto").is_ok());
    let mut no_budget_ms = policy.clone();
    inner(object_mut(&mut no_budget_ms), "f").remove("budget_ms");
    assert_eq!(
        sentence(outcome(&no_budget_ms, WARM, F)),
        "the policy record holds no f.budget_ms"
    );
    let mut no_rto = policy.clone();
    inner(inner(object_mut(&mut no_rto), "budgets"), WARM).remove("rto");
    assert_eq!(
        sentence(outcome(&no_rto, WARM, "rto")),
        format!("the policy record holds no budgets.{WARM}.rto")
    );
    assert!(outcome(&no_rto, WARM, "goodput").is_ok());
    assert_eq!(
        sentence(outcome(&Value::Array(Vec::new()), WARM, "rto")),
        format!("the policy record holds no budgets.{WARM}.rto")
    );
    let bare = Value::Object(Object::new());
    assert_eq!(outcome(&bare, WARM, H).ok(), Some("inconclusive"));
    assert_eq!(outcome(&bare, COLD, RETAINED).ok(), Some("inconclusive"));
}
