//! Each recorded row of `recorded_binding.json` gives the gate's receipt, which a stand-in judgment
//! returns, the admitted hosts, the edits of the manifest's qualification and the reference, with
//! the result and bound runs, the refusal's sentence or the class of the exception the recorder
//! met. The cases that build their inputs here hold them equal to the row's.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::hit_gate::run_support::{
    Arranged, IDS, JUDGE, at_mut, campaign_with, counts, episode, positions, stand_in,
};
use crate::hit_gate::test_support::{CAMPAIGN, CANDIDATE, DIGEST, filled};
use crate::json;
use crate::measurement_frame::admit_hosts;
use crate::measurement_frame::test_support::{items, members};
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

fn text_of(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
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
    let document = filled();
    let cell = ["request-weighted", phase, "0"].map(Text::from);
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

fn returning(
    receipt: Value,
) -> impl Fn(
    &Value,
    &Text,
    &ObligationIds,
    &Value,
    &Lane<'_>,
    Option<&Text>,
    &Text,
) -> Result<Value, Refusal> {
    move |_, _, _, _, _, _, _| Ok(receipt.clone())
}

fn document_of(edits: &Value) -> Value {
    let mut document = filled();
    for edit in items(edits) {
        let [path, value] = items(edit) else {
            panic!("an edit of a path and a value, not {edit:?}");
        };
        let (last, parents) = items(path).split_last().expect("a path of one key or more");
        let parent = parents
            .iter()
            .fold(at_mut(&mut document, "qualification"), |parent, step| {
                at_mut(parent, text_of(step).to_str().expect("a UTF-8 key"))
            });
        let Value::Object(parent) = parent else {
            panic!("an edit inside an object, not {parent:?}");
        };
        let key = text_of(last).to_str().expect("a UTF-8 key");
        match value {
            Value::Object(drop) if drop.get("$drop").is_some() => {
                parent.remove(key).expect("the dropped key stands");
            }
            _ => parent.insert(key, value.clone()),
        }
    }
    document
}

fn reference_of(row: &Object, dir: &Path) -> Option<Value> {
    match at(row, "reference") {
        Value::String(name) if *name == "none" => None,
        Value::String(name) if *name == "null" => Some(Value::Null),
        Value::String(name) if *name == "file" => Some(file(dir, "hit-gate.json", b"{}")),
        Value::String(name) if *name == "not json" => Some(file(dir, "not-json.json", b"{")),
        reference => Some(reference.clone()),
    }
}

fn found(row: &Object) -> Result<(Value, Object), Refusal> {
    let scratch = Scratch::new("binding");
    let reference = reference_of(row, &scratch.0);
    let judge = returning(at(row, "receipt").clone());
    hit_gate_by(
        reference.as_ref(),
        &word(COMMIT),
        members(at(row, "hosts")),
        &document_of(at(row, "edits")),
        &Text::from(DIGEST),
        &IDS,
        &stand_in,
        &Text::from(JUDGE),
        &judge,
    )
}

const NOT_JSON: &str = "hit-gate campaign is not JSON: ";

fn holds_recorded(row: &Object, found: &Result<(Value, Object), Refusal>) {
    let label = text_of(at(row, "label"));
    let outcome = members(at(row, "outcome"));
    if let Some(result) = outcome.get("result") {
        let bound = members(at(outcome, "bound")).clone();
        assert_eq!(found, &Ok((result.clone(), bound)), "{label}");
        return;
    }
    let refusal = found
        .as_ref()
        .expect_err(&format!("{label}: the call is refused"));
    match outcome.get("refused") {
        Some(sentence) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{label}: {refusal}");
            let sentence = text_of(sentence).to_string();
            if sentence.starts_with(NOT_JSON) {
                assert!(
                    refusal.to_string().starts_with(NOT_JSON),
                    "{label}: {refusal}"
                );
            } else {
                assert_eq!(refusal.to_string(), sentence, "{label}");
            }
        }
        None => assert_eq!(refusal.kind(), Kind::Fault, "{label}: {refusal}"),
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
        .map(|reason| text_of(reason).to_string())
        .collect()
}

fn verdict(result: &Value) -> String {
    text_of(at(members(result), "verdict")).to_string()
}

fn clients(bound: &Object) -> BTreeSet<String> {
    bound
        .iter()
        .map(|(_, entry)| text_of(at(members(entry), "client")).to_string())
        .collect()
}

fn digests(bound: &Object) -> BTreeSet<String> {
    bound.iter().map(|(digest, _)| digest.to_string()).collect()
}

/// The rows where the binding returns a fault and the recorder met a result or a refusal.
const STATED: [&str; 10] = [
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
];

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
        .map(|i| text_of(at(members(&runs[i]), "samples_sha256")).to_string())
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
    text_of(at(members(run), "samples_sha256")).clone()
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

#[test]
fn the_real_judges_receipt_binds_exactly_its_candidate_arm_runs() {
    let arranged = Arranged::new();
    let campaign = campaign_with(&arranged, 800, None, None);
    let data = json::line(&campaign);
    let reference = file(arranged.dir(), "campaign.json", data.as_bytes());
    let scratch = Scratch::new("binding-hosts");
    let owner = host(&scratch.0, "owner", true);
    let client = host(&scratch.0, "client", false);
    let hosts = admitted(&[owner, client]);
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
    let positions = positions(&arranged);
    let runs = items(at(members(&campaign), "runs"));
    assert_eq!(positions.len(), runs.len());
    let mut expected = BTreeSet::new();
    for (position, run) in positions.iter().zip(runs) {
        if position.arm == Arm::B && !position.null {
            let receipts = items(at(members(run), "receipts"));
            let path = text_of(&receipts[1]).to_string();
            let client = json::parse(&fs::read_to_string(&path).expect("the receipt reads"))
                .expect("the receipt is JSON");
            let hardware = members(at(members(&client), "hardware"));
            let case = members(&items(at(hardware, "cases"))[0]);
            let samples = text_of(at(members(at(case, "inputs")), "KESTRIKE_HIT_SAMPLES"));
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
    let cells = members(at(members(at(members(&result), "gate")), "cells"));
    assert_eq!(verdict(at(cells, CELL)), "fail");
    assert_eq!(digests(&bound), expected);
    let counts = counts(members(arranged.q()));
    assert_eq!(
        expected.len(),
        2 * counts.blocks as usize * counts.repeats as usize
    );
    assert_eq!(clients(&bound), BTreeSet::from(["i-client".to_string()]));
    assert_eq!(reasons(&result), Vec::<String>::new());
}

#[test]
fn each_recorded_row_gives_its_recorded_outcome() {
    let mut held = 0;
    for row in section("cases").iter().map(members) {
        let label = text_of(at(row, "label")).to_string();
        if !STATED.contains(&label.as_str()) {
            holds_recorded(row, &found(row));
            held += 1;
        }
    }
    assert_eq!(held + STATED.len(), section("cases").len());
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
    for row in section("demote").iter().map(members) {
        let label = text_of(at(row, "label"));
        let reasons: Vec<Text> = items(at(row, "reasons"))
            .iter()
            .map(text_of)
            .cloned()
            .collect();
        let found = demote(at(row, "result"), &reasons);
        match members(at(row, "outcome")).get("result") {
            Some(result) => assert_eq!(found.as_ref(), Ok(result), "{label}"),
            None => {
                let fault = found.expect_err(&label.to_string());
                assert_eq!(fault.kind(), Kind::Fault, "{label}: {fault}");
            }
        }
    }
}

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

const FAULTS: [(&str, &str); 42] = [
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
        .map(|row| text_of(at(row, "label")).to_str().expect("a UTF-8 label"))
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
            text_of(at(entry, "workload")).to_string(),
            "request-weighted"
        );
        assert_eq!(text_of(at(entry, "phase")).to_string(), "idle");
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

fn admission_reason(role: &str, instance: &str) -> String {
    format!(
        "hit-gate cell {CELL} role {role} ran on instance {instance}, which no admitted campaign \
         host names"
    )
}

#[test]
fn a_client_host_unadmitted_and_untrusted_gives_the_admission_reason_alone() {
    let (result, bound) = outcome("client unadmitted untrusted");
    assert_eq!(reasons(&result), [admission_reason("client", "i-h1")]);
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
    assert_eq!(reasons(&result), [admission_reason("client", "i-h1")]);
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
            text_of(at(entry, "workload")).to_string(),
            "request-weighted/x"
        );
        assert_eq!(text_of(at(entry, "phase")).to_string(), "idle");
    }
}

#[test]
fn shared_digests_follow_the_host_reasons_in_first_seen_order() {
    let found = reasons_of("two shared in first-seen order");
    let [host, first, second] = &found[..] else {
        panic!("three reasons, not {found:?}");
    };
    assert_eq!(
        *host,
        format!(
            "hit-gate cell {OTHER} role owner ran on instance i-stranger, which no admitted campaign host names"
        )
    );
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
            admission_reason("owner", "i-stranger").replace(CELL, OTHER),
            shared[0].clone()
        ]
    );
    assert_eq!((bound.len(), admitted_bound.len()), (3, 6));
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
        let judge = |_: &Value,
                     _: &Text,
                     _: &ObligationIds,
                     _: &Value,
                     _: &Lane<'_>,
                     _: Option<&Text>,
                     _: &Text| Err(refused.clone());
        let found = hit_gate_by(
            Some(&reference),
            &word(COMMIT),
            &hosts,
            &filled(),
            &Text::from(DIGEST),
            &IDS,
            &stand_in,
            &Text::from(JUDGE),
            &judge,
        );
        assert_eq!(found, Err(refused.clone()));
    }
}
