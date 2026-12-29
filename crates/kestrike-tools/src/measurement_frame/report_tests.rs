//! The report cases build each campaign with [`Campaign`], judge it under the committed records
//! and manifest, and check the receipt's contents or the refusal's text.

use std::cell::Cell;
use std::collections::BTreeMap;

use crate::hit_gate::run_support::parsed;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::binding::tests::{CELL, COMMIT};
use crate::measurement_frame::frame_support::next_version;
use crate::measurement_frame::records::{RecordKind, Records, canonical, pin};
use crate::measurement_frame::records_support::{build, committed, object};
use crate::measurement_frame::report::Judges;
use crate::measurement_frame::report_support::{
    Campaign, Filled, GATE_JUDGE, Seams, UNBOUND, at, at_mut, bind, bound, digest, filled, held,
    id_at, id_of, integer, manifest, only, supported, word,
};
use crate::measurement_frame::repository::git_show;
use crate::measurement_frame::samples::per_request;
use crate::measurement_frame::samples_support::samples_file;
use crate::measurement_frame::test_support::{Opens, items, members};
use crate::measurement_frame::vocabulary::{KINDS, NO_PATCH, RECORDS_PATH};
use crate::python::hexdigest;
use crate::text::Text;

fn records() -> &'static Records {
    &committed().0
}

fn log() -> &'static Value {
    &committed().1
}

fn campaign() -> Campaign {
    Campaign::new(records())
}

fn string(value: &Value) -> String {
    crate::measurement_frame::edits_support::string(value).to_string()
}

fn strings(value: &Value) -> Vec<String> {
    items(value).iter().map(string).collect()
}

fn quoted(reference: &Value) -> String {
    let path = string(reference);
    assert!(
        path.chars().all(|c| (c == ' '
            || c.is_ascii_graphic()
            || ('\u{a1}'..='\u{ff}').contains(&c) && c != '\u{ad}')
            && c != '\''
            && c != '\\'),
        "Python writes {path:?} between single quotes as it stands"
    );
    format!("'{path}'")
}

const HOST_FAMILY: usize = 3;
const FIELD: usize = 5;
const EVIDENCE: usize = 7;
const SAMPLES: usize = 9;
const N_MAX: usize = 10;

fn keys(receipt: &Value) -> Vec<Value> {
    members(at(receipt, "cells"))
        .iter()
        .map(|(key, _)| parsed(&key.to_string()))
        .collect()
}

fn key_of(id: &Text, field: &str, stratum: &str, cell: &Value, n_max: Value) -> String {
    json::line(&Value::Array(vec![
        Value::String(id.clone()),
        word(COMMIT),
        word(NO_PATCH),
        word("Graviton"),
        word("warm-takeover"),
        word(field),
        word(stratum),
        word("hardware"),
        word("h1"),
        at(at(cell, "samples"), "sha256").clone(),
        n_max,
    ]))
}

type Summaries = Result<BTreeMap<&'static str, (Object, Vec<Text>)>, Refusal>;

fn counted(calls: &Cell<usize>) -> impl Fn(&[u8], &Text, &Value, &Value, f64) -> Summaries + '_ {
    move |data, workload, policy, q, z| {
        calls.set(calls.get() + 1);
        per_request(data, workload, policy, q, z)
    }
}

const UNESTABLISHED: &str = "the campaign's registration or id is unestablished, so the hit gate's \
                             samples bind nothing and its verdict decides nothing";

const FAULTED: &str = "the campaign's header or controls are unestablished, so the hit gate's verdict decides nothing";

const AA_UNREACHED: &str = "control aa is unreached: the campaign declares no contrast";

const DRIFT_UNREACHED: &str =
    "control calibration-drift is unreached: the campaign declares no contrast";

fn reporting(name: &str, outcome: &str) -> String {
    format!(
        "control {name} reports '{outcome}', but no judge on this revision derives its outcome \
         from its evidence"
    )
}

fn no_run_gate(candidate: &str) -> Vec<u8> {
    format!(
        r#"{{"campaign": "hit-gate-0", "main": "{}", "candidate": "{candidate}", "runs": []}}"#,
        "a".repeat(40)
    )
    .into_bytes()
}

fn controls_with(always_miss: String) -> Vec<String> {
    vec![
        AA_UNREACHED.to_string(),
        always_miss,
        reporting("leaked-capacity", "plateau-fails"),
        reporting("foreground-hog", "hit-gate-fails"),
        reporting("advertised-rate", "uncredited"),
        DRIFT_UNREACHED.to_string(),
    ]
}

fn reasons(receipt: &Value) -> Vec<String> {
    strings(at(receipt, "reasons"))
}

fn verdict(receipt: &Value) -> String {
    string(at(receipt, "verdict"))
}

fn entries(receipt: &Value) -> Vec<&Value> {
    members(at(receipt, "cells"))
        .iter()
        .map(|(_, entry)| entry)
        .collect()
}

fn holds(found: &[String], sentence: &str) {
    assert!(
        found.iter().any(|reason| reason == sentence),
        "{sentence:?} stands in {found:?}"
    );
}

fn lacks(found: &[String], sentence: &str) {
    assert!(
        !found.iter().any(|reason| reason == sentence),
        "{sentence:?} is absent from {found:?}"
    );
}

fn refused(found: Result<Value, Refusal>) -> String {
    match found {
        Err(refusal) if refusal.kind() == Kind::Refused => refusal.sentence().to_string(),
        Err(fault) => panic!("a refusal, not the fault {fault}"),
        Ok(receipt) => panic!("a refusal, not the receipt {}", json::line(&receipt)),
    }
}

fn taken(found: Result<Value, Refusal>) -> Value {
    found.unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"))
}

fn version(kind: RecordKind) -> String {
    json::line(at(records().get(kind).document(), "version"))
}

fn next(kind: RecordKind) -> String {
    let mut document = records().get(kind).document().clone();
    next_version(&mut document);
    json::line(at(&document, "version"))
}

fn fill_window(policy: &mut Value) {
    next_version(policy);
    object(at_mut(policy, "readiness")).insert("fill_window_s", integer(30));
}

fn horizon(statistics: &mut Value) {
    next_version(statistics);
    object(at_mut(statistics, "horizon")).insert("blocks", integer(8));
}

fn policy_pin() -> Value {
    pin(records(), RecordKind::Policy).expect("the policy holds its version")
}

#[test]
fn a_campaign_naming_no_policy_is_exploratory() {
    let mut c = campaign();
    for kind in KINDS {
        c.fields().remove(kind);
    }
    let receipt = c.reported();
    assert_eq!(verdict(&receipt), "exploratory");
    assert_eq!(
        reasons(&receipt),
        ["the campaign names no policy version, so it counts for nothing"]
    );
    assert!(members(&campaign().reported()).get("cells").is_some());
    let mut policy_alone = campaign();
    policy_alone.fields().remove("policy");
    assert_eq!(verdict(&policy_alone.reported()), "exploratory");
    for kind in KINDS {
        assert_eq!(at(&receipt, kind), &Value::Null);
    }
    assert!(members(&receipt).get("cells").is_none());
}

#[test]
fn every_receipt_names_the_manifest_it_was_read_under() {
    let mut c = campaign();
    let current = c.reported();
    for kind in KINDS {
        c.fields().remove(kind);
    }
    let exploratory = c.reported();
    assert_eq!(
        (verdict(&current), verdict(&exploratory)),
        ("inconclusive".into(), "exploratory".into())
    );
    for receipt in [&current, &exploratory] {
        assert_eq!(
            at(receipt, "manifest_sha256"),
            &Value::String(digest().clone())
        );
    }
}

#[test]
fn a_later_policy_never_rejudges_a_campaign_registered_under_an_earlier_one() {
    let earlier = policy_pin();
    let (later, log) = build(None, None, Some(&fill_window), true);
    let mut c = Campaign::new(&later);
    c.fields().insert("policy", earlier.clone());
    let named = id_of(records(), NO_PATCH);
    let id_reason =
        format!("the campaign id is not {named}, the one its records and revision derive");
    let built_id = at(&c.value, "campaign").clone();
    for stated in [Some(built_id), None, Some(word("measure-0000000000000000"))] {
        c.fields().remove("campaign");
        if let Some(id) = &stated {
            c.fields().insert("campaign", id.clone());
        }
        let receipt = taken(c.report(&log, manifest(), Seams::default()));
        assert_eq!(verdict(&receipt), "inconclusive", "{stated:?}");
        assert_eq!(reasons(&receipt), vec![id_reason.clone()], "{stated:?}");
        assert_eq!(
            at(&receipt, "campaign"),
            stated.as_ref().unwrap_or(&Value::Null),
            "{stated:?}"
        );
    }
    c.fields().insert("campaign", Value::String(named));
    let receipt = taken(c.report(&log, manifest(), Seams::default()));
    assert_eq!(verdict(&receipt), "retained");
    assert_eq!(
        at(&receipt, "manifest_sha256"),
        &Value::String(digest().clone())
    );
    for key in ["hosts", "hit_gate", "cells", "outcomes"] {
        assert!(members(&receipt).get(key).is_none(), "{key}");
    }
    let [reason] = &reasons(&receipt)[..] else {
        panic!("one reason, not {:?}", reasons(&receipt));
    };
    let current = version(RecordKind::Policy);
    let following = next(RecordKind::Policy);
    assert_eq!(
        reason,
        &format!(
            "the campaign is registered under policy version {current}, its commit holding the \
             records it names; policy version {following} does not re-judge it, and this receipt \
             establishes no verdict for it: whether it was judged, and with what verdict, is for a \
             receipt issued under its own version to show"
        )
    );
    assert_eq!(at(&receipt, "policy"), &earlier);
    assert_eq!(
        at(at(&receipt, "records"), "policy"),
        &pin(&later, RecordKind::Policy).expect("a version")
    );
    for kind in ["frame", "statistics"] {
        assert_eq!(at(&receipt, kind), at(&c.value, kind));
    }
    let unheld = Seams::default().held(|_, _, _| Ok(None));
    let receipt = taken(c.report(&log, manifest(), unheld));
    assert_eq!(verdict(&receipt), "inconclusive");
    holds(
        &reasons(&receipt),
        &format!(
            "commit {COMMIT} does not hold policy version {current}, so nothing shows it preceded \
             the runs"
        ),
    );
}

fn pins_of(records: &Records) -> Vec<Value> {
    RecordKind::ALL
        .map(|kind| pin(records, kind).expect("a record holds its version"))
        .into()
}

#[test]
fn a_retained_campaign_keeps_the_frame_and_statistics_it_names() {
    let (later, _) = build(None, Some(&horizon), Some(&fill_window), true);
    let mut log = log().clone();
    for kind in [RecordKind::Statistics, RecordKind::Policy] {
        let Value::Array(entries) = at_mut(&mut log, kind.name()) else {
            panic!("the log lists {}", kind.name());
        };
        entries.push(pin(&later, kind).expect("a version"));
    }
    let mut c = Campaign::new(&later);
    for (kind, pinned) in KINDS.into_iter().zip(pins_of(records())) {
        c.fields().insert(kind, pinned);
    }
    c.fields()
        .insert("campaign", Value::String(id_of(records(), NO_PATCH)));
    let receipt = taken(c.report(&log, manifest(), Seams::default()));
    assert_eq!(verdict(&receipt), "retained");
    let named: Vec<Value> = KINDS
        .iter()
        .map(|kind| at(&receipt, kind).clone())
        .collect();
    assert_eq!(named, pins_of(records()));
    assert_ne!(
        at(&receipt, "statistics"),
        at(at(&receipt, "records"), "statistics")
    );
    let statistics = later.get(RecordKind::Statistics).clone();
    let mixed = Records::of([
        records().get(RecordKind::Frame).clone(),
        statistics,
        records().get(RecordKind::Policy).clone(),
    ]);
    c.fields().insert(
        "statistics",
        pin(&later, RecordKind::Statistics).expect("a version"),
    );
    c.fields()
        .insert("campaign", Value::String(id_of(&mixed, NO_PATCH)));
    assert_eq!(
        refused(c.report(&log, manifest(), Seams::default().holding(&mixed))),
        "the campaign names another frame or statistics version than its policy"
    );
}

#[test]
fn an_unlogged_policy_is_refused() {
    let mut c = campaign();
    let unlogged = json::parse(&format!(
        r#"{{"version": 1, "sha256": "{}"}}"#,
        "0".repeat(64)
    ))
    .expect("a pin");
    c.fields().insert("policy", unlogged.clone());
    assert_eq!(
        refused(c.report(log(), manifest(), Seams::default())),
        format!(
            "the campaign names policy {{'version': 1, 'sha256': '{}'}}, which the revision log \
             does not hold",
            "0".repeat(64)
        )
    );
}

fn with(value: &Value, key: &str, member: Value) -> Value {
    let mut edited = value.clone();
    object(&mut edited).insert(key, member);
    edited
}

#[test]
fn a_malformed_campaign_is_refused_whatever_policy_it_names() {
    let mut c = campaign();
    let host = c.host("h9", false, None, &[]);
    let zeros = "0".repeat(64);
    let sample = format!(r#"{{"path": "s", "sha256": "{zeros}"}}"#);
    let policy_sha256 = records().get(RecordKind::Policy).sha256();
    let malformed: Vec<(&str, Value)> = vec![
        ("campaign", parsed(r#"{"campaign": 5}"#)),
        ("revision", parsed(r#"{"revision": "abc"}"#)),
        ("cells", parsed(r#"{"cells": "x"}"#)),
        ("header", parsed(r#"{"header": []}"#)),
        ("controls", parsed(r#"{"controls": []}"#)),
        ("hosts", {
            let hosts = vec![c.host("a", true, None, &[]), c.host("a", false, None, &[])];
            let mut edit = Object::new();
            edit.insert("hosts", Value::Array(hosts));
            Value::Object(edit)
        }),
        (
            "policy",
            parsed(&format!(
                r#"{{"policy": {{"version": true, "sha256": "{policy_sha256}"}}}}"#
            )),
        ),
        (
            "hit_gate",
            parsed(&format!(
                r#"{{"hit_gate": {{"path": 5, "sha256": "{zeros}"}}}}"#
            )),
        ),
        ("hosts clock", hosts_with(&host, "clock", integer(7))),
        (
            "hosts reference",
            hosts_with(&host, "reference", integer(1)),
        ),
        ("hosts instance", hosts_with(&host, "instance", Value::Null)),
        (
            "hosts cpu_family",
            hosts_with(&host, "cpu_family", word("")),
        ),
        (
            "cells samples",
            parsed(
                r#"{"cells": [{"class": "c", "field": "f", "stratum": "s", "evidence": "hardware",
                "host": "h", "samples": {"path": "s", "sha256": ["x"]}}]}"#,
            ),
        ),
        (
            "cells header",
            parsed(&format!(
                r#"{{"cells": [{{"class": "c", "field": "f", "stratum": "s", "evidence": "simulation",
                "host": "h", "samples": {sample}, "header": {{"iops": 1}}}}]}}"#
            )),
        ),
        (
            "controls member",
            parsed(&format!(
                r#"{{"controls": {{"aa": {{"observed": 1, "evidence": {sample}}}}}}}"#
            )),
        ),
    ];
    let (later, later_log) = build(None, None, Some(&fill_window), true);
    let policies = [
        Value::Null,
        policy_pin(),
        pin(&later, RecordKind::Policy).expect("a version"),
    ];
    for (name, edit) in &malformed {
        for policy in &policies {
            let mut value = with(&c.value, "policy", policy.clone());
            for (key, member) in members(edit).iter() {
                object(&mut value).insert(key.clone(), member.clone());
            }
            let key = name.split(' ').next().expect("a name has a key");
            let found =
                refused(c.report_value(&later, &later_log, &value, manifest(), Seams::default()));
            let expected = format!("the campaign's ['{key}'] are off their types");
            assert!(
                found.starts_with(&expected),
                "{name} under {policy:?}: {found}"
            );
        }
    }
}

fn hosts_with(host: &Value, key: &str, member: Value) -> Value {
    let mut edit = Object::new();
    edit.insert("hosts", Value::Array(vec![with(host, key, member)]));
    Value::Object(edit)
}

fn missing(c: &Campaign, name: &str) -> Value {
    let mut reference = Object::new();
    let path = c.dir().join("missing").join(name);
    reference.insert("path", Value::String(Text::from_os(path.as_os_str())));
    reference.insert("sha256", word(&"0".repeat(64)));
    Value::Object(reference)
}

fn hosts_up_to(c: &mut Campaign, count: usize) {
    let mut hosts = items(at(&c.value, "hosts")).to_vec();
    for at in hosts.len()..count {
        let name = format!("x{at}");
        let outcome = missing(c, &name);
        hosts.push(parsed(&format!(
            r#"{{"id": "{name}", "instance": "i-{name}", "cpu_family": "Graviton",
                "physical_cores": 16, "jobs": 16, "clock": "trusted", "reference": false,
                "outcome": {}}}"#,
            json::line(&outcome)
        )));
    }
    c.fields().insert("hosts", Value::Array(hosts));
}

fn cells_up_to(c: &mut Campaign, count: usize) {
    let mut cells = items(at(&c.value, "cells")).to_vec();
    for at in cells.len()..count {
        let samples = missing(c, &format!("samples-{at}"));
        cells.push(parsed(&format!(
            r#"{{"class": "warm-takeover", "field": "hit_latency", "stratum": "idle-{at}",
                "evidence": "hardware", "host": "h1", "samples": {}}}"#,
            json::line(&samples)
        )));
    }
    c.fields().insert("cells", Value::Array(cells));
}

/// The test counts samples-reader calls and detects outcome reads through the `/proc/self/mem`
/// fault. An earlier control-evidence read can still pass the test.
#[test]
fn host_and_cell_lists_past_their_bounds_are_refused_before_any_evidence_is_read() {
    let limit = usize::try_from(crate::measurement_frame::vocabulary::MAX_HOSTS).expect("a count");
    for (key, fill) in [
        ("hosts", hosts_up_to as fn(&mut Campaign, usize)),
        ("cells", cells_up_to),
    ] {
        let mut c = campaign();
        let cell = c.hit(None, &[]);
        hosts_up_to(&mut c, 3);
        let absent = format!(
            "host x2 outcome file {} is unreadable: No such file or directory",
            quoted(at(&missing(&c, "x2"), "path"))
        );
        fill(&mut c, limit);
        let calls = Cell::new(0);
        let seams = Seams::default().pair(bound(&cell)).reader(counted(&calls));
        let receipt = taken(c.report(log(), manifest(), seams));
        assert_eq!(
            calls.get(),
            1,
            "{key}: the samples reader is called for the bound cell"
        );
        assert_eq!(members(at(&receipt, key)).len(), limit, "{key}");
        holds(&host_reasons(&receipt, "x2"), &absent);
        let unreadable = parsed(&format!(
            r#"{{"path": "/proc/self/mem", "sha256": "{}"}}"#,
            "0".repeat(64)
        ));
        outcomes_at(&mut c, &unreadable);
        let seams = Seams::default().pair(bound(&cell));
        let fault = c
            .report(log(), manifest(), seams)
            .expect_err("the outcome read faults within the bounds");
        assert_eq!(fault.kind(), Kind::Fault, "{key}: {fault}");
        assert!(
            fault
                .to_string()
                .contains("outcome file '/proc/self/mem' cannot be read"),
            "{key}: {fault}"
        );
        fill(&mut c, limit + 1);
        outcomes_at(&mut c, &unreadable);
        let calls = Cell::new(0);
        let seams = Seams::default().pair(bound(&cell)).reader(counted(&calls));
        let found = refused(c.report(log(), manifest(), seams));
        let expected = format!("the campaign's ['{key}'] are off their types");
        assert!(found.starts_with(&expected), "{key}: {found}");
        assert_eq!(
            calls.get(),
            0,
            "{key}: the refusal stands ahead of the outcome fault and of the samples reader's call"
        );
    }
}

fn outcomes_at(c: &mut Campaign, outcome: &Value) {
    let Some(Value::Array(hosts)) = c.fields().get_mut("hosts") else {
        panic!("the campaign lists its hosts");
    };
    for host in hosts.iter_mut() {
        object(host).insert("outcome", outcome.clone());
    }
}

fn first_entry(kind: &str) -> Value {
    items(at(log(), kind))[0].clone()
}

#[test]
fn the_current_policy_path_refuses_a_campaign_missing_its_structure() {
    let mut c = campaign();
    type Edit = Box<dyn Fn(&mut Object)>;
    let cases: Vec<(&str, Edit, &str, &str)> = vec![
        (
            "an unlogged frame pin",
            Box::new(|v| v.insert("frame", first_entry("statistics"))),
            "the campaign names frame ",
            ", which the revision log does not hold",
        ),
        (
            "an unlogged statistics pin",
            Box::new(|v| v.insert("statistics", first_entry("frame"))),
            "the campaign names statistics ",
            ", which the revision log does not hold",
        ),
        (
            "no frame pin",
            Box::new(|v| v.insert("frame", Value::Null)),
            "a campaign naming a policy names no frame, statistics or revision",
            "",
        ),
        (
            "no revision",
            Box::new(|v| {
                v.remove("revision");
            }),
            "a campaign naming a policy names no frame, statistics or revision",
            "",
        ),
        (
            "a header key missing",
            Box::new(|v| {
                object(v.get_mut("header").expect("a header")).remove("rate");
            }),
            "the campaign header keys are not ",
            "",
        ),
        (
            "a cell without a host",
            Box::new(|v| {
                let cell = parsed(
                    r#"{"class": "x", "field": "y", "stratum": "z", "evidence": "hardware"}"#,
                );
                if let Some(Value::Array(cells)) = v.get_mut("cells") {
                    cells.push(cell);
                }
            }),
            "the campaign's ['cells'] are off their types",
            "",
        ),
        (
            "a host without an instance",
            Box::new(|v| {
                if let Some(Value::Array(hosts)) = v.get_mut("hosts") {
                    object(&mut hosts[1]).remove("instance");
                }
            }),
            "the campaign's ['hosts'] are off",
            "",
        ),
    ];
    for (name, edit, message, suffix) in cases {
        let mut value = c.value.clone();
        edit(object(&mut value));
        let found = refused(c.report_value(records(), log(), &value, manifest(), Seams::default()));
        assert!(found.starts_with(message), "{name}: {found}");
        assert!(found.ends_with(suffix), "{name}: {found}");
    }
}

#[test]
fn the_campaign_id_is_the_digest_of_the_records_commit_and_patch() {
    let digests: Vec<&str> = RecordKind::ALL
        .iter()
        .map(|&kind| records().get(kind).sha256())
        .collect();
    let joined = [digests[0], digests[1], digests[2], COMMIT, NO_PATCH].join("/");
    assert_eq!(
        id_of(records(), NO_PATCH).to_string(),
        format!("measure-{}", &hexdigest(joined.as_bytes())[..16])
    );
    assert_ne!(
        id_of(records(), &"f".repeat(64)),
        id_of(records(), NO_PATCH)
    );
    let mut c = campaign();
    c.fields()
        .insert("campaign", word("measure-0000000000000000"));
    holds(
        &reasons(&c.reported()),
        &format!(
            "the campaign id is not {}, the one its records and revision derive",
            id_of(records(), NO_PATCH)
        ),
    );
}

fn committed_files() -> std::collections::HashMap<Text, Vec<u8>> {
    crate::measurement_frame::report_support::held(records())
}

#[test]
fn the_commit_must_hold_the_records_the_campaign_names() {
    let mut c = campaign();
    let shown = Seams::default().held(git_show);
    let found = reasons(&taken(c.report(log(), manifest(), shown)));
    holds(
        &found,
        &format!(
            "revision '{COMMIT}' names no commit of this repository, so nothing shows the records \
             preceded the runs"
        ),
    );
    let files = committed_files();
    let all = Seams::default().held(move |_, _, path| Ok(files.get(path).cloned()));
    let found = reasons(&taken(c.report(log(), manifest(), all)));
    assert!(
        !found
            .iter()
            .any(|reason| reason.contains("preceded the runs")),
        "{found:?}"
    );
    let mut without_policy = committed_files();
    without_policy.insert(
        Text::from(format!("{RECORDS_PATH}/policy.json")),
        b"{}".to_vec(),
    );
    let emptied = Seams::default().held(move |_, _, path| Ok(without_policy.get(path).cloned()));
    let found = reasons(&taken(c.report(log(), manifest(), emptied)));
    holds(
        &found,
        &format!(
            "commit {COMMIT} does not hold policy version {}, so nothing shows it preceded the runs",
            version(RecordKind::Policy)
        ),
    );
}

fn header_mut(c: &mut Campaign) -> &mut Object {
    object(c.fields().get_mut("header").expect("a header"))
}

#[test]
fn header_values_off_their_type_or_the_envelope_name_their_key() {
    let mut c = campaign();
    let header = header_mut(&mut c);
    header.insert("e_max", integer(1 << 27));
    header.insert("rate", word("fast"));
    header.insert("objects_measured", parsed("-1"));
    header.insert("always_miss_saturates", word("unknown"));
    let found = reasons(&c.reported());
    for (key, value) in [
        ("rate", "'fast'"),
        ("objects_measured", "-1"),
        ("always_miss_saturates", "'unknown'"),
    ] {
        holds(&found, &format!("header {key} {value} is off its type"));
    }
    holds(
        &found,
        &format!("header e_max is not the envelope's {}", 1_u64 << 28),
    );
}

#[test]
fn a_null_header_key_makes_only_the_cells_it_applies_to_inconclusive() {
    let mut c = campaign();
    header_mut(&mut c).insert("ticks_per_second", Value::Null);
    header_mut(&mut c).insert("iops", Value::Null);
    c.cell("origin_demand", "simulation", "h1", Some(b"x\n"), &[]);
    c.cell("origin_demand", "hardware", "h1", Some(b"y\n"), &[]);
    let receipt = c.reported();
    let [simulation, hardware] = entries(&receipt)[..] else {
        panic!("two cells");
    };
    holds(
        &reasons(simulation),
        "header ticks_per_second is undeclared for simulation evidence",
    );
    lacks(
        &reasons(simulation),
        "header iops is undeclared for simulation evidence",
    );
    holds(
        &reasons(hardware),
        "header iops is undeclared for hardware evidence",
    );
    assert!(
        members(at(hardware, "header"))
            .get("ticks_per_second")
            .is_none()
    );
}

fn admitted(receipt: &Value) -> Vec<(String, bool)> {
    members(at(receipt, "hosts"))
        .iter()
        .map(|(name, host)| (name.to_string(), at(host, "admitted") == &Value::Bool(true)))
        .collect()
}

fn host_reasons(receipt: &Value, name: &str) -> Vec<String> {
    reasons(at(at(receipt, "hosts"), name))
}

#[test]
fn hosts_count_only_through_their_cpu_familys_admitted_reference_and_core_bound() {
    let mut c = campaign();
    let mut hosts = items(at(&c.value, "hosts")).to_vec();
    hosts.extend([
        c.host("h2", false, Some(b"other outcomes\n"), &[]),
        c.host("h3", false, None, &[("jobs", integer(17))]),
        c.host("h4", false, None, &[("jobs", integer(0))]),
        c.host("h5", false, None, &[("physical_cores", Value::Null)]),
        c.host("x1", true, None, &[("cpu_family", word("Xeon"))]),
    ]);
    let mut bad = c.host("h6", false, None, &[]);
    object(at_mut(&mut bad, "outcome")).insert("sha256", word(&"0".repeat(64)));
    let bad_path = at(at(&bad, "outcome"), "path").clone();
    hosts.push(bad);
    c.fields().insert("hosts", Value::Array(hosts));
    for name in ["h1", "h2", "h3", "x1", "nobody"] {
        let count = items(at(&c.value, "cells")).len() as u64;
        let data = samples_file(&[700 + count; 10], "hit", "request-weighted", 0, &[]);
        c.cell("hit_latency", "hardware", name, Some(&data), &[]);
    }
    let cells = items(at(&c.value, "cells")).to_vec();
    let binding = Seams::default().binding(move |_, _, admitted: &Object| {
        let mut bound = Object::new();
        for cell in &cells {
            let client = match at(cell, "host") {
                Value::String(host) => admitted
                    .get_text(host)
                    .map(|admission| at(admission, "instance").clone()),
                _ => None,
            };
            let mut run = Object::new();
            run.insert("run", word("r"));
            run.insert("workload", word("request-weighted"));
            run.insert("phase", word("idle"));
            run.insert("client", client.unwrap_or(Value::Null));
            let Value::String(digest) = at(at(cell, "samples"), "sha256") else {
                panic!("a text digest");
            };
            bound.insert(digest.clone(), Value::Object(run));
        }
        Ok((parsed(r#"{"verdict": "pass", "reasons": []}"#), bound))
    });
    let receipt = taken(c.report(log(), &supported(), binding));
    let expected = [
        ("ref", true),
        ("h1", true),
        ("h2", false),
        ("h3", false),
        ("h4", false),
        ("h5", false),
        ("x1", false),
        ("h6", false),
    ];
    assert_eq!(
        admitted(&receipt),
        expected
            .map(|(name, admitted)| (name.to_string(), admitted))
            .to_vec()
    );
    holds(
        &host_reasons(&receipt, "h2"),
        "host h2's outcome digest differs from reference host ref's",
    );
    holds(
        &host_reasons(&receipt, "h3"),
        "host h3 runs more jobs than its physical cores",
    );
    holds(
        &host_reasons(&receipt, "h4"),
        "host h4 declares no positive jobs and physical_cores",
    );
    holds(
        &host_reasons(&receipt, "h5"),
        "host h5 declares no positive jobs and physical_cores",
    );
    holds(
        &host_reasons(&receipt, "x1"),
        "host x1's CPU family Xeon is not the header's Graviton",
    );
    holds(
        &host_reasons(&receipt, "h6"),
        &format!(
            "host h6 outcome file {} is not the file its SHA-256 names",
            quoted(&bad_path)
        ),
    );
    let entries = entries(&receipt);
    let by_host = |name: &str| {
        let at_cell = ["h1", "h2", "h3", "x1", "nobody"]
            .iter()
            .position(|host| *host == name);
        reasons(entries[at_cell.expect("a named cell")])
    };
    lacks(&by_host("h1"), "host h1 is not admitted");
    for name in ["h2", "h3", "x1"] {
        holds(&by_host(name), &format!("host {name} is not admitted"));
    }
    holds(
        &by_host("nobody"),
        "the cell names an undeclared host 'nobody'",
    );
}

#[test]
fn a_family_with_two_references_or_an_inadmissible_reference_admits_no_host() {
    let mut c = campaign();
    let hosts = vec![
        c.host("ref", true, None, &[("jobs", integer(17))]),
        c.host("h1", false, None, &[]),
    ];
    c.fields().insert("hosts", Value::Array(hosts));
    holds(
        &host_reasons(&c.reported(), "h1"),
        "reference host ref is not admitted on its own",
    );
    let two_references = vec![
        c.host("ref", true, None, &[]),
        c.host("h1", true, None, &[]),
    ];
    c.fields().insert("hosts", Value::Array(two_references));
    holds(
        &host_reasons(&c.reported(), "h1"),
        "CPU family Graviton has 2 reference hosts, not one",
    );
}

#[test]
fn an_untrusted_clock_degrades_every_cell_of_its_host() {
    let mut c = campaign();
    if let Some(Value::Array(hosts)) = c.fields().get_mut("hosts") {
        object(&mut hosts[1]).insert("clock", word("untrusted"));
    }
    c.hit(None, &[]);
    c.cell("certified_cut", "hardware", "h1", Some(b"cut\n"), &[]);
    c.cell("goodput", "hardware", "h1", Some(b"bytes\n"), &[]);
    let receipt = c.reported();
    let cells = entries(&receipt);
    let degraded: Vec<&Value> = cells.iter().map(|cell| at(cell, "degraded")).collect();
    assert_eq!(degraded, [&Value::Bool(true); 3]);
    holds(
        &reasons(cells[2]),
        "host h1's clock is untrusted, so its cells read degraded",
    );
}

#[test]
fn no_control_counts_as_reached_without_a_judge_of_its_evidence() {
    let mut c = campaign();
    let controls = object(c.fields().get_mut("controls").expect("controls"));
    controls.remove("foreground-hog");
    object(controls.get_mut("always-miss").expect("always-miss"))
        .insert("observed", word("retention-holds"));
    let leaked = object(
        controls
            .get_mut("leaked-capacity")
            .expect("leaked-capacity"),
    );
    object(leaked.get_mut("evidence").expect("evidence")).insert("sha256", word(&"0".repeat(64)));
    let path = at(
        at(at(at(&c.value, "controls"), "leaked-capacity"), "evidence"),
        "path",
    )
    .clone();
    let receipt = c.reported();
    let found: Vec<String> = reasons(&receipt)
        .into_iter()
        .filter(|reason| reason.contains("control"))
        .collect();
    assert_eq!(
        found,
        [
            AA_UNREACHED.to_string(),
            "control always-miss observed 'retention-holds', not its declared 'retention-fails'"
                .to_string(),
            format!(
                "control leaked-capacity evidence {} is not the file its SHA-256 names",
                quoted(&path)
            ),
            "control foreground-hog is unrun".to_string(),
            reporting("advertised-rate", "uncredited"),
            DRIFT_UNREACHED.to_string(),
        ]
    );
    let withheld: Vec<Value> = found.iter().map(|reason| word(reason)).collect();
    let mut ranking = Object::new();
    ranking.insert("withheld", Value::Array(withheld));
    assert_eq!(at(&receipt, "ranking"), &Value::Object(ranking));
}

#[test]
fn a_hardware_column_never_passes_from_simulation_evidence() {
    let mut c = campaign();
    c.cell("hit_latency", "simulation", "h1", None, &[]);
    assert_eq!(
        only(&c.reported()),
        &parsed(
            r#"{"verdict": "inconclusive", "reasons": [
                "field hit_latency admits no simulation evidence; a column credits only its own kind"]}"#
        )
    );
}

#[test]
fn a_cell_naming_no_frame_field_class_or_kind_is_inconclusive() {
    for (key, value) in [
        ("field", "bind_rate"),
        ("class", "cold-host-loss"),
        ("evidence", "survey"),
    ] {
        let mut c = campaign();
        c.hit(None, &[(key, word(value))]);
        assert_eq!(
            reasons(only(&c.reported())),
            ["the cell names no frame field, class or evidence kind"],
            "{key}"
        );
    }
}

#[test]
fn a_field_without_a_samples_reader_never_passes_on_admitted_samples() {
    for field in ["peak_ram", "s_membership", "authority", "fill_latency"] {
        let mut c = campaign();
        let cell = c.cell(field, "hardware", "h1", None, &[]);
        let receipt = taken(c.report(log(), &supported(), Seams::default().pair(bound(&cell))));
        let entry = only(&receipt);
        assert_eq!(verdict(entry), "inconclusive", "{field}");
        assert_eq!(
            reasons(entry),
            [format!("no judge on this revision reads {field} evidence")]
        );
        assert!(members(entry).get("summary").is_none(), "{field}");
    }
}

#[test]
fn a_hardware_cell_without_a_reader_names_its_platform_row() {
    let mut c = campaign();
    let row = parsed(r#"{"platform_row": "nope"}"#);
    c.cell("peak_ram", "hardware", "h1", None, &[("header", row)]);
    c.cell("rto", "hardware", "h1", Some(b"y\n"), &[]);
    c.cell("origin_demand", "simulation", "h1", Some(b"z\n"), &[]);
    let receipt = c.reported();
    let found: Vec<Vec<String>> = entries(&receipt).into_iter().map(reasons).collect();
    assert_eq!(
        found,
        [
            vec![
                "platform row 'nope' is not in the manifest".to_string(),
                "no judge on this revision reads peak_ram evidence".to_string(),
            ],
            vec![
                "Inconclusive: platform row unsupported".to_string(),
                "no judge on this revision reads rto evidence".to_string(),
            ],
            vec!["no judge on this revision reads origin_demand evidence".to_string()],
        ]
    );
}

fn latencies(latency: u64, count: usize) -> Vec<u8> {
    samples_file(&vec![latency; count], "hit", "request-weighted", 0, &[])
}

fn cells_mut(c: &mut Campaign) -> &mut Vec<Value> {
    match c.fields().get_mut("cells") {
        Some(Value::Array(cells)) => cells,
        other => panic!("the campaign's cells are a list, not {other:?}"),
    }
}

#[test]
fn distinct_runs_evidence_kinds_and_separator_strings_keep_distinct_identities() {
    let mut c = campaign();
    let first = c.hit(None, &[]);
    c.hit(Some(&latencies(900, 4000)), &[]);
    c.cell("origin_demand", "hardware", "h1", Some(b"a\n"), &[]);
    c.cell("origin_demand", "simulation", "h1", Some(b"a\n"), &[]);
    c.hit(None, &[("stratum", word("idle/x"))]);
    let samples = at(&first, "samples").clone();
    object(cells_mut(&mut c).last_mut().expect("a cell")).insert("samples", samples.clone());
    let receipt = c.reported();
    assert_eq!(entries(&receipt).len(), 5);
    let mut kinds: Vec<String> = entries(&receipt)
        .into_iter()
        .map(|e| string(at(e, "evidence")))
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        ["hardware", "hardware", "hardware", "hardware", "simulation"]
    );
    let first_key = key_of(
        &id_of(records(), NO_PATCH),
        "hit_latency",
        "idle",
        &first,
        integer(1),
    );
    assert!(members(at(&receipt, "cells")).get(&first_key).is_some());
    let kept = members(at(&receipt, "cells")).clone();
    c.hit(None, &[("header", parsed(r#"{"rate": 2000}"#))]);
    object(cells_mut(&mut c).last_mut().expect("a cell")).insert("samples", samples);
    let receipt = c.reported();
    assert_eq!(members(at(&receipt, "cells")), &kept);
    assert_eq!(
        at(at(at_value(&kept, &first_key), "header"), "rate"),
        &integer(1000)
    );
    holds(
        &reasons(&receipt),
        &format!("cell {first_key} repeats a run identity"),
    );
}

#[test]
fn a_bound_samples_cell_still_reads_inconclusive_for_its_unbound_class() {
    let mut c = campaign();
    let cell = c.hit(None, &[]);
    let found = reasons(only(&c.reported()));
    holds(&found, "Inconclusive: platform row unsupported");
    holds(
        &found,
        "the hit gate admitted these samples for no non-null candidate-arm run of a decided cell",
    );
    let receipt = taken(c.report(log(), &supported(), Seams::default().pair(bound(&cell))));
    let entry = only(&receipt);
    assert_eq!(reasons(entry), UNBOUND);
    assert_eq!(verdict(entry), "inconclusive");
    assert_eq!(
        at(entry, "run"),
        &parsed(r#"{"id": "r", "workload": "request-weighted"}"#)
    );
    assert!(members(entry).get("summary").is_some());
}

#[test]
fn a_platform_row_outside_the_manifest_is_named_apart_from_an_unsupported_one() {
    let mut c = campaign();
    header_mut(&mut c).insert("platform_row", word("riscv-ebs"));
    c.hit(None, &[]);
    let found = reasons(only(&c.reported()));
    holds(&found, "platform row 'riscv-ebs' is not in the manifest");
    lacks(&found, "Inconclusive: platform row unsupported");
}

#[test]
fn a_bound_cell_on_another_phase_or_client_names_the_mismatch() {
    let mut c = campaign();
    let cell = c.hit(None, &[]);
    let elsewhere = bind(&cell, "i-ref", "publish", "request-weighted");
    let receipt = taken(c.report(log(), &supported(), Seams::default().pair(elsewhere)));
    let found = reasons(only(&receipt));
    holds(
        &found,
        "the cell's stratum idle is not hit-gate run r's phase publish",
    );
    holds(
        &found,
        "host h1 is not hit-gate run r's client instance i-ref",
    );
    object(&mut cells_mut(&mut c)[0]).insert("host", word("nobody"));
    let receipt = taken(c.report(log(), &supported(), Seams::default().pair(bound(&cell))));
    let entry = only(&receipt);
    assert!(members(entry).get("summary").is_none());
    holds(
        &reasons(entry),
        "host nobody is not hit-gate run r's client instance i-h1",
    );
}

#[test]
fn a_cell_header_overrides_the_campaign_header_for_its_own_kind() {
    let mut c = campaign();
    c.hit(None, &[("header", parsed(r#"{"rate": 2000}"#))]);
    c.hit(
        Some(&latencies(900, 4000)),
        &[("header", parsed(r#"{"rate": "fast"}"#))],
    );
    let receipt = c.reported();
    let cells = entries(&receipt);
    let rates: Vec<&Value> = cells.iter().map(|e| at(at(e, "header"), "rate")).collect();
    assert_eq!(rates, [&integer(2000), &word("fast")]);
    holds(&reasons(cells[1]), "header rate 'fast' is off its type");
}

#[test]
fn a_cell_rate_off_the_offered_rate_is_named_on_the_cell() {
    let Filled {
        document,
        records,
        log,
    } = filled();
    let mut c = Campaign::new(&records);
    let rate = |rate: u64| ("header", parsed(&format!(r#"{{"rate": {rate}}}"#)));
    let on_bound = c.hit(None, &[rate(2000)]);
    c.cell(
        "origin_demand",
        "simulation",
        "h1",
        Some(b"x\n"),
        &[rate(2000)],
    );
    c.hit(Some(&latencies(900, 4000)), &[rate(1000)]);
    let seams = Seams::default().holding(&records).pair(bound(&on_bound));
    let receipt = taken(c.report(&log, &document, seams));
    let [off, simulated, on] = entries(&receipt)[..] else {
        panic!("three cells");
    };
    let reason = "header rate 2000 is not the qualification's offered rate 1000";
    let rates: Vec<&Value> = [off, simulated, on]
        .iter()
        .map(|e| at(at(e, "header"), "rate"))
        .collect();
    assert_eq!(rates, [&integer(2000), &integer(2000), &integer(1000)]);
    assert!(members(off).get("summary").is_some());
    holds(&reasons(off), reason);
    holds(&reasons(simulated), reason);
    let mut rest = reasons(on);
    rest.extend(reasons(&receipt));
    assert!(!rest.iter().any(|r| r.contains("offered rate")), "{rest:?}");
}

#[test]
fn a_cell_cpu_family_off_its_host_and_a_cell_platform_row_are_judged_on_the_cell() {
    let mut c = campaign();
    let header = parsed(r#"{"cpu_family": "Xeon", "platform_row": "nope"}"#);
    let off_host = c.hit(None, &[("header", header)]);
    c.hit(Some(&latencies(900, 4000)), &[]);
    let receipt = taken(c.report(log(), &supported(), Seams::default().pair(bound(&off_host))));
    let [off, on] = entries(&receipt)[..] else {
        panic!("two cells");
    };
    let named = [
        "header cpu_family Xeon is not host h1's Graviton",
        "platform row 'nope' is not in the manifest",
    ];
    let effective = at(off, "header");
    assert_eq!(
        (at(effective, "cpu_family"), at(effective, "platform_row")),
        (&word("Xeon"), &word("nope"))
    );
    assert!(members(off).get("summary").is_some());
    let mut expected: Vec<&str> = named.to_vec();
    expected.extend(UNBOUND);
    assert_eq!(reasons(off), expected);
    for reason in named {
        lacks(&reasons(on), reason);
    }
    assert_eq!(
        admitted(&receipt),
        [("ref".to_string(), true), ("h1".to_string(), true)]
    );
    header_mut(&mut c).insert("platform_row", word("riscv-ebs"));
    cells_mut(&mut c).clear();
    c.hit(
        None,
        &[("header", parsed(r#"{"platform_row": "x86_64-nitro-ebs"}"#))],
    );
    let found = reasons(only(&c.reported()));
    holds(&found, "Inconclusive: platform row unsupported");
    lacks(&found, "platform row 'riscv-ebs' is not in the manifest");
}

fn gate_reasons(receipt: &Value) -> Vec<String> {
    reasons(at(receipt, "hit_gate"))
}

fn patched(patch: &str, gated: bool) -> (Value, usize) {
    let mut c = campaign();
    object(c.fields().get_mut("revision").expect("a revision")).insert("patch_sha256", word(patch));
    c.fields()
        .insert("campaign", Value::String(id_of(records(), patch)));
    if gated {
        let gate = c.file("gate", b"{}\n");
        c.fields().insert("hit_gate", gate);
    }
    let cell = c.hit(None, &[]);
    let calls = Cell::new(0);
    let counting = counted(&calls);
    let seams = Seams::default().pair(bound(&cell)).reader(counting);
    let receipt = taken(c.report(log(), &supported(), seams));
    (receipt, calls.get())
}

#[test]
fn a_patched_campaign_binds_no_hit_gate_samples_and_an_unpatched_one_binds_them() {
    let other = "e".repeat(64);
    let named = format!(
        "the hit gate's lane admits only an unmodified tree of the commit, so no gate run is a \
         build of patch {other}"
    );
    let (receipt, calls) = patched(&other, true);
    assert_eq!(calls, 0);
    let entry = only(&receipt);
    assert_eq!(verdict(at(&receipt, "hit_gate")), "inconclusive");
    assert_eq!(
        gate_reasons(&receipt),
        [
            FAULTED.to_string(),
            format!("{named}; an unpatched campaign declares {NO_PATCH}"),
        ]
    );
    for key in ["run", "summary"] {
        assert!(members(entry).get(key).is_none(), "{key}");
    }
    let (key, _) = members(at(&receipt, "cells"))
        .iter()
        .next()
        .expect("a cell");
    assert!(key.to_string().contains(&other), "{key}");
    let (receipt, calls) = patched(NO_PATCH, true);
    assert_eq!(calls, 1);
    assert_eq!(gate_reasons(&receipt), [FAULTED]);
    for key in ["run", "summary"] {
        assert!(members(only(&receipt)).get(key).is_some(), "{key}");
    }
    assert_eq!(
        NO_PATCH,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let (receipt, _) = patched(&other, false);
    assert_eq!(gate_reasons(&receipt), [FAULTED]);
}

/// When the declared campaign ID differs from the derived ID, the gate reports `inconclusive` and
/// lists its reasons in order: `UNESTABLISHED` first and the patch reason second. An unpatched
/// tree leaves `UNESTABLISHED` alone.
#[test]
fn a_patched_campaign_of_an_unestablished_id_names_the_registration_ahead_of_the_patch() {
    let other = "e".repeat(64);
    let gate_of = |patch: &str| {
        let mut c = campaign();
        object(c.fields().get_mut("revision").expect("a revision"))
            .insert("patch_sha256", word(patch));
        c.fields().insert("campaign", word(ANOTHER_ID));
        let gate = c.file("gate", b"{}\n");
        c.fields().insert("hit_gate", gate);
        let cell = c.hit(None, &[]);
        let seams = Seams::default().pair(bound(&cell));
        let receipt = taken(c.report(log(), &supported(), seams));
        for key in ["run", "summary"] {
            assert!(members(only(&receipt)).get(key).is_none(), "{key}");
        }
        at(&receipt, "hit_gate").clone()
    };
    let h = gate_of(&other);
    assert_eq!(verdict(&h), "inconclusive");
    assert_eq!(
        reasons(&h),
        [
            UNESTABLISHED.to_string(),
            format!(
                "the hit gate's lane admits only an unmodified tree of the commit, so no gate run \
                 is a build of patch {other}; an unpatched campaign declares {NO_PATCH}"
            ),
        ]
    );
    let unpatched = gate_of(NO_PATCH);
    assert_eq!(verdict(&unpatched), "inconclusive");
    assert_eq!(reasons(&unpatched), [UNESTABLISHED]);
}

#[test]
fn a_rate_off_the_offered_rate_and_campaign_labels_are_named() {
    let Filled {
        document,
        records,
        log,
    } = filled();
    let mut c = Campaign::new(&records);
    header_mut(&mut c).insert("rate", integer(2000));
    let receipt = taken(c.report(&log, &document, Seams::default().holding(&records)));
    holds(
        &reasons(&receipt),
        "header rate 2000 is not the qualification's offered rate 1000",
    );
    header_mut(&mut c).insert("rate", Value::Null);
    let receipt = taken(c.report(&log, &document, Seams::default().holding(&records)));
    let found = reasons(&receipt);
    assert!(
        !found
            .iter()
            .any(|reason| reason.starts_with("header rate ")),
        "{found:?}"
    );
}

#[test]
fn a_null_hardware_key_leaves_simulation_hosts_admitted_and_a_null_e_max_matches_any_envelope() {
    let mut c = campaign();
    header_mut(&mut c).insert("cpu_family", Value::Null);
    header_mut(&mut c).insert("e_max", Value::Null);
    c.cell("origin_demand", "simulation", "h1", Some(b"x\n"), &[]);
    let receipt = c.reported();
    assert_eq!(
        admitted(&receipt),
        [("ref".to_string(), true), ("h1".to_string(), true)]
    );
    assert!(!reasons(&receipt).iter().any(|r| r.contains("e_max")));
    holds(
        &reasons(only(&receipt)),
        "header e_max is undeclared for simulation evidence",
    );
}

#[test]
fn an_off_type_platform_row_reads_inconclusive() {
    for (row, spelled) in [
        (parsed(r#"["x"]"#), "['x']"),
        (parsed(r#"{"row": 1}"#), "{'row': 1}"),
    ] {
        let mut c = campaign();
        header_mut(&mut c).insert("platform_row", row.clone());
        c.hit(None, &[]);
        let receipt = c.reported();
        holds(
            &reasons(&receipt),
            &format!("header platform_row {spelled} is off its type"),
        );
        holds(
            &reasons(only(&receipt)),
            &format!("platform row {spelled} is not in the manifest"),
        );
    }
}

fn summary_of(c: &mut Campaign, data: &[u8], field: &str, workload: &str) -> Value {
    let cell = c.cell(field, "hardware", "h1", Some(data), &[]);
    let pair = bind(&cell, "i-h1", "idle", workload);
    let receipt = taken(c.report(log(), manifest(), Seams::default().pair(pair)));
    entries(&receipt).last().copied().expect("a cell").clone()
}

fn close(found: &Value, expected: f64) {
    let Value::Float(number) = found else {
        panic!("a float, not {found:?}");
    };
    assert!(
        (number - expected).abs() < 5e-7,
        "{number} is {expected} to six places"
    );
}

#[test]
fn the_4000_request_h_cell_reports_p99_a_wilson_edge_at_the_report_level_and_size_strata() {
    let mut values = vec![700; 3990];
    values.push(3000);
    values.extend([3500; 9]);
    let data = samples_file(&values, "hit", "request-weighted", 0, &[]);
    let entry = summary_of(&mut campaign(), &data, "hit_latency", "request-weighted");
    let summary = at(&entry, "summary");
    assert_eq!(
        at(summary, "strata"),
        &parsed(r#"{"hit": 4000, "miss": 0, "refused": 0, "error": 0}"#)
    );
    let hits = at(summary, "hits");
    assert_eq!(
        at(hits, "p99"),
        &parsed(r#"{"kind": "quantile", "value_us": 700}"#)
    );
    let p999 = at(hits, "p999");
    assert_eq!(
        (
            at(p999, "kind"),
            at(p999, "threshold_ms"),
            at(p999, "exceedances")
        ),
        (&word("edge"), &Value::Float(3.0), &integer(10))
    );
    close(at(p999, "low"), 0.001048);
    close(at(p999, "high"), 0.005951);
    let sizes = at(summary, "sizes");
    let mut keys: Vec<String> = members(sizes)
        .iter()
        .map(|(key, _)| key.to_string())
        .collect();
    keys.sort();
    assert_eq!(keys, ["15743", "241011", "8076", "8192"]);
    let size = at(sizes, "8192");
    assert_eq!(at(size, "requests"), &integer(1000));
    assert_eq!(at(at(size, "p99"), "kind"), &word("quantile"));
    assert_eq!(at(at(size, "p999"), "kind"), &word("edge"));
}

#[test]
fn h_pools_only_the_routed_owner_and_counts_residual_owners_apart() {
    let mut extra = vec![(9000, "hit", 1); 6000];
    extra.push((9000, "miss", 1));
    let data = samples_file(&[700; 4000], "hit", "request-weighted", 0, &extra);
    let entry = summary_of(&mut campaign(), &data, "hit_latency", "request-weighted");
    let summary = at(&entry, "summary");
    assert_eq!(at(at(summary, "hits"), "requests"), &integer(4000));
    assert_eq!(
        at(at(summary, "hits"), "p99"),
        &parsed(r#"{"kind": "quantile", "value_us": 700}"#)
    );
    assert_eq!(
        at(summary, "residual"),
        &parsed(r#"{"hit": 6000, "miss": 1, "refused": 0, "error": 0}"#)
    );
}

#[test]
fn each_quantile_edge_is_rated_against_its_own_ceiling_of_the_workload() {
    let mut c = campaign();
    let data = samples_file(&[1500; 60], "hit", "large-object", 0, &[]);
    let entry = summary_of(&mut c, &data, "hit_latency", "large-object");
    let hits = at(at(&entry, "summary"), "hits");
    let p90 = at(hits, "p90");
    assert_eq!(
        (
            at(p90, "kind"),
            at(p90, "threshold_ms"),
            at(p90, "exceedances")
        ),
        (&word("edge"), &Value::Float(1.0), &integer(60))
    );
    assert_eq!(at(at(hits, "p999"), "kind"), &word("beyond the sample"));
    let data = samples_file(&[4000; 4000], "hit", "large-object", 0, &[]);
    let entry = summary_of(&mut c, &data, "hit_latency", "large-object");
    let p999 = at(at(at(&entry, "summary"), "hits"), "p999");
    assert_eq!(
        (at(p999, "threshold_ms"), at(p999, "exceedances")),
        (&Value::Float(5.0), &integer(0))
    );
}

#[test]
fn the_request_tail_reports_one_tail_per_outcome_and_leaves_errors_inconclusive() {
    let mut extra = vec![(800, "miss", 0); 99];
    extra.push((9, "error", 0));
    let data = samples_file(&[500; 3900], "hit", "request-weighted", 0, &extra);
    let entry = summary_of(&mut campaign(), &data, "request_tail", "request-weighted");
    let tails = at(at(&entry, "summary"), "tails");
    assert_eq!(
        at(at(tails, "hit"), "p99"),
        &parsed(r#"{"kind": "quantile", "value_us": 500}"#)
    );
    assert_eq!(at(at(tails, "miss"), "requests"), &integer(99));
    assert_eq!(
        at(at(tails, "miss"), "p50"),
        &parsed(r#"{"kind": "quantile", "value_us": 800}"#)
    );
    holds(
        &reasons(&entry),
        "the samples format records no timeout or deadline, so 1 error outcomes cannot be \
         censored at a deadline",
    );
}

#[test]
fn the_request_tail_counts_routed_and_residual_requests_beside_its_pooled_tails() {
    let data = samples_file(
        &[500; 4000],
        "hit",
        "request-weighted",
        0,
        &[(900, "hit", 1); 6000],
    );
    let entry = summary_of(&mut campaign(), &data, "request_tail", "request-weighted");
    let summary = at(&entry, "summary");
    assert_eq!(
        at(at(at(summary, "tails"), "hit"), "requests"),
        &integer(10_000)
    );
    assert_eq!(
        (
            at(at(summary, "routed"), "hit"),
            at(at(summary, "residual"), "hit")
        ),
        (&integer(4000), &integer(6000))
    );
}

#[test]
fn one_bound_file_is_decoded_once_for_both_reader_fields() {
    let mut c = campaign();
    let cell = c.hit(None, &[]);
    c.cell("request_tail", "hardware", "h1", None, &[]);
    object(&mut cells_mut(&mut c)[1]).insert("samples", at(&cell, "samples").clone());
    let parses = Cell::new(0);
    let counting = counted(&parses);
    let seams = Seams::default().pair(bound(&cell)).reader(counting);
    let receipt = taken(c.report(log(), manifest(), seams));
    assert_eq!(parses.get(), 1);
    let keys: Vec<Vec<String>> = entries(&receipt)
        .into_iter()
        .map(|entry| {
            let mut keys: Vec<String> = members(at(entry, "summary"))
                .iter()
                .map(|(key, _)| key.to_string())
                .collect();
            keys.sort();
            keys
        })
        .collect();
    assert_eq!(
        keys,
        [
            ["hits", "residual", "sizes", "strata"],
            ["residual", "routed", "strata", "tails"],
        ]
    );
}

fn malformed_entry(data: &[u8]) -> Value {
    let mut c = campaign();
    let cell = c.hit(Some(data), &[]);
    let receipt = taken(c.report(log(), manifest(), Seams::default().pair(bound(&cell))));
    only(&receipt).clone()
}

#[test]
fn a_malformed_or_oversized_samples_file_reads_inconclusive_without_a_summary() {
    let good = latencies(700, 10);
    let end = good
        .iter()
        .position(|&byte| byte == b'\n')
        .expect("a header line");
    let (head, body) = (&good[..end], &good[end + 1..]);
    let mut header = parsed(std::str::from_utf8(head).expect("a UTF-8 header"));
    object(&mut header).insert("weights", parsed("[9, 9, 9, 9]"));
    let line = |sample: &str| [head, b"\n", sample.as_bytes(), b"\n"].concat();
    let cases: Vec<(&str, Vec<u8>, &str, bool)> = vec![
        (
            "not samples",
            b"[1]\n".to_vec(),
            "Refusal: the samples header is not",
            false,
        ),
        (
            "changed weights",
            [json::line(&header).as_bytes(), b"\n", body].concat(),
            "Refusal: the samples header is not",
            false,
        ),
        (
            "an admission before the send",
            line(r#"[10, 5, 5, 20, 0, "hit", 0]"#),
            "Refusal: a sample is not",
            false,
        ),
        (
            "a boolean source",
            line(r#"[10, 10, 10, 20, 0, "hit", true]"#),
            "Refusal: a sample is not",
            false,
        ),
        (
            "no final line feed",
            good[..good.len() - 1].to_vec(),
            "Refusal: the samples file holds another line count than a header and the protocol's \
             None requests, at most 4194304",
            true,
        ),
        (
            "two lines of no JSON and no final line feed",
            b"x\ny".to_vec(),
            "Refusal: the samples file holds another line count than a header and the protocol's \
             None requests, at most 4194304",
            true,
        ),
    ];
    for (name, data, reason, whole) in cases {
        let entry = malformed_entry(&data);
        let found = reasons(&entry);
        if whole {
            let mut expected = vec!["Inconclusive: platform row unsupported".to_string()];
            expected.extend(UNBOUND.map(String::from));
            expected.push(reason.to_string());
            assert_eq!(found, expected, "{name}");
        } else {
            assert!(
                found.iter().any(|r| r.starts_with(reason)),
                "{name}: {found:?}"
            );
        }
        assert!(members(&entry).get("summary").is_none(), "{name}");
    }
    let entry = malformed_entry(&good);
    assert!(members(&entry).get("summary").is_some());
}

#[test]
fn a_terminated_samples_file_off_the_protocols_count_is_refused_before_any_line_is_decoded() {
    let Filled {
        document,
        records,
        log,
    } = filled();
    for (data, summarized) in [(b"x\ny\n".to_vec(), false), (latencies(700, 4000), true)] {
        let mut c = Campaign::new(&records);
        let cell = c.hit(Some(&data), &[]);
        let seams = Seams::default().holding(&records).pair(bound(&cell));
        let receipt = taken(c.report(&log, &document, seams));
        let entry = only(&receipt);
        assert_eq!(
            members(entry).get("summary").is_some(),
            summarized,
            "{summarized}"
        );
        let mut expected: Vec<String> = UNBOUND.map(String::from).to_vec();
        if !summarized {
            expected.push(
                "Refusal: the samples file holds another line count than a header and the \
                 protocol's 4000 requests, at most 4194304"
                    .to_string(),
            );
        }
        assert_eq!(reasons(entry), expected, "{summarized}");
    }
}

#[test]
fn raw_evidence_off_its_digest_makes_its_cell_inconclusive() {
    let mut c = campaign();
    let cell = c.hit(None, &[]);
    let path = string(at(at(&cell, "samples"), "path"));
    std::fs::write(&path, latencies(701, 4000)).expect("the samples file is written");
    let receipt = taken(c.report(log(), manifest(), Seams::default().pair(bound(&cell))));
    holds(
        &reasons(only(&receipt)),
        &format!(
            "cell samples {} is not the file its SHA-256 names",
            quoted(at(at(&cell, "samples"), "path"))
        ),
    );
}

#[test]
fn a_hit_gate_file_off_its_digest_names_it() {
    let mut c = campaign();
    let gate = c.file("hit-gate.json", b"{}");
    c.fields().insert("hit_gate", gate.clone());
    std::fs::write(string(at(&gate, "path")), b"[]").expect("the gate file is written");
    let receipt = c.reported();
    let h = at(&receipt, "hit_gate");
    assert_eq!(verdict(h), "inconclusive");
    assert_eq!(
        reasons(h),
        [
            format!(
                "hit-gate campaign {} is not the file its SHA-256 names",
                quoted(at(&gate, "path"))
            ),
            FAULTED.to_string(),
        ]
    );
}

#[test]
fn null_budgets_read_unscored_and_h_reads_no_class_verdict() {
    let mut c = campaign();
    let gate = c.file("hit-gate.json", &no_run_gate(COMMIT));
    c.fields().insert("hit_gate", gate);
    let receipt = c.reported();
    let h = at(&receipt, "hit_gate");
    assert_eq!(verdict(h), "handoff");
    let mut keys: Vec<String> = members(h).iter().map(|(key, _)| key.to_string()).collect();
    keys.sort();
    assert_eq!(
        keys,
        ["gate", "handoff", "reasons", "receipt_sha256", "verdict"]
    );
    let provenance = at(h, "gate");
    assert_eq!(
        at(provenance, "manifest_sha256"),
        &Value::String(digest().clone())
    );
    assert_eq!(at(provenance, "judge_sha256"), &word(GATE_JUDGE));
    holds(&reasons(h), FAULTED);
    assert!(!json::line(h).contains("p999"));
    let outcomes = at(&receipt, "outcomes");
    let unscored = members(outcomes)
        .iter()
        .flat_map(|(_, rows)| members(rows).iter())
        .filter(|(member, value)| *member != "fill_latency" && *value == word("unscored"))
        .count();
    holds(
        &strings(at(&receipt, "open")),
        &format!("{unscored} budget rows hold no accepted budget and read unscored"),
    );
    for (class, _) in crate::measurement_frame::vocabulary::CLASSES {
        assert_eq!(
            at(at(outcomes, class), "hit_latency"),
            &word("inconclusive")
        );
    }
    let warm = at(outcomes, "warm-takeover");
    assert_eq!(at(warm, "fill_latency"), &word("unscored"));
    assert_eq!(at(warm, "rto"), &word("unscored"));
    assert_eq!(
        at(at(outcomes, "volume-loss-control"), "retained_hit_recovery"),
        &word("inconclusive")
    );
    assert_eq!(verdict(&receipt), "handoff");
}

fn tight_first(first: bool) -> Value {
    let mut q = crate::measurement_frame::samples_support::qualification().clone();
    let workloads = members(at(&q, "workloads")).clone();
    let mut tight = members(at_value(&workloads, "request-weighted")).clone();
    tight.insert("p90_ms", Value::Float(0.5));
    tight.insert("p99_ms", Value::Float(2.0));
    let mut ordered = Object::new();
    if first {
        ordered.insert("tight", Value::Object(tight.clone()));
    }
    for (name, workload) in workloads.iter() {
        ordered.insert(name.clone(), workload.clone());
    }
    if !first {
        ordered.insert("tight", Value::Object(tight));
    }
    object(&mut q).insert("workloads", Value::Object(ordered));
    q
}

fn at_value<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

#[test]
fn each_workload_takes_its_own_ceilings_whatever_its_place_in_the_manifest() {
    let tree = crate::measurement_frame::frame_support::Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    for first in [true, false] {
        let q = tight_first(first);
        let sha256 = Value::String(Text::from(crate::measurement_frame::records::canonical(&q)));
        let pinned = move |frame: &mut Value| {
            object(at_mut(frame, "hit_gate")).insert("qualification_sha256", sha256.clone());
        };
        let (built, log) = build(Some(&pinned), None, None, true);
        crate::measurement_frame::check(&mut sources, &built, &log, &q, None)
            .unwrap_or_else(|refusal| panic!("the records check under {first}: {refusal}"));
        let data = String::from_utf8(latencies(2500, 4000))
            .expect("UTF-8 samples")
            .replace(
                r#""workload": "request-weighted""#,
                r#""workload": "tight""#,
            );
        let policy = records().get(RecordKind::Policy).document();
        let found = per_request(data.as_bytes(), &Text::from("tight"), policy, &q, 2.0)
            .unwrap_or_else(|refusal| panic!("the samples summarize: {refusal}"));
        let (summary, _) = &found["hit_latency"];
        let p999 = at(at_value(summary, "hits"), "p999");
        assert_eq!(
            (at(p999, "threshold_ms"), at(p999, "exceedances")),
            (&Value::Float(2.0), &integer(4000)),
            "tight first: {first}"
        );
    }
}

fn digest_of(id: &str) -> Value {
    word(&hexdigest(id.as_bytes()))
}

/// `judged_with` is the gate's receipt of a failed cell [`CELL`] that carries `runs`, with its owner
/// on `i-ref` and its client on `i-h1`.
fn judged_with(runs: &[Value]) -> Value {
    let mut receipt = crate::measurement_frame::binding::tests::judged("fail", "i-h1", false, None);
    let cells = object(at_mut(&mut receipt, "cells"));
    let cell = object(cells.get_mut(CELL).expect("the cell"));
    cell.insert("runs", Value::Array(runs.to_vec()));
    receipt
}

#[test]
fn a_cell_on_a_bound_run_reads_its_summary_through_the_real_derivation() {
    use crate::hit_gate::run_support::{IDS, counts, stand_in};
    use crate::hit_gate::{Arm, schedule};
    let Filled {
        document,
        records,
        log,
    } = filled();
    let cell_key = ["request-weighted", "idle", "0"].map(Text::from);
    let plan = schedule(
        &Text::from("5"),
        [&cell_key[0], &cell_key[1], &cell_key[2]],
        counts(members(at(&document, "qualification"))),
    )
    .expect("a UTF-8 cell");
    let mut runs: Vec<Value> = (0..plan.len())
        .map(|i| {
            let id = format!("run-{i}");
            parsed(&format!(
                r#"{{"id": "{id}", "samples_sha256": {}}}"#,
                json::line(&digest_of(&id))
            ))
        })
        .collect();
    let run = plan
        .iter()
        .position(|p| p.arm == Arm::B && !p.null)
        .expect("a candidate run");
    let null = plan.iter().position(|p| p.null).expect("a null run");
    let mut c = Campaign::new(&records);
    let gate = c.file("hit-gate.json", b"{}");
    c.fields().insert("hit_gate", gate);
    let cell = c.hit(Some(&latencies(700, 4000)), &[]);
    let sha256 = at(at(&cell, "samples"), "sha256").clone();
    object(&mut runs[run]).insert("samples_sha256", sha256.clone());
    let judge = Text::from(GATE_JUDGE);
    let gated = |listed: Vec<Value>| {
        let receipt = judged_with(&listed);
        let manifest_of_gate = document.clone();
        let judge_of_gate = judge.clone();
        move |reference: Option<&Value>, commit: &Value, hosts: &Object| {
            crate::measurement_frame::binding::hit_gate_by(
                reference,
                commit,
                hosts,
                &manifest_of_gate,
                digest(),
                &IDS,
                &stand_in,
                &judge_of_gate,
                &|_, _, _, _, _, _, _| Ok(receipt.clone()),
            )
        }
    };
    let seams = Seams::default()
        .holding(&records)
        .binding(gated(runs.clone()));
    let receipt = taken(c.report(&log, &document, seams));
    let entry = only(&receipt);
    assert_eq!(reasons(entry), UNBOUND);
    assert_eq!(
        at(at(at(entry, "summary"), "hits"), "requests"),
        &integer(4000)
    );
    let h = at(&receipt, "hit_gate");
    assert_eq!(verdict(h), "inconclusive");
    let provenance = at(h, "gate");
    assert_eq!(
        (
            at(provenance, "reasons"),
            at(provenance, "open"),
            at(at(provenance, "cells"), CELL)
        ),
        (
            &parsed(r#"["a gate reason"]"#),
            &parsed(r#"["an open item"]"#),
            &parsed(r#"{"verdict": "fail", "reasons": ["a cell reason"]}"#)
        )
    );
    assert_eq!(verdict(&receipt), "inconclusive");
    let mut first_gate = gate_reasons(&receipt);
    assert_eq!(first_gate.pop().as_deref(), Some(FAULTED));
    let shown = Seams::default().held(git_show).binding(gated(runs.clone()));
    let receipt = taken(c.report(&log, &document, shown));
    assert!(members(only(&receipt)).get("summary").is_none());
    first_gate.push(UNESTABLISHED.to_string());
    assert_eq!(gate_reasons(&receipt), first_gate);
    object(&mut runs[run]).insert("samples_sha256", word(&"0".repeat(64)));
    object(&mut runs[null]).insert("samples_sha256", sha256);
    let seams = Seams::default().holding(&records).binding(gated(runs));
    let receipt = taken(c.report(&log, &document, seams));
    assert!(members(only(&receipt)).get("summary").is_none());
}

fn reported_with(c: &mut Campaign, edit: impl Fn(&mut Object)) -> Result<Value, Refusal> {
    let mut value = c.value.clone();
    edit(object(&mut value));
    c.report_value(records(), log(), &value, manifest(), Seams::default())
}

#[test]
fn a_pin_outside_the_logs_list_of_its_kind_is_refused_for_each_kind() {
    let mut c = campaign();
    let zeros = "0".repeat(64);
    for kind in KINDS {
        let logged = at(&c.value, kind).clone();
        let unlogged = with(&logged, "sha256", word(&zeros));
        let found = refused(reported_with(&mut c, |v| v.insert(kind, unlogged.clone())));
        assert_eq!(
            found,
            format!(
                "the campaign names {kind} {{'version': {}, 'sha256': '{zeros}'}}, which the \
                 revision log does not hold",
                json::line(at(&logged, "version"))
            )
        );
    }
    taken(reported_with(&mut c, |_| {}));
}

#[test]
fn a_campaign_naming_a_policy_without_each_other_part_is_refused() {
    let mut c = campaign();
    for part in ["frame", "statistics", "revision"] {
        let found = refused(reported_with(&mut c, |v| {
            v.remove(part);
        }));
        assert_eq!(
            found, "a campaign naming a policy names no frame, statistics or revision",
            "{part}"
        );
    }
    for part in ["frame", "statistics"] {
        let found = refused(reported_with(&mut c, |v| v.insert(part, Value::Null)));
        assert_eq!(
            found, "a campaign naming a policy names no frame, statistics or revision",
            "{part}"
        );
    }
    taken(reported_with(&mut c, |_| {}));
}

fn baseline() -> Value {
    parsed(&format!(
        r#"{{"commit": "{}", "patch_sha256": "{NO_PATCH}"}}"#,
        "b".repeat(40)
    ))
}

const OFF_CONTRAST: &str =
    "a revision contrast names a baseline and may cite a target; no other campaign names either";

#[test]
fn a_baseline_or_a_target_off_a_revision_contrast_is_refused_both_ways() {
    let mut c = campaign();
    let target = parsed(&format!(
        r#"{{"receipt": {{"path": "t", "sha256": "{}"}}, "cell": "x"}}"#,
        "0".repeat(64)
    ));
    let revision = |v: &mut Object| v.insert("contrast", word("revision"));
    type Edit<'t> = Box<dyn Fn(&mut Object) + 't>;
    let cases: Vec<(&str, Edit<'_>)> = vec![
        ("a revision contrast without a baseline", Box::new(revision)),
        (
            "a baseline without a contrast",
            Box::new(|v| v.insert("baseline", baseline())),
        ),
        (
            "a baseline beside a class contrast",
            Box::new(|v| {
                v.insert("contrast", word("class"));
                v.insert("baseline", baseline());
            }),
        ),
        (
            "a target beside a class contrast",
            Box::new(|v| {
                v.insert("contrast", word("class"));
                v.insert("target", target.clone());
            }),
        ),
    ];
    for (name, edit) in cases {
        assert_eq!(refused(reported_with(&mut c, edit)), OFF_CONTRAST, "{name}");
    }
    let receipt = taken(reported_with(&mut c, |v| {
        v.insert("contrast", word("revision"));
        v.insert("baseline", baseline());
    }));
    assert!(members(&receipt).get("comparison").is_some());
    taken(reported_with(&mut c, |v| {
        v.insert("contrast", word("class"))
    }));
}

#[test]
fn blocks_a_calibration_or_a_safety_manifest_without_a_contrast_is_refused() {
    let mut c = campaign();
    let calibration = parsed(&format!(
        r#"{{"start": {{"host": "h1", "volumes": ["vol-cal"], "evidence": {e}, "values": {{}}}},
            "end": {{"host": "h1", "volumes": ["vol-cal"], "evidence": {e}, "values": {{}}}}}}"#,
        e = format!(r#"{{"path": "c", "sha256": "{}"}}"#, "0".repeat(64))
    ));
    for (key, member) in [
        ("blocks", parsed("[]")),
        ("calibration", calibration),
        ("safety", parsed("{}")),
    ] {
        let found = refused(reported_with(&mut c, |v| v.insert(key, member.clone())));
        assert_eq!(
            found,
            "blocks, a calibration and a safety manifest belong to a campaign that declares a \
             contrast",
            "{key}"
        );
    }
    taken(reported_with(&mut c, |_| {}));
}

/// `under_held_policy` judges a campaign that names a policy pin of a log entry over `bytes`, under
/// later records; the held read gives `bytes` at the policy record's path and the committed frame
/// and statistics beside it.
fn under_held_policy(bytes: &[u8], stated: Option<&str>) -> Result<Value, Refusal> {
    under_held_policy_edited(bytes, stated, |_| {}).0
}

fn under_held_policy_edited(
    bytes: &[u8],
    stated: Option<&str>,
    edit: impl Fn(&mut Object),
) -> (Result<Value, Refusal>, String) {
    let (later, mut log) = build(None, None, Some(&fill_window), true);
    let current = at(records().get(RecordKind::Policy).document(), "version").clone();
    let mut named = Value::Null;
    if let Value::Array(entries) = at_mut(&mut log, "policy") {
        for entry in entries.iter_mut() {
            if at(entry, "version") == &current {
                object(entry).insert("sha256", word(&hexdigest(bytes)));
                named = entry.clone();
            }
        }
    }
    let mut c = Campaign::new(&later);
    c.fields().insert("policy", named.clone());
    let digests = KINDS.map(|kind| string(at(at(&c.value, kind), "sha256")));
    let joined = [&digests[0], &digests[1], &digests[2], COMMIT, NO_PATCH].join("/");
    let id = format!("measure-{}", &hexdigest(joined.as_bytes())[..16]);
    c.fields().insert("campaign", word(stated.unwrap_or(&id)));
    let mut files = committed_files();
    files.insert(
        Text::from(format!("{RECORDS_PATH}/policy.json")),
        bytes.to_vec(),
    );
    let seams = Seams::default().held(move |_, commit: &Text, path: &Text| {
        Ok(files.get(path).filter(|_| *commit == COMMIT).cloned())
    });
    edit(c.fields());
    (c.report(&log, manifest(), seams), id)
}

fn pinning(frame: Value, statistics: Value) -> Vec<u8> {
    let mut policy = Object::new();
    policy.insert("frame", frame);
    policy.insert("statistics", statistics);
    json::dump(&Value::Object(policy)).into_bytes()
}

fn pinning_the_committed_frame_and_statistics() -> Vec<u8> {
    let [frame, statistics] = [RecordKind::Frame, RecordKind::Statistics]
        .map(|kind| pin(records(), kind).expect("a version"));
    pinning(frame, statistics)
}

#[test]
fn a_held_policy_record_that_is_no_object_is_refused() {
    assert_eq!(
        refused(under_held_policy(b"[]\n", None)),
        "the campaign names another frame or statistics version than its policy"
    );
    let receipt = taken(under_held_policy(
        &pinning_the_committed_frame_and_statistics(),
        None,
    ));
    assert_eq!(verdict(&receipt), "retained");
}

#[test]
fn a_held_policy_record_naming_another_frame_or_statistics_alone_is_refused() {
    let [frame, statistics] = [RecordKind::Frame, RecordKind::Statistics]
        .map(|kind| pin(records(), kind).expect("a version"));
    for (name, bytes) in [
        ("frame", pinning(first_entry("frame"), statistics.clone())),
        (
            "statistics",
            pinning(frame.clone(), first_entry("statistics")),
        ),
    ] {
        assert_eq!(
            refused(under_held_policy(&bytes, None)),
            "the campaign names another frame or statistics version than its policy",
            "{name}"
        );
    }
    let receipt = taken(under_held_policy(&pinning(frame, statistics), None));
    assert_eq!(verdict(&receipt), "retained");
}

#[test]
fn a_wrong_id_under_another_policy_meets_the_held_records_refusal_first() {
    let stated = Some("measure-0000000000000000");
    assert_eq!(
        refused(under_held_policy(b"[]\n", stated)),
        "the campaign names another frame or statistics version than its policy"
    );
    let (found, derived) = under_held_policy_edited(
        &pinning_the_committed_frame_and_statistics(),
        stated,
        |_| {},
    );
    let receipt = taken(found);
    assert_eq!(verdict(&receipt), "inconclusive");
    assert_eq!(
        reasons(&receipt),
        [format!(
            "the campaign id is not {derived}, the one its records and revision derive"
        )]
    );
}

#[test]
fn an_earlier_way_out_holds_where_a_later_one_applies_too() {
    let mut c = campaign();
    let blocks = "blocks, a calibration and a safety manifest belong to a campaign that declares a \
                  contrast";
    let other_frame = "the campaign names another frame or statistics version than its policy";
    let mut sorted: Vec<String> = members(&crate::measurement_frame::vocabulary::HEADER)
        .iter()
        .map(|(key, _)| format!("'{key}'"))
        .collect();
    sorted.sort();
    let header_keys = format!("the campaign header keys are not [{}]", sorted.join(", "));
    let extra_key = |v: &mut Object| {
        object(v.get_mut("header").expect("a header")).insert("extra", integer(1));
    };
    let receipt = taken(reported_with(&mut c, |v| {
        v.remove("policy");
        v.insert("baseline", baseline());
        v.insert("blocks", parsed("[]"));
        extra_key(v);
    }));
    assert_eq!(verdict(&receipt), "exploratory");
    assert_eq!(
        reasons(&receipt),
        ["the campaign names no policy version, so it counts for nothing"]
    );
    type Row<'r> = (&'r str, Box<dyn Fn(&mut Object) + 'r>, &'r str);
    let rows: Vec<Row<'_>> = vec![
        (
            "no revision beside a baseline",
            Box::new(|v| {
                v.remove("revision");
                v.insert("baseline", baseline());
            }),
            "a campaign naming a policy names no frame, statistics or revision",
        ),
        (
            "a baseline alone",
            Box::new(|v| v.insert("baseline", baseline())),
            OFF_CONTRAST,
        ),
        (
            "a baseline beside blocks",
            Box::new(|v| {
                v.insert("baseline", baseline());
                v.insert("blocks", parsed("[]"));
            }),
            OFF_CONTRAST,
        ),
        (
            "blocks alone",
            Box::new(|v| v.insert("blocks", parsed("[]"))),
            blocks,
        ),
        (
            "another frame beside a header key",
            Box::new(|v| {
                v.insert("frame", first_entry("frame"));
                extra_key(v);
            }),
            other_frame,
        ),
        ("a header key alone", Box::new(extra_key), &header_keys),
    ];
    for (name, edit, expected) in rows {
        assert_eq!(refused(reported_with(&mut c, edit)), expected, "{name}");
    }
    let pinned = pinning_the_committed_frame_and_statistics();
    let (found, _) = under_held_policy_edited(&pinned, None, extra_key);
    assert_eq!(verdict(&taken(found)), "retained");
    for (name, key, member, expected) in [
        ("a baseline", "baseline", baseline(), OFF_CONTRAST),
        ("blocks", "blocks", parsed("[]"), blocks),
    ] {
        let (found, _) = under_held_policy_edited(&pinned, None, |v| {
            v.insert(key, member.clone());
            extra_key(v);
        });
        assert_eq!(refused(found), expected, "{name}");
    }
    let always_miss = |v: &mut Object, digest: Option<&str>, observed: &str| {
        let controls = object(v.get_mut("controls").expect("controls"));
        let control = object(controls.get_mut("always-miss").expect("always-miss"));
        control.insert("observed", word(observed));
        if let Some(sha256) = digest {
            object(control.get_mut("evidence").expect("evidence")).insert("sha256", word(sha256));
        }
    };
    let path = at(
        at(at(at(&c.value, "controls"), "always-miss"), "evidence"),
        "path",
    )
    .clone();
    let zeros = "0".repeat(64);
    let receipt = taken(reported_with(&mut c, |v| {
        always_miss(v, Some(&zeros), "retention-holds");
    }));
    assert_eq!(
        reasons(&receipt),
        controls_with(format!(
            "control always-miss evidence {} is not the file its SHA-256 names",
            quoted(&path)
        ))
    );
    let receipt = taken(reported_with(&mut c, |v| {
        always_miss(v, None, "retention-holds");
    }));
    assert_eq!(
        reasons(&receipt),
        controls_with(
            "control always-miss observed 'retention-holds', not its declared 'retention-fails'"
                .to_string()
        )
    );
}

#[test]
fn a_pin_outside_the_log_is_refused_ahead_of_a_missing_policy() {
    let mut c = campaign();
    c.fields().remove("policy");
    assert_eq!(verdict(&c.reported()), "exploratory");
    let unlogged = first_entry("statistics");
    c.fields().insert("frame", unlogged.clone());
    assert_eq!(
        refused(c.report(log(), manifest(), Seams::default())),
        format!(
            "the campaign names frame {{'version': {}, 'sha256': '{}'}}, which the revision log \
             does not hold",
            json::line(at(&unlogged, "version")),
            string(at(&unlogged, "sha256"))
        )
    );
}

#[test]
fn a_held_policy_record_that_is_no_json_is_refused_with_the_parse() {
    let found = refused(under_held_policy(b"{\n", None));
    assert!(
        found.starts_with("the campaign's policy record is not JSON: "),
        "{found}"
    );
}

fn pinning_beside(member: &str) -> (Vec<u8>, usize) {
    let [frame, statistics] = [RecordKind::Frame, RecordKind::Statistics]
        .map(|kind| json::line(&pin(records(), kind).expect("a version")));
    let head = format!(r#"{{"frame": {frame}, "statistics": {statistics}, "unused": "#);
    let offset = head.len();
    (format!("{head}{member}}}").into_bytes(), offset)
}

const ANOTHER_ID: &str = "measure-0000000000000000";

/// `held_policy_limit` judges two held policy records that pin the committed frame and statistics
/// and differ in the third member alone. With `read` the campaign reads `retained` under its
/// derived id and `inconclusive` under [`ANOTHER_ID`], with a reason naming the expected derived
/// id. With `past` the parse fails under both ids with a diagnostic ending in `reason(offset)`,
/// where `offset` marks the first byte of `past`.
fn held_policy_limit(read: &str, past: &str, reason: impl Fn(usize) -> String) {
    let (taken_record, _) = pinning_beside(read);
    assert_eq!(
        verdict(&taken(under_held_policy(&taken_record, None))),
        "retained"
    );
    let (found, derived) = under_held_policy_edited(&taken_record, Some(ANOTHER_ID), |_| {});
    let receipt = taken(found);
    assert_eq!(verdict(&receipt), "inconclusive");
    assert_eq!(
        reasons(&receipt),
        [format!(
            "the campaign id is not {derived}, the one its records and revision derive"
        )]
    );
    let (refused_record, offset) = pinning_beside(past);
    let expected = format!(
        "the campaign's policy record is not JSON: {}",
        reason(offset)
    );
    for stated in [None, Some(ANOTHER_ID)] {
        assert_eq!(
            refused(under_held_policy(&refused_record, stated)),
            expected,
            "{stated:?}"
        );
    }
}

/// The integer stands in a member the report never reads, so the pins match in every arm and the
/// digit count alone decides between the receipt and the refusal. The refusal stands ahead of the
/// id's `inconclusive`, which the control of 4,300 digits under another id reaches.
#[test]
fn a_held_policy_record_reads_an_integer_of_4300_digits_and_is_refused_at_4301() {
    held_policy_limit(&"1".repeat(4300), &"1".repeat(4301), |offset| {
        format!("an integer of more digits than the reader takes at byte {offset}")
    });
}

/// The record's object is the first level and each `[` of the unused member one more, so 999
/// brackets end at level 1,000 and the last of 1,000 brackets opens level 1,001, where the refusal
/// names its byte. The pins match in every arm, and the refusal stands ahead of the id's
/// `inconclusive`, which the control of 1,000 levels under another id reaches.
#[test]
fn a_held_policy_record_reads_1000_levels_and_is_refused_at_1001() {
    let nested = |brackets: usize| format!("{}{}", "[".repeat(brackets), "]".repeat(brackets));
    held_policy_limit(&nested(999), &nested(1000), |offset| {
        format!(
            "nesting deeper than the reader takes at byte {}",
            offset + 999
        )
    });
}

#[test]
fn the_policy_record_is_read_again_after_the_registration_and_its_refusal_ends_the_report() {
    let (later, log) = build(None, None, Some(&fill_window), true);
    let files = committed_files();
    for (refuses, expected) in [
        (
            false,
            "the campaign's policy record is not JSON: the JSON object must be str, bytes or \
             bytearray, not NoneType",
        ),
        (true, "the fourth read refuses"),
    ] {
        let mut c = Campaign::new(&later);
        c.fields().insert("policy", policy_pin());
        c.fields()
            .insert("campaign", Value::String(id_of(records(), NO_PATCH)));
        let calls = Cell::new(0);
        let registered = files.clone();
        let seams = Seams::default().held(move |_, _, path| {
            calls.set(calls.get() + 1);
            if calls.get() <= 3 {
                Ok(registered.get(path).cloned())
            } else if refuses {
                Err(Refusal::refused(Text::from("the fourth read refuses")))
            } else {
                Ok(None)
            }
        });
        assert_eq!(
            refused(c.report(&log, manifest(), seams)),
            expected,
            "{refuses}"
        );
    }
    let mut c = Campaign::new(&later);
    c.fields().insert("policy", policy_pin());
    c.fields()
        .insert("campaign", Value::String(id_of(records(), NO_PATCH)));
    let receipt = taken(c.report(&log, manifest(), Seams::default()));
    assert_eq!(verdict(&receipt), "retained");
}

#[test]
fn another_frame_or_statistics_pin_under_the_records_policy_is_refused() {
    let mut c = campaign();
    for kind in ["frame", "statistics"] {
        let found = refused(reported_with(&mut c, |v| v.insert(kind, first_entry(kind))));
        assert_eq!(
            found, "the campaign names another frame or statistics version than its policy",
            "{kind}"
        );
    }
    taken(reported_with(&mut c, |_| {}));
}

#[test]
fn header_keys_other_than_the_headers_are_refused_with_the_sorted_keys() {
    let mut c = campaign();
    let found = refused(reported_with(&mut c, |v| {
        object(v.get_mut("header").expect("a header")).insert("extra", integer(1));
    }));
    let mut keys: Vec<String> = members(&crate::measurement_frame::vocabulary::HEADER)
        .iter()
        .map(|(key, _)| format!("'{key}'"))
        .collect();
    keys.sort();
    assert_eq!(
        found,
        format!("the campaign header keys are not [{}]", keys.join(", "))
    );
    let found = refused(reported_with(&mut c, |v| {
        v.remove("header");
    }));
    assert_eq!(
        found,
        format!("the campaign header keys are not [{}]", keys.join(", "))
    );
    let found = refused(reported_with(&mut c, |v| {
        let header = object(v.get_mut("header").expect("a header"));
        header.remove("iops");
        header.insert("extra", integer(1));
    }));
    assert_eq!(
        found,
        format!("the campaign header keys are not [{}]", keys.join(", "))
    );
    taken(reported_with(&mut c, |_| {}));
}

#[test]
fn a_cell_that_repeats_a_run_identity_is_passed_over_with_its_reason() {
    let mut c = campaign();
    let first = c.hit(None, &[]);
    c.hit(None, &[("header", parsed(r#"{"rate": 2000}"#))]);
    let receipt = c.reported();
    let cells = members(at(&receipt, "cells"));
    assert_eq!(cells.len(), 1);
    let identity = key_of(
        &id_of(records(), NO_PATCH),
        "hit_latency",
        "idle",
        &first,
        integer(1),
    );
    let kept = at_value(cells, &identity);
    assert_eq!(at(at(kept, "header"), "rate"), &integer(1000));
    holds(
        &reasons(&receipt),
        &format!("cell {identity} repeats a run identity"),
    );
    object(&mut cells_mut(&mut c)[1]).insert("stratum", word("publish"));
    let receipt = c.reported();
    assert_eq!(members(at(&receipt, "cells")).len(), 2);
    assert!(
        !reasons(&receipt)
            .iter()
            .any(|r| r.ends_with("repeats a run identity"))
    );
}

/// The first cell names a missing file under the digest of the second cell's samples, so the
/// first reference fails its evidence check before the sample reader runs. The report skips a
/// second cell with the same run identity before reading its samples, so the reader count stays
/// at zero. Setting the second cell's `n_max` to 3 gives it a distinct run identity, so the
/// reader runs once.
#[test]
fn a_cell_that_repeats_a_run_identity_is_passed_over_before_its_samples_are_read() {
    for (extra, repeats) in [(None, true), (Some(parsed(r#"{"n_max": 3}"#)), false)] {
        let mut c = campaign();
        let read = match &extra {
            Some(header) => c.hit(None, &[("header", header.clone())]),
            None => c.hit(None, &[]),
        };
        let digest = at(at(&read, "samples"), "sha256").clone();
        let absent = with(&missing(&c, "samples"), "sha256", digest);
        let mut first = with(&read, "samples", absent);
        object(&mut first).remove("header");
        cells_mut(&mut c).insert(0, first.clone());
        let parses = Cell::new(0);
        let seams = Seams::default().pair(bound(&read)).reader(counted(&parses));
        let mut opens = Opens::own(c.dir());
        let receipt = taken(c.report(log(), &supported(), seams));
        let opened = opens.counted().get("cell-0").copied().unwrap_or(0);
        let identity = key_of(
            &id_of(records(), NO_PATCH),
            "hit_latency",
            "idle",
            &first,
            integer(1),
        );
        let repeated = format!("cell {identity} repeats a run identity");
        let found = entries(&receipt);
        if repeats {
            assert_eq!((opened, parses.get()), (0, 0));
            let [kept] = found[..] else {
                panic!("one cell, not {found:?}");
            };
            assert!(members(kept).get("summary").is_none());
            holds(&reasons(&receipt), &repeated);
        } else {
            assert_eq!((opened, parses.get()), (1, 1));
            let [unread, summarized] = found[..] else {
                panic!("two cells, not {found:?}");
            };
            assert!(members(unread).get("summary").is_none());
            assert!(members(summarized).get("summary").is_some());
            lacks(&reasons(&receipt), &repeated);
        }
    }
}

#[test]
fn a_refusal_or_a_fault_of_the_samples_reader_is_the_cells_reason() {
    let mut c = campaign();
    let cell = c.hit(None, &[]);
    for (failure, expected) in [
        (
            Refusal::refused(Text::from("the reader refuses")),
            "Refusal: the reader refuses",
        ),
        (
            Refusal::fault(Text::from("the reader faults")),
            "the reader faults",
        ),
        (Refusal::unfit(), "MemoryError: "),
    ] {
        let failing = move |_: &[u8], _: &Text, _: &Value, _: &Value, _: f64| Err(failure.clone());
        let seams = Seams::default().pair(bound(&cell)).reader(failing);
        let receipt = taken(c.report(log(), &supported(), seams));
        let entry = only(&receipt);
        let mut expected_reasons: Vec<String> = UNBOUND.map(String::from).to_vec();
        expected_reasons.push(expected.to_string());
        assert_eq!(reasons(entry), expected_reasons);
        assert!(members(entry).get("summary").is_none());
    }
    let receipt = taken(c.report(log(), &supported(), Seams::default().pair(bound(&cell))));
    assert_eq!(reasons(only(&receipt)), UNBOUND);
    assert!(members(only(&receipt)).get("summary").is_some());
}

#[test]
fn a_refusal_of_the_binding_ends_the_report() {
    let mut c = campaign();
    let refusing = |_: Option<&Value>, _: &Value, _: &Object| {
        Err(Refusal::refused(Text::from("the binding refuses")))
    };
    assert_eq!(
        refused(c.report(log(), manifest(), Seams::default().binding(refusing))),
        "the binding refuses"
    );
    let fine = |_: Option<&Value>, _: &Value, _: &Object| {
        Ok((
            parsed(r#"{"verdict": "pass", "reasons": []}"#),
            Object::new(),
        ))
    };
    taken(c.report(log(), manifest(), Seams::default().binding(fine)));
}

static RECORDED: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
    json::parse_unique(include_str!("recorded_report.json")).expect("the recorded document is JSON")
});

#[test]
fn the_rendered_receipt_is_the_recorded_one_byte_for_byte() {
    let mut c = campaign();
    let hit = c.hit(
        Some(&samples_file(&[700], "hit", "request-weighted", 0, &[])),
        &[],
    );
    let mut extra = vec![(800, "miss", 0); 99];
    extra.push((9, "error", 0));
    let data = samples_file(&[500; 3900], "hit", "request-weighted", 0, &extra);
    let tail = c.cell("request_tail", "hardware", "h1", Some(&data), &[]);
    c.cell("origin_demand", "simulation", "h1", Some(b"x\n"), &[]);
    let (result, mut runs) = bind(&hit, "i-h1", "idle", "request-weighted");
    let (_, second) = bind(&tail, "i-h1", "idle", "request-weighted");
    for (digest, run) in second.iter() {
        runs.insert(digest.clone(), with(run, "run", word("s")));
    }
    let receipt = taken(c.report(log(), &supported(), Seams::default().pair((result, runs))));
    let recorder = at(&RECORDED, "recorder");
    assert_eq!(at(recorder, "python"), &word("3.9.25"));
    let rendered = crate::hit_gate::render(&receipt).expect("the text fits");
    let expected = string(at(&RECORDED, "receipt"));
    assert!(
        rendered == expected,
        "the receipt renders otherwise than recorded_report.json; that document stands on this \
         case and the library's other cases, since its recorder ran over the frame's deleted \
         Python script. The rendering follows the committed records and manifest: a new version \
         of a record or a change of the manifest moves its pins, campaign id, manifest digest, \
         cell keys and open items. The change that moves them records the document again with \
         its recorder, in a clone at \
         the first parent of the commit that deleted the script with the changed files carried \
         in, or by its lead's ruling; never record it from this rendering:\n{rendered}"
    );
}

#[test]
fn a_refusal_of_the_records_check_ends_the_report_ahead_of_the_campaigns_shape() {
    let mut c = campaign();
    let mut short = log().clone();
    if let Value::Array(entries) = at_mut(&mut short, "policy") {
        entries.pop();
    }
    let malformed = with(&c.value, "campaign", integer(5));
    let found =
        refused(c.report_value(records(), &short, &malformed, manifest(), Seams::default()));
    assert!(
        found.ends_with("is not its last logged revision"),
        "{found}"
    );
    let found = refused(c.report_value(records(), log(), &malformed, manifest(), Seams::default()));
    assert!(
        found.starts_with("the campaign's ['campaign'] are off their types"),
        "{found}"
    );
    taken(c.report(log(), manifest(), Seams::default()));
}

#[test]
fn the_public_report_takes_the_held_read_and_the_binding_of_production() {
    let mut c = campaign();
    let gate = c.file("hit-gate.json", &no_run_gate(COMMIT));
    c.fields().insert("hit_gate", gate);
    c.hit(None, &[]);
    let public = taken(c.published(log(), manifest(), &crate::hit_gate::run_support::stand_in));
    let seamed = taken(c.report(log(), manifest(), Seams::default().held(git_show)));
    assert_eq!(public, seamed);
    let provenance = at(at(&public, "hit_gate"), "gate");
    assert_eq!(
        at(provenance, "manifest_sha256"),
        &Value::String(digest().clone())
    );
    assert_eq!(at(provenance, "judge_sha256"), &word(GATE_JUDGE));
    holds(
        &reasons(&public),
        &format!(
            "revision '{COMMIT}' names no commit of this repository, so nothing shows the records \
             preceded the runs"
        ),
    );
}

/// The test commits the campaign tree before and after writing the records to their paths. At
/// the first commit each record's lookup finds no blob, so the registration gives one reason for
/// each kind; at the second the public report reads each blob through `git_show` and equals the
/// report whose held read returns the committed records' bytes from memory.
#[test]
fn the_public_report_reads_the_records_at_a_commit_that_holds_them() {
    use crate::hit_gate::run_support::stand_in;
    let mut c = campaign();
    let bare = c.commit();
    let holding = c.commit_records();
    assert_ne!(bare, holding);
    for (commit, held) in [(&bare, false), (&holding, true)] {
        object(c.fields().get_mut("revision").expect("a revision")).insert("commit", word(commit));
        let id = id_at(records(), commit, NO_PATCH);
        c.fields().insert("campaign", Value::String(id));
        let gate = c.file("hit-gate.json", &no_run_gate(commit));
        c.fields().insert("hit_gate", gate);
        let public = taken(c.published(log(), manifest(), &stand_in));
        let unregistered: Vec<String> = KINDS
            .iter()
            .zip(RecordKind::ALL)
            .map(|(kind, record)| {
                format!(
                    "commit {commit} does not hold {kind} version {}, so nothing shows it \
                     preceded the runs",
                    version(record)
                )
            })
            .collect();
        let controlled = controls_with(reporting("always-miss", "retention-fails"));
        let h = at(&public, "hit_gate");
        assert_eq!(verdict(h), "handoff", "{held}");
        if held {
            assert_eq!(reasons(&public), controlled);
            assert_eq!(reasons(h), [FAULTED]);
            let seamed = taken(c.report(log(), manifest(), Seams::default()));
            assert_eq!(public, seamed);
        } else {
            let mut expected = unregistered;
            expected.extend(controlled);
            assert_eq!(reasons(&public), expected);
            assert_eq!(reasons(h), [UNESTABLISHED]);
        }
    }
}

/// `arranged_records` returns the records for the caller to commit and their log. The frame
/// copies `qualification.recovery.n_max` into `envelope.n_max` and pins the qualification by its
/// canonical SHA-256 digest.
fn arranged_records(arranged: &crate::hit_gate::run_support::Arranged) -> (Records, Value) {
    let q = at(&arranged.document, "qualification");
    let n_max = at(at(q, "recovery"), "n_max").clone();
    let sha256 = word(&canonical(q));
    let pinned = move |frame: &mut Value| {
        object(at_mut(frame, "envelope")).insert("n_max", n_max.clone());
        object(at_mut(frame, "hit_gate")).insert("qualification_sha256", sha256.clone());
    };
    build(Some(&pinned), None, None, true)
}

/// The campaign's commit holds its records, and the gate campaign names that commit as its
/// candidate, so the hit gate judges the cell and binds candidate-arm runs. The first cell names
/// the samples of such a run, and the public report summarizes them through its own samples
/// reader: every sample is a routed hit. The second cell names the samples of a main-arm run of
/// the same block kind. The report finds no bound run for those samples, so the cell has no run
/// and no summary.
#[test]
fn the_public_report_summarizes_a_cell_that_the_real_judgment_binds() {
    use crate::hit_gate::run_support::{
        Arranged, campaign_under, episode, positions_under, stand_in,
    };
    use crate::hit_gate::test_support::{MAIN, REQUESTS};
    use crate::hit_gate::{Arm, campaign_id, campaign_seed};
    let arranged = Arranged::new();
    let (records, log) = arranged_records(&arranged);
    let q = at(&arranged.document, "qualification");
    let mut c = Campaign::new(&records);
    let hosts = vec![
        c.host("owner", true, None, &[]),
        c.host("client", false, None, &[]),
    ];
    c.fields().insert("hosts", Value::Array(hosts));
    let header = header_mut(&mut c);
    header.insert("rate", at(q, "offered_rate").clone());
    header.insert("n_max", at(at(q, "recovery"), "n_max").clone());
    let commit = c.commit_records();
    object(c.fields().get_mut("revision").expect("a revision")).insert("commit", word(&commit));
    let id = id_at(&records, &commit, NO_PATCH);
    c.fields().insert("campaign", Value::String(id));
    let seed = campaign_seed(digest(), &Text::from(MAIN), &Text::from(commit.as_str()))
        .expect("the seed's parts are UTF-8");
    let gate_campaign = campaign_under(&arranged, &commit, seed, 800, None, None);
    let reference = c.file("hit-gate.json", json::line(&gate_campaign).as_bytes());
    c.fields().insert("hit_gate", reference);
    let plan = positions_under(&arranged, seed);
    let run_of = |arm: Arm| {
        let position = plan
            .iter()
            .find(|position| position.arm == arm && !position.null)
            .expect("a run of the arm in a block of both arms");
        let coordinates = [
            position.block,
            u64::from(position.slot),
            u64::from(position.repeat),
        ];
        let run_id = episode(&arranged, &campaign_id(seed), coordinates);
        let samples = std::fs::read(arranged.dir().join(format!("{run_id}.samples")))
            .expect("the run's samples file reads");
        (run_id, samples)
    };
    let (run, candidate_samples) = run_of(Arm::B);
    let (_, main_samples) = run_of(Arm::A);
    for samples in [&candidate_samples, &main_samples] {
        c.cell("hit_latency", "hardware", "client", Some(samples), &[]);
    }
    let public = taken(c.published(&log, &arranged.document, &stand_in));
    let [bound_entry, unbound_entry] = entries(&public)[..] else {
        panic!("two cells, not {:?}", entries(&public));
    };
    assert_eq!(reasons(bound_entry), UNBOUND);
    let mut named = Object::new();
    named.insert("id", word(&run));
    named.insert("workload", word("request-weighted"));
    assert_eq!(at(bound_entry, "run"), &Value::Object(named));
    let summary = at(bound_entry, "summary");
    let mut strata = Object::new();
    strata.insert("hit", integer(REQUESTS));
    for stratum in ["miss", "refused", "error"] {
        strata.insert(stratum, integer(0));
    }
    assert_eq!(at(summary, "strata"), &Value::Object(strata));
    assert_eq!(at(at(summary, "hits"), "requests"), &integer(REQUESTS));
    assert_eq!(
        reasons(unbound_entry),
        ["the hit gate admitted these samples for no non-null candidate-arm run of a decided cell"]
    );
    for key in ["run", "summary"] {
        assert!(members(unbound_entry).get(key).is_none(), "{key}");
    }
    let h = at(&public, "hit_gate");
    assert_eq!(reasons(h), [FAULTED]);
    assert_eq!(at(at(h, "gate"), "reasons"), &parsed("[]"));
    assert_eq!(
        verdict(at(at(at(h, "gate"), "cells"), CELL)),
        "fail",
        "the judgment decides the cell"
    );
    let seamed = taken(c.report(&log, &arranged.document, Seams::default().holding(&records)));
    assert_eq!(public, seamed);
}

static RECORDED_JUDGES: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
    json::parse_unique(include_str!("recorded_judges.json")).expect("the recorded document is JSON")
});

/// `recorded_members` is the verdict and the reasons of a report's `hit_gate` and, of its `gate`,
/// `manifest_sha256`, `judge_sha256`, `campaign`, `main`, `candidate`, `seed`, `reasons` and
/// `cells[CELL]`, in the recorded document's order. It panics where `h` lacks one of them.
fn recorded_members(h: &Value) -> Value {
    let found = at(h, "gate");
    let mut gate = Object::new();
    for key in [
        "manifest_sha256",
        "judge_sha256",
        "campaign",
        "main",
        "candidate",
        "seed",
        "reasons",
    ] {
        gate.insert(key, at(found, key).clone());
    }
    let mut cells = Object::new();
    cells.insert(CELL, at(at(found, "cells"), CELL).clone());
    gate.insert("cells", Value::Object(cells));
    let mut kept = Object::new();
    for key in ["verdict", "reasons"] {
        kept.insert(key, at(h, key).clone());
    }
    kept.insert("gate", Value::Object(gate));
    Value::Object(kept)
}

/// `leveled` is `receipt` with `null` at the three members a judge digest reaches: its own
/// `judge_sha256`, the gate's, and the digest of the gate's receipt.
fn leveled(receipt: &Value) -> Value {
    let mut level = with(receipt, "judge_sha256", Value::Null);
    let h = at_mut(&mut level, "hit_gate");
    object(h).insert("receipt_sha256", Value::Null);
    object(at_mut(h, "gate")).insert("judge_sha256", Value::Null);
    level
}

/// The gate campaign holds sixteen runs, which the hit gate's judgment decides as a failed cell.
/// The report's commit lookup for the gate's candidate fails, so the report demotes the gate's
/// result to `inconclusive` and keeps no bound run. The recorded document supplies the expected
/// digests and gate members for the same arrangement. Swapping the distinct digests tests whether
/// each receipt follows its designated input, and the equal-digest report checks that one
/// identity serves both judges. Each `receipt_sha256` identifies the receipt that the hit gate's
/// judgment gives for the gate file under that report's gate digest.
#[test]
fn each_judge_digest_stands_in_its_own_receipt_behind_the_real_judgment() {
    use crate::hit_gate::run_support::{Arranged, IDS, campaign_with, stand_in};
    use crate::hit_gate::test_support::{CANDIDATE, DIGEST};
    use crate::measurement_frame::edits_support::string as text_of;
    let arranged = Arranged::new();
    let (records, log) = arranged_records(&arranged);
    let mut c = Campaign::new(&records);
    let hosts = vec![
        c.host("owner", true, None, &[]),
        c.host("client", false, None, &[]),
    ];
    c.fields().insert("hosts", Value::Array(hosts));
    object(c.fields().get_mut("revision").expect("a revision")).insert("commit", word(CANDIDATE));
    let id = id_at(&records, CANDIDATE, NO_PATCH);
    c.fields().insert("campaign", Value::String(id));
    let gate_campaign = campaign_with(&arranged, 800, None, None);
    let reference = c.file("hit-gate.json", json::line(&gate_campaign).as_bytes());
    let gate_file_sha256 = text_of(at(&reference, "sha256")).clone();
    c.fields().insert("hit_gate", reference);
    let recorded = at(&RECORDED_JUDGES, "hit_gate");
    let frame = text_of(at(&RECORDED_JUDGES, "judge_sha256")).clone();
    let gate = text_of(at(at(recorded, "gate"), "judge_sha256")).clone();
    assert_ne!(frame, gate);
    let manifest_sha256 = Text::from(DIGEST);
    let identity = |judge_sha256: &Text| {
        let receipt = crate::hit_gate::judge(
            &arranged.document,
            &manifest_sha256,
            &IDS,
            &gate_campaign,
            &stand_in,
            Some(&gate_file_sha256),
            judge_sha256,
        )
        .unwrap_or_else(|refusal| panic!("the gate judges its campaign: {refusal}"));
        word(&canonical(&receipt))
    };
    let mut published = |of_frame: &Text, of_gate: &Text| {
        taken(c.published_under(
            &log,
            &arranged.document,
            &manifest_sha256,
            &stand_in,
            Judges {
                frame: of_frame,
                hit_gate: of_gate,
            },
        ))
    };
    let digests = |receipt: &Value| {
        let h = at(receipt, "hit_gate");
        [
            at(receipt, "judge_sha256").clone(),
            at(at(h, "gate"), "judge_sha256").clone(),
            at(h, "receipt_sha256").clone(),
        ]
    };
    let stated = |digest: &Text| Value::String(digest.clone());
    let (under_gate, under_frame) = (identity(&gate), identity(&frame));
    assert_ne!(under_gate, under_frame);

    let receipt = published(&frame, &gate);
    assert_eq!(
        digests(&receipt),
        [stated(&frame), stated(&gate), under_gate]
    );
    let h = at(&receipt, "hit_gate");
    assert!(
        recorded_members(h) == *recorded,
        "the gate's result differs from recorded_judges.json; that document stands on this case \
         and the library's other cases, since its recorder ran over the frame's deleted Python \
         script. The result follows the committed records and manifest; the change that moves \
         them records the document again with its recorder, \
         in a clone at the first parent of the commit that deleted the \
         script with the changed files carried in, or by its lead's ruling; never record it from \
         this result:\n{}",
        json::line(h)
    );

    let turned = published(&gate, &frame);
    assert_eq!(
        digests(&turned),
        [stated(&gate), stated(&frame), under_frame.clone()]
    );
    assert_eq!(leveled(&turned), leveled(&receipt));

    let single = published(&frame, &frame);
    assert_eq!(
        digests(&single),
        [stated(&frame), stated(&frame), under_frame]
    );
    assert_eq!(leveled(&single), leveled(&receipt));
}

#[test]
fn a_revision_contrast_may_cite_a_target_and_a_class_contrast_may_hold_blocks() {
    let mut c = campaign();
    let target = parsed(&format!(
        r#"{{"receipt": {{"path": "t", "sha256": "{}"}}, "cell": "x"}}"#,
        "0".repeat(64)
    ));
    let receipt = taken(reported_with(&mut c, |v| {
        v.insert("contrast", word("revision"));
        v.insert("baseline", baseline());
        v.insert("target", target.clone());
    }));
    let cited = reasons(at(at(&receipt, "comparison"), "ticket"));
    let uncited = "the revision contrast cites no campaign artifact and cell";
    lacks(&cited, uncited);
    assert!(
        cited.iter().any(|reason| reason.contains("'t'")),
        "{cited:?}"
    );
    let receipt = taken(reported_with(&mut c, |v| {
        v.insert("contrast", word("revision"));
        v.insert("baseline", baseline());
    }));
    holds(&reasons(at(at(&receipt, "comparison"), "ticket")), uncited);
    let receipt = taken(reported_with(&mut c, |v| {
        v.insert("contrast", word("class"));
        v.insert("blocks", parsed("[]"));
    }));
    let comparison = at(&receipt, "comparison");
    assert!(members(comparison).get("ticket").is_none());
    assert_eq!(
        at(comparison, "declared"),
        &word(crate::measurement_frame::DECLARED)
    );
}

fn derived(aa: Option<&'static str>, drift: Vec<&str>) -> crate::measurement_frame::Derived {
    let why = drift.into_iter().map(Text::from).collect();
    [("aa", (aa, Vec::new())), ("calibration-drift", (None, why))]
}

#[test]
fn each_derived_control_reads_its_outcome_beside_its_declared_one() {
    use crate::measurement_frame::controls::controls;
    let mut c = campaign();
    let (found, unjudged) = controls(&c.value, &derived(Some("null"), vec![])).expect("judged");
    let credited = "control aa derived 'null' from values the campaign driver declares, which no \
                    judge on this revision derives from their evidence";
    assert_eq!(found[0], credited);
    assert_eq!(unjudged[0], credited);
    let (joined, _) = controls(&c.value, &derived(Some("null"), vec!["a", "b"])).expect("judged");
    assert_eq!(joined[5], "control calibration-drift is unreached: a; b");
    let (found, unjudged) = controls(&c.value, &derived(Some("other"), vec![])).expect("judged");
    assert_eq!(
        found[0],
        "control aa derived 'other', not its declared 'null'"
    );
    assert!(
        !unjudged
            .iter()
            .any(|reason| reason.to_string().starts_with("control aa"))
    );
    object(c.fields().get_mut("controls").expect("controls")).insert("always-miss", Value::Null);
    let (found, _) = controls(&c.value, &derived(None, vec![])).expect("judged");
    assert_eq!(found[1], "control always-miss is unrun");
}

#[test]
fn a_failed_samples_read_is_kept_for_its_digest() {
    let mut c = campaign();
    let cell = c.hit(None, &[]);
    let other = c.cell("request_tail", "hardware", "h1", None, &[]);
    let [first_samples, second_samples] = [&cell, &other].map(|cell| at(cell, "samples"));
    assert_ne!(at(first_samples, "path"), at(second_samples, "path"));
    assert_eq!(at(first_samples, "sha256"), at(second_samples, "sha256"));
    let calls = Cell::new(0);
    let failing = |_: &[u8], _: &Text, _: &Value, _: &Value, _: f64| {
        calls.set(calls.get() + 1);
        Err(Refusal::refused(Text::from("the reader refuses")))
    };
    let seams = Seams::default().pair(bound(&cell)).reader(failing);
    let receipt = taken(c.report(log(), &supported(), seams));
    assert_eq!(calls.get(), 1);
    let mut expected: Vec<String> = UNBOUND.map(String::from).to_vec();
    expected.push("Refusal: the reader refuses".to_string());
    let [first, second] = entries(&receipt)[..] else {
        panic!("two cells, not {:?}", entries(&receipt));
    };
    for entry in [first, second] {
        assert_eq!(reasons(entry), expected);
    }
}

#[test]
fn a_cells_key_takes_its_own_n_max_and_an_undeclared_hosts_family() {
    let mut c = campaign();
    c.hit(None, &[("header", parsed(r#"{"n_max": 3}"#))]);
    c.cell("origin_demand", "model", "h1", Some(b"m\n"), &[]);
    c.cell("hit_latency", "hardware", "nobody", Some(b"n\n"), &[]);
    let keys = keys(&c.reported());
    let field = |key: &Value, at: usize| items(key)[at].clone();
    assert_eq!(field(&keys[0], N_MAX), integer(3));
    assert_eq!(field(&keys[1], N_MAX), Value::Null);
    assert_eq!(field(&keys[1], EVIDENCE), word("model"));
    assert_eq!(field(&keys[2], HOST_FAMILY), word("undeclared"));
    assert_eq!(field(&keys[0], HOST_FAMILY), word("Graviton"));
    assert_eq!(field(&keys[2], N_MAX), integer(1));
}

#[test]
fn a_cell_header_holding_a_null_n_max_keeps_an_identity_apart_from_one_without_it() {
    let mut c = campaign();
    let first = c.hit(None, &[]);
    let second = c.hit(None, &[("header", parsed(r#"{"n_max": null}"#))]);
    assert_eq!(
        at(at(&first, "samples"), "sha256"),
        at(at(&second, "samples"), "sha256")
    );
    let receipt = c.reported();
    let keys = keys(&receipt);
    assert_eq!(keys.len(), 2);
    assert_eq!(items(&keys[0])[N_MAX], integer(1));
    assert_eq!(items(&keys[1])[N_MAX], Value::Null);
    assert!(
        !reasons(&receipt)
            .iter()
            .any(|r| r.ends_with("repeats a run identity"))
    );
}

#[test]
fn a_failed_read_under_a_digest_leaves_a_later_file_of_that_digest_to_be_decoded() {
    let mut c = campaign();
    let first = c.hit(None, &[]);
    let cell = c.cell("request_tail", "hardware", "h1", None, &[]);
    let absent = with(
        &missing(&c, "samples"),
        "sha256",
        at(at(&cell, "samples"), "sha256").clone(),
    );
    object(&mut cells_mut(&mut c)[0]).insert("samples", absent.clone());
    assert_eq!(at(at(&first, "samples"), "sha256"), at(&absent, "sha256"));
    let parses = Cell::new(0);
    let seams = Seams::default().pair(bound(&cell)).reader(counted(&parses));
    let receipt = taken(c.report(log(), &supported(), seams));
    assert_eq!(parses.get(), 1);
    let found = entries(&receipt);
    assert!(members(found[0]).get("summary").is_none());
    let failed = reasons(found[0]);
    assert_eq!(failed.len(), 3, "{failed:?}");
    assert_eq!(failed[..2], UNBOUND);
    let unreadable = format!(
        "cell samples {} is unreadable: ",
        quoted(at(&absent, "path"))
    );
    assert!(failed[2].starts_with(&unreadable), "{failed:?}");
    assert!(members(found[1]).get("summary").is_some());
    assert_eq!(reasons(found[1]), UNBOUND);
}

#[test]
fn a_bound_run_whose_workload_is_no_text_ends_the_report_before_the_reader_runs() {
    let mut c = campaign();
    let cell = c.hit(None, &[]);
    let (result, runs) = bound(&cell);
    let mut numbered = Object::new();
    for (digest, run) in runs.iter() {
        numbered.insert(digest.clone(), with(run, "workload", integer(5)));
    }
    let parses = Cell::new(0);
    let seams = Seams::default()
        .pair((result.clone(), numbered))
        .reader(counted(&parses));
    match c.report(log(), &supported(), seams) {
        Err(fault) if fault.kind() == Kind::Fault => {
            assert_eq!(
                fault.sentence().to_string(),
                "the bound run's workload 5 is no text"
            );
        }
        other => panic!("a fault, not {other:?}"),
    }
    assert_eq!(parses.get(), 0);
    let seams = Seams::default()
        .pair((result, runs))
        .reader(counted(&parses));
    let receipt = taken(c.report(log(), &supported(), seams));
    assert_eq!(parses.get(), 1);
    assert!(members(only(&receipt)).get("summary").is_some());
}

#[test]
fn a_fault_of_the_binding_ends_the_report_as_a_fault() {
    let mut c = campaign();
    let faulting = |_: Option<&Value>, _: &Value, _: &Object| {
        Err(Refusal::fault(Text::from("the binding faults")))
    };
    match c.report(log(), manifest(), Seams::default().binding(faulting)) {
        Err(fault) if fault.kind() == Kind::Fault => {
            assert_eq!(fault.sentence().to_string(), "the binding faults");
        }
        other => panic!("a fault, not {other:?}"),
    }
}

/// `TICKET_REASONS` is the ticket's whole list of reasons for a revision contrast of noise over
/// the scored records with no safety manifest and no cited target, in the ticket's order. The
/// envelope fixes `e_max`; each undeclared header field contributes one reason.
const TICKET_REASONS: [&str; 20] = [
    "the campaign records no safety manifest",
    "the safety manifest's budget_usd None is not within the campaign authority's 100",
    "the safety manifest's host_hours None is not within the campaign authority's 10",
    "the revision contrast cites no campaign artifact and cell",
    "no judge on this revision bounds the request tail between the baseline and the candidate, \
     the hit gate bounding hit latency alone",
    "control aa derived 'null' from values the campaign driver declares, which no judge on this \
     revision derives from their evidence",
    "control always-miss reports 'retention-fails', but no judge on this revision derives its \
     outcome from its evidence",
    "control leaked-capacity reports 'plateau-fails', but no judge on this revision derives its \
     outcome from its evidence",
    "control foreground-hog reports 'hit-gate-fails', but no judge on this revision derives its \
     outcome from its evidence",
    "control advertised-rate reports 'uncredited', but no judge on this revision derives its \
     outcome from its evidence",
    "control calibration-drift derived 'stable' from values the campaign driver declares, which \
     no judge on this revision derives from their evidence",
    "the block outcomes and calibration values are the campaign driver's declarations, which no \
     judge on this revision derives from their evidence",
    "the envelope declares no n_max, so the blocks' header is unfrozen",
    "the envelope declares no volume_size_bytes, so the blocks' header is unfrozen",
    "the envelope declares no iops, so the blocks' header is unfrozen",
    "the envelope declares no host_sharing, so the blocks' header is unfrozen",
    "the envelope declares no platform_row, so the blocks' header is unfrozen",
    "the envelope declares no cpu_family, so the blocks' header is unfrozen",
    "the envelope declares no workload_sha256, so the blocks' header is unfrozen",
    "the frame names no frozen population manifest, so the blocks' workload is unfrozen",
];

#[test]
fn a_revision_contrast_judges_its_ticket_by_the_hit_gates_result_before_its_demotions() {
    use crate::measurement_frame::measure_support::{Comparison, noise, scored};
    let (records, log) = scored(None, &["warm-takeover/idle"]);
    let mut c = Campaign::new(&records);
    let base = "b".repeat(40);
    let digests = RecordKind::ALL.map(|kind| Text::from(records.get(kind).sha256()));
    let seed = crate::measurement_frame::campaign_id(
        [&digests[0], &digests[1], &digests[2]],
        &Text::from(COMMIT),
        &Text::from(NO_PATCH),
        Some([&Text::from(base.as_str()), &Text::from(NO_PATCH)]),
        None,
    )
    .expect("UTF-8 parts");
    let frame = records.get(RecordKind::Frame).document().clone();
    let dir = c.dir().to_path_buf();
    let revision = at(&c.value, "revision").clone();
    let mut part = Comparison::new(&dir, &frame, &seed, "revision", revision, Some(baseline()));
    part.full(
        &|set, arm, i, slot| Value::Float(noise(set, arm, i, slot)),
        "warm-takeover",
        "idle",
    );
    for (key, member) in members(&part.value()).iter() {
        c.fields().insert(key.clone(), member.clone());
    }
    c.fields().insert("campaign", Value::String(seed));
    for (verdict_of_gate, member) in [("pass", "PASS"), ("fail", "UNACCEPTABLE_REGRESSION")] {
        let gate = parsed(&format!(
            r#"{{"verdict": "{verdict_of_gate}", "reasons": [], "gate": {{"main": "{base}"}}}}"#
        ));
        let seams = Seams::default()
            .holding(&records)
            .pair((gate, Object::new()));
        let receipt = taken(c.report(&log, &supported(), seams));
        let h = at(&receipt, "hit_gate");
        assert_eq!(verdict(h), "inconclusive", "{verdict_of_gate}");
        assert_eq!(reasons(h), [FAULTED], "{verdict_of_gate}");
        let comparison = at(&receipt, "comparison");
        let ticket = at(comparison, "ticket");
        assert_eq!(at(at(ticket, "members"), "hit_latency"), &word(member));
        assert_eq!(reasons(ticket), TICKET_REASONS, "{verdict_of_gate}");
        assert_eq!(
            at(comparison, "declared"),
            &word(crate::measurement_frame::DECLARED)
        );
    }
}

#[test]
fn the_receipts_reasons_stand_in_the_order_of_their_groups() {
    let Filled {
        document,
        records,
        log,
    } = filled();
    let mut c = Campaign::new(&records);
    c.fields()
        .insert("campaign", word("measure-0000000000000000"));
    let header = header_mut(&mut c);
    header.insert("locality", integer(5));
    header.insert("iops", word("x"));
    header.insert("e_max", integer(999));
    header.insert("rate", integer(2000));
    c.hit(None, &[]);
    let first = c.hit(None, &[]);
    let passing = || {
        (
            parsed(r#"{"verdict": "pass", "reasons": []}"#),
            Object::new(),
        )
    };
    let seams = Seams::default().holding(&records).pair(passing());
    let receipt = taken(c.report(&log, &document, seams));
    let derived = id_of(&records, NO_PATCH);
    let identity = key_of(&derived, "hit_latency", "idle", &first, integer(1));
    assert_eq!(
        members(at(&receipt, "cells"))
            .iter()
            .map(|(key, _)| key.to_string())
            .collect::<Vec<_>>(),
        std::slice::from_ref(&identity)
    );
    let envelope = at(records.get(RecordKind::Frame).document(), "envelope");
    let e_max = format!(
        "header e_max is not the envelope's {}",
        json::line(at(envelope, "e_max"))
    );
    let rate = "header rate 2000 is not the qualification's offered rate 1000";
    let controlled = controls_with(reporting("always-miss", "retention-fails"));
    let repeated = format!("cell {identity} repeats a run identity");
    let wrong_id =
        format!("the campaign id is not {derived}, the one its records and revision derive");
    let mut expected = vec![
        wrong_id.clone(),
        "header locality 5 is off its type".to_string(),
        "header iops 'x' is off its type".to_string(),
        e_max.clone(),
        rate.to_string(),
    ];
    expected.extend(controlled.iter().cloned());
    expected.push(repeated.clone());
    assert_eq!(reasons(&receipt), expected);
    assert_eq!(gate_reasons(&receipt), [UNESTABLISHED]);
    let mut unheld = held(&records);
    for kind in ["statistics", "policy"] {
        unheld.remove(&Text::from(format!("{RECORDS_PATH}/{kind}.json")));
    }
    let seams = Seams::default()
        .held(move |_, _, path: &Text| Ok(unheld.get(path).cloned()))
        .pair(passing());
    let receipt = taken(c.report(&log, &document, seams));
    let unregistered = |kind: RecordKind| {
        format!(
            "commit {COMMIT} does not hold {} version {}, so nothing shows it preceded the runs",
            kind.name(),
            json::line(at(records.get(kind).document(), "version"))
        )
    };
    let mut expected = vec![
        unregistered(RecordKind::Statistics),
        unregistered(RecordKind::Policy),
        wrong_id,
        "header locality 5 is off its type".to_string(),
        "header iops 'x' is off its type".to_string(),
        e_max.clone(),
        rate.to_string(),
    ];
    expected.extend(controlled.iter().cloned());
    expected.push(repeated.clone());
    assert_eq!(reasons(&receipt), expected);
    assert_eq!(gate_reasons(&receipt), [UNESTABLISHED]);
    c.fields().insert("campaign", Value::String(derived));
    let header = header_mut(&mut c);
    let locality = header.remove("locality").expect("a locality");
    header.insert("locality", locality);
    let seams = Seams::default().holding(&records).pair(passing());
    let receipt = taken(c.report(&log, &document, seams));
    let mut expected = vec![
        "header iops 'x' is off its type".to_string(),
        "header locality 5 is off its type".to_string(),
        e_max,
        rate.to_string(),
    ];
    expected.extend(controlled);
    expected.push(repeated);
    assert_eq!(reasons(&receipt), expected);
    assert_eq!(gate_reasons(&receipt), [FAULTED]);
}

#[test]
fn a_campaign_without_hosts_cells_or_controls_reads_each_default() {
    let mut c = campaign();
    for key in ["hosts", "cells", "controls"] {
        c.fields().remove(key);
    }
    let receipt = c.reported();
    assert_eq!(at(&receipt, "hosts"), &Value::Object(Object::new()));
    assert_eq!(at(&receipt, "cells"), &Value::Object(Object::new()));
    assert_eq!(
        reasons(&receipt),
        [
            AA_UNREACHED,
            "control always-miss is unrun",
            "control leaked-capacity is unrun",
            "control foreground-hog is unrun",
            "control advertised-rate is unrun",
            DRIFT_UNREACHED,
        ]
    );
    let mut c = campaign();
    c.hit(None, &[("header", parsed(r#"{"rate": 2000}"#))]);
    c.cell("origin_demand", "hardware", "h1", None, &[]);
    object(cells_mut(&mut c).last_mut().expect("a cell")).remove("samples");
    let receipt = c.reported();
    let keys = keys(&receipt);
    assert_eq!(items(&keys[0])[N_MAX], integer(1));
    assert_eq!(items(&keys[1])[FIELD], word("origin_demand"));
    assert_eq!(items(&keys[1])[SAMPLES], Value::Null);
}

#[test]
fn the_sizing_hand_off_lists_the_sizing_fields_cells_in_the_campaigns_order() {
    let mut c = campaign();
    let mut listed = Vec::new();
    for (field, stratum) in [
        ("store_requests", "idle"),
        ("hit_latency", "idle"),
        ("checkpoint_units", "idle"),
        ("store_requests", "publish"),
    ] {
        let cell = c.cell(field, "hardware", "h1", None, &[("stratum", word(stratum))]);
        listed.push(key_of(
            &id_of(records(), NO_PATCH),
            field,
            stratum,
            &cell,
            integer(1),
        ));
    }
    let receipt = c.reported();
    assert_eq!(members(at(&receipt, "cells")).len(), 4);
    let sized = strings(at(at(&receipt, "sizing"), "cells"));
    assert_eq!(
        sized,
        [listed[0].clone(), listed[2].clone(), listed[3].clone()]
    );
    for key in &sized {
        assert!(members(at(&receipt, "cells")).get(key).is_some(), "{key}");
    }
}

#[test]
fn a_second_path_under_a_kept_digest_is_checked_before_the_kept_summary() {
    for (bytes, summarized) in [(latencies(701, 4000), false), (latencies(700, 4000), true)] {
        let mut c = campaign();
        let cell = c.hit(None, &[]);
        c.cell("request_tail", "hardware", "h1", None, &[]);
        let other = c.file("other", &bytes);
        let reference = with(&other, "sha256", at(at(&cell, "samples"), "sha256").clone());
        object(&mut cells_mut(&mut c)[1]).insert("samples", reference.clone());
        let parses = Cell::new(0);
        let counting = counted(&parses);
        let seams = Seams::default().pair(bound(&cell)).reader(counting);
        let receipt = taken(c.report(log(), &supported(), seams));
        assert_eq!(parses.get(), 1, "{summarized}");
        let found = entries(&receipt);
        assert!(members(found[0]).get("summary").is_some());
        assert_eq!(reasons(found[0]), UNBOUND);
        assert_eq!(
            members(found[1]).get("summary").is_some(),
            summarized,
            "{summarized}"
        );
        let mut expected: Vec<String> = UNBOUND.map(String::from).to_vec();
        if !summarized {
            expected.push(format!(
                "cell samples {} is not the file its SHA-256 names",
                quoted(at(&reference, "path"))
            ));
        }
        assert_eq!(reasons(found[1]), expected, "{summarized}");
    }
}

#[test]
fn an_unreadable_control_evidence_or_samples_file_is_named_ahead_of_the_systems_text() {
    let mut c = campaign();
    let evidence = missing(&c, "always-miss");
    let controls = object(c.fields().get_mut("controls").expect("controls"));
    object(controls.get_mut("always-miss").expect("always-miss"))
        .insert("evidence", evidence.clone());
    let cell = c.hit(None, &[]);
    let samples = missing(&c, "samples");
    object(cells_mut(&mut c).last_mut().expect("a cell")).insert("samples", samples.clone());
    let unreadable_cell = with(&cell, "samples", samples.clone());
    let parses = Cell::new(0);
    let counting = counted(&parses);
    let seams = Seams::default()
        .pair(bound(&unreadable_cell))
        .reader(counting);
    let receipt = taken(c.report(log(), &supported(), seams));
    assert_eq!(parses.get(), 0);
    let control = format!(
        "control always-miss evidence {} is unreadable: ",
        quoted(at(&evidence, "path"))
    );
    for found in [
        reasons(&receipt),
        strings(at(at(&receipt, "ranking"), "withheld")),
    ] {
        assert_eq!(found.len(), 6, "{found:?}");
        assert!(found[1].starts_with(&control), "{found:?}");
        assert_eq!(found[2], reporting("leaked-capacity", "plateau-fails"));
    }
    let entry = reasons(only(&receipt));
    assert_eq!(entry.len(), 3, "{entry:?}");
    assert_eq!(entry[..2], UNBOUND);
    let unreadable = format!(
        "cell samples {} is unreadable: ",
        quoted(at(&samples, "path"))
    );
    assert!(entry[2].starts_with(&unreadable), "{entry:?}");
    assert!(members(only(&receipt)).get("summary").is_none());
}

/// The result of samples whose reader ended in the marked fault is built by requests that can
/// fail: under a limit one byte below the reason and below its list of one, `unsummarized` returns
/// the marked fault behind that one refused request. With no limit the result holds no summary
/// and the one reason `MemoryError: `. A refusal that is not marked gives its own reason, and a
/// fault with an empty sentence the empty text: the mark selects the words, and the sentence
/// does not.
#[test]
fn the_result_of_a_marked_fault_passes_the_mark_on_where_a_request_of_it_finds_no_room() {
    use crate::heap::{limited, refusals};
    for (name, request) in [
        ("the reason", 13),
        ("the list of one reason", size_of::<Text>()),
    ] {
        let (found, refused) = limited(request - 1, || {
            refusals(|| super::unsummarized(&Refusal::unfit()))
        });
        assert!(found.is_err_and(|fault| fault.is_unfit()), "{name}");
        assert_eq!(refused, 1, "{name}: refused requests");
    }
    assert_eq!(
        super::unsummarized(&Refusal::unfit()),
        Ok((None, vec![Text::from("MemoryError: ")]))
    );
    assert_eq!(
        super::unsummarized(&Refusal::refused(Text::from("no samples"))),
        Ok((None, vec![Text::from("Refusal: no samples")]))
    );
    assert_eq!(
        super::unsummarized(&Refusal::fault(Text::from(""))),
        Ok((None, vec![Text::from("")]))
    );
}

/// A copy of a cached result is made by requests that can fail, for a result that no fault made
/// as for the result of the marked fault. Under a limit one byte below the list of the marked
/// result, and below the room of a summary's one member, `copied` returns the marked fault behind
/// that one refused request; the reason's text asks less than the list ahead of it. With no limit
/// each copy equals its result.
#[test]
fn a_copy_of_a_cached_result_that_finds_no_room_is_the_marked_fault() {
    use crate::heap::{limited, refusals};
    let marked = (None, vec![Text::from("MemoryError: ")]);
    let mut summary = Object::new();
    summary.insert("h", Value::Null);
    let summarized = (Some(summary), Vec::new());
    for (name, result, request) in [
        ("the marked result's list", &marked, size_of::<Text>()),
        (
            "a summary's room",
            &summarized,
            4 * size_of::<(Text, Value)>(),
        ),
    ] {
        let (copy, refused) = limited(request - 1, || refusals(|| super::copied(result)));
        assert!(copy.is_err_and(|fault| fault.is_unfit()), "{name}");
        assert_eq!(refused, 1, "{name}: refused requests");
        assert_eq!(super::copied(result).as_ref(), Ok(result), "{name}");
    }
}

/// The write of the samples cache asks its key and its table's room by requests that can fail,
/// ahead of the insert. The digest here holds 64 bytes and the result is the marked fault's, whose
/// copy asks less: under a limit of 63 bytes the key finds no room, and under 64 bytes the table,
/// and `kept` returns the marked fault behind that one refused request and leaves the cache empty.
/// With no limit the cache holds the result under the digest. A key copied or a table grown by a
/// request that cannot fail ends the executable under these limits.
#[test]
fn a_cache_write_whose_key_or_table_finds_no_room_is_the_marked_fault() {
    use crate::heap::{limited, refusals};
    let digest = Text::from("d".repeat(64));
    let found = (None, vec![Text::from("MemoryError: ")]);
    assert!(size_of::<Text>() <= 64);
    for (name, limit) in [("the key", 63), ("the table", 64)] {
        let mut cache = std::collections::HashMap::new();
        let (kept, refused) = limited(limit, || {
            refusals(|| super::kept(&mut cache, &digest, &found))
        });
        assert!(kept.is_err_and(|fault| fault.is_unfit()), "{name}");
        assert_eq!(refused, 1, "{name}: refused requests");
        assert!(cache.is_empty(), "{name}");
    }
    let mut cache = std::collections::HashMap::new();
    super::kept(&mut cache, &digest, &found).expect("the entry fits");
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.get(&digest), Some(&found));
}
