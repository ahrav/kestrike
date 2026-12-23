//! Each case reads its inputs and their recorded results from `recorded_campaign.json`. A case
//! compares the part of an unreadable file's sentence that precedes the system's reason.

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::LazyLock;

use super::*;
use crate::json;
use crate::measurement_frame::edits_support::string;
use crate::measurement_frame::numbers_support::word;
use crate::measurement_frame::records_support::object as object_mut;
use crate::measurement_frame::test_support::{Opens, items, members};
use crate::paths::tests::Scratch;
use crate::plants::files::strerror;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_campaign.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

fn rows(name: &str) -> &'static [Value] {
    items(recorded(name))
}

fn labelled(section: &str, label: &str) -> &'static [Value] {
    rows(section)
        .iter()
        .map(items)
        .find(|row| word(&row[0]) == label)
        .unwrap_or_else(|| panic!("{section} holds the row {label}"))
}

fn index(step: &Value) -> usize {
    match step {
        Value::Integer(at) => at.to_string().parse().expect("an index"),
        other => panic!("an index, not {other:?}"),
    }
}

fn edited(base: &Value, edits: &Value) -> Value {
    let mut value = base.clone();
    for edit in items(edits) {
        let [path, op] = items(edit) else {
            panic!("an edit of a path and an operation, not {edit:?}");
        };
        let op = members(op);
        let Some((last, parents)) = items(path).split_last() else {
            value = op.get("set").expect("a whole value is set").clone();
            continue;
        };
        let parent = parents.iter().fold(&mut value, child);
        change(parent, last, op);
    }
    value
}

fn child<'a>(parent: &'a mut Value, step: &Value) -> &'a mut Value {
    match parent {
        Value::Object(object) => object
            .get_mut(word(step))
            .unwrap_or_else(|| panic!("the key {step:?} stands")),
        Value::Array(list) => &mut list[index(step)],
        other => panic!("no step {step:?} into {other:?}"),
    }
}

fn change(parent: &mut Value, last: &Value, op: &Object) {
    match parent {
        Value::Object(object) => {
            if let Some(value) = op.get("set") {
                object.insert(string(last).clone(), value.clone());
            } else if op.get("drop").is_some() {
                object
                    .remove(word(last))
                    .unwrap_or_else(|| panic!("the key {last:?} stands"));
            } else {
                let list = object.get_mut(word(last)).expect("the list stands");
                copied(list, op);
            }
        }
        Value::Array(list) => {
            let at = index(last);
            let value = op.get("set").expect("an element is set").clone();
            if at == list.len() {
                list.push(value);
            } else {
                list[at] = value;
            }
        }
        other => panic!("no member {last:?} of {other:?}"),
    }
}

fn copied(list: &mut Value, op: &Object) {
    let Value::Array(elements) = list else {
        panic!("a list to copy, not {list:?}");
    };
    let first = members(&elements[0]).clone();
    let count = index(op.get("copies").expect("a count of copies"));
    let numbered: Vec<&str> = items(op.get("numbered").expect("the numbered keys"))
        .iter()
        .map(word)
        .collect();
    *elements = (0..count)
        .map(|at| {
            let mut copy = first.clone();
            for &key in &numbered {
                let name = string(copy.get(key).expect("the numbered key stands")).to_string();
                copy.insert(key, Value::String(Text::from(format!("{name}-{at}"))));
            }
            Value::Object(copy)
        })
        .collect();
}

#[test]
fn each_recorded_list_of_parts_gives_the_recorded_campaign_id() {
    let (mut with, mut without) = (0, 0);
    let mut faults = Vec::new();
    for row in rows("campaign_id") {
        let [digests, commit, patch, baseline, expected] = items(row) else {
            panic!("a row of the parts and the id, not {row:?}");
        };
        let digests: Vec<&Text> = items(digests).iter().map(string).collect();
        let baseline = match baseline {
            Value::Null => None,
            Value::Object(baseline) => Some(
                ["commit", "patch_sha256"]
                    .map(|key| string(baseline.get(key).expect("the baseline names its part"))),
            ),
            other => panic!("a baseline or null, not {other:?}"),
        };
        let found = campaign_id(
            [digests[0], digests[1], digests[2]],
            string(commit),
            string(patch),
            baseline,
        );
        match expected {
            Value::String(id) => {
                assert_eq!(found.as_ref(), Ok(id), "{row:?}");
                if baseline.is_some() {
                    with += 1;
                } else {
                    without += 1;
                }
            }
            Value::Object(raised) => {
                assert_eq!(
                    word(raised.get("raises").expect("the raised class")),
                    "UnicodeEncodeError",
                    "{row:?}"
                );
                let fault = found.expect_err("a part with a lone surrogate is a fault");
                assert_eq!(fault.kind(), Kind::Fault, "{fault}");
                faults.push(fault.sentence().to_string());
            }
            other => panic!("an id or a raise, not {other:?}"),
        }
    }
    assert!(with >= 2 && without >= 4, "{with} {without}");
    let lone = |part: &str| {
        format!("the campaign id's part '{part}' holds a lone surrogate, which has no UTF-8 form")
    };
    assert_eq!(faults, [lone("\\ud800"), lone("\\udcff")]);
}

#[test]
fn each_recorded_value_gives_the_recorded_revision_test() {
    let rows = rows("is_revision");
    for row in rows {
        let [value, expected] = items(row) else {
            panic!("a row of a value and its test, not {row:?}");
        };
        assert_eq!(Value::Bool(is_revision(value)), *expected, "{value:?}");
    }
    assert_eq!(
        items(&rows[0])[1],
        Value::Bool(true),
        "the first row is taken"
    );
    assert!(
        rows.iter()
            .filter(|row| items(row)[1] == Value::Bool(false))
            .count()
            >= 20
    );
}

fn first_keys(edits: &Value) -> Vec<Option<&str>> {
    items(edits)
        .iter()
        .map(|edit| items(&items(edit)[0]).first().map(word))
        .collect()
}

fn single(edits: &Value) -> Option<(&[Value], &Object)> {
    match items(edits) {
        [edit] => match items(edit) {
            [path, op] => Some((items(path), members(op))),
            _ => panic!("an edit of a path and an operation, not {edit:?}"),
        },
        _ => None,
    }
}

fn drops_a_key(edits: &Value) -> bool {
    single(edits).is_some_and(|(path, op)| path.len() == 1 && op.get("drop").is_some())
}

/// `shaped` runs each recorded edit that `select` takes against the library, asserts the recorded
/// result, and counts the taken and the refused rows. The two differences from a recorded sentence
/// are [`held_beside`]'s and [`first_alone`]'s.
fn shaped(select: impl Fn(&Value) -> bool) -> (usize, usize) {
    let base = recorded("campaign");
    let (mut taken, mut refused) = (0, 0);
    for row in rows("check_shape") {
        let [edits, expected] = items(row) else {
            panic!("a row of edits and a result, not {row:?}");
        };
        if !select(edits) {
            continue;
        }
        let campaign = edited(base, edits);
        let found = check_shape(&campaign);
        match expected {
            Value::Null => {
                assert_eq!(found, Ok(()), "{edits:?}");
                taken += 1;
            }
            Value::String(sentence) => {
                let refusal = found.expect_err("the edit is refused");
                assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
                assert_eq!(
                    refusal.sentence().to_string(),
                    held_beside(sentence, edits) + &first_alone(sentence, &campaign),
                    "{edits:?}"
                );
                refused += 1;
            }
            other => panic!("a sentence or null, not {other:?}"),
        }
    }
    (taken, refused)
}

/// The end `check_shape` gives a recorded `sentence` of keys off their types, which the recorded
/// sentence lacks: for each of `blocks`, `cells` and `hosts` that `campaign` holds as a list, the
/// first element that is refused as the list's only element, written `key[index]`. An element is
/// judged alone, in a campaign of that one key, so the place rests on no other key and on no rule
/// of the whole list.
fn first_alone(sentence: &Text, campaign: &Value) -> String {
    if !sentence.to_string().starts_with("the campaign's [") {
        return String::new();
    }
    let alone = |key: &str, element: &Value| {
        let mut only = Object::new();
        only.insert(key, Value::Array(vec![element.clone()]));
        check_shape(&Value::Object(only)).is_ok()
    };
    let places: Vec<String> = ["blocks", "cells", "hosts"]
        .into_iter()
        .filter_map(|key| match members(campaign).get(key) {
            Some(Value::Array(elements)) => elements
                .iter()
                .position(|element| !alone(key, element))
                .map(|index| format!("{key}[{index}]")),
            _ => None,
        })
        .collect();
    match places.len() {
        0 => String::new(),
        1 => format!(": the first element off its type is {}", places[0]),
        _ => format!(
            ": the first elements off their types are {}",
            places.join(", ")
        ),
    }
}

/// The sentence `check_shape` gives where the recorded one is `sentence`: for edits that set keys
/// outside [`CAMPAIGN_KEYS`] on the campaign object, the recorded sentence and then those keys in
/// ascending order, which the recorded sentence leaves unnamed; for any other edits the recorded
/// sentence.
fn held_beside(sentence: &Text, edits: &Value) -> String {
    let mut outside: Vec<String> = first_keys(edits)
        .into_iter()
        .flatten()
        .filter(|key| !CAMPAIGN_KEYS.contains(key))
        .map(|key| format!("'{key}'"))
        .collect();
    outside.sort_unstable();
    outside.dedup();
    if outside.is_empty() {
        return sentence.to_string();
    }
    format!("{sentence}: it holds [{}] beside them", outside.join(", "))
}

/// Each recorded edit of `key` alone that is refused names `key` alone, beside at least one taken
/// edit of `key`.
fn each_way_alone(key: &str) {
    let alone = |edits: &Value| first_keys(edits) == [Some(key)];
    let (taken, refused) = shaped(alone);
    assert!(
        taken >= 1 && refused >= 1,
        "{key}: {taken} taken, {refused} refused"
    );
    let named = format!("the campaign's ['{key}'] are off their types");
    let mut kept = 0;
    for row in rows("check_shape").iter().map(items) {
        if alone(&row[0]) && row[1] != Value::Null {
            assert!(word(&row[1]).starts_with(&named), "{row:?}");
        }
        if alone(&row[0]) && row[1] == Value::Null && !drops_a_key(&row[0]) {
            kept += 1;
        }
    }
    assert!(kept >= 1, "{key}: a value edit of the key is taken");
}

#[test]
fn the_shape_table_tests_each_campaign_key_once() {
    let mut keys: Vec<&str> = SHAPES.iter().map(|&(key, _)| key).collect();
    keys.sort_unstable();
    assert_eq!(keys, CAMPAIGN_KEYS);
}

#[test]
fn the_campaign_of_all_sixteen_keys_is_taken_and_each_key_may_be_absent() {
    let base = recorded("campaign");
    assert_eq!(members(base).len(), CAMPAIGN_KEYS.len());
    assert_eq!(shaped(drops_a_key), (CAMPAIGN_KEYS.len(), 0));
    assert_eq!(shaped(|edits| items(edits).is_empty()), (1, 0));
}

#[test]
fn each_way_the_campaign_name_fails_refuses_it_alone() {
    each_way_alone("campaign");
}

#[test]
fn each_way_a_pin_fails_refuses_it_alone_and_null_passes() {
    for kind in KINDS {
        each_way_alone(kind);
        let nulled = rows("check_shape").iter().map(items).find(|row| {
            single(&row[0]).is_some_and(|(path, op)| {
                matches!(path, [Value::String(key)] if *key == kind)
                    && op.get("set") == Some(&Value::Null)
            })
        });
        assert_eq!(nulled.map(|row| &row[1]), Some(&Value::Null), "{kind}");
    }
}

#[test]
fn each_way_a_revision_or_baseline_fails_refuses_it_alone() {
    each_way_alone("revision");
    each_way_alone("baseline");
}

#[test]
fn each_way_the_contrast_fails_refuses_it_alone() {
    each_way_alone("contrast");
}

#[test]
fn each_way_the_safety_manifest_fails_refuses_it_alone() {
    each_way_alone("safety");
}

#[test]
fn each_way_the_calibration_fails_refuses_it_alone() {
    each_way_alone("calibration");
}

#[test]
fn each_way_a_block_or_position_fails_refuses_the_blocks_alone() {
    each_way_alone("blocks");
}

#[test]
fn each_way_the_target_fails_refuses_it_alone() {
    each_way_alone("target");
}

#[test]
fn each_way_the_header_or_hit_gate_fails_refuses_it_alone() {
    each_way_alone("header");
    each_way_alone("hit_gate");
}

#[test]
fn each_way_a_control_fails_refuses_the_controls_alone() {
    each_way_alone("controls");
}

#[test]
fn each_way_a_cell_fails_refuses_the_cells_alone() {
    each_way_alone("cells");
}

#[test]
fn each_way_a_host_fails_refuses_the_hosts_alone() {
    each_way_alone("hosts");
}

#[test]
fn a_value_that_is_no_object_or_holds_an_unknown_key_is_refused_first() {
    let outside = |edits: &Value| {
        first_keys(edits)
            .iter()
            .any(|key| key.is_none_or(|key| !CAMPAIGN_KEYS.contains(&key)))
    };
    let (taken, refused) = shaped(outside);
    assert_eq!(taken, 1, "the empty object is taken");
    assert!(refused >= 8, "{refused}");
    let unkeyed = format!(
        "the campaign is not an object of the keys {}",
        listed(&CAMPAIGN_KEYS)
    );
    for row in rows("check_shape").iter().map(items) {
        if outside(&row[0]) && row[1] != Value::Null {
            assert_eq!(word(&row[1]), unkeyed, "{row:?}");
        }
    }
    let mut strays = members(recorded("campaign")).clone();
    strays.insert("revison", Value::Null);
    strays.insert("hosts", Value::Null);
    strays.insert("Campaign", Value::Null);
    let refusal = check_shape(&Value::Object(strays)).expect_err("two keys stand outside");
    assert_eq!(
        refusal.sentence().to_string(),
        format!("{unkeyed}: it holds ['Campaign', 'revison'] beside them"),
        "the keys outside are named alone, in ascending order, ahead of a known key's type"
    );
    for whole in ["5", "[]", r#"[{"revison": 1}]"#] {
        let refusal = check_shape(&json::parse(whole).expect("the value is JSON"))
            .expect_err("the value is no object");
        assert_eq!(refusal.sentence().to_string(), unkeyed, "{whole}");
    }
}

#[test]
fn two_or_more_bad_keys_are_named_in_ascending_order() {
    let several = |edits: &Value| {
        let keys = first_keys(edits);
        keys.len() > 1
            && keys
                .iter()
                .all(|key| key.is_some_and(|key| CAMPAIGN_KEYS.contains(&key)))
    };
    assert_eq!(shaped(several), (0, 3));
    let sentence = labelled_shape(&["hosts", "campaign"]);
    assert!(
        sentence.starts_with("the campaign's ['campaign', 'hosts'] are"),
        "{sentence}"
    );
}

fn labelled_shape(keys: &[&str]) -> &'static str {
    rows("check_shape")
        .iter()
        .map(items)
        .find(|row| first_keys(&row[0]) == keys.iter().map(|&key| Some(key)).collect::<Vec<_>>())
        .map(|row| word(&row[1]))
        .unwrap_or_else(|| panic!("a row edits {keys:?}"))
}

/// A campaign of 40 blocks whose blocks 27 and 31 are off their shape is refused with block 27
/// alone; beside a first host that is no object the refusal names both places in the keys' order;
/// and a list that fails as a whole, two hosts of one id here, or a key that holds no list, names
/// no place.
#[test]
fn a_refused_list_names_its_first_element_off_its_shape() {
    let base = members(recorded("campaign"));
    let off = |keys: &str, place: &str| {
        format!(
            "the campaign's [{keys}] are off their types (hosts and cells at most 4096 and 4096, \
             hosts with distinct ids and instances){place}"
        )
    };
    let refused = |campaign: &Object| {
        check_shape(&Value::Object(campaign.clone()))
            .expect_err("the campaign is refused")
            .sentence()
            .to_string()
    };
    let block = items(base.get("blocks").expect("the campaign holds blocks"))[0].clone();
    let mut blocks = vec![block; 40];
    blocks[31] = Value::Null;
    object_mut(&mut blocks[27]).insert("set", Value::String(Text::from("held")));
    let mut campaign = base.clone();
    campaign.insert("blocks", Value::Array(blocks));
    assert_eq!(
        refused(&campaign),
        off("'blocks'", ": the first element off its type is blocks[27]")
    );
    let hosts = items(base.get("hosts").expect("the campaign holds hosts")).to_vec();
    let mut first = hosts.clone();
    first[0] = Value::String(Text::from("h1"));
    campaign.insert("hosts", Value::Array(first));
    assert_eq!(
        refused(&campaign),
        off(
            "'blocks', 'hosts'",
            ": the first elements off their types are blocks[27], hosts[0]"
        )
    );
    let mut twice = hosts.clone();
    twice.push(hosts[0].clone());
    let mut campaign = base.clone();
    campaign.insert("hosts", Value::Array(twice));
    campaign.insert("cells", Value::Null);
    assert_eq!(refused(&campaign), off("'cells', 'hosts'", ""));
}

#[test]
fn lists_at_their_bounds_are_taken_and_one_past_is_refused() {
    for (key, numbered) in [
        ("blocks", &[][..]),
        ("cells", &[]),
        ("hosts", &["id", "instance"]),
    ] {
        for (count, taken) in [(4096, true), (4097, false)] {
            let edits =
                format!(r#"[[["{key}"], {{"copies": {count}, "numbered": {numbered:?}}}]]"#);
            let edits = json::parse(&edits).expect("the edit is JSON");
            let expected = if taken { (1, 0) } else { (0, 1) };
            assert_eq!(shaped(|row| *row == edits), expected, "{key} {count}");
        }
    }
    let positions = |count: u32| {
        json::parse(&format!(
            r#"[[["blocks", 0, "positions"], {{"copies": {count}, "numbered": []}}]]"#
        ))
        .expect("the edit is JSON")
    };
    assert_eq!(shaped(|edits| *edits == positions(4)), (1, 0));
    assert_eq!(shaped(|edits| *edits == positions(5)), (0, 1));
}

fn map_texts(value: &Value, leaf: &dyn Fn(&Text) -> Text) -> Value {
    match value {
        Value::String(text) => Value::String(leaf(text)),
        Value::Array(list) => Value::Array(list.iter().map(|item| map_texts(item, leaf)).collect()),
        Value::Object(object) => {
            let mut mapped = Object::new();
            for (key, member) in object.iter() {
                mapped.insert(key.clone(), map_texts(member, leaf));
            }
            Value::Object(mapped)
        }
        other => other.clone(),
    }
}

fn placed(value: &Value, place: &Text) -> Value {
    map_texts(value, &|text| text.replace(&Text::from("<dir>"), place))
}

/// `cut` ends each text after its first `is unreadable: `, where the system's reason follows.
fn cut(value: &Value) -> Value {
    let marker: Vec<u32> = "is unreadable: ".chars().map(u32::from).collect();
    map_texts(value, &|text| {
        let codes: Vec<u32> = text.code_points().collect();
        match codes
            .windows(marker.len())
            .position(|codes| codes == marker)
        {
            Some(at) => Text::from_code_points(codes[..at + marker.len()].iter().copied())
                .expect("the code points of a text"),
            None => text.clone(),
        }
    })
}

/// `Outcomes` owns a fresh scratch directory whose `outcomes` subdirectory holds the recorded files
/// and the directory `d`.
struct Outcomes {
    _scratch: Scratch,
    place: Text,
}

impl Outcomes {
    fn new() -> Self {
        let scratch = Scratch::new("campaign-outcomes");
        let place = scratch.0.join("outcomes");
        fs::create_dir(&place).expect("the directory is made");
        for (name, data) in members(recorded("files")).iter() {
            let name = name.to_str().expect("a file name of scalar values");
            let mut file = File::create_new(place.join(name)).expect("the file is made");
            io::Write::write_all(&mut file, word(data).as_bytes()).expect("the file is written");
        }
        fs::create_dir(place.join("d")).expect("the directory is made");
        let shown = Text::from_os(place.as_os_str());
        assert_eq!(
            shown.repr(),
            format!("'{shown}'"),
            "the scratch path {shown} is quoted as written; run under a TMPDIR without quotes or escapes"
        );
        Self {
            _scratch: scratch,
            place: shown,
        }
    }

    fn path(&self) -> &Path {
        Path::new(self.place.to_str().expect("a path of scalar values"))
    }

    fn admit(&self, hosts: &Value, family: &Value) -> Result<Object, Refusal> {
        let Value::Array(hosts) = placed(hosts, &self.place) else {
            panic!("a list of hosts, not {hosts:?}");
        };
        admit_hosts(&hosts, family)
    }

    /// `check` compares the admissions with the recorded ones, the scratch path written in place of
    /// `<dir>`.
    fn check(&self, found: &Result<Object, Refusal>, expected: &Value) {
        let admitted = members(expected)
            .get("admitted")
            .expect("the recorded admissions");
        let found = found.as_ref().expect("the hosts are admitted or refused");
        assert_eq!(
            cut(&Value::Object(found.clone())),
            cut(&placed(admitted, &self.place))
        );
    }
}

/// `reasons` runs the labelled row, asserts its recorded admissions, and returns each host's id with
/// its reasons in order.
fn reasons(label: &str) -> Vec<(String, Vec<String>)> {
    let [_, hosts, family, expected] = labelled("admit_hosts", label) else {
        panic!("a row of a label, hosts, a family and admissions");
    };
    let outcomes = Outcomes::new();
    let found = outcomes.admit(hosts, family);
    outcomes.check(&found, expected);
    found
        .expect("the hosts are admitted or refused")
        .iter()
        .map(|(id, admission)| {
            let admission = members(admission);
            let reasons = items(admission.get("reasons").expect("the reasons"))
                .iter()
                .map(|reason| string(reason).to_string())
                .collect::<Vec<_>>();
            let admitted = admission.get("admitted").expect("the admission");
            assert_eq!(*admitted, Value::Bool(reasons.is_empty()), "{label}");
            (id.to_string(), reasons)
        })
        .collect()
}

fn admitted(label: &str) {
    let found = reasons(label);
    assert!(!found.is_empty(), "{label}");
    for (id, reasons) in found {
        assert!(reasons.is_empty(), "{label}: {id} {reasons:?}");
    }
}

/// The labelled row admits `h1` and gives `h2` the reasons whose starts are `starts`.
fn h2_alone(label: &str, starts: &[&str]) {
    let found = reasons(label);
    assert_eq!(found.len(), 2, "{label}");
    assert_eq!(found[0], ("h1".to_owned(), Vec::new()), "{label}");
    let (id, reasons) = &found[1];
    assert_eq!(id, "h2", "{label}");
    assert_eq!(reasons.len(), starts.len(), "{label}: {reasons:?}");
    for (reason, start) in reasons.iter().zip(starts) {
        assert!(reason.starts_with(start), "{label}: {reason}");
    }
}

#[test]
fn each_recorded_list_of_hosts_gives_the_recorded_admissions() {
    let outcomes = Outcomes::new();
    for row in rows("admit_hosts") {
        let [label, hosts, family, expected] = items(row) else {
            panic!("a row of a label, hosts, a family and admissions, not {row:?}");
        };
        let found = outcomes.admit(hosts, family);
        assert!(found.is_ok(), "{label:?}: {found:?}");
        outcomes.check(&found, expected);
    }
    assert!(rows("admit_hosts").len() >= 50);
}

#[test]
fn no_host_gives_no_admission() {
    assert!(reasons("no host").is_empty());
    assert!(reasons("no host, family undeclared").is_empty());
    admitted("a reference alone");
}

#[test]
fn jobs_and_cores_that_are_not_both_integers_from_one_give_the_first_reason_alone() {
    for label in [
        "jobs 0",
        "jobs a float",
        "jobs absent",
        "jobs true",
        "jobs a text",
        "jobs 2^64",
        "cores 0",
        "cores absent",
        "jobs and cores 0",
    ] {
        h2_alone(
            label,
            &["host h2 declares no positive jobs and physical_cores"],
        );
    }
    for label in ["admitted", "jobs and cores 1", "jobs and cores 2^64 - 1"] {
        admitted(label);
    }
}

#[test]
fn more_jobs_than_cores_gives_the_second_reason_alone() {
    h2_alone(
        "jobs above cores",
        &["host h2 runs more jobs than its physical cores"],
    );
    admitted("jobs at cores");
    h2_alone(
        "jobs 100 above cores 16",
        &["host h2 runs more jobs than its physical cores"],
    );
    admitted("jobs 9 under cores 16");
}

#[test]
fn a_hosts_own_reasons_stand_in_the_order_jobs_family_outcome() {
    let found = reasons("three reasons of its own");
    let (id, reasons) = &found[1];
    assert_eq!(id, "h2");
    let starts = [
        "host h2 declares no positive jobs and physical_cores",
        "host h2's CPU family g4 is not the header's g3",
        "host h2 outcome file '",
        "reference host h1 is not admitted on its own",
    ];
    assert_eq!(reasons.len(), starts.len(), "{reasons:?}");
    for (reason, start) in reasons.iter().zip(starts) {
        assert!(reason.starts_with(start), "{reason}");
    }
}

#[test]
fn a_declared_family_other_than_the_hosts_gives_each_host_the_family_reason() {
    for (label, written) in [
        ("family differs", "g3"),
        ("family a number", "7"),
        ("family in another case", "G4"),
        ("family a list", "['g4']"),
        ("family empty", ""),
        ("family false", "False"),
    ] {
        for (id, reasons) in reasons(label) {
            let own = format!("host {id}'s CPU family g4 is not the header's {written}");
            let reference = "reference host h1 is not admitted on its own".to_owned();
            assert_eq!(reasons, [own, reference], "{label}");
        }
    }
    admitted("admitted");
    admitted("admitted, family undeclared");
}

#[test]
fn an_outcome_that_does_not_resolve_gives_its_problem_and_then_a_differing_digest() {
    let differs = "host h2's outcome digest differs from reference host h1's";
    for (label, problem) in [
        (
            "outcome absent",
            "host h2 outcome file names no path and SHA-256",
        ),
        (
            "outcome null",
            "host h2 outcome file names no path and SHA-256",
        ),
        (
            "outcome without a digest",
            "host h2 outcome file names no path and SHA-256",
        ),
        ("outcome missing", "host h2 outcome file '"),
        ("outcome a directory", "host h2 outcome file '"),
        ("outcome digest off by one digit", "host h2 outcome file '"),
        (
            "outcome b under the reference's digest",
            "host h2 outcome file '",
        ),
        (
            "outcome missing under the reference's digest",
            "host h2 outcome file '",
        ),
    ] {
        h2_alone(label, &[problem, differs]);
    }
    admitted("admitted");
}

#[test]
fn a_digest_other_than_the_references_gives_the_digest_reason_alone() {
    h2_alone(
        "outcome digest differs",
        &["host h2's outcome digest differs from reference host h1's"],
    );
    h2_alone(
        "the reference's digest differs",
        &["host h2's outcome digest differs from reference host h1's"],
    );
    h2_alone(
        "jobs 0 and a differing digest",
        &[
            "host h2 declares no positive jobs and physical_cores",
            "host h2's outcome digest differs from reference host h1's",
        ],
    );
    admitted("both digests b");
    admitted("admitted");
}

#[test]
fn a_family_with_other_than_one_reference_gives_the_count_reason() {
    for (label, count) in [
        ("no reference", 0),
        ("no reference, one host", 0),
        ("two references", 2),
        ("two references and a host", 2),
    ] {
        for (id, reasons) in reasons(label) {
            let expected = format!("CPU family g4 has {count} reference hosts, not one");
            assert_eq!(reasons, [expected], "{label}: {id}");
        }
    }
    h2_alone(
        "a family without a reference",
        &["CPU family g3 has 0 reference hosts, not one"],
    );
    let first = reasons("two references, the first with a reason");
    let count = "CPU family g4 has 2 reference hosts, not one";
    assert_eq!(first[0].1.len(), 2);
    assert_eq!(first[0].1[1], count);
    assert_eq!(first[1].1, [count]);
    admitted("a reference alone");
}

#[test]
fn a_reference_with_a_reason_of_its_own_gives_its_family_the_reference_reason() {
    let reference = "reference host h1 is not admitted on its own";
    for (label, own) in [
        (
            "the reference declares jobs 0",
            "host h1 declares no positive jobs and physical_cores",
        ),
        ("the reference's outcome missing", "host h1 outcome file '"),
    ] {
        let found = reasons(label);
        assert_eq!(found.len(), 2, "{label}");
        assert!(
            found[0].1.len() == 2 && found[0].1[0].starts_with(own),
            "{label}"
        );
        assert_eq!(found[0].1[1], reference, "{label}");
        assert_eq!(found[1].1, [reference], "{label}");
    }
    admitted("admitted");
}

#[test]
fn each_family_is_judged_against_its_own_reference() {
    admitted("two families, each with its reference");
    let across = reasons("two families, a digest across them");
    assert_eq!(
        across[3].1,
        ["host h4's outcome digest differs from reference host h3's"]
    );
    assert!(across[..3].iter().all(|(_, reasons)| reasons.is_empty()));
    let declared = reasons("two families, one declared");
    assert!(declared[..2].iter().all(|(_, reasons)| reasons.is_empty()));
    assert!(declared[2..].iter().all(|(_, reasons)| reasons.len() == 2));
}

#[test]
fn a_later_host_with_an_earlier_id_replaces_its_entry_in_place() {
    for label in [
        "an id twice, the reference first",
        "an id twice, the reference second",
    ] {
        assert_eq!(reasons(label), [("h1".to_owned(), Vec::new())], "{label}");
    }
    h2_alone(
        "an id twice, a later digest differs",
        &["host h2's outcome digest differs from reference host h1's"],
    );
    let count = "CPU family g4 has 0 reference hosts, not one".to_owned();
    assert_eq!(
        reasons("an id twice, no reference"),
        [("h1".to_owned(), vec![count.clone(), count])]
    );
    assert_eq!(
        reasons("the reference twice, the earlier with a reason"),
        [("h1".to_owned(), Vec::new())]
    );
    let reference = "reference host h1 is not admitted on its own".to_owned();
    assert_eq!(
        reasons("the reference twice, the later with a reason"),
        [(
            "h1".to_owned(),
            vec![
                "host h1 declares no positive jobs and physical_cores".to_owned(),
                reference.clone(),
                reference
            ]
        )]
    );
    let across = reasons("an id twice across families");
    assert_eq!(
        across,
        [
            (
                "h1".to_owned(),
                vec!["CPU family g3 has 0 reference hosts, not one".to_owned()]
            ),
            ("h2".to_owned(), Vec::new())
        ],
        "the second pass reads the reference's reasons as the first pass left them"
    );
    let order: Vec<String> = reasons("the reference second")
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(order, ["h2", "h1"]);
    for label in ["an instance twice", "another member"] {
        admitted(label);
    }
}

fn watched_by(label: &str, read: fn(&mut Opens) -> Vec<String>) -> Vec<String> {
    let [_, hosts, family, expected] = labelled("admit_hosts", label) else {
        panic!("a row of a label, hosts, a family and admissions");
    };
    let outcomes = Outcomes::new();
    let mut opens = Opens::own(outcomes.path());
    let found = outcomes.admit(hosts, family);
    outcomes.check(&found, expected);
    read(&mut opens)
}

fn opened_by(label: &str) -> Vec<String> {
    watched_by(label, Opens::opened)
}

#[test]
fn each_outcome_file_is_opened_once_in_list_order() {
    assert_eq!(opened_by("admitted"), ["a", "a"]);
    assert_eq!(opened_by("outcome digest differs"), ["a", "b"]);
    assert_eq!(opened_by("the reference's digest differs"), ["b", "a"]);
    assert_eq!(
        opened_by("a differing digest and a missing file"),
        ["a", "b"]
    );
    assert_eq!(
        opened_by("two families, each with its reference"),
        ["a", "a", "b", "b"]
    );
    assert_eq!(opened_by("outcome absent"), ["a"]);
    assert_eq!(opened_by("outcome without a digest"), ["a"]);
    assert_eq!(opened_by("a reference alone"), ["a"]);
}

#[test]
fn a_host_off_the_shape_is_a_fault_before_any_outcome_file_is_opened() {
    assert_eq!(watched_by("a reference alone", Opens::present), ["a"]);
    let off_shape = rows("admit_hosts_off_shape");
    let faults = [
        (0, "is no object"),
        (1, "is no object"),
        (0, "holds no text under id"),
        (0, "holds no text under id"),
        (0, "holds no text under instance"),
        (0, "holds no text under instance"),
        (0, "holds no text under cpu_family"),
        (0, "holds no text under cpu_family"),
        (0, "holds no text under clock"),
        (0, "holds no text under clock"),
        (0, "holds no boolean under reference"),
        (0, "holds no boolean under reference"),
        (0, "holds no boolean under reference"),
        (1, "holds no boolean under reference"),
        (1, "holds an empty text under id"),
        (1, "holds an empty text under instance"),
        (0, "holds an empty text under cpu_family"),
        (
            1,
            "holds a text under clock other than trusted and untrusted",
        ),
    ];
    assert_eq!(off_shape.len(), faults.len());
    let mut carried = 0;
    for (row, (at, what)) in off_shape.iter().zip(faults) {
        let [hosts, family, script] = items(row) else {
            panic!("a row of hosts, a family and the script's outcome, not {row:?}");
        };
        if members(script).get("admitted").is_some() {
            carried += 1;
        }
        let outcomes = Outcomes::new();
        let mut opens = Opens::own(outcomes.path());
        let fault = outcomes
            .admit(hosts, family)
            .expect_err("a host off the shape is a fault");
        assert_eq!(fault.kind(), Kind::Fault, "{fault}");
        assert_eq!(
            fault.sentence().to_string(),
            format!("the campaign's host at index {at} {what}"),
            "{row:?}"
        );
        assert_eq!(opens.present(), Vec::<String>::new(), "{row:?}");
    }
    assert_eq!(
        carried, 11,
        "the rows on which the script carries a value on"
    );
}

#[test]
fn a_fault_of_an_outcome_files_read_is_passed_on() {
    let [row] = rows("admit_hosts_fault") else {
        panic!("one row of a read that faults");
    };
    let [hosts, family, expected] = items(row) else {
        panic!("a row of hosts, a family and the script's outcome, not {row:?}");
    };
    assert_eq!(
        members(expected).get("raises"),
        Some(&Value::String(Text::from("OSError")))
    );
    let outcomes = Outcomes::new();
    let fault = outcomes
        .admit(hosts, family)
        .expect_err("the read's fault is passed on");
    let eio = strerror(&io::Error::from_raw_os_error(libc::EIO));
    assert_eq!(
        fault,
        Refusal::fault(text!(
            "host h2 outcome file '/proc/self/mem' cannot be read: ",
            eio
        ))
    );
    admitted("admitted");
}

type Reads = Vec<Value>;

/// `registered` runs `registration` on the edited campaign with a `held` that answers from `table`
/// by path and logs each commit and path it is asked for.
fn registered(edits: &Value, table: &Value) -> (Result<Vec<Text>, Refusal>, Reads) {
    let campaign = edited(recorded("campaign"), edits);
    let table = members(table);
    let mut reads = Vec::new();
    let found = registration(&campaign, |commit, path| {
        reads.push(Value::Array(vec![
            Value::String(commit.clone()),
            Value::String(path.clone()),
        ]));
        let op = members(table.get_text(path).expect("the table names the path"));
        if let Some(octets) = op.get("octets") {
            let octet = |value: &Value| u8::try_from(index(value)).expect("an octet");
            Ok(Some(items(octets).iter().map(octet).collect()))
        } else if let Some(bytes) = op.get("bytes") {
            Ok(Some(word(bytes).as_bytes().to_vec()))
        } else if op.get("absent").is_some() {
            Ok(None)
        } else if let Some(sentence) = op.get("refused") {
            Err(Refusal::refused(string(sentence).clone()))
        } else {
            let raised = op.get("raises").expect("the class the stand-in raises");
            Err(Refusal::fault(string(raised).clone()))
        }
    });
    (found, reads)
}

/// `outcome` runs the labelled row, asserts its recorded reasons or fault and its recorded reads,
/// and returns the reasons or the fault.
fn outcome(label: &str) -> Result<Vec<String>, Refusal> {
    let [_, edits, table, expected, reads] = labelled("registration", label) else {
        panic!("a row of a label, edits, a table, an outcome and the reads");
    };
    let (found, asked) = registered(edits, table);
    assert_eq!(asked, *items(reads), "{label}");
    let expected = members(expected);
    match expected.get("reasons") {
        Some(reasons) => {
            let found = found.as_ref().expect("the reasons");
            let reasons: Vec<&Text> = items(reasons).iter().map(string).collect();
            assert_eq!(found.iter().collect::<Vec<_>>(), reasons, "{label}");
        }
        None => {
            let fault = found.as_ref().expect_err("a fault");
            assert_eq!(fault.kind(), Kind::Fault, "{label}: {fault}");
        }
    }
    found.map(|reasons| reasons.iter().map(Text::to_string).collect())
}

#[test]
fn each_recorded_table_gives_the_recorded_reasons_and_reads() {
    for row in rows("registration") {
        outcome(word(&items(row)[0])).ok();
    }
    assert!(rows("registration").len() >= 20);
}

#[test]
fn a_refused_read_ends_the_call_with_its_one_reason() {
    let tail = ", so nothing shows the records preceded the runs";
    for label in [
        "frame refused",
        "statistics refused",
        "policy refused",
        "statistics over the bound",
        "frame absent, policy refused",
        "another commit, statistics refused",
    ] {
        let reasons = outcome(label).expect("a refusal is a reason");
        assert!(
            matches!(&reasons[..], [reason] if reason.ends_with(tail)),
            "{label}: {reasons:?}"
        );
    }
    assert_eq!(
        outcome("all held").expect("the reasons"),
        Vec::<String>::new()
    );
}

#[test]
fn a_fault_of_a_read_is_passed_on_as_it_stands() {
    for label in [
        "frame faults",
        "statistics faults",
        "policy faults",
        "frame absent, statistics faults",
    ] {
        let fault = outcome(label).expect_err("the read's fault");
        assert_eq!(fault, Refusal::fault(Text::from("OSError")), "{label}");
    }
}

#[test]
fn an_absent_or_changed_blob_gives_its_kinds_reason_alone() {
    for (label, kinds) in [
        ("frame absent", &["frame"][..]),
        ("statistics absent", &["statistics"]),
        ("policy absent", &["policy"]),
        ("frame changed", &["frame"]),
        ("statistics changed", &["statistics"]),
        ("policy changed", &["policy"]),
        ("policy empty", &["policy"]),
        ("frame absent, policy changed", &["frame", "policy"]),
        ("all absent", &KINDS),
        ("policy pinned empty, absent", &["policy"]),
        ("frame of a byte outside UTF-8, pinned replaced", &["frame"]),
    ] {
        let reasons = outcome(label).expect("the reasons");
        assert_eq!(reasons.len(), kinds.len(), "{label}");
        for (reason, kind) in reasons.iter().zip(kinds) {
            assert!(
                reason.contains(&format!(" does not hold {kind} version ")),
                "{reason}"
            );
        }
    }
    for label in [
        "all held",
        "policy pinned empty, held empty",
        "frame of a byte outside UTF-8, pinned raw",
    ] {
        assert_eq!(outcome(label).expect("the reasons"), Vec::<String>::new());
    }
}

#[test]
fn the_three_reads_are_asked_in_the_order_of_kinds_at_the_campaigns_commit() {
    for (label, commit) in [
        ("all held", "0123456789abcdef0123456789abcdef01234567"),
        (
            "another commit, all held",
            "89abcdef0123456789abcdef0123456789abcdef",
        ),
    ] {
        let [_, _, _, _, reads] = labelled("registration", label) else {
            panic!("a labelled row");
        };
        let expected: Reads = KINDS
            .iter()
            .map(|kind| {
                let path = format!("{RECORDS_PATH}/{kind}.json");
                json::parse(&format!(r#"["{commit}", "{path}"]"#)).expect("a read is JSON")
            })
            .collect();
        assert_eq!(*items(reads), expected, "{label}");
        assert_eq!(outcome(label), Ok(Vec::new()), "{label}");
    }
}

#[test]
fn a_version_in_a_reason_is_written_in_decimal() {
    let version = |label: &str| {
        let reasons = outcome(label).expect("the reasons");
        let [reason] = &reasons[..] else {
            panic!("{label}: one reason, not {reasons:?}");
        };
        reason
            .split(" version ")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .map(str::to_owned)
    };
    assert_eq!(version("policy version 12 changed").as_deref(), Some("12"));
    assert_eq!(
        version("frame version 2^64 - 1 absent").as_deref(),
        Some("18446744073709551615")
    );
    assert_eq!(
        outcome("frame version 12 held").expect("the reasons"),
        Vec::<String>::new()
    );
}

#[test]
fn a_campaign_off_the_shape_is_a_fault() {
    let off_shape = rows("registration_off_shape");
    let commitless = "the campaign's revision holds no text commit";
    let pinless =
        |kind: &str| format!("the campaign's {kind} holds no integer version and text sha256");
    let faults = [
        commitless.to_owned(),
        commitless.to_owned(),
        commitless.to_owned(),
        commitless.to_owned(),
        pinless("frame"),
        String::new(),
        pinless("frame"),
        pinless("policy"),
        pinless("policy"),
        pinless("policy"),
        pinless("statistics"),
        pinless("statistics"),
    ];
    assert_eq!(off_shape.len(), faults.len());
    let mut carried = 0;
    for (row, sentence) in off_shape.iter().zip(faults) {
        let [edits, table, script, _] = items(row) else {
            panic!("a row of edits, a table, the script's outcome and its reads, not {row:?}");
        };
        let (found, reads) = registered(edits, table);
        let refused = members(table)
            .iter()
            .any(|(_, op)| members(op).get("refused").is_some());
        let script = members(script).get("reasons");
        if refused {
            let reasons = items(script.expect("the script's reasons"));
            let reasons: Vec<&Text> = reasons.iter().map(string).collect();
            let found = found.expect("a refused read is a reason");
            assert_eq!(found.iter().collect::<Vec<_>>(), reasons, "{row:?}");
            continue;
        }
        if script.is_some() {
            carried += 1;
        }
        let fault = found.expect_err("a campaign off the shape is a fault");
        assert_eq!(fault.kind(), Kind::Fault, "{row:?}: {fault}");
        assert_eq!(fault.sentence().to_string(), sentence, "{row:?}");
        let commitless = first_keys(edits) == [Some("revision")];
        assert_eq!(reads.len(), if commitless { 0 } else { 3 }, "{row:?}");
    }
    assert_eq!(carried, 4, "the rows on which the script gives reasons");
    assert_eq!(
        outcome("all held").expect("the reasons"),
        Vec::<String>::new()
    );
}
