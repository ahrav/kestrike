//! The cases hold [`contradictions`], [`check_gates`] and [`check`] to the outcomes that
//! `check_recorded.json` records for each row: a row's record, pinned files and context members
//! are the recorded base with the row's edits applied, and a row of the whole check runs over the
//! runbooks' scratch tree with the documents the row names and stand-ins for Cargo, the lister and
//! the Python command.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use super::{check, check_gates, contradictions};
use crate::acceptance::context_support;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::measurement_frame::edits_support::apply;
use crate::measurement_frame::tracked_tree::starts;
use crate::python;
use crate::readiness::documents_support::{self, text_of};
use crate::readiness::runbooks::tests::{self as runbooks, Planted, laid, named, planted};
use crate::readiness::sources::tests::built;
use crate::readiness::{Committed, DEFERRED, GAMEDAY_JUDGES, record_support};
use crate::text::Text;

const RECORDED: &str = include_str!("check_recorded.json");
const RUNBOOK_ROWS: &str = include_str!("runbooks_recorded.json");
const NO_ROOT: &str = "/nonexistent-check-root";
const STAND_INS: [&str; 3] = ["cargo", "lister", "python"];

static VALUES: LazyLock<Object> =
    LazyLock::new(|| admitted(RECORDED).unwrap_or_else(|why| panic!("{why}")));

static ACCEPTANCE: LazyLock<crate::acceptance::Context> = LazyLock::new(context_support::context);

/// `admitted` returns the values file when [`documents_support::admitted`] admits it and its
/// `recorded` object names the recorded context and the runbooks' rows file each by its name and the
/// SHA-256 of its bytes, and the commit the recorded context names. The error names the first member
/// that differs.
fn admitted(values: &str) -> Result<Object, String> {
    let values = documents_support::admitted(values)?;
    let Some(Value::Object(named)) = values.get("recorded") else {
        return Err("a values file holds an object recorded".to_owned());
    };
    let context = documents_support::object(record_support::CONTEXT)?;
    let commit = match context.get("recorded") {
        Some(Value::Object(head)) => text_of(head.get("commit")),
        _ => None,
    }
    .ok_or("the recorded context names a commit")?;
    let context_digest = python::hexdigest(record_support::CONTEXT.as_bytes());
    let rows_digest = python::hexdigest(RUNBOOK_ROWS.as_bytes());
    for (key, expected) in [
        ("context", record_support::CONTEXT_FILE),
        ("context_sha256", context_digest.as_str()),
        ("context_commit", commit),
        ("runbooks", "runbooks_recorded.json"),
        ("runbooks_sha256", rows_digest.as_str()),
    ] {
        if text_of(named.get(key)) != Some(expected) {
            return Err(format!(
                "the values file names another {key}: {:?}",
                named.get(key)
            ));
        }
    }
    Ok(values)
}

fn object<'v>(value: Option<&'v Value>, what: &str) -> &'v Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("{what} is an object, not {other:?}"),
    }
}

fn items<'v>(value: Option<&'v Value>, what: &str) -> &'v [Value] {
    match value {
        Some(Value::Array(items)) => items,
        other => panic!("{what} is an array, not {other:?}"),
    }
}

fn word<'v>(value: Option<&'v Value>, what: &str) -> &'v str {
    text_of(value).unwrap_or_else(|| panic!("{what} is a text"))
}

struct Row {
    name: &'static str,
    used: &'static str,
    case: Option<&'static str>,
    value: &'static Object,
    control: Option<&'static str>,
}

const KEYS: [&str; 14] = [
    "name", "use", "case", "record", "files", "context", "judged", "deferred", "owners",
    "runbooks", "docs", "members", "control", "result",
];

fn rows() -> Vec<Row> {
    items(VALUES.get("rows"), "the rows")
        .iter()
        .map(|row| {
            let value = object(Some(row), "a row");
            for (key, _) in value.iter() {
                assert!(KEYS.iter().any(|name| key == name), "the key {key:?}");
            }
            let name = word(value.get("name"), "a row's name");
            Row {
                name,
                used: word(value.get("use"), name),
                case: value.get("case").map(|case| word(Some(case), name)),
                value,
                control: value
                    .get("control")
                    .map(|control| word(Some(control), name)),
            }
        })
        .collect()
}

fn table(
    value: Option<&'static Value>,
    committed: &[(&'static str, &'static str)],
) -> Vec<(&'static str, &'static str)> {
    let Some(value) = value else {
        return committed.to_vec();
    };
    items(Some(value), "a table")
        .iter()
        .map(|pair| {
            let pair = items(Some(pair), "a pair");
            (word(pair.first(), "a key"), word(pair.get(1), "a value"))
        })
        .collect()
}

fn texts(value: Option<&Value>, what: &str) -> Vec<Text> {
    items(value, what)
        .iter()
        .map(|item| match item {
            Value::String(text) => text.clone(),
            other => panic!("{what} holds a text, not {other:?}"),
        })
        .collect()
}

fn edits(row: &Row, key: &str) -> Value {
    row.value
        .get(key)
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

/// `world` returns the recorded record and a [`Committed`] over the recorded context, each with the
/// row's edits applied: `record` to the record, `files` to the pinned files, and `context` to an
/// object of the acceptance record, the fault-injection profiles, the game-day catalog and the five
/// further members of `committed`. Runbook files resolve under `root`.
fn world(row: &Row, root: &Path) -> (Value, Committed) {
    let mut files = Object::new();
    files.insert("files", edits(row, "files"));
    let (_, mut context) = record_support::edited(&Value::Object(files), root.to_path_buf());
    let mut record = Object::new();
    record.insert("record", edits(row, "record"));
    let [record, _] = record_support::edited_documents(&Value::Object(record));
    let mut members = object(VALUES.get("committed"), "the committed members").clone();
    members.insert("acceptance", context.acceptance.clone());
    members.insert("fis", context.fis.clone());
    members.insert("gamedays", context.gamedays.clone().unwrap_or(Value::Null));
    let mut members = Value::Object(members);
    apply(&mut members, &edits(row, "context"));
    let members = object(Some(&members), "the edited members");
    let member = |key: &str| {
        members
            .get(key)
            .cloned()
            .unwrap_or_else(|| panic!("the members hold {key}"))
    };
    context.acceptance = member("acceptance");
    context.fis = member("fis");
    context.gamedays = match member("gamedays") {
        Value::Null => None,
        gamedays => Some(gamedays),
    };
    let committed = Committed {
        context,
        acceptance_gates: texts(members.get("acceptance_gates"), "the acceptance gates"),
        document: member("document"),
        hit_gate_open: texts(members.get("hit_gate_open"), "the hit gate's items"),
        quint_blocked: member("quint_blocked"),
        end_cases: items(members.get("end_cases"), "the end cases").to_vec(),
        acceptance_ctx: ACCEPTANCE.clone(),
        log: Value::Null,
    };
    (record, committed)
}

/// `shaped` returns `report` whole for a row without `members`, and otherwise an object of the value
/// at each member path under the path joined by `/`. A path ending in `*` reads the keys of the object
/// it reaches; `shaped` omits paths that reach no member.
fn shaped(report: Object, members: Option<&Value>) -> Value {
    let Some(members) = members else {
        return Value::Object(report);
    };
    let report = Value::Object(report);
    let mut found = Object::new();
    for path in items(Some(members), "the members") {
        let path: Vec<&str> = items(Some(path), "a member path")
            .iter()
            .map(|key| word(Some(key), "a member key"))
            .collect();
        let mut value = Some(report.clone());
        for key in &path {
            value = match (value, *key) {
                (Some(Value::Object(object)), "*") => Some(Value::Array(
                    object
                        .iter()
                        .map(|(name, _)| Value::String(name.clone()))
                        .collect(),
                )),
                (Some(Value::Object(object)), key) => object.get(key).cloned(),
                _ => None,
            };
        }
        if let Some(value) = value {
            found.insert(path.join("/"), value);
        }
    }
    Value::Object(found)
}

/// When `row` names a runbooks' row, `lay` writes that row's documents. Otherwise, `lay` removes
/// `docs` and `elsewhere.json` under `planted.root` where present, then creates the files listed in
/// the row's `docs`.
fn lay(planted: &Planted, row: &Row, runbook_rows: &[runbooks::Row]) {
    if let Some(name) = row.value.get("runbooks") {
        laid(planted, named(runbook_rows, word(Some(name), row.name)));
        return;
    }
    for gone in ["docs", "elsewhere.json"] {
        let at = planted.root.join(gone);
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&at).expect("the documents go"),
            Ok(_) => fs::remove_file(&at).expect("the document goes"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("{}: {error}", at.display()),
        }
    }
    let Some(docs) = row.value.get("docs") else {
        return;
    };
    for (path, content) in object(Some(docs), "the documents").iter() {
        let at = planted
            .root
            .join(path.to_os().expect("a document path has an encoding"));
        fs::create_dir_all(at.parent().expect("a document has a directory"))
            .expect("the document's directory is made");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&at)
            .expect("the document is created");
        std::io::Write::write_all(&mut file, word(Some(content), "a document").as_bytes())
            .expect("the document is written");
    }
}

/// When `root` and the refusal sentence are valid UTF-8, `rooted` replaces each occurrence of `root`
/// with `<root>`, the form the rows record a scratch path in.
fn rooted(got: Result<Value, Refusal>, root: &Path) -> Result<Value, Refusal> {
    got.map_err(|refusal| {
        let (Some(sentence), Some(shown)) = (refusal.sentence().to_str(), root.to_str()) else {
            return refusal;
        };
        let sentence = Text::from(sentence.replace(shown, "<root>"));
        match refusal.kind() {
            Kind::Refused => Refusal::refused(sentence),
            Kind::Fault => Refusal::fault(sentence),
        }
    })
}

/// `ran` returns the outcome of the row's function over the row's world. A row of the whole check
/// lays its documents on `planted` and builds its `Sources` from the stand-ins; the deferred gates
/// and the owning judges are the row's tables, or the committed ones where the row holds none.
fn ran(
    row: &Row,
    planted: Option<&Planted>,
    runbook_rows: &[runbooks::Row],
) -> Result<Value, Refusal> {
    let deferred = table(row.value.get("deferred"), &DEFERRED);
    let owners = table(row.value.get("owners"), &GAMEDAY_JUDGES);
    if row.used == "check" {
        let planted = planted.expect("a row of the whole check runs over a tree");
        lay(planted, row, runbook_rows);
        let (record, ctx) = world(row, &planted.root);
        let mut sources = built(&planted.root, &planted.tools);
        assert_eq!(sources.python(), planted.tools.python.as_os_str());
        assert_eq!(sources.cargo(), planted.tools.cargo.as_os_str());
        let got = check(&record, &ctx, &mut sources, &deferred, &owners)
            .map(|report| shaped(report, row.value.get("members")));
        return rooted(got, &planted.root);
    }
    let (record, ctx) = world(row, Path::new(NO_ROOT));
    let record = object(Some(&record), row.name);
    let judged = object(row.value.get("judged"), row.name);
    match row.used {
        "contradictions" => contradictions(record, &ctx, judged, &deferred),
        "check_gates" => check_gates(record, &ctx, judged, &deferred),
        other => panic!("{}: the function {other}", row.name),
    }
    .map(Value::Object)
}

fn outcome(row: &Row) -> (&'static str, &'static Value) {
    let result = object(row.value.get("result"), row.name);
    let mut members = result.iter();
    let (Some((key, value)), None) = (members.next(), members.next()) else {
        panic!("{}: an outcome holds one member", row.name);
    };
    let key = match key.to_str() {
        Some("value") => "value",
        Some("refused") => "refused",
        Some("raised") => "raised",
        other => panic!("{}: the outcome {other:?}", row.name),
    };
    (key, value)
}

/// `holds` asserts the recorded outcome: the value, the refusal with its sentence, or a fault whose
/// sentence names the recorded key where the `raised` value starts with `KeyError `.
fn holds(row: &Row, got: &Result<Value, Refusal>) {
    let (key, value) = outcome(row);
    match (key, got) {
        ("value", Ok(got)) => assert_eq!(got, value, "{}", row.name),
        ("refused", Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{}", row.name);
            assert_eq!(
                &Value::String(refusal.sentence().clone()),
                value,
                "{}",
                row.name
            );
        }
        ("raised", Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{}: {refusal:?}", row.name);
            if let Some(key) = word(Some(value), row.name).strip_prefix("KeyError ") {
                assert!(
                    refusal.sentence().contains(&Text::from(key)),
                    "{}: {refusal:?} names {key}",
                    row.name
                );
            }
        }
        (key, got) => panic!("{}: {got:?} where the outcome is {key} {value:?}", row.name),
    }
}

/// `checked` asserts each row's outcome. Rows with `row.used == "check"` share one planted tree; if
/// any row has `row.used == "check"`, `checked` then verifies that every start log entry names a
/// stand-in.
fn checked(rows: &[&Row]) {
    let tree = rows.iter().any(|row| row.used == "check");
    let planted = tree.then(planted);
    let runbook_rows = if tree { runbooks::rows() } else { Vec::new() };
    for row in rows {
        holds(row, &ran(row, planted.as_ref(), &runbook_rows));
    }
    if let Some(planted) = &planted {
        for start in starts(&planted.tools.log) {
            assert!(STAND_INS.contains(&start.as_str()), "the start {start}");
        }
    }
}

fn case_rows(case: &str, count: usize) {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case == Some(case)).collect();
    assert_eq!(held.len(), count, "{case}");
    checked(&held);
}

#[test]
fn the_base_record_lists_every_gate_open_and_reads_not_ready() {
    case_rows(
        "the_base_record_lists_every_gate_open_and_reads_not_ready",
        1,
    );
}

#[test]
fn a_gate_dropped_added_or_reshaped_is_refused() {
    case_rows("a_gate_dropped_added_or_reshaped_is_refused", 10);
}

#[test]
fn a_lift_the_repository_evidence_contradicts_is_refused() {
    case_rows("a_lift_the_repository_evidence_contradicts_is_refused", 16);
}

#[test]
fn a_lift_is_admitted_once_the_evidence_that_contradicted_it_is_gone() {
    case_rows(
        "a_lift_is_admitted_once_the_evidence_that_contradicted_it_is_gone",
        7,
    );
}

#[test]
fn each_hardware_gate_keeps_its_own_contradiction_on_a_supported_row() {
    case_rows(
        "each_hardware_gate_keeps_its_own_contradiction_on_a_supported_row",
        18,
    );
}

#[test]
fn a_row_counts_only_with_its_prefix_its_machine_and_supported() {
    case_rows(
        "a_row_counts_only_with_its_prefix_its_machine_and_supported",
        15,
    );
}

#[test]
fn a_lift_the_repository_holds_no_evidence_for_leaves_the_gate_off_the_open_list() {
    case_rows(
        "a_lift_the_repository_holds_no_evidence_for_leaves_the_gate_off_the_open_list",
        4,
    );
}

#[test]
fn a_null_pin_is_an_open_item_and_never_a_match() {
    case_rows("a_null_pin_is_an_open_item_and_never_a_match", 8);
}

#[test]
fn the_parent_is_the_contract_the_acceptance_record_pins_and_the_plan() {
    case_rows(
        "the_parent_is_the_contract_the_acceptance_record_pins_and_the_plan",
        8,
    );
}

#[test]
fn the_record_shape_kinds_and_version_are_fixed() {
    case_rows("the_record_shape_kinds_and_version_are_fixed", 7);
}

#[test]
fn a_container_of_another_json_type_is_refused_by_its_own_rule() {
    case_rows(
        "a_container_of_another_json_type_is_refused_by_its_own_rule",
        6,
    );
}

#[test]
fn a_blocked_control_of_the_end_obligation_contradicts_the_end_contract_lift() {
    case_rows(
        "a_blocked_control_of_the_end_obligation_contradicts_the_end_contract_lift",
        2,
    );
}

#[test]
fn a_null_max_age_prints_policy_undefined_under_evidence_age() {
    case_rows(
        "a_null_max_age_prints_policy_undefined_under_evidence_age",
        3,
    );
}

#[test]
fn every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open() {
    case_rows(
        "every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open",
        5,
    );
}

#[test]
fn a_not_applicable_item_is_reported_and_stays_open_until_approved() {
    case_rows(
        "a_not_applicable_item_is_reported_and_stays_open_until_approved",
        4,
    );
}

#[test]
fn the_index_is_judged_from_the_bytes_its_pin_covers() {
    case_rows("the_index_is_judged_from_the_bytes_its_pin_covers", 9);
}

#[test]
fn an_absent_index_reads_empty_and_a_pin_of_an_absent_index_is_refused() {
    case_rows(
        "an_absent_index_reads_empty_and_a_pin_of_an_absent_index_is_refused",
        4,
    );
}

#[test]
fn an_absent_alarm_catalog_lists_monitors_open_and_skips_the_cross_check() {
    case_rows(
        "an_absent_alarm_catalog_lists_monitors_open_and_skips_the_cross_check",
        3,
    );
}

#[test]
fn a_paging_slug_with_no_index_entry_is_refused() {
    case_rows("a_paging_slug_with_no_index_entry_is_refused", 4);
}

#[test]
fn an_unpinned_alarm_catalog_keeps_the_runbooks_gate_open() {
    case_rows("an_unpinned_alarm_catalog_keeps_the_runbooks_gate_open", 6);
}

#[test]
fn an_entry_naming_an_unknown_alarm_is_refused() {
    case_rows("an_entry_naming_an_unknown_alarm_is_refused", 1);
}

#[test]
fn a_runbook_edited_after_verification_reads_stale_and_exits_clean() {
    case_rows(
        "a_runbook_edited_after_verification_reads_stale_and_exits_clean",
        6,
    );
}

#[test]
fn a_lift_with_every_alarm_runbook_verified_is_left_to_the_judge_until_a_runbook_reads_stale() {
    case_rows(
        "a_lift_with_every_alarm_runbook_verified_is_left_to_the_judge_until_a_runbook_reads_stale",
        6,
    );
}

#[test]
fn a_limited_entry_keeps_the_runbooks_gate_open_with_its_limitations() {
    case_rows(
        "a_limited_entry_keeps_the_runbooks_gate_open_with_its_limitations",
        3,
    );
}

#[test]
fn entries_sharing_a_file_agree_on_verification_and_rehearsal() {
    case_rows(
        "entries_sharing_a_file_agree_on_verification_and_rehearsal",
        23,
    );
}

#[test]
fn a_pinned_alarm_catalog_lists_its_assumed_and_unstated_bases_under_monitors() {
    case_rows(
        "a_pinned_alarm_catalog_lists_its_assumed_and_unstated_bases_under_monitors",
        7,
    );
}

#[test]
fn a_draft_entry_and_an_empty_catalog_keep_the_runbooks_gate_open() {
    case_rows(
        "a_draft_entry_and_an_empty_catalog_keep_the_runbooks_gate_open",
        6,
    );
}

#[test]
fn every_ticket_row_without_an_entry_is_listed() {
    case_rows("every_ticket_row_without_an_entry_is_listed", 3);
}

#[test]
fn an_entry_and_the_catalog_rows_that_link_it_name_each_other() {
    case_rows(
        "an_entry_and_the_catalog_rows_that_link_it_name_each_other",
        10,
    );
}

#[test]
fn one_runbook_file_serves_several_slugs_and_any_slug_form_reads_as_an_id() {
    case_rows(
        "one_runbook_file_serves_several_slugs_and_any_slug_form_reads_as_an_id",
        3,
    );
}

#[test]
fn entries_sharing_a_file_name_the_same_actions() {
    case_rows("entries_sharing_a_file_name_the_same_actions", 7);
}

#[test]
fn a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate() {
    case_rows(
        "a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate",
        11,
    );
}

#[test]
fn a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line() {
    case_rows(
        "a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line",
        15,
    );
}

#[test]
fn the_base_context_checks_when_the_committed_catalog_names_a_runbook() {
    case_rows(
        "the_base_context_checks_when_the_committed_catalog_names_a_runbook",
        1,
    );
}

#[test]
fn set_budgets_and_met_prerequisites_unblock_the_packages() {
    case_rows("set_budgets_and_met_prerequisites_unblock_the_packages", 2);
}

#[test]
fn an_unpinned_catalog_keeps_the_budgets_gate_open() {
    case_rows("an_unpinned_catalog_keeps_the_budgets_gate_open", 2);
}

#[test]
fn an_absent_catalog_lists_no_package_and_keeps_its_gates_open() {
    case_rows(
        "an_absent_catalog_lists_no_package_and_keeps_its_gates_open",
        4,
    );
}

#[test]
fn a_paging_runbook_rehearsed_at_the_tabletop_alone_never_reads_ready() {
    case_rows(
        "a_paging_runbook_rehearsed_at_the_tabletop_alone_never_reads_ready",
        1,
    );
}

#[test]
fn the_values_are_recorded_by_the_release_at_the_documents_commit() {
    let head = object(VALUES.get("recorded"), "the head");
    assert_eq!(word(head.get("python"), "the release"), "3.9.25");
    assert_eq!(
        word(head.get("commit"), "the commit"),
        documents_support::head("commit")
    );
    assert!(word(head.get("program"), "the program").contains("def run(row):"));
    let mut other = RECORDED.replacen("context_sha256\": \"", "context_sha256\": \"0", 1);
    assert!(admitted(&other).is_err(), "another context digest");
    other = RECORDED.replacen("runbooks_sha256\": \"", "runbooks_sha256\": \"0", 1);
    assert!(admitted(&other).is_err(), "another runbooks' rows digest");
    assert!(admitted(RECORDED).is_ok());
}

/// The recorded tables are the library's, so a row that holds no table runs under the committed
/// ones.
#[test]
fn the_recorded_deferred_gates_and_owning_judges_are_the_library_s() {
    assert_eq!(table(VALUES.get("deferred"), &[]), DEFERRED.to_vec());
    assert_eq!(table(VALUES.get("owners"), &[]), GAMEDAY_JUDGES.to_vec());
}

#[test]
fn each_row_of_no_carried_case_gives_the_script_s_result() {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case.is_none()).collect();
    assert_eq!(held.len(), 151);
    checked(&held);
}

/// A row and its control differ in one input, and their recorded outcomes differ.
#[test]
fn each_row_holds_another_outcome_than_its_control() {
    let rows = rows();
    let mut controlled = 0;
    for row in &rows {
        let Some(control) = row.control else {
            continue;
        };
        let control = rows
            .iter()
            .find(|other| other.name == control)
            .unwrap_or_else(|| panic!("{}: the control {control}", row.name));
        assert_ne!(
            row.value.get("result"),
            control.value.get("result"),
            "{}",
            row.name
        );
        controlled += 1;
    }
    assert!(controlled > 200, "{controlled}");
}

/// For each runbook arrangement the whole check passes, the report's `runbooks` and
/// `alarm_cross_check` are the statuses and the cross-check the runbook check gives over the same
/// arrangement.
#[test]
fn the_whole_check_reports_the_runbook_check_s_statuses_and_cross_check() {
    let rows = rows();
    let runbook_rows = runbooks::rows();
    let planted = planted();
    let mut compared = 0;
    for row in &rows {
        let Some(name) = row.value.get("runbooks") else {
            continue;
        };
        let Ok(Value::Object(report)) = ran(row, Some(&planted), &runbook_rows) else {
            continue;
        };
        let runbook_row = named(&runbook_rows, word(Some(name), row.name));
        let Ok(Value::Object(checked)) = runbooks::ran(runbook_row, Some(&planted)) else {
            panic!(
                "{}: the runbook check passes where the whole check does",
                row.name
            );
        };
        assert_eq!(
            report.get("runbooks"),
            checked.get("statuses"),
            "{}",
            row.name
        );
        assert_eq!(
            report.get("alarm_cross_check"),
            checked.get("cross_check"),
            "{}",
            row.name
        );
        compared += 1;
    }
    assert_eq!(compared, 51);
}

/// A row whose index holds one entry anchoring an action in the tree starts the Python stand-in, which
/// the start log shows; the base row's index holds no entry, so it starts no command and the log
/// stays empty.
#[test]
fn a_check_starts_the_stand_ins_alone() {
    let rows = rows();
    let runbook_rows = runbooks::rows();
    let row = |name: &str| {
        rows.iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("the row {name}"))
    };
    let quiet = planted();
    let base = row("the base record");
    holds(base, &ran(base, Some(&quiet), &runbook_rows));
    assert_eq!(starts(&quiet.tools.log), Vec::<String>::new());
    let anchored = planted();
    let entry = row("the_index_is_judged_from_the_bytes_its_pin_covers 1: the whole check");
    holds(entry, &ran(entry, Some(&anchored), &runbook_rows));
    let logged = starts(&anchored.tools.log);
    assert!(logged.iter().any(|start| start == "python"), "{logged:?}");
    assert!(
        logged
            .iter()
            .all(|start| STAND_INS.contains(&start.as_str())),
        "{logged:?}"
    );
}
