use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::measurement_frame::edits_support::{apply, line_of, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::record_support::{CONTEXT, admitted_rows, context, edited, packages};

const ROWS: &str = include_str!("classes_recorded.json");

static ROWS_FILE: LazyLock<Object> =
    LazyLock::new(|| admitted_rows(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

fn rows() -> &'static [Value] {
    items(ROWS_FILE.get("rows").expect("the rows file holds its rows"))
}

fn row(named: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == named)
        .unwrap_or_else(|| panic!("the rows hold {named}"))
}

fn member<'a>(row: &'a Value, key: &str) -> Option<&'a Value> {
    members(row).get(key)
}

fn of_case(case: &str) -> Vec<&'static Value> {
    rows()
        .iter()
        .filter(|row| matches!(member(row, "case"), Some(Value::String(named)) if *named == case))
        .collect()
}

fn expected(row: &Value) -> &Object {
    members(member(row, "expected").expect("a row records its result"))
}

fn edit(value: &mut Value, row: &Value, key: &str) {
    if let Some(steps) = member(row, key) {
        apply(value, steps);
    }
}

fn inputs(row: &Value) -> (Object, Context) {
    for key in ["fis", "catalog"] {
        assert!(member(row, key).is_none(), "{} edits {key}", name(row));
    }
    let (record, mut ctx) = edited(row, top());
    let mut packages = Value::Object(packages());
    edit(&mut packages, row, "packages");
    ctx.packages = match packages {
        Value::Null => None,
        Value::Object(packages) => Some(packages),
        other => panic!("the packages are an object or null, not {other:?}"),
    };
    edit(&mut ctx.acceptance, row, "acceptance");
    let mut gamedays = ctx.gamedays.take().unwrap_or(Value::Null);
    edit(&mut gamedays, row, "gamedays");
    ctx.gamedays = (!matches!(gamedays, Value::Null)).then_some(gamedays);
    (record, ctx)
}

fn listed(texts: impl IntoIterator<Item = Text>) -> Value {
    Value::Array(texts.into_iter().map(Value::String).collect())
}

fn arguments(row: &Value) -> Result<Vec<&Text>, String> {
    let function = string(member(row, "function").expect("a row names its function"));
    let count = match function.to_string().as_str() {
        "check_classes" | "acceptance_cited" => 0,
        "check_class" | "gameday_kind" => 1,
        "one_home" => 2,
        "check_citation" => 3,
        other => return Err(format!("{} calls no function {other}", name(row))),
    };
    let arguments: Vec<&Text> = member(row, "arguments")
        .map(|arguments| items(arguments).iter().map(string).collect())
        .unwrap_or_default();
    if arguments.len() == count {
        Ok(arguments)
    } else {
        Err(format!(
            "{} passes {} arguments to {function}, which takes {count}",
            name(row),
            arguments.len()
        ))
    }
}

fn called(row: &Value) -> Result<Value, Refusal> {
    let arguments = arguments(row).unwrap_or_else(|why| panic!("{why}"));
    let (record, ctx) = inputs(row);
    match string(member(row, "function").expect("a row names its function"))
        .to_string()
        .as_str()
    {
        "check_classes" => check_classes(&record, &ctx).map(Value::Object),
        "check_class" => {
            let classes = members(record.get("classes").expect("the record holds classes"));
            let class = classes
                .get_text(arguments[0])
                .expect("the classes hold the row's class");
            check_class(arguments[0], class, &record, &ctx).map(listed)
        }
        "check_citation" => check_citation(arguments[0], arguments[1], arguments[2], &record, &ctx)
            .map(Value::String),
        "one_home" => one_home(arguments[0], arguments[1], &ctx).map(Value::String),
        "gameday_kind" => gameday_kind(arguments[0], &ctx).map(|kind| match kind {
            Some(Value::Null) => panic!("a kind is never null"),
            kind => kind.unwrap_or(Value::Null),
        }),
        "acceptance_cited" => acceptance_cited(&ctx.acceptance).map(|Cited { sources, ids }| {
            let mut cited = Object::new();
            cited.insert("sources", listed(sources));
            cited.insert("cited", listed(ids));
            Value::Object(cited)
        }),
        other => panic!("no function {other}"),
    }
}

/// Whether `row` marks a stated difference: its member `library` is the text `fault`, the kind the
/// library answers with where the row records a refusal.
fn library_faults(row: &Value) -> bool {
    match member(row, "library") {
        None => false,
        Some(Value::String(marker)) if *marker == "fault" => true,
        Some(other) => panic!("{}: library is {other:?}", name(row)),
    }
}

fn expects_fault(row: &Value) -> bool {
    expected(row).get("fault").is_some() || library_faults(row)
}

fn assert_outcome(row: &Value, found: &Result<Value, Refusal>) {
    let name = name(row);
    let expected = expected(row);
    let differs = library_faults(row);
    match (
        expected.get("value"),
        expected.get("refusal"),
        expected.get("fault"),
        found,
    ) {
        (None, Some(Value::String(_)), None, Err(refusal)) if differs => {
            assert_eq!(
                refusal.kind(),
                Kind::Fault,
                "{name}: the library answers the recorded refusal with a fault, not with {refusal}"
            );
        }
        (_, _, _, found) if differs => {
            panic!("{name}: {found:?} against a fault beside the recorded {expected:?}")
        }
        (Some(value), None, None, Ok(found)) => assert_eq!(found, value, "{name}"),
        (None, Some(Value::String(sentence)), None, Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            assert_eq!(refusal.sentence(), &spoken(row, sentence), "{name}");
        }
        (None, None, Some(Value::String(_)), Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        }
        (_, _, _, found) => panic!("{name}: {found:?} against the recorded {expected:?}"),
    }
}

fn at<'a>(mut value: &'a Value, path: &[Value]) -> &'a Value {
    for key in path {
        value = members(value)
            .get_text(string(key))
            .unwrap_or_else(|| panic!("the result holds {key:?}"));
    }
    value
}

/// Returns the part of its refusal that `row` specifies under `asserted`, or `Ok(None)` when the
/// member is absent. Returns an error naming the row when the member is an empty text or no text.
fn asserted(row: &Value) -> Result<Option<&Text>, String> {
    match member(row, "asserted") {
        None => Ok(None),
        Some(Value::String(part)) if !part.is_empty() => Ok(Some(part)),
        Some(other) => Err(format!(
            "{}: asserted is a text that is not empty, not {other:?}",
            name(row)
        )),
    }
}

fn checked(row: &Value) -> Result<Value, Refusal> {
    let found = called(row);
    assert_outcome(row, &found);
    if let Some(asserted) = asserted(row).unwrap_or_else(|why| panic!("{why}")) {
        let refusal = found
            .as_ref()
            .expect_err("a row with an asserted part refuses");
        assert!(
            refusal.sentence().contains(&spoken(row, asserted)),
            "{}",
            name(row)
        );
    }
    for part in member(row, "part").map(items).unwrap_or_default() {
        let [path, value] = items(part) else {
            panic!("a part is a path and a value");
        };
        let result = found
            .as_ref()
            .expect("a row with a part of the report passes");
        assert_eq!(at(result, items(path)), value, "{}", name(row));
    }
    found
}

fn case(case: &str, count: usize) {
    let rows = of_case(case);
    assert_eq!(rows.len(), count, "{case}");
    for row in rows {
        let _outcome = checked(row);
    }
}

#[test]
fn a_lane_source_beside_the_delegated_acceptance_citation_has_two_homes() {
    case(
        "a_lane_source_beside_the_delegated_acceptance_citation_has_two_homes",
        4,
    );
}

#[test]
fn a_citation_under_another_kind_than_its_source_is_refused() {
    case(
        "a_citation_under_another_kind_than_its_source_is_refused",
        4,
    );
}

#[test]
fn a_row_may_cite_every_kind() {
    case("a_row_may_cite_every_kind", 1);
}

#[test]
fn a_citation_list_is_distinct_and_non_empty_under_a_known_kind() {
    case(
        "a_citation_list_is_distinct_and_non_empty_under_a_known_kind",
        3,
    );
}

#[test]
fn a_package_the_acceptance_record_judges_has_one_home() {
    case("a_package_the_acceptance_record_judges_has_one_home", 5);
}

#[test]
fn a_row_of_its_own_that_names_a_failure_class_keeps_a_kind() {
    case(
        "a_row_of_its_own_that_names_a_failure_class_keeps_a_kind",
        1,
    );
}

#[test]
fn sources_are_cited_known_and_of_a_kind() {
    case("sources_are_cited_known_and_of_a_kind", 12);
}

#[test]
fn the_acceptance_record_is_cited_only_by_its_own_delegated_class() {
    case(
        "the_acceptance_record_is_cited_only_by_its_own_delegated_class",
        7,
    );
}

#[test]
fn a_delegated_row_names_the_failure_class_its_acceptance_class_evidences() {
    case(
        "a_delegated_row_names_the_failure_class_its_acceptance_class_evidences",
        3,
    );
}

#[test]
fn the_failure_class_bindings_name_exactly_the_acceptance_classes() {
    case(
        "the_failure_class_bindings_name_exactly_the_acceptance_classes",
        2,
    );
}

/// The rows record the binding's refusal under the name of the program that wrote them, and the
/// library refuses under the tool's name.
const RECORDED_BINDS: &str = "readiness.py binds";
const BINDS: &str = "readiness binds";

/// `spoken` returns the sentence or part `recorded` of `row` as the library writes it: [`BINDS`]
/// where the rows open with [`RECORDED_BINDS`], and U+0378 where an `escaped` row holds its escape.
/// `spoken` copies the bytes behind that opening from the unescaped text.
fn spoken(row: &Value, recorded: &Text) -> Text {
    let written = unescaped(row, recorded);
    if !written.starts_with(&Text::from(RECORDED_BINDS)) {
        return written;
    }
    let mut named = Text::from(BINDS);
    named.push_range(&written, RECORDED_BINDS.len()..written.as_bytes().len());
    named
}

const UNBOUND: &str = "readiness binds failure classes to the acceptance classes ['actual-volume-loss', 'controller-reset', 'host-loss', 'process-kill', 'same-host-restart'], and the acceptance record holds ['actual-volume-loss', 'controller-reset', 'host-loss', 'same-host-restart']";

/// Seven rows record the binding's refusal, each opening with [`RECORDED_BINDS`], and [`BINDS`]
/// stands in the library's sentence alone, so [`spoken`] changes that one word of those seven
/// sentences. A class named with the recorded word behind the opening stays as written.
#[test]
fn an_acceptance_record_without_a_bound_class_is_refused_under_the_tool_s_name() {
    let row = row("the acceptance record without process-kill");
    let refusal = checked(row).expect_err("the acceptance record refuses");
    assert_eq!(refusal.sentence().to_string(), UNBOUND);
    assert_eq!(
        recorded_refusal(row),
        UNBOUND.replacen(BINDS, RECORDED_BINDS, 1)
    );
    let quoted = Text::from("readiness.py binds x, and the record holds ['readiness.py binds']");
    assert_eq!(
        spoken(row, &quoted).to_string(),
        "readiness binds x, and the record holds ['readiness.py binds']"
    );
    let inner = Text::from("the record holds ['readiness.py binds']");
    assert_eq!(spoken(row, &inner), inner);
    let recorded: Vec<String> = rows()
        .iter()
        .filter(|row| matches!(expected(row).get("refusal"), Some(Value::String(_))))
        .map(recorded_refusal)
        .collect();
    let binding = recorded
        .iter()
        .filter(|sentence| sentence.contains(RECORDED_BINDS))
        .inspect(|sentence| assert!(sentence.starts_with(RECORDED_BINDS), "{sentence}"))
        .count();
    assert_eq!(binding, 7);
    assert!(recorded.iter().all(|sentence| !sentence.contains(BINDS)));
}

#[test]
fn a_row_delegated_to_named_owners_cites_nothing_and_excludes_every_kind() {
    case(
        "a_row_delegated_to_named_owners_cites_nothing_and_excludes_every_kind",
        3,
    );
}

#[test]
fn a_failure_class_keeps_a_row_that_can_hold_its_evidence() {
    case("a_failure_class_keeps_a_row_that_can_hold_its_evidence", 3);
}

#[test]
fn a_kind_is_cited_or_excluded_never_both() {
    case("a_kind_is_cited_or_excluded_never_both", 6);
}

#[test]
fn every_failure_class_is_named_or_explained() {
    case("every_failure_class_is_named_or_explained", 12);
}

#[test]
fn class_and_source_names_are_lowercase_words_joined_by_hyphens() {
    case(
        "class_and_source_names_are_lowercase_words_joined_by_hyphens",
        10,
    );
}

#[test]
fn every_class_row_names_its_staging_evidence_or_exclusion() {
    case("every_class_row_names_its_staging_evidence_or_exclusion", 5);
}

#[test]
fn only_the_gameday_source_cites_a_package_id() {
    case("only_the_gameday_source_cites_a_package_id", 4);
}

#[test]
fn a_citation_of_a_package_needs_the_catalog() {
    case("a_citation_of_a_package_needs_the_catalog", 1);
}

#[test]
fn the_record_shape_kinds_and_version_are_fixed() {
    case("the_record_shape_kinds_and_version_are_fixed", 7);
}

#[test]
fn a_container_of_another_json_type_is_refused_by_its_own_rule() {
    case(
        "a_container_of_another_json_type_is_refused_by_its_own_rule",
        5,
    );
}

#[test]
fn a_rule_names_what_it_refuses_before_a_later_rule_can() {
    case("a_rule_names_what_it_refuses_before_a_later_rule_can", 3);
}

#[test]
fn a_tabletop_result_never_grades_a_staging_or_floor_item() {
    case("a_tabletop_result_never_grades_a_staging_or_floor_item", 2);
}

#[test]
fn an_absent_catalog_lists_no_package_and_keeps_its_gates_open() {
    case(
        "an_absent_catalog_lists_no_package_and_keeps_its_gates_open",
        1,
    );
}

fn control(site: &Value) -> &'static Value {
    row(
        string(member(site, "control").expect("the row names its control"))
            .to_str()
            .expect("a name"),
    )
}

fn inputs_of(row: &Value) -> [Option<&Value>; 6] {
    [
        "record",
        "files",
        "acceptance",
        "packages",
        "gamedays",
        "arguments",
    ]
    .map(|key| member(row, key))
}

fn differing(row: &Value, control: &Value) -> usize {
    inputs_of(row)
        .iter()
        .zip(inputs_of(control))
        .filter(|(row, control)| **row != *control)
        .count()
}

fn holds_to_its_control(row: &Value, passed: &mut BTreeSet<String>) {
    let control = control(row);
    assert_eq!(
        differing(row, control),
        1,
        "{} differs from its control in one input",
        name(row)
    );
    assert_eq!(
        member(row, "function"),
        member(control, "function"),
        "{}",
        name(row)
    );
    if passed.insert(name(control)) {
        assert!(checked(control).is_ok(), "{} passes", name(control));
    }
}

/// Each site is a line number of the reference program at the commit the rows file's head names as
/// `recorded.commit`, the same list the stored recorder asserts.
const SITES: [u64; 34] = [
    895, 896, 898, 907, 908, 912, 915, 916, 923, 924, 928, 930, 932, 934, 939, 940, 947, 950, 952,
    956, 959, 969, 973, 975, 978, 979, 981, 984, 986, 988, 990, 994, 996, 999,
];

#[test]
fn each_rule_site_refuses_alone_beside_a_control_that_passes() {
    let mut lines = Vec::new();
    let mut passed = BTreeSet::new();
    for row in rows().iter().filter(|row| member(row, "line").is_some()) {
        let refusal = checked(row).expect_err("a rule site refuses");
        assert_eq!(refusal.kind(), Kind::Refused, "{}", name(row));
        holds_to_its_control(row, &mut passed);
        lines.push(line_of(row).expect("a site names its line"));
    }
    lines.sort_unstable();
    assert_eq!(lines, SITES);
}

/// [`gameday_kind`] returns a catalog entry that reads as false as it stands, so a citation of an
/// empty object refuses with `{}` written where the kind stands, and a null entry names no package.
#[test]
fn a_catalog_entry_that_reads_as_false_is_its_own_kind() {
    case("a_catalog_entry_that_reads_as_false_is_its_own_kind", 12);
    let refused = |named: &str| {
        checked(row(named))
            .expect_err("a citation of the entry refuses")
            .sentence()
            .to_string()
    };
    assert!(refused("GD-9 of the catalog an empty object").contains("cites {} source gameday"));
    assert_eq!(
        checked(row("the kind of GD-9 as an empty object")),
        Ok(Value::Object(Object::new()))
    );
    assert!(
        refused("GD-9 of the catalog null").contains("names no package of the game-day catalog")
    );
}

#[test]
fn each_fault_fires_beside_a_control_that_passes() {
    let faults: Vec<_> = rows()
        .iter()
        .filter(|row| expects_fault(row) && member(row, "order").is_none())
        .collect();
    assert_eq!(faults.len(), 40);
    let mut passed = BTreeSet::new();
    for row in faults {
        let refusal = checked(row).expect_err("a fault row refuses");
        assert_eq!(refusal.kind(), Kind::Fault, "{}", name(row));
        holds_to_its_control(row, &mut passed);
    }
}

#[test]
fn a_row_that_passes_a_function_too_many_arguments_is_refused_before_its_call() {
    let mut row = row("the citation of a drill run under staging").clone();
    assert!(arguments(&row).is_ok());
    let mut extended = items(member(&row, "arguments").expect("the row's arguments")).to_vec();
    extended.push(Value::String(Text::from("extra")));
    let steps = Value::Array(vec![Value::Array(vec![
        Value::String(Text::from("set")),
        Value::Array(vec![Value::String(Text::from("arguments"))]),
        Value::Array(extended),
    ])]);
    apply(&mut row, &steps);
    assert!(arguments(&row).is_err());
}

#[test]
fn every_row_gives_the_recorded_outcome() {
    assert_eq!(rows().len(), 307);
    for row in rows() {
        let _outcome = checked(row);
    }
}

const NUMBER_ALONE: &str = "the acceptance record's classes a list of a number alone";

fn literal(text: &str) -> Value {
    crate::json::parse_unique(text).unwrap_or_else(|why| panic!("{text} is JSON: {why:?}"))
}

#[test]
fn acceptance_classes_of_a_number_alone_fault_beside_the_recorded_refusal() {
    let marked = rows_with("library");
    assert_eq!(marked.len(), 1);
    assert_eq!(name(marked[0]), NUMBER_ALONE);
    let (_, ctx) = inputs(marked[0]);
    assert_eq!(
        members(&ctx.acceptance).get("classes"),
        Some(&literal("[5]"))
    );
    assert!(recorded_refusal(marked[0]).ends_with(", and the acceptance record holds [5]"));
    let refusal = checked(marked[0]).expect_err("the library returns a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.sentence().to_string(),
        "a member of the acceptance record's classes is no text, so no sorted list names it"
    );
}

#[test]
#[should_panic(expected = "the library answers the recorded refusal with a fault")]
fn a_refusal_in_the_recorded_sentence_fails_a_row_marked_as_a_fault() {
    let row = row(NUMBER_ALONE);
    let sentence = Text::from(recorded_refusal(row).as_str());
    assert_outcome(row, &Err(Refusal::refused(sentence)));
}

#[test]
fn a_package_that_is_a_number_or_a_boolean_is_left_out_of_the_cited_ids() {
    let cited = |named: &str| {
        let found = checked(row(named)).expect("the citations are read");
        items(members(&found).get("cited").expect("the cited ids")).to_vec()
    };
    let recorded = cited("the recorded acceptance record's citations");
    let without: Vec<Value> = recorded
        .iter()
        .filter(|id| *string(id) != "CR-1")
        .cloned()
        .collect();
    assert_eq!(without.len() + 1, recorded.len());
    let path = ["classes", "controller-reset", "package"].map(|key| Value::String(Text::from(key)));
    for (form, package) in [("a number", "5"), ("true", "true")] {
        let named = format!("the citations with a package that is {form}");
        let row = row(&named);
        let (_, ctx) = inputs(row);
        assert_eq!(at(&ctx.acceptance, &path), &literal(package), "{named}");
        assert_eq!(
            member(row, "kept"),
            Some(&literal(&format!("[{package}]"))),
            "{named}"
        );
        assert_eq!(cited(&named), without, "{named}");
    }
    assert_eq!(rows_with("kept").len(), 2);
}

#[test]
fn acceptance_cited_gives_the_recorded_pair_over_the_recorded_acceptance_record() {
    let ctx = context(top());
    assert!(
        ctx.acceptance_cited
            .ids
            .contains(&Text::from(CYCLES_RECORD))
    );
    assert_eq!(acceptance_cited(&ctx.acceptance), Ok(ctx.acceptance_cited));
    let cycles = called(row("the citations with cycles holding no records")).expect("passes");
    let cited = items(members(&cycles).get("cited").expect("the cited ids"));
    assert!(!cited.iter().any(|id| *string(id) == CYCLES_RECORD));
}

const CYCLES_RECORD: &str = "warm-cycle-histories-judge-four-verdicts-and-conserve-at-the-boundary";

#[test]
fn gameday_kind_reads_the_kind_of_the_entry_s_mode() {
    for (named, kind) in [
        ("the kind of GD-9", Value::String(Text::from("staging"))),
        ("the kind of GD-11", Value::String(Text::from("rehearsal"))),
        ("the kind of GD-1", Value::String(Text::from("staging"))),
        (
            "the kind of GD-9 of the mode tabletop",
            Value::String(Text::from("rehearsal")),
        ),
        ("the kind of GD-99", Value::Null),
        ("the kind of GD-9 with no catalog", Value::Null),
    ] {
        assert_eq!(checked(row(named)), Ok(kind), "{named}");
    }
}

#[test]
fn the_rows_file_names_the_context_file_its_digest_and_its_commit() {
    let digest = members(ROWS_FILE.get("recorded").expect("the rows file's head"))
        .get("context_sha256")
        .map(string)
        .expect("the head names a digest")
        .to_string();
    let other = ROWS.replacen(&digest, &"0".repeat(64), 1);
    assert!(admitted_rows(ROWS, CONTEXT).is_ok());
    assert!(admitted_rows(&other, CONTEXT).is_err());
    let head = members(ROWS_FILE.get("recorded").expect("the rows file's head"));
    assert_eq!(head.get("python").map(string), Some(&Text::from("3.9.25")));
    assert!(
        head.get("command")
            .map(string)
            .is_some_and(|command| !command.is_empty())
    );
}

fn rows_with(key: &str) -> Vec<&'static Value> {
    rows()
        .iter()
        .filter(|row| member(row, key).is_some())
        .collect()
}

fn recorded_refusal(row: &Value) -> String {
    match expected(row).get("refusal") {
        Some(Value::String(sentence)) => sentence.to_string(),
        other => panic!("{} records a refusal, not {other:?}", name(row)),
    }
}

fn line(row: &Value, key: &str, value: &Value) -> Result<u64, String> {
    let read = match value {
        Value::Integer(line) => line.to_string().parse().ok().filter(|line| *line > 0),
        _ => None,
    };
    read.ok_or_else(|| format!("{}: {key} names a line, not {value:?}", name(row)))
}

/// The tag `key` of `row`: a pair of lines under `order`, and one line under any other key.
fn tag(row: &Value, key: &str) -> Result<Vec<u64>, String> {
    let value = member(row, key).ok_or_else(|| format!("{} holds no {key}", name(row)))?;
    match (key, value) {
        ("order", Value::Array(pair)) if pair.len() == 2 => {
            pair.iter().map(|each| line(row, key, each)).collect()
        }
        ("order", other) => Err(format!(
            "{}: order is a pair of lines, not {other:?}",
            name(row)
        )),
        (_, value) => Ok(vec![line(row, key, value)?]),
    }
}

fn tags(key: &str) -> Vec<Vec<u64>> {
    let mut tags: Vec<Vec<u64>> = rows_with(key)
        .iter()
        .map(|row| tag(row, key).unwrap_or_else(|why| panic!("{why}")))
        .collect();
    tags.sort();
    tags
}

#[test]
fn a_tag_of_another_shape_than_its_key_takes_is_refused() {
    let tagged = |named: &str, key: &str, written: &str| {
        let mut row = row(named).clone();
        apply(
            &mut row,
            &literal(&format!(r#"[["set", ["{key}"], {written}]]"#)),
        );
        tag(&row, key)
    };
    let ordered = "host-loss cites the drill source with an empty item under simulation";
    assert_eq!(tagged(ordered, "order", "[895, 952]"), Ok(vec![895, 952]));
    for written in [
        "[895, [952]]",
        "[[895, 952]]",
        "[895]",
        "[895, 952, 952]",
        "895",
        "[0, 952]",
        "[-895, 952]",
        r#"["895", 952]"#,
    ] {
        assert!(tagged(ordered, "order", written).is_err(), "{written}");
    }
    let walked = "host-loss cites a drill run under model and a cycles run under simulation";
    for key in ["walked", "listed"] {
        assert_eq!(tagged(walked, key, "898"), Ok(vec![898]));
        for written in ["[898]", "0", "-898", r#""898""#, "null"] {
            assert!(tagged(walked, key, written).is_err(), "{key} {written}");
        }
    }
}

const ORDERS: [[u64; 2]; 41] = [
    [895, 952],
    [896, 898],
    [898, 907],
    [898, 947],
    [907, 908],
    [907, 914],
    [908, 915],
    [908, 916],
    [924, 928],
    [928, 930],
    [930, 932],
    [932, 934],
    [934, 939],
    [939, 940],
    [940, 888],
    [940, 898],
    [940, 947],
    [950, 952],
    [966, 969],
    [966, 973],
    [969, 973],
    [969, 973],
    [969, 973],
    [975, 978],
    [975, 978],
    [975, 984],
    [975, 984],
    [975, 984],
    [978, 979],
    [979, 981],
    [981, 984],
    [984, 924],
    [984, 986],
    [986, 988],
    [988, 990],
    [990, 994],
    [994, 996],
    [994, 1008],
    [996, 999],
    [996, 1008],
    [999, 1008],
];

const LISTS: [u64; 10] = [939, 939, 981, 981, 984, 986, 988, 994, 996, 999];

const WALKS: [u64; 10] = [898, 898, 898, 915, 915, 932, 934, 975, 975, 990];

#[test]
fn the_rows_file_tags_the_orders_lists_and_walks_the_recorder_wrote() {
    assert_eq!(tags("order"), ORDERS.map(Vec::from).to_vec());
    assert_eq!(tags("listed"), LISTS.map(|line| vec![line]).to_vec());
    assert_eq!(tags("walked"), WALKS.map(|line| vec![line]).to_vec());
    for row in rows_with("order") {
        if member(row, "asserted").is_some() {
            tagged_refusal(row).unwrap_or_else(|why| panic!("{why}"));
        } else {
            assert!(expected(row).get("fault").is_some(), "{}", name(row));
        }
    }
    for row in rows_with("listed") {
        assert!(recorded_refusal(row).contains("', '"), "{}", name(row));
        tagged_refusal(row).unwrap_or_else(|why| panic!("{why}"));
    }
    for row in rows_with("walked") {
        tagged_refusal(row).unwrap_or_else(|why| panic!("{why}"));
    }
    for named in [
        "isolated-live-owner cites a cycles run",
        "host-loss renamed after a record the acceptance record cites",
        "host-loss cites a package id of the acceptance record under model",
        "host-loss cites a drill run, a package id and a cycles run under simulation",
        "host-loss cites a cycles run under store and a package id under model",
    ] {
        recorded_refusal(row(named));
    }
}

fn tagged_refusal(row: &Value) -> Result<(), String> {
    let part = asserted(row)?
        .ok_or_else(|| format!("{}: a tagged refusal asserts a part of it", name(row)))?;
    if recorded_refusal(row).contains(&part.to_string()) {
        Ok(())
    } else {
        Err(format!("{}: the refusal lacks {part}", name(row)))
    }
}

const WALKED: &str = "host-loss cites a drill run under model and a cycles run under simulation";

#[test]
#[should_panic(
    expected = "host-loss cites a drill run under model and a cycles run under simulation: asserted is a text that is not empty, not Null"
)]
fn an_asserted_member_that_is_no_text_is_refused_by_the_row_s_name() {
    let edited = |steps: &str| {
        let mut row = row(WALKED).clone();
        apply(&mut row, &literal(steps));
        row
    };
    assert!(matches!(asserted(row(WALKED)), Ok(Some(part)) if !part.is_empty()));
    assert!(checked(row(WALKED)).is_err());
    assert_eq!(tagged_refusal(row(WALKED)), Ok(()));
    let absent = edited(r#"[["drop", ["asserted"]]]"#);
    assert_eq!(asserted(&absent), Ok(None));
    assert!(checked(&absent).is_err());
    assert!(tagged_refusal(&absent).is_err());
    let other = edited(r#"[["set", ["asserted"], "class host-loss cites drill:run-1"]]"#);
    assert!(tagged_refusal(&other).is_err());
    for written in ["null", "5", "true", r#"["x"]"#, "{}", r#""""#] {
        let row = edited(&format!(r#"[["set", ["asserted"], {written}]]"#));
        let refused = asserted(&row).expect_err(written);
        assert!(
            refused.starts_with(&format!("{WALKED}: asserted is a text that is not empty")),
            "{written}: {refused}"
        );
        assert_eq!(tagged_refusal(&row), Err(refused), "{written}");
    }
    let _refused = checked(&edited(r#"[["set", ["asserted"], null]]"#));
}

const ABSENT_NAME: &str = "malformed readiness record: class census-full cites dril:run-9, whose source dril is not in the source table";

const OTHER_KIND: &str = "malformed readiness record: class census-full cites rehearsal source drill under staging: a kind cell credits only its own evidence kind";

/// Each row differs from the control it names in one input: the cited name, which the table lacks
/// beside a source of the cell's kind, or the declared kind of a source that holds no owner. The
/// control passes, and the row refuses with the sentence of the rule that reads that input.
#[test]
fn a_citation_of_an_absent_name_or_of_another_kind_refuses_beside_the_control_that_passes() {
    let absent = [
        "the citation of a dril run over a table that holds drill between two rehearsal sources",
        "census-full as a class row citing a dril run over a table that holds drill between two rehearsal sources",
    ];
    let unowned = [
        "the citation of a drill run whose source holds no owner and is of the kind rehearsal",
        "census-full as a class row citing a drill source that holds no owner and is of the kind rehearsal",
    ];
    let mut passed = BTreeSet::new();
    for (rows, sentence) in [(absent, ABSENT_NAME), (unowned, OTHER_KIND)] {
        for named in rows {
            let row = row(named);
            let (record, _) = inputs(row);
            let sources = members(record.get("sources").expect("the record holds sources"));
            let drill = members(sources.get("drill").expect("the table holds drill"));
            if sentence == ABSENT_NAME {
                assert!(sources.get("dril").is_none(), "{named}");
                assert_eq!(drill.get("kind"), Some(&literal(r#""staging""#)), "{named}");
            } else {
                assert!(drill.get("owner").is_none(), "{named}");
            }
            let refusal = checked(row).expect_err("the citation refuses");
            assert_eq!(refusal.kind(), Kind::Refused, "{named}");
            assert_eq!(refusal.sentence().to_string(), sentence, "{named}");
            holds_to_its_control(row, &mut passed);
        }
    }
    assert_eq!(passed.len(), 4);
}

#[test]
fn delegated_evidence_equals_its_own_citations_in_any_member_order() {
    assert_eq!(
        checked(row(
            "host-loss lists its delegated evidence in reverse order"
        )),
        checked(row("the base record"))
    );
}

#[test]
fn an_exclusion_of_every_kind_in_reverse_order_reads_as_in_the_order_of_the_kinds() {
    assert_eq!(
        checked(row(
            "isolated-live-owner excludes every kind in reverse order"
        )),
        checked(row("the base record"))
    );
    for (reversed, ordered) in [
        (
            "isolated-live-owner-fleet excludes every kind in reverse order",
            "isolated-live-owner-fleet excludes every kind",
        ),
        (
            "observed-deposition delegated away and excluding every kind in reverse order",
            "observed-deposition delegated away and excluding every kind",
        ),
    ] {
        assert_eq!(checked(row(reversed)), checked(row(ordered)), "{reversed}");
    }
}

/// The library's `repr` writes U+0378 as the code point, so each refusal holds U+0378 where the
/// recorded sentence holds its escape.
#[test]
fn a_code_point_unassigned_in_unicode_13_is_written_as_it_is() {
    let rows = rows_with("escaped");
    assert_eq!(rows.len(), 4);
    for row in rows {
        let refusal = checked(row).expect_err("the row refuses");
        let Some(Value::String(recorded)) = expected(row).get("refusal") else {
            panic!("{} records a refusal", name(row));
        };
        assert_ne!(&unescaped(row, recorded), recorded, "{}", name(row));
        assert!(
            refusal.sentence().to_string().contains('\u{378}'),
            "{}",
            name(row)
        );
    }
    let literal = checked(row(
        "the citation of a drill run whose source kind lists an escape and an unassigned code point",
    ))
    .expect_err("the row refuses");
    assert!(
        literal
            .sentence()
            .to_string()
            .contains("['\\\\u0378', 'x\u{378}']")
    );
}

const ESCAPE: &str = "\\u0378";

fn unescaped(row: &Value, sentence: &Text) -> Text {
    match member(row, "escaped").map(items) {
        None => sentence.clone(),
        Some([escape, code]) if *string(escape) == ESCAPE && *string(code) == "\u{378}" => {
            let mut rest = sentence
                .to_str()
                .expect("the sentence of an escaped row is Unicode");
            let mut written = String::new();
            let mut backslashes = 0;
            while let Some(next) = rest.chars().next() {
                if backslashes % 2 == 0 && rest.starts_with(ESCAPE) {
                    written.push('\u{378}');
                    rest = &rest[ESCAPE.len()..];
                    backslashes = 0;
                    continue;
                }
                backslashes = if next == '\\' { backslashes + 1 } else { 0 };
                written.push(next);
                rest = &rest[next.len_utf8()..];
            }
            Text::from(written.as_str())
        }
        Some(other) => panic!("the escape of U+0378 and its code point, not {other:?}"),
    }
}

#[test]
fn the_report_lists_unrun_kinds_in_evidence_order_from_each_form_of_list() {
    for form in ["a list", "a text", "an object out of order"] {
        let named = format!("host-loss of the acceptance record lists its unrun kinds as {form}");
        let report = checked(row(&named)).expect("the row passes");
        let unrun = at(
            &report,
            &[
                Value::String(Text::from("classes")),
                Value::String(Text::from("host-loss")),
            ],
        );
        let unrun = members(unrun)
            .get("unrun")
            .expect("a delegated row lists unrun kinds");
        assert_eq!(
            unrun,
            &Value::Array(vec![
                Value::String(Text::from("model")),
                Value::String(Text::from("store"))
            ]),
            "{named}"
        );
    }
    let number = row("host-loss of the acceptance record lists its unrun kinds as a number");
    assert_eq!(
        checked(number).map_err(|refusal| refusal.kind()),
        Err(Kind::Fault)
    );
}
