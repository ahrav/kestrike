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
/// `record` that says which form the entry is, then that form's own member, then `shows`.
#[test]
fn an_evidence_entry_has_a_form_as_a_counted_run_or_a_ruled_decision_alone() {
    let (runs, rulings) = ("exercises.jsonl", "decisions.jsonl");
    let no_run =
        "it cites `exercises.jsonl` and holds no `run` that is a text or an integer from 0 up";
    let with_id = "it cites `exercises.jsonl` and holds an `id`, which a ruled decision holds";
    let with_run =
        "it cites `decisions.jsonl` and holds a `run`, which a counted exercise run holds";
    let no_id = "it cites `decisions.jsonl` and holds no text `id`";
    let no_shows = "it holds no text `shows`";
    let other = "its `record` reads `notes.txt`, neither `exercises.jsonl` nor `decisions.jsonl`";
    #[rustfmt::skip]
    let entries = [
        (runs, r#""shows": "s", "run": "r""#, None),
        (runs, r#""shows": "s", "run": 7"#, None),
        (runs, r#""shows": "s", "run": 18446744073709551615"#, None),
        (runs, r#""shows": "s", "run": 18446744073709551616"#, Some(no_run)),
        (runs, r#""shows": "s", "run": -1"#, Some(no_run)),
        (rulings, r#""shows": "s", "id": "d""#, None),
        ("notes.txt", r#""shows": "s", "run": "r""#, Some(other)),
        (runs, r#""shows": "s", "id": "d""#, Some(with_id)),
        (rulings, r#""shows": "s", "run": "r""#, Some(with_run)),
        (runs, r#""shows": "s", "run": "r", "id": "d""#, Some(with_id)),
        (rulings, r#""shows": "s", "id": "d", "run": 1"#, Some(with_run)),
        (runs, r#""shows": "s", "run": """#, Some(no_run)),
        (rulings, r#""shows": "s", "id": 4"#, Some(no_id)),
        (rulings, r#""shows": " ", "id": "d""#, Some(no_shows)),
        (rulings, r#""id": "d""#, Some(no_shows)),
        (runs, r#""run": "r""#, Some(no_shows)),
    ];
    for (record, members, expected) in entries {
        let entry = format!(r#"{{"record": "{record}", {members}}}"#);
        let value = json::parse(&entry).expect("the entry is JSON");
        assert_eq!(unformed(&value).as_deref(), expected, "{entry}");
    }
    let unnamed = json::parse(r#"{"shows": "s", "id": "d"}"#).expect("the entry is JSON");
    assert_eq!(
        unformed(&unnamed).as_deref(),
        Some("it holds no text `record`")
    );
    for value in [Value::Null, Value::Bool(true)] {
        assert_eq!(unformed(&value).as_deref(), Some("it is no object"));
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
    // A member of `steps` is named by its place in the list, counted from 0, and by the step it
    // names, which is how the checks' lines name it. A member with no `step` to read has its
    // place alone.
    let place = "item 1 of `steps`, the member of step 2,";
    let found = read(&without(&["steps", "1"], "prepared_by")).expect_err("prepared_by");
    assert_eq!(found, format!("{place} holds no text `prepared_by`"));
    let found = read(&without(&["steps", "1"], "precondition")).expect_err("precondition");
    assert_eq!(found, format!("`precondition` of {place} is no object"));
    let found = read(&without(&["steps", "1", "precondition"], "holds")).expect_err("holds");
    let holds = format!("`precondition` of {place} holds no true or false `holds`");
    assert_eq!(found, holds);
    let found = read(&without(&["steps", "1"], "step")).expect_err("step");
    assert_eq!(found, "item 1 of `steps` holds no number `step` from 0 up");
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
    let second = "item 0 of `steps`, the member of step 2, holds no text `taken_at`";
    assert_eq!(found, second);
}

#[test]
fn a_member_that_is_empty_or_of_another_type_leaves_the_record_unread() {
    #[rustfmt::skip]
    let unread = [
        (r#""revision": 4,"#, r#""revision": "4","#, "`runbook` holds no number `revision`"),
        (r#""revision": 4,"#, r#""revision": 4.0,"#, "holds no number `revision`"),
        (r#""marked_step": 9"#, r#""marked_step": -9"#, "holds no number `marked_step`"),
        (r#""commit": "0"#, r#""commit": " ", "x": "0"#, "holds no text `commit`"),
        (r#""commit": "0"#, r#""commit": "\u001c\u001f", "x": "0"#, "holds no text `commit`"),
        (r#""revision": 4,"#, r#""revision": 18446744073709551616,"#, "holds no number `revision`"),
        (r#""revision": 4,"#, r#""revision": NaN,"#, "it is no JSON"),
        (r#""revision": 4,"#, r#""revision": 4, "x": -Infinity,"#, "it is no JSON"),
        (r#""steps": ["#, r#""steps": {}, "x": ["#, "the record holds no list `steps`"),
        (r#""holds": true, "#, r#""holds": 1, "#, "holds no true or false `holds`"),
        (r#""taken_at": "0"#, r#""taken_at": null, "x": "0"#, "holds no text `taken_at`"),
        (r#""evidence": ["#, r#""evidence": {}, "x": ["#, "holds no list `evidence`"),
        (r#""signed_by": []"#, r#""signed_by": "ada""#, "holds no list `signed_by`"),
        (r#""signed_by": []"#, r#""signed_by": ["ada", 4]"#, "an item that is no text"),
        (r#""step11": {"#, r#""step11": [], "x": {"#, "`step11` is no object"),
        (r#"whether the change ships"#, r#"\ud800"#, "`step11` holds no text `decides`"),
        (r#""signed_by": []"#, r#""signed_by": [], "signed_by": ["a"]"#, "an object repeats the key `signed_by`"),
        ("{", "[{", "it is no JSON"),
        ("{", "", "it is no JSON"),
    ];
    for (from, to, reason) in unread {
        let found = read(&changed(from, to)).expect_err(reason);
        assert!(found.contains(reason), "{found}");
    }
    let listed = read(&format!("[{FULL}]"));
    assert_eq!(listed, Err("the record is no object".to_owned()));
}
