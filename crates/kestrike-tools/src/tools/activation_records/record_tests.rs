//! Cases of the record's form over the two fixture records and texts changed from them.

use super::{read, unformed};
use crate::json::{self, Value};

const FULL: &str = include_str!("../../../tests/activation_records/fixtures/full.json");
const PARTIAL: &str = include_str!("../../../tests/activation_records/fixtures/partial.json");

/// `changed` is the full record with the first place of `from` reading `to`.
fn changed(from: &str, to: &str) -> String {
    assert!(FULL.contains(from), "{from:?} stands in the record");
    FULL.replacen(from, to, 1)
}

#[test]
fn the_fixture_records_read_in_their_form() {
    let full = read(FULL).expect("the full record reads");
    assert_eq!(
        (full.revision, full.marked_step, full.steps.len()),
        (4, 9, 8)
    );
    assert_eq!(full.path, "docs/runbooks/failover/RB-activation.md");
    let fourth = &full.steps[3];
    assert_eq!(
        (fourth.step, fourth.result.as_str()),
        (4, "precondition-false")
    );
    assert!(!fourth.holds && !fourth.signed && fourth.evidence == [None]);
    assert_eq!(full.steps[0].evidence, [None, None]);
    let marked = full.marked.expect("the marked step's member stands");
    assert_eq!((marked.step, marked.signed_by.len()), (9, 0));
    assert_eq!(marked.handed_to, ["escalation_owner", "approver"]);
    // Every signer is kept, in the record's order: a third name is read as the first two are.
    let names = r#""signed_by": ["ada", "grace", "relay-agent", "ada"]"#;
    let signed = read(&changed(r#""signed_by": []"#, names)).expect("the signed record reads");
    let signers = signed.marked.expect("the member stands").signed_by;
    assert_eq!(signers, ["ada", "grace", "relay-agent", "ada"]);
    let partial = read(PARTIAL).expect("the partial record reads");
    let results: Vec<&str> = partial
        .steps
        .iter()
        .map(|step| step.result.as_str())
        .collect();
    assert_eq!(results, ["holds", "part", "open"]);
    assert!(partial.steps[2].evidence.is_empty());
}

/// Each entry that has neither form is kept with a clause that names the member at fault: the
/// `record` that says which form the entry is, then that form's own member, then `shows`. Where
/// the member has no reading, the clause ends on what stands in its place.
#[test]
fn an_evidence_entry_has_a_form_as_a_counted_run_or_a_ruled_decision_alone() {
    let (runs, rulings) = ("exercises.jsonl", "decisions.jsonl");
    let no_run =
        "it cites `exercises.jsonl` and holds no `run` that is a text or an integer from 0 up";
    let outside = format!("{no_run}: it lies outside 0 to 2^64 - 1");
    let with_id = "it cites `exercises.jsonl` and holds an `id`, which a ruled decision holds";
    let with_run =
        "it cites `decisions.jsonl` and holds a `run`, which a counted exercise run holds";
    let other = "its `record` reads `notes.txt`, neither `exercises.jsonl` nor `decisions.jsonl`";
    #[rustfmt::skip]
    let entries = [
        (runs, r#""shows": "s", "run": "r""#, None),
        (runs, r#""shows": "s", "run": 7"#, None),
        (runs, r#""shows": "s", "run": 18446744073709551615"#, None),
        (runs, r#""shows": "s", "run": 18446744073709551616"#, Some(outside.clone())),
        (runs, r#""shows": "s", "run": -1"#, Some(outside)),
        (runs, r#""shows": "s", "run": 1.5"#, Some(format!("{no_run}: it is no integer"))),
        (runs, r#""shows": "s""#, Some(format!("{no_run}: it is absent"))),
        (rulings, r#""shows": "s", "id": "d""#, None),
        ("notes.txt", r#""shows": "s", "run": "r""#, Some(other.to_owned())),
        (runs, r#""shows": "s", "id": "d""#, Some(with_id.to_owned())),
        (rulings, r#""shows": "s", "run": "r""#, Some(with_run.to_owned())),
        (runs, r#""shows": "s", "run": "r", "id": "d""#, Some(with_id.to_owned())),
        (rulings, r#""shows": "s", "id": "d", "run": 1"#, Some(with_run.to_owned())),
        (runs, r#""shows": "s", "run": """#, Some(format!("{no_run}: it is blank"))),
        (rulings, r#""shows": "s", "id": 4"#, Some("it cites `decisions.jsonl` and holds no text `id`: it is a number".to_owned())),
        (rulings, r#""shows": "s""#, Some("it cites `decisions.jsonl` and holds no text `id`: it is absent".to_owned())),
        (rulings, r#""shows": " ", "id": "d""#, Some("it holds no text `shows`: it is blank".to_owned())),
        (rulings, r#""id": "d""#, Some("it holds no text `shows`: it is absent".to_owned())),
        (runs, r#""run": "r", "shows": ["s"]"#, Some("it holds no text `shows`: it is a list".to_owned())),
    ];
    for (record, members, expected) in entries {
        let entry = format!(r#"{{"record": "{record}", {members}}}"#);
        let value = json::parse(&entry).expect("the entry is JSON");
        assert_eq!(unformed(&value), expected, "{entry}");
    }
    #[rustfmt::skip]
    let others = [
        (r#"{"shows": "s", "id": "d"}"#, "it holds no text `record`: it is absent"),
        (r#"{"shows": "s", "id": "d", "record": true}"#, "it holds no text `record`: it is true or false"),
        ("null", "it is no object: it is null"),
        (r#""exercises.jsonl run 4""#, "it is no object: it is a text"),
    ];
    for (entry, expected) in others {
        let value = json::parse(entry).expect("the entry is JSON");
        assert_eq!(unformed(&value).as_deref(), Some(expected), "{entry}");
    }
}

/// A step ahead holds a signature member where it holds the key, whatever the value under it.
#[test]
fn a_signature_member_on_a_step_is_kept_and_a_member_outside_the_form_is_not_read() {
    for value in ["[]", "null", r#""relay-agent""#, "false"] {
        let member = format!(r#""step": 1, "signed_by": {value}, "note": 4,"#);
        let record = read(&changed(r#""step": 1,"#, &member)).expect("the record reads");
        assert!(record.steps[0].signed && !record.steps[1].signed, "{value}");
    }
    // A marked step's member under its own number is no member the form leaves unread: it
    // would stand unseen beside a clean pass.
    for key in ["step12", "step9", "step011"] {
        let misnamed = changed(r#""step11": {"#, &format!(r#""{key}": {{"#));
        let found = read(&misnamed).expect_err(key);
        assert!(
            found.contains(&format!("holds the member `{key}`")),
            "{found}"
        );
    }
    let unmarked = changed(r#""step11": {"#, r#""step_eleven": {"#);
    assert_eq!(read(&unmarked).expect("the record reads").marked, None);
    // A numbered member beside the marked step's own leaves the record unread as well.
    let beside = changed(r#""step11": {"#, r#""step9": {}, "step11": {"#);
    let found = read(&beside).expect_err("a second numbered member");
    assert!(found.contains("holds the member `step9`"), "{found}");
}

/// `without` is the full record without the member `key` of the object that `path` reaches.
fn without(path: &[&str], key: &str) -> String {
    let mut record = json::parse(FULL).expect("the fixture record is JSON");
    let parent = path.iter().fold(&mut record, |at, step| match at {
        Value::Object(object) => object.get_mut(step).expect("the member stands"),
        Value::Array(items) => &mut items[step.parse::<usize>().expect("an index")],
        _ => panic!("{step} names no member"),
    });
    let Value::Object(parent) = parent else {
        panic!("{path:?} reaches no object");
    };
    parent.remove(key).expect("the member stands");
    json::dump(&record)
}

/// Each member the form names, the marked step's member apart, is required: the record without
/// it is unread, and the sentence names the member.
#[test]
fn a_record_without_a_member_of_its_form_is_unread() {
    #[rustfmt::skip]
    let members: [(&[&str], &[&str]); 5] = [
        (&[], &["runbook", "steps"]),
        (&["runbook"], &["path", "revision", "commit", "marked_step"]),
        (&["steps", "1"], &["step", "title", "taken_at", "precondition", "result", "evidence", "prepared_by"]),
        (&["steps", "1", "precondition"], &["holds", "reading"]),
        (&["step11"], &["step", "record", "decides", "handed_to", "signed_by"]),
    ];
    for (path, keys) in members {
        for key in keys {
            let found = read(&without(path, key)).expect_err(key);
            assert!(
                found.contains(&format!("`{key}`")),
                "{path:?} {key}: {found}"
            );
        }
    }
    // A member of `steps` is named by the step it names, which is how the checks' lines name
    // it, ahead of its place in the list, which says that it counts from 0. A member with no
    // `step` to read has its place alone. Each sentence ends on what stands in the member's
    // place.
    let place = "the member of step 2 (item 1 of `steps`, counted from 0)";
    let found = read(&without(&["steps", "1"], "prepared_by")).expect_err("prepared_by");
    let absent = format!("{place} holds no text `prepared_by`: it is absent");
    assert_eq!(found, absent);
    let found = read(&without(&["steps", "1"], "precondition")).expect_err("precondition");
    let absent = format!("`precondition` of {place} is no object: it is absent");
    assert_eq!(found, absent);
    let found = read(&without(&["steps", "1", "precondition"], "holds")).expect_err("holds");
    let holds = format!("`precondition` of {place} holds no true or false `holds`: it is absent");
    assert_eq!(found, holds);
    let found = read(&without(&["steps", "1"], "step")).expect_err("step");
    let absent =
        "item 1 of `steps`, counted from 0, holds no number `step` from 0 up: it is absent";
    assert_eq!(found, absent);
    // The place is no step's number less one: in a record without its first step's member,
    // the member at place 0 is step 2's.
    let mut record = json::parse(&without(&["steps", "1"], "taken_at")).expect("JSON");
    let Value::Object(members) = &mut record else {
        panic!("the record is an object");
    };
    let Some(Value::Array(steps)) = members.get_mut("steps") else {
        panic!("the record's `steps` is a list");
    };
    drop(steps.remove(0));
    let found = read(&json::dump(&record)).expect_err("taken_at");
    let second = "the member of step 2 (item 0 of `steps`, counted from 0) holds no text \
                  `taken_at`: it is absent";
    assert_eq!(found, second);
}

/// A member that is there and has no reading is named with what stands in its place: a blank
/// text, a text with a lone surrogate, a number outside the range or with a fraction, or the
/// JSON type that is not the form's.
#[test]
fn a_member_that_is_empty_or_of_another_type_leaves_the_record_unread() {
    #[rustfmt::skip]
    let unread = [
        (r#""revision": 4,"#, r#""revision": "4","#, "`runbook` holds no number `revision` from 0 up: it is a text"),
        (r#""revision": 4,"#, r#""revision": 4.0,"#, "holds no number `revision` from 0 up: it is no integer"),
        (r#""marked_step": 9"#, r#""marked_step": -9"#, "holds no number `marked_step` from 0 up: it lies outside 0 to 2^64 - 1"),
        (r#""commit": "0"#, r#""commit": " ", "x": "0"#, "holds no text `commit`: it is blank"),
        (r#""commit": "0"#, r#""commit": "\u001c\u001f", "x": "0"#, "holds no text `commit`: it is blank"),
        (r#""revision": 4,"#, r#""revision": 18446744073709551616,"#, "holds no number `revision` from 0 up: it lies outside 0 to 2^64 - 1"),
        (r#""revision": 4,"#, r#""revision": NaN,"#, "it is no JSON"),
        (r#""revision": 4,"#, r#""revision": 4, "x": -Infinity,"#, "it is no JSON"),
        (r#""steps": ["#, r#""steps": {}, "x": ["#, "the record holds no list `steps`: it is an object"),
        (r#""holds": true, "#, r#""holds": 1, "#, "holds no true or false `holds`: it is a number"),
        (r#""taken_at": "0"#, r#""taken_at": null, "x": "0"#, "holds no text `taken_at`: it is null"),
        (r#""evidence": ["#, r#""evidence": {}, "x": ["#, "holds no list `evidence`: it is an object"),
        (r#""signed_by": []"#, r#""signed_by": "ada""#, "holds no list `signed_by`: it is a text"),
        (r#""signed_by": []"#, r#""signed_by": ["ada", 4]"#, "an item that is no text"),
        (r#""step11": {"#, r#""step11": [], "x": {"#, "`step11` is no object: it is a list"),
        (r#"whether the change ships"#, r#"\ud800"#, "`step11` holds no text `decides`: it holds a lone surrogate"),
        (r#""signed_by": []"#, r#""signed_by": [], "signed_by": ["a"]"#, "an object repeats the key `signed_by`"),
        ("{", "[{", "it is no JSON"),
        ("{", "", "it is no JSON"),
    ];
    for (from, to, reason) in unread {
        let found = read(&changed(from, to)).expect_err(reason);
        assert!(found.contains(reason), "{found}");
    }
    let listed = read(&format!("[{FULL}]"));
    assert_eq!(
        listed,
        Err("the record is no object: it is a list".to_owned())
    );
}
