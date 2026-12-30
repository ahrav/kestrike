use super::*;
use crate::heap::limited;
use crate::hit_gate::test_support::UNFIT_LIMIT;
use crate::json::tests::{Shape, nested, on_small_stack};
use crate::measurement_frame::cell::tests::{
    assert_fault, assert_outcome, edits_in as edits, faults, input, name, recorded, row, rows,
};
use crate::measurement_frame::edits_support::apply;
use crate::measurement_frame::test_support::{items, members, padded_key};

const SURROGATE: &str = "a key with a lone surrogate";

fn key_of_row(recorded: &Object) -> &Text {
    match input(recorded, "key") {
        Value::String(key) => key,
        other => panic!("a row holds its key, not {other:?}"),
    }
}

/// Each recorded key reads as `Ok`. A key that names no cell gives the empty map and no refusal: the
/// document holds a key that is no JSON, an empty key, arrays of ten and of twelve values, an object,
/// a text and null. A decoder that refuses a syntax error, or that faults for another length, fails
/// those rows.
#[test]
fn every_recorded_identity_value_is_the_scripts_but_a_lone_surrogates() {
    for recorded in rows("identity_values") {
        let recorded = members(recorded);
        let got = identity_values(key_of_row(recorded)).map(Value::Object);
        let expected = recorded.get("values").expect("a row holds its values");
        if name(recorded) == SURROGATE {
            assert!(matches!(expected, Value::Object(values) if values.len() == IDENTITY.len()));
            assert_eq!(got, Ok(Value::Object(Object::new())));
        } else {
            assert_eq!(
                got.as_ref().map(json::line),
                Ok(json::line(expected)),
                "{}",
                name(recorded)
            );
        }
    }
}

/// `deep` builds a key of `levels` nesting levels from the recorded prefix of ten values, then
/// appends arrays or objects of `shape` nested `levels - 1` deep as the eleventh.
fn deep(prefix: &str, shape: Shape, levels: usize) -> Text {
    let inner = if matches!(shape, Shape::Objects) {
        "{}"
    } else {
        "[]"
    };
    Text::from(format!("{prefix}, {}]", nested(shape, levels - 2, inner)))
}

fn depth_prefix() -> String {
    let depth = members(recorded().get("identity_depth").expect("the depth rows"));
    match depth.get("prefix") {
        Some(Value::String(prefix)) => prefix.to_string(),
        other => panic!("a prefix, not {other:?}"),
    }
}

/// The script reads values up to the level before `first`, where its interpreter's recursion limit
/// stops the read; the library reads the ten values and the nested eleventh up to
/// [`READER_BOUND`] levels and gives an empty map past it. Each level's values drop on the test's own
/// thread.
#[test]
fn a_key_nested_between_the_recursion_limit_and_the_readers_bound_reads_its_values() {
    let depth = members(recorded().get("identity_depth").expect("the depth rows"));
    let prefix = depth_prefix();
    let recorded: Vec<(usize, usize)> = items(depth.get("rows").expect("rows"))
        .iter()
        .map(|pair| match items(pair) {
            [Value::Integer(levels), Value::Integer(count)] => (
                levels.to_string().parse().expect("a level"),
                count.to_string().parse().expect("a count"),
            ),
            other => panic!("a level and a count, not {other:?}"),
        })
        .collect();
    let first = recorded
        .iter()
        .find(|(_, count)| *count == 0)
        .map(|(levels, _)| *levels)
        .expect("the script reads no values at some level");
    assert!(
        recorded
            .iter()
            .any(|(levels, count)| *levels == first - 1 && *count == IDENTITY.len())
    );
    let named = members(input(row("identity_values", "a cell key"), "values"));
    assert_eq!(json::MAX_DEPTH, READER_BOUND);
    for (levels, script) in recorded {
        let values = identity_values(&deep(&prefix, Shape::Arrays, levels))
            .expect("the key's decode finds room");
        let expected = if levels <= READER_BOUND {
            IDENTITY.len()
        } else {
            0
        };
        assert_eq!(values.len(), expected, "{levels}");
        let prefixed = values
            .iter()
            .zip(named.iter())
            .take(IDENTITY.len() - 1)
            .all(|((name, value), (expected, recorded))| name == expected && value == recorded);
        let nested = values.get("n_max").and_then(nesting) == Some(levels - 1);
        assert_eq!(
            values.len() == IDENTITY.len() && prefixed && nested,
            levels <= READER_BOUND,
            "{levels}"
        );
        if levels < first || levels > READER_BOUND {
            assert_eq!(values.len(), script, "{levels}");
        }
    }
}

/// The reads run on the small stack and the values return through the join handle, so the test's
/// own thread drops them.
#[test]
fn a_key_at_the_readers_bound_reads_its_values_on_a_small_stack() {
    let prefix = depth_prefix();
    for shape in [Shape::Arrays, Shape::Objects] {
        let (at, past) = on_small_stack(|| {
            (
                identity_values(&deep(&prefix, shape, READER_BOUND))
                    .expect("the key's decode finds room"),
                identity_values(&deep(&prefix, shape, READER_BOUND + 1))
                    .expect("the key's decode finds room"),
            )
        });
        assert_eq!(at.len(), IDENTITY.len());
        assert!(past.is_empty());
    }
}

const READER_BOUND: usize = 1000;

/// `nesting` returns `Some(depth)` for a chain of singleton arrays ending in an empty array, counting
/// the empty array as one level. It returns `None` for other shapes.
fn nesting(value: &Value) -> Option<usize> {
    let mut levels = 0;
    let mut at = value;
    loop {
        let Value::Array(items) = at else {
            return None;
        };
        levels += 1;
        match items.as_slice() {
            [] => return Some(levels),
            [inner] => at = inner,
            _ => return None,
        }
    }
}

/// The columns' recorded base with `edits` applied.
fn based(edits: &Value) -> Value {
    let mut inputs = recorded()
        .get("columns_base")
        .expect("the columns' base")
        .clone();
    apply(&mut inputs, edits);
    inputs
}

fn columns_of(inputs: &Value) -> Result<Object, Refusal> {
    let inputs = members(inputs);
    let input = |key: &str| {
        inputs
            .get(key)
            .unwrap_or_else(|| panic!("the base holds {key}"))
    };
    columns(
        input("frame"),
        input("header"),
        members(input("cells")),
        input("platforms"),
    )
}

fn filled(edits: &Value) -> Result<Object, Refusal> {
    columns_of(&based(edits))
}

#[test]
fn every_recorded_column_is_the_scripts() {
    for recorded in rows("columns") {
        let recorded = members(recorded);
        if name(recorded) == UNASSIGNED_STRATUM {
            continue;
        }
        let got = filled(recorded.get("edits").expect("a row holds its edits"));
        assert_outcome(recorded, got.map(Value::Object));
    }
}

const UNASSIGNED_STRATUM: &str = "a list stratum that holds an unassigned code point";

/// A list stratum holding U+0378, which Unicode 13.0 leaves unassigned, fills the row whose name
/// holds that code point, where the script fills the row whose name holds its escape.
#[test]
fn a_list_stratum_with_an_unassigned_code_point_fills_the_row_of_its_literal_name() {
    let literal = "device_read/['\u{378}']";
    let escaped = "device_read/['\\u0378']";
    let recorded = rows_of_column(
        recorded_columns(UNASSIGNED_STRATUM),
        "hardware",
        "warm-takeover",
    );
    assert_eq!(
        (recorded.get(literal), recorded.get(escaped)),
        (Some(&string("unrun")), Some(&string("pass")))
    );
    let mut got = filled(edits("columns", UNASSIGNED_STRATUM)).expect("columns");
    let rows = rows_of_column(&got, "hardware", "warm-takeover");
    assert_eq!(
        (rows.get(literal), rows.get(escaped)),
        (Some(&string("pass")), Some(&string("unrun")))
    );
    if let Some(Value::Object(column)) = got.get_mut("hardware")
        && let Some(Value::Object(classes)) = column.get_mut("rows")
        && let Some(Value::Object(rows)) = classes.get_mut("warm-takeover")
    {
        rows.insert(literal, string("unrun"));
        rows.insert(escaped, string("pass"));
    }
    assert_eq!(
        json::line(&Value::Object(got)),
        json::line(&Value::Object(recorded_columns(UNASSIGNED_STRATUM).clone()))
    );
}

fn gaps(gaps: Result<Vec<Text>, Refusal>) -> Result<Value, Refusal> {
    gaps.map(|gaps| Value::Array(gaps.into_iter().map(Value::String).collect()))
}

#[test]
fn every_recorded_gap_list_is_the_scripts() {
    for recorded in rows("frame_gaps") {
        let recorded = members(recorded);
        assert_outcome(recorded, gaps(frame_gaps(input(recorded, "frame"))));
    }
    for recorded in rows("hardware_gaps") {
        let recorded = members(recorded);
        assert_outcome(recorded, gaps(hardware_gaps_of(recorded)));
    }
}

fn hardware_gaps_of(recorded: &Object) -> Result<Vec<Text>, Refusal> {
    hardware_gaps(input(recorded, "header"), input(recorded, "platforms"))
}

#[test]
fn the_comparison_fixtures_header_reads_its_platform_rows_gap_alone() {
    let recorded = row(
        "hardware_gaps",
        "the comparison fixture's header with the platform row riscv-ebs",
    );
    let got = hardware_gaps_of(recorded).expect("the fixture's gaps");
    assert_eq!(
        got,
        [Text::from(
            "platform row 'riscv-ebs' is not in the manifest, so no block bound decides"
        )]
    );
}

fn rows_of_column<'a>(columns: &'a Object, kind: &str, class: &str) -> &'a Object {
    let column = members(columns.get(kind).expect("a column of the kind"));
    let rows = members(column.get("rows").expect("a column holds its rows"));
    members(rows.get(class).expect("rows of the class"))
}

fn label_of(columns: &Object, kind: &str) -> Value {
    members(columns.get(kind).expect("a column of the kind"))
        .get("label")
        .expect("a column holds its label")
        .clone()
}

fn verdict(row: &str) -> Option<Value> {
    let columns = filled(edits("columns", row)).expect("the columns fill");
    rows_of_column(&columns, "hardware", "warm-takeover")
        .get("device_read/idle")
        .cloned()
}

fn word(word: &str) -> Option<Value> {
    Some(string(word))
}

fn recorded_columns(name: &str) -> &'static Object {
    members(input(
        members(input(row("columns", name), "outcome")),
        "value",
    ))
}

/// Filling the reversed row's keys in sorted order would take `unrun` before `pass` and read `pass`
/// in place of the recorded `inconclusive`.
#[test]
fn a_row_holding_unrun_takes_the_verdict_and_any_other_value_folds_by_worst() {
    assert_eq!(verdict("no cells"), word("unrun"));
    assert_eq!(verdict("a hardware cell fills its row"), word("pass"));
    assert_eq!(verdict("a row filled by pass then fail"), word("fail"));
    assert_eq!(verdict("a row filled by pass then pass"), word("pass"));
    assert_eq!(
        verdict("a row filled by fail then handoff"),
        word("handoff")
    );
    assert_eq!(
        verdict("a row filled by inconclusive then pass"),
        word("inconclusive")
    );
    assert_eq!(verdict("a row filled by unrun then pass"), word("pass"));
    assert_eq!(verdict("a row filled first by null"), word("inconclusive"));
    let reversed = "a row filled by pass then unrun under keys in reverse order";
    let keys: Vec<&Text> = items(edits("columns", reversed))
        .iter()
        .map(|edit| match items(&items(edit)[1]) {
            [_, Value::String(key)] => key,
            other => panic!("an edit of a cell key, not {other:?}"),
        })
        .collect();
    assert!(keys.windows(2).all(|pair| pair[0] > pair[1]));
    assert_eq!(verdict(reversed), word("inconclusive"));
}

/// The decode of a judged cell's key that finds no room is the marked refusal of `columns`, where
/// an empty map in its place would give the fault of a key that names no evidence. The recorded
/// hardware cell fills its row under the limit, so the limit alone refuses nothing of these
/// columns. Under a key padded past the limit the cell fills the same row with room and is refused
/// under the limit.
#[test]
fn a_cell_key_that_finds_no_room_is_refused_and_no_key_without_evidence() {
    let recorded = edits("columns", "a hardware cell fills its row");
    let Value::Array(mut padded) = recorded.clone() else {
        panic!("the row holds its edits");
    };
    let [Value::Array(edit)] = padded.as_mut_slice() else {
        panic!("the row holds one edit");
    };
    let [_, Value::Array(path), _] = edit.as_mut_slice() else {
        panic!("the edit sets one member");
    };
    let [_, Value::String(key)] = path.as_mut_slice() else {
        panic!("the edit sets a cell by its key");
    };
    *key = Text::from(padded_key(key.to_str().expect("the recorded key is UTF-8")));
    let (plain, padded) = (based(recorded), based(&Value::Array(padded)));
    let passes = |columns: Object| {
        rows_of_column(&columns, "hardware", "warm-takeover").get("device_read/idle")
            == Some(&string("pass"))
    };
    let fitting = limited(UNFIT_LIMIT, || columns_of(&plain));
    assert!(
        fitting.is_ok_and(passes),
        "the recorded cell fills its row under the limit"
    );
    assert!(
        columns_of(&padded).is_ok_and(passes),
        "with room the padded cell fills its row"
    );
    match limited(UNFIT_LIMIT, || columns_of(&padded)) {
        Err(refusal) => assert!(
            refusal == Refusal::unfit(),
            "the refusal is the marked fault with no sentence"
        ),
        Ok(_) => panic!("columns where the key's decode finds no room"),
    }
}

/// A failed reservation outranks a syntax error behind it. The padded key with one more byte behind
/// its closing bracket is no JSON: with room it names no cell, and under the limit, where the
/// reader's reservation fails ahead of that byte, it reads the marked refusal. That rejects a
/// decoder that reports the syntax ahead of the room.
#[test]
fn a_key_that_stops_being_json_behind_a_failed_reservation_is_refused() {
    let recorded = key_of_row(row("identity_values", "a cell key"));
    let mut malformed = padded_key(recorded.to_str().expect("the recorded key is UTF-8"));
    malformed.push('x');
    let key = Text::from(malformed);
    assert!(
        identity_values(&key) == Ok(Object::new()),
        "with room the malformed key names no cell"
    );
    match limited(UNFIT_LIMIT, || identity_values(&key)) {
        Err(refusal) => assert!(
            refusal == Refusal::unfit(),
            "the refusal is the marked fault with no sentence"
        ),
        Ok(_) => panic!("a map where the reservation fails ahead of the syntax error"),
    }
}

#[test]
fn an_entry_whose_row_is_not_required_fills_none() {
    let filled_row = filled(edits("columns", "a hardware cell fills its row")).expect("columns");
    let unrequired = filled(edits("columns", "a cell whose row is not required")).expect("columns");
    let empty = recorded_columns("no cells");
    assert_ne!(
        json::line(&Value::Object(filled_row)),
        json::line(&Value::Object(empty.clone()))
    );
    assert_eq!(
        json::line(&Value::Object(unrequired)),
        json::line(&Value::Object(empty.clone()))
    );
}

#[test]
fn a_hardware_entry_with_a_null_platform_row_keeps_the_hardware_label() {
    let label = string("Inconclusive: platform row unsupported");
    let with = |row: &str| label_of(&filled(edits("columns", row)).expect("columns"), "hardware");
    assert_eq!(with("a hardware cell fills its row"), Value::Null);
    assert_eq!(with("a row filled by pass then pass"), Value::Null);
    assert_eq!(with("three supported hardware entries"), Value::Null);
    for position in ["first", "second", "third"] {
        let name = format!("three hardware entries whose {position} has a null platform row");
        assert_eq!(with(&name), label, "{name}");
    }
    assert_eq!(with("a hardware cell with a null platform row"), label);
    assert_eq!(with("a hardware entry without a header"), Value::Null);
    assert_eq!(
        with("a hardware entry whose header lacks a platform row"),
        label
    );
    assert_eq!(
        with("a supported entry then one with a null platform row"),
        label
    );
    assert_eq!(
        with("an entry with a null platform row then a supported one"),
        label
    );
    assert_eq!(
        with("a simulation entry with a null platform row"),
        Value::Null
    );
    let store = label_of(
        &filled(edits("columns", "no cells")).expect("columns"),
        "store",
    );
    assert!(matches!(store, Value::String(_)));
}

#[test]
fn a_field_and_a_stratum_fill_the_row_their_joined_name_names() {
    let row = |name: &str| {
        rows_of_column(
            &filled(edits("columns", name)).expect("columns"),
            "hardware",
            "warm-takeover",
        )
        .get("device_read/idle/scan")
        .cloned()
    };
    assert_eq!(row("a required stratum that holds a slash"), word("unrun"));
    assert_eq!(
        row("a field and stratum that join to a required row of another name"),
        word("inconclusive")
    );
}

#[test]
fn the_rows_follow_the_comparisons_order_and_the_gaps_the_headers_keys() {
    let columns = filled(edits(
        "columns",
        "comparison cells in another order with unsorted strata",
    ))
    .expect("columns");
    let names: Vec<Text> = rows_of_column(&columns, "hardware", "warm-takeover")
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    assert_eq!(
        names,
        ["detection/recovery", "device_read/scan", "device_read/idle"].map(Text::from)
    );
    let recorded = row(
        "hardware_gaps",
        "a header in reversed order with two null hardware keys",
    );
    assert_eq!(
        hardware_gaps_of(recorded).expect("the gaps"),
        [
            "header rate is undeclared for hardware evidence, so no block bound decides",
            "header iops is undeclared for hardware evidence, so no block bound decides",
        ]
        .map(Text::from)
    );
}

const COLUMN_FAULTS: [(&str, &str); 28] = [
    (
        "a key whose evidence is a list",
        "a cell key's evidence is of type list, which names no key",
    ),
    (
        "a key whose class is an object",
        "a cell key's class is of type dict, which names no key",
    ),
    (
        "a key whose class is a list under an unknown evidence",
        "a cell key's class is of type list, which names no key",
    ),
    (
        "a key that is no cell identity",
        "the cell key 'x' names no evidence",
    ),
    (
        "required strata that are a number",
        "the strata of device_read are of type int",
    ),
    (
        "row classes that are a number",
        "a row's classes is of type int, which cannot hold a value of type str",
    ),
    (
        "a required name the frame lacks",
        "the frame names no term rto",
    ),
    (
        "a term without evidence",
        "a term lacks the member evidence",
    ),
    (
        "a campaign header without a key",
        "the campaign's header lacks the member iops",
    ),
    (
        "a judged cell that is no object",
        "a judged cell is of type str, not an object",
    ),
    (
        "a hardware cell whose header is a list",
        "a judged cell's header is of type list, not an object",
    ),
    (
        "a cell without a verdict",
        "a judged cell lacks the member verdict",
    ),
    (
        "frame fields that are a list",
        "a section of the frame's terms is of type list, not an object",
    ),
    (
        "a frame without a comparison",
        "the frame lacks the member comparison",
    ),
    (
        "a comparison without row classes",
        "the comparison lacks the member row_classes",
    ),
    (
        "comparison cells that are a list",
        "the comparison's cells is of type list, not an object",
    ),
    (
        "row classes that are a list",
        "the comparison's row classes is of type list, not an object",
    ),
    (
        "a campaign header that is a list",
        "the campaign's header is of type list, not an object",
    ),
    (
        "a term that is no object",
        "a term is of type int, not an object",
    ),
    (
        "a term whose evidence is a number",
        "a term's evidence is of type int, which cannot hold a value of type str",
    ),
    (
        "a later platform row that is no object",
        "the manifest's platforms hold no object under platform row 'bad'",
    ),
    (
        "a frame that is a list",
        "the frame is of type list, not an object",
    ),
    (
        "a frame without fields",
        "the frame lacks the member fields",
    ),
    (
        "a frame without stages",
        "the frame lacks the member stages",
    ),
    (
        "a comparison that is a list",
        "the comparison is of type list, not an object",
    ),
    (
        "a comparison without cells",
        "the comparison lacks the member cells",
    ),
    (
        "frame stages that are a list",
        "a section of the frame's terms is of type list, not an object",
    ),
    (
        "a null campaign platform row beside a hardware entry whose header is a list",
        "a judged cell's header is of type list, not an object",
    ),
];

const FRAME_FAULTS: [(&str, &str); 7] = [
    (
        "an envelope that is a list",
        "the frame's envelope is of type list, not an object",
    ),
    (
        "a frame without an envelope",
        "the frame lacks the member envelope",
    ),
    (
        "a population without a manifest",
        "the frame's population lacks the member manifest",
    ),
    (
        "a population that is a list",
        "the frame's population is of type list, not an object",
    ),
    (
        "a frame that is a list",
        "the frame is of type list, not an object",
    ),
    (
        "a population that is null",
        "the frame's population is of type NoneType, not an object",
    ),
    (
        "an envelope and no population",
        "the frame lacks the member population",
    ),
];

const HARDWARE_FAULTS: [(&str, &str); 3] = [
    (
        "a header without a hardware key",
        "the campaign's header lacks the member iops",
    ),
    (
        "a platform row that is no object",
        "the manifest's platforms hold no object under platform row 'x86_64-nitro-ebs'",
    ),
    (
        "a header that is a list",
        "the campaign's header is of type list, not an object",
    ),
];

#[test]
fn each_fault_of_the_columns_and_the_gaps_names_the_value_read() {
    let named = |table: &[(&str, &str)]| {
        table
            .iter()
            .map(|(name, _)| name.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(faults("columns"), named(&COLUMN_FAULTS));
    for (name, sentence) in COLUMN_FAULTS {
        assert_fault(name, filled(edits("columns", name)), sentence);
    }
    assert_eq!(faults("frame_gaps"), named(&FRAME_FAULTS));
    for (name, sentence) in FRAME_FAULTS {
        assert_fault(
            name,
            frame_gaps(input(row("frame_gaps", name), "frame")),
            sentence,
        );
    }
    assert_eq!(faults("hardware_gaps"), named(&HARDWARE_FAULTS));
    for (name, sentence) in HARDWARE_FAULTS {
        let recorded = row("hardware_gaps", name);
        assert_fault(name, hardware_gaps_of(recorded), sentence);
    }
}

#[test]
fn each_section_names_each_of_its_rows_once() {
    for (section, rows) in recorded().iter() {
        let Value::Array(rows) = rows else {
            continue;
        };
        let mut names: Vec<String> = rows
            .iter()
            .map(|recorded| name(members(recorded)))
            .collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count, "{section}");
    }
}

#[test]
fn a_stage_replaces_the_evidence_of_the_field_of_its_name() {
    let columns = filled(edits(
        "columns",
        "a simulation cell on a field narrowed to hardware that a stage replaces",
    ))
    .expect("columns");
    let simulation = rows_of_column(&columns, "simulation", "warm-takeover");
    assert_eq!(simulation.get("hit_latency/idle"), Some(&string("pass")));
    assert_eq!(
        simulation.get("hit_latency/publish"),
        Some(&string("unrun"))
    );
    let prefix = Text::from("hit_latency/");
    assert!(
        rows_of_column(&columns, "hardware", "warm-takeover")
            .iter()
            .all(|(name, _)| !name.starts_with(&prefix))
    );
}

/// A column lists the row of a warm-only field under every class, the cold one included, where
/// the frame's cells name the field and its row classes do not: the list alone decides the class
/// restriction of a row. The cold class's exclusion of a warm-only field belongs to a target's
/// citation, so a column that asked [`admits_class`] as a target does would drop the cold row.
#[test]
fn a_warm_only_field_keeps_its_row_under_the_cold_class() {
    let edits = json::parse(
        r#"[["set", ["frame", "fields", "held_capacity"], {"evidence": ["hardware"]}],
            ["set", ["frame", "comparison", "cells", "held_capacity"], ["recovery"]]]"#,
    )
    .expect("the edits are JSON");
    let columns = filled(&edits).expect("the columns fill");
    for class in ["warm-takeover", "same-host-restart", "volume-loss-control"] {
        assert_eq!(
            rows_of_column(&columns, "hardware", class).get("held_capacity/recovery"),
            Some(&string("unrun")),
            "{class}"
        );
    }
}

/// 2 MiB, the stack the case's thread runs `columns` and drops its results on.
const STACK: usize = 2 << 20;

/// A key of [`READER_BOUND`] levels whose `n_max` nests fills its row, one whose `stratum` nests
/// writes that stratum into a row's name and fills none, and each key one level deeper faults.
#[test]
fn columns_reads_a_key_at_the_readers_bound_on_a_named_stack() {
    let edit = &items(edits("columns", "a hardware cell fills its row"))[0];
    let (key, entry) = match items(edit) {
        [_, path, entry] => match items(path) {
            [_, Value::String(key)] => (key, entry),
            other => panic!("the path of a cell key, not {other:?}"),
        },
        other => panic!("an edit of a cell, not {other:?}"),
    };
    let Some(Ok(Value::Array(values))) = key.to_str().map(json::parse) else {
        panic!("the recorded key is an array");
    };
    let base = members(recorded().get("columns_base").expect("the columns' base"));
    let at = |name: &str| IDENTITY.iter().position(|named| *named == name);
    let judged = |member: usize, shape: Shape, levels: usize| {
        let inner = if matches!(shape, Shape::Objects) {
            "{}"
        } else {
            "[]"
        };
        let members: Vec<String> = values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                if index == member {
                    nested(shape, levels - 2, inner)
                } else {
                    json::line(value)
                }
            })
            .collect();
        let mut cells = Object::new();
        cells.insert(
            Text::from(format!("[{}]", members.join(", "))),
            entry.clone(),
        );
        columns(
            input(base, "frame"),
            input(base, "header"),
            &cells,
            input(base, "platforms"),
        )
        .map(|columns| {
            rows_of_column(&columns, "hardware", "warm-takeover")
                .get("device_read/idle")
                .cloned()
        })
        .map_err(|refusal| (refusal.kind(), refusal.to_string()))
    };
    let n_max = at("n_max").expect("n_max is an identity value");
    let stratum = at("stratum").expect("stratum is an identity value");
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(scope, || {
                for shape in [Shape::Arrays, Shape::Objects] {
                    assert_eq!(judged(n_max, shape, READER_BOUND), Ok(word("pass")));
                    assert_eq!(judged(stratum, shape, READER_BOUND), Ok(word("unrun")));
                    for member in [n_max, stratum] {
                        let (kind, sentence) = judged(member, shape, READER_BOUND + 1)
                            .expect_err("a key past the bound faults");
                        assert_eq!(kind, crate::hit_gate::Kind::Fault);
                        assert!(sentence.ends_with(" names no evidence"), "{sentence}");
                    }
                }
            })
            .expect("the thread starts")
            .join()
            .expect("the thread returns");
    });
}
