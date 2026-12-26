//! Model blob lists and row arrays require a complete recording header: the commit and the blob as whole
//! Git object ids and the interpreter and the command as text.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;

use super::case_tests::{array, fields, object, text};
use super::dispatch::{DETECT_WITNESS_REPLAY, WitnessModel};
use super::names_tests;
use super::{
    Case, CaseFields, Command, DISPATCH, Dispatch, Expected, Family, InputTexts, RUN_TABLE,
    Refusal, Traces, forms,
};
use crate::json::{self, Integer, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;

#[cfg(target_os = "linux")]
#[path = "run_recorded_tests.rs"]
mod run_recorded_tests;

fn checked_head<'a>(
    doc: &'a json::Object,
    name: &str,
) -> Result<(&'a json::Object, &'a str), String> {
    let Some(Value::Object(head)) = doc.get(name) else {
        return Err(format!("missing {name} head"));
    };
    let field = |key| {
        if let Some(Value::String(text)) = head.get(key)
            && let Some(s) = text.to_str().filter(|s| !s.trim().is_empty())
        {
            return Ok(s);
        }
        Err(format!("recorded.{key} must be nonempty text"))
    };
    let object_id = |key| {
        let id = field(key)?;
        if id.len() == 40 && crate::git::is_object_id(id) {
            Ok(id)
        } else {
            Err(format!("recorded.{key} must be a Git object id"))
        }
    };
    object_id("commit")?;
    let blob = object_id("blob")?;
    field("python")?;
    field("command")?;
    Ok((head, blob))
}

pub(super) fn rows(document: &str, member: &str) -> Result<Vec<Value>, String> {
    let Value::Object(mut doc) = json::parse_unique(document).map_err(|e| e.to_string())? else {
        return Err("the recording must be an object".into());
    };
    checked_head(&doc, "recorded")?;
    match doc.remove(member) {
        Some(Value::Array(rows)) => Ok(rows),
        _ => Err(format!("{member} must be a row array")),
    }
}

/// The blob id of the runner script `quint/check.py` that the recording's head names.
fn runner_blob(document: &str) -> Result<String, String> {
    let Value::Object(doc) = json::parse_unique(document).map_err(|e| e.to_string())? else {
        return Err("the recording must be an object".into());
    };
    checked_head(&doc, "recorded").map(|(_, blob)| blob.to_owned())
}

pub(super) fn blobs(document: &str) -> Result<Vec<(String, String)>, String> {
    let Value::Object(doc) = json::parse_unique(document).map_err(|e| e.to_string())? else {
        return Err("the recording must be an object".into());
    };
    let (head, _) = checked_head(&doc, "recorded")?;
    let Some(Value::Object(blobs)) = head.get("blobs") else {
        return Err("recorded.blobs must be an object".into());
    };
    blobs
        .iter()
        .map(|(name, id)| {
            let path = name
                .to_str()
                .filter(|s| !s.is_empty())
                .ok_or("expected a nonempty blob path")?;
            if let Value::String(id) = id
                && let Some(id) = id.to_str()
                && id.len() == 40
                && crate::git::is_object_id(id)
            {
                Ok((path.to_owned(), id.to_owned()))
            } else {
                Err(format!(
                    "recorded.blobs[{path}] must be a SHA-1 Git object id"
                ))
            }
        })
        .collect()
}

pub(super) fn other_blob(file: &Path, id: &str) -> Option<String> {
    let found = blob_id::<sha1::Sha1>(&super::sweep_tests::path_bytes(file).unwrap());
    (found != id).then_some(found)
}

pub(super) fn noticed(line: &str) {
    eprintln!("{line}");
}

/// A directed reach twin runs a recipe of N actions and expects a violation of the invariant its `extra`
/// defines as `not(turn == N and (outcome))`. Its witness holds N + 1 states: the initial state and the
/// state after each action.
pub(super) fn reach_twin(fields: &CaseFields) -> bool {
    let actions = fields.recipe.len();
    let witness = fields
        .invariant
        .as_deref()
        .map(|property| format!("  val {property} = not(turn == {actions} and ("));
    actions > 0
        && fields.expected == Expected::Violation
        && witness
            .is_some_and(|witness| fields.extra.lines().any(|line| line.starts_with(&witness)))
}

/// When `tree` equals the recorded model minus its final line feed, the first copy recreates the model.
/// The extra space gives the second copy a blob ID distinct from `recorded`.
pub(super) fn changed_copy(tree: &str, recorded: &str) -> String {
    let differs = |copy: &String| blob_id::<sha1::Sha1>(copy.as_bytes()) != recorded;
    let copies = [format!("{tree}\n"), format!("{tree} \n")];
    let changed = copies.into_iter().find(differs);
    changed.expect("two texts of different lengths have different blobs")
}

#[test]
fn a_changed_copy_of_a_model_that_lost_its_last_line_feed_differs_from_the_recorded_blob() {
    let recorded = "module made {\n}\n";
    let id = blob_id::<sha1::Sha1>(recorded.as_bytes());
    assert_eq!(changed_copy(recorded, &id), "module made {\n}\n\n");
    let cut = recorded.strip_suffix('\n').unwrap();
    assert_eq!(changed_copy(cut, &id), "module made {\n} \n");
    for tree in [recorded, cut, ""] {
        let copy = changed_copy(tree, &id);
        assert_ne!(blob_id::<sha1::Sha1>(copy.as_bytes()), id, "{tree:?}");
        assert!(copy.starts_with(tree) && copy != tree, "{tree:?}");
    }
}

pub(super) const DIFFERS: &str = ": the declaration differs from its frozen row: ";

pub(super) fn ends(error: &str, refusal: &str) -> bool {
    if refusal == DIFFERS {
        error.contains(DIFFERS)
    } else {
        error.ends_with(refusal)
    }
}

/// `departs` returns `true` for a [`reach_twin`] whose trace in `frozen` is null: `declared` holds the
/// recipe's length plus one as its trace and equals `frozen` in every other field. `departs` returns
/// `false` for every other row, where `declared` equals `frozen`.
///
/// # Errors
///
/// `departs` names the case of every other pair: a twin declared with a null trace or another length
/// over a frozen null trace, and any other difference.
pub(super) fn departs(declared: &CaseFields, frozen: &CaseFields) -> Result<bool, String> {
    let short = reach_twin(frozen) && frozen.trace.is_none();
    let follows = if short {
        let exact = CaseFields {
            trace: Some(Integer::from(frozen.recipe.len() + 1)),
            ..frozen.clone()
        };
        *declared == exact
    } else {
        declared == frozen
    };
    if follows {
        return Ok(short);
    }
    Err(format!(
        "{}{DIFFERS}{declared:?} and {frozen:?}",
        declared.name
    ))
}

/// For a listed [`reach_twin`] whose trace equals the recipe's length plus one, `untraced_text` returns the
/// JSON text the frozen digest row covers, with the trace set to null.
pub(super) fn untraced_text(listed: &Value) -> Option<String> {
    let Value::Object(members) = listed else {
        return None;
    };
    let mut declared = members.clone();
    declared.remove("inputs");
    declared.remove("module");
    if declared.len() != 16 {
        return None;
    }
    let declared = fields(&Value::Object(declared));
    let exact = Some(Integer::from(declared.recipe.len() + 1));
    if !reach_twin(&declared) || declared.trace != exact {
        return None;
    }
    let mut frozen = members.clone();
    frozen.insert("trace", Value::Null);
    Some(json::text(&Value::Object(frozen)))
}

/// Each witness of the session model with the states of its shortest trace, as the record of the
/// one-worker runs of the pinned checker holds them.
pub(super) fn least_traces() -> Vec<(String, usize)> {
    let record = json::parse_unique(include_str!("session_least_recorded.json")).unwrap();
    let trace = |row: &Value| {
        let [witness, states] = array(row) else {
            panic!("a row holds a witness and its states: {row:?}")
        };
        let Value::Integer(states) = states else {
            panic!("a count of states: {row:?}")
        };
        (
            text(witness).to_owned(),
            states.to_string().parse().unwrap(),
        )
    };
    let traces = array(object(&record).get("traces").unwrap());
    traces.iter().map(trace).collect()
}

/// For a listed reach case of the session family whose `after` is the recorded states of its witness's
/// shortest trace less one, `unfloored_text` returns the JSON text the frozen digest row covers, with
/// the `after` set to null: the frozen listing holds each of those cases with no floor under its trace.
pub(super) fn unfloored_text(listed: &Value) -> Option<String> {
    let Value::Object(members) = listed else {
        return None;
    };
    let stated = |member: &str| match members.get(member) {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    };
    let witness = stated("name")?.strip_prefix("reach-")?;
    let (_, least) = least_traces()
        .into_iter()
        .find(|(name, _)| name == witness)?;
    let floor = Value::Integer(Integer::from(least - 1));
    let extra = format!("  val unreached = not({witness})\n");
    if stated("family") != Some("session")
        || stated("extra") != Some(extra.as_str())
        || members.get("after") != Some(&floor)
    {
        return None;
    }
    let mut frozen = members.clone();
    frozen.insert("after", Value::Null);
    Some(json::text(&Value::Object(frozen)))
}

/// Rejects a comparison that passes a session reach row at another floor than its witness's recorded
/// one, a row of two states at `after` 0 among them, or a row of another family, name or witness.
#[test]
fn the_unfloored_text_of_a_session_reach_case_at_its_recorded_floor_holds_a_null_after_alone() {
    let row = |family: &str, name: &str, witness: &str, after: &str| {
        json::parse_unique(&format!(
            r#"{{"name": "{name}", "command": "tlc", "settings": {{}}, "invariant": "unreached", "temporal": null, "extra": "  val unreached = not({witness})\n", "expected": "violation", "lasso": false, "family": "{family}", "recipe": [], "mutations": [], "step": null, "trace": null, "depth": null, "after": {after}, "deadline": null, "inputs": {{}}, "module": null}}"#
        ))
        .unwrap()
    };
    let restart = |after: &str| row("session", "reach-witnessRestart", "witnessRestart", after);
    assert_eq!(
        unfloored_text(&restart("11")),
        Some(json::text(&restart("null")))
    );
    for after in ["null", "10", "12"] {
        assert_eq!(unfloored_text(&restart(after)), None, "{after}");
    }
    let reboot = |after: &str| row("session", "reach-witnessReboot", "witnessReboot", after);
    assert_eq!(
        unfloored_text(&reboot("1")),
        Some(json::text(&reboot("null")))
    );
    assert_eq!(unfloored_text(&reboot("0")), None);
    for other in [
        row("mint", "reach-witnessRestart", "witnessRestart", "11"),
        row("session", "witnessRestart", "witnessRestart", "11"),
        row("session", "reach-witnessRestart", "witnessRekey", "11"),
        row("session", "reach-witnessOther", "witnessOther", "11"),
    ] {
        assert_eq!(unfloored_text(&other), None, "{other:?}");
    }
    assert_eq!(unfloored_text(&Value::Null), None);
}

#[test]
fn a_departure_is_a_reach_twin_s_exact_trace_over_a_frozen_null_one_and_nothing_else() {
    let mut frozen = forms::declaration("gate", "gate-run-given-reached".into());
    frozen.recipe = vec!["seal".into(), "lose".into()];
    frozen.expected = Expected::Violation;
    frozen.invariant = Some("runWitness".into());
    frozen.extra = "  val runWitness = not(turn == 2 and (lost))\n".into();
    let traced = |fields: &CaseFields, states: u64| CaseFields {
        trace: Some(Integer::from(states)),
        ..fields.clone()
    };
    let twin = traced(&frozen, 3);
    assert_eq!(departs(&twin, &frozen), Ok(true));
    assert_eq!(departs(&twin, &twin), Ok(false));
    let refused = |declared: &CaseFields, frozen: &CaseFields| {
        let error = departs(declared, frozen).unwrap_err();
        assert!(
            error.starts_with(&format!("{}: the declaration differs", declared.name)),
            "{error}"
        );
    };
    refused(&frozen, &frozen);
    refused(&frozen, &twin);
    for change in [
        |f: &mut CaseFields| f.trace = Some(Integer::from(2u64)),
        |f: &mut CaseFields| f.trace = Some(Integer::from(4u64)),
        |f: &mut CaseFields| f.family = "mint".into(),
        |f: &mut CaseFields| f.name = "gate-run-given".into(),
        |f: &mut CaseFields| f.recipe.push("seal".into()),
        |f: &mut CaseFields| f.extra.push_str("  val other = true\n"),
    ] {
        let mut other = twin.clone();
        change(&mut other);
        refused(&other, &frozen);
    }
    let mut later = frozen.clone();
    later.after = Some(Integer::from(1u64));
    refused(&twin, &later);
    for change in [
        |f: &mut CaseFields| f.extra = "  val runWitness = not(lost)\n".into(),
        |f: &mut CaseFields| f.extra = "  val runWitness = not(turn == 3 and (lost))\n".into(),
        |f: &mut CaseFields| f.extra = "  val runSafety = not(turn == 2 and (lost))\n".into(),
        |f: &mut CaseFields| f.invariant = None,
        |f: &mut CaseFields| f.expected = Expected::Ok,
    ] {
        let mut plain = frozen.clone();
        change(&mut plain);
        assert_eq!(departs(&plain, &plain), Ok(false), "{plain:?}");
        refused(&traced(&plain, 3), &plain);
    }
    let mut idle = frozen.clone();
    idle.recipe.clear();
    idle.extra = "  val runWitness = not(turn == 0 and (lost))\n".into();
    assert_eq!(departs(&idle, &idle), Ok(false));
    refused(&traced(&idle, 1), &idle);
}

#[test]
fn the_untraced_text_of_a_listed_twin_holds_a_null_trace_and_every_other_member_in_place() {
    let row = |recipe: &str, extra: &str, trace: &str| {
        json::parse_unique(&format!(
            r#"{{"name": "gate-run-given-reached", "command": "tlc", "settings": {{"BOUND": "2"}}, "invariant": "runWitness", "temporal": null, "extra": "  val runWitness = not({extra}(lost))\n", "expected": "violation", "lasso": false, "family": "gate", "recipe": {recipe}, "mutations": [], "step": null, "trace": {trace}, "depth": null, "after": null, "deadline": null, "inputs": {{}}, "module": null}}"#
        ))
        .unwrap()
    };
    let listed = |extra: &str, trace: &str| row(r#"["seal", "lose"]"#, extra, trace);
    let turned = "turn == 2 and ";
    assert_eq!(
        untraced_text(&listed(turned, "3")),
        Some(json::text(&listed(turned, "null")))
    );
    for other in ["null", "2", "4"] {
        assert_eq!(untraced_text(&listed(turned, other)), None, "{other}");
    }
    for extra in ["", "turn == 3 and "] {
        assert_eq!(untraced_text(&listed(extra, "3")), None, "{extra}");
    }
    assert_eq!(untraced_text(&row("[]", "turn == 0 and ", "1")), None);
    let Value::Object(mut short) = listed(turned, "3") else {
        panic!("a listed case is an object");
    };
    short.remove("deadline");
    assert_eq!(untraced_text(&Value::Object(short)), None);
    assert_eq!(untraced_text(&Value::Null), None);
}

fn script_blobs_hold(document: &str, scripts: &[(&str, &[u8])]) -> Result<(), String> {
    script_ids_hold(
        document,
        scripts
            .iter()
            .map(|&(path, bytes)| (path, blob_id::<sha1::Sha1>(bytes))),
    )
}

pub(super) fn frozen_modules_hold(document: &str, paths: &[&str]) -> Result<(), String> {
    script_ids_hold(
        document,
        paths
            .iter()
            .map(|&path| (path, super::sweep_tests::frozen_blob(path))),
    )
}

fn script_ids_hold<'a, S: AsRef<str>>(
    document: &str,
    expected: impl IntoIterator<Item = (&'a str, S)>,
) -> Result<(), String> {
    let recorded = blobs(document)?;
    for (path, found) in expected {
        let found = found.as_ref();
        match recorded.iter().find(|(named, _)| named == path) {
            Some((_, id)) if *id == found => {}
            Some((_, id)) => return Err(format!("{path} is blob {found}, recorded {id}")),
            None => return Err(format!("recorded.blobs names no {path}")),
        }
    }
    Ok(())
}

#[test]
fn a_recording_s_script_blobs_are_held_to_the_bytes_given_for_their_paths() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let script = b"import sys\n";
    let doc = format!(
        r#"{{"recorded":{{"commit":"{ID}","blob":"{ID}","python":"3.9.25","command":"record","blobs":{{"a.py":"{}"}}}}}}"#,
        blob_id::<sha1::Sha1>(script)
    );
    assert_eq!(script_blobs_hold(&doc, &[("a.py", script)]), Ok(()));
    let changed = script_blobs_hold(&doc, &[("a.py", b"import os\n")]).unwrap_err();
    assert!(
        changed.starts_with("a.py is blob ") && changed.contains(", recorded "),
        "{changed}"
    );
    assert_eq!(
        script_blobs_hold(&doc, &[("b.py", script)]),
        Err("recorded.blobs names no b.py".into())
    );
    let second = b"import json\n";
    let (first_id, second_id) = (blob_id::<sha1::Sha1>(script), blob_id::<sha1::Sha1>(second));
    let two = format!(
        r#"{{"recorded":{{"commit":"{ID}","blob":"{ID}","python":"3.9.25","command":"record","blobs":{{"a.py":"{first_id}","b.py":"{second_id}"}}}}}}"#
    );
    let both: [(&str, &[u8]); 2] = [("a.py", script), ("b.py", second)];
    assert_eq!(script_blobs_hold(&two, &both), Ok(()));
    let moved: [(&str, &[u8]); 2] = [("a.py", script), ("b.py", script)];
    assert_eq!(
        script_blobs_hold(&two, &moved),
        Err(format!("b.py is blob {first_id}, recorded {second_id}"))
    );
}

pub(super) fn unmutated(case: &Case) -> Result<Case, Refusal> {
    let mut fields = case.fields().clone();
    fields.mutations.clear();
    Case::try_from(fields)
}

pub(super) fn texts_hold(
    name: &str,
    got: &[(String, String)],
    recorded: &[(String, String)],
    model: &str,
    same: bool,
) -> Result<(), String> {
    let files = |texts: &[(String, String)]| -> Vec<String> {
        texts.iter().map(|(file, _)| file.clone()).collect()
    };
    if files(got) != files(recorded) {
        return Err(format!("{name}: the input texts differ in name"));
    }
    for ((file, body), (_, digest)) in got.iter().zip(recorded) {
        let hex = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        if digest.len() != 64 || !digest.bytes().all(hex) {
            return Err(format!(
                "{name}: the recorded digest of {file} is no SHA-256"
            ));
        }
        if (same || file != model) && hexdigest(body.as_bytes()) != *digest {
            return Err(format!("{name}: {file} differs from its recorded digest"));
        }
    }
    Ok(())
}

/// The first field of each `added` row must match the corresponding case name in `names_tests::ADDED`
/// after filtering by `family`. A row holds an added case, a recorded case with the same argv, and
/// SHA-256 digests for the model's copy, `case.qnt` and the case's mutations (hashed as concatenated
/// `old\0new\0` pairs).
pub(super) fn added_hold(document: &str, family: &str, added: &[[&str; 5]], cases: &[Case]) {
    let listed: Vec<&str> = names_tests::ADDED
        .iter()
        .filter(|case| case.family == family)
        .map(|case| case.name.as_str())
        .collect();
    let named: Vec<&str> = added.iter().map(|row| row[0]).collect();
    assert_eq!(listed, named);
    let source = tree();
    let file = format!("{family}.qnt");
    let model = format!("quint/{file}");
    let blobs = blobs(document).unwrap();
    let (_, blob) = blobs.iter().find(|(path, _)| *path == model).unwrap();
    let same = other_blob(&source.join(&file), blob).is_none();
    let inputs = rows(document, "inputs").unwrap();
    for &[name, recorded, copy, instance, mutations] in added {
        let named = |row: &&Value| text(object(row).get("name").unwrap()) == recorded;
        let row = inputs.iter().find(named).expect(recorded);
        let argv: Vec<OsString> = array(object(row).get("argv").unwrap())
            .iter()
            .map(|word| text(word).into())
            .collect();
        let case = cases.iter().find(|case| case.fields().name == name);
        let case = case.expect(name);
        let (quint, directory) = (OsStr::new("quint"), Path::new("/evidence"));
        assert_eq!(
            DISPATCH.command(case, quint, directory, Some(9999), None),
            Ok(argv),
            "{name}"
        );
        let f = case.fields();
        let pairs = f.mutations.iter();
        let pairs: String = pairs.map(|(old, new)| format!("{old}\0{new}\0")).collect();
        assert_eq!(hexdigest(pairs.as_bytes()), mutations, "{name}");
        let whole = Integer::from(f.recipe.len() + 1);
        let violates = f.expected == Expected::Violation;
        assert_eq!(f.trace, violates.then_some(whole), "{name}");
        let texts = [(file.as_str(), copy), ("case.qnt", instance)]
            .map(|(file, digest)| (file.to_owned(), digest.to_owned()));
        let got = DISPATCH.inputs(case, &source).expect(name);
        assert_eq!(
            texts_hold(name, &got, &texts, &file, same),
            Ok(()),
            "{name}"
        );
    }
}

/// Holds the input texts the dispatch reads for `case` under `source` to the `recorded` file names
/// and digests. With `same` false the case is read without its mutations and the digest of the
/// file `model` is passed over.
pub(super) fn row_holds(
    case: &Case,
    recorded: &[(String, String)],
    source: &Path,
    model: &str,
    same: bool,
) -> Result<(), String> {
    let probe = if same {
        case.clone()
    } else {
        unmutated(case).map_err(|refusal| refusal.to_string())?
    };
    let got = DISPATCH
        .inputs(&probe, source)
        .map_err(|refusal| refusal.to_string())?;
    texts_hold(&probe.fields().name, &got, recorded, model, same)
}

#[test]
fn a_row_with_another_file_name_or_another_count_of_files_does_not_hold() {
    let case = forms::safety("burst").unwrap();
    let texts = DISPATCH.inputs(&case, &tree()).unwrap();
    let row: Vec<(String, String)> = texts
        .iter()
        .map(|(file, body)| (file.clone(), hexdigest(body.as_bytes())))
        .collect();
    assert_eq!(row.len(), 2);
    let held =
        |row: &[(String, String)]| texts_hold("burst-safety", &texts, row, "burst.qnt", true);
    assert_eq!(held(&row), Ok(()));
    let differs = Err("burst-safety: the input texts differ in name".to_owned());
    let mut renamed = row.clone();
    renamed[1].0 = "other.qnt".into();
    assert_eq!(held(&renamed), differs);
    let mut longer = row.clone();
    longer.push(row[1].clone());
    assert_eq!(held(&longer), differs);
    assert_eq!(held(&row[..1]), differs);
    for same in [true, false] {
        let tail = &row[0].1[1..];
        for digest in ["", tail, &format!("A{tail}"), &format!("g{tail}")] {
            let mut malformed = row.clone();
            malformed[0].1 = digest.into();
            assert_eq!(
                texts_hold("burst-safety", &texts, &malformed, "burst.qnt", same),
                Err("burst-safety: the recorded digest of burst.qnt is no SHA-256".to_owned()),
                "{digest:?}"
            );
        }
    }
}

#[test]
fn recorded_blobs_pair_distinct_paths_with_full_lowercase_object_ids() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let doc = |map: &str| {
        format!(
            r#"{{"recorded":{{"commit":"{ID}","blob":"{ID}","python":"3.9.25","command":"record","blobs":{map}}}}}"#
        )
    };
    let map = format!(r#"{{"b":"{ID}","a":"{ID}"}}"#);
    assert_eq!(
        blobs(&doc(&map)).unwrap(),
        [("b".into(), ID.into()), ("a".into(), ID.into())]
    );
    assert_eq!(
        blobs(&doc(&map).replace("blobs", "other")).unwrap_err(),
        "recorded.blobs must be an object"
    );
    assert!(blobs(&doc("[]")).is_err());
    assert!(blobs(&doc(&map.replace(r#""b""#, r#""a""#))).is_err());
    assert!(blobs(&doc(&map.replace(r#""b""#, r#""""#))).is_err());
    assert!(blobs(&doc(r#"{"a":true}"#)).is_err());
    for invalid in [
        "a".repeat(39),
        "0".repeat(64),
        "A".repeat(40),
        "g".repeat(40),
    ] {
        assert!(blobs(&doc(&map.replace(ID, &invalid))).is_err());
    }
}

#[test]
fn model_blob_lists_require_all_four_header_fields() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let doc = format!(
        r#"{{"recorded":{{"commit":"{ID}","blob":"{ID}","python":"3.9.25","command":"record","blobs":{{"model.qnt":"{ID}"}}}}}}"#
    );
    assert_eq!(blobs(&doc).unwrap(), [("model.qnt".into(), ID.into())]);
    for key in ["commit", "blob", "python", "command"] {
        let missing = doc.replace(&format!(r#""{key}":"#), r#""other":"#);
        assert_eq!(
            blobs(&missing).unwrap_err(),
            format!("recorded.{key} must be nonempty text")
        );
    }
}

#[test]
fn blobs_give_each_named_path_with_its_object_id_or_none_without_the_member() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    const OTHER: &str = "76543210fedcba9876543210fedcba9876543210";
    let make = |map: &str| {
        format!(
            r#"{{"recorded":{{"commit":"{ID}","blob":"{ID}",{map}"python":"3.9.25","command":"record"}},"rows":[]}}"#
        )
    };
    assert_eq!(
        blobs(&make("")).unwrap_err(),
        "recorded.blobs must be an object"
    );
    let two = make(&format!(r#""blobs":{{"b.py":"{ID}","a.py":"{OTHER}"}},"#));
    assert_eq!(
        blobs(&two).unwrap(),
        [("b.py".into(), ID.into()), ("a.py".into(), OTHER.into())]
    );
    assert_eq!(rows(&two, "rows").unwrap(), []);
    assert_eq!(rows(&make(""), "rows").unwrap(), []);
    let refusal = |member: &str| blobs(&make(member)).unwrap_err();
    assert_eq!(
        refusal(r#""blobs":[],"#),
        "recorded.blobs must be an object"
    );
    assert_eq!(
        refusal(&format!(r#""blobs":{{"":"{ID}"}},"#)),
        "expected a nonempty blob path"
    );
    for invalid in [
        format!("\"{}\"", "1".repeat(39)),
        format!("\"{}\"", "1".repeat(64)),
        format!("\"{}\"", "A".repeat(40)),
        "null".into(),
    ] {
        assert_eq!(
            refusal(&format!(r#""blobs":{{"a.py":{invalid}}},"#)),
            "recorded.blobs[a.py] must be a SHA-1 Git object id"
        );
    }
    assert_eq!(
        refusal(&format!(r#""blobs":{{"a.py":"{ID}","a.py":"{ID}"}},"#)),
        "repeated member a.py"
    );
    assert_eq!(blobs("[]").unwrap_err(), "the recording must be an object");
    assert_eq!(
        blobs(r#"{"recorded":null}"#).unwrap_err(),
        "missing recorded head"
    );
}

#[test]
fn rows_require_the_head_and_select_the_named_member() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let head = format!(r#"{{"commit":"{ID}","blob":"{ID}","python":"3.9.25","command":"record"}}"#);
    let make = |head: &str| format!(r#"{{"recorded":{head},"rows":[false],"names":[true]}}"#);
    let good = make(&head);
    assert_eq!(rows(&good, "names").unwrap(), [Value::Bool(true)]);
    assert_eq!(rows(&good, "rows").unwrap(), [Value::Bool(false)]);
    assert_eq!(
        rows(&good, "absent").unwrap_err(),
        "absent must be a row array"
    );
    let refusal = |document: &str| rows(document, "names").unwrap_err();
    assert_eq!(refusal("[]"), "the recording must be an object");
    for key in ["commit", "blob", "python", "command"] {
        let missing = make(&head.replace(key, "else"));
        assert_eq!(
            refusal(&missing),
            format!("recorded.{key} must be nonempty text")
        );
    }
    assert_eq!(refusal(&make("null")), "missing recorded head");
    for value in [r#""""#, r#""  ""#, "false"] {
        assert_eq!(
            refusal(&good.replace(r#""3.9.25""#, value)),
            "recorded.python must be nonempty text"
        );
    }
    for key in ["commit", "blob"] {
        for invalid in [
            "1".repeat(39),
            "1".repeat(64),
            "A".repeat(40),
            "g".repeat(40),
        ] {
            let bad = good.replace(
                &format!(r#""{key}":"{ID}""#),
                &format!(r#""{key}":"{invalid}""#),
            );
            assert_eq!(
                refusal(&bad),
                format!("recorded.{key} must be a Git object id")
            );
        }
    }
    assert_eq!(
        refusal(&good.replace("[true]", "true")),
        "names must be a row array"
    );
    assert_eq!(
        refusal(&good.replace("[true]", "[],\"names\":[true]")),
        "repeated member names"
    );
}

fn member<'v>(v: &'v Value, key: &str) -> Result<&'v Value, String> {
    object(v)
        .get(key)
        .ok_or_else(|| format!("a row has no {key}"))
}

const FIELDS: [&str; 16] = [
    "name",
    "command",
    "settings",
    "invariant",
    "temporal",
    "extra",
    "expected",
    "lasso",
    "family",
    "recipe",
    "mutations",
    "step",
    "trace",
    "depth",
    "after",
    "deadline",
];

const EIGHT: [&str; 8] = [
    "burst", "gate", "grace", "lookup", "reclaim", "register", "settle", "watchdog",
];

const MODEL_WITNESSES: [&str; 8] = [
    "extent", "grace", "lookup", "mint", "pool", "reclaim", "register", "report",
];

const UNRENDERED_REPLAYS: [&str; 1] = ["loss"];

const SEVEN: [&str; 7] = [
    "episode",
    "identity",
    "parked",
    "report",
    "saturation",
    "watermark",
    "window",
];

#[derive(Debug, PartialEq)]
pub(super) struct Compared {
    rows: usize,
    same: bool,
    notice: Option<String>,
}

fn top() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tree() -> std::path::PathBuf {
    top().join("quint")
}

const FROZEN_MODULES: &[(&str, &str)] = &[(
    "quint/keyops_check.py",
    "af881482c7dc6110d238c06469f39a79ceaf4c50",
)];

pub(super) fn frozen_module_blob(path: &str) -> Option<&'static str> {
    FROZEN_MODULES
        .iter()
        .find_map(|&(name, id)| (name == path).then_some(id))
}

fn keyops_source_blob(top: &Path, path: &str) -> Result<String, String> {
    super::sweep_tests::read_blob(top, path, |path| {
        frozen_module_blob(path).map(str::to_owned)
    })
}

#[test]
fn keyops_checks_the_frozen_module_identity_after_the_script_leaves() {
    let model = super::sweep_tests::read_bytes(&top(), "quint/keyops.qnt").unwrap();
    let scratch = Scratch::new("keyops-frozen-module");
    let path = "quint/keyops_check.py";
    fs::create_dir(scratch.0.join("quint")).unwrap();
    fs::write(scratch.0.join("quint/keyops.qnt"), &model).unwrap();
    let document = include_str!("keyops_recorded.json");
    let pairs = blobs(document).unwrap();
    let model_id = pairs
        .iter()
        .find(|(path, _)| path == "quint/keyops.qnt")
        .unwrap();
    let matched = blob_id::<sha1::Sha1>(&model) == model_id.1;
    assert!(!scratch.0.join(path).exists());
    assert_eq!(model_matches(&pairs, "keyops", &scratch.0), Ok(matched));

    let wanted = frozen_module_blob(path).unwrap();
    let wrong = "0000000000000000000000000000000000000000";
    let changed = blobs(&document.replacen(wanted, wrong, 1)).unwrap();
    assert_eq!(
        model_matches(&changed, "keyops", &scratch.0),
        Err(format!("{path} is blob {wanted}, recorded {wrong}"))
    );
    let bytes = b"changed source";
    fs::write(scratch.0.join(path), bytes).unwrap();
    assert_eq!(
        model_matches(&pairs, "keyops", &scratch.0),
        Err(format!(
            "{path} is blob {}, recorded {wanted}",
            blob_id::<sha1::Sha1>(bytes)
        ))
    );
}

fn module_blob(name: &str, path: &str, top: &Path) -> Result<String, String> {
    if name == "keyops" {
        return keyops_source_blob(top, path);
    }
    Ok(super::sweep_tests::frozen_blob(path).to_owned())
}

/// Returns whether `quint/<name>.qnt` has its recorded blob, and refuses a module blob that differs
/// from [`module_blob`]. Before reading a file, `model_matches` checks that `pairs` names exactly
/// `quint/<name>.qnt` and the path [`module_file`] gives.
fn model_matches(pairs: &[(String, String)], name: &str, top: &Path) -> Result<bool, String> {
    let model_path = format!("quint/{name}.qnt");
    let module_path = module_file(name);
    let named = |wanted: &String| pairs.iter().any(|(path, _)| path == wanted);
    if pairs.len() != 2 || !named(&model_path) || !named(&module_path) {
        return Err("recorded.blobs names other files than the model and the family module".into());
    }
    let mut same = false;
    for (path, id) in pairs {
        if *path == model_path {
            same = super::sweep_tests::read_blob(top, path, |_| None)? == *id;
            continue;
        }
        let found = module_blob(name, path, top)?;
        if found != *id {
            return Err(format!("{path} is blob {found}, recorded {id}"));
        }
    }
    Ok(same)
}

/// The script's module of family `name`. The families `detect` and `route` share one module.
fn module_file(name: &str) -> String {
    match name {
        "detect" | "route" => "quint/detect_route_check.py".into(),
        _ => format!("quint/{name}_check.py"),
    }
}

pub(super) fn sixteen_fields(row: &Value) -> bool {
    let row = object(row);
    row.len() == FIELDS.len() && FIELDS.iter().all(|key| row.get(key).is_some())
}

/// Compares the recording with the family's cases, argv and input texts read under `top`.
/// `compare` subtracts the family's entries in `added_cases.json` from its case set before
/// comparing the remaining cases. The returned notice lists the checks `compare` skips while the
/// model blob differs.
pub(super) fn compare(document: &str, name: &str, top: &Path) -> Result<Compared, String> {
    let entry = DISPATCH
        .family_checks(&forms::safety(name).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let source = top.join("quint");
    let read = |path: &str| super::sweep_tests::read_bytes(top, path);
    let cases = rows(document, "cases")?;
    let inputs = rows(document, "inputs")?;
    let runner = runner_blob(document)?;
    let frozen = super::sweep_tests::frozen_blob("quint/check.py");
    if runner != frozen {
        return Err(format!(
            "quint/check.py is blob {frozen}, recorded {runner}"
        ));
    }
    let same = model_matches(&blobs(document)?, name, top)?;
    let model = format!("{name}.qnt");
    let model_path = format!("quint/{model}");
    let reads = entry.module.witness_model.is_some();
    let witnessed = MODEL_WITNESSES.contains(&name);
    let reach = format!("{name}-reach-");
    let held = |f: &&CaseFields| same || !witnessed || !f.name.starts_with(&reach);
    let loaded = DISPATCH.load_cases(&source).map_err(|e| e.to_string())?;
    let listed: Vec<_> = loaded
        .cases()
        .iter()
        .filter(|c| c.fields().family == name)
        .cloned()
        .collect();
    let text_of_model = reads
        .then(|| read(&model_path))
        .transpose()?
        .map(|bytes| String::from_utf8(bytes).map_err(|e| format!("{model_path}: {e}")))
        .transpose()?
        .map(crate::text::newlines);
    let mut own = (entry.module.cases)(text_of_model.as_deref()).map_err(|e| e.to_string())?;
    own.retain(|c| c.fields().family == name);
    if own != listed {
        return Err("the family's cases differ from the dispatch's listing".into());
    }
    if !cases.iter().all(sixteen_fields) {
        return Err("a case row holds other members than the sixteen fields".into());
    }
    let recorded: Vec<CaseFields> = cases.iter().map(fields).collect();
    let frozen: Vec<_> = recorded.iter().filter(held).collect();
    let declared: Vec<_> = listed
        .iter()
        .map(Case::fields)
        .filter(|f| !names_tests::added(&f.name))
        .filter(held)
        .collect();
    if declared.len() != frozen.len() {
        return Err("the cases differ from the recorded rows".into());
    }
    for (declared, frozen) in declared.iter().zip(&frozen) {
        departs(declared, frozen)?;
    }
    if inputs.len() != recorded.len() {
        return Err("the recording holds one input row a case".into());
    }
    let quint = OsStr::new("quint");
    let directory = Path::new("/evidence");
    for (row, input) in recorded.iter().zip(&inputs) {
        let case = Case::try_from(row.clone()).map_err(|e| e.to_string())?;
        let n = &row.name;
        if text(member(input, "name")?) != n {
            return Err(format!("{n}: the input row names another case"));
        }
        let argv: Vec<OsString> = array(member(input, "argv")?)
            .iter()
            .map(|s| text(s).into())
            .collect();
        for got in [
            loaded.command(&case, quint, directory, Some(9999)),
            (entry.argv)(&case, quint, directory, Some(9999), None),
            (entry.argv)(
                &case,
                quint,
                directory,
                Some(9999),
                Some("  val witnessOther = 1\n"),
            ),
        ] {
            if got.map_err(|e| e.to_string())? != argv {
                return Err(format!("{n}: the argv differs from the recorded row"));
            }
        }
        let probe = if same {
            case.clone()
        } else {
            unmutated(&case).map_err(|e| e.to_string())?
        };
        let texts = member(input, "texts")?;
        if matches!(texts, Value::Null) {
            let bound = matches!(DISPATCH.replay_traces(&probe), Ok(Some(_)));
            if bound && UNRENDERED_REPLAYS.contains(&name) {
                DISPATCH
                    .inputs(&probe, &source)
                    .map_err(|e| format!("{n}: the dispatch refuses the bound replay: {e}"))?;
                continue;
            }
            let wanted = format!("{n}: the {name} replay requires committed traces");
            match DISPATCH.inputs(&probe, &source) {
                Err(refusal) if refusal.to_string() == wanted => continue,
                Err(refusal) => {
                    return Err(format!(
                        "{n}: the dispatch refuses the inputs for another reason: {refusal}"
                    ));
                }
                Ok(_) => {
                    return Err(format!(
                        "{n}: the dispatch gives inputs the recording has none of"
                    ));
                }
            }
        }
        let mut recorded_texts = Vec::new();
        for pair in array(texts) {
            let [file, digest] = array(pair) else {
                return Err(format!("{n}: an input text is no pair"));
            };
            recorded_texts.push((text(file).to_owned(), text(digest).to_owned()));
        }
        for got in [
            DISPATCH.inputs(&probe, &source),
            (entry.inputs)(&probe, &source),
        ] {
            let got = got.map_err(|e| e.to_string())?;
            texts_hold(n, &got, &recorded_texts, &model, same)?;
        }
    }
    let notice = (!same).then(|| {
        let reach = if witnessed {
            " and the reach declarations"
        } else {
            ""
        };
        format!(
            "{name}: the model's blob differs; passed over the {model} digest, the mutations' application{reach}"
        )
    });
    Ok(Compared {
        rows: recorded.len(),
        same,
        notice,
    })
}

#[test]
fn a_bound_replay_s_recorded_texts_taken_out_fail_the_family_whose_recorder_gave_them() {
    let document = include_str!("creation_recorded.json");
    let row = document
        .lines()
        .find(|line| line.starts_with(r#"{"name": "creation-replay", "argv""#))
        .unwrap();
    let at = row.find(r#""texts": "#).unwrap();
    let end = row.rfind('}').unwrap();
    let emptied = format!("{}\"texts\": null{}", &row[..at], &row[end..]);
    let changed = document.replacen(row, &emptied, 1);
    assert_ne!(changed, document);
    assert_eq!(
        compare(&changed, "creation", &top()).unwrap_err(),
        "creation-replay: the dispatch gives inputs the recording has none of"
    );
}

/// Prints a notice when the checkout's model blob differs from the recorded blob.
pub(super) fn family(document: &str, name: &str) -> Result<Compared, String> {
    let compared = compare(document, name, &top())?;
    if let Some(notice) = &compared.notice {
        println!("{notice}");
    }
    Ok(compared)
}

#[test]
fn the_family_inputs_and_argv_refuse_each_recorded_probe() {
    let families = [
        ("allowance", include_str!("allowance_recorded.json")),
        ("board", include_str!("board_recorded.json")),
        ("burst", include_str!("burst_recorded.json")),
        ("capture", include_str!("capture_recorded.json")),
        ("claims", include_str!("claims_recorded.json")),
        ("custody", include_str!("custody_recorded.json")),
        ("episode", include_str!("episode_recorded.json")),
        ("escrow", include_str!("escrow_recorded.json")),
        ("gate", include_str!("gate_recorded.json")),
        ("grace", include_str!("grace_recorded.json")),
        ("identity", include_str!("identity_recorded.json")),
        ("lookup", include_str!("lookup_recorded.json")),
        ("marklog", include_str!("marklog_recorded.json")),
        ("mempool", include_str!("mempool_recorded.json")),
        ("parked", include_str!("parked_recorded.json")),
        ("reclaim", include_str!("reclaim_recorded.json")),
        ("register", include_str!("register_recorded.json")),
        ("report", include_str!("report_recorded.json")),
        ("saturation", include_str!("saturation_recorded.json")),
        ("settle", include_str!("settle_recorded.json")),
        ("watchdog", include_str!("watchdog_recorded.json")),
        ("watermark", include_str!("watermark_recorded.json")),
        ("window", include_str!("window_recorded.json")),
    ];
    for (family, document) in families {
        let parsed = json::parse_unique(document).unwrap();
        let (head, blob) = checked_head(object(&parsed), "refusals_recorded").unwrap();
        assert_eq!(blob, super::sweep_tests::frozen_blob("quint/check.py"));
        let recorded = object(head.get("blobs").unwrap());
        for path in [
            format!("quint/{family}_check.py"),
            format!("quint/{family}.qnt"),
        ] {
            assert_eq!(
                text(recorded.get(&path).unwrap()),
                super::sweep_tests::frozen_blob(&path),
                "{path}"
            );
        }
        let probes = array(member(&parsed, "refusals").unwrap());
        assert_eq!(
            probes.len(),
            if family == "saturation" { 10 } else { 8 },
            "{family}"
        );
        for (index, row) in probes.iter().enumerate() {
            assert!(
                !probes[..index].contains(row),
                "{family}: duplicate {row:?}"
            );
            let get = |key| member(row, key).unwrap();
            let recorded = get("case");
            assert!(sixteen_fields(recorded), "{family}: {recorded:?}");
            let case = Case::try_from(fields(recorded)).unwrap();
            assert_eq!(case.fields().family, family);
            let scratch = Scratch::new("quint-family-refusal");
            let model = get("model");
            let refusal = match text(get("arm")) {
                "inputs" => {
                    if model != &Value::Null {
                        let path = scratch.0.join(format!("{family}.qnt"));
                        File::create_new(path)
                            .unwrap()
                            .write_all(text(model).as_bytes())
                            .unwrap();
                    }
                    DISPATCH.inputs(&case, &scratch.0).unwrap_err()
                }
                "argv" => {
                    assert_eq!(model, &Value::Null);
                    DISPATCH
                        .command(
                            &case,
                            OsStr::new("quint"),
                            Path::new("/evidence"),
                            Some(9999),
                            None,
                        )
                        .unwrap_err()
                }
                arm => panic!("{family}: unknown recorded arm {arm}"),
            };
            assert_eq!(
                refusal.to_string(),
                text(get("refusal")),
                "{family}: probe {index}"
            );
        }
    }
}

/// `held` requires `count` rows that [`family`] accepts. Each `planted` entry replaces its first
/// text once with its second, and `held` requires [`compare`] to refuse the copy with an error
/// that ends in its third.
pub(super) fn held(document: &str, name: &str, count: usize, planted: &[[&str; 3]]) {
    let compared = family(document, name).unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_eq!(compared.rows, count, "{name}");
    for [from, to, refusal] in planted {
        let changed = document.replacen(from, to, 1);
        assert_ne!(changed, document, "{name}: {from}");
        let error = compare(&changed, name, &top()).unwrap_err();
        assert!(ends(&error, refusal), "{name}: {from}: {error}");
    }
    let digest = flipped(document, r#"["case.qnt", ""#);
    let error = compare(&digest, name, &top()).unwrap_err();
    let refusal = ": case.qnt differs from its recorded digest";
    assert!(error.ends_with(refusal), "{name}: {error}");
    let module = module_file(name);
    let blob = flipped(document, &format!("\"{module}\": \""));
    let error = compare(&blob, name, &top()).unwrap_err();
    assert!(
        error.starts_with(&format!("{module} is blob ")),
        "{name}: {error}"
    );
}

fn replaced_at(document: &str, key: &str, digit: &str) -> String {
    let at = document.find(key).unwrap() + key.len();
    format!("{}{digit}{}", &document[..at], &document[at + 1..])
}

fn flipped(document: &str, key: &str) -> String {
    let at = document.find(key).unwrap() + key.len();
    let digit = if &document[at..at + 1] == "0" {
        "1"
    } else {
        "0"
    };
    replaced_at(document, key, digit)
}

/// Returns `document` with a model blob id whose first digit `drifted` picks so the id differs
/// from the recorded id and from `tree_model`.
fn drifted(document: &str, name: &str, tree_model: &str) -> String {
    let key = format!("\"quint/{name}.qnt\": \"");
    let at = document.find(&key).unwrap() + key.len();
    let id = &document[at..at + 40];
    ["0", "1", "2"]
        .into_iter()
        .map(|digit| replaced_at(document, &key, digit))
        .find(|copy| {
            let new = &copy[at..at + 40];
            new != id && new != tree_model
        })
        .unwrap()
}

type Change = fn(&str, &str) -> String;

enum Held {
    Always,
    WhileSame,
    WhileSameOrStatic,
}

pub(super) fn control(document: &str, name: &str, count: usize) {
    let model_path = format!("quint/{name}.qnt");
    let tree_model = super::sweep_tests::read_blob(&top(), &model_path, |_| None).unwrap();
    let recorded = blobs(document).unwrap();
    let (_, id) = recorded
        .iter()
        .find(|(path, _)| *path == model_path)
        .unwrap();
    let same = *id == tree_model;
    let compared = family(document, name);
    controlled(document, name, count, same, &tree_model, compared);
}

/// The checkout's listing of every case, built once for all calls of [`traced`].
static LISTED: LazyLock<Vec<Case>> = LazyLock::new(|| DISPATCH.cases(&tree()).unwrap());

/// `traced` copies into `scratch` the committed traces that the replay cases of family `name` bind, each at
/// its declared directory, so a recording that holds such a case compares in a tree of models.
pub(super) fn traced(name: &str, scratch: &Path) {
    let own = LISTED.iter().filter(|case| case.fields().family == name);
    for declared in own.filter_map(|case| DISPATCH.replay_traces(case).unwrap()) {
        let from = top().join(declared.directory());
        let to = scratch.join(declared.directory());
        fs::create_dir_all(&to).unwrap();
        for trace in declared.traces() {
            let leaf = format!("{}.itf.json", trace.name());
            super::sweep_tests::staged(&from, &leaf, &to).unwrap();
        }
    }
}

/// `retired` compares the recording of the [`RUN_TABLE`] family `name` in a tree that holds the
/// models, the traces the family's replay binds and no family module: the comparison checks `count`
/// case rows, and a recording that names another module blob is refused with the frozen blob.
pub(super) fn retired(document: &str, name: &str, count: usize) {
    assert!(RUN_TABLE.contains(&name), "{name}");
    let dir = Scratch::new(&format!("retired-{name}"));
    let quint = dir.0.join("quint");
    fs::create_dir(&quint).unwrap();
    traced(name, &dir.0);
    let own = format!("{name}.qnt");
    let witnessed = DISPATCH
        .0
        .iter()
        .filter_map(|(_, f)| Some(f.module.witness_model?.file));
    let mut models: Vec<&str> = witnessed.chain([own.as_str()]).collect();
    models.sort_unstable();
    models.dedup();
    for file in models {
        copied(file, &quint);
    }
    let module = format!("quint/{name}_check.py");
    assert_eq!(
        compare(document, name, &dir.0).unwrap().rows,
        count,
        "{name}"
    );
    let frozen = super::sweep_tests::frozen_blob(&module);
    let other = flipped(document, &format!("\"{module}\": \""));
    let pairs = blobs(&other).unwrap();
    let (_, id) = pairs.iter().find(|(path, _)| *path == module).unwrap();
    assert_ne!(id, frozen, "{name}");
    assert_eq!(
        compare(&other, name, &dir.0).unwrap_err(),
        format!("{module} is blob {frozen}, recorded {id}")
    );
}

fn reach_words(name: &str) -> (&'static str, &'static str) {
    match name {
        "mint" => (r#""after": 1"#, r#""after": 2"#),
        _ => (r#""expected": "violation""#, r#""expected": "ok""#),
    }
}

fn controlled(
    document: &str,
    name: &str,
    count: usize,
    same: bool,
    tree_model: &str,
    compared: Result<Compared, String>,
) {
    let witnessed = MODEL_WITNESSES.contains(&name);
    let notice = |same: bool| {
        (!same).then(|| {
            format!(
                "{name}: the model's blob differs; passed over the {name}.qnt digest, the mutations' application{}",
                if witnessed { " and the reach declarations" } else { "" }
            )
        })
    };
    let passed = |same: bool| {
        Ok(Compared {
            rows: count,
            same,
            notice: notice(same),
        })
    };
    let top = top();
    assert_eq!(compared, passed(same), "{name}");
    let drift = drifted(document, name, tree_model);
    assert_eq!(compare(&drift, name, &top), passed(false), "{name}");
    let (reached, _) = reach_words(name);
    let line = document[..document.find(reached).unwrap()]
        .rsplit('\n')
        .next()
        .unwrap();
    assert!(
        line.contains(&format!("\"name\": \"{name}-")) && line.contains("-reach-"),
        "{name}"
    );
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let runner = super::sweep_tests::frozen_blob("quint/check.py");
    let other = if runner.starts_with('0') { "1" } else { "0" };
    let changes: [(Change, String, Held); 11] = [
        (
            |d, name| {
                let key = format!("[\"{name}.qnt\", \"");
                d.replacen(&key, &format!("{key}g"), 1)
            },
            format!(": the recorded digest of {name}.qnt is no SHA-256"),
            Held::Always,
        ),
        (
            |d, _| flipped(d, r#""blob": ""#),
            format!(
                "quint/check.py is blob {runner}, recorded {other}{}",
                &runner[1..]
            ),
            Held::Always,
        ),
        (
            |d, _| d.replacen(r#""lasso": false"#, r#""lasso": true"#, 1),
            DIFFERS.into(),
            Held::Always,
        ),
        (
            |d, _| d.replacen(r#", "deadline": null"#, "", 1),
            "a case row holds other members than the sixteen fields".into(),
            Held::Always,
        ),
        (
            |d, _| d.replacen(r#""argv": ["quint", ""#, r#""argv": ["quint", "X"#, 1),
            ": the argv differs from the recorded row".into(),
            Held::Always,
        ),
        (
            |d, _| flipped(d, r#"["case.qnt", ""#),
            ": case.qnt differs from its recorded digest".into(),
            Held::Always,
        ),
        (
            |d, _| d.replacen(r#"["case.qnt", ""#, r#"["casf.qnt", ""#, 1),
            ": the input texts differ in name".into(),
            Held::Always,
        ),
        (
            |d, name| flipped(d, &format!("\"quint/{name}_check.py\": \"")),
            format!("quint/{name}_check.py is blob "),
            Held::Always,
        ),
        (
            |d, _| {
                d.replacen(
                    r#""blobs": {"#,
                    &format!(r#""blobs": {{"quint/absent.qnt": "{ID}", "#),
                    1,
                )
            },
            "recorded.blobs names other files than the model and the family module".into(),
            Held::Always,
        ),
        (
            |d, name| flipped(d, &format!("[\"{name}.qnt\", \"")),
            format!(": {name}.qnt differs from its recorded digest"),
            Held::WhileSame,
        ),
        (
            |d, name| {
                let (words, changed) = reach_words(name);
                d.replacen(words, changed, 1)
            },
            DIFFERS.into(),
            Held::WhileSameOrStatic,
        ),
    ];
    for (change, refusal, held) in changes {
        for (copy, same) in [(document, same), (drift.as_str(), false)] {
            let changed = change(copy, name);
            assert_ne!(changed, copy, "{name}: {refusal}");
            let refused = match held {
                Held::Always => true,
                Held::WhileSame => same,
                Held::WhileSameOrStatic => same || !witnessed,
            };
            let got = compare(&changed, name, &top);
            if refused {
                let error = got.unwrap_err();
                let module = format!("quint/{name}_check.py");
                let wanted = if refusal.starts_with(&module) {
                    let pairs = blobs(&changed).unwrap();
                    let (_, id) = pairs.iter().find(|(path, _)| *path == module).unwrap();
                    let found = module_blob(name, &module, &top).unwrap();
                    format!("{module} is blob {found}, recorded {id}")
                } else {
                    refusal.clone()
                };
                assert!(ends(&error, &wanted), "{name}: {wanted}: {error}");
            } else {
                assert_eq!(got, passed(false), "{name}: {refusal}");
            }
        }
    }
}

#[test]
fn the_listing_reads_the_witness_models_of_grace_lookup_reclaim_and_register_alone() {
    const MODELS: [(&str, &str, &[&str]); 5] = [
        (
            "grace",
            "  val witnessGraceB = 1\n  val witnessGraceA = 2\n  val witnessGraceB = 3\n",
            &["witnessGraceB", "witnessGraceA", "witnessGraceB"],
        ),
        ("lookup", "  val witnessLookup = 1\n", &["witnessLookup"]),
        ("reclaim", "  val witnessReclaim = 1\n", &["witnessReclaim"]),
        (
            "register",
            "  val witnessRegister = 1\n",
            &["witnessRegister"],
        ),
        (
            "report",
            "  val witnessReportB = 1\n  val witnessReportA = 2\n  val witnessReportB = 3\n",
            &["witnessReportB", "witnessReportA", "witnessReportB"],
        ),
    ];
    let dir = Scratch::new("listing-models");
    for &(name, family) in DISPATCH.0 {
        let wanted = match name {
            "overlap" | "session" => Some(format!("{name}.qnt")),
            _ => MODEL_WITNESSES
                .contains(&name)
                .then(|| format!("{name}.qnt")),
        };
        let model = family
            .module
            .witness_model
            .map(|model| model.file.to_owned());
        assert_eq!(model, wanted, "{name}");
    }
    for &(name, family) in DISPATCH.0 {
        if let Some(WitnessModel { file, .. }) = family.module.witness_model
            && !MODELS.iter().any(|(model, ..)| *model == name)
        {
            copied(file, &dir.0);
        }
    }
    let write =
        |name: &str, bytes: &[u8]| fs::write(dir.0.join(format!("{name}.qnt")), bytes).unwrap();
    for (name, text, _) in MODELS {
        write(name, text.as_bytes());
    }
    let cases = DISPATCH.cases(&dir.0).unwrap();
    for (name, _, expected) in MODELS {
        let prefix = format!("{name}-reach-");
        let reach: Vec<_> = cases
            .iter()
            .filter_map(|c| c.fields().name.strip_prefix(&prefix))
            .collect();
        assert_eq!(reach, expected);
        let safety = forms::safety(name).unwrap();
        assert_eq!(
            DISPATCH
                .family_cases(&safety, None)
                .unwrap_err()
                .to_string(),
            format!("{name}: the cases need the model's text")
        );
    }
    for name in ["burst", "gate", "settle", "watchdog"] {
        assert!(!dir.0.join(format!("{name}.qnt")).exists());
        assert!(cases.iter().any(|c| c.fields().family == name), "{name}");
    }
    for (name, text, _) in MODELS {
        let path = dir.0.join(format!("{name}.qnt"));
        fs::remove_file(&path).unwrap();
        for bytes in [None, Some(&b"  val witness\xff = 1\n"[..])] {
            if let Some(bytes) = bytes {
                write(name, bytes);
            }
            let error = DISPATCH.cases(&dir.0).unwrap_err().to_string();
            assert!(
                error.starts_with(&format!("{}: ", path.display())),
                "{error}"
            );
        }
        write(name, text.as_bytes());
    }
}

#[test]
fn a_setting_that_names_no_constant_of_its_family_refuses() {
    for &(name, _) in DISPATCH.0 {
        let mut f = forms::safety(name).unwrap().fields().clone();
        f.settings.insert("BOUNDS".into(), "9".into());
        assert_eq!(
            DISPATCH
                .inputs(&Case::try_from(f).unwrap(), &tree())
                .unwrap_err()
                .to_string(),
            format!("{name}-safety: settings ['BOUNDS'] name no {name} constant")
        );
    }
}

#[test]
fn a_setting_on_a_typecheck_or_replay_refuses() {
    for &(name, family) in DISPATCH.0 {
        let Some(&(constant, _)) = family.constants.first() else {
            continue;
        };
        let typecheck = forms::typecheck(name).unwrap().fields().clone();
        let mut replay = forms::safety(name).unwrap().fields().clone();
        replay.name = format!("{name}-replay");
        replay.command = Command::Replay;
        for (mut f, kind) in [(typecheck, "typecheck"), (replay, "replay")] {
            f.settings.insert(constant.into(), "9".into());
            assert_eq!(
                DISPATCH
                    .inputs(&Case::try_from(f).unwrap(), &tree())
                    .unwrap_err()
                    .to_string(),
                format!("{name}-{kind}: a {kind} applies no settings")
            );
        }
    }
}

#[test]
fn each_recipe_mutant_that_declares_an_earlier_trace_declares_a_state_inside_its_recipe() {
    let mut early = Vec::new();
    for case in DISPATCH.cases(&tree()).unwrap() {
        let f = case.fields();
        let last = Integer::from(f.recipe.len() + 1);
        if let Some(trace) = f
            .trace
            .as_ref()
            .filter(|t| !f.mutations.is_empty() && !f.recipe.is_empty() && **t != last)
        {
            assert!(
                Integer::from(2usize) <= *trace && *trace < last,
                "{}",
                f.name
            );
            early.push(f.name.clone());
        }
    }
    assert!(early.contains(&"watchdog-mutant-DeadlineFromOwnArm".into()));
    assert!(early.contains(&"parked-mutant-OnlyOwedVisited".into()));
    assert!(early.contains(&"watermark-run-restart-keeps-the-mark-from-empty-mark".into()));
}

/// `copied` copies the regular file `file` of the checkout's `quint/` into `quint`.
fn copied(file: &str, quint: &Path) {
    super::sweep_tests::staged(&tree(), file, quint).unwrap_or_else(|refusal| panic!("{refusal}"));
}

/// `modelled` makes `quint/` under `dir` with each witness model and each file of `own`.
pub(super) fn modelled(dir: &Path, own: &[String]) -> std::path::PathBuf {
    let quint = dir.join("quint");
    fs::create_dir(&quint).unwrap();
    let witnessed = DISPATCH
        .0
        .iter()
        .filter_map(|(_, f)| Some(f.module.witness_model?.file));
    let mut files: Vec<&str> = witnessed.chain(own.iter().map(String::as_str)).collect();
    files.sort_unstable();
    files.dedup();
    for file in files {
        copied(file, &quint);
    }
    quint
}

/// Dedicated replay tests cover these `RUN_TABLE` families.
const OWN_CASES: &[&str] = &[
    "binder", "coverage", "creation", "detect", "extent", "fill", "join", "keyops", "loss", "mint",
    "overlap", "pool", "prefix", "preserve", "put", "read", "route", "session", "standbys",
    "suffix", "tenure", "visit",
];

#[test]
fn a_run_table_family_s_recording_holds_in_a_tree_without_its_module() {
    let documents = [
        ("allowance", include_str!("allowance_recorded.json"), 22),
        ("board", include_str!("board_recorded.json"), 20),
        ("burst", include_str!("burst_recorded.json"), 33),
        ("capture", include_str!("capture_recorded.json"), 19),
        ("claims", include_str!("claims_recorded.json"), 31),
        ("custody", include_str!("custody_recorded.json"), 40),
        ("episode", include_str!("episode_recorded.json"), 47),
        ("escrow", include_str!("escrow_recorded.json"), 43),
        ("gate", include_str!("gate_recorded.json"), 39),
        ("grace", include_str!("grace_recorded.json"), 36),
        ("identity", include_str!("identity_recorded.json"), 32),
        ("lookup", include_str!("lookup_recorded.json"), 35),
        ("marklog", include_str!("marklog_recorded.json"), 33),
        ("mempool", include_str!("mempool_recorded.json"), 26),
        ("parked", include_str!("parked_recorded.json"), 45),
        ("reclaim", include_str!("reclaim_recorded.json"), 33),
        ("register", include_str!("register_recorded.json"), 30),
        ("report", include_str!("report_recorded.json"), 56),
        ("saturation", include_str!("saturation_recorded.json"), 26),
        ("settle", include_str!("settle_recorded.json"), 37),
        ("watchdog", include_str!("watchdog_recorded.json"), 24),
        ("watermark", include_str!("watermark_recorded.json"), 133),
        ("window", include_str!("window_recorded.json"), 63),
    ];
    let named = documents.iter().map(|(name, ..)| *name);
    let born = names_tests::born();
    let own = |name: &&str| OWN_CASES.contains(name) || born.iter().any(|b| b.family == *name);
    let held = RUN_TABLE.iter().filter(|name| !own(name));
    assert!(named.eq(held.copied()), "{RUN_TABLE:?}");
    let dir = Scratch::new("retired-module");
    let quint = modelled(&dir.0, &documents.map(|(name, ..)| format!("{name}.qnt")));
    let listed: Vec<_> = fs::read_dir(&quint)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|file| Path::new(file).extension() != Some(OsStr::new("qnt")))
        .collect();
    assert_eq!(listed, Vec::<OsString>::new());
    for (name, document, rows) in documents {
        assert!(RUN_TABLE.contains(&name), "{name}");
        traced(name, &dir.0);
        let module = format!("quint/{name}_check.py");
        let model = quint.join(format!("{name}.qnt"));
        let model_path = format!("quint/{name}.qnt");
        let frozen = super::sweep_tests::frozen_blob(&module);
        let pairs = blobs(document).unwrap();
        let recorded = |wanted: &str| &pairs.iter().find(|(path, _)| path == wanted).unwrap().1;
        let same = other_blob(&model, recorded(&model_path)).is_none();
        let passed = compare(document, name, &dir.0).unwrap();
        assert_eq!((passed.rows, passed.same), (rows, same), "{name}");
        let other = flipped(document, &format!("\"{module}\": \""));
        let pairs = blobs(&other).unwrap();
        let (_, id) = pairs.iter().find(|(path, _)| *path == module).unwrap();
        assert_ne!(id, frozen, "{name}");
        assert_eq!(
            compare(&other, name, &dir.0).unwrap_err(),
            format!("{module} is blob {frozen}, recorded {id}")
        );
        let tree = super::sweep_tests::source_text(&dir.0, &model_path);
        fs::write(&model, changed_copy(&tree, recorded(&model_path))).unwrap();
        let drifted = compare(document, name, &dir.0);
        let own = LISTED.iter().filter(|case| case.fields().family == name);
        let mut bound = own.filter_map(|case| DISPATCH.replay_traces(case).unwrap());
        if let Some(declared) = bound.next() {
            // A bound trace records the digest of the model it was written from.
            let file = format!("{name}.qnt");
            let stale = declared.traces().iter().find(|trace| trace.model() == file);
            let stale = format!(
                "{}: fixture model, recipe or bounds drifted",
                stale.unwrap().name()
            );
            assert_eq!(drifted.unwrap_err(), stale, "{name}");
            continue;
        }
        let drifted = drifted.unwrap();
        assert_eq!((drifted.rows, drifted.same), (rows, false), "{name}");
    }
}

#[test]
fn the_run_table_names_families_of_the_dispatch_in_name_order() {
    assert!(RUN_TABLE.is_sorted_by(|a, b| a < b), "{RUN_TABLE:?}");
    let declared: Vec<_> = DISPATCH.0.iter().map(|(family, _)| *family).collect();
    assert_eq!(RUN_TABLE, declared.as_slice());
}

#[test]
fn a_drifted_model_passes_over_the_mutations_whose_targets_it_lacks() {
    let dir = Scratch::new("drifted-model");
    let quint = modelled(&dir.0, &[]);
    let document = include_str!("burst_recorded.json");
    let model = super::sweep_tests::source_text(&tree(), "burst.qnt");
    let mutant = DISPATCH
        .cases(&tree())
        .unwrap()
        .into_iter()
        .find(|c| {
            let f = c.fields();
            f.family == "burst"
                && f.mutations
                    .iter()
                    .all(|(old, _)| model.matches(old.as_str()).count() == 1)
                && !f.mutations.is_empty()
        })
        .unwrap();
    let target = &mutant.fields().mutations[0].0;
    let recorded = blobs(document).unwrap();
    let (_, id) = recorded
        .iter()
        .find(|(path, _)| path == "quint/burst.qnt")
        .unwrap();
    for (text, kept) in [
        (model.clone(), true),
        (model.replacen(target, "", 1), false),
    ] {
        fs::write(quint.join("burst.qnt"), &text).unwrap();
        let same = kept && blob_id::<sha1::Sha1>(text.as_bytes()) == *id;
        let compared = compare(document, "burst", &dir.0).unwrap();
        assert_eq!((compared.rows, compared.same), (33, same));
        let inputs = DISPATCH.inputs(&mutant, &quint);
        assert_eq!(inputs.is_ok(), kept, "{inputs:?}");
    }
}

#[test]
fn a_replay_named_for_the_detect_witnesses_requires_committed_traces_in_every_registered_family() {
    thread_local! {
        static READS: Cell<u32> = const { Cell::new(0) };
    }
    fn counted(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
        READS.set(READS.get() + 1);
        (DISPATCH.family_checks(case)?.inputs)(case, source)
    }
    let reserved = DETECT_WITNESS_REPLAY;
    assert_eq!(reserved, "detect-witness-replay");
    let names = names_tests::rows("names");
    assert!(names.iter().any(|row| match array(row) {
        [family, name] => text(family) == "detect" && text(name) == reserved,
        _ => false,
    }));
    let unbound = || {
        DISPATCH
            .0
            .iter()
            .filter(|(_, f)| matches!(f.binds_traces, Traces::None))
    };
    let made: Vec<Family> = unbound()
        .map(|&(_, f)| Family {
            inputs: counted,
            ..*f
        })
        .collect();
    let made: &'static [Family] = made.leak();
    let table: Vec<_> = unbound().map(|&(name, _)| name).zip(made).collect();
    let counting = Dispatch(table.leak());
    let dir = Scratch::new("detect-replay");
    for &(name, family) in DISPATCH.0 {
        assert_eq!(
            matches!(family.binds_traces, Traces::None),
            !matches!(
                name,
                "binder"
                    | "capture"
                    | "creation"
                    | "detect"
                    | "keyops"
                    | "loss"
                    | "route"
                    | "standbys"
                    | "suffix"
                    | "tenure"
            ),
            "{name}"
        );
        assert!(!matches!(family.binds_traces, Traces::Pending), "{name}");
    }
    for &name in EIGHT.iter().chain(&SEVEN) {
        let path = dir.0.join(format!("{name}.qnt"));
        let mut model = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .unwrap();
        model
            .write_all(format!("module {name} {{}}\n").as_bytes())
            .unwrap();
    }
    let probe = |dispatch: &Dispatch, name: &str, case: &str, command, setting: Option<&str>| {
        let mut f = forms::safety(name).unwrap().fields().clone();
        f.name = case.into();
        f.command = command;
        if let Some(key) = setting {
            f.settings.insert(key.into(), "9".into());
        }
        READS.set(0);
        let got = dispatch
            .inputs(&Case::try_from(f).unwrap(), &dir.0)
            .map(|texts| texts.into_iter().map(|(file, _)| file).collect::<Vec<_>>())
            .map_err(|e| e.to_string());
        (got, READS.get())
    };
    for &(name, family) in counting.0 {
        let refused = |sentence: String| (Err(format!("{reserved}: {sentence}")), 0);
        assert_eq!(
            probe(&counting, name, reserved, Command::Replay, None),
            refused(format!("the {name} replay requires committed traces"))
        );
        assert_eq!(
            probe(&counting, name, reserved, Command::Replay, Some("BOUNDS")),
            refused(format!("settings ['BOUNDS'] name no {name} constant"))
        );
        if let Some(&(constant, _)) = family.constants.first() {
            assert_eq!(
                probe(&counting, name, reserved, Command::Replay, Some(constant)),
                refused("a replay applies no settings".into())
            );
        }
    }
    for &name in EIGHT.iter().chain(&SEVEN) {
        let texts = Ok(vec![format!("{name}.qnt"), "case.qnt".to_string()]);
        let ordinary = format!("{name}-replay");
        assert_eq!(
            probe(&counting, name, &ordinary, Command::Replay, None),
            (texts.clone(), 1)
        );
        assert_eq!(
            probe(&counting, name, reserved, Command::Tlc, None),
            (texts.clone(), 1)
        );
        assert_eq!(
            probe(&DISPATCH, name, &ordinary, Command::Replay, None).0,
            texts
        );
    }
}

#[test]
fn a_row_recorded_with_null_texts_rejects_inputs_and_a_different_refusal() {
    let document = include_str!("creation_recorded.json");
    let top = top();
    assert!(compare(document, "creation", &top).is_ok());
    let row = r#"{"name": "creation-typecheck", "argv": ["quint", "typecheck", "creation.qnt"], "texts": "#;
    let at = document.find(row).unwrap() + row.len();
    let end = at + document[at..].find("]]}").unwrap() + 2;
    let emptied = format!("{}null{}", &document[..at], &document[end..]);
    assert_eq!(
        compare(&emptied, "creation", &top).unwrap_err(),
        "creation-typecheck: the dispatch gives inputs the recording has none of"
    );
    let dir = Scratch::new("null-texts");
    let quint = modelled(&dir.0, &[]);
    let model = quint.join("creation.qnt");
    fs::write(&model, b"module creation {}\n\xff\n").unwrap();
    let typecheck = forms::typecheck("creation").unwrap();
    let refusal = DISPATCH.inputs(&typecheck, &quint).unwrap_err().to_string();
    assert!(
        refusal.starts_with(&format!("{}: ", model.display())),
        "{refusal}"
    );
    assert_eq!(
        compare(&emptied, "creation", &dir.0).unwrap_err(),
        format!(
            "creation-typecheck: the dispatch refuses the inputs for another reason: {refusal}"
        )
    );
}

#[test]
fn each_new_familys_constants_hold_its_declared_defaults_in_order_and_a_setting_in_its_place() {
    let declared: [(&str, &[(&str, &str)]); 8] = [
        ("creation", &[("BOUND", "14")]),
        ("episode", &[("BOUND", "5"), ("ARMABLE", "true")]),
        ("identity", &[("BOUND", "6")]),
        ("parked", &[("BOUND", "12")]),
        ("report", &[("BOUND", "7")]),
        ("saturation", &[("BOUND", "8"), ("INIT", "init")]),
        ("watermark", &[("BOUND", "9")]),
        ("window", &[("BOUND", "14")]),
    ];
    let owned = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|&(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    for (name, pairs) in declared {
        let safety = forms::safety(name).unwrap();
        let constants = DISPATCH.constants(&safety).unwrap();
        assert_eq!(constants.entries(), owned(pairs), "{name}");
        if let [bound, (second, _)] = pairs {
            let mut f = safety.fields().clone();
            f.settings.insert((*second).into(), "set".into());
            let constants = DISPATCH.constants(&Case::try_from(f).unwrap()).unwrap();
            assert_eq!(
                constants.entries(),
                owned(&[*bound, (second, "set")]),
                "{name}"
            );
        }
    }
}
