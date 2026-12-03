//! Each row of `class_recorded.json` holds a function, the edits a case applies to the recorded
//! world of [`class_support`](super::super::class_support), the arguments and the outcome that the
//! recorded command read from the script: a `result`, or the class of the exception it `raised`,
//! which the library gives as a fault. A row's `name` starts with its `function` and a `/`. `alike`
//! marks a row whose outcome equals that of the row its `control` names, and `stated` a row where
//! the library's outcome differs from the script's: `fault` where the library faults, `unassigned`
//! where a reason keeps a code point that Unicode 13.0 leaves unassigned.

use super::{judge_class, member_row, quantitative_gaps};
use crate::acceptance::class_support::{WIDE_ROWS, lifted, recorded, world};
use crate::acceptance::context_support::names_context;
use crate::acceptance::{check_class, check_source};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::measurement_frame::RecordKind;
use crate::measurement_frame::edits_support::string as text;
use crate::measurement_frame::numbers_support::word;
use crate::measurement_frame::test_support::{items as list, members as object};
use crate::text::Text;

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    object(value)
        .get(key)
        .unwrap_or_else(|| panic!("{key} is absent from {value:?}"))
}

fn rows() -> &'static [Value] {
    match recorded().get("rows") {
        Some(Value::Array(rows)) => rows,
        _ => panic!("the recorded document holds its rows"),
    }
}

fn name(row: &Value) -> &str {
    word(field(row, "name"))
}

fn function(row: &Value) -> &str {
    let function = word(field(row, "function"));
    match name(row).split_once('/') {
        Some((prefix, _)) if prefix == function => function,
        _ => panic!("the row {} is no row of {function}", name(row)),
    }
}

fn row_named(wanted: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == wanted)
        .unwrap_or_else(|| panic!("no row is named {wanted}"))
}

fn class_of<'r>(record: &'r Object, name: &Text) -> &'r Object {
    let classes = object(record.get("classes").expect("the record holds its classes"));
    object(
        classes
            .get_text(name)
            .expect("the record holds the named class"),
    )
}

fn read(row: &Value) -> Result<Value, Refusal> {
    let world = world(list(field(row, "edits")));
    let arguments = field(row, "arguments");
    let argument = |key: &str| field(arguments, key);
    let document = |kind| world.ctx.records.get(kind).document();
    match function(row) {
        "quantitative_gaps" => quantitative_gaps(&world.ctx)
            .map(|gaps| Value::Array(gaps.into_iter().map(Value::String).collect())),
        "member_row" => member_row(
            text(argument("member")),
            class_of(&world.record, text(argument("class"))),
            world
                .evidence
                .comparisons
                .get_text(text(argument("comparison"))),
            document(RecordKind::Policy),
            document(RecordKind::Frame),
            text(argument("revision")),
        )
        .map(Value::Object),
        "judge_class" => {
            let name = text(argument("name"));
            judge_class(
                name,
                class_of(&world.record, name),
                &world.record,
                &world.ctx,
                &world.evidence,
                &world.ids,
                text(argument("revision")),
                matches!(argument("preserved"), Value::Bool(true)),
            )
            .map(Value::Object)
        }
        other => panic!("no function for the row {other:?}"),
    }
}

fn outcome(row: &Value) -> Result<Value, Kind> {
    read(row).map_err(|refusal| refusal.kind())
}

fn recorded_outcome(row: &Value) -> Result<&Value, &Text> {
    match (object(row).get("result"), object(row).get("raised")) {
        (Some(result), None) => Ok(result),
        (None, Some(raised)) => Err(text(raised)),
        _ => panic!("the row {} holds one of result and raised", name(row)),
    }
}

fn stated(row: &Value) -> Option<&str> {
    object(row).get("stated").map(word)
}

/// `identical` compares two values member by member in order, a float by its bits and every NaN
/// alike, so a reordered object or a signed zero differs.
fn identical(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Float(left), Value::Float(right)) => {
            left.to_bits() == right.to_bits() || (left.is_nan() && right.is_nan())
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(l, r)| identical(l, r))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|((lk, lv), (rk, rv))| lk == rk && identical(lv, rv))
        }
        _ => left == right,
    }
}

fn differences(row: &Value, control: &Value) -> usize {
    let (edits, control_edits) = (list(field(row, "edits")), list(field(control, "edits")));
    let changed = edits
        .iter()
        .zip(control_edits)
        .filter(|(edit, other)| !identical(edit, other))
        .count();
    let arguments = object(field(row, "arguments"));
    let control_arguments = object(field(control, "arguments"));
    let argued = arguments
        .iter()
        .filter(|(key, value)| {
            control_arguments
                .get_text(key)
                .is_none_or(|held| !identical(value, held))
        })
        .count();
    let unshared = control_arguments
        .iter()
        .filter(|(key, _)| arguments.get_text(key).is_none())
        .count();
    changed + edits.len().abs_diff(control_edits.len()) + argued + unshared
}

fn same_outcome<T: PartialEq>(left: &Result<&Value, T>, right: &Result<&Value, T>) -> bool {
    match (left, right) {
        (Ok(left), Ok(right)) => identical(left, right),
        (Err(left), Err(right)) => left == right,
        _ => false,
    }
}

#[test]
fn each_row_gives_the_recorded_object_and_a_fault_where_the_script_raised() {
    let mut wrong = Vec::new();
    for row in rows().iter().filter(|row| stated(row).is_none()) {
        let found = outcome(row);
        let agrees = match (&found, recorded_outcome(row)) {
            (Ok(value), Ok(result)) => identical(value, result),
            (Err(kind), Err(_)) => *kind == Kind::Fault,
            _ => false,
        };
        if !agrees {
            wrong.push(format!("{}: {found:?}", name(row)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let names: std::collections::BTreeSet<&str> = rows().iter().map(name).collect();
    assert_eq!((rows().len(), names.len()), (240, 240), "rows and names");
}

#[test]
fn each_stated_row_gives_an_outcome_of_its_own_beside_the_scripts() {
    let stated_rows: Vec<(&str, &str)> = rows()
        .iter()
        .filter_map(|row| stated(row).map(|kind| (name(row), kind)))
        .collect();
    assert_eq!(
        stated_rows,
        [
            ("quantitative_gaps/power-unassigned", "unassigned"),
            ("member_row/frame-number", "fault"),
            ("judge_class/package-citation-null-package", "fault"),
            ("judge_class/controller-reset-member-number", "fault"),
            ("judge_class/comparison-citation-null-frame", "fault"),
            ("judge_class/lane-blocked-nan", "fault"),
            ("judge_class/budget-row-frame-number", "fault"),
        ]
    );
    for (row, kind) in stated_rows {
        let row = row_named(row);
        let script = recorded_outcome(row).expect("the script returns an object");
        if kind == "fault" {
            assert_eq!(outcome(row), Err(Kind::Fault), "{}", name(row));
            continue;
        }
        let found = outcome(row).expect("the library returns the gaps");
        let written = Value::String(Text::from("power ['\u{378}'] is provisional"));
        assert!(identical(&found, &Value::Array(vec![written])), "{found:?}");
        assert!(!identical(&found, script));
    }
}

#[test]
fn each_row_differs_from_its_control_at_one_place_and_in_outcome_unless_alike() {
    let mut wrong = Vec::new();
    for row in rows() {
        let Some(control) = object(row).get("control") else {
            assert!(
                recorded_outcome(row).is_ok(),
                "the faulting row {} names a control",
                name(row)
            );
            continue;
        };
        let control = row_named(word(control));
        assert_eq!(function(row), function(control), "{}", name(row));
        let count = differences(row, control);
        let alike = matches!(object(row).get("alike"), Some(Value::Bool(true)));
        let recorded_alike = same_outcome(&recorded_outcome(row), &recorded_outcome(control));
        let (found, other) = (outcome(row), outcome(control));
        let library_alike = same_outcome(&found.as_ref(), &other.as_ref());
        if count != 1
            || recorded_alike != alike
            || (stated(row).is_none() && library_alike != alike)
        {
            wrong.push(format!(
                "{} against {}: {count} differences, alike {library_alike}, recorded alike \
                 {recorded_alike}",
                name(row),
                name(control)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_document_names_its_recording_and_the_context_it_lifted() {
    let (first, head) = recorded()
        .iter()
        .next()
        .expect("the document holds members");
    assert_eq!(*first, "recorded");
    let commit = word(field(head, "commit"));
    assert!(
        commit.len() == 40
            && commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "{commit}"
    );
    for key in ["python", "command"] {
        assert!(!text(field(head, key)).is_empty(), "{key}");
    }
    names_context(recorded());
    let world = recorded()
        .get("world")
        .expect("the document holds its world");
    let rows = object(field(world, "rows"));
    assert_eq!(rows.len(), WIDE_ROWS.len());
    for &(column, fields) in WIDE_ROWS {
        let mut wanted = fields.to_vec();
        wanted.sort_unstable();
        let held: Vec<&str> = list(rows.get(column).expect("each column"))
            .iter()
            .map(word)
            .collect();
        assert_eq!(held, wanted, "{column}");
    }
}

#[test]
fn the_lifted_pair_checks_under_the_wide_rows_and_not_under_the_record_rows() {
    let (record, ctx) = lifted();
    let sources = object(record.get("sources").expect("the record holds its sources"));
    let mut owner = Object::new();
    for (name, source) in sources.iter() {
        check_source(name, source, &record, &ctx, &mut owner).expect("each lifted source checks");
    }
    let classes = object(record.get("classes").expect("the record holds its classes"));
    for (name, class) in classes.iter() {
        check_class(name, class, &record, &ctx).expect("each lifted class checks");
    }
    let mut narrow = ctx.clone();
    narrow.rows = crate::acceptance::ROWS;
    let host_loss = classes
        .get("host-loss")
        .expect("the lifted record holds host loss");
    let refusal = check_class(&Text::from("host-loss"), host_loss, &record, &narrow)
        .expect_err("the record rows read first_safe_hit under progress alone");
    assert_eq!(refusal.kind(), Kind::Refused);
}

#[test]
fn the_lifted_host_loss_passes_every_column_and_each_demotion_beside_it_holds_it_open() {
    let passing = recorded_outcome(row_named("judge_class/host-loss")).expect("an object");
    assert_eq!(word(field(passing, "verdict")), "pass");
    for (column, judged) in object(field(passing, "columns")).iter() {
        for part in ["structural", "quantitative"] {
            let verdict = word(field(field(judged, part), "verdict"));
            assert!(
                matches!(verdict, "pass" | "none"),
                "{column:?} {part} {verdict}"
            );
        }
    }
    for demoted in [
        "unpreserved",
        "structural-handoff",
        "kind-cites-nothing",
        "kind-cites-empty",
        "no-comparison",
        "comparison-missing",
        "comparison-row-failed",
        "gap-class-list",
        "gap-envelope",
        "gap-population",
        "gap-alpha",
        "gap-power",
        "no-budget",
        "no-percentile",
        "lane-refused",
    ] {
        let row = row_named(&format!("judge_class/{demoted}"));
        let found = outcome(row).expect("the library returns an object");
        assert_ne!(word(field(&found, "verdict")), "pass", "{demoted}");
    }
}

#[test]
fn a_fault_names_the_member_and_its_holder() {
    for (row, sentence) in [
        (
            "quantitative_gaps/absent-class-list",
            "the class judgment reads member 'class_list' of the policy, which is no object or holds \
             no such member",
        ),
        (
            "member_row/frame-number",
            "the class judgment reads the class's frame class as a text: 5",
        ),
        (
            "member_row/h-gate-array",
            "the class judgment reads member 'verdict' of the receipt's hit_gate, which is no object \
             or holds no such member",
        ),
        (
            "member_row/h-missing-receipt-array",
            "the class judgment reads the comparison receipt as an object",
        ),
        (
            "judge_class/judge-of-none",
            "the source components names a judge that is none of obligation, package and comparison",
        ),
        (
            "judge_class/citation-of-no-source",
            "the class judgment reads member 'nosuch' of the record's sources, which is no object or \
             holds no such member",
        ),
        (
            "judge_class/package-citation-null-package",
            "the class judgment reads the class's package as a text: None",
        ),
        (
            "judge_class/comparison-citation-null-frame",
            "the class judgment reads the class's frame class as a text: None",
        ),
        (
            "judge_class/controller-reset-member-number",
            "the class judgment reads a quantitative member as a text: 5",
        ),
        (
            "judge_class/quantitative-column-null",
            "the class judgment iterates a column's quantitative members, which is no text, array or \
             object",
        ),
        (
            "judge_class/package-array",
            "the class judgment looks up an array or an object among the keys of the packages",
        ),
        (
            "judge_class/sizing-scenario-number",
            "the class judgment reads a sizing scenario as an object",
        ),
        (
            "judge_class/budget-row-frame-number",
            "the class judgment reads the class's frame class for its budget row as a text: 1",
        ),
        (
            "judge_class/citation-number",
            "the class judgment reads a citation as a text: 1",
        ),
        (
            "judge_class/citation-array",
            "the class judgment reads a citation as a text: an array",
        ),
        (
            "judge_class/no-members-absent-budget-row",
            "the class judgment reads member 'warm-takeover' of the policy's budgets, which is no \
             object or holds no such member",
        ),
        (
            "judge_class/absent-comparison-identities",
            "the class judgment reads member 'comparisons' of the identities, which is no object or \
             holds no such member",
        ),
        (
            "member_row/f-absent-budget",
            "the class judgment reads member 'budget_ms' of the policy's f, which is no object or \
             holds no such member",
        ),
        (
            "member_row/h-absent-frame-gate",
            "the class judgment reads member 'hit_gate' of the frame, which is no object or holds no \
             such member",
        ),
        (
            "member_row/h-absent-h",
            "the class judgment reads member 'h' of the policy, which is no object or holds no such \
             member",
        ),
        (
            "member_row/h-empty-frame",
            "the class judgment reads member '' of the policy's budgets, which is no object or holds \
             no such member",
        ),
        (
            "member_row/sustained-absent-readiness",
            "the policy holds no readiness",
        ),
        (
            "member_row/sustained-absent-band",
            "the policy's readiness holds no fill_band",
        ),
        (
            "judge_class/no-members-absent-budgets",
            "the class judgment reads member 'budgets' of the policy, which is no object or holds no \
             such member",
        ),
        (
            "judge_class/no-members-absent-class-list",
            "the class judgment reads member 'class_list' of the policy, which is no object or holds \
             no such member",
        ),
        (
            "judge_class/absent-qualification",
            "the class judgment reads member 'qualification' of the manifest, which is no object or \
             holds no such member",
        ),
        (
            "judge_class/absent-preservation",
            "the class judgment reads member 'preservation' of the qualification, which is no object \
             or holds no such member",
        ),
        (
            "judge_class/evidence-array",
            "the class judgment reads the class's evidence as an object",
        ),
        (
            "judge_class/comparison-identities-array",
            "the class judgment reads the identities as an object",
        ),
        (
            "judge_class/cr-absent-comparison-identities",
            "the class judgment reads member 'comparisons' of the identities, which is no object or \
             holds no such member",
        ),
        (
            "judge_class/cr-sizing-array",
            "the class judgment reads the sizing evaluation as an object",
        ),
        (
            "judge_class/citation-object",
            "the class judgment reads a citation as a text: an object",
        ),
        (
            "judge_class/package-object",
            "the class judgment looks up an array or an object among the keys of the packages",
        ),
        (
            "judge_class/comparisons-judge-other",
            "the source comparisons names a judge that is none of obligation, package and comparison",
        ),
    ] {
        let refusal = read(row_named(row)).expect_err(row);
        assert_eq!(refusal.kind(), Kind::Fault, "{row}");
        assert_eq!(refusal.sentence().to_str(), Some(sentence), "{row}");
    }
}

#[test]
fn the_rows_hold_each_reason_state_and_fault_with_its_control() {
    for (row, control) in [
        ("quantitative_gaps/class-list", "quantitative_gaps/lifted"),
        ("quantitative_gaps/envelope", "quantitative_gaps/lifted"),
        ("quantitative_gaps/population", "quantitative_gaps/lifted"),
        ("quantitative_gaps/alpha", "quantitative_gaps/lifted"),
        ("quantitative_gaps/power", "quantitative_gaps/lifted"),
        ("member_row/unscored", "member_row/rto"),
        ("member_row/no-budget", "member_row/rto"),
        ("member_row/f-no-percentile", "member_row/f"),
        ("member_row/sustained-no-band", "member_row/sustained"),
        ("member_row/h-no-entry", "member_row/h"),
        ("member_row/h-missing", "member_row/h"),
        ("member_row/h-gate-absent", "member_row/h"),
        ("member_row/h-gate-no-digest", "member_row/h"),
        ("member_row/empty-entry", "member_row/rto"),
        ("judge_class/no-unrun-kind", "judge_class/same-host-restart"),
        ("judge_class/kind-cites-nothing", "judge_class/host-loss"),
        ("judge_class/cold-flag-off", "judge_class/cold"),
        (
            "judge_class/structural-handoff",
            "judge_class/structural-preserved",
        ),
        (
            "judge_class/no-retains-unpreserved",
            "judge_class/retains-unpreserved",
        ),
        ("judge_class/no-members", "judge_class/host-loss"),
        ("judge_class/empty-budget-row", "judge_class/no-members"),
        ("judge_class/sizing", "judge_class/host-loss"),
        (
            "judge_class/package-identity-text",
            "judge_class/controller-reset",
        ),
        (
            "judge_class/comparison-identity-text",
            "judge_class/host-loss",
        ),
        (
            "judge_class/package-entry-absent",
            "judge_class/controller-reset",
        ),
        ("judge_class/comparison-missing", "judge_class/host-loss"),
        ("judge_class/comparison-empty", "judge_class/host-loss"),
        (
            "judge_class/package-entry-empty",
            "judge_class/controller-reset",
        ),
        ("judge_class/citation-of-no-source", "judge_class/host-loss"),
        (
            "judge_class/sizing-scenario-classless",
            "judge_class/sizing-no-scenarios",
        ),
        (
            "judge_class/restart-own-row-failed",
            "judge_class/same-host-restart",
        ),
        (
            "judge_class/restart-identity-text",
            "judge_class/same-host-restart",
        ),
        (
            "judge_class/process-kill-package-failed",
            "judge_class/process-kill",
        ),
        (
            "judge_class/cold-no-evidence",
            "judge_class/cold-no-members",
        ),
        (
            "judge_class/unpreserved-retention-failed",
            "judge_class/unpreserved",
        ),
        (
            "judge_class/package-failed-unpreserved",
            "judge_class/package-failed",
        ),
        (
            "judge_class/cr-no-members-empty-frame",
            "judge_class/cr-no-members",
        ),
        ("member_row/zero-budget", "member_row/rto"),
        ("judge_class/other-revision", "judge_class/host-loss"),
        (
            "judge_class/cr-other-revision",
            "judge_class/controller-reset",
        ),
        (
            "judge_class/restart-own-outcome-failed",
            "judge_class/same-host-restart",
        ),
        (
            "judge_class/restart-own-budget",
            "judge_class/same-host-restart",
        ),
        ("member_row/restart-outcome-failed", "member_row/restart"),
        ("member_row/restart-budget", "member_row/restart"),
        ("judge_class/cold-own-outcome-failed", "judge_class/cold"),
        ("judge_class/cold-own-row-failed", "judge_class/cold"),
        ("judge_class/cold-no-comparison", "judge_class/cold"),
        ("judge_class/cold-identity-absent", "judge_class/cold"),
        (
            "judge_class/unpreserved-member-failed",
            "judge_class/unpreserved",
        ),
        ("judge_class/all-unrun-unpreserved", "judge_class/all-unrun"),
        ("member_row/f-empty-frame", "member_row/f-no-entry"),
        ("member_row/h-gate-digest-false", "member_row/h"),
    ] {
        let held = object(row_named(row)).get("control").map(word);
        assert_eq!(held, Some(control), "{row}");
    }
    let unscored = recorded_outcome(row_named("member_row/unscored")).expect("an object");
    assert_eq!(word(field(unscored, "verdict")), "unscored");
    let empty = recorded_outcome(row_named("judge_class/empty-budget-row")).expect("an object");
    let budgets = field(empty, "budgets");
    assert!(identical(
        field(budgets, "sha256"),
        &Value::Object(Object::new())
    ));
    let none = recorded_outcome(row_named("judge_class/no-members")).expect("an object");
    for (column, judged) in object(field(none, "columns")).iter() {
        let part = field(judged, "quantitative");
        assert_eq!(word(field(part, "verdict")), "none", "{column:?}");
        assert!(list(field(part, "reasons")).is_empty(), "{column:?}");
    }
    let characters =
        recorded_outcome(row_named("judge_class/cr-quantitative-text")).expect("an object");
    let safety = field(
        field(field(characters, "columns"), "safety"),
        "quantitative",
    );
    let named: Vec<Text> = object(field(safety, "members"))
        .iter()
        .map(|(key, _)| key.clone())
        .collect();
    assert_eq!(named, [Text::from("a"), Text::from("b")]);
    let cold = recorded_outcome(row_named("judge_class/cold")).expect("an object");
    let retention = field(field(cold, "columns"), "retention");
    assert_eq!(
        word(field(field(retention, "structural"), "verdict")),
        "not claimed"
    );
    let members = object(field(field(retention, "quantitative"), "members"));
    assert_eq!(
        members
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>(),
        [Text::from("origin_demand")]
    );
    let unrun = recorded_outcome(row_named("judge_class/cold-no-evidence")).expect("an object");
    assert_eq!(word(field(unrun, "verdict")), "unrun");
    let handoff = recorded_handoff();
    for row in [
        "judge_class/unpreserved-retention-failed",
        "judge_class/package-failed-unpreserved",
    ] {
        let found = outcome(row_named(row)).expect("an object");
        let structural = field(field(field(&found, "columns"), "retention"), "structural");
        assert_eq!(word(field(structural, "verdict")), "fail", "{row}");
        let reasons = list(field(structural, "reasons"));
        assert_eq!(reasons, std::slice::from_ref(&handoff), "{row}");
        assert_eq!(word(field(&found, "verdict")), "fail", "{row}");
    }
    let found = outcome(row_named("judge_class/unpreserved-member-failed")).expect("an object");
    let part = field(field(field(&found, "columns"), "retention"), "quantitative");
    assert_eq!(word(field(part, "verdict")), "fail");
    assert_eq!(list(field(part, "reasons")), std::slice::from_ref(&handoff));
    let member = field(field(part, "members"), "origin_demand");
    assert_eq!(word(field(member, "verdict")), "fail");
    assert_eq!(word(field(&found, "verdict")), "fail");
    let found = outcome(row_named("judge_class/all-unrun-unpreserved")).expect("an object");
    let structural = field(field(field(&found, "columns"), "retention"), "structural");
    assert_eq!(word(field(structural, "verdict")), "unrun");
    assert_eq!(
        list(field(structural, "reasons")),
        std::slice::from_ref(&handoff)
    );
    assert_eq!(word(field(&found, "verdict")), "unrun");
    let cited = |row: &str| {
        let found = outcome(row_named(row)).expect("an object");
        let hardware = field(
            field(field(field(&found, "columns"), "progress"), "structural"),
            "kinds",
        );
        list(field(field(hardware, "hardware"), "citations")).to_vec()
    };
    for cite in cited("judge_class/cold-identity-absent") {
        assert_eq!(word(field(&cite, "verdict")), "pass");
        assert_eq!(*field(&cite, "identity"), Value::Null);
    }
    for cite in cited("judge_class/cold-no-comparison") {
        assert_eq!(word(field(&cite, "verdict")), "unrun");
        assert!(matches!(field(&cite, "identity"), Value::Object(_)));
    }
    let budget = outcome(row_named("judge_class/restart-own-budget")).expect("an object");
    let row = field(field(&budget, "budgets"), "row");
    assert_eq!(*field(row, "rto"), Value::Integer(2_u64.into()));
}

fn recorded_handoff() -> Value {
    let qualification = field(&world(&[]).ctx.document, "qualification").clone();
    field(field(&qualification, "preservation"), "handoff").clone()
}

fn count(value: &Value, sentence: &Text) -> usize {
    match value {
        Value::String(text) => usize::from(text == sentence),
        Value::Array(items) => items.iter().map(|item| count(item, sentence)).sum(),
        Value::Object(object) => object.iter().map(|(_, item)| count(item, sentence)).sum(),
        _ => 0,
    }
}

#[test]
fn each_reason_row_holds_its_sentence_more_often_than_the_row_beside_it() {
    let world = world(&[]);
    let preservation = field(field(&world.ctx.document, "qualification"), "preservation");
    let handoff = text(field(preservation, "handoff")).clone();
    let class_list =
        "the policy names no readiness-review class list, so no class is accepted for scoring";
    let percentile =
        "the policy declares no F percentile, so fill_latency's measured value is undefined";
    let restart = "no model projection runs a same-host restart; the joins project host loss and the \
                   successor's recovery";
    let cold = "actual volume loss starts cold; its retention of S is no claim and certifies no \
                host-loss recovery";
    let table: [(&str, &str, Text); 23] = [
        (
            "quantitative_gaps/class-list",
            "quantitative_gaps/lifted",
            Text::from(class_list),
        ),
        (
            "quantitative_gaps/envelope",
            "quantitative_gaps/lifted",
            Text::from("the envelope declares no n_max, so the blocks' header is unfrozen"),
        ),
        (
            "quantitative_gaps/population",
            "quantitative_gaps/lifted",
            Text::from(
                "the frame names no frozen population manifest, so the blocks' workload is unfrozen",
            ),
        ),
        (
            "quantitative_gaps/alpha",
            "quantitative_gaps/lifted",
            Text::from("familywise_alpha 0.05 is provisional"),
        ),
        (
            "quantitative_gaps/power",
            "quantitative_gaps/lifted",
            Text::from("power 0.9 is provisional"),
        ),
        (
            "member_row/unscored",
            "member_row/rto",
            Text::from("no frame stratum or policy budget row for this class"),
        ),
        (
            "member_row/no-budget",
            "member_row/rto",
            Text::from("rto declares no accepted budget"),
        ),
        (
            "member_row/f-no-percentile",
            "member_row/f",
            Text::from(percentile),
        ),
        (
            "member_row/f-no-budget",
            "member_row/f",
            Text::from("fill_latency declares no accepted budget"),
        ),
        (
            "member_row/sustained-no-window",
            "member_row/sustained",
            Text::from(
                "the policy declares no readiness fill_window_s, so sustained fill readiness is undefined",
            ),
        ),
        (
            "member_row/sustained-no-band",
            "member_row/sustained",
            Text::from(
                "the policy declares no readiness fill_band, so sustained fill readiness is undefined",
            ),
        ),
        (
            "judge_class/same-host-restart",
            "judge_class/no-unrun-kind",
            Text::from(restart),
        ),
        (
            "judge_class/kind-cites-nothing",
            "judge_class/host-loss",
            Text::from("no model citation for this column"),
        ),
        (
            "judge_class/cold-warm-free",
            "judge_class/cold-off-warm-free",
            Text::from(cold),
        ),
        (
            "judge_class/structural-handoff",
            "judge_class/structural-preserved",
            handoff.clone(),
        ),
        (
            "judge_class/retains-unpreserved",
            "judge_class/no-retains-unpreserved",
            handoff.clone(),
        ),
        (
            "judge_class/retained-only-unpreserved",
            "judge_class/no-retains-unpreserved",
            handoff.clone(),
        ),
        (
            "judge_class/retains-outside-retention",
            "judge_class/no-retains-unpreserved",
            handoff.clone(),
        ),
        (
            "judge_class/unpreserved-gap-class-list",
            "judge_class/unpreserved",
            Text::from(class_list),
        ),
        (
            "member_row/f-no-budget-no-percentile",
            "member_row/f-no-budget",
            Text::from(percentile),
        ),
        (
            "judge_class/gap-class-list",
            "judge_class/host-loss",
            Text::from(class_list),
        ),
        (
            "judge_class/no-budget",
            "judge_class/host-loss",
            Text::from("rto declares no accepted budget"),
        ),
        (
            "judge_class/no-percentile",
            "judge_class/host-loss",
            Text::from(percentile),
        ),
    ];
    for (with, without, sentence) in table {
        let (with, without) = (row_named(with), row_named(without));
        for (found, beside) in [
            (
                outcome(with).expect("an outcome"),
                outcome(without).expect("an outcome"),
            ),
            (
                recorded_outcome(with).expect("a result").clone(),
                recorded_outcome(without).expect("a result").clone(),
            ),
        ] {
            assert!(
                count(&found, &sentence) > count(&beside, &sentence),
                "{} against {}: {sentence}",
                name(with),
                name(without)
            );
        }
    }
}

/// The bytes `judge_class` asks of the allocator for `class`, whose identity at `at` under `ids`
/// holds a member of `pad` bytes. When `cited` is false, the helper removes `evidence.hardware` from
/// the class before measuring.
fn identity_bytes(class: &str, at: [&str; 2], pad: usize, cited: bool) -> usize {
    let mut identity = Object::new();
    identity.insert("pad", Value::String(Text::from("x".repeat(pad))));
    let path = |steps: &[&str]| {
        Value::Array(
            steps
                .iter()
                .map(|&step| Value::String(Text::from(step)))
                .collect(),
        )
    };
    let mut edits = vec![Value::Array(vec![
        Value::String(Text::from("set")),
        path(&["ids", at[0], at[1]]),
        Value::Object(identity),
    ])];
    if !cited {
        edits.push(Value::Array(vec![
            Value::String(Text::from("delete")),
            path(&["record", "classes", class, "evidence", "hardware"]),
        ]));
    }
    let world = world(&edits);
    let name = Text::from(class);
    let class = class_of(&world.record, &name);
    let revision = Text::from("c".repeat(40));
    let (judged, bytes) = crate::heap::asked(|| {
        judge_class(
            &name,
            class,
            &world.record,
            &world.ctx,
            &world.evidence,
            &world.ids,
            &revision,
            true,
        )
    });
    judged.expect("the class is judged");
    bytes
}

/// Host loss cites its comparison ten times and the controller reset its package four times: each
/// citation holds one copy of the identity.
#[test]
fn the_class_copies_an_identity_only_into_the_citations_that_read_it() {
    let mebibyte = 1 << 20;
    for (class, at, copies) in [
        ("host-loss", ["comparisons", "host-loss"], 10),
        ("controller-reset", ["packages", "CR-1"], 4),
    ] {
        let grown = |cited: bool| {
            let padded = identity_bytes(class, at, mebibyte, cited);
            padded.saturating_sub(identity_bytes(class, at, 1, cited))
        };
        let uncited = grown(false);
        assert!(uncited < 64 << 10, "{class}: {uncited} bytes");
        let cited = grown(true);
        let whole = copies * (mebibyte - 1);
        assert!(
            (whole..whole + mebibyte).contains(&cited),
            "{class}: {cited} bytes"
        );
    }
}
