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

fn called(row: &Value) -> Result<Value, Refusal> {
    let (record, ctx) = inputs(row);
    let arguments: Vec<&Text> = member(row, "arguments")
        .map(|arguments| items(arguments).iter().map(string).collect())
        .unwrap_or_default();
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

fn assert_outcome(row: &Value, found: &Result<Value, Refusal>) {
    let name = name(row);
    let expected = expected(row);
    match (
        expected.get("value"),
        expected.get("refusal"),
        expected.get("fault"),
        found,
    ) {
        (Some(value), None, None, Ok(found)) => assert_eq!(found, value, "{name}"),
        (None, Some(Value::String(sentence)), None, Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            assert_eq!(refusal.sentence(), &unescaped(row, sentence), "{name}");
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

fn checked(row: &Value) -> Result<Value, Refusal> {
    let found = called(row);
    assert_outcome(row, &found);
    if let Some(Value::String(asserted)) = member(row, "asserted") {
        let refusal = found
            .as_ref()
            .expect_err("a row with an asserted part refuses");
        assert!(
            refusal.sentence().contains(&unescaped(row, asserted)),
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

const SITES: [u64; 34] = [
    895, 896, 898, 907, 908, 912, 915, 916, 923, 924, 928, 930, 932, 934, 939, 940, 947, 950, 952,
    956, 959, 969, 973, 975, 978, 979, 981, 984, 986, 988, 990, 994, 996, 999,
];

#[test]
fn each_rule_site_refuses_alone_beside_a_control_that_passes() {
    let mut lines = Vec::new();
    for row in rows().iter().filter(|row| member(row, "line").is_some()) {
        let refusal = checked(row).expect_err("a rule site refuses");
        assert_eq!(refusal.kind(), Kind::Refused, "{}", name(row));
        let control = control(row);
        let differing = inputs_of(row)
            .iter()
            .zip(inputs_of(control))
            .filter(|(site, control)| **site != *control)
            .count();
        assert_eq!(
            differing,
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
        assert!(checked(control).is_ok(), "{} passes", name(control));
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
        .filter(|row| expected(row).get("fault").is_some())
        .collect();
    assert_eq!(faults.len(), 36);
    for row in faults {
        let refusal = checked(row).expect_err("a fault row refuses");
        assert_eq!(refusal.kind(), Kind::Fault, "{}", name(row));
        assert!(
            checked(control(row)).is_ok(),
            "{} passes",
            name(control(row))
        );
    }
}

#[test]
fn every_row_gives_the_recorded_outcome() {
    assert_eq!(rows().len(), 249);
    for row in rows() {
        let _outcome = checked(row);
    }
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
    let _outcome = checked(row(
        "the citations with cycles holding a number among its records",
    ));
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

#[test]
fn partition_cuts_at_the_first_separator() {
    let cut = |text: &str, separator| {
        let (head, tail) = partition(&Text::from(text), separator);
        (head.to_string(), tail.to_string())
    };
    assert_eq!(cut("drill:run:9", ':'), ("drill".into(), "run:9".into()));
    assert_eq!(cut("drill", ':'), ("drill".into(), String::new()));
    assert_eq!(cut(":", ':'), (String::new(), String::new()));
    assert_eq!(cut("é:ü/x", '/'), ("é:ü".into(), "x".into()));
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

#[test]
fn of_two_rules_broken_the_one_the_script_checks_first_refuses() {
    let rows = rows_with("order");
    assert_eq!(rows.len(), 23);
    for row in rows {
        recorded_refusal(row);
    }
}

#[test]
fn a_list_in_a_sentence_keeps_the_order_the_script_writes() {
    let rows = rows_with("listed");
    assert_eq!(rows.len(), 10);
    for row in rows {
        assert!(recorded_refusal(row).contains("', '"), "{}", name(row));
    }
}

#[test]
fn the_sources_and_the_kinds_of_a_row_are_walked_in_document_order() {
    let rows = rows_with("walked");
    assert_eq!(rows.len(), 4);
    for row in rows {
        recorded_refusal(row);
    }
}

#[test]
fn a_delegated_row_passes_every_citation_but_its_own_through_one_home() {
    for named in [
        "isolated-live-owner cites a cycles run",
        "host-loss renamed after a record the acceptance record cites",
        "host-loss cites a package id of the acceptance record under model",
        "host-loss cites a drill run, a cycles run and a package id under simulation",
    ] {
        checked(row(named)).expect_err("the row refuses");
    }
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
fn the_report_keeps_each_list_in_the_order_the_script_builds() {
    checked(row("a report whose lists keep their own orders")).expect("the row passes");
}

/// The library's `repr` writes U+0378 as the code point, so each refusal holds U+0378 where the
/// recorded sentence holds its escape.
#[test]
fn a_code_point_unassigned_in_unicode_13_is_written_as_it_is() {
    let rows = rows_with("escaped");
    assert_eq!(rows.len(), 3);
    for row in rows {
        let refusal = checked(row).expect_err("the row refuses");
        assert!(
            refusal.sentence().to_string().contains('\u{378}'),
            "{}",
            name(row)
        );
        assert!(
            !refusal.sentence().to_string().contains("\\u0378"),
            "{}",
            name(row)
        );
    }
}

fn unescaped(row: &Value, sentence: &Text) -> Text {
    match member(row, "escaped").map(items) {
        Some([escape, code]) => sentence.replace(string(escape), string(code)),
        Some(other) => panic!("an escape and its code point, not {other:?}"),
        None => sentence.clone(),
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
