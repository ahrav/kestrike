use std::collections::BTreeSet;
use std::sync::LazyLock;
use std::thread;

use super::safety_gaps;
use crate::hit_gate::test_support::CAMPAIGN;
use crate::json::{self, Object, Value};
use crate::python::repr;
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

const BOUND: &[&str] = &["i-owner", "i-client", "vol-1"];
const UNTAGGED: &str = "i-1 lacks the campaign tag or the ownership guard";
const NO_IDS: &str =
    "no create, teardown, standing or preexisting-resource record of non-empty string ids";
const NO_TAG: &str = "the campaign's dedicated tag must carry the campaign id";
const NO_OWNER: &str = "no ownership guard";
const NO_BUDGET: &str = "no budget or UTC deadline";
const NO_TEARDOWN: &str = "no teardown on failure";
const NO_MANIFEST: &str = "the campaign records no safety manifest";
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

fn quoted(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn overlay(mut base: Value, edit: &str) -> Value {
    for (key, member) in object(&value(edit)).iter() {
        object_mut(&mut base).insert(key.clone(), member.clone());
    }
    base
}

fn edited(edit: &str) -> Value {
    overlay(SAFETY.clone(), edit)
}

fn bare(edit: &str) -> Value {
    overlay(edited(r#"{"resources": [], "teardown": []}"#), edit)
}

fn without(mut safety: Value, key: &str) -> Value {
    object_mut(&mut safety).remove(key);
    safety
}

fn texts<C: FromIterator<Text>>(ids: &[&str]) -> C {
    ids.iter().map(|id| Text::from(*id)).collect()
}

fn recorded_texts<C: FromIterator<Text>>(row: &Value, key: &str) -> C {
    match object(row).get(key) {
        Some(Value::Array(items)) => (items.iter())
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => panic!("{key} holds texts, not {other:?}"),
            })
            .collect(),
        other => panic!("a recorded row holds {key}, not {other:?}"),
    }
}

fn cases() -> &'static Object {
    match object(&RECORDED).get("cases") {
        Some(Value::Object(cases)) => cases,
        _ => panic!("the recorded file holds its cases"),
    }
}

fn rows(case: &str) -> &'static Object {
    object(
        cases()
            .get(case)
            .unwrap_or_else(|| panic!("the case {case} is recorded")),
    )
}

struct Row {
    name: &'static str,
    safety: Value,
    campaign: Value,
    bound: &'static [&'static str],
    gaps: Vec<Text>,
    script: Option<Vec<Text>>,
}

fn row(name: &'static str, safety: Value, gaps: &[&str]) -> Row {
    Row {
        name,
        safety,
        campaign: campaign(),
        bound: &[],
        gaps: texts(gaps),
        script: None,
    }
}

impl Row {
    fn on(mut self, campaign: Value) -> Self {
        self.campaign = campaign;
        self
    }

    fn binding(mut self, bound: &'static [&'static str]) -> Self {
        self.bound = bound;
        self
    }

    fn where_the_script_gives(mut self, gaps: &[&str]) -> Self {
        self.script = Some(texts(gaps));
        self
    }
}

#[track_caller]
fn recorded_inputs(case: &str, row: &Row) -> &'static Value {
    let recorded = rows(case)
        .get(row.name)
        .unwrap_or_else(|| panic!("the row {} of {case} is recorded", row.name));
    let at = format!("{case}: {}", row.name);
    let input = |key: &str| object(recorded).get(key).map(repr);
    assert_eq!(input("safety"), Some(repr(&row.safety)), "{at}");
    assert_eq!(input("campaign"), Some(repr(&row.campaign)), "{at}");
    let bound: BTreeSet<Text> = recorded_texts(recorded, "bound");
    assert_eq!(bound, texts(row.bound), "{at}");
    recorded
}

#[track_caller]
fn checked(case: &str, table: Vec<Row>) {
    let built: BTreeSet<&str> = table.iter().map(|row| row.name).collect();
    assert_eq!(
        built.len(),
        table.len(),
        "{case}: each row has its own name"
    );
    let recorded = recorded_names(rows(case));
    assert_eq!(
        built, recorded,
        "{case}: the rows built are the rows recorded"
    );
    for row in &table {
        let recorded = recorded_inputs(case, row);
        let gaps = safety_gaps(&row.safety, &row.campaign, &texts(row.bound));
        let script: Vec<Text> = recorded_texts(recorded, "gaps");
        let expected = row.script.as_ref().unwrap_or(&row.gaps);
        assert_eq!(&script, expected, "{case}: {}", row.name);
        assert_eq!(gaps, row.gaps, "{case}: {}", row.name);
    }
}

#[test]
fn a_guarded_campaign_has_no_gap() {
    let big = edited(&format!(r#"{{"budget_usd": 1{}}}"#, "0".repeat(400)));
    checked(
        "a_guarded_campaign_has_no_gap",
        vec![
            row("SAFETY", SAFETY.clone(), &[]),
            row("a budget of 10 ** 400", big, &[]),
        ],
    );
}

#[test]
fn each_missing_guard_is_exactly_its_gap() {
    let edits: [(&'static str, &str, &[&str]); 17] = [
        (
            "untagged create",
            r#"{"resources": [{"id": "i-1", "tags": {"owner": "qualification"}}]}"#,
            &[UNTAGGED],
        ),
        ("no owner", r#"{"owner": ""}"#, &[NO_OWNER, UNTAGGED]),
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
            &[NO_TEARDOWN],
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
    let mut table: Vec<Row> = (edits.into_iter())
        .map(|(name, edit, gaps)| row(name, edited(edit), gaps))
        .collect();
    table.push(row("no manifest", Value::Null, &[NO_MANIFEST]));
    for (name, id) in [
        ("campaign None", "null"),
        ("campaign ''", r#""""#),
        ("campaign 'c2'", r#""c2""#),
    ] {
        table.push(row(name, SAFETY.clone(), &[NO_TAG, UNTAGGED]).on(value(id)));
    }
    checked("each_missing_guard_is_exactly_its_gap", table);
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

fn guarded(edit: &str) -> String {
    let tags = format!(r#"{{"kestrike-campaign": "{CAMPAIGN}", "owner": "qualification"}}"#);
    edit.replace("GUARDED", &tags)
}

#[test]
fn each_bound_host_and_volume_is_a_guarded_create_or_a_standing_resource() {
    let neither = |ids: &str| format!("the admitted runs bind {ids}, {NEITHER}");
    let all = neither("['i-client', 'i-owner', 'vol-1']");
    let edits: [(&'static str, String, Vec<String>); 9] = [
        ("every bound id standing", "{}".to_owned(), vec![]),
        (
            "every bound id a guarded create",
            format!(r#"{{{}, "standing": []}}"#, created(BOUND)),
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
    let table = (edits.into_iter())
        .map(|(name, edit, gaps)| {
            let gaps: Vec<&str> = gaps.iter().map(String::as_str).collect();
            row(name, edited(&edit), &gaps).binding(BOUND)
        })
        .collect();
    checked(
        "each_bound_host_and_volume_is_a_guarded_create_or_a_standing_resource",
        table,
    );
}

#[test]
fn a_safety_value_that_is_no_object_is_the_one_gap() {
    checked(
        "a_safety_value_that_is_no_object_is_the_one_gap",
        vec![
            row("null", Value::Null, &[NO_MANIFEST]),
            row("a list", Value::Array(vec![SAFETY.clone()]), &[NO_MANIFEST]),
            row("a text", quoted("safety"), &[NO_MANIFEST]),
            row("a number", value("7"), &[NO_MANIFEST]),
        ],
    );
}

#[test]
fn the_tag_gap_stands_alone_on_a_manifest_with_no_resource() {
    let tag = |tag: &str| bare(&format!(r#"{{"tag": {tag}}}"#));
    let id = format!(r#""{CAMPAIGN}""#);
    checked(
        "the_tag_gap_stands_alone_on_a_manifest_with_no_resource",
        vec![
            row("another campaign id", bare("{}"), &[NO_TAG]).on(quoted("c2")),
            row("no tag", without(bare("{}"), "tag"), &[NO_TAG]),
            row(
                "a tag that is no object",
                tag(&format!(r#"["kestrike-campaign", {id}]"#)),
                &[NO_TAG],
            ),
            row(
                "an empty key",
                tag(&format!(r#"{{"key": "", "value": {id}}}"#)),
                &[NO_TAG],
            ),
            row(
                "a key that is no text",
                tag(&format!(r#"{{"key": 7, "value": {id}}}"#)),
                &[NO_TAG],
            ),
            row(
                "a value of another campaign",
                tag(r#"{"key": "kestrike-campaign", "value": "c2"}"#),
                &[NO_TAG],
            ),
            row(
                "an empty campaign and an empty tag value",
                tag(r#"{"key": "k", "value": ""}"#),
                &[NO_TAG],
            )
            .on(quoted("")),
            row(
                "a null campaign and a tag with no value",
                tag(r#"{"key": "k"}"#),
                &[NO_TAG],
            )
            .on(Value::Null),
            row(
                "a campaign of 7 and a tag value of 7.0",
                tag(r#"{"key": "k", "value": 7.0}"#),
                &[NO_TAG],
            )
            .on(value("7")),
        ],
    );
}

#[test]
fn the_tag_key_is_read_from_the_manifest() {
    let team = format!(r#""tag": {{"key": "team", "value": "{CAMPAIGN}"}}"#);
    let tagged = format!(
        r#"{{{team}, "resources": [{{"id": "i-1", "tags": {{"team": "{CAMPAIGN}", "owner": "qualification"}}}}]}}"#
    );
    let tagged_as = |id: &str| {
        edited(&format!(
            r#"{{"resources": [{{"id": "i-1", "tags": {{"kestrike-campaign": {id}, "owner": "qualification"}}}}]}}"#
        ))
    };
    let owned_by = |owner: &str| {
        edited(&format!(
            r#"{{"resources": [{{"id": "i-1", "tags": {{"kestrike-campaign": "{CAMPAIGN}"{owner}}}}}]}}"#
        ))
    };
    checked(
        "the_tag_key_is_read_from_the_manifest",
        vec![
            row(
                "a resource tagged under another key",
                edited(&format!("{{{team}}}")),
                &[UNTAGGED],
            ),
            row(
                "a resource tagged under the manifest's key",
                edited(&tagged),
                &[],
            ),
            row(
                "a resource tagged with another campaign",
                tagged_as(r#""c2""#),
                &[UNTAGGED],
            ),
            row(
                "a resource tagged with the number 7",
                tagged_as("7"),
                &[UNTAGGED],
            ),
            row("a resource with no owner tag", owned_by(""), &[UNTAGGED]),
            row(
                "a resource with an owner tag of another owner",
                owned_by(r#", "owner": "q2""#),
                &[UNTAGGED],
            ),
            row(
                "a resource with an owner tag of null",
                owned_by(r#", "owner": null"#),
                &[UNTAGGED],
            ),
        ],
    );
}

#[test]
fn the_tag_gap_marks_every_resource_untagged() {
    let seven = edited(
        r#"{"tag": {"key": "kestrike-campaign", "value": 7},
            "resources": [{"id": "i-1", "tags": {"kestrike-campaign": 7, "owner": "qualification"}}]}"#,
    );
    checked(
        "the_tag_gap_marks_every_resource_untagged",
        vec![
            row(
                "a tag value of another campaign",
                edited(r#"{"tag": {"key": "kestrike-campaign", "value": "c2"}}"#),
                &[NO_TAG, UNTAGGED],
            ),
            row(
                "a campaign of 7 matched by its resource",
                seven,
                &[NO_TAG, UNTAGGED],
            )
            .on(value("7")),
            row(
                "three resources out of order, one id twice",
                edited(&guarded(
                    r#"{"resources": [{"id": "vol-b", "tags": GUARDED}, {"id": "i-1", "tags": GUARDED}, {"id": "i-1", "tags": GUARDED}],
                        "teardown": ["i-1", "vol-b"]}"#,
                )),
                &[NO_TAG, "vol-b lacks the campaign tag or the ownership guard", UNTAGGED, UNTAGGED],
            )
            .on(quoted("c2")),
        ],
    );
}

#[test]
fn the_ownership_gap_stands_alone_on_a_manifest_with_no_resource() {
    checked(
        "the_ownership_gap_stands_alone_on_a_manifest_with_no_resource",
        vec![
            row("an empty owner", bare(r#"{"owner": ""}"#), &[NO_OWNER]),
            row("no owner", without(bare("{}"), "owner"), &[NO_OWNER]),
            row(
                "an owner that is no text",
                bare(r#"{"owner": 7}"#),
                &[NO_OWNER],
            ),
        ],
    );
}

#[test]
fn the_id_record_gap_ends_the_list_and_drops_the_residue() {
    let resource = |id: &str| {
        edited(&guarded(&format!(
            r#"{{"resources": [{{{id}"tags": GUARDED}}], "teardown": []}}"#
        )))
    };
    checked(
        "the_id_record_gap_ends_the_list_and_drops_the_residue",
        vec![
            row(
                "behind the ownership gap, with residue",
                edited(r#"{"owner": "", "residue": ["i-1"], "standing": null}"#),
                &[NO_OWNER, NO_IDS],
            ),
            row(
                "resources that are no list",
                edited(r#"{"resources": {"id": "i-1"}}"#),
                &[NO_IDS],
            ),
            row(
                "a resource that is no object",
                edited(r#"{"resources": ["i-1"]}"#),
                &[NO_IDS],
            ),
            row(
                "an empty teardown id",
                edited(r#"{"teardown": ["i-1", ""]}"#),
                &[NO_IDS],
            ),
            row(
                "no teardown list",
                without(SAFETY.clone(), "teardown"),
                &[NO_IDS],
            ),
            row("a resource with no id", resource(""), &[NO_IDS]),
            row("a resource id of 7", resource(r#""id": 7, "#), &[NO_IDS]),
            row("an empty resource id", resource(r#""id": "", "#), &[NO_IDS]),
            row(
                "no resources member",
                without(SAFETY.clone(), "resources"),
                &[NO_IDS],
            ),
            row(
                "no preexisting member",
                without(SAFETY.clone(), "preexisting"),
                &[NO_IDS],
            ),
            row(
                "a preexisting id of 7",
                edited(r#"{"preexisting": ["vol-other", 7]}"#),
                &[NO_IDS],
            ),
            row(
                "a teardown id of 7",
                edited(r#"{"teardown": ["i-1", 7]}"#),
                &[NO_IDS],
            ),
            row(
                "behind the budget and teardown gaps",
                without(
                    edited(r#"{"budget_usd": 0, "teardown_on_failure": false}"#),
                    "standing",
                ),
                &[NO_BUDGET, NO_TEARDOWN, NO_IDS],
            ),
            row(
                "an empty preexisting list",
                edited(r#"{"preexisting": []}"#),
                &[],
            ),
        ],
    );
}

#[test]
fn a_resource_whose_tags_are_no_object_lacks_the_tag() {
    let tagged = |tags: &str| {
        edited(&format!(
            r#"{{"resources": [{{"id": "i-1", "tags": {tags}}}]}}"#
        ))
    };
    checked(
        "a_resource_whose_tags_are_no_object_lacks_the_tag",
        vec![
            row(
                "a list",
                tagged(&format!(r#"["kestrike-campaign", "{CAMPAIGN}"]"#)),
                &[UNTAGGED],
            ),
            row("null", tagged("null"), &[UNTAGGED]),
            row("a text", tagged(r#""owner""#), &[UNTAGGED]),
            row(
                "no tags",
                edited(r#"{"resources": [{"id": "i-1"}]}"#),
                &[UNTAGGED],
            ),
        ],
    );
}

#[test]
fn each_resource_of_a_repeated_id_is_judged() {
    let twice = |first: &str, second: &str| {
        edited(&guarded(&format!(
            r#"{{"resources": [{{"id": "i-1"{first}}}, {{"id": "i-1"{second}}}]}}"#
        )))
    };
    checked(
        "each_resource_of_a_repeated_id_is_judged",
        vec![
            row(
                "one guarded, one not",
                twice(r#", "tags": GUARDED"#, r#", "tags": {}"#),
                &[UNTAGGED],
            ),
            row("neither guarded", twice("", ""), &[UNTAGGED, UNTAGGED]),
            row(
                "both guarded",
                twice(r#", "tags": GUARDED"#, r#", "tags": GUARDED"#),
                &[],
            ),
            row(
                "two unguarded creates out of order",
                edited(
                    r#"{"resources": [{"id": "vol-b", "tags": {}}, {"id": "i-1", "tags": {}}], "teardown": ["i-1", "vol-b"]}"#,
                ),
                &[
                    "vol-b lacks the campaign tag or the ownership guard",
                    UNTAGGED,
                ],
            ),
        ],
    );
}

#[test]
fn ten_gaps_come_in_the_scripts_order() {
    let every = edited(
        r#"{"tag": {"key": "kestrike-campaign", "value": "c2"}, "owner": "", "budget_usd": 0,
            "teardown_on_failure": false, "preexisting": ["vol-1"], "standing": ["i-1", "vol-1"],
            "teardown": [], "residue": ["r"]}"#,
    );
    let bind = format!("the admitted runs bind ['i-owner'], {NEITHER}");
    let gaps = [
        NO_TAG,
        NO_OWNER,
        NO_BUDGET,
        NO_TEARDOWN,
        UNTAGGED,
        "the campaign touched preexisting resources ['vol-1']",
        "standing resources ['i-1'] are also creates or torn down",
        &bind,
        "teardown [] is not every create ['i-1']",
        "residue verification found ['r']",
    ];
    checked(
        "ten_gaps_come_in_the_scripts_order",
        vec![row("every gap the id records leave", every, &gaps).binding(&["i-owner", "vol-1"])],
    );
}

#[test]
fn the_id_lists_are_compared_as_sets() {
    let unsorted = edited(&guarded(
        r#"{"resources": [{"id": "vol-b", "tags": GUARDED}, {"id": "i-1", "tags": GUARDED}],
            "teardown": ["vol-z", "i-1", "i-1"], "preexisting": ["vol-y", "vol-a", "vol-y"],
            "standing": ["vol-z", "i-owner", "vol-z"]}"#,
    ));
    let escapes = edited(
        r#"{"resources": [], "teardown": ["i-'1'", "\u00e9", "\u007f", "i-\udc80", "\ud83d\ude00", "\uff11", "i-\"2'"]}"#,
    );
    let unguarded = edited(
        r#"{"resources": [{"id": "i-owner", "tags": {}}], "teardown": ["i-owner"], "standing": ["i-client", "vol-1"]}"#,
    );
    let bind = format!(r#"the admitted runs bind ["vol-'1'"], {NEITHER}"#);
    checked(
        "the_id_lists_are_compared_as_sets",
        vec![
            row(
                "a preexisting create",
                edited(&guarded(
                    r#"{"resources": [{"id": "i-1", "tags": GUARDED}, {"id": "vol-other", "tags": GUARDED}]}"#,
                )),
                &[
                    "the campaign touched preexisting resources ['vol-other']",
                    "teardown ['i-1'] is not every create ['i-1', 'vol-other']",
                ],
            ),
            row(
                "a standing create",
                edited(&guarded(
                    r#"{"resources": [{"id": "i-1", "tags": GUARDED}, {"id": "i-2", "tags": GUARDED}], "standing": ["i-2"]}"#,
                )),
                &[
                    "standing resources ['i-2'] are also creates or torn down",
                    "teardown ['i-1'] is not every create ['i-1', 'i-2']",
                ],
            ),
            row(
                "a teardown of another id",
                edited(r#"{"teardown": ["i-2"]}"#),
                &["teardown ['i-2'] is not every create ['i-1']"],
            ),
            row(
                "unsorted and repeated lists",
                unsorted,
                &[
                    "the campaign touched preexisting resources ['vol-a', 'vol-y']",
                    "standing resources ['vol-z'] are also creates or torn down",
                    &bind,
                    "teardown ['i-1', 'vol-z'] is not every create ['i-1', 'vol-b']",
                ],
            )
            .binding(&["vol-y", "vol-a", "vol-'1'"]),
            row(
                "ids that need escapes",
                escapes,
                &[
                    r#"teardown ['i-"2\'', "i-'1'", 'i-\udc80', '\x7f', 'é', '１', '😀'] is not every create []"#,
                ],
            ),
            row(
                "a bound create that lacks the tag",
                unguarded,
                &["i-owner lacks the campaign tag or the ownership guard"],
            )
            .binding(BOUND),
            row(
                "a bound id that is only torn down",
                edited(r#"{"teardown": ["i-1", "i-owner"], "standing": ["i-client", "vol-1"]}"#),
                &[
                    &format!("the admitted runs bind ['i-owner'], {NEITHER}"),
                    "teardown ['i-1', 'i-owner'] is not every create ['i-1']",
                ],
            )
            .binding(BOUND),
            row(
                "a repeated teardown of every create",
                edited(r#"{"teardown": ["i-1", "i-1"]}"#),
                &[],
            ),
        ],
    );
}

#[test]
fn a_resource_id_is_written_as_it_is() {
    let safety =
        edited(r#"{"resources": [{"id": "i-'\udc80", "tags": {}}], "teardown": ["i-'\udc80"]}"#);
    let mut gap = Text::from_code_points("i-'".chars().map(u32::from).chain([0xdc80]))
        .expect("a lone surrogate is a code point of a text");
    gap.push_str(" lacks the campaign tag or the ownership guard");
    let mut built = row("an id with a quote and a lone surrogate", safety, &[]);
    built.gaps = vec![gap];
    checked("a_resource_id_is_written_as_it_is", vec![built]);
}

#[test]
fn an_absent_residue_is_written_none() {
    let found = |written: &str| format!("residue verification found {written}");
    let rows = [
        ("absent", without(SAFETY.clone(), "residue"), found("None")),
        ("null", edited(r#"{"residue": null}"#), found("None")),
        ("an empty object", edited(r#"{"residue": {}}"#), found("{}")),
        ("an empty text", edited(r#"{"residue": ""}"#), found("''")),
        (
            "a list of a text with a quote",
            edited(r#"{"residue": ["vol-'1'", 7.5, true]}"#),
            found(r#"["vol-'1'", 7.5, True]"#),
        ),
        (
            "numbers of every form",
            edited(
                r#"{"residue": [-0.0, 1e300, 1e-7, 1e16, 0.1, NaN, Infinity, -Infinity, 123456789012345678901234567890]}"#,
            ),
            found(
                "[-0.0, 1e+300, 1e-07, 1e+16, 0.1, nan, inf, -inf, 123456789012345678901234567890]",
            ),
        ),
    ];
    let table = (rows.into_iter())
        .map(|(name, safety, gap)| row(name, safety, &[&gap]))
        .collect();
    checked("an_absent_residue_is_written_none", table);
}

#[test]
fn numbers_and_booleans_compare_by_value() {
    let owned = |owner: &str, tag: &str| {
        edited(&format!(
            r#"{{"owner": {owner}, "resources": [{{"id": "i-1", "tags": {{"kestrike-campaign": "{CAMPAIGN}", "owner": {tag}}}}}]}}"#
        ))
    };
    let unowned = edited(&format!(
        r#"{{"resources": [{{"id": "i-1", "tags": {{"kestrike-campaign": "{CAMPAIGN}"}}}}]}}"#
    ));
    checked(
        "numbers_and_booleans_compare_by_value",
        vec![
            row(
                "an owner of 7 and a tag of 7.0",
                owned("7", "7.0"),
                &[NO_OWNER],
            ),
            row(
                "an owner of 1 and a tag of true",
                owned("1", "true"),
                &[NO_OWNER],
            ),
            row(
                "an owner of 7 and a tag of 7.5",
                owned("7", "7.5"),
                &[NO_OWNER, UNTAGGED],
            ),
            row(
                "owners of equal lists",
                owned(r#"[1, "q"]"#, r#"[1.0, "q"]"#),
                &[NO_OWNER],
            ),
            row("owners of NaN", owned("NaN", "NaN"), &[NO_OWNER, UNTAGGED]),
            row(
                "owners of a list of NaN",
                owned("[NaN]", "[NaN]"),
                &[NO_OWNER],
            ),
            row(
                "no owner in the manifest or the tags",
                without(unowned, "owner"),
                &[NO_OWNER],
            ),
        ],
    );
}

#[test]
fn an_empty_bound_binds_nothing() {
    let unlisted = edited(r#"{"standing": []}"#);
    checked(
        "an_empty_bound_binds_nothing",
        vec![
            row("SAFETY", SAFETY.clone(), &[]),
            row("no standing resource", unlisted.clone(), &[]),
        ],
    );
    let bound = safety_gaps(&unlisted, &campaign(), &texts(BOUND));
    let gap = format!("the admitted runs bind ['i-client', 'i-owner', 'vol-1'], {NEITHER}");
    assert_eq!(bound, texts::<Vec<Text>>(&[&gap]));
}

#[test]
fn only_the_boolean_true_is_teardown_on_failure() {
    let teardown = |flag: &str| edited(&format!(r#"{{"teardown_on_failure": {flag}}}"#));
    checked(
        "only_the_boolean_true_is_teardown_on_failure",
        vec![
            row("true", SAFETY.clone(), &[]),
            row("1", teardown("1"), &[NO_TEARDOWN]),
            row("1.0", teardown("1.0"), &[NO_TEARDOWN]),
            row("the text true", teardown(r#""true""#), &[NO_TEARDOWN]),
            row(
                "absent",
                without(SAFETY.clone(), "teardown_on_failure"),
                &[NO_TEARDOWN],
            ),
        ],
    );
}

fn deadline(deadline: Value) -> Value {
    let mut safety = SAFETY.clone();
    object_mut(&mut safety).insert("deadline", deadline);
    safety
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
        ("a space for T", "2031-01-01 00:00:00Z"),
        ("another letter for Z", "2031-01-01T00:00:00X"),
    ];
    let mut table: Vec<Row> = Vec::new();
    table.extend(dated.map(|(name, text)| row(name, deadline(quoted(text)), &[])));
    table.extend(undated.map(|(name, text)| row(name, deadline(quoted(text)), &[NO_BUDGET])));
    for (name, text) in [
        ("a number", "20310101"),
        ("null", "null"),
        (
            "a list of the canonical form",
            r#"["2031-01-01T00:00:00Z"]"#,
        ),
    ] {
        table.push(row(name, deadline(value(text)), &[NO_BUDGET]));
    }
    table.push(row(
        "absent",
        without(SAFETY.clone(), "deadline"),
        &[NO_BUDGET],
    ));
    checked("the_deadline_is_held_to_its_form", table);
}

#[test]
fn a_deadline_the_script_reads_off_the_form_is_a_gap() {
    let different = [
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
        ("a lower-case t alone", "2031-01-01t00:00:00Z"),
        ("a lower-case z alone", "2031-01-01T00:00:00z"),
        ("a one-digit month", "2031-1-01T00:00:00Z"),
        ("a one-digit day", "2031-01-1T00:00:00Z"),
        ("a one-digit hour", "2031-01-01T0:00:00Z"),
        ("a one-digit minute", "2031-01-01T00:0:00Z"),
        ("a one-digit second", "2031-01-01T00:00:0Z"),
        (
            "a full-width digit as a one-digit minute",
            "2031-01-01T00:\u{ff11}:00Z",
        ),
    ];
    let table = (different.into_iter())
        .map(|(name, text)| {
            row(name, deadline(quoted(text)), &[NO_BUDGET]).where_the_script_gives(&[])
        })
        .collect();
    checked("a_deadline_the_script_reads_off_the_form_is_a_gap", table);
}

fn nested(leaf: Value, depth: usize) -> Value {
    (0..depth).fold(leaf, |inner, _| Value::Array(vec![inner]))
}

#[test]
fn values_nested_past_a_hundred_levels_compare_and_write() {
    let recorded = object(&RECORDED)
        .get("deep")
        .expect("the recorded file holds its deep case");
    let deep = object(recorded);
    let Some(Value::Integer(depth)) = deep.get("depth") else {
        panic!("the deep case records its depth");
    };
    let depth: usize = depth.to_string().parse().expect("a depth is a count");
    assert_eq!(depth, 200);
    let Some(Value::String(text)) = deep.get("safety") else {
        panic!("the deep case records its manifest as JSON text");
    };
    let text = text
        .to_str()
        .expect("the recorded manifest is UTF-8")
        .to_owned();
    let script: Vec<Text> = recorded_texts(recorded, "gaps");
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
            assert_eq!(repr(&value(&text)), repr(&safety));
            safety_gaps(&safety, &campaign(), &BTreeSet::new())
        })
        .expect("the thread starts")
        .join()
        .expect("the thread ends");
    assert_eq!(found, script);
    let written = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
    let residue = format!("residue verification found {written}");
    assert_eq!(found, texts::<Vec<Text>>(&[NO_OWNER, &residue]));
}

#[test]
fn values_at_the_readers_depth_bound_compare_and_write_on_an_eight_mebibyte_stack() {
    let owner = 996;
    let outer = 999;
    let open =
        |depth: usize, leaf: &str| format!("{}{leaf}{}", "[".repeat(depth), "]".repeat(depth));
    let text = format!(
        r#"{{"tag": {{"key": "kestrike-campaign", "value": "{CAMPAIGN}"}}, "owner": {},
            "budget_usd": 40, "deadline": {}, "teardown_on_failure": true, "preexisting": [],
            "resources": [{{"id": "i-1", "tags": {{"kestrike-campaign": "{CAMPAIGN}", "owner": {}}}}}],
            "teardown": ["i-1"], "standing": [], "residue": {}}}"#,
        open(owner, r#""q""#),
        open(outer, r#""2031-01-01T00:00:00Z""#),
        open(owner, r#""q""#),
        open(outer, "1"),
    );
    let mut unequal = text.clone();
    let last = unequal
        .rfind(r#""q""#)
        .expect("the tag's owner holds its leaf");
    unequal.replace_range(last..last + 3, r#""r""#);
    let residue = format!("residue verification found {}", open(outer, "1"));
    thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            for (text, gaps) in [
                (text, vec![NO_OWNER, NO_BUDGET, &residue]),
                (unequal, vec![NO_OWNER, NO_BUDGET, UNTAGGED, &residue]),
            ] {
                let safety = value(&text);
                let found = thread::scope(|scope| {
                    thread::Builder::new()
                        .stack_size(8 << 20)
                        .spawn_scoped(scope, || {
                            safety_gaps(&safety, &campaign(), &BTreeSet::new())
                        })
                        .expect("the thread starts")
                        .join()
                        .expect("the thread ends")
                });
                assert_eq!(found, texts::<Vec<Text>>(&gaps));
            }
        })
        .expect("the thread starts")
        .join()
        .expect("the thread ends");
}

#[test]
fn every_recorded_case_is_a_case_here() {
    let built: [(&str, fn()); 22] = [
        (
            stringify!(a_guarded_campaign_has_no_gap),
            a_guarded_campaign_has_no_gap,
        ),
        (
            stringify!(each_missing_guard_is_exactly_its_gap),
            each_missing_guard_is_exactly_its_gap,
        ),
        (
            stringify!(each_bound_host_and_volume_is_a_guarded_create_or_a_standing_resource),
            each_bound_host_and_volume_is_a_guarded_create_or_a_standing_resource,
        ),
        (
            stringify!(a_safety_value_that_is_no_object_is_the_one_gap),
            a_safety_value_that_is_no_object_is_the_one_gap,
        ),
        (
            stringify!(the_tag_gap_stands_alone_on_a_manifest_with_no_resource),
            the_tag_gap_stands_alone_on_a_manifest_with_no_resource,
        ),
        (
            stringify!(the_tag_key_is_read_from_the_manifest),
            the_tag_key_is_read_from_the_manifest,
        ),
        (
            stringify!(the_tag_gap_marks_every_resource_untagged),
            the_tag_gap_marks_every_resource_untagged,
        ),
        (
            stringify!(the_ownership_gap_stands_alone_on_a_manifest_with_no_resource),
            the_ownership_gap_stands_alone_on_a_manifest_with_no_resource,
        ),
        (
            stringify!(the_id_record_gap_ends_the_list_and_drops_the_residue),
            the_id_record_gap_ends_the_list_and_drops_the_residue,
        ),
        (
            stringify!(a_resource_whose_tags_are_no_object_lacks_the_tag),
            a_resource_whose_tags_are_no_object_lacks_the_tag,
        ),
        (
            stringify!(each_resource_of_a_repeated_id_is_judged),
            each_resource_of_a_repeated_id_is_judged,
        ),
        (
            stringify!(ten_gaps_come_in_the_scripts_order),
            ten_gaps_come_in_the_scripts_order,
        ),
        (
            stringify!(the_id_lists_are_compared_as_sets),
            the_id_lists_are_compared_as_sets,
        ),
        (
            stringify!(a_resource_id_is_written_as_it_is),
            a_resource_id_is_written_as_it_is,
        ),
        (
            stringify!(an_absent_residue_is_written_none),
            an_absent_residue_is_written_none,
        ),
        (
            stringify!(numbers_and_booleans_compare_by_value),
            numbers_and_booleans_compare_by_value,
        ),
        (
            stringify!(an_empty_bound_binds_nothing),
            an_empty_bound_binds_nothing,
        ),
        (
            stringify!(only_the_boolean_true_is_teardown_on_failure),
            only_the_boolean_true_is_teardown_on_failure,
        ),
        (
            stringify!(the_deadline_is_held_to_its_form),
            the_deadline_is_held_to_its_form,
        ),
        (
            stringify!(a_deadline_the_script_reads_off_the_form_is_a_gap),
            a_deadline_the_script_reads_off_the_form_is_a_gap,
        ),
        (
            stringify!(a_budget_that_is_no_positive_number_is_a_gap),
            a_budget_that_is_no_positive_number_is_a_gap,
        ),
        (
            stringify!(an_unassigned_code_point_is_written_as_it_is),
            an_unassigned_code_point_is_written_as_it_is,
        ),
    ];
    let names: BTreeSet<&str> = built.iter().map(|(name, _)| *name).collect();
    assert_eq!(names.len(), built.len());
    assert_eq!(recorded_names(cases()), names);
    let members: BTreeSet<&str> = recorded_names(object(&RECORDED));
    assert_eq!(members, BTreeSet::from(["recorded", "deep", "cases"]));
}

#[test]
fn a_budget_that_is_no_positive_number_is_a_gap() {
    let budget = |budget: &str| edited(&format!(r#"{{"budget_usd": {budget}}}"#));
    let mut table = vec![row(
        "absent",
        without(SAFETY.clone(), "budget_usd"),
        &[NO_BUDGET],
    )];
    for (name, text) in [
        ("null", "null"),
        ("true", "true"),
        ("-1", "-1"),
        ("0.0", "0.0"),
        ("the text 40", r#""40""#),
    ] {
        table.push(row(name, budget(text), &[NO_BUDGET]));
    }
    table.push(row("a tiny float", budget("5e-324"), &[]));
    checked("a_budget_that_is_no_positive_number_is_a_gap", table);
}

#[test]
fn an_unassigned_code_point_is_written_as_it_is() {
    checked(
        "an_unassigned_code_point_is_written_as_it_is",
        vec![
            row(
                "in a teardown id",
                edited(r#"{"resources": [], "teardown": ["vol-\u0378"]}"#),
                &["teardown ['vol-\u{378}'] is not every create []"],
            )
            .where_the_script_gives(&[r"teardown ['vol-\u0378'] is not every create []"]),
            row(
                "in the residue",
                edited(r#"{"residue": ["vol-\u0378"]}"#),
                &["residue verification found ['vol-\u{378}']"],
            )
            .where_the_script_gives(&[r"residue verification found ['vol-\u0378']"]),
        ],
    );
}

fn recorded_names(rows: &Object) -> BTreeSet<&str> {
    (rows.iter())
        .map(|(name, _)| name.to_str().expect("a recorded name is UTF-8"))
        .collect()
}
