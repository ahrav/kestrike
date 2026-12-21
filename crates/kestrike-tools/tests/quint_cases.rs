#![cfg(target_os = "linux")]
//! These tests compare `quint-check cases` with the listing that `quint/check.py` gave at the commit
//! `sweep_listing_recorded.json` names: each case's name in order and the SHA-256 of its JSON text.
//! One row is the tool's own: the capture family declares its replay case, `capture-replay`, which
//! the script never listed, and the positions of the join cases behind it count that row. Two rows
//! hold the digest of the tool's text where it departs from the script's: `detect-replay` and
//! `route-replay` list the other family's model behind their own inputs.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const RECORD: &str = include_str!("../src/quint_check/sweep_listing_recorded.json");
const RECORD_SHA256: &str = "f59defdd60a79e9777962c57a545b807b3829c142ca984c5d91928f8771732df";

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `copied` makes a scratch top whose `quint` holds a copy of each file of the checkout's `quint` but
/// `skipped`, and whose `crates` links to the checkout's `crates`, where the replay inputs read their
/// committed traces.
fn copied(skipped: &str) -> Scratch {
    let top = Scratch::within(scratch_root(), "quint-cases");
    fs::create_dir(top.0.join("quint")).expect("quint is made");
    std::os::unix::fs::symlink(tree().join("crates"), top.0.join("crates"))
        .expect("the link to the committed traces is made");
    for entry in fs::read_dir(tree().join("quint")).expect("quint reads") {
        let entry = entry.expect("the entry reads");
        let kind = entry.file_type().expect("the entry's type reads");
        if kind.is_file() && entry.file_name() != skipped {
            fs::copy(entry.path(), top.0.join("quint").join(entry.file_name()))
                .expect("the file is copied");
        }
    }
    top
}

fn cases(top: &Path, operands: &[&str]) -> Output {
    Command::new(BINARY)
        .arg(top)
        .args(["quint-check", "cases"])
        .args(operands)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the command runs")
}

fn rows(member: &str) -> Vec<Value> {
    assert_eq!(hexdigest(RECORD.as_bytes()), RECORD_SHA256);
    let Ok(Value::Object(document)) = json::parse_unique(RECORD) else {
        panic!("the recording is a JSON object");
    };
    match document.get(member) {
        Some(Value::Array(rows)) => rows.clone(),
        other => panic!("the recording holds {member} as an array: {other:?}"),
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the text is UTF-8"),
        other => panic!("a text: {other:?}"),
    }
}

fn pair(row: &Value) -> (&str, &str) {
    match row {
        Value::Array(pair) if pair.len() == 2 => (text(&pair[0]), text(&pair[1])),
        other => panic!("a row holds a name and a digest: {other:?}"),
    }
}

/// For a listed directed reach twin whose `trace` is its recipe's length plus one, `untraced` returns the
/// JSON text the frozen listing digests: the same members with a null `trace`. Such a twin expects a
/// violation of the invariant its `extra` defines as `not(turn == N and (outcome))` under a recipe of N
/// actions.
fn untraced(case: &Value) -> Option<String> {
    let Value::Object(members) = case else {
        return None;
    };
    let actions = match members.get("recipe") {
        Some(Value::Array(actions)) if !actions.is_empty() => actions.len(),
        _ => return None,
    };
    let stated = |member: &str| match members.get(member) {
        Some(value @ Value::String(_)) => Some(text(value)),
        _ => None,
    };
    let witness = format!(
        "  val {} = not(turn == {actions} and (",
        stated("invariant")?
    );
    let twin = stated("expected") == Some("violation")
        && stated("extra")?
            .lines()
            .any(|line| line.starts_with(&witness));
    if !twin || members.get("trace") != Some(&Value::Integer((actions + 1).into())) {
        return None;
    }
    let mut frozen = members.clone();
    frozen.insert("trace", Value::Null);
    Some(json::text(&Value::Object(frozen)))
}

/// For a listed reach case of the session family whose `after` is the recorded states of its witness's
/// shortest trace less one, `unfloored` returns the JSON text the frozen listing digests: the same
/// members with a null `after`.
fn unfloored(case: &Value) -> Option<String> {
    let Value::Object(members) = case else {
        return None;
    };
    let stated = |member: &str| match members.get(member) {
        Some(value @ Value::String(_)) => Some(text(value)),
        _ => None,
    };
    let witness = stated("name")?.strip_prefix("reach-")?;
    let recorded = crate::quint_family_cli::least_traces();
    let (_, least) = recorded.into_iter().find(|(name, _)| name == witness)?;
    let floor = Value::Integer((least - 1).into());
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
fn the_unfloored_text_is_a_session_reach_case_s_at_its_recorded_floor_and_changes_its_after_alone()
{
    let row = |family: &str, name: &str, witness: &str, after: &str| {
        json::parse_unique(&format!(
            r#"{{"name": "{name}", "family": "{family}", "expected": "violation", "invariant": "unreached", "extra": "  val unreached = not({witness})\n", "recipe": [], "trace": null, "after": {after}}}"#
        ))
        .expect("the case parses")
    };
    let restart = |after: &str| row("session", "reach-witnessRestart", "witnessRestart", after);
    assert_eq!(
        unfloored(&restart("11")),
        Some(json::text(&restart("null")))
    );
    for after in ["null", "10", "12"] {
        assert_eq!(unfloored(&restart(after)), None, "{after}");
    }
    let reboot = |after: &str| row("session", "reach-witnessReboot", "witnessReboot", after);
    assert_eq!(unfloored(&reboot("1")), Some(json::text(&reboot("null"))));
    assert_eq!(unfloored(&reboot("0")), None);
    for other in [
        row("mint", "reach-witnessRestart", "witnessRestart", "11"),
        row("session", "witnessRestart", "witnessRestart", "11"),
        row("session", "reach-witnessRestart", "witnessRekey", "11"),
        row("session", "reach-witnessOther", "witnessOther", "11"),
    ] {
        assert_eq!(unfloored(&other), None, "{other:?}");
    }
    assert_eq!(unfloored(&Value::Null), None);
}

/// The frozen listing holds 176 directed reach twins with a null `trace`; each lists with its recipe's
/// length plus one, and its text with a null `trace` has the frozen digest. It holds the 29 reach cases
/// of the session family with a null `after`; each lists with a floor under its trace, and its text with
/// a null `after` has the frozen digest.
#[test]
fn the_listing_holds_the_frozen_listing_row_by_row() {
    let listing = cases(&tree(), &[]);
    assert_eq!(listing.status.code(), Some(0), "{listing:?}");
    assert!(listing.stderr.is_empty(), "{listing:?}");
    let text = std::str::from_utf8(&listing.stdout).expect("the listing is text");
    let Ok(Value::Array(listed)) = json::parse_unique(text) else {
        panic!("the listing is an array");
    };
    let listed = recorded_only(listed);
    let recorded = rows("rows");
    assert_eq!(recorded.len(), 2723);
    assert_eq!(listed.len(), recorded.len());
    let digest_of = |text: &str| format!("sha256:{}", hexdigest(text.as_bytes()));
    let (mut twins, mut floored) = (0, 0);
    for (case, row) in listed.iter().zip(&recorded) {
        let (name, digest) = pair(row);
        let Value::Object(members) = case else {
            panic!("{name}: a listed case is an object");
        };
        assert_eq!(members.get("name").map(self::text), Some(name));
        if digest_of(&json::text(case)) == digest {
            continue;
        }
        let (frozen, departed) = match untraced(case) {
            Some(untraced) => (Some(untraced), &mut twins),
            None => (unfloored(case), &mut floored),
        };
        let frozen = frozen.map(|text| digest_of(&text));
        assert_eq!(frozen.as_deref(), Some(digest), "{name}");
        *departed += 1;
    }
    assert_eq!((twins, floored), (176, 29));
}

#[test]
fn the_untraced_text_is_a_directed_reach_twin_s_alone_and_changes_its_trace_alone() {
    let listed = |expected: &str, invariant: &str, extra: &str, trace: &str| {
        json::parse_unique(&format!(
            r#"{{"name": "gate-run-given-reached", "family": "gate", "expected": "{expected}", "invariant": {invariant}, "extra": "  val runWitness = not({extra}(lost))\n", "recipe": ["seal", "lose"], "trace": {trace}, "after": null}}"#
        ))
        .expect("the case parses")
    };
    let (property, turned) = (r#""runWitness""#, "turn == 2 and ");
    assert_eq!(
        untraced(&listed("violation", property, turned, "3")),
        Some(json::text(&listed("violation", property, turned, "null")))
    );
    for (expected, invariant, extra, trace) in [
        ("violation", property, turned, "null"),
        ("violation", property, turned, "2"),
        ("violation", property, turned, "4"),
        ("ok", property, turned, "3"),
        ("violation", "null", turned, "3"),
        ("violation", r#""runSafety""#, turned, "3"),
        ("violation", property, "", "3"),
        ("violation", property, "turn == 3 and ", "3"),
    ] {
        let case = listed(expected, invariant, extra, trace);
        assert_eq!(untraced(&case), None, "{case:?}");
    }
    let empty = json::parse_unique(
        r#"{"name": "gate-run-given-reached", "expected": "violation", "invariant": "runWitness", "extra": "  val runWitness = not(turn == 0 and (lost))\n", "recipe": [], "trace": 1}"#,
    )
    .expect("the case parses");
    assert_eq!(untraced(&empty), None);
}

#[test]
fn a_missing_model_ends_the_listing_with_the_library_s_sentence_and_exit_2() {
    let whole = copied("");
    let listing = cases(&whole.0, &[]);
    assert_eq!(listing.status.code(), Some(0), "{listing:?}");
    let top = copied("session.qnt");
    let listing = cases(&top.0, &[]);
    assert_eq!(listing.status.code(), Some(2), "{listing:?}");
    assert!(listing.stdout.is_empty(), "{listing:?}");
    let error = String::from_utf8_lossy(&listing.stderr);
    let place = top.0.to_str().expect("the scratch path is text");
    assert_eq!(
        error.replace(place, "{top}"),
        "{top}/quint/session.qnt: No such file or directory (os error 2)\n"
    );
}

#[test]
fn an_operand_of_another_form_behind_cases_ends_2_with_one_line() {
    for operands in [
        &["typecheck"][..],
        &["--case"],
        &["--fields", "--case", "typecheck"],
        &["--case=typecheck"],
    ] {
        let listing = cases(&tree(), operands);
        assert_eq!(listing.status.code(), Some(2), "{listing:?}");
        assert!(listing.stdout.is_empty(), "{listing:?}");
        assert_eq!(
            String::from_utf8_lossy(&listing.stderr),
            "quint-check: error: cases takes no operand, --fields, or --case NAME pairs\n"
        );
    }
    for (operands, line) in [
        (
            &["--case", "read-safety", "--case", "read-safety"][..],
            "quint-check: error: cases names 'read-safety' twice\n",
        ),
        (
            &["--case", "read-safety", "--case", "nope"],
            "quint-check: error: unknown cases: ['nope']\n",
        ),
    ] {
        let listing = cases(&tree(), operands);
        assert_eq!(listing.status.code(), Some(2), "{listing:?}");
        assert!(listing.stdout.is_empty(), "{listing:?}");
        assert_eq!(String::from_utf8_lossy(&listing.stderr), line);
    }
}

fn listed(listing: &Output) -> Vec<Value> {
    assert_eq!(listing.status.code(), Some(0), "{listing:?}");
    assert!(listing.stderr.is_empty(), "{listing:?}");
    let text = std::str::from_utf8(&listing.stdout).expect("the listing is text");
    match json::parse_unique(text) {
        Ok(Value::Array(listed)) => listed,
        other => panic!("the listing is an array: {other:?}"),
    }
}

fn member<'a>(case: &'a Value, name: &str) -> &'a Value {
    match case {
        Value::Object(members) => members.get(name).expect("the member stands"),
        other => panic!("a listed case is an object: {other:?}"),
    }
}

fn recorded_only(listed: Vec<Value>) -> Vec<Value> {
    let born = crate::quint_starts::born_in_rust();
    let own = |case: &Value| {
        born.iter()
            .any(|b| b.family == text(member(case, "family")))
    };
    listed.into_iter().filter(|case| !own(case)).collect()
}

/// `cases --fields` lists every case of the frozen listing in its order, each with empty inputs
/// and a null module. `cases --case NAME` pairs list the named cases alone, in the runner's order,
/// each with the fields the whole listing gives it: the frozen listing records such a case with a null
/// `trace` where it is a directed reach twin and a null `after` where it is a reach case of the session
/// family.
#[test]
fn the_fields_and_the_named_cases_hold_the_frozen_listing_s_cases() {
    let recorded = rows("rows");
    let fields = recorded_only(listed(&cases(&tree(), &["--fields"])));
    assert_eq!(fields.len(), recorded.len());
    for (case, row) in fields.iter().zip(&recorded) {
        let (name, _) = pair(row);
        assert_eq!(text(member(case, "name")), name);
        assert_eq!(json::text(member(case, "inputs")), "{}", "{name}");
        assert_eq!(member(case, "module"), &Value::Null, "{name}");
    }
    let wanted = ["read-safety", "typecheck"];
    let named = listed(&cases(&tree(), &["--case", wanted[0], "--case", wanted[1]]));
    let frozen: Vec<_> = recorded
        .iter()
        .map(pair)
        .filter(|(name, _)| wanted.contains(name))
        .collect();
    assert_eq!(frozen.len(), 2);
    assert_eq!(
        frozen[0].0, wanted[1],
        "the runner lists the second name first"
    );
    assert_eq!(named.len(), frozen.len());
    for (case, (name, digest)) in named.iter().zip(frozen) {
        assert_eq!(text(member(case, "name")), name);
        let actual = format!("sha256:{}", hexdigest(json::text(case).as_bytes()));
        assert_eq!(actual, digest, "{name}");
    }
    let twin = "fill-run-replacement-reached";
    let eight = Value::Integer(8usize.into());
    let among = fields
        .iter()
        .find(|case| text(member(case, "name")) == twin);
    assert_eq!(among.map(|case| member(case, "trace")), Some(&eight));
    let alone = listed(&cases(&tree(), &["--case", twin]));
    let [case] = alone.as_slice() else {
        panic!("one named case lists alone: {alone:?}")
    };
    assert_eq!(member(case, "trace"), &eight);
    let frozen = recorded.iter().map(pair).find(|(name, _)| *name == twin);
    let digest = untraced(case).map(|text| format!("sha256:{}", hexdigest(text.as_bytes())));
    assert_eq!(digest.as_deref(), frozen.map(|(_, digest)| digest));
}

/// The fields and a listing of named cases read the input texts of no case they leave out: in a
/// checkout without `tenure.qnt`, which the inputs of the family `tenure` read, the fields list
/// every case and a case of another family lists whole, while the whole listing and a named case
/// of `tenure` end 2 with the library's sentence.
#[test]
fn a_listing_reads_the_input_texts_of_the_cases_it_holds_alone() {
    let top = copied("tenure.qnt");
    let place = top.0.to_str().expect("the scratch path is text");
    let sentence = "{top}/quint/tenure.qnt: No such file or directory (os error 2)\n";
    let fields = recorded_only(listed(&cases(&top.0, &["--fields"])));
    assert_eq!(fields.len(), rows("rows").len());
    let tenure = fields
        .iter()
        .find(|case| {
            text(member(case, "family")) == "tenure" && text(member(case, "command")) == "tlc"
        })
        .map(|case| text(member(case, "name")))
        .expect("the family lists a tlc case");
    let named = listed(&cases(&top.0, &["--case", "read-safety"]));
    assert_eq!(named.len(), 1);
    assert_ne!(json::text(member(&named[0], "inputs")), "{}");
    for operands in [&[][..], &["--case", tenure]] {
        let listing = cases(&top.0, operands);
        assert_eq!(listing.status.code(), Some(2), "{listing:?}");
        assert!(listing.stdout.is_empty(), "{listing:?}");
        let error = String::from_utf8_lossy(&listing.stderr);
        assert_eq!(error.replace(place, "{top}"), sentence);
    }
}

/// `cases --case detect-replay --case route-replay` lists each of the two cases with the inputs
/// a run of it writes, in their order: its own model, `case.qnt`, then the other family's
/// model, each model as the checkout holds it. Both cases bind the committed traces of both
/// models, so a target that holds a case's inputs holds both.
#[test]
fn each_replay_of_the_detect_and_route_traces_lists_the_other_model_behind_its_own_inputs() {
    let stated = [
        ("detect-replay", vec!["detect.qnt", "case.qnt", "route.qnt"]),
        ("route-replay", vec!["route.qnt", "case.qnt", "detect.qnt"]),
    ];
    let operands = ["--case", stated[0].0, "--case", stated[1].0];
    let named = listed(&cases(&tree(), &operands));
    let mut read = Vec::new();
    for case in &named {
        let Value::Object(inputs) = member(case, "inputs") else {
            panic!("a listed case holds its inputs as an object: {case:?}");
        };
        let texts = inputs.iter().map(|(file, held)| {
            let file = file.to_str().expect("an input's name is text");
            (file, text(held))
        });
        let texts: Vec<(&str, &str)> = texts.collect();
        read.push((text(member(case, "name")), texts));
    }
    let listed: Vec<(&str, Vec<&str>)> = read
        .iter()
        .map(|(name, texts)| (*name, texts.iter().map(|(file, _)| *file).collect()))
        .collect();
    assert_eq!(listed, stated);
    for (name, texts) in &read {
        for (file, held) in texts.iter().filter(|(file, _)| *file != "case.qnt") {
            let model = tree().join("quint").join(file);
            let whole = fs::read_to_string(model).expect("the model reads");
            assert_eq!(*held, whole, "{name}: {file}");
        }
    }
}
