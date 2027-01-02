//! These tests check observed event order and readiness acknowledgements against the rows of
//! `order_recorded.json`. Its first member names the commit, the interpreter's release, the machine, the
//! recording command, the blob ID of each loaded file and the recorder's program text. Each row names a
//! base, its edits, and either the reasons the script returned or the class and message of the
//! exception it raised. One test checks the library against every row.
//!
//! A change that departs by intent from a rule these rows decide retires those rows in the same pull
//! request and names them there with the reason. The retired rows stay in the repository's history.

use std::sync::LazyLock;

use super::{judge_order, ordinal, unmatched_acknowledgements};
use crate::hardware_lane::recorded::{fault_words, provenance};
use crate::json::{self, Object, Value};
use crate::python::same;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("order_recorded.json")).expect("the recorded file is JSON") {
        Value::Object(top) => top,
        other => panic!("the recorded file is an object, not {other:?}"),
    }
});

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

fn step<'a>(target: &'a mut Value, key: &Value) -> &'a mut Value {
    match target {
        Value::Object(members) => members
            .get_mut(&text(key).to_string())
            .unwrap_or_else(|| panic!("a member {key:?}")),
        Value::Array(items) => &mut items[index(key)],
        other => panic!("a container, not {other:?}"),
    }
}

/// `apply` sets the member or item an edit's path names to the edit's value, appends where the index is
/// an array's length, and removes the member or item where the edit holds its path alone.
fn apply(document: &mut Value, edit: &Value) {
    let Value::Array(edit) = edit else {
        panic!("an edit is an array");
    };
    let Value::Array(path) = &edit[0] else {
        panic!("an edit opens with its path");
    };
    let (last, head) = path.split_last().expect("a path holds a key");
    let mut target = document;
    for key in head {
        target = step(target, key);
    }
    match (target, edit.get(1)) {
        (Value::Object(members), None) => {
            members
                .remove(&text(last).to_string())
                .expect("an edit removes a member that stands");
        }
        (Value::Array(items), None) => {
            items.remove(index(last));
        }
        (Value::Object(members), Some(value)) => members.insert(text(last).clone(), value.clone()),
        (Value::Array(items), Some(value)) => match index(last) {
            at if at == items.len() => items.push(value.clone()),
            at => items[at] = value.clone(),
        },
        (other, _) => panic!("a container, not {other:?}"),
    }
}

fn rows() -> &'static [Value] {
    match RECORDED.get("rows") {
        Some(Value::Array(rows)) => rows,
        other => panic!("the recorded file holds its rows, not {other:?}"),
    }
}

fn row(id: &str, function: &str) -> &'static Object {
    rows()
        .iter()
        .map(object)
        .find(|row| {
            row.get("id").map(text) == Some(&Text::from(id))
                && row.get("function").map(text) == Some(&Text::from(function))
        })
        .unwrap_or_else(|| panic!("a row {id} of {function}"))
}

static NULL: Value = Value::Null;

/// `grouped` puts each section under its `role`, an absent one as null, in first-seen order, and puts a
/// section under a key that is [`same`] as its role where one stands.
fn grouped<'a>(sections: &[&'a Object]) -> Vec<(&'a Value, Vec<&'a Object>)> {
    let mut by_role: Vec<(&Value, Vec<&Object>)> = Vec::new();
    for &section in sections {
        let role = section.get("role").unwrap_or(&NULL);
        match by_role.iter_mut().find(|(key, _)| same(key, role)) {
            Some((_, found)) => found.push(section),
            None => by_role.push((role, vec![section])),
        }
    }
    by_role
}

/// `judged` applies the row's edits to its base and calls the row's function: `judge_order` on the
/// profile and the sections in order, `unmatched_acknowledgements` on the sections that `grouped` puts
/// under their roles.
fn judged(row: &Object) -> Result<Vec<Text>, Text> {
    let Some(Value::Object(bases)) = RECORDED.get("bases") else {
        panic!("the recorded file holds its bases");
    };
    let base = text(row.get("base").expect("a row names its base"));
    let mut case = bases.get_text(base).expect("the row's base stands").clone();
    let Some(Value::Array(edits)) = row.get("edits") else {
        panic!("a row holds its edits");
    };
    for edit in edits {
        apply(&mut case, edit);
    }
    let case = object(&case);
    let profile = object(case.get("profile").expect("a base holds its profile"));
    let Some(Value::Array(sections)) = case.get("sections") else {
        panic!("a base holds its sections");
    };
    let sections: Vec<&Object> = sections.iter().map(object).collect();
    match text(row.get("function").expect("a row names its function")).to_str() {
        Some("judge_order") => judge_order(profile, &sections),
        Some("unmatched_acknowledgements") => {
            let name = text(case.get("profile_name").expect("a base names its profile"));
            unmatched_acknowledgements(name, profile, &grouped(&sections))
        }
        other => panic!("no function {other:?}"),
    }
}

fn judged_row(id: &str, function: &str) -> Result<Vec<String>, String> {
    judged(row(id, function))
        .map(|reasons| reasons.iter().map(Text::to_string).collect())
        .map_err(|fault| fault.to_string())
}

fn recorded_reasons(row: &Object) -> Option<Vec<&Text>> {
    match row.get("returned") {
        Some(Value::Array(reasons)) => Some(reasons.iter().map(text).collect()),
        _ => None,
    }
}

/// The library's words for a field or brace that ends a chain, where the script writes the
/// interpreter's text.
const WORDS: [&str; 3] = ["an empty field", "a numbered field", "a lone brace"];

/// When both reasons parse, `words_agree` requires matching entry and role values and requires `ours` to
/// name one of [`WORDS`]. If either reason fails to parse, the two must be equal.
fn words_agree(ours: &Text, theirs: &Text) -> bool {
    let (ours, theirs) = (ours.to_string(), theirs.to_string());
    let parts = |reason: &str| {
        let (entry, rest) = reason.split_once(" names input ")?;
        let (_, role) = rest.rsplit_once(" role ")?;
        Some((entry.to_owned(), role.to_owned(), rest.to_owned()))
    };
    match (parts(&ours), parts(&theirs)) {
        (Some((entry, role, rest)), Some((other_entry, other_role, _))) => {
            entry == other_entry
                && role == other_role
                && WORDS
                    .iter()
                    .any(|words| rest == format!("{words} role {role}"))
        }
        _ => ours == theirs,
    }
}

/// The rows where the script updates a dict with recorded `inputs` that are no object, by id, with the
/// class and message the interpreter gives the update and the kind of the value the library reads by key.
const UPDATED: [(&str, &str, &str, &str); 4] = [
    (
        "fault: inputs 'ab'",
        "ValueError",
        "dictionary update sequence element #0 has length 1; 2 is required",
        "a string",
    ),
    (
        "fault: inputs 5",
        "TypeError",
        "'int' object is not iterable",
        "an integer",
    ),
    (
        "fault: inputs True",
        "TypeError",
        "'bool' object is not iterable",
        "a boolean",
    ),
    (
        "fault: inputs [1]",
        "TypeError",
        "cannot convert dictionary update sequence element #0 to a sequence",
        "an array",
    ),
];

/// For rows without `stated`, the library must match the script's returned list, or return a fault that
/// ends with the words [`fault_words`] gives for the recorded class and message; a row of [`UPDATED`]
/// records that entry's class and message, and its fault names the entry's kind read by key. A `stated`
/// row of `fault` requires fault text containing ` formats a field with ` or ending in `is read by key`,
/// and where the script raised there, the class and message of a string's absent attribute. A `stated`
/// row of `words` requires the library's list to differ from the script's only in the words of an
/// unrecorded input. A `stated` row of `repr` requires the library to return no reason exactly where the
/// script returns one. The count of each function's rows of each kind is pinned, so a removed row fails
/// the test.
#[test]
fn every_row_agrees_with_the_script_or_with_its_stated_difference() {
    let mut counts = [[0_usize; 5]; 2];
    let mut updated = [0_usize; UPDATED.len()];
    for row in rows().iter().map(object) {
        let id = row.get("id").map(text).expect("a row names itself");
        let function = text(row.get("function").expect("a row names its function"));
        let counts = &mut counts[usize::from(*function == "unmatched_acknowledgements")];
        let result = judged(row);
        let raised = matches!(row.get("raised"), Some(Value::String(class)) if !class.is_empty());
        assert_eq!(row.get("raised").is_some(), raised, "{id}");
        assert_eq!(row.get("message").is_some(), raised, "{id}");
        assert_eq!(row.get("returned").is_some(), !raised, "{id}");
        assert_eq!(recorded_reasons(row).is_some(), !raised, "{id}");
        let stated = row.get("stated").map(|stated| text(stated).to_string());
        match (stated.as_deref(), recorded_reasons(row), &result) {
            (None, Some(recorded), Ok(reasons)) => {
                assert_eq!(reasons.iter().collect::<Vec<_>>(), recorded, "{id}");
                counts[0] += 1;
            }
            (None, None, Err(fault)) => {
                let words = match UPDATED.iter().position(|(named, ..)| *id == *named) {
                    Some(at) => {
                        let (_, class, message, kind) = UPDATED[at];
                        let recorded = ["raised", "message"].map(|key| row.get(key).map(text));
                        let expected = [class, message].map(Text::from);
                        assert_eq!(recorded, [Some(&expected[0]), Some(&expected[1])], "{id}");
                        updated[at] += 1;
                        format!(": {kind} stands where an object is read by key")
                    }
                    None => fault_words(row),
                };
                assert!(fault.to_string().ends_with(&words), "{id}: {fault}");
                counts[1] += 1;
            }
            (Some("fault"), recorded, Err(fault)) => {
                let fault = fault.to_string();
                assert!(
                    fault.contains(" formats a field with ") || fault.ends_with("is read by key"),
                    "{id}: {fault}"
                );
                if recorded.is_none() {
                    let class = text(row.get("raised").expect("a row returns or raises"));
                    let message = text(row.get("message").expect("a raised row's message"));
                    assert_eq!(*class, "AttributeError", "{id}");
                    let absent = "'str' object has no attribute '";
                    assert!(message.to_string().starts_with(absent), "{id}: {message}");
                }
                counts[2] += 1;
            }
            (Some("words"), Some(recorded), Ok(reasons)) => {
                assert_eq!(reasons.len(), recorded.len(), "{id}");
                assert!(
                    reasons
                        .iter()
                        .zip(&recorded)
                        .all(|(ours, theirs)| words_agree(ours, theirs)),
                    "{id}: {reasons:?} against {recorded:?}"
                );
                assert!(
                    reasons != &recorded.into_iter().cloned().collect::<Vec<_>>(),
                    "{id}"
                );
                counts[3] += 1;
            }
            (Some("repr"), Some(recorded), Ok(reasons)) => {
                assert_eq!(reasons.is_empty(), !recorded.is_empty(), "{id}");
                counts[4] += 1;
            }
            _ => panic!("{id}: {result:?} against {row:?}"),
        }
    }
    assert_eq!(counts, [[154, 38, 24, 32, 2], [106, 25, 0, 0, 0]]);
    assert_eq!(updated, [1; UPDATED.len()]);
    assert_eq!(counts.iter().flatten().sum::<usize>(), rows().len());
}

#[test]
fn the_recorded_file_names_its_commit_and_interpreter() {
    assert_eq!(provenance(&RECORDED, "order_recorded.json", &[]), Ok(()));
}

const O: &str = "judge_order";
const A: &str = "unmatched_acknowledgements";

fn reasons(id: &str, function: &str) -> Vec<String> {
    judged_row(id, function).unwrap_or_else(|fault| panic!("{id}: {fault}"))
}

fn alone(id: &str, function: &str, sentence: &str) {
    let base = text(row(id, function).get("base").expect("a row names its base")).to_string();
    assert!(
        reasons(&format!("base: {base}"), function).is_empty(),
        "{base}"
    );
    assert_eq!(reasons(id, function), [sentence], "{id}");
}

const CONTRADICTS: &str = "event 2 names a frontier its observer order contradicts";
const ACKNOWLEDGES: &str =
    "role dep acknowledges no readiness the owner role recorded before its start";

/// The formatter preserves U+0378 (unassigned in Unicode 13.0) in recorded arrays. The matcher finds the
/// chain entry in a detail containing U+0378 and reports it missing in a detail containing the escape.
#[test]
fn a_formatted_array_writes_an_unassigned_code_point_as_it_is() {
    let id = "repr: an unassigned code point in a formatted array, written as";
    assert!(reasons(&format!("{id} it is"), O).is_empty());
    assert_eq!(
        reasons(&format!("{id} its escape"), O),
        ["the episode lacks a:go <{X}> after the conjunction's earlier entries"]
    );
}

#[test]
fn an_event_that_is_no_object_or_holds_no_integer_ordinal_is_ordered_by_wall_time() {
    for id in [
        "1698: a string among observed",
        "1698: an ordinal that is a float",
        "1698: an absent ordinal",
        "1698: an event of another role without an integer ordinal",
    ] {
        alone(id, O, "role a orders an event by wall time only");
    }
    alone(
        "1698: a killed event that is no object",
        O,
        "role victim orders an event by wall time only",
    );
}

#[test]
fn an_event_of_another_role_profile_or_episode_is_misrouted() {
    for id in [
        "1701: the role changed",
        "1701: the profile changed",
        "1701: the episode changed",
        "1701: an absent role beside its section's",
    ] {
        alone(id, O, "role a carries a misrouted event");
    }
    assert!(reasons("1701: equal numbers of another kind route an event", O).is_empty());
}

#[test]
fn an_unequal_event_of_a_kept_ordinal_is_named() {
    alone(
        "1703: two unequal events of one ordinal",
        O,
        "two events claim observer ordinal 1",
    );
}

#[test]
fn an_earlier_event_above_the_held_ordinal_contradicts_the_frontier() {
    alone(
        "1713: an earlier event above the held ordinal",
        O,
        CONTRADICTS,
    );
    let id = "frontier: an earlier kept event without role beside an after that names no ordinal";
    assert_eq!(
        judged_row(id, O),
        Err("observed event 0 holds no `role`".to_owned())
    );
}

#[test]
fn a_field_the_role_did_not_record_names_its_input() {
    alone(
        "1723: a field the role did not record",
        O,
        "the conjunction entry a:go {Y} names input 'Y' role a did not record",
    );
}

#[test]
fn an_entry_the_episode_lacks_ends_its_chain() {
    alone(
        "1728: an entry the episode lacks",
        O,
        "the episode lacks b:gone after the conjunction's earlier entries",
    );
}

#[test]
fn an_acknowledgement_of_no_recorded_readiness_is_unmatched() {
    alone("1800: an acknowledgement of no readiness", A, ACKNOWLEDGES);
}

fn expect(table: &[(&str, &[&str])], function: &str) {
    for (id, expected) in table {
        assert_eq!(reasons(id, function), *expected, "{id}");
    }
}

/// The same event under its ordinal again is no reason, and an ordinal `true` is the key of an ordinal
/// `1`: an event of ordinal `true` equal in every other member to the kept event of ordinal `1` passes.
#[test]
fn each_state_of_the_kept_events_gives_its_reasons() {
    expect(
        &[
            ("map: one event twice", &[]),
            ("map: the same event in a second case", &[]),
            ("map: ordinals 1 and true, equal events", &[]),
            (
                "map: ordinals 1 and true, unequal events",
                &["two events claim observer ordinal True"],
            ),
            (
                "map: an ordinal true kept first",
                &["event True names a frontier its observer order contradicts"],
            ),
            ("map: an ordinal 1 behind a kept true", &[]),
            ("map: neither after nor the kind observed", &[]),
            ("frontier: after removed", &[CONTRADICTS]),
            ("map: a ready event", &[]),
            (
                "map: the observed event kept ahead of its case's killed event",
                &[
                    "two events claim observer ordinal 1",
                    "event 1 names a frontier its observer order contradicts",
                ],
            ),
            (
                "map: a killed event kept ahead of its case's ready event",
                &["two events claim observer ordinal False"],
            ),
            ("map: a falsy killed event", &[]),
            ("map: a falsy ready event", &[]),
            ("map: no conjunction", &[]),
            ("map: an empty conjunction", &[]),
            (
                "map: a killed event behind its case's observed events",
                &["two events claim observer ordinal 1"],
            ),
        ],
        O,
    );
}

#[test]
fn each_part_of_a_frontier_gives_its_reason() {
    expect(
        &[
            ("frontier: a float in after", &[CONTRADICTS]),
            (
                "frontier: a value equal to the event's ordinal",
                &[CONTRADICTS],
            ),
            (
                "frontier: a value above the event's ordinal",
                &[CONTRADICTS],
            ),
            (
                "frontier: a value naming an event of another role",
                &[CONTRADICTS],
            ),
            (
                "frontier: a value naming an event of another role beside a held frontier",
                &[CONTRADICTS],
            ),
            ("frontier: a value of a role that holds no event", &[]),
            ("frontier: a value true", &[]),
            ("frontier: a value that is a string", &[CONTRADICTS]),
            ("frontier: after emptied", &[CONTRADICTS]),
            ("frontier: after null", &[CONTRADICTS]),
            ("frontier: after an array", &[CONTRADICTS]),
            ("frontier: an observed event without after", &[CONTRADICTS]),
            (
                "frontier: an ordinal zero at its own frontier",
                &["event 0 names a frontier its observer order contradicts"],
            ),
            (
                "frontier: an earlier event of another role",
                &["event 3 names a frontier its observer order contradicts"],
            ),
            ("frontier: both tests hold", &[CONTRADICTS]),
            (
                "frontier: the event's own ordinal under its own role",
                &[CONTRADICTS],
            ),
            ("base: conjunction", &[]),
            (
                "frontier: after null where an empty frontier holds",
                &["event 1 names a frontier its observer order contradicts"],
            ),
            (
                "frontier: after an array where an empty frontier holds",
                &["event 1 names a frontier its observer order contradicts"],
            ),
            (
                "frontier: a contradicting after on an event without kind",
                &[CONTRADICTS],
            ),
            ("base: killed", &[]),
            (
                "frontier: a contradicting after on a killed event",
                &["event 3 names a frontier its observer order contradicts"],
            ),
            ("frontier: the first test on a later member", &[CONTRADICTS]),
        ],
        O,
    );
}

const LACKS_X: &str = "the episode lacks a:go {X} after the conjunction's earlier entries";

#[test]
fn each_part_of_a_chain_gives_its_reason() {
    expect(
        &[
            ("base: conjunction", &[]),
            ("chain: an event before the position", &[LACKS_X]),
            ("chain: one event for two entries", &[LACKS_X]),
            (
                "chain: the lower of two matching ordinals, listed second",
                &[],
            ),
            ("chain: a name taken from kind", &[]),
            (
                "chain: a falsy name read by kind alone",
                &["the episode lacks b:done after the conjunction's earlier entries"],
            ),
            ("chain: a name absent read by kind", &[]),
            ("chain: a detail in an array", &[]),
            ("chain: a detail missed by an array", &[LACKS_X]),
            ("chain: a detail in an object", &[]),
            ("chain: a detail missed by an object", &[LACKS_X]),
            ("chain: a detail absent and an empty formatted detail", &[]),
            ("chain: a detail absent and a formatted detail", &[LACKS_X]),
            ("chain: an empty formatted detail in an array", &[]),
            (
                "chain: an entry without a colon",
                &["the episode lacks b after the conjunction's earlier entries"],
            ),
            (
                "chain: an entry whose role has no inputs",
                &["the conjunction entry c:go {X} names input 'X' role c did not record"],
            ),
            ("chain: the inputs of a later case", &[LACKS_X]),
            ("chain: the inputs of a later case found", &[]),
            ("chain: the inputs of two sections of one role", &[]),
            (
                "chain: an empty formatted detail missed by an empty array",
                &["the episode lacks a:go after the conjunction's earlier entries"],
            ),
            (
                "chain: an empty formatted detail missed by an empty object",
                &["the episode lacks a:go after the conjunction's earlier entries"],
            ),
            ("chain: a truthy name found on an event without kind", &[]),
            (
                "chain: a chain that is an object with a key the episode lacks",
                &["the episode lacks a:gone after the conjunction's earlier entries"],
            ),
            ("chain: a second chain from position zero", &[]),
            ("chain: an event at ordinal zero", &[LACKS_X]),
            (
                "chain: an entry the episode lacks behind an unrecorded field",
                &["the conjunction entry a:go {Y} names input 'Y' role a did not record"],
            ),
            (
                "chain: the second chain after a failed first",
                &[
                    "the episode lacks a:gone after the conjunction's earlier entries",
                    "the episode lacks b:none after the conjunction's earlier entries",
                ],
            ),
        ],
        O,
    );
}

fn unrecorded(entry: &str, words: &str) -> String {
    format!("the conjunction entry {entry} names input {words} role a did not record")
}

/// A recorded input writes its `str`, a doubled brace writes one brace, and the first field or brace that
/// ends the chain gives the words of its reason: an unrecorded name gives its `repr`, and an empty field,
/// a numbered field and a lone brace give `an empty field`, `a numbered field` and `a lone brace`.
#[test]
fn the_formatter_writes_each_field_and_names_the_first_that_ends_the_chain() {
    for value in [
        "1", "1.0", "True", "None", "['a']", "{'k': 1}", "1e+16", "it's",
    ] {
        let value = if value == "it's" { "\"it's\"" } else { value };
        assert!(
            reasons(&format!("format: an input {value}"), O).is_empty(),
            "{value}"
        );
        assert_eq!(
            reasons(&format!("format: an input {value} missed"), O),
            ["the episode lacks a:go <{X}> after the conjunction's earlier entries"],
            "{value}"
        );
    }
    for id in [
        "chain: a doubled brace",
        "chain: a doubled closing brace",
        "chain: a field whose name holds a space",
        "chain: a plain field of digits and a letter",
        "format: a bracket closed inside a name",
        "format: a digit prefix at the index bound",
        "format: a digit prefix at the index bound behind zeros",
    ] {
        assert!(reasons(id, O).is_empty(), "{id}");
    }
    let table = [
        ("format: an empty field", "a:go {}", "an empty field"),
        ("format: a numbered field", "a:go {0}", "a numbered field"),
        (
            "format: a numbered field, recorded",
            "a:go {0}",
            "a numbered field",
        ),
        (
            "format: a numbered field of another script",
            "a:go {\u{663}}",
            "a numbered field",
        ),
        (
            "format: a numbered field of another script, recorded",
            "a:go {\u{663}}",
            "a numbered field",
        ),
        (
            "format: a field of many digits",
            "a:go {999999999999999999999999999999}",
            "a numbered field",
        ),
        ("format: an unclosed field {X!", "a:go {X!", "a lone brace"),
        ("format: an unclosed field {X:", "a:go {X:", "a lone brace"),
        ("format: an unclosed field {X[", "a:go {X[", "a lone brace"),
        ("format: an unclosed field {X.", "a:go {X.", "a lone brace"),
        (
            "format: an unclosed field {X[}",
            "a:go {X[}",
            "a lone brace",
        ),
        ("format: a field {[}", "a:go {[}", "a lone brace"),
        (
            "format: an unclosed specification with a nested field",
            "a:go {X:{W}",
            "a lone brace",
        ),
        (
            "format: an unclosed field behind a brace in an index",
            "a:go {X[{]",
            "a lone brace",
        ),
        (
            "format: a brace in an attribute",
            "a:go {X.{}",
            "a lone brace",
        ),
        (
            "format: two code points behind a conversion",
            "a:go {X!rr}",
            "a lone brace",
        ),
        (
            "format: a digit prefix past the index bound",
            "a:go {9223372036854775808x}",
            "a numbered field",
        ),
        (
            "format: a digit prefix that passes the index bound at its last multiplication",
            "a:go {92233720368547758070x}",
            "a numbered field",
        ),
        (
            "format: an unclosed conversion ahead of a nested specification",
            "a:go {X!s:{W}",
            "a lone brace",
        ),
        (
            "format: an unclosed specification behind a conversion",
            "a:go {X!r:>3",
            "a lone brace",
        ),
        (
            "format: a digit prefix past the index bound, unrecorded",
            "a:go {9223372036854775808x}",
            "a numbered field",
        ),
        (
            "format: a digit prefix of another script past the index bound",
            "a:go {922337203685477580\u{668}x}",
            "a numbered field",
        ),
        (
            "format: an unclosed field {X!r",
            "a:go {X!r",
            "a lone brace",
        ),
        (
            "format: an unclosed field {X[0]",
            "a:go {X[0]",
            "a lone brace",
        ),
        ("format: a lone closing brace", "a:go v}", "a lone brace"),
        ("format: a lone opening brace", "a:go v{", "a lone brace"),
        ("format: an unclosed field", "a:go {X", "a lone brace"),
        (
            "format: a brace inside a field",
            "a:go {X{Y}}",
            "a lone brace",
        ),
        (
            "format: an unrecorded name, then an empty field",
            "a:go {Z}{}",
            "'Z'",
        ),
        (
            "format: an empty field, then an unrecorded name",
            "a:go {}{Z}",
            "an empty field",
        ),
        (
            "format: a lone brace, then an unrecorded name",
            "a:go }{Z}",
            "a lone brace",
        ),
        (
            "format: a recorded field, then a lone brace",
            "a:go {X}}",
            "a lone brace",
        ),
        (
            "format: an unrecorded name, then a conversion",
            "a:go {Z}{X!r}",
            "'Z'",
        ),
        (
            "format: a conversion behind an empty field",
            "a:go {}{X!r}",
            "an empty field",
        ),
        (
            "chain: a name with a quote, unrecorded",
            "a:go {it's}",
            "\"it's\"",
        ),
        ("chain: a name of a minus and a digit", "a:go {-1}", "'-1'"),
        (
            "chain: a plain field of digits and a letter, unrecorded",
            "a:go {x\u{663}}",
            "'x\u{663}'",
        ),
    ];
    for (id, entry, words) in table {
        assert_eq!(reasons(id, O), [unrecorded(entry, words)], "{id}");
    }
}

/// The formatter reports a fault when it reaches a closed field containing `!`, `:`, `[` or `.`, whether
/// the script formats the field, returns a reason or raises.
#[test]
fn a_field_with_a_conversion_a_specification_an_index_or_an_attribute_is_a_fault() {
    let table = [
        ("{X!r}", "a conversion"),
        ("{Z!r}", "a conversion"),
        ("{!r}", "a conversion"),
        ("{X:>3}", "a format specification"),
        ("{:}", "a format specification"),
        ("{X[0]}", "an index"),
        ("{X.upper}", "an attribute"),
        ("{.x}", "an attribute"),
        ("{0.x}", "an attribute"),
    ];
    let named = [
        (
            "format: a nested field in a specification",
            "{X:{W}}",
            "a format specification",
        ),
        ("format: a brace in an index", "{X[{]}", "an index"),
        (
            "format: a conversion ahead of a nested specification",
            "{X!s:{W}}",
            "a conversion",
        ),
        (
            "format: an attribute ahead of a conversion",
            "{X.y!r}",
            "an attribute",
        ),
        (
            "format: an attribute ahead of an index",
            "{X.a[0]}",
            "an attribute",
        ),
        (
            "format: an index ahead of an attribute",
            "{X[0].a}",
            "an index",
        ),
        ("format: an index of two code points", "{X[ab]}", "an index"),
        (
            "format: an index into a text of two code points",
            "<{X[0]}>",
            "an index",
        ),
        ("format: a closing brace in an index", "{X[}]}", "an index"),
        (
            "format: a closing brace in the conversion's place",
            "{X!}}",
            "a conversion",
        ),
        (
            "format: a colon in the conversion's place",
            "{X!:}",
            "a conversion",
        ),
        (
            "format: a brace in the conversion's place",
            "{X!{}}",
            "a conversion",
        ),
        (
            "format: a conversion in a nested field",
            "{X:{W!r}}",
            "a format specification",
        ),
    ];
    for (id, field, part) in named {
        let fault = format!("the conjunction entry a:go {field} formats a field with {part}");
        assert_eq!(judged_row(id, O), Err(fault), "{id}");
    }
    for (field, part) in table {
        assert_eq!(
            judged_row(&format!("format: a field {field}"), O),
            Err(format!(
                "the conjunction entry a:go {field} formats a field with {part}"
            )),
            "{field}"
        );
    }
}

/// Each member that names a readiness or an acknowledgement, changed alone, leaves the dependent role's
/// acknowledgement unmatched. A role that the judgment passes over gives no reason beside an
/// acknowledgement that fails alone.
#[test]
fn each_part_of_an_acknowledgement_gives_its_reason() {
    let passing = [
        "ack: the profile's name another, with every event under it",
        "ack: an absent case beside an absent id",
        "ack: two readiness ordinals, the earlier alone acknowledged",
        "ack: one readiness ordinal acknowledged by two cases",
        "ack: acknowledges 1 at readiness 1",
        "ack: ack ordinal 1, in order",
        "ack: dep start ordinal 1, in order",
        "ack: a dependent section with no entry",
        "ack: a dependent section with no cases",
        "ack: the readiness of a second owner case",
        "ack: the owner section's episode another",
        "ack: two readiness ordinals, each acknowledged",
    ];
    let passed_over = [
        "ack: an after role with two sections",
        "ack: a dependent role with two sections",
        "ack: after null",
        "ack: after absent",
        "ack: after a role with no section",
    ];
    let named = [
        ("ack: after true found by a role 1", "the True role"),
        ("ack: a role after itself", "the dep role"),
        ("ack: after false found by a role 0", "the False role"),
    ];
    let dep2 = "role dep2 acknowledges no readiness the owner role recorded before its start";
    let several: [(&str, &[&str]); 2] = [
        ("ack: two dependent roles", &[dep2]),
        (
            "ack: roles declared in another order than their sections",
            &[ACKNOWLEDGES, dep2],
        ),
    ];
    let unmatched = rows()
        .iter()
        .map(object)
        .filter_map(|row| row.get("id").map(text))
        .map(Text::to_string)
        .filter(|id| id.starts_with("ack: "))
        .filter(|id| !passing.contains(&id.as_str()) && !named.iter().any(|(at, _)| at == id))
        .filter(|id| !several.iter().any(|(at, _)| at == id))
        .filter(|id| !passed_over.iter().any(|at| id.starts_with(at)))
        .collect::<Vec<_>>();
    assert_eq!(unmatched.len(), 64);
    for id in &unmatched {
        assert_eq!(reasons(id, A), [ACKNOWLEDGES], "{id}");
    }
    for id in passing {
        assert!(reasons(id, A).is_empty(), "{id}");
    }
    assert_eq!(
        reasons("1800: an acknowledgement of no readiness", A),
        [ACKNOWLEDGES]
    );
    for id in passed_over {
        assert!(reasons(id, A).is_empty(), "{id}");
        let failing = format!("{id}, beside a failing acknowledgement");
        assert!(reasons(&failing, A).is_empty(), "{failing}");
    }
    for (id, after) in named {
        let reason =
            format!("role dep acknowledges no readiness {after} recorded before its start");
        assert_eq!(reasons(id, A), [reason], "{id}");
    }
    expect(&several, A);
}

const SERVING: &str = "role dep does not start ahead of the exit event of the owner role's case \
                       whose readiness it acknowledges";

/// The reasons of `unmatched_acknowledgements` over the base `after its owner` behind `edits`, a
/// JSON array of edits as a row of the recorded file holds them. The script judged no pair by
/// an exit event, so these states stand here and in no recorded row.
fn after_its_owner(edits: &str) -> Vec<String> {
    let Some(Value::Object(bases)) = RECORDED.get("bases") else {
        panic!("the recorded file holds its bases");
    };
    let mut case = bases.get("after its owner").expect("the base").clone();
    let Value::Array(edits) = json::parse(edits).expect("the edits are JSON") else {
        panic!("the edits are an array");
    };
    for edit in &edits {
        apply(&mut case, edit);
    }
    let case = object(&case);
    let profile = object(case.get("profile").expect("a base holds its profile"));
    let Some(Value::Array(sections)) = case.get("sections") else {
        panic!("a base holds its sections");
    };
    let sections: Vec<&Object> = sections.iter().map(object).collect();
    let name = text(case.get("profile_name").expect("a base names its profile"));
    let reasons = unmatched_acknowledgements(name, profile, &grouped(&sections));
    let reasons = reasons.unwrap_or_else(|fault| panic!("{edits:?}: {fault}"));
    reasons.iter().map(Text::to_string).collect()
}

/// A role that declares a closing line serves until it is closed, so a role that follows it
/// starts ahead of the exit event of the case whose readiness it acknowledges. In the base the
/// owner starts at the ordinal 1 and is ready at 2, and the dependent acknowledges at 3 and
/// starts at 4. With a closing line declared for the owner and its exit event at 5, no reason
/// stands. The dependent has its reason where it acknowledges at 4 and starts at 5 behind an
/// exit event at 3, where the exit event holds the ordinal of its start, and where what the owner's
/// case records under `end` is no exit event that is named as its other events are and holds an
/// integer ordinal. An owner's case that records nothing there, or a null, gives no reason: the
/// function reads the receipts' own events, and the command refuses such a case beside its run's
/// files. A pair whose followed role declares no closing line, or an empty one, has no reason
/// in any of these states, and an acknowledgement that matches no readiness keeps its own
/// reason ahead of this one. A judge that holds the acknowledgement and the start to the
/// readiness alone gives no reason for the start behind the exit; one that holds every pair
/// gives it for the owner with no closing line; and one that takes any object under `end`
/// gives none for the exit event of another kind, role, case, episode or profile. The exit
/// event that bounds the start is that of the case whose readiness the acknowledgement names:
/// where the owner records two cases and the dependent starts behind the first case's exit
/// event and ahead of the second's, it has its reason with the first case's readiness
/// acknowledged and none with the second's. A judge that takes the exit event of any case of
/// the followed role that stands behind the start gives no reason for the first.
#[test]
fn a_role_that_follows_a_closing_role_starts_ahead_of_that_role_s_exit_event() {
    let exit = |member: &str, value: &str, ordinal: &str| {
        let mut event = object(
            &json::parse(
                r#"{"episode": "e", "profile": "p", "role": "owner", "kind": "exit", "case": "o1"}"#,
            )
            .expect("the event is JSON"),
        )
        .clone();
        event.insert("ordinal", json::parse(ordinal).expect("an ordinal"));
        if !member.is_empty() {
            event.insert(member, json::parse(value).expect("a member's value"));
        }
        let event = json::line_sorted(&Value::Object(event));
        format!(r#"[["sections", 0, "cases", 0, "end"], {event}]"#)
    };
    let closing = r#"[["profile", "roles", "owner", "closing"], "closed"]"#;
    let late = r#"[["sections", 1, "cases", 0, "ack", "ordinal"], 4],
                  [["sections", 1, "cases", 0, "start", "ordinal"], 5]"#;
    let judged = |edits: &[&str]| after_its_owner(&format!("[{}]", edits.join(", ")));
    let whole = exit("", "", "5");
    let early = exit("", "", "3");
    assert!(judged(&[closing, &whole]).is_empty(), "a whole pair");
    assert_eq!(
        judged(&[closing, &early, late]),
        [SERVING],
        "the dependent acknowledges and starts behind the owner's exit event"
    );
    assert_eq!(
        judged(&[closing, &exit("", "", "4")]),
        [SERVING],
        "the exit event holds the ordinal of the dependent's start event"
    );
    let null = r#"[["sections", 0, "cases", 0, "end"], null]"#;
    for (edits, state) in [
        (vec![closing], "no exit event"),
        (vec![closing, null], "a null"),
    ] {
        assert!(judged(&edits).is_empty(), "the owner records {state}");
        let late = [edits.as_slice(), &[late]].concat();
        assert!(
            judged(&late).is_empty(),
            "the owner records {state}, a late start"
        );
    }
    for other in ["5", r#""exit""#, "[]", "true"] {
        let other = format!(r#"[["sections", 0, "cases", 0, "end"], {other}]"#);
        assert_eq!(judged(&[closing, &other]), [SERVING], "{other}");
    }
    let unnamed = [
        ("kind", r#""end""#),
        ("role", r#""dep""#),
        ("case", r#""o0""#),
        ("episode", r#""f""#),
        ("profile", r#""q""#),
    ];
    for (member, value) in unnamed {
        assert_eq!(
            judged(&[closing, &exit(member, value, "5")]),
            [SERVING],
            "an exit event of another {member}"
        );
    }
    for ordinal in ["true", "5.0", r#""5""#, "null"] {
        assert_eq!(
            judged(&[closing, &exit("", "", ordinal)]),
            [SERVING],
            "an exit event of the ordinal {ordinal}"
        );
    }
    let undeclared = [
        "",
        r#"[["profile", "roles", "owner", "closing"], ""]"#,
        r#"[["profile", "roles", "owner", "closing"], null]"#,
    ];
    for closing in undeclared {
        let declared: Vec<&str> = [closing]
            .into_iter()
            .filter(|edit| !edit.is_empty())
            .collect();
        let with = |edits: &[&str]| judged(&[declared.as_slice(), edits].concat());
        assert!(with(&[&early, late]).is_empty(), "{closing}: a late start");
        assert!(with(&[]).is_empty(), "{closing}: no exit event");
    }
    let unmatched = r#"[["sections", 1, "cases", 0, "ack", "acknowledges"], 1]"#;
    assert_eq!(
        judged(&[closing, &early, late, unmatched]),
        [ACKNOWLEDGES],
        "an acknowledgement of no readiness"
    );
    // The owner runs two cases: the first is ready at 2 and exits at 3, the second starts at 4,
    // is ready at 5 and exits at 9. The dependent acknowledges at 6 and starts at 7, behind the
    // first case's exit event and ahead of the second's.
    let second = r#"[["sections", 0, "cases", 1], {"id": "o2",
        "start": {"episode": "e", "profile": "p", "role": "owner", "kind": "start",
                  "case": "o2", "ordinal": 4},
        "ready": {"episode": "e", "profile": "p", "role": "owner", "kind": "ready",
                  "case": "o2", "ordinal": 5},
        "end": {"episode": "e", "profile": "p", "role": "owner", "kind": "exit",
                "case": "o2", "ordinal": 9}}]"#;
    let between = r#"[["sections", 1, "cases", 0, "ack", "ordinal"], 6],
                     [["sections", 1, "cases", 0, "start", "ordinal"], 7]"#;
    let of_second = r#"[["sections", 1, "cases", 0, "ack", "acknowledges"], 5]"#;
    assert_eq!(
        judged(&[closing, &early, second, between]),
        [SERVING],
        "the dependent acknowledges the first case's readiness and starts behind its exit event"
    );
    assert!(
        judged(&[closing, &early, second, between, of_second]).is_empty(),
        "the dependent acknowledges the second case's readiness and starts ahead of its exit \
         event"
    );
}

/// A fault site: the prefix of its rows' ids, the function, the member its faults name, the words of its
/// statement, and each shape's suffix of the id with the kind the fault names.
type Site = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

const KEYED: &str = "an object is read by key";
const ITEMS: &str = "items are read";
const HASHED: &str = "a key or a set member is read";
const NUMBERS: &[(&str, &str)] = &[("5", "an integer"), ("None", "null"), ("True", "a boolean")];
const CASES: &[(&str, &str)] = &[("5", "an integer"), ("None", "null")];
const ITEMS_OF_CASES: &[(&str, &str)] = &[
    ("'x'", "a string"),
    ("[5]", "an integer"),
    ("{'k': 1}", "a string"),
];
const CONTAINERS: &[(&str, &str)] = &[
    ("['owner']", "an array"),
    ("{'owner': 1}", "an object"),
    ("[]", "an array"),
    ("{}", "an object"),
];

const SITES: &[Site] = &[
    (
        "cases ",
        O,
        "the section of role a's `cases`",
        ITEMS,
        NUMBERS,
    ),
    (
        "cases ",
        O,
        "a case of the section of role a",
        KEYED,
        &[("'x'", "a string"), ("{'k': 1}", "a string")],
    ),
    (
        "a case ",
        O,
        "a case of the section of role a",
        KEYED,
        &[("5", "an integer"), ("[]", "an array"), ("None", "null")],
    ),
    (
        "a section's role ",
        O,
        "the `role` of a section",
        HASHED,
        &[("['a']", "an array"), ("{'a': 1}", "an object")],
    ),
    (
        "observed ",
        O,
        "the `observed` of a case of role a",
        ITEMS,
        &[
            ("None", "null"),
            ("5", "an integer"),
            ("True", "a boolean"),
            ("1.5", "a float"),
        ],
    ),
    (
        "inputs ",
        O,
        "the `inputs` of a case of role a",
        KEYED,
        &[
            ("['ab']", "an array"),
            ("[['X', 'w']]", "an array"),
            ("'ab'", "a string"),
            ("5", "an integer"),
            ("True", "a boolean"),
            ("[1]", "an array"),
        ],
    ),
    (
        "a detail ",
        O,
        "the `detail` of observed event 1",
        ITEMS,
        NUMBERS,
    ),
    (
        "conjunction ",
        O,
        "the profile's `conjunction`",
        ITEMS,
        NUMBERS,
    ),
    (
        "a chain ",
        O,
        "a chain of the profile's `conjunction`",
        ITEMS,
        &[
            ("5", "an integer"),
            ("None", "null"),
            ("False", "a boolean"),
        ],
    ),
    (
        "an entry ",
        O,
        "an entry of a chain of the profile's `conjunction`",
        "a string is read",
        &[
            ("5", "an integer"),
            ("None", "null"),
            ("['a:go']", "an array"),
            ("{'a': 1}", "an object"),
        ],
    ),
    (
        "roles ",
        A,
        "the profile's `roles`",
        KEYED,
        &[
            ("[]", "an array"),
            ("'x'", "a string"),
            ("5", "an integer"),
            ("None", "null"),
        ],
    ),
    (
        "a declared role ",
        A,
        "role dep",
        KEYED,
        &[
            ("'x'", "a string"),
            ("[]", "an array"),
            ("None", "null"),
            ("5", "an integer"),
        ],
    ),
    ("after ", A, "the `after` of role dep", HASHED, CONTAINERS),
    (
        "the owner's cases ",
        A,
        "the section of role owner's `cases`",
        ITEMS,
        CASES,
    ),
    (
        "the dependent's cases ",
        A,
        "the section of role dep's `cases`",
        ITEMS,
        CASES,
    ),
    (
        "the owner's cases ",
        A,
        "a case of the section of role owner",
        KEYED,
        ITEMS_OF_CASES,
    ),
    (
        "the dependent's cases ",
        A,
        "a case of the section of role dep",
        KEYED,
        ITEMS_OF_CASES,
    ),
    (
        "acknowledges ",
        A,
        "the `acknowledges` of an `ack` of role dep",
        HASHED,
        &[("[2]", "an array"), ("{'2': 1}", "an object")],
    ),
];

const ABSENT: [(&str, &str, &str); 7] = [
    (
        "an earlier kept event without role",
        O,
        "observed event 0 holds no `role`",
    ),
    (
        "an empty formatted detail in a detail None",
        O,
        "the `detail` of observed event 1: null stands where items are read",
    ),
    (
        "an event with neither after nor kind",
        O,
        "observed event 2 holds no `kind`",
    ),
    (
        "a kept event without role beside another",
        O,
        "observed event 2 holds no `role`",
    ),
    (
        "an event without role behind a chain's position",
        O,
        "observed event 3 holds no `role`",
    ),
    (
        "a falsy name and no kind",
        O,
        "observed event 3 holds no `kind`",
    ),
    ("roles absent", A, "the profile holds no `roles`"),
];

/// Every row of a fault site returns the fault that names the site's member and the kind of the row's
/// shape, and every row that reads the same member without the script raising returns reasons. The sites
/// and the absent members cover each `fault: ` row once.
#[test]
fn each_fault_site_names_its_member_and_kind_beside_a_read_of_the_same_member() {
    let mut faults = 0;
    for (prefix, function, member, statement, shapes) in SITES {
        for (shape, kind) in *shapes {
            let id = format!("fault: {prefix}{shape}");
            let fault = format!("{member}: {kind} stands where {statement}");
            assert_eq!(judged_row(&id, function), Err(fault), "{id}");
            faults += 1;
        }
    }
    for (id, function, fault) in ABSENT {
        let id = format!("fault: {id}");
        assert_eq!(judged_row(&id, function), Err(fault.to_owned()), "{id}");
        faults += 1;
    }
    let ids = |prefix: &str| {
        rows()
            .iter()
            .map(object)
            .filter(|row| {
                text(row.get("id").expect("a row names itself"))
                    .to_string()
                    .starts_with(prefix)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(faults, ids("fault: ").len());
    let reads = ids("read: ");
    assert_eq!(reads.len(), 31);
    for row in reads {
        assert!(judged(row).is_ok(), "{row:?}");
    }
}

#[test]
fn a_failing_case_ends_the_role_ahead_of_a_later_case_that_is_no_object() {
    assert_eq!(
        reasons("ack: a failing case ahead of a case that is no object", A),
        [ACKNOWLEDGES]
    );
    assert_eq!(
        judged_row("fault: the dependent's cases [5]", A),
        Err(
            "a case of the section of role dep: an integer stands where an object is read by key"
                .to_owned()
        )
    );
}

/// The reasons of each kind stand in the order of the sections, cases and events, then the frontiers in
/// the order their ordinals first appeared, then the chains in order.
#[test]
fn the_reasons_stand_in_the_order_of_their_kinds() {
    expect(
        &[
            (
                "order: reasons of each kind",
                &[
                    "role a orders an event by wall time only",
                    "two events claim observer ordinal 1",
                    "role b carries a misrouted event",
                    "event 1 names a frontier its observer order contradicts",
                    "event 4 names a frontier its observer order contradicts",
                    "the episode lacks b:done after the conjunction's earlier entries",
                    "the conjunction entry a:go {Y} names input 'Y' role a did not record",
                    "the episode lacks b:none after the conjunction's earlier entries",
                ],
            ),
            (
                "order: frontiers in the order of first ordinals",
                &[
                    "event 2 names a frontier its observer order contradicts",
                    "event 1 names a frontier its observer order contradicts",
                    "event 3 names a frontier its observer order contradicts",
                ],
            ),
        ],
        O,
    );
    expect(
        &[(
            "order: two acknowledgement reasons",
            &[
                ACKNOWLEDGES,
                "role dep2 acknowledges no readiness the owner role recorded before its start",
            ],
        )],
        A,
    );
}

#[test]
fn an_ordinal_of_a_readiness_is_an_integer_and_no_boolean_or_float() {
    for (value, held) in [
        (Value::Integer(7_u64.into()), true),
        (Value::Bool(true), false),
        (Value::Float(1.0), false),
        (Value::Null, false),
    ] {
        assert_eq!(ordinal(&value), held, "{value:?}");
    }
}
