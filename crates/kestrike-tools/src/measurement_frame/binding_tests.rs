//! Each recorded row of `recorded_binding.json` gives the gate's receipt, which a stand-in judgment
//! returns, the admitted hosts, the manifest qualification edits, the optional manifest, the
//! optional commit, and the reference. Each row records the result and bound runs, the refusal
//! message, or the exception class. When present, `stated.refused` holds the refusal the binding
//! returns where the row records another outcome. The cases that build their own inputs ensure they
//! match the recorded inputs.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::hit_gate::run_support::{
    Arranged, IDS, JUDGE, campaign_with, client_named, counts, episode, positions, stand_in,
};
use crate::hit_gate::test_support::{CAMPAIGN, CANDIDATE, DIGEST, MAIN, filled};
use crate::json;
use crate::measurement_frame::admit_hosts;
use crate::measurement_frame::edits_support::{apply, string};
use crate::measurement_frame::test_support::{Opens, counts as opened, items, members};
use crate::paths::tests::Scratch;

pub(crate) const CELL: &str = "request-weighted/idle/0";
pub(crate) const COMMIT: &str = "cccccccccccccccccccccccccccccccccccccccc";

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_binding.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn section(name: &str) -> &'static [Value] {
    items(
        RECORDED
            .get(name)
            .unwrap_or_else(|| panic!("the recorded document holds {name}")),
    )
}

fn row(label: &str) -> &'static Object {
    section("cases")
        .iter()
        .map(members)
        .find(|row| row.get("label") == Some(&word(label)))
        .unwrap_or_else(|| panic!("the recorded document holds the row {label}"))
}

fn at<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

/// Panics with the path and the error where the write of `data` fails.
pub(crate) fn file(dir: &Path, name: &str, data: &[u8]) -> Value {
    let path = dir.join(name);
    fs::write(&path, data).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut reference = Object::new();
    reference.insert("path", Value::String(Text::from_os(path.as_os_str())));
    reference.insert("sha256", Value::String(Text::from(python::hexdigest(data))));
    Value::Object(reference)
}

/// Every host `host` writes holds the same outcome bytes, so each digest equals the reference
/// host's.
pub(crate) fn host(dir: &Path, name: &str, reference: bool) -> Value {
    let mut host = Object::new();
    host.insert("id", word(name));
    host.insert("instance", word(&format!("i-{name}")));
    host.insert("cpu_family", word("Graviton"));
    host.insert("physical_cores", Value::Integer(16_u64.into()));
    host.insert("jobs", Value::Integer(16_u64.into()));
    host.insert("clock", word("trusted"));
    host.insert("reference", Value::Bool(reference));
    let outcome = file(dir, &format!("outcome-{name}"), b"reference outcomes\n");
    host.insert("outcome", outcome);
    Value::Object(host)
}

/// `ref` is the one reference host, so [`admit_hosts`] admits both hosts.
pub(crate) fn hosts(dir: &Path) -> Vec<Value> {
    vec![host(dir, "ref", true), host(dir, "h1", false)]
}

fn admitted(hosts: &[Value]) -> Object {
    admit_hosts(hosts, &word("Graviton")).expect("the hosts are admitted")
}

fn plan() -> Vec<Position> {
    plan_of("idle")
}

fn plan_of(phase: &str) -> Vec<Position> {
    plan_for("request-weighted", phase)
}

fn plan_for(workload: &str, phase: &str) -> Vec<Position> {
    let document = filled();
    let cell = [workload, phase, "0"].map(Text::from);
    let q = members(
        members(&document)
            .get("qualification")
            .expect("a qualification"),
    );
    schedule(&Text::from("5"), [&cell[0], &cell[1], &cell[2]], counts(q)).expect("a UTF-8 key")
}

fn candidate_arm(plan: &[Position]) -> Vec<usize> {
    (0..plan.len())
        .filter(|&i| plan[i].arm == Arm::B && !plan[i].null)
        .collect()
}

/// Run `run-<i>` carries the SHA-256 of its own id, so no two runs carry one digest.
pub(crate) fn runs() -> Vec<Value> {
    (0..plan().len())
        .map(|i| {
            let id = format!("run-{i}");
            let mut run = Object::new();
            run.insert("id", word(&id));
            run.insert("samples_sha256", word(&python::hexdigest(id.as_bytes())));
            Value::Object(run)
        })
        .collect()
}

/// `cells` takes the place of the one cell [`CELL`] of `verdict`, whose runs are [`runs`] and
/// whose owner runs on `i-ref` and client on `client`. The members stand in the order the
/// recorded receipts hold them, which [`canonical`] of the receipt leaves out of its digest.
pub(crate) fn judged(verdict: &str, client: &str, handoff: bool, cells: Option<Object>) -> Value {
    let instance = |name: &str| {
        let mut role = Object::new();
        role.insert("instance", word(name));
        Value::Object(role)
    };
    let mut identity = Object::new();
    identity.insert("toolchain", word("t"));
    identity.insert("owner", instance("i-ref"));
    identity.insert("client", instance(client));
    let cells = cells.unwrap_or_else(|| {
        let mut cell = Object::new();
        cell.insert("verdict", word(verdict));
        cell.insert("reasons", Value::Array(vec![word("a cell reason")]));
        cell.insert("runs", Value::Array(runs()));
        cell.insert("identity", Value::Object(identity));
        let mut cells = Object::new();
        cells.insert(CELL, Value::Object(cell));
        cells
    });
    let mut receipt = Object::new();
    receipt.insert("verdict", word(verdict));
    receipt.insert("candidate", word(COMMIT));
    receipt.insert("seed", Value::Integer(5_u64.into()));
    receipt.insert("main", word(&"a".repeat(40)));
    receipt.insert("campaign", word("hit-gate-5"));
    receipt.insert("manifest_sha256", word(DIGEST));
    receipt.insert("open", Value::Array(vec![word("an open item")]));
    receipt.insert("reasons", Value::Array(vec![word("a gate reason")]));
    receipt.insert("cells", Value::Object(cells));
    if handoff {
        let mut handoff = Object::new();
        handoff.insert("obligation", word("o"));
        handoff.insert("reason", word("r"));
        receipt.insert("handoff", Value::Object(handoff));
    }
    Value::Object(receipt)
}

/// A recorded edit `[path, value]` sets `value` at `path` inside the qualification of the row's
/// `document`, or of the filled manifest where the row holds none, and the value `{"$drop": true}`
/// drops the member at `path`.
fn document_of(row: &Object) -> Value {
    let mut document = row.get("document").cloned().unwrap_or_else(filled);
    let mut dropped = Object::new();
    dropped.insert("$drop", Value::Bool(true));
    let dropped = Value::Object(dropped);
    let edits = items(at(row, "edits"))
        .iter()
        .map(|edit| {
            let [path, value] = items(edit) else {
                panic!("an edit of a path and a value, not {edit:?}");
            };
            assert!(!items(path).is_empty(), "an edit names a member");
            let mut within = vec![word("qualification")];
            within.extend(items(path).iter().cloned());
            let within = Value::Array(within);
            if *value == dropped {
                Value::Array(vec![word("drop"), within])
            } else {
                Value::Array(vec![word("set"), within, value.clone()])
            }
        })
        .collect();
    apply(&mut document, &Value::Array(edits));
    document
}

fn wrong_digest(dir: &Path, name: &str) -> Value {
    let mut reference = members(&file(dir, name, b"{}")).clone();
    reference.insert("sha256", word(&"0".repeat(64)));
    Value::Object(reference)
}

fn reference_of(row: &Object, dir: &Path) -> Option<Value> {
    match at(row, "reference") {
        Value::String(name) if *name == "none" => None,
        Value::String(name) if *name == "null" => Some(Value::Null),
        Value::String(name) if *name == "file" => Some(file(dir, "hit-gate.json", b"{}")),
        Value::String(name) if *name == "not json" => Some(file(dir, "not-json.json", b"{")),
        Value::String(name) if *name == "wrong digest" => {
            Some(wrong_digest(dir, "wrong-digest.json"))
        }
        Value::String(name) if *name == "wrong digest, unassigned name" => {
            Some(wrong_digest(dir, "wrong-\u{378}.json"))
        }
        reference => Some(reference.clone()),
    }
}

fn found(row: &Object) -> Result<(Value, Object), Refusal> {
    let scratch = Scratch::new("binding");
    found_under(row, &scratch.0)
}

/// `found_under` writes a file into `dir` for the `file`, `not json`, `wrong digest` and
/// `wrong digest, unassigned name` references. It judges the row under its `commit`, or under
/// [`COMMIT`] where it holds none. In each reason of the result it replaces the reference's path,
/// as [`Text::repr`] writes it, with the same rendering of that path under `{scratch}`, the
/// recorder's scratch-directory marker.
fn found_under(row: &Object, dir: &Path) -> Result<(Value, Object), Refusal> {
    let reference = reference_of(row, dir);
    let document = document_of(row);
    let receipt = at(row, "receipt");
    let commit = row.get("commit").cloned().unwrap_or_else(|| word(COMMIT));
    let (result, bound) = hit_gate_by(
        reference.as_ref(),
        &commit,
        members(at(row, "hosts")),
        &document,
        &Text::from(DIGEST),
        &IDS,
        &stand_in,
        &Text::from(JUDGE),
        &|_, _, _, _, _, _, _| Ok(receipt.clone()),
    )?;
    let path = match &reference {
        Some(Value::Object(named)) => named.get("path"),
        _ => None,
    };
    let Some(Value::String(path)) = path else {
        return Ok((result, bound));
    };
    let marked = path.replace(&Text::from_os(dir.as_os_str()), &Text::from("{scratch}"));
    let (written, marked) = (Text::from(path.repr()), Text::from(marked.repr()));
    let mut result = members(&result).clone();
    let reasons = items(at(&result, "reasons"))
        .iter()
        .map(|reason| Value::String(string(reason).replace(&written, &marked)))
        .collect();
    result.insert("reasons", Value::Array(reasons));
    Ok((Value::Object(result), bound))
}

const NOT_JSON: &str = "hit-gate campaign is not JSON: ";

const UNREADABLE: &str = " is unreadable: ";

/// The row whose reason names a file that cannot be opened.
const MISSING: &str = "missing file";

/// The reason of [`MISSING`] ends in the system's words, which differ between the recorder and
/// the library, so `up_to_the_system` keeps that reason through [`UNREADABLE`].
fn up_to_the_system(result: &Value) -> Value {
    let mut result = members(result).clone();
    let [reason] = items(at(&result, "reasons")) else {
        panic!("one reason, not {result:?}");
    };
    let reason = string(reason).to_string();
    let at = reason.find(UNREADABLE).expect("a reason of a failed read");
    let kept = word(&reason[..at + UNREADABLE.len()]);
    result.insert("reasons", Value::Array(vec![kept]));
    Value::Object(result)
}

fn compared(label: &Text, result: &Value) -> Value {
    if *label == MISSING {
        up_to_the_system(result)
    } else {
        result.clone()
    }
}

fn holds_recorded(row: &Object, found: &Result<(Value, Object), Refusal>) {
    let label = string(at(row, "label"));
    let outcome = members(at(row, "outcome"));
    if let Some(result) = outcome.get("result") {
        let bound = members(at(outcome, "bound")).clone();
        let found = found
            .as_ref()
            .map(|(result, bound)| (compared(label, result), bound.clone()));
        assert_eq!(found, Ok((compared(label, result), bound)), "{label}");
        return;
    }
    let refusal = found
        .as_ref()
        .expect_err(&format!("{label}: the call is refused"));
    match outcome.get("refused") {
        Some(sentence) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{label}: {refusal}");
            let sentence = string(sentence).to_string();
            if sentence.starts_with(NOT_JSON) {
                assert!(
                    refusal.to_string().starts_with(NOT_JSON),
                    "{label}: {refusal}"
                );
            } else {
                assert_eq!(refusal.to_string(), sentence, "{label}");
            }
        }
        None => {
            assert!(
                matches!(outcome.get("raises"), Some(Value::String(_))),
                "{label}: an outcome of a result, a refusal or an exception's class, not {outcome:?}"
            );
            assert_eq!(refusal.kind(), Kind::Fault, "{label}: {refusal}");
        }
    }
}

fn outcome(label: &str) -> (Value, Object) {
    let row = row(label);
    let found = found(row);
    holds_recorded(row, &found);
    found.unwrap_or_else(|refusal| panic!("{label}: {refusal}"))
}

fn refusal(label: &str) -> Refusal {
    let row = row(label);
    let found = found(row);
    holds_recorded(row, &found);
    found.expect_err(label)
}

fn reasons(result: &Value) -> Vec<String> {
    items(at(members(result), "reasons"))
        .iter()
        .map(|reason| string(reason).to_string())
        .collect()
}

fn verdict(result: &Value) -> String {
    string(at(members(result), "verdict")).to_string()
}

fn clients(bound: &Object) -> BTreeSet<String> {
    bound
        .iter()
        .map(|(_, entry)| string(at(members(entry), "client")).to_string())
        .collect()
}

fn digests(bound: &Object) -> BTreeSet<String> {
    bound.iter().map(|(digest, _)| digest.to_string()).collect()
}

/// The rows where the binding returns a fault and the recorder met a result or a refusal.
const STATED: [&str; 11] = [
    "digest a number",
    "host instance a number",
    "share non-ASCII digit",
    "null seed",
    "text seed",
    "boolean seed",
    "role cases a text",
    "count past u32",
    "negative count",
    "boolean count",
    "no repeats, zero blocks",
];

/// The rows whose interface names a role `toolchain` or `dependencies`: the binding refuses the
/// name and the recorder met a result.
const REFUSED_BY_NAME: [&str; 2] = [
    "client role named toolchain",
    "client role named dependencies",
];

fn holds_stated_refusal(row: &Object, found: &Result<(Value, Object), Refusal>) {
    let label = string(at(row, "label"));
    let stated = string(at(members(at(row, "stated")), "refused"));
    let refusal = found
        .as_ref()
        .expect_err(&format!("{label}: the call is refused"));
    assert_eq!(refusal.kind(), Kind::Refused, "{label}: {refusal}");
    assert_eq!(refusal.sentence(), stated, "{label}");
}

fn built(label: &str, receipt: &Value, hosts: &Object) {
    let row = row(label);
    assert_eq!(receipt, at(row, "receipt"), "{label}: the receipt");
    assert_eq!(hosts, members(at(row, "hosts")), "{label}: the hosts");
}

fn with_clock(hosts: &mut [Value], at: usize, clock: &str) {
    let Value::Object(host) = &mut hosts[at] else {
        panic!("a host object");
    };
    host.insert("clock", word(clock));
}

fn with_jobs(hosts: &mut [Value], at: usize) {
    let Value::Object(host) = &mut hosts[at] else {
        panic!("a host object");
    };
    host.insert("jobs", Value::Integer(17_u64.into()));
}

fn only_cell(receipt: &Value) -> Object {
    members(at(members(receipt), "cells")).clone()
}

fn cell_mut<'c>(cells: &'c mut Object, key: &str) -> &'c mut Object {
    match cells.get_mut(key) {
        Some(Value::Object(cell)) => cell,
        other => panic!("the cell {key}, not {other:?}"),
    }
}

#[test]
fn only_non_null_candidate_arm_runs_of_a_decided_cell_bind() {
    let scratch = Scratch::new("binding-hosts");
    let hosts = admitted(&hosts(&scratch.0));
    built("2057 fail", &judged("fail", "i-h1", false, None), &hosts);
    let (result, bound) = outcome("2057 fail");
    let plan = plan();
    let runs = runs();
    let expected: BTreeSet<String> = candidate_arm(&plan)
        .into_iter()
        .map(|i| string(at(members(&runs[i]), "samples_sha256")).to_string())
        .collect();
    assert_eq!(digests(&bound), expected);
    assert_eq!(expected.len(), 4);
    assert_eq!(clients(&bound), BTreeSet::from(["i-h1".to_string()]));
    assert_eq!(
        (verdict(&result), reasons(&result)),
        ("fail".into(), vec![])
    );
    let receipt = judged("inconclusive", "i-h1", false, None);
    built("2057 inconclusive", &receipt, &hosts);
    let (_, bound) = outcome("2057 inconclusive");
    assert!(bound.is_empty(), "{bound:?}");
}

#[test]
fn h_reads_inconclusive_when_its_runs_ran_on_unadmitted_or_untrusted_hosts() {
    let scratch = Scratch::new("binding-hosts");
    let mut written = hosts(&scratch.0);
    let receipt = judged("fail", "i-stranger", false, None);
    built("2068 stranger client", &receipt, &admitted(&written));
    let (result, _) = outcome("2068 stranger client");
    assert_eq!(verdict(&result), "inconclusive");
    assert!(reasons(&result).contains(&format!(
        "hit-gate cell {CELL} role client ran on instance i-stranger, which no admitted campaign \
         host names"
    )));
    with_clock(&mut written, 1, "untrusted");
    let receipt = judged("fail", "i-h1", true, None);
    built("2068 untrusted handoff", &receipt, &admitted(&written));
    let (result, _) = outcome("2068 untrusted handoff");
    assert_eq!(verdict(&result), "handoff");
    assert!(reasons(&result).contains(&format!(
        "hit-gate cell {CELL}'s client host h1 has an untrusted clock"
    )));
}

#[test]
fn a_gate_cell_with_a_role_on_an_unadmitted_host_binds_no_cell() {
    let scratch = Scratch::new("binding-hosts");
    let mut written = hosts(&scratch.0);
    let mut cells = only_cell(&judged("fail", "i-h1", false, None));
    let mut owner = Object::new();
    owner.insert("instance", word("i-stranger"));
    let identity = cell_mut(&mut cells, CELL)
        .get_mut("identity")
        .expect("an identity");
    let Value::Object(identity) = identity else {
        panic!("an identity object");
    };
    identity.insert("owner", Value::Object(owner));
    let receipt = judged("fail", "i-h1", false, Some(cells));
    built("2078 owner stranger", &receipt, &admitted(&written));
    let (result, bound) = outcome("2078 owner stranger");
    assert!(bound.is_empty(), "{bound:?}");
    assert_eq!(
        (verdict(&result), reasons(&result)),
        (
            "inconclusive".into(),
            vec![format!(
                "hit-gate cell {CELL} role owner ran on instance i-stranger, which no admitted \
                 campaign host names"
            )]
        )
    );
    with_clock(&mut written, 1, "untrusted");
    let receipt = judged("fail", "i-h1", false, None);
    built("2078 untrusted", &receipt, &admitted(&written));
    let (result, bound) = outcome("2078 untrusted");
    assert_eq!(bound.len(), 4);
    assert_eq!(
        reasons(&result),
        vec![format!(
            "hit-gate cell {CELL}'s client host h1 has an untrusted clock"
        )]
    );
}

const OTHER: &str = "request-weighted/publish/0";

fn digest_of(run: &Value) -> Text {
    string(at(members(run), "samples_sha256")).clone()
}

fn publish(at: usize, shared: &Text) -> Value {
    let runs = (0..plan_of("publish").len())
        .map(|i| {
            let id = format!("publish-{i}");
            let digest = if i == at {
                shared.clone()
            } else {
                Text::from(python::hexdigest(id.as_bytes()))
            };
            let mut run = Object::new();
            run.insert("id", word(&id));
            run.insert("samples_sha256", Value::String(digest));
            Value::Object(run)
        })
        .collect();
    Value::Array(runs)
}

fn with_other(runs: Value, verdict: Option<&str>) -> Object {
    let mut cells = only_cell(&judged("fail", "i-h1", false, None));
    let mut other = cell_mut(&mut cells, CELL).clone();
    if let Some(verdict) = verdict {
        other.insert("verdict", word(verdict));
    }
    other.insert("runs", runs);
    cells.insert(OTHER, Value::Object(other));
    cells
}

fn reversed(cells: &Object) -> Object {
    let mut members: Vec<&(Text, Value)> = cells.iter().collect();
    members.reverse();
    let mut reversed = Object::new();
    for (key, cell) in members {
        reversed.insert(key.clone(), cell.clone());
    }
    reversed
}

fn shared_reason(first: usize, other: &str, shared: &Text) -> String {
    format!(
        "hit-gate runs {CELL} run-{first} and {OTHER} {other} carry the same samples {shared}, so \
         those samples bind no cell"
    )
}

#[test]
fn a_samples_digest_two_candidate_arm_runs_carry_binds_no_cell() {
    let scratch = Scratch::new("binding-hosts");
    let hosts = admitted(&hosts(&scratch.0));
    let first = candidate_arm(&plan())[0];
    let second = candidate_arm(&plan_of("publish"))[0];
    let shared = digest_of(&runs()[first]);
    let cells = with_other(publish(second, &shared), None);
    let named = shared_reason(first, &format!("publish-{second}"), &shared);
    for (label, cells) in [
        ("2090 in order", cells.clone()),
        ("2090 reversed", reversed(&cells)),
    ] {
        built(label, &judged("fail", "i-h1", false, Some(cells)), &hosts);
        let (result, bound) = outcome(label);
        assert!(!digests(&bound).contains(&shared.to_string()), "{label}");
        assert_eq!(bound.len(), 6, "{label}");
        assert_eq!(
            (verdict(&result), reasons(&result)),
            ("inconclusive".into(), vec![named.clone()]),
            "{label}"
        );
    }
}

#[test]
fn a_candidate_arm_digest_any_other_gate_run_carries_binds_no_cell() {
    let scratch = Scratch::new("binding-hosts");
    let hosts = admitted(&hosts(&scratch.0));
    let first = candidate_arm(&plan())[0];
    let shared = digest_of(&runs()[first]);
    let other = plan_of("publish");
    let main = (0..other.len())
        .find(|&i| other[i].arm == Arm::A && !other[i].null)
        .expect("a main-arm run");
    let null = (0..other.len())
        .find(|&i| other[i].null)
        .expect("a null-block run");
    for (label, at, other_verdict) in [
        ("2108 main-arm", main, "fail"),
        ("2108 null-block", null, "fail"),
        ("2108 undecided", main, "inconclusive"),
    ] {
        let cells = with_other(publish(at, &shared), Some(other_verdict));
        built(label, &judged("fail", "i-h1", false, Some(cells)), &hosts);
        let (result, bound) = outcome(label);
        assert!(!digests(&bound).contains(&shared.to_string()), "{label}");
        assert_eq!(
            (verdict(&result), reasons(&result)),
            (
                "inconclusive".into(),
                vec![shared_reason(first, &format!("publish-{at}"), &shared)]
            ),
            "{label}"
        );
    }
}

#[test]
fn a_decided_cell_needs_its_runs_and_its_schedules_run_count() {
    let scratch = Scratch::new("binding-hosts");
    let hosts = admitted(&hosts(&scratch.0));
    let mut bare = Object::new();
    bare.insert("verdict", word("fail"));
    bare.insert("reasons", Value::Array(Vec::new()));
    bare.insert("runs", Value::Array(Vec::new()));
    bare.insert("identity", Value::Object(Object::new()));
    let mut cells = Object::new();
    cells.insert(CELL, Value::Object(bare));
    built(
        "2153 bare fail",
        &judged("fail", "i-h1", false, Some(cells)),
        &hosts,
    );
    let refused = refusal("2153 bare fail");
    assert!(
        refused
            .to_string()
            .contains("reads fail with no admitted runs"),
        "{refused}"
    );
    let mut cells = only_cell(&judged("fail", "i-h1", false, None));
    match cell_mut(&mut cells, CELL).get_mut("runs") {
        Some(Value::Array(runs)) => runs.pop(),
        other => panic!("the runs, not {other:?}"),
    };
    built(
        "2153 fifteen runs",
        &judged("fail", "i-h1", false, Some(cells)),
        &hosts,
    );
    let refused = refusal("2153 fifteen runs");
    assert!(
        refused
            .to_string()
            .contains("admitted 15 runs, not its schedule's 16"),
        "{refused}"
    );
}

#[test]
fn a_declared_host_that_failed_admission_cannot_carry_hs_runs() {
    let scratch = Scratch::new("binding-hosts");
    let mut written = hosts(&scratch.0);
    let receipt = judged("fail", "i-h1", false, None);
    with_jobs(&mut written, 1);
    built("2161 client jobs", &receipt, &admitted(&written));
    let (result, _) = outcome("2161 client jobs");
    assert_eq!(verdict(&result), "inconclusive");
    assert!(reasons(&result).contains(&format!(
        "hit-gate cell {CELL} role client ran on instance i-h1, which no admitted campaign host \
         names"
    )));
    with_jobs(&mut written, 0);
    built("2161 both jobs", &receipt, &admitted(&written));
    let (result, _) = outcome("2161 both jobs");
    assert!(reasons(&result).contains(&format!(
        "hit-gate cell {CELL} role owner ran on instance i-ref, which no admitted campaign host \
         names"
    )));
}

#[test]
fn a_hit_gate_campaign_of_another_candidate_binds_nothing_and_decides_nothing() {
    for verdict in ["pass", "fail"] {
        let label = format!("2011 {verdict}");
        let mut run = Object::new();
        run.insert("id", word("r"));
        run.insert("samples_sha256", word(&"a".repeat(64)));
        let mut cell = Object::new();
        cell.insert("verdict", word(verdict));
        cell.insert("reasons", Value::Array(Vec::new()));
        cell.insert("runs", Value::Array(vec![Value::Object(run)]));
        cell.insert("identity", Value::Object(Object::new()));
        let mut cells = Object::new();
        cells.insert(CELL, Value::Object(cell));
        let mut receipt = Object::new();
        receipt.insert("verdict", word(verdict));
        receipt.insert("candidate", word(&"b".repeat(40)));
        receipt.insert("seed", Value::Integer(1_u64.into()));
        receipt.insert("reasons", Value::Array(Vec::new()));
        receipt.insert("open", Value::Array(Vec::new()));
        receipt.insert("cells", Value::Object(cells));
        built(&label, &Value::Object(receipt), &Object::new());
        let (result, bound) = outcome(&label);
        assert_eq!(
            (verdict_and_reasons(&result), bound),
            (
                (
                    "inconclusive".into(),
                    vec!["the hit gate judged another candidate than the commit".into()]
                ),
                Object::new()
            ),
            "{label}"
        );
        let gate = members(at(members(&result), "gate"));
        for name in ["manifest_sha256", "judge_sha256", "campaign", "main"] {
            assert_eq!(at(gate, name), &Value::Null, "{label}: {name}");
        }
    }
}

fn verdict_and_reasons(result: &Value) -> (String, Vec<String>) {
    (verdict(result), reasons(result))
}

fn gate_campaign() -> (Arranged, Value, Value, Object) {
    gate_campaign_of(Arranged::new())
}

fn gate_campaign_of(arranged: Arranged) -> (Arranged, Value, Value, Object) {
    let campaign = campaign_with(&arranged, 800, None, None);
    let data = json::line(&campaign);
    let reference = file(arranged.dir(), "campaign.json", data.as_bytes());
    let scratch = Scratch::new("binding-hosts");
    let owner = host(&scratch.0, "owner", true);
    let client = host(&scratch.0, "client", false);
    let hosts = admitted(&[owner, client]);
    (arranged, campaign, reference, hosts)
}

#[test]
fn the_real_judges_receipt_binds_exactly_its_candidate_arm_runs() {
    let (arranged, campaign, reference, hosts) = gate_campaign();
    let mut opens = Opens::own(arranged.dir());
    let (result, bound) = hit_gate(
        Some(&reference),
        &word(CANDIDATE),
        &hosts,
        &arranged.document,
        &Text::from(DIGEST),
        &IDS,
        &stand_in,
        &Text::from(JUDGE),
    )
    .unwrap_or_else(|refusal| panic!("the binding takes the receipt: {refusal}"));
    assert_eq!(opens.counted().get("campaign.json"), Some(&1));
    let positions = positions(&arranged);
    let runs = items(at(members(&campaign), "runs"));
    assert_eq!(positions.len(), runs.len());
    let mut expected = BTreeSet::new();
    for (position, run) in positions.iter().zip(runs) {
        if position.arm == Arm::B && !position.null {
            let receipts = items(at(members(run), "receipts"));
            let path = string(&receipts[1]).to_string();
            let client = json::parse(&fs::read_to_string(&path).expect("the receipt reads"))
                .expect("the receipt is JSON");
            let hardware = members(at(members(&client), "hardware"));
            let case = members(&items(at(hardware, "cases"))[0]);
            let samples = string(at(members(at(case, "inputs")), "KESTRIKE_HIT_SAMPLES"));
            let bytes = fs::read(samples.to_string()).expect("the samples read");
            let digest = python::hexdigest(&bytes);
            let coordinates = [
                position.block,
                u64::from(position.slot),
                u64::from(position.repeat),
            ];
            let mut entry = Object::new();
            entry.insert("run", word(&episode(&arranged, CAMPAIGN, coordinates)));
            entry.insert("workload", word("request-weighted"));
            entry.insert("phase", word("idle"));
            entry.insert("client", word("i-client"));
            let found = bound
                .get(&digest)
                .unwrap_or_else(|| panic!("{digest} is bound"));
            assert_eq!(found, &Value::Object(entry), "{digest}");
            expected.insert(digest);
        }
    }
    let gate = members(at(members(&result), "gate"));
    assert_eq!(at(gate, "judge_sha256"), &word(JUDGE));
    assert_eq!(at(gate, "manifest_sha256"), &word(DIGEST));
    assert_eq!(at(gate, "candidate"), &word(CANDIDATE));
    let cells = members(at(gate, "cells"));
    assert_eq!(verdict(at(cells, CELL)), "fail");
    assert_eq!(digests(&bound), expected);
    let counts = counts(members(arranged.q()));
    assert_eq!(
        expected.len(),
        2 * counts.blocks as usize * counts.repeats as usize
    );
    assert_eq!(clients(&bound), BTreeSet::from(["i-client".to_string()]));
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
}

fn each_row_holds(found: impl Fn(&Object) -> Result<(Value, Object), Refusal>) {
    let mut held = 0;
    for row in section("cases").iter().map(members) {
        let label = string(at(row, "label")).to_string();
        if label == QUOTED {
            holds_unescaped(row, &found(row));
            held += 1;
        } else if REFUSED_BY_NAME.contains(&label.as_str()) {
            holds_stated_refusal(row, &found(row));
            held += 1;
        } else if !STATED.contains(&label.as_str()) {
            holds_recorded(row, &found(row));
            held += 1;
        }
    }
    assert_eq!(held + STATED.len(), section("cases").len());
}

#[test]
fn each_recorded_row_gives_its_recorded_outcome() {
    each_row_holds(found);
}

/// A JSON line writes `\u{e9}` as an escape and a reason's path holds it as itself, so the
/// directory's text stands in the reason and not in the result's JSON line.
#[test]
fn each_recorded_row_gives_its_recorded_outcome_under_a_directory_named_outside_ascii() {
    let scratch = Scratch::new("r\u{e9}plique");
    let named = Text::from_os(scratch.0.as_os_str());
    let line = Text::from(json::line(&Value::String(named.clone())));
    assert!(!line.contains(&named), "{line}");
    each_row_holds(|row| found_under(row, &scratch.0));
}

/// [`Text::repr`] writes the backslash of the first directory twice, and writes a path under the
/// second directory between double quotes.
#[test]
fn each_recorded_row_gives_its_recorded_outcome_under_a_directory_a_reason_escapes_or_requotes() {
    let slashed = Scratch::new("back\\slash");
    let named = Text::from_os(slashed.0.as_os_str());
    assert!(!Text::from(named.repr()).contains(&named), "{named}");
    each_row_holds(|row| found_under(row, &slashed.0));
    let quoted = Scratch::new("it's");
    let named = Text::from_os(quoted.0.as_os_str());
    assert!(named.repr().starts_with('"'), "{named}");
    each_row_holds(|row| found_under(row, &quoted.0));
}

#[test]
fn each_stated_difference_is_a_fault_where_the_recorder_met_no_exception() {
    for label in STATED {
        let row = row(label);
        let outcome = members(at(row, "outcome"));
        assert!(outcome.get("raises").is_none(), "{label}: {outcome:?}");
        let refusal = found(row).expect_err(label);
        assert_eq!(refusal.kind(), Kind::Fault, "{label}: {refusal}");
    }
}

#[test]
fn each_recorded_demotion_gives_its_recorded_outcome() {
    let mut faults = 0;
    for row in section("demote").iter().map(members) {
        let label = string(at(row, "label"));
        let reasons: Vec<Text> = items(at(row, "reasons"))
            .iter()
            .map(string)
            .cloned()
            .collect();
        let found = demote(at(row, "result"), &reasons);
        match members(at(row, "outcome")).get("result") {
            Some(result) => assert_eq!(found.as_ref(), Ok(result), "{label}"),
            None => {
                let fault = found.expect_err(&label.to_string());
                assert_eq!(fault.kind(), Kind::Fault, "{label}: {fault}");
                let (_, sentence) = DEMOTE_FAULTS
                    .iter()
                    .find(|(named, _)| label == named)
                    .unwrap_or_else(|| panic!("{label} names its fault"));
                assert_eq!(fault.to_string(), *sentence, "{label}");
                faults += 1;
            }
        }
    }
    assert_eq!(faults, DEMOTE_FAULTS.len());
}

const DEMOTE_FAULTS: [(&str, &str); 3] = [
    ("not object", "the result is not an object"),
    ("no reasons", "the result holds no reasons"),
    ("number reasons", "the result's reasons are not iterable"),
];

fn reasons_of(label: &str) -> Vec<String> {
    reasons(&outcome(label).0)
}

/// The taken row of each pair differs from its reason's row in the one input that reason reads,
/// so the reason's absence there shows that input decides it.
#[test]
fn each_reason_of_the_binding_fires_alone_beside_a_taken_row() {
    for (label, taken, input) in [
        ("no reference", "2057 fail", "the reference"),
        ("null reference", "2057 fail", "the reference"),
        ("unnamed reference", "2057 fail", "the reference's sha256"),
        ("another candidate", "2057 fail", "the receipt's candidate"),
        ("candidate absent", "2057 fail", "the receipt's candidate"),
        ("2078 owner stranger", "2057 fail", "the owner's instance"),
        ("2068 stranger client", "2057 fail", "the client's instance"),
        ("instance a number", "2057 fail", "the owner's instance"),
        ("2161 client jobs", "2057 fail", "the client host's jobs"),
        (
            "undecided stranger",
            "2057 inconclusive",
            "the client's instance",
        ),
        (
            "2078 untrusted",
            "owner untrusted",
            "the host whose clock is untrusted",
        ),
        ("clock null", "2057 fail", "the client host's clock"),
        (
            "2090 in order",
            "other cell fresh",
            "the other cell's digest",
        ),
        (
            "twice one bound",
            "twice unbound",
            "the arm of the second carrier",
        ),
    ] {
        assert_eq!(reasons_of(label).len(), 1, "{label}: {input}");
        assert_eq!(reasons_of(taken), Vec::<String>::new(), "{taken}: {input}");
    }
    assert_eq!(
        reasons_of("no reference"),
        ["the campaign names no hit-gate campaign"]
    );
    assert_eq!(
        reasons_of("unnamed reference"),
        ["hit-gate campaign names no path and SHA-256"]
    );
}

#[test]
fn each_refusal_of_the_binding_fires_alone_beside_a_taken_row() {
    for (label, taken) in [
        ("2153 bare fail", "undecided no runs"),
        ("decided runs absent", "2057 fail"),
        ("2153 fifteen runs", "2057 fail"),
    ] {
        assert_eq!(refusal(label).kind(), Kind::Refused, "{label}");
        assert_eq!(reasons_of(taken), Vec::<String>::new(), "{taken}");
    }
}

const FAULTS: [(&str, &str); 56] = [
    (
        "unreadable reference",
        "hit-gate campaign '/proc/self/mem' cannot be read: ",
    ),
    (
        "receipt not object",
        "the hit gate's receipt is not an object",
    ),
    ("no verdict", "the hit gate's receipt holds no verdict"),
    ("no cells", "the hit gate's receipt holds no cells"),
    (
        "cells a list",
        "the hit gate's receipt's cells is not an object",
    ),
    (
        "cell not object",
        "hit-gate cell request-weighted/idle/0 is not an object",
    ),
    (
        "cell no verdict",
        "hit-gate cell request-weighted/idle/0 holds no verdict",
    ),
    (
        "cell no reasons",
        "hit-gate cell request-weighted/idle/0 holds no reasons",
    ),
    (
        "cell no identity",
        "hit-gate cell request-weighted/idle/0 holds no identity",
    ),
    (
        "runs a text",
        "the runs of hit-gate cell request-weighted/idle/0 are not a list",
    ),
    (
        "run not object",
        "a run of hit-gate cell request-weighted/idle/0 is not an object",
    ),
    (
        "run no samples_sha256",
        "a run of hit-gate cell request-weighted/idle/0 holds no samples_sha256",
    ),
    (
        "run no id",
        "a run of hit-gate cell request-weighted/idle/0 holds no id",
    ),
    (
        "digest a list",
        "a run of hit-gate cell request-weighted/idle/0 holds a samples_sha256 that is no text",
    ),
    (
        "digest a number",
        "a run of hit-gate cell request-weighted/idle/0 holds a samples_sha256 that is no text",
    ),
    (
        "identity not object",
        "the identity of hit-gate cell request-weighted/idle/0 is not an object",
    ),
    (
        "role not object",
        "role owner of hit-gate cell request-weighted/idle/0 is not an object",
    ),
    (
        "role no instance",
        "role owner of hit-gate cell request-weighted/idle/0 holds no instance",
    ),
    (
        "instance a list",
        "role owner of hit-gate cell request-weighted/idle/0 names an instance that is no key",
    ),
    (
        "client identity absent",
        "hit-gate cell request-weighted/idle/0 holds no instance of its client role client",
    ),
    ("host not object", "host ref is not an object"),
    ("host no instance", "host ref holds no instance"),
    ("host instance a number", "host ref's instance is no text"),
    ("host no admitted", "host ref holds no admitted"),
    ("host no clock", "host h1 holds no clock"),
    (
        "key one slash",
        "hit-gate cell request-weighted/idle holds fewer than two / in its key",
    ),
    (
        "share not integer",
        "the share of hit-gate cell request-weighted/idle/x is no integer",
    ),
    (
        "share non-ASCII digit",
        "the share of hit-gate cell request-weighted/idle/\u{660} is no integer",
    ),
    (
        "key lone surrogate",
        "hit-gate cell request-weighted/idle\\ud800/0 holds a lone surrogate",
    ),
    ("no seed", "the hit gate's receipt holds no seed"),
    (
        "null seed",
        "the hit gate's receipt holds a seed that is no integer",
    ),
    (
        "text seed",
        "the hit gate's receipt holds a seed that is no integer",
    ),
    (
        "boolean seed",
        "the hit gate's receipt holds a seed that is no integer",
    ),
    (
        "no client role",
        "no role of the qualification's interface holds its cell",
    ),
    (
        "role cases a text",
        "the cases of role owner are not a list",
    ),
    ("roles not object", "the interface's roles is not an object"),
    ("no protocol", "the qualification holds no protocol"),
    (
        "null count",
        "the qualification's protocol's null_blocks is no integer from 0 to 4294967295",
    ),
    (
        "no repeats",
        "the qualification's protocol holds no repeats",
    ),
    (
        "count past u32",
        "the qualification's protocol's repeats is no integer from 0 to 4294967295",
    ),
    (
        "negative count",
        "the qualification's protocol's null_blocks is no integer from 0 to 4294967295",
    ),
    (
        "boolean count",
        "the qualification's protocol's repeats is no integer from 0 to 4294967295",
    ),
    ("no cell", "the qualification holds no cell"),
    ("no interface", "the qualification holds no interface"),
    (
        "interface a list",
        "the qualification's interface is not an object",
    ),
    ("no roles", "the qualification's interface holds no roles"),
    (
        "protocol a list",
        "the qualification's protocol is not an object",
    ),
    (
        "no null_blocks",
        "the qualification's protocol holds no null_blocks",
    ),
    ("no blocks", "the qualification's protocol holds no blocks"),
    (
        "blocks a text",
        "the qualification's protocol's blocks is no integer from 0 to 4294967295",
    ),
    (
        "no repeats, zero blocks",
        "the qualification's protocol holds no repeats",
    ),
    ("manifest not object", "the manifest is not an object"),
    ("no qualification", "the manifest holds no qualification"),
    (
        "qualification not object",
        "the qualification is not an object",
    ),
    (
        "decided no runs, later cell no reasons",
        "hit-gate cell request-weighted/publish/0 holds no reasons",
    ),
    (
        "protocol holds $drop false",
        "the qualification's protocol holds no null_blocks",
    ),
];

/// A fault's sentence names the member it reads, so each row faults at the edit it carries and
/// at no earlier read; the first row's sentence ends in the system's reason.
#[test]
fn each_fault_of_the_binding_names_the_member_its_row_edits() {
    for (label, sentence) in FAULTS {
        let refusal = found(row(label)).expect_err(label);
        assert_eq!(refusal.kind(), Kind::Fault, "{label}: {refusal}");
        if label == "unreadable reference" {
            assert!(
                refusal.to_string().starts_with(sentence),
                "{label}: {refusal}"
            );
        } else {
            assert_eq!(refusal.to_string(), sentence, "{label}");
        }
    }
    let rows = section("cases").iter().map(members);
    let raising: Vec<&str> = rows
        .filter(|row| members(at(row, "outcome")).get("raises").is_some())
        .map(|row| string(at(row, "label")).to_str().expect("a UTF-8 label"))
        .collect();
    for label in raising {
        assert!(FAULTS.iter().any(|(named, _)| *named == label), "{label}");
    }
}

#[test]
fn a_campaign_file_that_is_no_json_is_refused_under_its_name() {
    let refused = refusal("not json");
    assert!(refused.to_string().starts_with(NOT_JSON), "{refused}");
}

#[test]
fn a_handoff_receipt_with_no_reason_keeps_its_verdict() {
    let (result, bound) = outcome("handoff no reason");
    assert_eq!(verdict_and_reasons(&result), ("pass".into(), vec![]));
    assert!(members(&result).get("handoff").is_some());
    assert_eq!(bound.len(), 4);
    assert_eq!(verdict(&outcome("2068 untrusted handoff").0), "handoff");
}

#[test]
fn an_undecided_cell_with_no_runs_is_passed_over() {
    let (result, bound) = outcome("undecided no runs");
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
    assert!(bound.is_empty(), "{bound:?}");
    assert_eq!(refusal("2153 bare fail").kind(), Kind::Refused);
}

#[test]
fn a_toolchain_or_dependencies_role_on_an_unknown_instance_is_passed_over() {
    let (result, bound) = outcome("toolchain stranger");
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
    assert_eq!(bound.len(), 4);
    assert_eq!(reasons_of("2078 owner stranger").len(), 1);
}

#[test]
fn a_share_written_with_spaces_reads_as_its_integer() {
    let (_, spaced) = outcome("spaced share");
    let (_, plain) = outcome("2057 fail");
    assert_eq!(digests(&spaced), digests(&plain));
    for (_, entry) in spaced.iter() {
        let entry = members(entry);
        assert_eq!(
            string(at(entry, "workload")).to_string(),
            "request-weighted"
        );
        assert_eq!(string(at(entry, "phase")).to_string(), "idle");
    }
}

#[test]
fn three_runs_of_one_digest_are_named_in_code_point_order() {
    let [reason] = &reasons_of("three carriers")[..] else {
        panic!("one reason");
    };
    let names = format!("{CELL} run-10 and {CELL} run-8 and {CELL} run-9");
    assert!(
        reason.starts_with(&format!("hit-gate runs {names} carry")),
        "{reason}"
    );
    assert_eq!(outcome("three carriers").1.len(), 2);
}

#[test]
fn a_digest_carried_twice_that_no_run_binds_gives_no_reason() {
    let (result, bound) = outcome("twice unbound");
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
    assert_eq!(bound.len(), 4);
    let (result, bound) = outcome("twice one bound");
    assert_eq!(reasons(&result).len(), 1);
    assert_eq!(bound.len(), 3);
}

#[test]
fn the_judgment_takes_the_parsed_campaign_and_the_digest_of_its_bytes() {
    let scratch = Scratch::new("binding-hosts");
    let hosts = admitted(&hosts(&scratch.0));
    let data = b"{\"campaign\": \"c\", \"runs\": []}\n";
    let reference = file(&scratch.0, "hit-gate.json", data);
    let receipt = judged("fail", "i-h1", false, None);
    let seen = std::cell::RefCell::new(Vec::new());
    let judge = |document: &Value,
                 digest: &Text,
                 ids: &ObligationIds,
                 campaign: &Value,
                 _: &Lane<'_>,
                 campaign_sha256: Option<&Text>,
                 judge_sha256: &Text| {
        assert!(
            std::ptr::eq(ids, &*IDS),
            "the judgment takes the caller's ids"
        );
        seen.borrow_mut().push((
            document.clone(),
            digest.clone(),
            campaign.clone(),
            campaign_sha256.cloned(),
            judge_sha256.clone(),
        ));
        Ok(receipt.clone())
    };
    let document = filled();
    let (result, _) = hit_gate_by(
        Some(&reference),
        &word(COMMIT),
        &hosts,
        &document,
        &Text::from(DIGEST),
        &IDS,
        &stand_in,
        &Text::from(JUDGE),
        &judge,
    )
    .expect("the binding takes the receipt");
    let campaign = json::parse(std::str::from_utf8(data).expect("UTF-8")).expect("JSON");
    let sha256 = Text::from(python::hexdigest(data));
    assert_eq!(
        seen.into_inner(),
        vec![(
            document,
            Text::from(DIGEST),
            campaign,
            Some(sha256),
            Text::from(JUDGE)
        )]
    );
    let digest = at(members(&result), "receipt_sha256");
    assert_eq!(digest, &word(&canonical(&receipt)));
}

fn admission_reason(cell: &str, role: &str, instance: &str) -> String {
    format!(
        "hit-gate cell {cell} role {role} ran on instance {instance}, which no admitted campaign \
         host names"
    )
}

#[test]
fn a_client_host_unadmitted_and_untrusted_gives_the_admission_reason_alone() {
    let (result, bound) = outcome("client unadmitted untrusted");
    assert_eq!(reasons(&result), [admission_reason(CELL, "client", "i-h1")]);
    assert!(bound.is_empty(), "{bound:?}");
    assert_eq!(
        reasons_of("2078 untrusted"),
        [format!(
            "hit-gate cell {CELL}'s client host h1 has an untrusted clock"
        )]
    );
}

#[test]
fn the_last_host_of_an_instance_decides_its_admission_and_clock() {
    let (result, bound) = outcome("one instance, last unadmitted");
    assert_eq!(reasons(&result), [admission_reason(CELL, "client", "i-h1")]);
    assert!(bound.is_empty(), "{bound:?}");
    let (result, bound) = outcome("one instance, last untrusted");
    assert_eq!(
        reasons(&result),
        [format!(
            "hit-gate cell {CELL}'s client host h0 has an untrusted clock"
        )]
    );
    assert_eq!(bound.len(), 4);
}

#[test]
fn the_first_role_whose_cases_hold_the_cell_is_the_client() {
    let (result, bound) = outcome("owner holds the cell");
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
    assert_eq!(clients(&bound), BTreeSet::from(["i-ref".to_string()]));
    let (result, bound) = outcome("owner holds the cell behind another case");
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
    assert_eq!(clients(&bound), BTreeSet::from(["i-ref".to_string()]));
    assert_eq!(
        clients(&outcome("2057 fail").1),
        BTreeSet::from(["i-h1".to_string()])
    );
}

#[test]
fn a_key_of_more_than_two_slashes_splits_at_its_last_two() {
    let (_, bound) = outcome("three slashes");
    assert_eq!(bound.len(), 4);
    for (_, entry) in bound.iter() {
        let entry = members(entry);
        assert_eq!(
            string(at(entry, "workload")).to_string(),
            "request-weighted/x"
        );
        assert_eq!(string(at(entry, "phase")).to_string(), "idle");
    }
}

#[test]
fn shared_digests_follow_the_host_reasons_in_first_seen_order() {
    let found = reasons_of("two shared in first-seen order");
    let [host, first, second] = &found[..] else {
        panic!("three reasons, not {found:?}");
    };
    assert_eq!(*host, admission_reason(OTHER, "owner", "i-stranger"));
    let digest = |reason: &str| reason.split("same samples ").nth(1).map(str::to_owned);
    assert!(digest(first) > digest(second), "{first} / {second}");
}

#[test]
fn a_shared_digest_of_an_unadmitted_cell_unbinds_another_cells_run() {
    let (result, bound) = outcome("unadmitted other shares");
    let (admitted_result, admitted_bound) = outcome("2090 in order");
    let shared = reasons(&admitted_result);
    assert_eq!(
        reasons(&result),
        [
            admission_reason(OTHER, "owner", "i-stranger"),
            shared[0].clone()
        ]
    );
    assert_eq!((bound.len(), admitted_bound.len()), (3, 6));
}

fn filled_by(
    reference: &Value,
    hosts: &Object,
    judge: &Judge<'_>,
) -> Result<(Value, Object), Refusal> {
    hit_gate_by(
        Some(reference),
        &word(COMMIT),
        hosts,
        &filled(),
        &Text::from(DIGEST),
        &IDS,
        &stand_in,
        &Text::from(JUDGE),
        judge,
    )
}

#[test]
fn a_refusal_or_fault_of_the_judgment_is_passed_on() {
    let scratch = Scratch::new("binding-hosts");
    let hosts = admitted(&hosts(&scratch.0));
    let reference = file(&scratch.0, "hit-gate.json", b"{}");
    for refused in [
        Refusal::refused(Text::from("a gate refusal")),
        Refusal::fault(Text::from("a gate fault")),
    ] {
        let found = filled_by(&reference, &hosts, &|_, _, _, _, _, _, _| {
            Err(refused.clone())
        });
        assert_eq!(found, Err(refused.clone()));
    }
}

#[test]
fn a_hit_gate_campaign_that_repeats_an_object_key_is_refused_ahead_of_the_judgment() {
    let scratch = Scratch::new("binding-hosts");
    let hosts = admitted(&hosts(&scratch.0));
    let twice = br#"{"gate": {"cell": 1, "cell": 2}}"#;
    let reference = file(&scratch.0, "hit-gate.json", twice);
    let found = filled_by(&reference, &hosts, &|_, _, _, _, _, _, _| {
        panic!("the judgment runs on a campaign with unique keys")
    });
    assert_eq!(
        found,
        Err(Refusal::refused(Text::from(
            "hit-gate campaign repeats the object key 'cell'"
        )))
    );
}

const QUOTED: &str = "wrong digest, unassigned name";

/// The taken reference differs from the wrong digest in its `sha256` alone and from the missing
/// file in its `path` alone.
#[test]
fn a_campaign_file_of_another_digest_or_none_reads_inconclusive_ahead_of_the_judgment() {
    for label in ["wrong digest", "missing file"] {
        let (result, bound) = outcome(label);
        assert_eq!(verdict(&result), "inconclusive", "{label}");
        assert_eq!(reasons(&result).len(), 1, "{label}");
        assert!(bound.is_empty(), "{label}: {bound:?}");
    }
    let scratch = Scratch::new("binding-hosts");
    let hosts = admitted(&hosts(&scratch.0));
    let receipt = judged("fail", "i-h1", false, None);
    let taken = file(&scratch.0, "hit-gate.json", b"{}");
    let mut missing = members(&taken).clone();
    let path = scratch.0.join("missing.json");
    missing.insert("path", Value::String(Text::from_os(path.as_os_str())));
    for (reference, expected) in [
        (wrong_digest(&scratch.0, "hit-gate.json"), 0),
        (Value::Object(missing), 0),
        (taken, 1),
    ] {
        let calls = std::cell::Cell::new(0);
        let found = filled_by(&reference, &hosts, &|_, _, _, _, _, _, _| {
            calls.set(calls.get() + 1);
            Ok(receipt.clone())
        });
        assert!(found.is_ok(), "{reference:?}: {found:?}");
        assert_eq!(calls.get(), expected, "{reference:?}");
    }
}

/// The recorder escapes a code point that Unicode leaves unassigned in a reason's path, and the
/// library writes that code point as itself: `holds_unescaped` holds `found` to the recorded
/// outcome with that one escape written as its code point.
fn holds_unescaped(row: &Object, found: &Result<(Value, Object), Refusal>) {
    let outcome = members(at(row, "outcome"));
    let mut recorded = members(at(outcome, "result")).clone();
    let [reason] = items(at(&recorded, "reasons")) else {
        panic!("one reason, not {recorded:?}");
    };
    let reason = string(reason).to_string();
    assert!(reason.contains("wrong-\\u0378.json"), "{reason}");
    let reason = word(&reason.replace("\\u0378", "\u{378}"));
    recorded.insert("reasons", Value::Array(vec![reason]));
    let bound = members(at(outcome, "bound")).clone();
    assert_eq!(found, &Ok((Value::Object(recorded), bound)));
}

#[test]
fn a_reasons_path_holds_an_unassigned_code_point_as_itself() {
    let row = row(QUOTED);
    let found = found(row);
    holds_unescaped(row, &found);
    let (result, bound) = found.expect("a result");
    assert!(bound.is_empty(), "{bound:?}");
    let [reason] = &reasons(&result)[..] else {
        panic!("one reason, not {result:?}");
    };
    assert!(reason.contains("/wrong-\u{378}.json'"), "{reason}");
}

fn bound_runs(label: &str) -> BTreeSet<String> {
    outcome(label)
        .1
        .iter()
        .map(|(_, entry)| string(at(members(entry), "run")).to_string())
        .collect()
}

/// The two rows differ in the share alone, under one null block, two blocks and two repeats.
#[test]
fn a_cell_binds_by_its_schedule_under_other_counts_and_a_share_other_than_0() {
    let at_zero = bound_runs("wide counts share 0");
    let at_other = bound_runs("wide counts share 3");
    assert_eq!((at_zero.len(), at_other.len()), (8, 8));
    assert_ne!(at_zero, at_other);
}

#[test]
fn a_share_written_with_a_sign_reads_as_its_integer() {
    let (_, signed) = outcome("share spelled +0");
    let (_, plain) = outcome("2057 fail");
    assert_eq!(digests(&signed), digests(&plain));
}

#[test]
fn each_cell_binds_its_runs_to_its_own_client_instance() {
    let (result, bound) = outcome("two clients");
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
    assert_eq!(bound.len(), 8);
    for (digest, entry) in bound.iter() {
        let entry = members(entry);
        let client = match string(at(entry, "phase")).to_str() {
            Some("idle") => "i-h1",
            Some("publish") => "i-ref",
            other => panic!("the phase {other:?}"),
        };
        assert_eq!(string(at(entry, "client")).to_string(), client, "{digest}");
    }
}

#[test]
fn a_handoff_member_that_is_null_hands_off() {
    let (result, bound) = outcome("null handoff untrusted");
    assert_eq!(verdict(&result), "handoff");
    assert_eq!(at(members(&result), "handoff"), &Value::Null);
    assert_eq!(bound.len(), 4);
    assert_eq!(verdict(&outcome("2078 untrusted").0), "inconclusive");
    let mut result = Object::new();
    result.insert("verdict", word("pass"));
    result.insert("reasons", Value::Array(Vec::new()));
    let absent = demote(&Value::Object(result.clone()), &[]).expect("a result");
    result.insert("handoff", Value::Null);
    let null = demote(&Value::Object(result), &[]).expect("a result");
    assert_eq!(
        (verdict(&absent), verdict(&null)),
        ("inconclusive".into(), "handoff".into())
    );
}

#[test]
fn a_receipt_of_another_candidate_that_hands_off_reads_handoff_and_binds_nothing() {
    let (result, bound) = outcome("another candidate, handoff");
    assert_eq!(
        verdict_and_reasons(&result),
        (
            "handoff".into(),
            vec!["the hit gate judged another candidate than the commit".into()]
        )
    );
    assert!(members(&result).get("handoff").is_some());
    assert!(bound.is_empty(), "{bound:?}");
    assert_eq!(verdict(&outcome("another candidate").0), "inconclusive");
}

#[test]
fn the_run_count_is_refused_ahead_of_the_cells_admission_and_behind_its_verdict() {
    for (label, count) in [("seventeen runs", 17), ("stranger fifteen runs", 15)] {
        let refused = refusal(label);
        assert_eq!(
            (refused.kind(), refused.to_string()),
            (
                Kind::Refused,
                format!("hit-gate cell {CELL} admitted {count} runs, not its schedule's 16")
            ),
            "{label}"
        );
    }
    assert_eq!(verdict(&outcome("2068 stranger client").0), "inconclusive");
    let (result, bound) = outcome("undecided fifteen runs");
    assert_eq!(
        verdict_and_reasons(&result),
        ("inconclusive".into(), vec![])
    );
    assert!(bound.is_empty(), "{bound:?}");
}

/// The cell passed over in the last two rows carries the first candidate-arm digest of the cell
/// behind it, so the binding leaves that digest out and binds the rest.
#[test]
fn a_cell_passed_over_ahead_of_a_decided_cell_leaves_that_cells_runs_bound() {
    let runs = runs();
    let candidates: Vec<String> = candidate_arm(&plan())
        .into_iter()
        .map(|i| string(at(members(&runs[i]), "samples_sha256")).to_string())
        .collect();
    let (_, bound) = outcome("undecided no runs first");
    assert_eq!(digests(&bound), candidates.iter().cloned().collect());
    for label in ["undecided runs first", "unadmitted first"] {
        let (_, bound) = outcome(label);
        let rest: BTreeSet<String> = candidates[1..].iter().cloned().collect();
        assert_eq!(digests(&bound), rest, "{label}");
    }
}

/// The first reason's digest comes first in carrier order, second in binding order and second in
/// repeat order, and sorts after the second reason's digest.
#[test]
fn shared_digests_are_named_in_the_order_of_their_first_carrier() {
    let found = reasons_of("first carrier against first binding");
    let [first, second] = &found[..] else {
        panic!("two reasons, not {found:?}");
    };
    let digest = |reason: &str| reason.split("same samples ").nth(1).map(str::to_owned);
    assert!(digest(first) > digest(second), "{first} / {second}");
    assert_eq!(outcome("first carrier against first binding").1.len(), 2);
}

/// The nonempty text `false` admits its host.
#[test]
fn a_hosts_admission_is_read_by_its_truth() {
    assert_eq!(outcome("admitted a text").1.len(), 4);
    assert!(outcome("admitted false").1.is_empty());
}

/// The stand-in lane credits this campaign in the real judgment's receipt. `refusing` credits a
/// run of main's revision as the stand-in lane does and returns `the lane's own reason` for a run
/// of the candidate's.
#[test]
fn the_binding_judges_the_campaign_under_the_callers_lane() {
    let (arranged, _, reference, hosts) = gate_campaign();
    let seen = std::cell::RefCell::new(BTreeSet::new());
    let refusing = |platforms: &Value,
                    name: &Text,
                    profile: &Value,
                    receipts: &[Value],
                    digest: &Text,
                    revision: &Text| {
        seen.borrow_mut().insert(revision.to_string());
        if *revision == CANDIDATE {
            Ok(vec![Text::from("the lane's own reason")])
        } else {
            stand_in(platforms, name, profile, receipts, digest, revision)
        }
    };
    let (result, bound) = hit_gate(
        Some(&reference),
        &word(CANDIDATE),
        &hosts,
        &arranged.document,
        &Text::from(DIGEST),
        &IDS,
        &refusing,
        &Text::from(JUDGE),
    )
    .unwrap_or_else(|refusal| panic!("the binding takes the receipt: {refusal}"));
    let revisions = [MAIN, CANDIDATE].map(String::from);
    assert_eq!(seen.into_inner(), BTreeSet::from(revisions));
    assert!(bound.is_empty(), "{bound:?}");
    assert_eq!(
        verdict_and_reasons(&result),
        ("inconclusive".into(), vec![])
    );
    let cells = members(at(members(at(members(&result), "gate")), "cells"));
    assert_eq!(verdict(at(cells, CELL)), "inconclusive");
    let cell_reasons = items(at(members(at(cells, CELL)), "reasons"));
    assert!(
        cell_reasons
            .iter()
            .any(|reason| string(reason).to_string().contains("the lane's own reason")),
        "{cell_reasons:?}"
    );
}

/// The second cell holds no `reasons`, which the result's summary reads for every cell ahead of
/// the first cell's runs.
#[test]
fn a_cell_without_reasons_is_a_fault_ahead_of_the_refusal_of_an_earlier_cell_without_runs() {
    let fault = refusal("decided no runs, later cell no reasons");
    assert_eq!(
        (fault.kind(), fault.to_string()),
        (
            Kind::Fault,
            format!("hit-gate cell {OTHER} holds no reasons")
        )
    );
    assert_eq!(refusal("2153 bare fail").kind(), Kind::Refused);
}

const SLASHED: &str = "request-weighted/x/idle/0";

/// The second receipt's campaign holds one run more, of the workload `request-weighted` in the
/// phase `x/idle`, whose cell is outside the manifest and joins to the declared cell's key.
#[test]
fn an_outside_cell_under_a_declared_cells_key_binds_none_of_that_cells_runs() {
    let cell = |result: &Value| {
        let cells = members(at(members(at(members(result), "gate")), "cells"));
        verdict_and_reasons(at(cells, SLASHED))
    };
    let (result, bound) = outcome("declared cell with a slash");
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
    assert_eq!(cell(&result).0, "fail");
    assert_eq!(bound.len(), 4);
    for (digest, entry) in bound.iter() {
        let entry = members(entry);
        let placed = ["workload", "phase", "client"].map(|key| string(at(entry, key)).to_string());
        assert_eq!(
            placed,
            ["request-weighted/x", "idle", "i-client"],
            "{digest}"
        );
    }
    let (result, bound) = outcome("outside cell under a declared cell's key");
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
    assert_eq!(
        cell(&result),
        (
            "inconclusive".into(),
            vec!["the cell is outside the manifest".into()]
        )
    );
    assert!(bound.is_empty(), "{bound:?}");
}

/// Each row names its client role `client`, `toolchain` or `dependencies`, holds that role's
/// instance `i-stranger`, and differs from the other two in that name alone. No host names
/// `i-stranger`. The recorder bound four runs in each row the binding refuses.
#[test]
fn a_client_role_named_toolchain_or_dependencies_is_refused_and_another_name_is_held_to_its_host() {
    for name in ["toolchain", "dependencies"] {
        let row = row(&format!("client role named {name}"));
        let found = found(row);
        holds_stated_refusal(row, &found);
        assert_eq!(
            found.expect_err(name).to_string(),
            format!(
                "the interface's role {name} has the name of the gate's own record in a cell's \
                 identity"
            )
        );
        let recorded = members(at(row, "outcome"));
        assert_eq!(
            verdict_and_reasons(at(recorded, "result")),
            ("fail".into(), vec![]),
            "{name}"
        );
        let bound = members(at(recorded, "bound"));
        assert_eq!(bound.len(), 4, "{name}");
        assert_eq!(
            clients(bound),
            BTreeSet::from(["i-stranger".to_string()]),
            "{name}"
        );
    }
    let (result, bound) = outcome("client role named client");
    assert_eq!(
        reasons(&result),
        [admission_reason(CELL, "client", "i-stranger")]
    );
    assert!(bound.is_empty(), "{bound:?}");
}

/// `with_role` returns the outcome of the row `2057 fail` under an interface that holds one more
/// role, `name`, with no case: ahead of the manifest's roles where `first` holds, behind them
/// otherwise.
fn with_role(name: &str, first: bool) -> Result<(Value, Object), Refusal> {
    let filled = filled();
    let interface = members(at(
        members(at(members(&filled), "qualification")),
        "interface",
    ));
    let mut roles = Object::new();
    if first {
        roles.insert(name, Value::Array(Vec::new()));
    }
    for (role, cases) in members(at(interface, "roles")).iter() {
        roles.insert(role.clone(), cases.clone());
    }
    if !first {
        roles.insert(name, Value::Array(Vec::new()));
    }
    let path = ["interface", "roles"].map(word).to_vec();
    let edit = vec![Value::Array(path), Value::Object(roles)];
    let mut row = row("2057 fail").clone();
    row.insert("edits", Value::Array(vec![Value::Array(edit)]));
    found(&row)
}

fn refused_role(found: Result<(Value, Object), Refusal>, name: &str) {
    let refusal = found.expect_err(name);
    assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
    assert_eq!(
        refusal.to_string(),
        format!(
            "the interface's role {name} has the name of the gate's own record in a cell's identity"
        )
    );
}

#[test]
fn a_role_of_either_name_ahead_of_or_behind_the_client_is_refused_and_another_name_binds() {
    for first in [true, false] {
        for name in ["toolchain", "dependencies"] {
            refused_role(with_role(name, first), name);
        }
        let (result, bound) = with_role("reader", first).expect("a role named reader");
        assert_eq!((result, bound.clone()), outcome("2057 fail"), "{first}");
        assert_eq!(bound.len(), 4);
    }
}

/// Each row is `2057 fail` with one more member of its cell's identity, a record's name over the
/// instance `i-stranger`, which no host names.
#[test]
fn each_of_the_gates_records_is_passed_over_in_an_identity_and_refused_as_a_role() {
    assert_eq!(hit_gate::RECORDS, ["toolchain", "dependencies"]);
    for record in hit_gate::RECORDS {
        let mut row = row("2057 fail").clone();
        let Some(Value::Object(receipt)) = row.get_mut("receipt") else {
            panic!("the row holds a receipt");
        };
        let Some(Value::Object(cells)) = receipt.get_mut("cells") else {
            panic!("the receipt holds cells");
        };
        let Some(Value::Object(identity)) = cell_mut(cells, CELL).get_mut("identity") else {
            panic!("the cell holds an identity");
        };
        let mut stranger = Object::new();
        stranger.insert("instance", word("i-stranger"));
        identity.insert(record, Value::Object(stranger));
        let (result, bound) = found(&row).expect(record);
        assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
        assert_eq!(bound.len(), 4, "{record}");
        refused_role(with_role(record, false), record);
    }
}

#[test]
fn a_receipt_of_another_candidate_gives_its_reason_ahead_of_a_roles_name() {
    let mut row = row("client role named toolchain").clone();
    row.insert("commit", word(&"e".repeat(40)));
    let (result, bound) = found(&row).expect("the candidate's comparison comes first");
    assert_eq!(
        verdict_and_reasons(&result),
        (
            "inconclusive".into(),
            vec!["the hit gate judged another candidate than the commit".into()]
        )
    );
    assert!(bound.is_empty(), "{bound:?}");
}

/// Each manifest names its client role `toolchain`, `dependencies` or `driver`, and the role runs
/// on the instance `i-<name>`, which no host names.
#[test]
fn the_real_judgment_refuses_a_client_role_of_either_name_and_holds_another_name_to_its_host() {
    let bind = |name: &str| {
        let mut arranged = Arranged::new();
        client_named(&mut arranged.document, name);
        let (arranged, _, reference, hosts) = gate_campaign_of(arranged);
        hit_gate(
            Some(&reference),
            &word(CANDIDATE),
            &hosts,
            &arranged.document,
            &Text::from(DIGEST),
            &IDS,
            &stand_in,
            &Text::from(JUDGE),
        )
    };
    for name in ["toolchain", "dependencies"] {
        let refusal = bind(name).expect_err(name);
        assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
        assert_eq!(
            refusal.to_string(),
            format!(
                "malformed qualification: role {name} has the name of the gate's own record in a \
                 cell's identity"
            )
        );
    }
    let (result, bound) = bind("driver").expect("a role named driver");
    assert_eq!(
        verdict_and_reasons(&result),
        (
            "inconclusive".into(),
            vec![admission_reason(CELL, "driver", "i-driver")]
        )
    );
    assert!(bound.is_empty(), "{bound:?}");
}

/// The row `2078 untrusted` differs in the owner's instance alone.
#[test]
fn a_role_on_an_unadmitted_host_unbinds_a_cell_whose_client_clock_is_untrusted() {
    let clock = format!("hit-gate cell {CELL}'s client host h1 has an untrusted clock");
    let (result, bound) = outcome("owner stranger, client untrusted");
    assert_eq!(
        verdict_and_reasons(&result),
        (
            "inconclusive".into(),
            vec![admission_reason(CELL, "owner", "i-stranger"), clock.clone()]
        )
    );
    assert!(bound.is_empty(), "{bound:?}");
    let (result, bound) = outcome("2078 untrusted");
    assert_eq!(reasons(&result), [clock]);
    assert_eq!(bound.len(), 4);
}

const LARGE: &str = "large-object/idle/0";

/// The two cells' schedules place their candidate arm at other runs, so a cell bound by the
/// other's schedule or workload would hold other entries.
#[test]
fn each_cell_binds_its_runs_under_its_own_workload_and_schedule() {
    let (result, bound) = outcome("two workloads");
    assert_eq!(verdict_and_reasons(&result), ("fail".into(), vec![]));
    let cells = members(at(members(at(row("two workloads"), "receipt")), "cells"));
    let plans = [
        (CELL, "request-weighted", plan()),
        (LARGE, "large-object", plan_for("large-object", "idle")),
    ];
    assert_ne!(candidate_arm(&plans[0].2), candidate_arm(&plans[1].2));
    let mut expected = Object::new();
    for (key, workload, plan) in plans {
        let runs = items(at(members(at(cells, key)), "runs"));
        for i in candidate_arm(&plan) {
            let mut entry = Object::new();
            entry.insert("run", at(members(&runs[i]), "id").clone());
            entry.insert("workload", word(workload));
            entry.insert("phase", word("idle"));
            entry.insert("client", word("i-h1"));
            expected.insert(digest_of(&runs[i]), Value::Object(entry));
        }
    }
    assert_eq!(bound, expected);
    assert_eq!(bound.len(), 8);
}

#[test]
fn the_replay_drops_a_member_for_the_recorders_value_alone_and_edits_a_rows_own_manifest() {
    let protocol = |row: &Object| {
        let document = document_of(row);
        members(at(members(&document), "qualification"))
            .get("protocol")
            .cloned()
    };
    let edit = |label: &str| items(&items(at(row(label), "edits"))[0])[1].clone();
    for label in [
        "protocol holds $drop beside its counts",
        "protocol holds $drop false",
    ] {
        assert_eq!(protocol(row(label)), Some(edit(label)), "{label}");
    }
    let mut marker = Object::new();
    marker.insert("$drop", Value::Integer(1_u64.into()));
    let marker = Value::Object(marker);
    let path = Value::Array(vec![word("protocol")]);
    let edits = vec![Value::Array(vec![path, marker.clone()])];
    let mut numeric = Object::new();
    numeric.insert("edits", Value::Array(edits));
    assert_eq!(protocol(&numeric), Some(marker));
    assert_eq!(outcome("protocol holds $drop beside its counts").1.len(), 4);
    assert_eq!(protocol(row("no protocol")), None);
    let whole = row("whole manifest with an edit");
    let mut manifest = members(at(whole, "document")).clone();
    let mut q = members(at(&manifest, "qualification")).clone();
    let mut counts = members(at(&q, "protocol")).clone();
    assert_eq!(counts.get("repeats"), None);
    counts.insert("repeats", Value::Integer(1_u64.into()));
    q.insert("protocol", Value::Object(counts));
    manifest.insert("qualification", Value::Object(q));
    assert_eq!(document_of(whole), Value::Object(manifest));
    assert_eq!(outcome("whole manifest with an edit").1.len(), 4);
}

#[test]
#[should_panic(expected = "an edit names a member")]
fn the_replay_refuses_an_edit_whose_path_is_empty() {
    let edit = Value::Array(vec![Value::Array(Vec::new()), word("a value")]);
    let mut row = Object::new();
    row.insert("edits", Value::Array(vec![edit]));
    document_of(&row);
}

#[test]
#[should_panic(expected = "an outcome of a result, a refusal or an exception's class")]
fn the_replay_refuses_a_row_whose_outcome_names_no_result_refusal_or_exception() {
    let mut row = Object::new();
    row.insert("label", word("an outcome of no member"));
    row.insert("outcome", Value::Object(Object::new()));
    holds_recorded(&row, &Err(Refusal::fault(Text::from("a fault"))));
}

#[test]
fn the_systems_words_are_left_out_of_the_comparison_for_the_missing_files_row_alone() {
    let result = |words: &str| {
        let mut result = Object::new();
        result.insert("verdict", word("inconclusive"));
        let reason = word(&format!("a file{UNREADABLE}{words}"));
        result.insert("reasons", Value::Array(vec![reason]));
        Value::Object(result)
    };
    let (one, other) = (result("one system's words"), result("another's"));
    let missing = Text::from(MISSING);
    assert_eq!(compared(&missing, &one), compared(&missing, &other));
    let wrong = Text::from("wrong digest");
    assert_eq!(compared(&wrong, &one), one);
    assert_ne!(compared(&wrong, &one), compared(&wrong, &other));
}

/// The row `null seed` holds the same receipt with the verdict `fail`.
#[test]
fn the_seed_is_read_for_a_decided_cell_alone() {
    let (result, bound) = outcome("undecided cell, null seed");
    assert_eq!(
        verdict_and_reasons(&result),
        ("inconclusive".into(), vec![])
    );
    assert!(bound.is_empty(), "{bound:?}");
    let fault = found(row("null seed")).expect_err("a fault");
    assert_eq!(
        fault.to_string(),
        "the hit gate's receipt holds a seed that is no integer"
    );
}

#[test]
fn the_binding_opens_the_campaign_file_once() {
    let scratch = Scratch::new("binding-hosts");
    let hosts = admitted(&hosts(&scratch.0));
    let receipt = judged("fail", "i-h1", false, None);
    let taken = file(&scratch.0, "hit-gate.json", b"{}");
    let other = wrong_digest(&scratch.0, "wrong-digest.json");
    let mut opens = Opens::own(&scratch.0);
    for (reference, name, bound) in [(taken, "hit-gate.json", 4), (other, "wrong-digest.json", 0)] {
        let found = filled_by(&reference, &hosts, &|_, _, _, _, _, _, _| {
            Ok(receipt.clone())
        });
        let (_, found) = found.unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        assert_eq!(found.len(), bound, "{name}");
        assert_eq!(opens.counted(), opened(&[(name, 1)]), "{name}");
    }
}
