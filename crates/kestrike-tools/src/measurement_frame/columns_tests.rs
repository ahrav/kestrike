use super::*;
use crate::json::tests::on_small_stack;
use crate::measurement_frame::cell::tests::{
    assert_fault, assert_outcome, edits_in as edits, faults, name, recorded, row, rows,
};
use crate::measurement_frame::edits_support::apply;
use crate::measurement_frame::test_support::{items, members};

const SURROGATE: &str = "a key with a lone surrogate";

fn key_of_row(recorded: &Object) -> &Text {
    match recorded.get("key") {
        Some(Value::String(key)) => key,
        other => panic!("a row holds its key, not {other:?}"),
    }
}

#[test]
fn every_recorded_identity_value_is_the_scripts_but_a_lone_surrogates() {
    for recorded in rows("identity_values") {
        let recorded = members(recorded);
        let got = Value::Object(identity_values(key_of_row(recorded)));
        let expected = recorded.get("values").expect("a row holds its values");
        if name(recorded) == SURROGATE {
            assert!(matches!(expected, Value::Object(values) if values.len() == IDENTITY.len()));
            assert_eq!(got, Value::Object(Object::new()));
        } else {
            assert_eq!(json::line(&got), json::line(expected), "{}", name(recorded));
        }
    }
}

/// `deep` builds a key of `levels` nesting levels from the recorded prefix of ten values, then
/// appends arrays nested `levels - 1` deep as the eleventh.
fn deep(prefix: &str, levels: usize) -> Text {
    let inner = levels - 1;
    Text::from(format!(
        "{prefix}, {}{}]",
        "[".repeat(inner),
        "]".repeat(inner)
    ))
}

/// The script reads values up to the level before `first`, where its interpreter's recursion limit
/// stops the read; the library reads the ten values and the nested eleventh up to
/// [`READER_BOUND`] levels and gives an empty map past it. Dropping a value recurses once per level,
/// so the reads and drops run on a thread with a 256 MiB stack.
#[test]
fn a_key_nested_between_the_recursion_limit_and_the_readers_bound_reads_its_values() {
    let depth = members(recorded().get("identity_depth").expect("the depth rows"));
    let prefix = match depth.get("prefix") {
        Some(Value::String(prefix)) => prefix.to_string(),
        other => panic!("a prefix, not {other:?}"),
    };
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
    let named = members(
        row("identity_values", "a cell key")
            .get("values")
            .expect("values"),
    )
    .clone();
    let read = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || read_each(&prefix, &named, &recorded))
        .expect("the reading thread starts")
        .join()
        .expect("the reading thread returns");
    assert_eq!(json::MAX_DEPTH, READER_BOUND);
    for (levels, script, library, whole) in read {
        let expected = if levels <= READER_BOUND {
            IDENTITY.len()
        } else {
            0
        };
        assert_eq!(library, expected, "{levels}");
        assert_eq!(whole, levels <= READER_BOUND, "{levels}");
        if levels < first || levels > READER_BOUND {
            assert_eq!(library, script, "{levels}");
        }
    }
}

/// `read_each` returns tuples containing the recorded level, the script's count, the library's
/// count, and whether the library's values hold the recorded ten in order and an eleventh of exactly
/// `levels - 1` nested arrays.
fn read_each(
    prefix: &str,
    named: &Object,
    recorded: &[(usize, usize)],
) -> Vec<(usize, usize, usize, bool)> {
    recorded
        .iter()
        .map(|(levels, count)| {
            let values = identity_values(&deep(prefix, *levels));
            let prefixed = values.len() == IDENTITY.len()
                && values
                    .iter()
                    .zip(named.iter())
                    .take(IDENTITY.len() - 1)
                    .all(|((name, value), (expected, recorded))| {
                        name == expected && value == recorded
                    });
            let nested = values.get("n_max").and_then(nesting) == Some(levels - 1);
            (*levels, *count, values.len(), prefixed && nested)
        })
        .collect()
}

/// `deep_objects` builds a key of `levels` nesting levels from the recorded prefix of ten values, then
/// appends objects nested `levels - 1` deep as the eleventh.
fn deep_objects(prefix: &str, levels: usize) -> Text {
    let inner = levels - 2;
    Text::from(format!(
        "{prefix}, {}{{}}{}]",
        "{\"a\": ".repeat(inner),
        "}".repeat(inner)
    ))
}

/// The reads run on the small stack and the values return through the join handle, so the test's
/// own thread drops them.
#[test]
fn a_key_at_the_readers_bound_reads_its_values_on_a_small_stack() {
    let depth = members(recorded().get("identity_depth").expect("the depth rows"));
    let prefix = match depth.get("prefix") {
        Some(Value::String(prefix)) => prefix.to_string(),
        other => panic!("a prefix, not {other:?}"),
    };
    for build in [deep, deep_objects] {
        let (at, past) = on_small_stack(|| {
            (
                identity_values(&build(&prefix, READER_BOUND)),
                identity_values(&build(&prefix, READER_BOUND + 1)),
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

fn filled(edits: &Value) -> Result<Object, Refusal> {
    let mut inputs = recorded()
        .get("columns_base")
        .expect("the columns' base")
        .clone();
    apply(&mut inputs, edits);
    let inputs = members(&inputs);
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

#[test]
fn every_recorded_column_is_the_scripts() {
    for recorded in rows("columns") {
        let recorded = members(recorded);
        let got = filled(recorded.get("edits").expect("a row holds its edits"));
        assert_outcome(recorded, got.map(Value::Object));
    }
}

fn gaps(gaps: Result<Vec<Text>, Refusal>) -> Result<Value, Refusal> {
    gaps.map(|gaps| Value::Array(gaps.into_iter().map(Value::String).collect()))
}

#[test]
fn every_recorded_gap_list_is_the_scripts() {
    for recorded in rows("frame_gaps") {
        let recorded = members(recorded);
        assert_outcome(
            recorded,
            gaps(frame_gaps(recorded.get("frame").expect("a frame"))),
        );
    }
    for recorded in rows("hardware_gaps") {
        let recorded = members(recorded);
        let input = |key: &str| recorded.get(key).expect("a row holds its inputs");
        assert_outcome(
            recorded,
            gaps(hardware_gaps(input("header"), input("platforms"))),
        );
    }
}

#[test]
fn the_comparison_fixtures_header_reads_its_platform_rows_gap_alone() {
    let recorded = row(
        "hardware_gaps",
        "the comparison fixture's header with the platform row riscv-ebs",
    );
    let input = |key: &str| recorded.get(key).expect("a row holds its inputs");
    let got = hardware_gaps(input("header"), input("platforms")).expect("the fixture's gaps");
    assert_eq!(
        got,
        [Text::from(
            "platform row 'riscv-ebs' is not in the manifest, so no block bound decides"
        )]
    );
}

fn rows_of_column(columns: &Object, kind: &str, class: &str) -> Object {
    let column = members(columns.get(kind).expect("a column of the kind"));
    let rows = members(column.get("rows").expect("a column holds its rows"));
    members(rows.get(class).expect("rows of the class")).clone()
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
    Some(Value::String(Text::from(word)))
}

#[test]
fn a_row_filled_twice_takes_the_worst_of_its_verdicts() {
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
}

#[test]
fn an_entry_whose_row_is_not_required_fills_none() {
    let filled_row = filled(edits("columns", "a hardware cell fills its row")).expect("columns");
    let unrequired = filled(edits("columns", "a cell whose row is not required")).expect("columns");
    let empty = filled(edits("columns", "no cells")).expect("columns");
    assert_ne!(
        json::line(&Value::Object(filled_row)),
        json::line(&Value::Object(empty.clone()))
    );
    assert_eq!(
        json::line(&Value::Object(unrequired)),
        json::line(&Value::Object(empty))
    );
}

#[test]
fn a_hardware_entry_with_a_null_platform_row_keeps_the_hardware_label() {
    let label = Value::String(Text::from("Inconclusive: platform row unsupported"));
    let with = |row: &str| label_of(&filled(edits("columns", row)).expect("columns"), "hardware");
    assert_eq!(with("a hardware cell fills its row"), Value::Null);
    assert_eq!(with("a row filled by pass then pass"), Value::Null);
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
    let input = |key: &str| recorded.get(key).expect("a row holds its inputs");
    assert_eq!(
        hardware_gaps(input("header"), input("platforms")).expect("the gaps"),
        [
            "header rate is undeclared for hardware evidence, so no block bound decides",
            "header iops is undeclared for hardware evidence, so no block bound decides",
        ]
        .map(Text::from)
    );
}

const COLUMN_FAULTS: [(&str, &str); 26] = [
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
        let frame = row("frame_gaps", name).get("frame").expect("a frame");
        assert_fault(name, frame_gaps(frame), sentence);
    }
    assert_eq!(faults("hardware_gaps"), named(&HARDWARE_FAULTS));
    for (name, sentence) in HARDWARE_FAULTS {
        let recorded = row("hardware_gaps", name);
        let input = |key: &str| recorded.get(key).expect("a row holds its inputs");
        assert_fault(
            name,
            hardware_gaps(input("header"), input("platforms")),
            sentence,
        );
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
