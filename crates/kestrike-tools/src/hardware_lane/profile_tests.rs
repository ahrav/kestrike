//! These tests check `judge_profile` against the rows of `profile_recorded.json`. Its first member names
//! the commit, the interpreter's release, the machine, the recording command, the blob ID of each loaded
//! file and the recorder's program text. The file holds a manifest, five sets of receipts the script
//! credits under it, and rows; each row names a set, the edits applied to the set's arguments, and the
//! reasons the script returned or the class and message of the exception it raised.
//!
//! A change that departs by intent from a rule these rows decide retires those rows in the same pull
//! request and names them there with the reason. The retired rows stay in the repository's history.

use std::sync::LazyLock;

use super::{ENVELOPE, judge_profile};
use crate::hardware_lane::recorded::{fault_words, provenance};
use crate::hardware_lane::{
    check_manifest, judge_order, recorded_defects, unmatched_acknowledgements,
};
use crate::json::{self, Object, Value};
use crate::python::same;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("profile_recorded.json")).expect("the recorded file is JSON") {
        Value::Object(top) => top,
        other => panic!("the recorded file is an object, not {other:?}"),
    }
});

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text} is JSON: {}", error.reason()))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a string, not {other:?}"),
    }
}

fn index(key: &Value) -> usize {
    match key {
        Value::Integer(at) => at.to_string().parse().expect("an index fits a usize"),
        other => panic!("an index, not {other:?}"),
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or_else(|| panic!("a member {key}"))
}

/// `apply` sets the member or item an edit's path names to the edit's value, appends where the index is
/// an array's length, and removes the member or item where the edit holds its path alone. It compares
/// each key with the members' keys as `Text`, code point for code point.
fn apply(document: &mut Value, edit: &Value) {
    let Value::Array(edit) = edit else {
        panic!("an edit is an array");
    };
    let Value::Array(path) = &edit[0] else {
        panic!("an edit opens with its path");
    };
    apply_at(document, path, edit.get(1));
}

fn apply_at(target: &mut Value, path: &[Value], value: Option<&Value>) {
    let (key, rest) = path.split_first().expect("a path holds a key");
    match target {
        Value::Object(object) => {
            let mut members: Vec<(Text, Value)> = std::mem::take(object).into_members().collect();
            let found = members.iter().position(|(name, _)| name == text(key));
            match (rest.is_empty(), value, found) {
                (false, _, Some(at)) => apply_at(&mut members[at].1, rest, value),
                (true, None, Some(at)) => {
                    members.remove(at);
                }
                (true, Some(value), Some(at)) => members[at].1 = value.clone(),
                (true, Some(value), None) => members.push((text(key).clone(), value.clone())),
                _ => panic!("a member {key:?}"),
            }
            for (name, value) in members {
                object.insert(name, value);
            }
        }
        Value::Array(items) => match (rest.is_empty(), value, index(key)) {
            (false, _, at) => apply_at(&mut items[at], rest, value),
            (true, None, at) => {
                items.remove(at);
            }
            (true, Some(value), at) if at == items.len() => items.push(value.clone()),
            (true, Some(value), at) => items[at] = value.clone(),
        },
        other => panic!("a container, not {other:?}"),
    }
}

fn rows() -> &'static [Value] {
    match RECORDED.get("rows") {
        Some(Value::Array(rows)) => rows,
        other => panic!("the recorded file holds its rows, not {other:?}"),
    }
}

fn row(id: &str) -> &'static Object {
    rows()
        .iter()
        .map(object)
        .find(|row| *text(at(row, "id")) == id)
        .unwrap_or_else(|| panic!("a row {id}"))
}

/// `arguments` builds the arguments of the set `name` under the recorded manifest as an object of
/// `platforms`, `profile_name`, `profile`, `receipts`, `manifest_sha256` and `revision`, with `revision`
/// null, then applies `edits` in order.
fn arguments(name: &Text, edits: &[Value]) -> Value {
    let manifest = object(at(&RECORDED, "manifest"));
    let set = object(
        object(at(&RECORDED, "sets"))
            .get_text(name)
            .unwrap_or_else(|| panic!("a set {name}")),
    );
    let profile_name = text(at(set, "profile"));
    let mut given = Object::new();
    given.insert("platforms", at(manifest, "platforms").clone());
    given.insert("profile_name", Value::String(profile_name.clone()));
    let profile = object(at(manifest, "profiles")).get_text(profile_name);
    given.insert(
        "profile",
        profile.expect("the set's profile stands").clone(),
    );
    given.insert("receipts", at(set, "receipts").clone());
    given.insert("manifest_sha256", at(&RECORDED, "manifest_sha256").clone());
    given.insert("revision", Value::Null);
    let mut given = Value::Object(given);
    for edit in edits {
        apply(&mut given, edit);
    }
    given
}

fn judged_given(given: &Value) -> Result<Vec<Text>, Text> {
    let given = object(given);
    let Value::Array(receipts) = at(given, "receipts") else {
        panic!("the receipts are an array");
    };
    judge_profile(
        at(given, "platforms"),
        text(at(given, "profile_name")),
        at(given, "profile"),
        receipts,
        text(at(given, "manifest_sha256")),
        match at(given, "revision") {
            Value::Null => None,
            revision => Some(text(revision)),
        },
    )
}

fn edits(row: &Object) -> &[Value] {
    match at(row, "edits") {
        Value::Array(edits) => edits,
        other => panic!("a row holds its edits, not {other:?}"),
    }
}

fn given_of(row: &Object) -> Value {
    arguments(text(at(row, "set")), edits(row))
}

fn judged(row: &Object) -> Result<Vec<Text>, Text> {
    judged_given(&given_of(row))
}

fn recorded_reasons(row: &Object) -> Option<Vec<Text>> {
    match row.get("returned") {
        Some(Value::Array(reasons)) => {
            Some(reasons.iter().map(|reason| text(reason).clone()).collect())
        }
        _ => None,
    }
}

/// The reasons of the row `id`, which must equal the script's recorded list.
fn agreed(id: &str) -> Vec<String> {
    let row = row(id);
    let reasons = judged(row).unwrap_or_else(|fault| panic!("{id}: {fault}"));
    assert_eq!(Some(&reasons), recorded_reasons(row).as_ref(), "{id}");
    reasons.iter().map(Text::to_string).collect()
}

/// Each row of `ids` returns `sentence` alone, as the script did.
fn alone(ids: &[&str], sentence: &str) {
    for id in ids {
        assert_eq!(agreed(id), [sentence], "{id}");
    }
}

fn raised(row: &Object) {
    assert!(row.get("returned").is_none(), "{row:?} records one outcome");
    for key in ["raised", "message"] {
        assert!(
            matches!(row.get(key), Some(Value::String(said)) if !said.is_empty()),
            "{row:?} records its {key}"
        );
    }
}

/// `faulted` returns the fault text of row `id`. It panics where no row holds `id`, where the row's set
/// and edits do not build the judgment's arguments, where the row records a `returned` or no nonempty
/// `raised`, and where the judgment returns reasons.
fn faulted(id: &str) -> String {
    let row = row(id);
    raised(row);
    match judged(row) {
        Err(fault) => fault.to_string(),
        Ok(reasons) => panic!("{id} returns {reasons:?}"),
    }
}

/// A row that holds `stated` is counted and left to the case that names its difference. Each other row
/// returns the recorded reasons, or a fault that ends with the words [`fault_words`] gives for the
/// recorded class and message. The count of each kind is pinned, so a removed row fails the test.
#[test]
fn every_row_agrees_with_the_script() {
    let (mut returned, mut raised_count, mut stated) = (0, 0, 0);
    for row in rows().iter().map(object) {
        let id = text(at(row, "id"));
        if row.get("stated").is_some() {
            stated += 1;
            continue;
        }
        match (recorded_reasons(row), judged(row)) {
            (Some(recorded), Ok(reasons)) => {
                assert!(row.get("raised").is_none(), "{id}");
                assert_eq!(reasons, recorded, "{id}");
                returned += 1;
            }
            (None, Err(fault)) => {
                raised(row);
                let words = fault_words(row);
                assert!(fault.to_string().ends_with(&words), "{id}: {fault}");
                raised_count += 1;
            }
            (recorded, result) => {
                panic!(
                    "{id}: {result:?} against {recorded:?} or {:?}",
                    row.get("raised")
                )
            }
        }
    }
    assert_eq!((returned, raised_count, stated), (141, 51, 1));
}

#[test]
fn a_lone_surrogate_in_a_reason_is_the_code_point_and_not_its_escape() {
    let id = "1632: a first_failure with a lone surrogate";
    let reasons = judged(row(id)).expect("the row returns");
    assert_eq!(Some(&reasons), recorded_reasons(row(id)).as_ref());
    let escaped = Text::from(r"role a uncredited: \ud800");
    assert_eq!(reasons[0].to_string(), escaped.to_string());
    assert_ne!(reasons, [escaped]);
}

#[test]
fn the_envelope_is_the_recorded_object_member_for_member() {
    assert_eq!(*ENVELOPE, *at(&RECORDED, "envelope"));
    assert_eq!(
        json::line(&ENVELOPE),
        r#"{"version": 1, "section": "hardware"}"#
    );
}

/// The Rust parse refuses a summary line that holds a lone surrogate, so the summary holds no passing
/// line and the role's first evidence defect names it; the script reads the passing line and credits.
#[test]
fn a_summary_line_with_a_lone_surrogate_is_an_evidence_defect_and_no_fault() {
    let id = "1641: a summary line with a lone surrogate";
    let row = row(id);
    assert_eq!(*text(at(row, "stated")), "lone surrogate");
    assert_eq!(recorded_reasons(row), Some(Vec::new()));
    let reasons = judged(row).expect("the surrogate is no fault");
    assert_eq!(
        reasons,
        [Text::from(concat!(
            r"role a uncredited by its evidence: t::a exited 0 with ['note \ud800\ntest result: ok. ",
            "1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s']"
        ))]
    );
}

#[test]
fn the_recorded_file_names_its_commit_and_interpreter() {
    assert_eq!(provenance(&RECORDED, "profile_recorded.json", &[]), Ok(()));
}

/// The recorded manifest's one role with `kill`, `owner` of its last profile, `kill`, runs
/// `t::killed`, a case of the recording that the manifest check's table of kill roles' cases names
/// in no row. The check refuses the manifest for that case, at the last check of that role, and
/// passes the manifest's copy whose kill role runs the case the table names, so the recorded
/// manifest passes each other check.
#[test]
fn the_manifest_passes_its_check_but_for_its_kill_role_s_case_and_each_set_credits() {
    let manifest = at(&RECORDED, "manifest");
    let refused = check_manifest(manifest).expect_err("no row names the recorded kill role's case");
    let sentence = refused.sentence().expect("a refusal").to_string();
    let opening = "malformed hardware manifest: role kill/owner declares kill over the case \
                   t::killed, which no row of KILL_PARKS ";
    assert!(sentence.starts_with(opening), "{sentence}");
    let mut named = manifest.clone();
    apply(
        &mut named,
        &value(
            r#"[["profiles", "kill", "roles", "owner", "cases", 0, "id"],
                "net::host_pair_tests::the_owner_serves_the_volume"]"#,
        ),
    );
    check_manifest(&named).expect("the recorded manifest passes the check under the named case");
    let profiles = object(at(object(manifest), "profiles"));
    assert_eq!(
        profiles.iter().last().map(|(name, _)| name.to_string()),
        Some("kill".to_owned())
    );
    let sets = object(at(&RECORDED, "sets"));
    let names: Vec<String> = sets.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(
        names,
        [
            "two roles",
            "after its owner",
            "conjunction",
            "evidence",
            "kill"
        ]
    );
    for (name, _) in sets.iter() {
        for id in [
            format!("base: {name}"),
            format!("base: {name} under its revision"),
        ] {
            let held = row(&id);
            assert_eq!(text(at(held, "set")), name, "{id}");
            assert_eq!(
                edits(held).len(),
                usize::from(id.ends_with("revision")),
                "{id}"
            );
            assert!(agreed(&id).is_empty(), "{id}");
        }
    }
}

#[test]
fn a_receipt_outside_the_profile_is_named_in_argument_order() {
    alone(
        &[
            "1608: a third receipt of another envelope",
            "1608: a third receipt of another profile",
            "1608: a third receipt with no hardware",
            "1608: another envelope beside a hardware that is no object",
            "1608: another profile beside a role that is an array",
            "1608: a receipt that is an empty object",
        ],
        "a receipt outside profile plain",
    );
    assert_eq!(
        agreed("1608: an envelope of another section"),
        ["a receipt outside profile plain", "role a has 0 receipts"]
    );
}

/// The integer `hardware` makes a read of the section observable, since a read by key of an integer is a
/// fault.
#[test]
fn the_section_behind_another_envelope_is_not_read() {
    alone(
        &["1608: another envelope beside a hardware that is no object"],
        "a receipt outside profile plain",
    );
    assert_eq!(
        faulted("fault 1607: a hardware that is an integer behind the envelope"),
        "a receipt's `hardware`: an integer stands where an object is read by key"
    );
}

/// An envelope whose `version` is `1.0` or `true` equals the envelope, so the receipt is read as the
/// profile's and its own reason stands in place of a receipt outside the profile.
#[test]
fn an_envelope_of_equal_numbers_is_the_envelope() {
    let reasons = agreed("1607: an envelope version of 1.0 or true is the envelope");
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].starts_with("role a ran under manifest_sha256 'x', not "));
}

#[test]
fn an_undeclared_role_is_named_once_by_its_first_seen_value() {
    alone(
        &["1611: a third receipt of another role"],
        "role c is not declared",
    );
    alone(
        &[
            "1611: a third receipt with a null role",
            "1611: a third receipt without a role member",
        ],
        "role None is not declared",
    );
    alone(
        &["1611: roles 1, 1.0 and true are one role"],
        "role 1 is not declared",
    );
}

#[test]
fn a_declared_role_without_one_receipt_names_its_count() {
    alone(&["1615: a receipt dropped"], "role client has 0 receipts");
    alone(
        &["1615: the owner's receipt dropped"],
        "role owner has 0 receipts",
    );
    alone(
        &[
            "1615: a receipt twice",
            "1615: a receipt twice, both of another episode",
        ],
        "role a has 2 receipts",
    );
    for id in [
        "1615: no receipt at all",
        "1615: no receipt at all under a revision",
    ] {
        assert_eq!(
            agreed(id),
            ["role a has 0 receipts", "role b has 0 receipts"],
            "{id}"
        );
    }
}

#[test]
fn a_role_without_a_manifest_digest_is_named() {
    alone(
        &["1619: no manifest_sha256"],
        "role a records no manifest_sha256",
    );
}

#[test]
fn a_role_under_another_manifest_writes_the_recorded_digest_by_repr() {
    let digest = text(at(&RECORDED, "manifest_sha256")).to_string();
    alone(
        &["1621: another manifest_sha256"],
        &format!(
            "role b ran under manifest_sha256 '{}', not the current manifest's {digest}",
            "0".repeat(64)
        ),
    );
    alone(
        &["1621: a manifest_sha256 that is no string"],
        &format!("role b ran under manifest_sha256 5, not the current manifest's {digest}"),
    );
}

#[test]
fn an_uncredited_role_names_its_first_failure() {
    alone(
        &["1632: credited of 1", "1632: no credited"],
        "role a uncredited: None",
    );
    alone(&["1632: a first_failure"], "role a uncredited: t::a");
    alone(
        &["1632: a first_failure of false"],
        "role a uncredited: False",
    );
    assert!(agreed("1632: no first_failure").is_empty());
}

#[test]
fn the_first_of_a_role_s_reasons_that_holds_stands_alone() {
    alone(
        &["chain: uncredited ahead of counts, a modified tree, untracked files and evidence"],
        "role a uncredited: None",
    );
    alone(
        &["chain: counts ahead of a modified tree, untracked files and evidence"],
        "role a ran [('t::a', 2)], declared [('t::a', 1)]",
    );
    alone(
        &["chain: a modified tree ahead of untracked files and evidence"],
        "role a ran from a modified tree",
    );
    alone(
        &["chain: untracked files ahead of evidence"],
        "role a ran with untracked files ['notes.txt'] outside the artifacts",
    );
}

#[test]
fn a_role_of_two_cases_is_read_entry_by_entry_in_recorded_order() {
    assert!(agreed("two cases: a role of two cases credits").is_empty());
    alone(
        &["1634: the second entry's ignored differs"],
        "role a ran [('t::a', 1), ('t::a2', 1)], declared [('t::a', 1), ('t::a2', 1)]",
    );
    alone(
        &["1634: the second entry of another id"],
        "role a ran [('t::a', 1), ('t::z', 1)], declared [('t::a', 1), ('t::a2', 1)]",
    );
    alone(
        &["1634: two entries in the other order"],
        "role a ran [('t::a2', 1), ('t::a', 1)], declared [('t::a', 1), ('t::a2', 1)]",
    );
    assert_eq!(
        agreed("1634: one of two entries killed"),
        [
            "role owner ran [('t::killed', None), ('t::other', 1)], declared [('t::killed', 1)]",
            "the roles do not share one KESTRIKE_EVIDENCE evidence file"
        ]
    );
}

#[test]
fn a_role_that_ran_other_cases_or_counts_writes_both_lists_of_pairs() {
    alone(
        &["1634: an executed of 2", "1634: every count of 2"],
        "role a ran [('t::a', 2)], declared [('t::a', 1)]",
    );
    alone(
        &["1634: a killed role's listed and ignored of 2"],
        "role owner ran [('t::killed', 2)], declared [('t::killed', 1)]",
    );
    alone(
        &[
            "1634: a listed of 0",
            "1634: an ignored unequal to listed",
            "1634: a listed and an ignored of 2 beside an executed of 1",
        ],
        "role a ran [('t::a', 1)], declared [('t::a', 1)]",
    );
    alone(
        &["1634: a case of another id"],
        "role a ran [('t::z', 1)], declared [('t::a', 1)]",
    );
    alone(
        &[
            "1634: no recorded case",
            "1634: a section without cases",
            "1634: a section without cases under evidence",
        ],
        "role a ran [], declared [('t::a', 1)]",
    );
    alone(
        &[
            "1634: a kill role not killed",
            "1634: a kill role whose exit is not -9",
            "1634: a kill role without killed",
            "1634: a killed receipt under a declaration without kill",
        ],
        "role owner ran [('t::killed', None)], declared [('t::killed', 1)]",
    );
    assert!(agreed("1634: an executed of 1.0 and a listed of true count as 1").is_empty());
    assert!(agreed("1634: a kill of null still makes a kill role").is_empty());
}

#[test]
fn a_role_from_a_modified_tree_is_named() {
    alone(
        &[
            "1636: a modified tree",
            "1636: no dirty",
            "1636: a dirty of 0",
        ],
        "role b ran from a modified tree",
    );
}

#[test]
fn a_role_with_untracked_files_outside_the_artifacts_names_them() {
    alone(
        &["1638: an untracked file outside the artifacts"],
        "role a ran with untracked files ['notes.txt'] outside the artifacts",
    );
    alone(
        &["1638: no untracked record"],
        "role a ran with untracked files ['unrecorded'] outside the artifacts",
    );
    assert!(agreed("1638: an untracked file inside the artifacts").is_empty());
    alone(
        &["1638: the same file outside other artifacts"],
        "role b ran with untracked files ['target/hardware/a.log'] outside the artifacts",
    );
}

#[test]
fn a_role_with_evidence_defects_names_the_first() {
    alone(
        &[
            "1641: a duration past the deadline",
            "1641: the first of two defects",
        ],
        "role a uncredited by its evidence: t::a records no duration within its 10 s deadline: 100",
    );
}

/// A role whose receipt holds `device_stop` in a case's entry is not credited. The set credits as
/// recorded; with the member alone added to one case, the role is turned down by its evidence.
/// Behind a `stop`, the stopped case's sentence is the role's one reason, as it was.
///
/// The case rejects a judge that credits a receipt whose close recorded an unproven device stop.
#[test]
fn a_role_whose_case_records_an_unproven_device_stop_is_not_credited() {
    let set = Text::from("two roles");
    let judged = |edits: &str| {
        let Value::Array(edits) = value(edits) else {
            panic!("the edits are an array");
        };
        let reasons = judged_given(&arguments(&set, &edits)).expect("the set is judged");
        reasons.iter().map(Text::to_string).collect::<Vec<_>>()
    };
    assert_eq!(judged("[]"), Vec::<String>::new());
    assert_eq!(
        judged(r#"[[["receipts", 0, "hardware", "cases", 0, "device_stop"], "unproven"]]"#),
        [
            "role a uncredited by its evidence: t::a records an unproven stop of its device functions"
        ]
    );
    assert_eq!(
        judged(
            r#"[[["receipts", 0, "hardware", "cases", 0, "stop"], "lane signal 15"],
                [["receipts", 0, "hardware", "cases", 0, "device_stop"], "unproven"]]"#
        ),
        [
            "role a uncredited by its evidence: t::a stopped by lane signal 15; its output is cut off"
        ]
    );
}

#[test]
fn roles_without_one_evidence_digest_are_named() {
    let sentence = "the roles do not share one KESTRIKE_EVIDENCE evidence file";
    alone(
        &[
            "1649: one evidence digest differs",
            "1649: an entry without evidence",
            "1649: an evidence without a digest",
            "1649: no entry holds evidence",
            "1649: every digest is null",
            "1649: the second case's digest differs",
        ],
        sentence,
    );
    assert!(agreed("two cases: two cases share the evidence digest").is_empty());
    assert_eq!(
        agreed("1649: no receipt at all"),
        ["role a has 0 receipts", "role b has 0 receipts", sentence]
    );
}

#[test]
fn roles_under_different_platform_rows_are_named() {
    alone(
        &["1651: another platform row"],
        "the roles ran under different platform rows",
    );
}

#[test]
fn roles_under_different_episodes_are_named() {
    alone(
        &["1654: another episode"],
        "the roles ran under different episodes",
    );
}

#[test]
fn the_sets_hold_the_one_section_of_each_role_declared_or_not() {
    assert_eq!(
        agreed("1643: an undeclared role's one section joins the sets"),
        [
            "role c is not declared",
            "the roles ran under different episodes"
        ]
    );
    alone(
        &["1643: the sections of a role with two receipts join no set"],
        "role a has 2 receipts",
    );
}

#[test]
fn roles_under_different_revisions_are_named() {
    alone(
        &["1654: another revision"],
        "the roles ran under different revisions",
    );
}

#[test]
fn receipts_of_another_revision_than_the_caller_names_are_named() {
    alone(
        &["1657: the caller names another revision"],
        &format!(
            "the receipts name revision ['{}'], not {}",
            "c".repeat(40),
            "d".repeat(40)
        ),
    );
    alone(
        &["1657: 1.0 ahead of 1"],
        &format!("the receipts name revision ['1.0'], not {}", "c".repeat(40)),
    );
    assert_eq!(
        agreed("1657: the revisions are written sorted"),
        [
            "the roles ran under different revisions".to_owned(),
            format!(
                "the receipts name revision ['{}', '{}'], not {}",
                "c".repeat(40),
                "d".repeat(40),
                "c".repeat(40)
            ),
        ]
    );
    let reasons = agreed("1657: no revision recorded");
    assert_eq!(
        reasons.last().map(String::as_str),
        Some(
            format!(
                "the receipts name revision ['None'], not {}",
                "c".repeat(40)
            )
            .as_str()
        )
    );
}

#[test]
fn roles_under_different_toolchains_are_named_and_a_key_order_is_no_difference() {
    alone(
        &["1659: another toolchain"],
        "the roles ran under different toolchains",
    );
    assert!(agreed("1659: a key order alone is equal").is_empty());
}

#[test]
fn roles_with_different_dependencies_are_named() {
    alone(
        &["1661: another dependency list"],
        "the roles built different dependencies",
    );
    assert_eq!(
        agreed("1661: a key order alone differs")
            .last()
            .map(String::as_str),
        Some("the roles built different dependencies")
    );
}

#[test]
fn roles_under_different_build_environments_are_named_and_a_key_order_is_no_difference() {
    alone(
        &["1663: another build environment"],
        "the roles built under different build environments",
    );
    assert!(agreed("1663: a key order alone is equal").is_empty());
}

#[test]
fn every_class_of_reason_comes_in_the_script_s_order() {
    let digest = text(at(&RECORDED, "manifest_sha256")).to_string();
    let (ours, theirs) = ("c".repeat(40), "d".repeat(40));
    assert_eq!(
        agreed("order: every class of reason"),
        [
            "a receipt outside profile pair".to_owned(),
            "role stray is not declared".to_owned(),
            "role owner records no manifest_sha256".to_owned(),
            "role owner uncredited: None".to_owned(),
            format!("role client ran under manifest_sha256 'x', not the current manifest's {digest}"),
            "role client ran [('t::client', 2)], declared [('t::client', 1)]".to_owned(),
            "role r3 ran from a modified tree".to_owned(),
            "role r4 ran with untracked files ['notes.txt'] outside the artifacts".to_owned(),
            "role r5 uncredited by its evidence: t::r5 records no duration within its 10 s deadline: 100"
                .to_owned(),
            "role r6 has 0 receipts".to_owned(),
            "role r3 carries a misrouted event".to_owned(),
            "the roles do not share one KESTRIKE_EVIDENCE evidence file".to_owned(),
            "the roles ran under different platform rows".to_owned(),
            "the roles ran under different episodes".to_owned(),
            "the roles ran under different revisions".to_owned(),
            format!("the receipts name revision ['{ours}', '{theirs}'], not {ours}"),
            "the roles ran under different toolchains".to_owned(),
            "the roles built different dependencies".to_owned(),
            "the roles built under different build environments".to_owned(),
            "role client acknowledges no readiness the owner role recorded before its start"
                .to_owned(),
        ]
    );
}

#[test]
fn the_reasons_follow_the_receipts_for_roles_and_the_manifest_for_declarations() {
    assert_eq!(
        agreed("order: receipts against the manifest's order"),
        [
            "a receipt outside profile plain",
            "a receipt outside profile plain",
            "role z is not declared",
            "role c is not declared",
            "role a ran from a modified tree",
            "role b ran from a modified tree",
            "role z carries a misrouted event",
            "role b carries a misrouted event",
            "role a carries a misrouted event",
            "role c carries a misrouted event",
        ]
    );
}

#[test]
fn the_profile_s_conjunction_reaches_the_order_of_the_observed_events() {
    assert!(agreed("base: conjunction").is_empty());
    alone(
        &["order: a conjunction entry under another name"],
        "the episode lacks b:done after the conjunction's earlier entries",
    );
}

#[test]
fn each_fault_site_names_the_member_read_and_the_kind_found() {
    let keyed = "stands where an object is read by key";
    let items = "stands where items are read";
    let hashed = "stands where a key or a set member is read";
    for (id, fault) in [
        (
            "fault 1607: a hardware that is null behind the envelope",
            format!("a receipt's `hardware`: null {keyed}"),
        ),
        (
            "fault 1638: an untracked entry that is no string",
            "an untracked entry: an integer stands where a string is read".to_owned(),
        ),
        (
            "fault 1607: a hardware that is an array behind the envelope",
            format!("a receipt's `hardware`: an array {keyed}"),
        ),
        (
            "fault 1607: a hardware that is a string behind the envelope",
            format!("a receipt's `hardware`: a string {keyed}"),
        ),
        (
            "fault 1610: a role that is an array",
            format!("a section's `role`: an array {hashed}"),
        ),
        (
            "fault 1610: a role that is an object",
            format!("a section's `role`: an object {hashed}"),
        ),
        (
            "fault 1611: a profile that is an array",
            format!("the profile: an array {keyed}"),
        ),
        (
            "fault 1612: a profile that is a string where no receipt stands",
            format!("the profile: a string {keyed}"),
        ),
        (
            "fault 1611: a profile without roles",
            "the profile holds no `roles`".to_owned(),
        ),
        (
            "fault 1612: roles that are an array",
            format!("the profile's `roles`: an array {keyed}"),
        ),
        (
            "fault 1623: a declared role that is an array",
            format!("a declared role: an array {keyed}"),
        ),
        (
            "fault 1623: a declared role without cases",
            "a declared role holds no `cases`".to_owned(),
        ),
        (
            "fault 1623: declared cases that are an integer",
            format!("a declared role's `cases`: an integer {items}"),
        ),
        (
            "fault 1623: a declared case that is a string",
            format!("a declared case: a string {keyed}"),
        ),
        (
            "fault 1623: declared cases that are an object",
            format!("a declared case: a string {keyed}"),
        ),
        (
            "fault 1623: a declared case without id",
            "a declared case holds no `id`".to_owned(),
        ),
        (
            "fault 1623: a declared case without id ahead of one that is no object",
            "a declared case holds no `id`".to_owned(),
        ),
        (
            "fault 1623: a declared case without expected",
            "a declared case holds no `expected`".to_owned(),
        ),
        (
            "fault 1625: recorded cases that are an integer",
            format!("the receipt's `cases`: an integer {items}"),
        ),
        (
            "fault 1625: recorded cases that are null",
            format!("the receipt's `cases`: null {items}"),
        ),
        (
            "fault 1625: a recorded case that is an array",
            format!("a recorded case: an array {keyed}"),
        ),
        (
            "fault 1625: a killed role's recorded case that is a string",
            format!("a recorded case: a string {keyed}"),
        ),
        (
            "fault 1646: an evidence digest that is an array",
            format!("a recorded case's evidence `sha256`: an array {hashed}"),
        ),
        (
            "fault 1653: an episode that is an object",
            format!("a section's `episode`: an object {hashed}"),
        ),
        (
            "fault 1653: a revision that is an array",
            format!("a section's `revision`: an array {hashed}"),
        ),
    ] {
        assert_eq!(faulted(id), fault, "{id}");
    }
}

#[test]
fn a_receipt_of_each_kind_but_an_object_is_a_fault() {
    for (id, kind) in [
        ("fault 1606: a receipt that is null", "null"),
        ("fault 1606: a third receipt that is true", "a boolean"),
        (
            "fault 1606: a third receipt that is an integer",
            "an integer",
        ),
        ("fault 1606: a third receipt that is a float", "a float"),
        ("fault 1606: a receipt that is a string", "a string"),
        ("fault 1606: a receipt that is an array", "an array"),
    ] {
        assert_eq!(
            faulted(id),
            format!("a receipt: {kind} stands where an object is read by key"),
            "{id}"
        );
    }
}

/// The `hardware` sections of the receipts `given` holds, in order.
fn sections(given: &Value) -> Vec<&Object> {
    let Value::Array(receipts) = at(object(given), "receipts") else {
        panic!("the receipts are an array");
    };
    receipts
        .iter()
        .map(|receipt| object(at(object(receipt), "hardware")))
        .collect()
}

fn profile_of(given: &Value) -> &Object {
    object(at(object(given), "profile"))
}

#[test]
fn a_fault_of_recorded_defects_passes_through_whole() {
    let id = "fault passed on from recorded_defects: an executable that is an integer";
    let given = given_of(row(id));
    let profile = profile_of(&given);
    let declared = object(at(object(at(profile, "roles")), "a"));
    let expected = recorded_defects(
        at(object(&given), "platforms"),
        profile,
        declared,
        sections(&given)[0],
    )
    .expect_err("the executable is a fault of recorded_defects");
    assert!(row(id).get("raised").is_some());
    assert_eq!(judged_given(&given), Err(expected));
}

#[test]
fn a_fault_of_judge_order_passes_through_whole() {
    let id = "fault passed on from judge_order: observed events that are an integer";
    let given = given_of(row(id));
    let expected = judge_order(profile_of(&given), &sections(&given))
        .expect_err("the observed events are a fault of judge_order");
    assert!(row(id).get("raised").is_some());
    assert_eq!(judged_given(&given), Err(expected));
}

#[test]
fn a_fault_of_unmatched_acknowledgements_passes_through_whole() {
    for id in [
        "fault passed on from unmatched_acknowledgements: an acknowledges that is an array",
        "fault passed on from unmatched_acknowledgements: a declared role that is no object and has no receipt",
    ] {
        let given = given_of(row(id));
        let sections = sections(&given);
        let by_role: Vec<(&Value, Vec<&Object>)> = sections
            .iter()
            .map(|section| (at(section, "role"), vec![*section]))
            .collect();
        assert!(!same(by_role[0].0, by_role[1].0));
        let name = text(at(object(&given), "profile_name"));
        let expected = unmatched_acknowledgements(name, profile_of(&given), &by_role)
            .expect_err("the row is a fault of unmatched_acknowledgements");
        assert!(row(id).get("raised").is_some(), "{id}");
        assert_eq!(judged_given(&given), Err(expected), "{id}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_judgment_stands_as_the_hit_gate_s_lane() {
    let lane: &crate::hit_gate::Lane<'_> =
        &|p, n, f, r, d, v| judge_profile(p, n, f, r, d, Some(v));
    for id in [
        "base: two roles under its revision",
        "1657: the caller names another revision",
        "order: every class of reason",
    ] {
        let given = given_of(row(id));
        let fields = object(&given);
        let Value::Array(receipts) = at(fields, "receipts") else {
            panic!("the receipts are an array");
        };
        let through = lane(
            at(fields, "platforms"),
            text(at(fields, "profile_name")),
            at(fields, "profile"),
            receipts,
            text(at(fields, "manifest_sha256")),
            text(at(fields, "revision")),
        );
        assert_eq!(through, judged_given(&given), "{id}");
        assert_eq!(through.ok(), recorded_reasons(row(id)), "{id}");
    }
}

#[test]
fn roles_whose_evidence_digests_equal_as_numbers_share_one_digest() {
    assert!(agreed("1649: digests of true and 1 are one digest").is_empty());
}

#[test]
fn a_difference_is_found_at_the_first_section_that_differs() {
    let given = given_of(row("base: two roles"));
    let sections = sections(&given);
    let sections = [sections[0], sections[1], sections[0]];
    let reads = std::cell::Cell::new(0);
    let role_of = |section| {
        reads.set(reads.get() + 1);
        at(section, "role")
    };
    assert!(super::differ(&sections, role_of));
    assert_eq!(reads.get(), 2);
    assert!(!super::differ(&sections[..1], |section| at(
        section, "role"
    )));
    assert!(!super::differ(&[], |section| at(section, "role")));
    assert!(!super::differ(&[sections[0], sections[2]], |section| at(
        section, "role"
    )));
}

/// `receipts_of` returns `count` parsed receipts of the profile `plain`, the receipt at `at` under the
/// role `r{at}` with the additional hardware members supplied by `more(at)`.
fn receipts_of(count: usize, more: impl Fn(usize) -> String) -> Vec<Value> {
    let envelope = json::line(&ENVELOPE);
    let encoded: Vec<String> = (0..count)
        .map(|at| {
            format!(
                r#"{{"envelope": {envelope}, "hardware": {{"profile": "plain", "role": "r{at}"{}}}}}"#,
                more(at)
            )
        })
        .collect();
    match value(&format!("[{}]", encoded.join(","))) {
        Value::Array(receipts) => receipts,
        other => panic!("the receipts are an array, not {other:?}"),
    }
}

#[test]
fn receipts_of_100_000_roles_group_in_the_cpu_time_of_one_lookup_a_receipt() {
    let receipts = receipts_of(100_000, |_| String::new());
    let mut reasons = Vec::new();
    let (by_role, spent) = crate::json::tests::with_cpu_time(|| {
        super::grouped(&Text::from("plain"), &receipts, &mut reasons).expect("the receipts group")
    });
    assert_eq!(by_role.len(), 100_000);
    assert_eq!(*text(by_role[99_999].0), "r99999");
    assert!(reasons.is_empty());
    assert!(spent < std::time::Duration::from_secs(2), "{spent:?}");
}

#[test]
fn the_digests_of_100_000_cases_compare_in_the_cpu_time_of_one_comparison_a_case() {
    let cases: Vec<String> = (0..100_000)
        .map(|at| format!(r#"{{"evidence": {{"sha256": "d{at}"}}}}"#))
        .collect();
    let section = value(&format!(r#"{{"cases": [{}]}}"#, cases.join(",")));
    let sections = [object(&section)];
    let (shared, spent) =
        crate::json::tests::with_cpu_time(|| super::shares_one_evidence(&sections));
    assert_eq!(shared, Ok(false));
    assert!(spent < std::time::Duration::from_secs(2), "{spent:?}");
}

#[test]
fn an_edit_names_a_key_by_its_code_points() {
    let mut document = value(r#"{"\ud800": {"k": 1}, "\\ud800": {"k": 2}}"#);
    apply(&mut document, &value(r#"[["\ud800", "k"], 5]"#));
    assert_eq!(
        document,
        value(r#"{"\ud800": {"k": 5}, "\\ud800": {"k": 2}}"#)
    );
    apply(&mut document, &value(r#"[["\\ud800", "k"], 7]"#));
    assert_eq!(
        document,
        value(r#"{"\ud800": {"k": 5}, "\\ud800": {"k": 7}}"#)
    );
    apply(&mut document, &value(r#"[["\ud800"]]"#));
    assert_eq!(document, value(r#"{"\\ud800": {"k": 7}}"#));
    apply(&mut document, &value(r#"[["\ud800"], 1]"#));
    assert_eq!(document, value(r#"{"\\ud800": {"k": 7}, "\ud800": 1}"#));
}

#[test]
fn each_role_is_compared_with_the_caller_s_manifest_digest() {
    let recorded = text(at(&RECORDED, "manifest_sha256")).to_string();
    let caller = "e".repeat(64);
    assert_eq!(
        agreed("1621: the caller names another manifest digest"),
        ["a", "b"].map(|role| format!(
            "role {role} ran under manifest_sha256 '{recorded}', not the current manifest's {caller}"
        ))
    );
}

#[test]
fn an_envelope_with_one_member_more_or_a_section_without_profile_is_outside_the_profile() {
    assert_eq!(
        agreed("1608: an envelope with one member more"),
        ["a receipt outside profile plain", "role a has 0 receipts"]
    );
    alone(
        &["1608: a third receipt whose hardware holds no profile"],
        "a receipt outside profile plain",
    );
}

#[test]
fn roles_group_by_same_and_the_first_seen_value_names_the_group() {
    alone(
        &["1611: roles true, 1.0 and 1 are one role named by the first"],
        "role True is not declared",
    );
    alone(
        &["1611: a NaN role on two receipts is one role"],
        "role nan is not declared",
    );
    assert_eq!(
        agreed("1611: roles null and 1 are two roles"),
        [
            "role None is not declared",
            "role 1 is not declared",
            "the roles ran under different episodes"
        ]
    );
    assert_eq!(
        agreed("1611: roles true, c, the text 1 and 1 are three roles"),
        [
            "role True is not declared",
            "role c is not declared",
            "role 1 is not declared"
        ]
    );
    assert_eq!(
        agreed("1611: roles 1, c and the text 1 are three roles"),
        [
            "role 1 is not declared",
            "role c is not declared",
            "role 1 is not declared"
        ]
    );
}

#[test]
fn each_declared_count_and_each_entry_s_counters_are_read() {
    assert!(agreed("two cases: a second case declared 2 that ran 2 credits").is_empty());
    assert!(agreed("kill: a case declared 2 that was listed 2 credits").is_empty());
    alone(
        &["1634: a second case declared 2 that ran 1"],
        "role a ran [('t::a', 1), ('t::a2', 1)], declared [('t::a', 1), ('t::a2', 2)]",
    );
    alone(
        &["1634: a killed role's ignored of 0"],
        "role owner ran [('t::killed', 1)], declared [('t::killed', 1)]",
    );
    alone(
        &["1634: a kill role whose killed is false"],
        "role owner ran [('t::killed', None)], declared [('t::killed', 1)]",
    );
    assert_eq!(
        agreed("1634: one of two entries killed, the killed one second"),
        [
            "role owner ran [('t::other', 1), ('t::killed', None)], declared [('t::killed', 1)]",
            "the roles do not share one KESTRIKE_EVIDENCE evidence file"
        ]
    );
    alone(
        &["1634: the first entry's ignored differs"],
        "role a ran [('t::a', 1), ('t::a2', 1)], declared [('t::a', 1), ('t::a2', 1)]",
    );
    alone(
        &["1634: the first entry of another id"],
        "role a ran [('t::z', 1), ('t::a2', 1)], declared [('t::a', 1), ('t::a2', 1)]",
    );
}

#[test]
fn every_digest_is_compared_and_every_digest_s_kind_is_read() {
    alone(
        &[
            "1649: the first case's digest differs",
            "1649: the last of three digests differs",
        ],
        "the roles do not share one KESTRIKE_EVIDENCE evidence file",
    );
    assert!(agreed("1649: two NaN digests are one digest").is_empty());
    assert!(agreed("1649: an array digest under a profile without evidence").is_empty());
    let hashed = "stands where a key or a set member is read";
    for (id, fault) in [
        (
            "fault 1646: an array digest behind a digest that differs",
            format!("a recorded case's evidence `sha256`: an array {hashed}"),
        ),
        (
            "fault 1646: an array digest behind two digests that differ",
            format!("a recorded case's evidence `sha256`: an array {hashed}"),
        ),
        (
            "fault 1646: an array digest behind an entry without evidence",
            format!("a recorded case's evidence `sha256`: an array {hashed}"),
        ),
        (
            "fault 1646: an object digest behind an evidence without a digest",
            format!("a recorded case's evidence `sha256`: an object {hashed}"),
        ),
        (
            "fault 1653: an episode that is an object behind two episodes",
            format!("a section's `episode`: an object {hashed}"),
        ),
        (
            "fault 1653: a revision that is an array behind two revisions",
            format!("a section's `revision`: an array {hashed}"),
        ),
    ] {
        assert_eq!(faulted(id), fault, "{id}");
    }
}

#[test]
fn a_reason_that_holds_leaves_the_later_members_of_the_chain_unread() {
    alone(
        &["chain: uncredited ahead of an untracked entry that is no string"],
        "role a uncredited: None",
    );
    alone(
        &["chain: a modified tree ahead of an executable that is no object"],
        "role a ran from a modified tree",
    );
    alone(
        &["1615: a duplicate section with a recorded case that is an array"],
        "role a has 2 receipts",
    );
    let keyed = "stands where an object is read by key";
    assert_eq!(
        faulted("fault 1623: a declared case that is a string under an uncredited receipt"),
        format!("a declared case: a string {keyed}")
    );
    assert_eq!(
        faulted("fault 1625: a recorded case that is an array under an uncredited receipt"),
        format!("a recorded case: an array {keyed}")
    );
}

#[test]
fn an_absent_member_reads_as_the_script_s_default() {
    alone(
        &["1634: a recorded case without id"],
        "role a ran [(None, 1)], declared [('t::a', 1)]",
    );
    alone(
        &["1634: a recorded case without executed"],
        "role a ran [('t::a', None)], declared [('t::a', 1)]",
    );
    alone(
        &[
            "1634: a recorded case without listed",
            "1634: a recorded case without ignored",
        ],
        "role a ran [('t::a', 1)], declared [('t::a', 1)]",
    );
    alone(
        &["1634: a killed case without exit"],
        "role owner ran [('t::killed', None)], declared [('t::killed', 1)]",
    );
    alone(
        &["1638: a section without artifacts"],
        "role a ran with untracked files ['unrecorded'] outside the artifacts",
    );
    for (id, defect, shared) in [
        (
            "1654: a section without episode",
            "the receipt names no episode or revision",
            "the roles ran under different episodes",
        ),
        (
            "1659: a section without toolchain",
            "the receipt names no toolchain",
            "the roles ran under different toolchains",
        ),
        (
            "1661: a section without dependencies",
            "the receipt names no resolved dependencies",
            "the roles built different dependencies",
        ),
        (
            "1663: a section without build_environment",
            "the receipt records no build environment",
            "the roles built under different build environments",
        ),
    ] {
        assert_eq!(
            agreed(id),
            [
                format!("role b uncredited by its evidence: {defect}"),
                shared.to_owned()
            ],
            "{id}"
        );
    }
}

/// The profile declares 100,000 roles `d0` to `d99999` and the receipts name 100,000 other roles.
/// `judge_profile` checks each receipt role against the declared names and each declared name against
/// the receipts' roles. A full scan compares 100,000 names per lookup, or 10,000,000,000 pairs per
/// direction.
#[test]
fn receipts_of_100_000_undeclared_roles_beside_100_000_declared_roles_are_judged_in_five_seconds_of_cpu_time()
 {
    let receipts = receipts_of(100_000, |at| {
        format!(r#", "episode": "e{at}", "revision": "v{at:06}""#)
    });
    let declared: Vec<String> = (0..100_000).map(|at| format!(r#""d{at}": {{}}"#)).collect();
    let profile = value(&format!(r#"{{"roles": {{{}}}}}"#, declared.join(",")));
    drop(declared);
    let manifest = object(at(&RECORDED, "manifest"));
    let digest = text(at(&RECORDED, "manifest_sha256"));
    let revision = Text::from("v");
    let (reasons, spent) = crate::json::tests::with_cpu_time(|| {
        judge_profile(
            at(manifest, "platforms"),
            &Text::from("plain"),
            &profile,
            &receipts,
            digest,
            Some(&revision),
        )
        .expect("the receipts are judged")
    });
    assert!(spent < std::time::Duration::from_secs(5), "{spent:?}");
    let mut expected: Vec<String> = (0..100_000)
        .map(|at| format!("role r{at} is not declared"))
        .collect();
    expected.extend((0..100_000).map(|at| format!("role d{at} has 0 receipts")));
    expected.push("the roles ran under different episodes".to_owned());
    expected.push("the roles ran under different revisions".to_owned());
    let named = (0..100_000).map(|at| format!("'v{at:06}'"));
    expected.push(format!(
        "the receipts name revision [{}], not v",
        named.collect::<Vec<_>>().join(", ")
    ));
    let differs = reasons
        .iter()
        .zip(&expected)
        .position(|(reason, wanted)| *reason != wanted.as_str());
    assert_eq!((reasons.len(), differs), (expected.len(), None));
}

/// Each row but the one of an episode and a revision holds two values whose faults the script raises
/// as two classes, so the recorded class names the pass the script reads first. An episode and a
/// revision are read in one pass and raise one class, so that row's recording leaves their order open.
#[test]
fn of_two_faults_the_one_the_judgment_reads_first_is_returned() {
    let keyed = "stands where an object is read by key";
    let hashed = "stands where a key or a set member is read";
    for (id, class, fault) in [
        (
            "a receipt that is no object ahead of roles that are an integer",
            "AttributeError",
            format!("a receipt: an integer {keyed}"),
        ),
        (
            "a declared case that is a string ahead of a recorded case that is an integer",
            "TypeError",
            format!("a declared case: a string {keyed}"),
        ),
        (
            "an executable that is an integer ahead of observed events that are an integer",
            "AttributeError",
            format!("the receipt's `executable`: an integer {keyed}"),
        ),
        (
            "observed events that are an integer ahead of a declared role that is an integer",
            "TypeError",
            "the `observed` of a case of role a: an integer stands where items are read".to_owned(),
        ),
        (
            "a digest that is an array ahead of a declared role that is an integer",
            "TypeError",
            format!("a recorded case's evidence `sha256`: an array {hashed}"),
        ),
        (
            "an episode that is an object ahead of a revision that is an array",
            "TypeError",
            format!("a section's `episode`: an object {hashed}"),
        ),
        (
            "a revision that is an array ahead of a declared role that is an integer",
            "TypeError",
            format!("a section's `revision`: an array {hashed}"),
        ),
    ] {
        let id = format!("two faults: {id}");
        assert_eq!(*text(at(row(&id), "raised")), class, "{id}");
        assert_eq!(faulted(&id), fault, "{id}");
    }
}
