use std::collections::BTreeSet;
use std::sync::LazyLock;
use std::thread;

use super::safety_gaps;
use crate::hit_gate::test_support::CAMPAIGN;
use crate::json::{self, Object, Value};
use crate::text::Text;

pub(crate) static SAFETY: LazyLock<Value> = LazyLock::new(|| {
    value(&format!(
        r#"{{"tag": {{"key": "kestrike-campaign", "value": "{CAMPAIGN}"}}, "owner": "qualification",
            "budget_usd": 40, "deadline": "2031-01-01T00:00:00Z", "teardown_on_failure": true,
            "preexisting": ["vol-other"],
            "resources": [{{"id": "i-1", "tags": {{"kestrike-campaign": "{CAMPAIGN}", "owner": "qualification"}}}}],
            "teardown": ["i-1"], "standing": ["i-owner", "i-client", "vol-1"], "residue": []}}"#
    ))
});

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("safety_recorded.json")).expect("the recorded file is JSON")
});

const BOUND: [&str; 3] = ["i-owner", "i-client", "vol-1"];
const UNTAGGED: &str = "i-1 lacks the campaign tag or the ownership guard";
const NO_IDS: &str =
    "no create, teardown, standing or preexisting-resource record of non-empty string ids";
const NO_TAG: &str = "the campaign's dedicated tag must carry the campaign id";
const NO_BUDGET: &str = "no budget or UTC deadline";
const NEITHER: &str = "which the safety manifest lists neither as creates nor as standing";

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text} is JSON: {error:?}"))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn object_mut(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn campaign() -> Value {
    Value::String(Text::from(CAMPAIGN))
}

fn edited(edit: &str) -> Value {
    let mut safety = SAFETY.clone();
    for (key, member) in object(&value(edit)).iter() {
        object_mut(&mut safety).insert(key.clone(), member.clone());
    }
    safety
}

fn without(mut safety: Value, key: &str) -> Value {
    object_mut(&mut safety).remove(key);
    safety
}

fn texts(ids: &[&str]) -> BTreeSet<Text> {
    ids.iter().map(|id| Text::from(*id)).collect()
}

fn recorded_gaps(row: &Value) -> Vec<Text> {
    match object(row).get("gaps") {
        Some(Value::Array(gaps)) => gaps
            .iter()
            .map(|gap| match gap {
                Value::String(gap) => gap.clone(),
                other => panic!("a recorded gap is a text, not {other:?}"),
            })
            .collect(),
        other => panic!("a recorded row holds its gaps, not {other:?}"),
    }
}

fn rows(case: &str) -> &'static Object {
    match object(&RECORDED).get("cases") {
        Some(Value::Object(cases)) => object(
            cases
                .get(case)
                .unwrap_or_else(|| panic!("the case {case} is recorded")),
        ),
        _ => panic!("the recorded file holds its cases"),
    }
}

fn recorded_bound(row: &Value) -> BTreeSet<Text> {
    match object(row).get("bound") {
        Some(Value::Array(ids)) => ids
            .iter()
            .map(|id| match id {
                Value::String(id) => id.clone(),
                other => panic!("a bound id is a text, not {other:?}"),
            })
            .collect(),
        other => panic!("a recorded row holds its bound ids, not {other:?}"),
    }
}

fn check(case: &str, row: &str, safety: &Value, campaign: &Value, bound: &[&str]) -> Vec<Text> {
    let recorded = rows(case)
        .get(row)
        .unwrap_or_else(|| panic!("the row {row} of {case} is recorded"));
    assert_eq!(
        object(recorded).get("safety"),
        Some(safety),
        "{case}: {row}"
    );
    assert_eq!(
        object(recorded).get("campaign"),
        Some(campaign),
        "{case}: {row}"
    );
    let bound = texts(bound);
    assert_eq!(recorded_bound(recorded), bound, "{case}: {row}");
    let gaps = safety_gaps(safety, campaign, &bound);
    assert_eq!(gaps, recorded_gaps(recorded), "{case}: {row}");
    gaps
}

fn checked(case: &str, table: &[(&str, Value, Value, &[&str])]) -> Vec<Vec<Text>> {
    assert_eq!(
        rows(case).len(),
        table.len(),
        "every row of {case} is built"
    );
    (table.iter())
        .map(|(row, safety, campaign, bound)| check(case, row, safety, campaign, bound))
        .collect()
}

fn on_campaign(
    table: Vec<(&'static str, Value)>,
) -> Vec<(&'static str, Value, Value, &'static [&'static str])> {
    (table.into_iter())
        .map(|(row, safety)| (row, safety, campaign(), &[] as &[&str]))
        .collect()
}

fn assert_gaps(found: &[Text], expected: &[&str]) {
    assert_eq!(found, expected);
}

#[test]
fn a_guarded_campaign_has_no_gap() {
    let table = on_campaign(vec![
        ("SAFETY", SAFETY.clone()),
        (
            "a budget of 10 ** 400",
            edited(&format!(r#"{{"budget_usd": 1{}}}"#, "0".repeat(400))),
        ),
    ]);
    for gaps in checked("a_guarded_campaign_has_no_gap", &table) {
        assert_gaps(&gaps, &[]);
    }
}

#[test]
fn each_missing_guard_is_exactly_its_gap() {
    let edits: [(&str, &str, &[&str]); 17] = [
        (
            "untagged create",
            r#"{"resources": [{"id": "i-1", "tags": {"owner": "qualification"}}]}"#,
            &[UNTAGGED],
        ),
        (
            "no owner",
            r#"{"owner": ""}"#,
            &["no ownership guard", UNTAGGED],
        ),
        ("no budget", r#"{"budget_usd": 0}"#, &[NO_BUDGET]),
        ("no deadline", r#"{"deadline": "soon"}"#, &[NO_BUDGET]),
        (
            "an impossible deadline",
            r#"{"deadline": "2031-02-30T00:00:00Z"}"#,
            &[NO_BUDGET],
        ),
        (
            "no teardown on failure",
            r#"{"teardown_on_failure": false}"#,
            &["no teardown on failure"],
        ),
        (
            "a preexisting resource torn down",
            r#"{"teardown": ["i-1", "vol-other"]}"#,
            &[
                "the campaign touched preexisting resources ['vol-other']",
                "teardown ['i-1', 'vol-other'] is not every create ['i-1']",
            ],
        ),
        (
            "no preexisting inventory",
            r#"{"preexisting": null}"#,
            &[NO_IDS],
        ),
        (
            "a create with no id",
            r#"{"resources": [{"tags": {}}], "teardown": [null]}"#,
            &[NO_IDS],
        ),
        (
            "a create never torn down",
            r#"{"teardown": []}"#,
            &["teardown [] is not every create ['i-1']"],
        ),
        ("no standing list", r#"{"standing": null}"#, &[NO_IDS]),
        (
            "a standing id that is no string",
            r#"{"standing": ["i-owner", 7]}"#,
            &[NO_IDS],
        ),
        ("an empty standing id", r#"{"standing": [""]}"#, &[NO_IDS]),
        (
            "a create also listed as standing",
            r#"{"standing": ["i-1"]}"#,
            &["standing resources ['i-1'] are also creates or torn down"],
        ),
        (
            "a standing resource torn down",
            r#"{"standing": ["i-owner"], "teardown": ["i-1", "i-owner"]}"#,
            &[
                "standing resources ['i-owner'] are also creates or torn down",
                "teardown ['i-1', 'i-owner'] is not every create ['i-1']",
            ],
        ),
        (
            "a preexisting resource listed as standing",
            r#"{"standing": ["vol-other"]}"#,
            &["the campaign touched preexisting resources ['vol-other']"],
        ),
        (
            "residue found",
            r#"{"residue": ["i-1"]}"#,
            &["residue verification found ['i-1']"],
        ),
    ];
    let case = "each_missing_guard_is_exactly_its_gap";
    assert_eq!(
        rows(case).len(),
        edits.len() + 4,
        "every row of {case} is built"
    );
    for (row, edit, expected) in edits {
        assert_gaps(&check(case, row, &edited(edit), &campaign(), &[]), expected);
    }
    let gaps = check(case, "no manifest", &Value::Null, &campaign(), &[]);
    assert_gaps(&gaps, &["the campaign records no safety manifest"]);
    for (row, id) in [
        ("campaign None", "null"),
        ("campaign ''", r#""""#),
        ("campaign 'c2'", r#""c2""#),
    ] {
        let gaps = check(case, row, &SAFETY, &value(id), &[]);
        assert!(gaps.iter().any(|gap| *gap == NO_TAG), "{row}: {gaps:?}");
    }
}

fn created(ids: &[&str]) -> String {
    let resources: Vec<String> = (ids.iter())
        .map(|id| {
            format!(
                r#"{{"id": "{id}", "tags": {{"kestrike-campaign": "{CAMPAIGN}", "owner": "qualification"}}}}"#
            )
        })
        .collect();
    let teardown: Vec<String> = ids.iter().map(|id| format!(r#""{id}""#)).collect();
    format!(
        r#""resources": [{}], "teardown": [{}]"#,
        resources.join(", "),
        teardown.join(", ")
    )
}

#[test]
fn each_bound_host_and_volume_is_a_guarded_create_or_a_standing_resource() {
    let neither = |ids: &str| format!("the admitted runs bind {ids}, {NEITHER}");
    let all = neither("['i-client', 'i-owner', 'vol-1']");
    let table: [(&str, String, Vec<String>); 9] = [
        ("every bound id standing", "{}".to_owned(), vec![]),
        (
            "every bound id a guarded create",
            format!(r#"{{{}, "standing": []}}"#, created(&BOUND)),
            vec![],
        ),
        (
            "hosts standing and the volume a create",
            format!(
                r#"{{{}, "standing": ["i-owner", "i-client"]}}"#,
                created(&["vol-1"])
            ),
            vec![],
        ),
        (
            "no bound id listed",
            r#"{"standing": []}"#.to_owned(),
            vec![all.clone()],
        ),
        (
            "no list at all",
            format!(r#"{{{}, "standing": []}}"#, created(&[])),
            vec![all],
        ),
        (
            "the volume unlisted",
            r#"{"standing": ["i-owner", "i-client"]}"#.to_owned(),
            vec![neither("['vol-1']")],
        ),
        (
            "a host unlisted beside creates",
            format!(r#"{{{}, "standing": []}}"#, created(&["i-owner", "vol-1"])),
            vec![neither("['i-client']")],
        ),
        (
            "a bound volume the campaign must leave alone",
            r#"{"preexisting": ["vol-1"], "standing": ["i-owner", "i-client"]}"#.to_owned(),
            vec!["the campaign touched preexisting resources ['vol-1']".to_owned()],
        ),
        (
            "a bound host the campaign must leave alone, listed as standing",
            r#"{"preexisting": ["i-owner"]}"#.to_owned(),
            vec!["the campaign touched preexisting resources ['i-owner']".to_owned()],
        ),
    ];
    let case = "each_bound_host_and_volume_is_a_guarded_create_or_a_standing_resource";
    assert_eq!(
        rows(case).len(),
        table.len(),
        "every row of {case} is built"
    );
    for (row, edit, expected) in &table {
        let gaps = check(case, row, &edited(edit), &campaign(), &BOUND);
        let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
        assert_gaps(&gaps, &expected);
    }
}

#[test]
fn a_safety_value_that_is_no_object_is_the_one_gap() {
    let table = on_campaign(vec![
        ("null", Value::Null),
        ("a list", Value::Array(vec![SAFETY.clone()])),
        ("a text", value(r#""safety""#)),
        ("a number", value("7")),
    ]);
    for gaps in checked("a_safety_value_that_is_no_object_is_the_one_gap", &table) {
        assert_gaps(&gaps, &["the campaign records no safety manifest"]);
    }
}

fn bare(edit: &str) -> Value {
    let mut safety = edited(r#"{"resources": [], "teardown": []}"#);
    for (key, member) in object(&value(edit)).iter() {
        object_mut(&mut safety).insert(key.clone(), member.clone());
    }
    safety
}

#[test]
fn the_tag_gap_stands_alone_on_a_manifest_with_no_resource() {
    let other = value(r#""c2""#);
    let table = [
        ("another campaign id", bare("{}"), other, &[] as &[&str]),
        ("no tag", without(bare("{}"), "tag"), campaign(), &[]),
        (
            "a tag that is no object",
            bare(&format!(
                r#"{{"tag": ["kestrike-campaign", "{CAMPAIGN}"]}}"#
            )),
            campaign(),
            &[],
        ),
        (
            "an empty key",
            bare(&format!(
                r#"{{"tag": {{"key": "", "value": "{CAMPAIGN}"}}}}"#
            )),
            campaign(),
            &[],
        ),
        (
            "a key that is no text",
            bare(&format!(
                r#"{{"tag": {{"key": 7, "value": "{CAMPAIGN}"}}}}"#
            )),
            campaign(),
            &[],
        ),
        (
            "a value of another campaign",
            bare(r#"{"tag": {"key": "kestrike-campaign", "value": "c2"}}"#),
            campaign(),
            &[],
        ),
    ];
    for gaps in checked(
        "the_tag_gap_stands_alone_on_a_manifest_with_no_resource",
        &table,
    ) {
        assert_gaps(&gaps, &[NO_TAG]);
    }
}

#[test]
fn the_ownership_gap_stands_alone_on_a_manifest_with_no_resource() {
    let table = on_campaign(vec![
        ("an empty owner", bare(r#"{"owner": ""}"#)),
        ("no owner", without(bare("{}"), "owner")),
        ("an owner that is no text", bare(r#"{"owner": 7}"#)),
    ]);
    for gaps in checked(
        "the_ownership_gap_stands_alone_on_a_manifest_with_no_resource",
        &table,
    ) {
        assert_gaps(&gaps, &["no ownership guard"]);
    }
}

#[test]
fn the_id_record_gap_ends_the_list_and_drops_the_residue() {
    let table = on_campaign(vec![
        (
            "behind the ownership gap, with residue",
            edited(r#"{"owner": "", "residue": ["i-1"], "standing": null}"#),
        ),
        (
            "resources that are no list",
            edited(r#"{"resources": {"id": "i-1"}}"#),
        ),
        (
            "a resource that is no object",
            edited(r#"{"resources": ["i-1"]}"#),
        ),
        (
            "an empty teardown id",
            edited(r#"{"teardown": ["i-1", ""]}"#),
        ),
        ("no teardown list", without(SAFETY.clone(), "teardown")),
    ]);
    let found = checked(
        "the_id_record_gap_ends_the_list_and_drops_the_residue",
        &table,
    );
    assert_gaps(&found[0], &["no ownership guard", NO_IDS]);
    for gaps in &found[1..] {
        assert_gaps(gaps, &[NO_IDS]);
    }
}

#[test]
fn a_resource_whose_tags_are_no_object_lacks_the_tag() {
    let tagged = |tags: &str| {
        edited(&format!(
            r#"{{"resources": [{{"id": "i-1", "tags": {tags}}}]}}"#
        ))
    };
    let table = on_campaign(vec![
        (
            "a list",
            tagged(&format!(r#"["kestrike-campaign", "{CAMPAIGN}"]"#)),
        ),
        ("null", tagged("null")),
        ("a text", tagged(r#""owner""#)),
        ("no tags", edited(r#"{"resources": [{"id": "i-1"}]}"#)),
    ]);
    for gaps in checked("a_resource_whose_tags_are_no_object_lacks_the_tag", &table) {
        assert_gaps(&gaps, &[UNTAGGED]);
    }
}

#[test]
fn each_resource_of_a_repeated_id_is_judged() {
    let guarded = format!(r#"{{"kestrike-campaign": "{CAMPAIGN}", "owner": "qualification"}}"#);
    let table = on_campaign(vec![
        (
            "one guarded, one not",
            edited(&format!(
                r#"{{"resources": [{{"id": "i-1", "tags": {guarded}}}, {{"id": "i-1", "tags": {{}}}}]}}"#
            )),
        ),
        (
            "neither guarded",
            edited(r#"{"resources": [{"id": "i-1"}, {"id": "i-1"}]}"#),
        ),
        (
            "both guarded",
            edited(&format!(
                r#"{{"resources": [{{"id": "i-1", "tags": {guarded}}}, {{"id": "i-1", "tags": {guarded}}}]}}"#
            )),
        ),
    ]);
    let found = checked("each_resource_of_a_repeated_id_is_judged", &table);
    assert_gaps(&found[0], &[UNTAGGED]);
    assert_gaps(&found[1], &[UNTAGGED, UNTAGGED]);
    assert_gaps(&found[2], &[]);
}

#[test]
fn an_absent_residue_is_written_none() {
    let table = on_campaign(vec![
        ("absent", without(SAFETY.clone(), "residue")),
        ("null", edited(r#"{"residue": null}"#)),
        ("an empty object", edited(r#"{"residue": {}}"#)),
        ("an empty text", edited(r#"{"residue": ""}"#)),
        (
            "a list of a text with a quote",
            edited(r#"{"residue": ["vol-'1'", 7.5, true]}"#),
        ),
    ]);
    let found = checked("an_absent_residue_is_written_none", &table);
    let written = ["None", "None", "{}", "''", r#"["vol-'1'", 7.5, True]"#];
    for (gaps, written) in found.iter().zip(written) {
        assert_gaps(gaps, &[&format!("residue verification found {written}")]);
    }
}

#[test]
fn numbers_and_booleans_compare_by_value() {
    let owned = |owner: &str, tag: &str| {
        edited(&format!(
            r#"{{"owner": {owner}, "resources": [{{"id": "i-1", "tags": {{"kestrike-campaign": "{CAMPAIGN}", "owner": {tag}}}}}]}}"#
        ))
    };
    let table = on_campaign(vec![
        ("an owner of 7 and a tag of 7.0", owned("7", "7.0")),
        ("an owner of 1 and a tag of true", owned("1", "true")),
        ("an owner of 7 and a tag of 7.5", owned("7", "7.5")),
        (
            "owners of equal lists",
            owned(r#"[1, "q"]"#, r#"[1.0, "q"]"#),
        ),
        (
            "no owner in the manifest or the tags",
            without(
                edited(&format!(
                    r#"{{"resources": [{{"id": "i-1", "tags": {{"kestrike-campaign": "{CAMPAIGN}"}}}}]}}"#
                )),
                "owner",
            ),
        ),
    ]);
    let found = checked("numbers_and_booleans_compare_by_value", &table);
    for at in [0, 1, 3, 4] {
        assert_gaps(&found[at], &["no ownership guard"]);
    }
    assert_gaps(&found[2], &["no ownership guard", UNTAGGED]);
}

#[test]
fn an_empty_bound_binds_nothing() {
    let table = on_campaign(vec![
        ("SAFETY", SAFETY.clone()),
        ("no standing resource", edited(r#"{"standing": []}"#)),
    ]);
    for gaps in checked("an_empty_bound_binds_nothing", &table) {
        assert_gaps(&gaps, &[]);
    }
    let unlisted = safety_gaps(&edited(r#"{"standing": []}"#), &campaign(), &texts(&BOUND));
    assert_gaps(
        &unlisted,
        &[&format!(
            "the admitted runs bind ['i-client', 'i-owner', 'vol-1'], {NEITHER}"
        )],
    );
}

#[test]
fn only_the_boolean_true_is_teardown_on_failure() {
    let table = on_campaign(vec![
        ("true", SAFETY.clone()),
        ("1", edited(r#"{"teardown_on_failure": 1}"#)),
        ("1.0", edited(r#"{"teardown_on_failure": 1.0}"#)),
        (
            "the text true",
            edited(r#"{"teardown_on_failure": "true"}"#),
        ),
        ("absent", without(SAFETY.clone(), "teardown_on_failure")),
    ]);
    let found = checked("only_the_boolean_true_is_teardown_on_failure", &table);
    assert_gaps(&found[0], &[]);
    for gaps in &found[1..] {
        assert_gaps(gaps, &["no teardown on failure"]);
    }
}

fn deadline(deadline: Value) -> Value {
    let mut safety = SAFETY.clone();
    object_mut(&mut safety).insert("deadline", deadline);
    safety
}

fn quoted(text: &str) -> Value {
    Value::String(Text::from(text))
}

#[test]
fn the_deadline_is_held_to_its_form() {
    let dated = [
        ("the canonical form", "2031-01-01T00:00:00Z"),
        ("second 59", "2031-01-01T00:00:59Z"),
        ("year 0001", "0001-01-01T00:00:00Z"),
        ("year 9999", "9999-12-31T23:59:59Z"),
        ("29 February of a leap year", "2028-02-29T00:00:00Z"),
    ];
    let undated = [
        ("second 60", "2031-01-01T00:00:60Z"),
        ("second 61", "2031-01-01T00:00:61Z"),
        ("year 0000", "0000-01-01T00:00:00Z"),
        ("30 February", "2031-02-30T00:00:00Z"),
        ("29 February of a common year", "2027-02-29T00:00:00Z"),
        ("month 13", "2031-13-01T00:00:00Z"),
        ("hour 24", "2031-01-01T24:00:00Z"),
        ("a trailing line feed", "2031-01-01T00:00:00Z\n"),
        ("a leading space", " 2031-01-01T00:00:00Z"),
        ("no Z", "2031-01-01T00:00:00"),
        ("an offset", "2031-01-01T00:00:00+00:00"),
        ("a fraction", "2031-01-01T00:00:00.5Z"),
        (
            "a full-width digit as a one-digit day",
            "2031-01-\u{ff11}T00:00:00Z",
        ),
        (
            "a full-width digit first in a day",
            "2031-01-\u{ff11}1T00:00:00Z",
        ),
        (
            "a full-width digit last in day 30",
            "2031-01-3\u{ff10}T00:00:00Z",
        ),
        (
            "a full-width digit last in hour 21",
            "2031-01-01T2\u{ff11}:00:00Z",
        ),
        (
            "a full-width digit in the month",
            "2031-0\u{ff11}-01T00:00:00Z",
        ),
    ];
    let mut table: Vec<(&str, Value)> = Vec::new();
    table.extend(
        dated
            .iter()
            .map(|(row, text)| (*row, deadline(quoted(text)))),
    );
    table.extend(
        undated
            .iter()
            .map(|(row, text)| (*row, deadline(quoted(text)))),
    );
    for (row, text) in [
        ("a number", "20310101"),
        ("null", "null"),
        (
            "a list of the canonical form",
            r#"["2031-01-01T00:00:00Z"]"#,
        ),
    ] {
        table.push((row, deadline(value(text))));
    }
    table.push(("absent", without(SAFETY.clone(), "deadline")));
    let found = checked("the_deadline_is_held_to_its_form", &on_campaign(table));
    let (dated_gaps, undated_gaps) = found.split_at(dated.len());
    for gaps in dated_gaps {
        assert_gaps(gaps, &[]);
    }
    for gaps in undated_gaps {
        assert_gaps(gaps, &[NO_BUDGET]);
    }
}

const DIFFERENT: [(&str, &str); 11] = [
    ("one-digit fields", "2031-1-1T0:0:0Z"),
    ("a day of a space and a digit", "2031-01- 1T00:00:00Z"),
    ("lower-case t and z", "2031-01-01t00:00:00z"),
    (
        "full-width digits in the year",
        "\u{ff12}\u{ff10}\u{ff13}\u{ff11}-01-01T00:00:00Z",
    ),
    (
        "an Arabic-Indic digit last in the year",
        "203\u{663}-01-01T00:00:00Z",
    ),
    (
        "a full-width digit last in day 11",
        "2031-01-1\u{ff11}T00:00:00Z",
    ),
    (
        "a full-width digit last in hour 11",
        "2031-01-01T1\u{ff11}:00:00Z",
    ),
    (
        "a full-width digit as a one-digit hour",
        "2031-01-01T\u{ff11}:00:00Z",
    ),
    (
        "a full-width digit last in a minute",
        "2031-01-01T00:0\u{ff11}:00Z",
    ),
    (
        "a full-width digit last in a second",
        "2031-01-01T00:00:0\u{ff11}Z",
    ),
    (
        "a full-width digit as a one-digit second",
        "2031-01-01T00:00:\u{ff11}Z",
    ),
];

#[test]
fn a_deadline_the_script_reads_off_the_form_is_a_gap() {
    let case = "a_deadline_the_script_reads_off_the_form_is_a_gap";
    assert_eq!(
        rows(case).len(),
        DIFFERENT.len(),
        "every row of {case} is built"
    );
    for (row, text) in DIFFERENT {
        let recorded = rows(case).get(row).expect("the row is recorded");
        let safety = deadline(quoted(text));
        assert_eq!(object(recorded).get("safety"), Some(&safety), "{row}");
        assert_gaps(&recorded_gaps(recorded), &[]);
        let gaps = safety_gaps(&safety, &campaign(), &BTreeSet::new());
        assert_gaps(&gaps, &[NO_BUDGET]);
    }
}

fn nested(leaf: Value, depth: usize) -> Value {
    (0..depth).fold(leaf, |inner, _| Value::Array(vec![inner]))
}

#[test]
fn values_nested_past_a_hundred_levels_compare_and_write() {
    let Some(Value::Object(deep)) = object(&RECORDED).get("deep") else {
        panic!("the recorded file holds its deep case");
    };
    let Some(Value::Integer(depth)) = deep.get("depth") else {
        panic!("the deep case records its depth");
    };
    let depth: usize = depth.to_string().parse().expect("a depth is a count");
    assert_eq!(depth, 200);
    let expected = recorded_gaps(&Value::Object(deep.clone()));
    let found = thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let owner = || nested(quoted("q"), depth);
            let mut tags = Object::new();
            tags.insert("kestrike-campaign", campaign());
            tags.insert("owner", owner());
            let mut resource = Object::new();
            resource.insert("id", quoted("i-1"));
            resource.insert("tags", Value::Object(tags));
            let mut safety = SAFETY.clone();
            let members = object_mut(&mut safety);
            members.insert("owner", owner());
            members.insert("residue", nested(value("1"), depth));
            members.insert("resources", Value::Array(vec![Value::Object(resource)]));
            safety_gaps(&safety, &campaign(), &BTreeSet::new())
        })
        .expect("the thread starts")
        .join()
        .expect("the thread ends");
    assert_eq!(found, expected);
    let written = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
    assert_gaps(
        &found,
        &[
            "no ownership guard",
            &format!("residue verification found {written}"),
        ],
    );
}

#[test]
fn every_recorded_row_is_built_by_a_case() {
    let Some(Value::Object(cases)) = object(&RECORDED).get("cases") else {
        panic!("the recorded file holds its cases");
    };
    let built = [
        ("a_guarded_campaign_has_no_gap", 2),
        ("each_missing_guard_is_exactly_its_gap", 21),
        (
            "each_bound_host_and_volume_is_a_guarded_create_or_a_standing_resource",
            9,
        ),
        ("a_safety_value_that_is_no_object_is_the_one_gap", 4),
        ("the_tag_gap_stands_alone_on_a_manifest_with_no_resource", 6),
        (
            "the_ownership_gap_stands_alone_on_a_manifest_with_no_resource",
            3,
        ),
        ("the_id_record_gap_ends_the_list_and_drops_the_residue", 5),
        ("a_resource_whose_tags_are_no_object_lacks_the_tag", 4),
        ("each_resource_of_a_repeated_id_is_judged", 3),
        ("an_absent_residue_is_written_none", 5),
        ("numbers_and_booleans_compare_by_value", 5),
        ("an_empty_bound_binds_nothing", 2),
        ("only_the_boolean_true_is_teardown_on_failure", 5),
        ("the_deadline_is_held_to_its_form", 26),
        ("a_deadline_the_script_reads_off_the_form_is_a_gap", 11),
    ];
    let recorded: Vec<(&Text, usize)> = (cases.iter())
        .map(|(case, rows)| (case, object(rows).len()))
        .collect();
    assert_eq!(recorded.len(), built.len());
    for ((case, count), (name, expected)) in recorded.into_iter().zip(built) {
        assert_eq!((case, count), (&Text::from(name), expected));
    }
}
