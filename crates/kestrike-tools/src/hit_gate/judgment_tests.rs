use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use super::{Cell, Placed, Revisions, judge, judge_runs, judged, render, shaped};
use crate::hit_gate::campaign::tests::numbers;
use crate::hit_gate::run_support::{
    Arranged, IDS, JUDGE, Replace, address, as_object, as_object_mut, as_text, assert_refusal, at,
    at_mut, campaign, campaign_of, campaign_with, episode, integer_value, judged_by, parsed,
    positions, receipt_of, rows, stand_in, text,
};
use crate::hit_gate::safety::tests::SAFETY;
use crate::hit_gate::statistics::GRANTS;
use crate::hit_gate::statistics::tests::{case, granting};
use crate::hit_gate::test_support::{
    CAMPAIGN, CANDIDATE, CELL, DIGEST, MAIN, SEED, document, filled,
};
use crate::hit_gate::{ENVELOPE, Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::python;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("judgment_recorded.json")).expect("the recorded file is JSON")
});

const RECORD: &str = "record the gate's receipts again with `python3 -I -B record.py OUT` from the \
     checkout's top, with the recorder of the newest comment of pull request 654 that gives its text";

const IDLE: &str = "request-weighted/idle/0";

fn recorded(name: &str, row: &str) -> &'static Value {
    at(case(&RECORDED, name), row)
}

fn written(receipt: &Value, dir: Option<&Path>) -> String {
    let text = render(receipt);
    match dir {
        Some(dir) => {
            let path = dir.to_str().expect("the scratch path is UTF-8");
            let quoted = json::line(&self::text(path));
            let escaped = &quoted[1..quoted.len() - 1];
            text.replace(path, "{dir}").replace(escaped, "{dir}")
        }
        None => text,
    }
}

fn agreed(name: &str, row: &str, receipt: &Value, dir: Option<&Path>) {
    let text = written(receipt, dir);
    assert_eq!(
        python::hexdigest(text.as_bytes()),
        as_text(at(recorded(name, row), "sha256")),
        "{name}, {row}: the receipt's text is not the gate's; {RECORD}"
    );
}

fn refused_as(name: &str, row: &str, found: &Refusal, dir: &Path) {
    assert_refusal(found, recorded(name, row), dir, &format!("{name}, {row}"));
}

fn cell<'a>(receipt: &'a Value, key: &str) -> &'a Value {
    at(at(receipt, "cells"), key)
}

fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().map(|item| as_text(item).to_owned()).collect(),
        other => panic!("a list of texts, not {other:?}"),
    }
}

fn run_at(campaign: &mut Value, index: usize) -> &mut Object {
    match at_mut(campaign, "runs") {
        Value::Array(runs) => as_object_mut(&mut runs[index]),
        other => panic!("the runs are a list, not {other:?}"),
    }
}

fn receipt_paths(campaign: &Value, index: usize) -> Vec<String> {
    let Value::Array(runs) = at(campaign, "runs") else {
        panic!("the runs are a list");
    };
    texts(at(&runs[index], "receipts"))
}

fn edit_receipts(campaign: &Value, index: usize, edit: &dyn Fn(&str, &mut Object)) {
    for path in receipt_paths(campaign, index) {
        let mut receipt = parsed(&fs::read_to_string(&path).expect("the receipt reads"));
        let hardware = as_object_mut(at_mut(&mut receipt, "hardware"));
        let role = as_text(hardware.get("role").expect("a receipt names its role")).to_owned();
        edit(&role, hardware);
        fs::write(&path, json::line(&receipt)).expect("the receipt is written");
    }
}

fn every_run(campaign: &Value, edit: &dyn Fn(&str, &mut Object)) {
    let Value::Array(runs) = at(campaign, "runs") else {
        panic!("the runs are a list");
    };
    for index in 0..runs.len() {
        edit_receipts(campaign, index, edit);
    }
}

fn first_case(hardware: &mut Object) -> &mut Object {
    match hardware.get_mut("cases") {
        Some(Value::Array(cases)) => as_object_mut(&mut cases[0]),
        other => panic!("a section lists its cases, not {other:?}"),
    }
}

fn of<'a>(object: &'a mut Object, key: &str) -> &'a mut Object {
    as_object_mut(
        object
            .get_mut(key)
            .unwrap_or_else(|| panic!("the object holds {key}")),
    )
}

#[test]
fn bound_runs_of_a_filled_manifest_pass_their_cell_and_render_a_receipt() {
    let arranged = Arranged::new();
    let receipt = receipt_of(&arranged, &campaign(&arranged));
    let idle = cell(&receipt, IDLE);
    assert_eq!(*at(&receipt, "envelope"), *ENVELOPE);
    assert_eq!(as_text(at(idle, "verdict")), "pass", "{idle:?}");
    let ids: Vec<String> = match at(idle, "runs") {
        Value::Array(runs) => runs
            .iter()
            .map(|run| as_text(at(run, "id")).to_owned())
            .collect(),
        other => panic!("the cell lists its runs, not {other:?}"),
    };
    let scheduled: Vec<String> = positions(&arranged)
        .iter()
        .map(|p| {
            episode(
                &arranged,
                CAMPAIGN,
                [p.block, u64::from(p.slot), u64::from(p.repeat)],
            )
        })
        .collect();
    assert_eq!(ids, scheduled);
    let identity = at(idle, "identity");
    assert_eq!(
        *at(at(identity, "owner"), "volumes"),
        parsed(r#"["vol-1"]"#)
    );
    for role in ["owner", "client"] {
        assert_eq!(as_text(at(at(identity, role), "address")), address(role));
    }
    let built = text(&python::hexdigest(
        json::line(&parsed(r#"["d"]"#)).as_bytes(),
    ));
    let mut dependencies = Object::new();
    dependencies.insert("main", built.clone());
    dependencies.insert("candidate", built);
    assert_eq!(
        *at(identity, "dependencies"),
        Value::Object(dependencies),
        "the identity the campaign compares names each revision's dependency set"
    );
    assert_eq!(
        (
            at(&receipt, "main"),
            at(&receipt, "candidate"),
            at(&receipt, "seed")
        ),
        (&text(MAIN), &text(CANDIDATE), &integer_value(SEED))
    );
    assert_eq!(as_text(at(&receipt, "judge_sha256")), JUDGE);
    assert_eq!(
        as_text(at(at(&receipt, "recovery"), "verdict")),
        "inconclusive"
    );
    assert_eq!(
        as_text(at(at(&receipt, "pacing"), "verdict")),
        "inconclusive",
        "no publish cell was measured"
    );
    assert_eq!(
        texts(at(cell(&receipt, "large-object/idle/0"), "reasons")),
        ["no runs of the declared cell"]
    );
    assert_eq!(as_text(at(&receipt, "verdict")), "inconclusive");
    let found = written(&receipt, Some(arranged.dir()));
    assert!(
        found == as_text(at(&RECORDED, "text")),
        "the receipt's text is not the gate's recorded text byte for byte; {RECORD}\n{found}"
    );
}

#[test]
fn a_failed_preservation_qualification_is_the_handoff() {
    let mut arranged = Arranged::new();
    let preservation = as_object_mut(at_mut(arranged.q_mut(), "preservation"));
    preservation.insert("qualified", Value::Bool(false));
    let receipt = receipt_of(&arranged, &campaign(&arranged));
    assert_eq!(as_text(at(&receipt, "verdict")), "handoff");
    assert_eq!(
        as_text(at(at(&receipt, "handoff"), "obligation")),
        "takeover-history-suffix-damage-qualification-failure"
    );
    let name = "a_failed_preservation_qualification_is_the_handoff";
    agreed(name, "receipt", &receipt, Some(arranged.dir()));
}

#[test]
fn a_regressed_candidate_fails_its_cell() {
    let arranged = Arranged::new();
    let receipt = receipt_of(&arranged, &campaign_with(&arranged, 800, None, None));
    assert_eq!(as_text(at(cell(&receipt, IDLE), "verdict")), "fail");
    assert_eq!(as_text(at(&receipt, "verdict")), "fail");
    agreed(
        "a_regressed_candidate_fails_its_cell",
        "receipt",
        &receipt,
        Some(arranged.dir()),
    );
}

type Tamper = Box<dyn Fn(&Arranged, &mut Value)>;

fn run5(edit: impl Fn(&str, &mut Object) + 'static) -> Tamper {
    Box::new(move |_, campaign| edit_receipts(campaign, 5, &edit))
}

fn owner(key: &'static str, value: &'static str) -> Tamper {
    run5(move |role, section| {
        if role == "owner" {
            section.insert(key, parsed(value));
        }
    })
}

fn every_role(key: &'static str, value: &'static str) -> Tamper {
    run5(move |_, section| section.insert(key, parsed(value)))
}

fn of_case(role: &'static str, edit: impl Fn(&mut Object) + 'static) -> Tamper {
    run5(move |found, section| {
        if found == role {
            edit(first_case(section));
        }
    })
}

fn mapping(role: &'static str, key: &'static str, value: &'static str) -> Tamper {
    of_case(role, move |case| {
        of(case, "mappings").insert(key, parsed(value))
    })
}

fn peer(role: &'static str, value: String) -> Tamper {
    of_case(role, move |case| {
        of(case, "inputs").insert("KESTRIKE_PEER", text(&value))
    })
}

fn observed(edit: impl Fn(&mut Vec<Value>) + 'static) -> Tamper {
    of_case("client", move |case| match case.get_mut("observed") {
        Some(Value::Array(lines)) => edit(lines),
        other => panic!("the case lists its observed lines, not {other:?}"),
    })
}

fn samples_path(campaign: &Value, index: usize) -> String {
    let client = parsed(&fs::read_to_string(&receipt_paths(campaign, index)[1]).expect("reads"));
    let mut hardware = at(&client, "hardware").clone();
    let case = first_case(as_object_mut(&mut hardware));
    as_text(at(
        &Value::Object(of(case, "inputs").clone()),
        "KESTRIKE_HIT_SAMPLES",
    ))
    .to_owned()
}

fn faster_first_sample(_: &Arranged, campaign: &mut Value) {
    let path = samples_path(campaign, 0);
    let read = fs::read_to_string(&path).expect("the samples file reads");
    let mut lines: Vec<String> = read.lines().map(str::to_owned).collect();
    let mut first = parsed(&lines[1]);
    let Value::Array(fields) = &mut first else {
        panic!("a sample is a list");
    };
    let end = as_text(&text(&json::line(&fields[3])))
        .parse::<u64>()
        .expect("an end")
        - 50;
    fields[3] = integer_value(end);
    lines[1] = json::text(&first);
    fs::write(&path, format!("{}\n", lines.join("\n"))).expect("the samples file is written");
}

fn hit_line(detail: &str) -> Value {
    parsed(&format!(r#"{{"name": "hit-gate", "detail": "{detail}"}}"#))
}

fn tampers() -> Vec<(&'static str, Tamper, &'static str)> {
    let owner_address = address("owner");
    let client_address = address("client");
    vec![
        (
            "a samples file other than the one printed",
            Box::new(faster_first_sample),
            "is not the one the cell printed",
        ),
        (
            "a candidate revision other than the receipts'",
            Box::new(|_, campaign: &mut Value| {
                as_object_mut(campaign).insert("candidate", text(&"c".repeat(40)));
            }),
            "the campaign id is not",
        ),
        (
            "a missing run",
            Box::new(|_, campaign: &mut Value| {
                let Value::Array(runs) = at_mut(campaign, "runs") else {
                    panic!("the runs are a list")
                };
                runs.pop();
            }),
            "not exactly the cell's schedule",
        ),
        (
            "a foreign episode",
            every_role("episode", r#""e-other""#),
            "ran in another episode",
        ),
        (
            "a duplicated observe line",
            observed(|lines| lines.extend(lines.clone())),
            "printed 2 hit-gate sample lines",
        ),
        (
            "no observe line",
            observed(Vec::clear),
            "printed 0 hit-gate sample lines",
        ),
        (
            "a second hit-gate line of another shape",
            observed(|lines| lines.push(hit_line("samples many"))),
            "printed 2 hit-gate sample lines",
        ),
        (
            "one hit-gate line of another shape",
            observed(|lines| *lines = vec![hit_line("samples many")]),
            "hit-gate line 'samples many'",
        ),
        (
            "another host",
            owner("host", r#"{"instance": "i-other"}"#),
            "differ in host, volume",
        ),
        (
            "another volume",
            mapping("owner", "volume", r#""vol-2""#),
            "differ in host, volume",
        ),
        (
            "other owner functions",
            mapping("owner", "functions", r#"["0000:00:1f.1"]"#),
            "differ in host, volume",
        ),
        (
            "no volume",
            mapping("owner", "volume", "null"),
            "records no bound volume",
        ),
        (
            "a volume that is no string",
            mapping("owner", "volume", "7"),
            "records a malformed volume",
        ),
        (
            "no host instance",
            owner("host", "{}"),
            "records no host instance",
        ),
        (
            "a client routed to another owner",
            peer("client", "10.0.1.99".to_owned()),
            "routes to '10.0.1.99'",
        ),
        (
            "a client peer padded with a space",
            peer("client", format!("{owner_address} ")),
            "routes to",
        ),
        (
            "an owner that lists another client",
            peer("owner", "10.0.1.8".to_owned()),
            "owner lists peers ['10.0.1.8']",
        ),
        (
            "an owner that lists a second client",
            peer("owner", format!("{client_address},10.0.1.8")),
            "owner lists peers",
        ),
        (
            "an owner with no peer input",
            of_case("owner", |case| {
                of(case, "inputs").remove("KESTRIKE_PEER");
            }),
            "owner lists peers",
        ),
        (
            "an owner receipt with no address",
            mapping("owner", "address", "null"),
            "role owner records no ENI address",
        ),
        (
            "a client receipt with no address",
            mapping("client", "address", "null"),
            "role client records no ENI address",
        ),
        (
            "an address that is no string",
            mapping("owner", "address", "7"),
            "role owner records no ENI address",
        ),
        (
            "another owner address on one run",
            Box::new(|arranged, campaign: &mut Value| {
                mapping("owner", "address", r#""10.0.1.6""#)(arranged, campaign);
                peer("client", "10.0.1.6".to_owned())(arranged, campaign);
            }),
            "differ in host, volume",
        ),
        (
            "an owner mappings file replaced during its case",
            of_case("owner", |case| {
                case.insert("mappings_after", text(&"0".repeat(64)));
            }),
            "role owner's mappings file",
        ),
        (
            "a client mappings file replaced during its case",
            of_case("client", |case| {
                case.insert("mappings_after", text(&"0".repeat(64)));
            }),
            "role client's mappings file",
        ),
        (
            "a mappings file unreadable at its case's end",
            of_case("owner", |case| {
                case.insert("mappings_after", Value::Null);
            }),
            "role owner's mappings file",
        ),
        (
            "a receipt with no digest at its case's end",
            of_case("client", |case| {
                case.remove("mappings_after");
            }),
            "role client's mappings file",
        ),
        (
            "a receipt with neither mappings digest",
            of_case("owner", |case| {
                case.remove("mappings_after");
                of(case, "mappings").remove("sha256");
            }),
            "role owner's mappings file",
        ),
        (
            "another toolchain",
            every_role("toolchain", r#"{"rustc": "2", "cargo": "1"}"#),
            "toolchain",
        ),
        (
            "another main dependency set",
            every_role("dependencies", r#"["e"]"#),
            "built different dependencies",
        ),
        (
            "another build environment",
            every_role(
                "build_environment",
                r#"{"CARGO_PROFILE_DEV_OPT_LEVEL": "0"}"#,
            ),
            "built under another environment",
        ),
    ]
}

#[test]
fn each_unbound_or_mismatched_run_moves_a_passing_cell_off_pass() {
    let name = "each_unbound_or_mismatched_run_moves_a_passing_cell_off_pass";
    let rows = tampers();
    assert_eq!(rows.len(), 31);
    for (row, tamper, reason) in rows {
        let arranged = Arranged::new();
        let mut campaign = campaign(&arranged);
        tamper(&arranged, &mut campaign);
        let receipt = receipt_of(&arranged, &campaign);
        let idle = cell(&receipt, IDLE);
        assert_eq!(
            as_text(at(idle, "verdict")),
            "inconclusive",
            "{row}: {idle:?}"
        );
        let reasons = texts(at(idle, "reasons"));
        assert!(
            reasons.iter().any(|found| found.contains(reason)),
            "{row}: {reasons:?}"
        );
        agreed(name, row, &receipt, Some(arranged.dir()));
    }
}

fn idle_judged(name: &str, arranged: &Arranged, campaign: &Value) -> Value {
    let receipt = receipt_of(arranged, campaign);
    agreed(name, "receipt", &receipt, Some(arranged.dir()));
    cell(&receipt, IDLE).clone()
}

fn inconclusive_for(idle: &Value, reason: &str) {
    assert_eq!(as_text(at(idle, "verdict")), "inconclusive", "{idle:?}");
    let reasons = texts(at(idle, "reasons"));
    assert!(
        reasons.iter().any(|found| found.contains(reason)),
        "{reasons:?}"
    );
}

#[test]
fn a_cell_routed_to_another_owner_in_every_run_is_inconclusive() {
    let arranged = Arranged::new();
    let campaign = campaign(&arranged);
    every_run(&campaign, &|role, section| {
        if role == "client" {
            of(first_case(section), "inputs").insert("KESTRIKE_PEER", text("10.0.1.99"));
        }
    });
    let name = "a_cell_routed_to_another_owner_in_every_run_is_inconclusive";
    inconclusive_for(
        &idle_judged(name, &arranged, &campaign),
        "routes to '10.0.1.99'",
    );
}

#[test]
fn an_owner_that_binds_no_volume_is_inconclusive_whatever_the_client_binds() {
    let arranged = Arranged::new();
    let campaign = campaign(&arranged);
    every_run(&campaign, &|role, section| {
        let volume = if role == "owner" {
            Value::Null
        } else {
            text("vol-9")
        };
        of(first_case(section), "mappings").insert("volume", volume);
    });
    let name = "an_owner_that_binds_no_volume_is_inconclusive_whatever_the_client_binds";
    inconclusive_for(
        &idle_judged(name, &arranged, &campaign),
        "role owner records no bound volume",
    );
}

#[test]
fn roles_that_record_one_eni_address_are_inconclusive() {
    let arranged = Arranged::new();
    let campaign = campaign(&arranged);
    every_run(&campaign, &|_, section| {
        let case = first_case(section);
        of(case, "mappings").insert("address", text(address("owner")));
        of(case, "inputs").insert("KESTRIKE_PEER", text(address("owner")));
    });
    let name = "roles_that_record_one_eni_address_are_inconclusive";
    let reason = format!("share the ENI address '{}'", address("owner"));
    inconclusive_for(&idle_judged(name, &arranged, &campaign), &reason);
}

#[test]
fn roles_that_share_one_host_are_inconclusive() {
    let arranged = Arranged::new();
    let campaign = campaign(&arranged);
    every_run(&campaign, &|_, section| {
        section.insert("host", parsed(r#"{"instance": "i-one"}"#));
    });
    let name = "roles_that_share_one_host_are_inconclusive";
    inconclusive_for(
        &idle_judged(name, &arranged, &campaign),
        "share the host 'i-one'",
    );
}

#[test]
fn an_owner_list_is_read_as_the_cell_reads_it() {
    let arranged = Arranged::new();
    let campaign = campaign(&arranged);
    every_run(&campaign, &|role, section| {
        if role == "owner" {
            let padded = format!(" {} ", address("client"));
            of(first_case(section), "inputs").insert("KESTRIKE_PEER", text(&padded));
        }
    });
    let idle = idle_judged(
        "an_owner_list_is_read_as_the_cell_reads_it",
        &arranged,
        &campaign,
    );
    assert_eq!(as_text(at(&idle, "verdict")), "pass");
}

#[test]
fn the_candidate_may_resolve_other_dependencies_than_main() {
    let arranged = Arranged::new();
    let campaign = campaign(&arranged);
    for (index, position) in positions(&arranged).iter().enumerate() {
        if !position.null && position.arm == crate::hit_gate::Arm::B {
            edit_receipts(&campaign, index, &|_, section| {
                section.insert("dependencies", parsed(r#"["d", "e"]"#));
            });
        }
    }
    let name = "the_candidate_may_resolve_other_dependencies_than_main";
    assert_eq!(
        as_text(at(&idle_judged(name, &arranged, &campaign), "verdict")),
        "pass"
    );
}

#[test]
fn a_run_with_another_client_plan_is_inconclusive() {
    let arranged = Arranged::new();
    let replace = |arranged: &Arranged, index: usize, previous: Value| {
        let shift = u64::try_from(index).expect("an index fits a u64");
        let header = [("slots", integer_value(3))];
        (index == 4).then(|| arranged.samples_text(200, previous, Some(&rows(200, shift)), &header))
    };
    let campaign = campaign_with(&arranged, 200, None, Some(&replace));
    let idle = idle_judged(
        "a_run_with_another_client_plan_is_inconclusive",
        &arranged,
        &campaign,
    );
    assert_eq!(
        texts(at(&idle, "reasons")),
        ["Refusal: the runs differ in client slots or source"]
    );
}

#[test]
fn a_run_not_chained_to_its_predecessor_is_inconclusive() {
    let arranged = Arranged::new();
    let campaign = campaign_with(&arranged, 200, Some(2), None);
    let name = "a_run_not_chained_to_its_predecessor_is_inconclusive";
    let idle = idle_judged(name, &arranged, &campaign);
    assert_eq!(as_text(at(&idle, "verdict")), "inconclusive");
    let reasons = texts(at(&idle, "reasons"));
    assert!(
        reasons[0].contains("names none as its predecessor"),
        "{reasons:?}"
    );
    assert!(
        reasons[0].contains("did not run in schedule order"),
        "{reasons:?}"
    );
    let ones = "1".repeat(64);
    let integer = |arranged: &Arranged, index: usize, _: Value| {
        let shift = u64::try_from(index).expect("an index fits a u64");
        (index == 2)
            .then(|| arranged.samples_text(200, parsed(&ones), Some(&rows(200, shift)), &[]))
    };
    let campaign = campaign_with(&arranged, 200, None, Some(&integer));
    for (index, volume) in [(2, "vol-two"), (3, "vol-three")] {
        edit_receipts(&campaign, index, &|role, section| {
            if role == "owner" {
                of(first_case(section), "mappings").insert("volume", text(volume));
            }
        });
    }
    let receipt = receipt_of(&arranged, &campaign);
    let idle = cell(&receipt, IDLE);
    let ids = scheduled_ids(&arranged);
    let Value::Array(runs) = at(&campaign, "runs") else {
        panic!("the runs are a list");
    };
    let first = python::hexdigest(
        fs::read(samples_path(&campaign, 1))
            .expect("reads")
            .as_slice(),
    );
    assert_eq!(runs.len(), ids.len());
    assert_eq!(
        texts(at(idle, "reasons")),
        [format!(
            "Refusal: run {} names {ones} as its predecessor, not {first}: the runs did not run in \
             schedule order, A/A null first",
            ids[2]
        )]
    );
    assert_eq!(
        texts(at(idle, "bound")),
        ["i-client", "i-owner", "vol-1", "vol-two"]
    );
    agreed(
        name,
        "an integer predecessor",
        &receipt,
        Some(arranged.dir()),
    );
}

#[test]
fn control_a_run_that_reuses_another_runs_lines_under_a_chained_header_is_inconclusive() {
    let arranged = Arranged::new();
    let replace = |arranged: &Arranged, index: usize, previous: Value| {
        (index == 3).then(|| arranged.samples_text(200, previous, Some(&rows(200, 0)), &[]))
    };
    let campaign = campaign_with(&arranged, 200, None, Some(&replace));
    let name =
        "control_a_run_that_reuses_another_runs_lines_under_a_chained_header_is_inconclusive";
    let idle = idle_judged(name, &arranged, &campaign);
    assert_eq!(
        texts(at(&idle, "reasons")),
        ["Refusal: two runs hold the same sample lines"]
    );
}

fn with_safety(campaign: &Value, edit: &str) -> Value {
    let mut safety = SAFETY.clone();
    for (key, value) in as_object(&parsed(edit)).iter() {
        as_object_mut(&mut safety).insert(key.clone(), value.clone());
    }
    let mut campaign = campaign.clone();
    as_object_mut(&mut campaign).insert("safety", safety);
    campaign
}

const NEITHER: &str = "the admitted runs bind ['i-client', 'i-owner', 'vol-1'], which the safety manifest \
     lists neither as creates nor as standing";

#[test]
fn the_safety_manifest_is_asked_about_the_hardware_an_admitted_cell_binds() {
    let arranged = Arranged::new();
    let campaign = with_safety(&campaign(&arranged), r#"{"standing": []}"#);
    let receipt = receipt_of(&arranged, &campaign);
    let idle = cell(&receipt, IDLE);
    assert_eq!(as_text(at(idle, "verdict")), "pass", "{idle:?}");
    let identity = at(idle, "identity");
    assert_eq!(
        (
            at(at(identity, "owner"), "instance"),
            at(at(identity, "client"), "instance"),
            at(at(identity, "owner"), "volumes"),
        ),
        (&text("i-owner"), &text("i-client"), &parsed(r#"["vol-1"]"#))
    );
    assert_eq!(texts(at(&receipt, "reasons")), [NEITHER]);
    let name = "the_safety_manifest_is_asked_about_the_hardware_an_admitted_cell_binds";
    agreed(name, "receipt", &receipt, Some(arranged.dir()));
}

#[test]
fn the_safety_manifest_is_asked_about_runs_admitted_before_their_cell_is_refused() {
    let name = "the_safety_manifest_is_asked_about_runs_admitted_before_their_cell_is_refused";
    let arranged = Arranged::new();
    let campaign = campaign_with(&arranged, 200, Some(5), None);
    let receipt = receipt_of(&arranged, &with_safety(&campaign, r#"{"standing": []}"#));
    let idle = cell(&receipt, IDLE);
    assert_eq!(as_text(at(idle, "verdict")), "inconclusive", "{idle:?}");
    assert!(as_object(idle).get("identity").is_none(), "{idle:?}");
    assert_eq!(texts(at(&receipt, "reasons")), [NEITHER]);
    assert_eq!(texts(at(idle, "bound")), ["i-client", "i-owner", "vol-1"]);
    agreed(name, "no standing", &receipt, Some(arranged.dir()));
    for (index, volume) in [(5, "vol-other"), (6, "vol-later")] {
        edit_receipts(&campaign, index, &|role, section| {
            if role == "owner" {
                of(first_case(section), "mappings").insert("volume", text(volume));
            }
        });
    }
    let receipt = receipt_of(&arranged, &campaign);
    let reasons = texts(at(cell(&receipt, IDLE), "reasons"));
    assert!(
        reasons[0].contains("names none as its predecessor"),
        "{reasons:?}"
    );
    assert_eq!(
        texts(at(&receipt, "reasons")),
        ["the campaign touched preexisting resources ['vol-other']"]
    );
    agreed(name, "a preexisting volume", &receipt, Some(arranged.dir()));
}

#[test]
fn a_cell_that_admits_no_run_binds_no_hardware_for_the_safety_manifest() {
    let arranged = Arranged::new();
    let campaign = with_safety(&campaign(&arranged), r#"{"standing": []}"#);
    edit_receipts(&campaign, 0, &|_, section| {
        section.insert("episode", text("e-other"));
    });
    let receipt = receipt_of(&arranged, &campaign);
    let idle = cell(&receipt, IDLE);
    assert!(
        texts(at(idle, "reasons"))[0].contains("ran in another episode"),
        "{idle:?}"
    );
    assert_eq!(texts(at(idle, "bound")), Vec::<String>::new());
    assert_eq!(texts(at(&receipt, "reasons")), Vec::<String>::new());
    let name = "a_cell_that_admits_no_run_binds_no_hardware_for_the_safety_manifest";
    agreed(name, "receipt", &receipt, Some(arranged.dir()));
}

type Edit = Box<dyn Fn(&mut Value)>;

#[test]
fn campaign_level_defects_are_named_in_the_receipt() {
    let name = "campaign_level_defects_are_named_in_the_receipt";
    let set = |key: &'static str, value: Value| {
        move |campaign: &mut Value| as_object_mut(campaign).insert(key, value.clone())
    };
    let other_id = format!("the campaign id is not {CAMPAIGN}");
    let rows: Vec<(&str, Edit, &str, Option<&str>)> = vec![
        (
            "a retried repeat",
            Box::new(|campaign: &mut Value| {
                let Value::Array(runs) = at_mut(campaign, "runs") else {
                    panic!("the runs are a list")
                };
                runs.push(runs[0].clone());
            }),
            "repeats an identity",
            None,
        ),
        (
            "an unguarded campaign",
            Box::new(set("safety", Value::Null)),
            "the campaign records no safety manifest",
            None,
        ),
        (
            "one revision for both arms",
            Box::new(set("candidate", text(MAIN))),
            "no distinct main and candidate revisions",
            Some("no distinct main and candidate revisions"),
        ),
        (
            "no candidate",
            Box::new(|campaign: &mut Value| {
                as_object_mut(campaign).remove("candidate");
            }),
            "no distinct main and candidate revisions",
            None,
        ),
        (
            "another campaign id",
            Box::new(set("campaign", text("c2"))),
            &other_id,
            None,
        ),
    ];
    for (row, tamper, reason, cell_reason) in rows {
        let arranged = Arranged::new();
        let mut campaign = campaign(&arranged);
        tamper(&mut campaign);
        let receipt = receipt_of(&arranged, &campaign);
        let joined = texts(at(&receipt, "reasons")).join(" / ");
        assert!(joined.contains(reason), "{row}: {joined}");
        assert_eq!(as_text(at(&receipt, "verdict")), "inconclusive", "{row}");
        agreed(name, row, &receipt, Some(arranged.dir()));
        if let Some(cell_reason) = cell_reason {
            let reasons = texts(at(cell(&receipt, IDLE), "reasons"));
            assert_eq!(reasons, [cell_reason], "{row}");
        }
    }
    let mut arranged = Arranged::new();
    let protocol = as_object_mut(at_mut(arranged.q_mut(), "protocol"));
    protocol.insert("position_hits", Value::Null);
    let receipt = receipt_of(&arranged, &campaign(&arranged));
    assert_eq!(
        texts(at(cell(&receipt, IDLE), "reasons")),
        ["no predeclared protocol"]
    );
    agreed(
        name,
        "no predeclared protocol",
        &receipt,
        Some(arranged.dir()),
    );
}

#[test]
fn a_relocated_samples_artifact_is_judged_by_its_printed_digest() {
    let name = "a_relocated_samples_artifact_is_judged_by_its_printed_digest";
    for (altered, written) in [(false, "False"), (true, "True")] {
        let arranged = Arranged::new();
        let mut campaign = campaign(&arranged);
        let Value::Array(runs) = at(&campaign, "runs") else {
            panic!("the runs are a list");
        };
        for index in 0..runs.len() {
            let copied = arranged
                .dir()
                .join(format!("collected-{written}-{index}.samples"));
            fs::rename(samples_path(&campaign, index), &copied).expect("the samples file moves");
            if altered && index == 0 {
                let read = fs::read_to_string(&copied).expect("the samples file reads");
                fs::write(&copied, read.replacen("\"hit\",0]", "\"hit\",1]", 1)).expect("written");
            }
            let copied = copied
                .to_str()
                .expect("the scratch path is UTF-8")
                .to_owned();
            run_at(&mut campaign, index).insert("samples", text(&copied));
        }
        let receipt = receipt_of(&arranged, &campaign);
        let idle = cell(&receipt, IDLE);
        let expected = if altered { "inconclusive" } else { "pass" };
        assert_eq!(as_text(at(idle, "verdict")), expected, "{idle:?}");
        if altered {
            assert!(texts(at(idle, "reasons"))[0].contains("is not the one the cell printed"));
        }
        agreed(
            name,
            &format!("altered {written}"),
            &receipt,
            Some(arranged.dir()),
        );
    }
}

#[test]
fn malformed_campaigns_and_run_coordinates_are_refused() {
    let name = "malformed_campaigns_and_run_coordinates_are_refused";
    let arranged = Arranged::new();
    for (row, campaign) in [
        ("a list", "[]"),
        ("no id", r#"{"runs": []}"#),
        ("an empty id", r#"{"campaign": "", "runs": []}"#),
    ] {
        let refusal = judged_by(&arranged, &parsed(campaign)).expect_err(row);
        refused_as(name, row, &refusal, arranged.dir());
    }
    for (row, key, value) in [
        ("a float share", "permille", "0.0"),
        ("a boolean block", "block", "false"),
        ("a negative slot", "slot", "-1"),
        ("a receipts string", "receipts", r#""r.json""#),
        ("a workload that is no text", "workload", "1"),
        ("a phase that is null", "phase", "null"),
        ("a receipt path that is no text", "receipts", "[1]"),
        ("a null samples path", "samples", "null"),
        ("a share of 2^64", "permille", "18446744073709551616"),
    ] {
        let mut campaign = campaign(&arranged);
        run_at(&mut campaign, 0).insert(key, parsed(value));
        let refusal = judged_by(&arranged, &campaign).expect_err(row);
        assert!(
            refusal
                .sentence()
                .to_string()
                .contains("malformed coordinates"),
            "{row}"
        );
        refused_as(name, row, &refusal, arranged.dir());
    }
    let mut campaign = campaign(&arranged);
    let Value::Array(runs) = at_mut(&mut campaign, "runs") else {
        panic!("the runs are a list");
    };
    runs[0] = parsed("[]");
    let refusal = judged_by(&arranged, &campaign).expect_err("a run that is a list");
    refused_as(name, "a run that is a list", &refusal, arranged.dir());
    let mut campaign = self::campaign(&arranged);
    run_at(&mut campaign, 0).insert("permille", parsed("18446744073709551615"));
    let receipt = receipt_of(&arranged, &campaign);
    let outside = cell(&receipt, "request-weighted/idle/18446744073709551615");
    assert_eq!(
        texts(at(outside, "reasons")),
        ["the cell is outside the manifest"]
    );
    agreed(name, "a share of 2^64 - 1", &receipt, Some(arranged.dir()));
}

#[test]
fn a_cell_outside_the_manifest_is_inconclusive() {
    let arranged = Arranged::new();
    let mut campaign = campaign(&arranged);
    for index in 0..16 {
        let run = run_at(&mut campaign, index);
        run.insert("phase", text("publish"));
        run.insert("permille", integer_value(30));
    }
    let receipt = receipt_of(&arranged, &campaign);
    let outside = cell(&receipt, "request-weighted/publish/30");
    assert_eq!(
        texts(at(outside, "reasons")),
        ["the cell is outside the manifest"]
    );
    assert_eq!(as_text(at(&receipt, "verdict")), "inconclusive");
    let name = "a_cell_outside_the_manifest_is_inconclusive";
    agreed(name, "receipt", &receipt, Some(arranged.dir()));
}

fn bare_run(workload: &str, phase: &str, permille: u64, [block, slot, repeat]: [u64; 3]) -> Value {
    let mut run = Object::new();
    run.insert("workload", text(workload));
    run.insert("phase", text(phase));
    run.insert("permille", integer_value(permille));
    run.insert("block", integer_value(block));
    run.insert("slot", integer_value(slot));
    run.insert("repeat", integer_value(repeat));
    run.insert("receipts", Value::Array(Vec::new()));
    Value::Object(run)
}

#[test]
fn blocked_phases_and_workloads_stay_inconclusive_under_the_committed_manifest() {
    let campaign = campaign_of(vec![bare_run(CELL.0, "publish", 100, [0, 0, 0])]);
    let receipt = judge(
        &document(),
        &Text::from(DIGEST),
        &IDS,
        &campaign,
        &stand_in,
        None,
        &Text::from(JUDGE),
    )
    .unwrap_or_else(|refusal| panic!("the judgment refused: {refusal}"));
    let publish = cell(&receipt, "request-weighted/publish/100");
    assert_eq!(as_text(at(publish, "verdict")), "inconclusive");
    assert_eq!(
        texts(at(publish, "reasons")).len(),
        2,
        "the workload's and the phase's blockers"
    );
    assert_eq!(
        as_text(at(at(&receipt, "pacing"), "verdict")),
        "inconclusive"
    );
    assert_eq!(as_text(at(&receipt, "verdict")), "handoff");
    let name = "blocked_phases_and_workloads_stay_inconclusive_under_the_committed_manifest";
    agreed(name, "receipt", &receipt, None);
}

type Identity<'a> = &'a dyn Fn(&Cell) -> Option<Value>;

struct Inner<'a> {
    verdicts: [(u64, &'static str); 4],
    verdict_of: Option<&'a dyn Fn(&Cell) -> &'static str>,
    identity: Identity<'a>,
    bound: &'a dyn Fn(&Cell) -> Option<Value>,
    open: &'a [&'a str],
    edit_q: &'a dyn Fn(&mut Object),
    edit_campaign: &'a dyn Fn(&mut Value),
}

const PASSING: [(u64, &str); 4] = [(100, "pass"), (50, "pass"), (25, "pass"), (0, "pass")];

impl Default for Inner<'_> {
    fn default() -> Self {
        Self {
            verdicts: PASSING,
            verdict_of: None,
            identity: &|_| None,
            bound: &|_| None,
            open: &[],
            edit_q: &|_| {},
            edit_campaign: &|_| {},
        }
    }
}

fn identities() -> (Value, Value) {
    (
        parsed(
            r#"{"toolchain": {"rustc": "1"}, "owner": {"instance": "i-owner", "volumes": ["vol-1"]}}"#,
        ),
        parsed(
            r#"{"toolchain": {"rustc": "1"}, "owner": {"instance": "i-owner-2", "volumes": ["vol-2"]}}"#,
        ),
    )
}

fn inner(arguments: &Inner<'_>) -> Value {
    inner_judged(arguments).unwrap_or_else(|refusal| panic!("the judgment refused: {refusal}"))
}

fn inner_judged(arguments: &Inner<'_>) -> Result<Value, Refusal> {
    let mut document = filled();
    let q = as_object_mut(at_mut(&mut document, "qualification"));
    let pacing = q.get("pacing").expect("a pacing section");
    let ladder = numbers(at(pacing, "ladder_permille"));
    let mut runs = Vec::new();
    for (workload, _) in as_object(&q.get("workloads").cloned().expect("workloads")).iter() {
        let workload = workload.to_str().expect("a workload's name is UTF-8");
        for phase in ["idle", "takeover", "scan"] {
            runs.push(bare_run(workload, phase, 0, [0, 0, 0]));
        }
        for &share in &ladder {
            runs.push(bare_run(workload, "publish", share, [0, 0, 0]));
        }
    }
    let phases = as_object_mut(q.get_mut("phases").expect("phases"));
    let names: Vec<String> = phases.iter().map(|(name, _)| name.to_string()).collect();
    for name in names {
        as_object_mut(phases.get_mut(&name).expect("a phase")).remove("blocked");
    }
    (arguments.edit_q)(q);
    let mut campaign = campaign_of(runs);
    (arguments.edit_campaign)(&mut campaign);
    let stand = |cell: &Cell, _: &[Placed<'_>], _: &Revisions<'_>| -> Result<Value, Refusal> {
        let verdict = match arguments.verdict_of {
            Some(verdict_of) => verdict_of(cell),
            None => arguments
                .verdicts
                .iter()
                .find(|(share, _)| *share == cell.2)
                .map(|(_, verdict)| *verdict)
                .expect("a verdict for each share"),
        };
        let mut result = Object::new();
        result.insert("verdict", text(verdict));
        result.insert("reasons", Value::Array(Vec::new()));
        if let Some(identity) = (arguments.identity)(cell) {
            result.insert("identity", identity);
        }
        if let Some(bound) = (arguments.bound)(cell) {
            result.insert("bound", bound);
        }
        Ok(Value::Object(result))
    };
    let open = arguments
        .open
        .iter()
        .map(|item| Text::from(*item))
        .collect();
    let shaped = shaped(&campaign).unwrap_or_else(|refusal| panic!("a shaped campaign: {refusal}"));
    judged(
        &document,
        &Text::from(DIGEST),
        &shaped,
        open,
        &stand,
        None,
        &Text::from(JUDGE),
    )
}

fn verdict_at(receipt: &Value, key: &str) -> String {
    as_text(at(cell(receipt, key), "verdict")).to_owned()
}

#[test]
fn a_stepped_past_share_does_not_fail_the_campaign() {
    let receipt = inner(&Inner {
        verdicts: [(100, "fail"), (50, "pass"), (25, "pass"), (0, "pass")],
        ..Inner::default()
    });
    assert_eq!(verdict_at(&receipt, "request-weighted/publish/100"), "fail");
    assert_eq!(
        *at(&receipt, "pacing"),
        parsed(r#"{"verdict": "pass", "permille": 50}"#)
    );
    assert_eq!(
        as_text(at(at(&receipt, "recovery"), "verdict")),
        "inconclusive"
    );
    assert_eq!(as_text(at(&receipt, "verdict")), "inconclusive");
    agreed(
        "a_stepped_past_share_does_not_fail_the_campaign",
        "receipt",
        &receipt,
        None,
    );
}

#[test]
fn admitted_cells_on_more_than_one_identity_leave_the_campaign_inconclusive() {
    let name = "admitted_cells_on_more_than_one_identity_leave_the_campaign_inconclusive";
    let (one, other) = identities();
    let mut toolchain = one.clone();
    as_object_mut(&mut toolchain).insert("toolchain", parsed(r#"{"rustc": "2"}"#));
    let named = |receipt: &Value| -> Vec<String> {
        texts(at(receipt, "reasons"))
            .into_iter()
            .filter(|reason| reason.contains(IDLE))
            .collect()
    };
    let judged_with = |row: &str, identity: Identity<'_>| {
        let receipt = inner(&Inner {
            identity,
            ..Inner::default()
        });
        agreed(name, row, &receipt, None);
        named(&receipt)
    };
    assert_eq!(
        judged_with("one identity", &|_| Some(one.clone())),
        Vec::<String>::new()
    );
    let mixed = judged_with("a large-object idle cell on another", &|cell| {
        let other_cell = cell.0 == "large-object" && cell.1 == "idle";
        Some(if other_cell {
            other.clone()
        } else {
            one.clone()
        })
    });
    assert_eq!(mixed.len(), 1, "{mixed:?}");
    assert!(mixed[0].contains("['large-object/idle/0']"), "{mixed:?}");
    let none = judged_with("no identity of the large-object cells", &|cell| {
        (cell.0 != "large-object").then(|| one.clone())
    });
    assert_eq!(none, Vec::<String>::new());
    let scan = judged_with("another toolchain in the scan cells", &|cell| {
        Some(if cell.1 == "scan" {
            toolchain.clone()
        } else {
            one.clone()
        })
    });
    assert_eq!(scan.len(), 1, "{scan:?}");
}

#[test]
fn an_inconclusive_share_stops_the_ladder_instead_of_stepping_down() {
    let receipt = inner(&Inner {
        verdicts: [
            (100, "inconclusive"),
            (50, "pass"),
            (25, "pass"),
            (0, "pass"),
        ],
        ..Inner::default()
    });
    assert_eq!(
        as_text(at(at(&receipt, "pacing"), "verdict")),
        "inconclusive"
    );
    assert_eq!(*at(at(&receipt, "pacing"), "permille"), Value::Null);
    let name = "an_inconclusive_share_stops_the_ladder_instead_of_stepping_down";
    agreed(name, "receipt", &receipt, None);
}

fn plain(runs: Vec<Value>, edit: &[(&str, Value)]) -> Value {
    let mut campaign = campaign_of(runs);
    for (key, value) in edit {
        as_object_mut(&mut campaign).insert(*key, value.clone());
    }
    campaign
}

#[test]
fn a_non_finite_revision_is_written_as_python_writes_it() {
    let name = "a_non_finite_revision_is_written_as_python_writes_it";
    let arranged = Arranged::new();
    for (row, key, value, line) in [
        ("main NaN", "main", f64::NAN, r#" "main": NaN,"#),
        (
            "candidate Infinity",
            "candidate",
            f64::INFINITY,
            r#" "candidate": Infinity,"#,
        ),
        (
            "main -Infinity",
            "main",
            f64::NEG_INFINITY,
            r#" "main": -Infinity,"#,
        ),
    ] {
        let receipt = receipt_of(&arranged, &plain(Vec::new(), &[(key, Value::Float(value))]));
        assert!(render(&receipt).lines().any(|found| found == line), "{row}");
        assert_eq!(
            texts(at(&receipt, "reasons"))[0],
            "no distinct main and candidate revisions"
        );
        agreed(name, row, &receipt, None);
    }
    let floats = parsed(r#"{"b": [NaN, -Infinity], "a": Infinity}"#);
    assert_eq!(
        json::indented_by_nonfinite(&floats, 1),
        "{\n \"a\": Infinity,\n \"b\": [\n  NaN,\n  -Infinity\n ]\n}"
    );
}

fn templated(extra: &str) -> (Arranged, usize) {
    let mut arranged = Arranged::new();
    let interface = as_object_mut(at_mut(arranged.q_mut(), "interface"));
    let template = as_text(interface.get("run_identity").expect("a run identity")).to_owned();
    interface.insert("run_identity", text(&format!("{template}-{extra}")));
    (arranged, template.chars().count() + 1)
}

#[test]
fn each_form_of_the_run_identity_but_a_named_field_and_a_doubled_brace_is_a_fault() {
    let name = "each_form_of_the_run_identity_but_a_named_field_and_a_doubled_brace_is_a_fault";
    let run = || bare_run(CELL.0, CELL.1, CELL.2, [0, 0, 0]);
    let rows: [(&str, &str, &str, bool, bool); 12] = [
        (
            "a conversion",
            "{block!r}",
            "a conversion of a field",
            true,
            false,
        ),
        (
            "a format specification",
            "{block:03}",
            "a format specification of a field",
            true,
            false,
        ),
        (
            "an empty format specification",
            "{block:}",
            "a format specification of a field",
            true,
            false,
        ),
        ("a position", "{0}", "a positional field", false, false),
        (
            "a position in another script's digit",
            "{\u{660}}",
            "a positional field",
            false,
            false,
        ),
        (
            "an automatic position",
            "{}",
            "a positional field",
            false,
            false,
        ),
        (
            "another name",
            "{run}",
            "a field of another name",
            false,
            false,
        ),
        (
            "an attribute",
            "{campaign.__class__}",
            "an attribute of a field",
            true,
            false,
        ),
        (
            "an index",
            "{campaign[0]}",
            "an index of a field",
            true,
            false,
        ),
        ("a lone opening brace", "{", "a lone brace", false, false),
        ("a lone closing brace", "}", "a lone brace", false, false),
        (
            "a positional field before a run of malformed coordinates",
            "{0}",
            "a positional field",
            false,
            true,
        ),
    ];
    for (row, extra, kind, formatted, malformed_after) in rows {
        let (arranged, at_code) = templated(extra);
        let mut runs = vec![run()];
        if malformed_after {
            runs.push(parsed(r#"{"workload": 1}"#));
        }
        let refusal = judged_by(&arranged, &plain(runs, &[])).expect_err(row);
        assert_eq!(refusal.kind(), Kind::Fault, "{row}: {refusal}");
        let sentence = format!(
            "qualification.interface.run_identity holds {kind} at code point {}; a run's id formats the \
             fields {{campaign}}, {{workload}}, {{phase}}, {{permille}}, {{block}}, {{slot}} and \
             {{repeat}} and the doubled braces {{{{ and }}}}",
            at_code
        );
        assert_eq!(refusal.sentence().to_string(), sentence, "{row}");
        let outcome = as_object(recorded(name, row));
        let key = if formatted { "sha256" } else { "raises" };
        assert!(
            outcome.get(key).is_some(),
            "{row}: the gate's outcome is {outcome:?}"
        );
    }
    let (arranged, _) = templated("{0}");
    let receipt = receipt_of(&arranged, &plain(Vec::new(), &[]));
    agreed(name, "no run under a positional field", &receipt, None);
}

#[test]
fn doubled_braces_in_the_run_identity_stand_for_one_brace() {
    let (arranged, _) = templated("{{x}}");
    let run = bare_run(CELL.0, CELL.1, CELL.2, [0, 0, 0]);
    let receipt = receipt_of(&arranged, &plain(vec![run.clone(), run], &[]));
    let id = format!("{}-{{x}}", episode(&Arranged::new(), CAMPAIGN, [0, 0, 0]));
    assert_eq!(episode(&arranged, CAMPAIGN, [0, 0, 0]), id);
    let repeated =
        format!("run {id} repeats an identity; a stopped repeat is missing, never retried");
    assert!(
        texts(at(&receipt, "reasons")).contains(&repeated),
        "{receipt:?}"
    );
    agreed(
        "doubled_braces_in_the_run_identity_stand_for_one_brace",
        "receipt",
        &receipt,
        None,
    );
}

#[test]
fn two_cells_of_one_key_text_are_written_under_it_once() {
    let arranged = Arranged::new();
    let runs = vec![
        bare_run("a/b", "c", 0, [0, 0, 0]),
        bare_run("a", "b/c", 0, [0, 0, 0]),
    ];
    let receipt = receipt_of(&arranged, &plain(runs, &[]));
    let outside: Vec<&Text> = as_object(at(&receipt, "cells"))
        .iter()
        .map(|(key, _)| key)
        .filter(|key| key.to_str() == Some("a/b/c/0"))
        .collect();
    assert_eq!(outside.len(), 1);
    assert_eq!(
        texts(at(cell(&receipt, "a/b/c/0"), "reasons")),
        ["the cell is outside the manifest"]
    );
    agreed(
        "two_cells_of_one_key_text_are_written_under_it_once",
        "receipt",
        &receipt,
        None,
    );
}

fn one_fault(name: &str, tamper: &dyn Fn(&mut Value), sentence: &str) {
    let arranged = Arranged::new();
    let mut campaign = campaign(&arranged);
    tamper(&mut campaign);
    let receipt = receipt_of(&arranged, &campaign);
    let idle = cell(&receipt, IDLE);
    let outcome = recorded(name, "receipt");
    assert_eq!(texts(at(idle, "reasons")), [sentence]);
    assert_eq!(*at(idle, "bound"), *at(outcome, "bound"));
    assert_eq!(*at(idle, "verdict"), *at(outcome, "verdict"));
    assert_eq!(texts(at(idle, "bound")), ["i-client", "i-owner", "vol-1"]);
    agreed(name, "receipt", &receipt, Some(arranged.dir()));
}

#[test]
fn a_receipt_that_is_a_json_array_is_the_cells_one_fault() {
    let name = "a_receipt_that_is_a_json_array_is_the_cells_one_fault";
    let tamper = |campaign: &mut Value| {
        fs::write(&receipt_paths(campaign, 5)[0], "[]").expect("the receipt is written");
    };
    one_fault(name, &tamper, "a receipt holds no hardware object");
}

#[test]
fn the_clients_receipt_alone_is_the_cells_one_fault() {
    let name = "the_clients_receipt_alone_is_the_cells_one_fault";
    let tamper = |campaign: &mut Value| {
        let client = receipt_paths(campaign, 5)[1].clone();
        run_at(campaign, 5).insert("receipts", Value::Array(vec![text(&client)]));
    };
    let sentence = "the receipts of an admitted run hold no section of the role at place 0 of \
                    qualification.interface.roles";
    one_fault(name, &tamper, sentence);
}

#[test]
fn runs_that_are_absent_are_none_and_runs_that_are_null_are_refused() {
    let name = "runs_that_are_absent_are_none_and_runs_that_are_null_are_refused";
    let arranged = Arranged::new();
    let mut absent = plain(Vec::new(), &[]);
    as_object_mut(&mut absent).remove("runs");
    let receipt = receipt_of(&arranged, &absent);
    assert_eq!(verdict_at(&receipt, IDLE), "inconclusive");
    agreed(name, "absent", &receipt, None);
    let refusal =
        judged_by(&arranged, &plain(Vec::new(), &[("runs", Value::Null)])).expect_err("null");
    refused_as(name, "null", &refusal, arranged.dir());
}

#[test]
fn a_revision_with_a_lone_surrogate_is_a_fault_of_the_judgment() {
    let arranged = Arranged::new();
    let main = Text::from_code_points(std::iter::once(0xd800).chain(['a' as u32; 39]))
        .expect("a lone surrogate is a code point of a text");
    let refusal = judged_by(
        &arranged,
        &plain(Vec::new(), &[("main", Value::String(main))]),
    )
    .expect_err("the seed's key has no UTF-8 form");
    let name = "a_revision_with_a_lone_surrogate_is_a_fault_of_the_judgment";
    refused_as(name, "receipt", &refusal, arranged.dir());
    assert_eq!(
        refusal.sentence().to_string(),
        "the manifest's digest, main or candidate holds a lone surrogate, which has no UTF-8 form"
    );
}

#[test]
fn a_blocked_phase_or_workload_is_the_cells_one_reason() {
    let name = "a_blocked_phase_or_workload_is_the_cells_one_reason";
    let arranged = Arranged::new();
    let runs = vec![bare_run(CELL.0, "takeover", 0, [0, 0, 0])];
    let receipt = receipt_of(&arranged, &plain(runs, &[]));
    let manifest = document();
    let phase = at(at(at(&manifest, "qualification"), "phases"), "takeover");
    let takeover = cell(&receipt, "request-weighted/takeover/0");
    assert_eq!(
        *at(takeover, "reasons"),
        Value::Array(vec![at(phase, "blocked").clone()])
    );
    agreed(name, "a blocked phase", &receipt, None);
    let mut arranged = Arranged::new();
    let workload = as_object_mut(at_mut(at_mut(arranged.q_mut(), "workloads"), CELL.0));
    workload.insert("blocked", text("held for the case"));
    let runs = vec![bare_run(CELL.0, CELL.1, CELL.2, [0, 0, 0])];
    let receipt = receipt_of(&arranged, &plain(runs.clone(), &[]));
    assert_eq!(
        texts(at(cell(&receipt, IDLE), "reasons")),
        ["held for the case"]
    );
    agreed(name, "a blocked workload", &receipt, None);
    let workload = as_object_mut(at_mut(at_mut(arranged.q_mut(), "workloads"), CELL.0));
    workload.insert("blocked", text(""));
    let receipt = receipt_of(&arranged, &plain(runs, &[]));
    assert_eq!(
        texts(at(cell(&receipt, IDLE), "reasons")),
        ["the runs are not exactly the cell's schedule"]
    );
    agreed(name, "a falsy blocker", &receipt, None);
}

#[test]
fn each_run_off_the_schedule_leaves_the_cell_off_pass() {
    let name = "each_run_off_the_schedule_leaves_the_cell_off_pass";
    let arranged = Arranged::new();
    let scheduled = || -> Vec<Value> {
        positions(&arranged)
            .iter()
            .map(|p| {
                bare_run(
                    CELL.0,
                    CELL.1,
                    CELL.2,
                    [p.block, u64::from(p.slot), u64::from(p.repeat)],
                )
            })
            .collect()
    };
    let mut off = plain(scheduled(), &[]);
    run_at(&mut off, 15).insert("block", integer_value(9));
    let mut twice = plain(scheduled(), &[]);
    let slot = run_at(&mut twice, 14).get("slot").cloned().expect("a slot");
    run_at(&mut twice, 15).insert("slot", slot);
    for (row, campaign) in [
        ("a run at a position off the schedule", off),
        ("two runs at one position", twice),
    ] {
        let receipt = receipt_of(&arranged, &campaign);
        assert_eq!(
            texts(at(cell(&receipt, IDLE), "reasons")),
            ["the runs are not exactly the cell's schedule"],
            "{row}"
        );
        agreed(name, row, &receipt, None);
    }
}

#[test]
fn a_rejected_reservation_in_the_cells_judgment_is_the_cells_one_fault() {
    let arranged = Arranged::new();
    let campaign = campaign(&arranged);
    let (control, granted) = granting(usize::MAX, || {
        let receipt = receipt_of(&arranged, &campaign);
        let left = GRANTS
            .with(std::cell::Cell::get)
            .expect("the case counts reservations");
        (receipt, usize::MAX - left)
    });
    assert_eq!(verdict_at(&control, IDLE), "pass");
    assert!(as_object(cell(&control, IDLE)).get("identity").is_some());
    let receipt = granting(granted - 1, || receipt_of(&arranged, &campaign));
    let idle = cell(&receipt, IDLE);
    assert_eq!(as_text(at(idle, "verdict")), "inconclusive", "{idle:?}");
    let reasons = texts(at(idle, "reasons"));
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert_eq!(
        reasons,
        ["a block position's hit latencies do not fit in memory"]
    );
    assert_eq!(texts(at(idle, "bound")), ["i-client", "i-owner", "vol-1"]);
    assert!(as_object(idle).get("identity").is_none(), "{idle:?}");
}

fn renamed(campaign: &mut Value) {
    let safety = json::line(&SAFETY).replace(CAMPAIGN, "c2");
    let object = as_object_mut(campaign);
    object.insert("campaign", text("c2"));
    object.insert("safety", parsed(&safety));
}

#[test]
fn each_campaign_level_reason_stands_alone_beside_the_recovery() {
    let name = "each_campaign_level_reason_stands_alone_beside_the_recovery";
    let (one, other) = identities();
    let identity = |cell: &Cell| {
        Some(if cell.0 == "large-object" {
            other.clone()
        } else {
            one.clone()
        })
    };
    let another_id = |campaign: &mut Value| renamed(campaign);
    let seeded = format!(
        "the campaign id is not {CAMPAIGN}, the one campaign of this manifest and revision pair"
    );
    let repeated = format!(
        "run {} repeats an identity; a stopped repeat is missing, never retried",
        episode(&Arranged::new(), CAMPAIGN, [0, 0, 0])
    );
    let identities = "cells ['large-object/idle/0', 'large-object/takeover/0', 'large-object/scan/0', \
                      'large-object/publish/100', 'large-object/publish/50', 'large-object/publish/25'] \
                      ran on another host, volume, PCI functions, ENI address, toolchain or dependency set \
                      than request-weighted/idle/0";
    let unpaced = [
        (100, "inconclusive"),
        (50, "pass"),
        (25, "pass"),
        (0, "pass"),
    ];
    let rows: Vec<(&str, Inner<'_>, Vec<&str>, &str, bool)> = vec![
        (
            "nothing but the recovery",
            Inner::default(),
            vec![],
            "pass",
            false,
        ),
        (
            "an open item",
            Inner {
                open: &["an open item"],
                ..Inner::default()
            },
            vec![],
            "pass",
            false,
        ),
        (
            "no distinct revisions",
            Inner {
                edit_campaign: &|campaign| as_object_mut(campaign).insert("candidate", text(MAIN)),
                ..Inner::default()
            },
            vec!["no distinct main and candidate revisions"],
            "inconclusive",
            false,
        ),
        (
            "another campaign id",
            Inner {
                edit_campaign: &another_id,
                ..Inner::default()
            },
            vec![&seeded],
            "inconclusive",
            false,
        ),
        (
            "no predeclared protocol",
            Inner {
                edit_q: &|q| {
                    as_object_mut(q.get_mut("protocol").expect("a protocol"))
                        .insert("position_hits", Value::Null)
                },
                ..Inner::default()
            },
            vec!["no predeclared protocol"],
            "inconclusive",
            false,
        ),
        (
            "a repeated run id",
            Inner {
                edit_campaign: &|campaign| {
                    let Value::Array(runs) = at_mut(campaign, "runs") else {
                        panic!("the runs are a list")
                    };
                    runs.push(runs[0].clone());
                },
                ..Inner::default()
            },
            vec![&repeated],
            "pass",
            false,
        ),
        (
            "cells on two identities",
            Inner {
                identity: &identity,
                ..Inner::default()
            },
            vec![identities],
            "pass",
            false,
        ),
        (
            "a safety gap",
            Inner {
                edit_campaign: &|campaign| {
                    let mut safety = SAFETY.clone();
                    as_object_mut(&mut safety).insert("teardown_on_failure", Value::Bool(false));
                    as_object_mut(campaign).insert("safety", safety);
                },
                ..Inner::default()
            },
            vec!["no teardown on failure"],
            "pass",
            false,
        ),
        (
            "the pacing",
            Inner {
                verdicts: unpaced,
                ..Inner::default()
            },
            vec![],
            "inconclusive",
            false,
        ),
        (
            "the handoff",
            Inner {
                edit_q: &|q| {
                    as_object_mut(q.get_mut("preservation").expect("a preservation"))
                        .insert("qualified", Value::Bool(false))
                },
                ..Inner::default()
            },
            vec![],
            "pass",
            true,
        ),
    ];
    for (row, arguments, reasons, paced, handoff) in rows {
        let receipt = inner(&arguments);
        assert_eq!(texts(at(&receipt, "reasons")), reasons, "{row}");
        assert_eq!(texts(at(&receipt, "open")), arguments.open, "{row}");
        assert_eq!(
            as_text(at(at(&receipt, "pacing"), "verdict")),
            paced,
            "{row}"
        );
        assert_eq!(
            as_text(at(at(&receipt, "recovery"), "verdict")),
            "inconclusive",
            "{row}"
        );
        assert_eq!(
            as_object(&receipt).get("handoff").is_some(),
            handoff,
            "{row}"
        );
        let expected = if handoff { "handoff" } else { "inconclusive" };
        assert_eq!(as_text(at(&receipt, "verdict")), expected, "{row}");
        agreed(name, row, &receipt, None);
    }
}

#[test]
fn an_empty_pacing_ladder_is_a_fault_of_the_judgment() {
    let edit_q = |q: &mut Object| {
        let pacing = as_object_mut(q.get_mut("pacing").expect("a pacing section"));
        pacing.insert("ladder_permille", Value::Array(Vec::new()));
    };
    let refusal = inner_judged(&Inner {
        edit_q: &edit_q,
        ..Inner::default()
    })
    .expect_err("the judgment refuses an empty ladder");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.sentence().to_string(),
        "qualification.pacing.ladder_permille is empty, so no publish share is selected"
    );
    let outcome = recorded(
        "an_empty_pacing_ladder_is_a_fault_of_the_judgment",
        "receipt",
    );
    assert_eq!(as_text(at(outcome, "raises")), "IndexError");
}

#[test]
fn roles_that_hold_no_cell_case_are_the_cells_one_fault() {
    let mut arranged = Arranged::new();
    let campaign = campaign(&arranged);
    let roles = as_object_mut(at_mut(at_mut(arranged.q_mut(), "interface"), "roles"));
    roles.insert("client", parsed(r#"["another case"]"#));
    let document = arranged.document.clone();
    let digest = Text::from(DIGEST);
    let cells = |cell: &Cell, runs: &[Placed<'_>], pair: &Revisions<'_>| {
        judge_runs(&stand_in, &document, &digest, cell, runs, pair)
    };
    let shaped = shaped(&campaign).unwrap_or_else(|refusal| panic!("a shaped campaign: {refusal}"));
    let receipt = judged(
        &document,
        &digest,
        &shaped,
        Vec::new(),
        &cells,
        None,
        &Text::from(JUDGE),
    )
    .unwrap_or_else(|refusal| panic!("the judgment refused: {refusal}"));
    let idle = cell(&receipt, IDLE);
    assert_eq!(
        texts(at(idle, "reasons")),
        ["no role of qualification.interface.roles holds the cell"]
    );
    assert_eq!(texts(at(idle, "bound")), Vec::<String>::new());
    let name = "roles_that_hold_no_cell_case_are_the_cells_one_fault";
    assert_eq!(
        as_text(at(recorded(name, "receipt"), "raises")),
        "StopIteration"
    );
}

#[test]
fn the_campaigns_shape_then_the_qualification_then_the_check_refuse_first() {
    let name = "the_campaigns_shape_then_the_qualification_then_the_check_refuse_first";
    let mut arranged = Arranged::new();
    let mut bare = arranged.document.clone();
    as_object_mut(&mut bare).remove("qualification");
    let judged_under = |document: &Value, campaign: &Value| {
        judge(
            document,
            &Text::from(DIGEST),
            &IDS,
            campaign,
            &stand_in,
            None,
            &Text::from(JUDGE),
        )
    };
    let shape = judged_under(&bare, &parsed("[]")).expect_err("a list");
    refused_as(
        name,
        "a list beside no qualification",
        &shape,
        arranged.dir(),
    );
    let missing = judged_under(&bare, &plain(Vec::new(), &[])).expect_err("no qualification");
    refused_as(name, "no qualification", &missing, arranged.dir());
    assert_eq!(
        missing.sentence().to_string(),
        "manifest.qualification is missing"
    );
    let pacing = as_object_mut(at_mut(arranged.q_mut(), "pacing"));
    pacing.insert("ladder_permille", parsed("[50, 100]"));
    let checked = judged_under(&arranged.document, &plain(Vec::new(), &[])).expect_err("a ladder");
    refused_as(name, "a ladder the check refuses", &checked, arranged.dir());
}

#[test]
fn a_receipt_escapes_what_python_escapes() {
    let arranged = Arranged::new();
    let workload = Text::from_code_points(
        "w\u{e9}\t\"\\\u{2028}\u{1F600}"
            .chars()
            .map(u32::from)
            .chain([0xd800]),
    )
    .expect("a lone surrogate is a code point of a text");
    let mut run = bare_run(CELL.0, CELL.1, CELL.2, [0, 0, 0]);
    as_object_mut(&mut run).insert("workload", Value::String(workload));
    let receipt = receipt_of(&arranged, &plain(vec![run], &[]));
    let line = r#"  "w\u00e9\t\"\\\u2028\ud83d\ude00\ud800/idle/0": {"#;
    assert!(
        render(&receipt).lines().any(|found| found == line),
        "{}",
        render(&receipt)
    );
    agreed(
        "a_receipt_escapes_what_python_escapes",
        "receipt",
        &receipt,
        None,
    );
}

#[test]
fn the_campaigns_digest_stands_in_the_receipt() {
    let arranged = Arranged::new();
    let digest = Text::from("f".repeat(64));
    let receipt = judge(
        &arranged.document,
        &Text::from(DIGEST),
        &IDS,
        &plain(Vec::new(), &[]),
        &stand_in,
        Some(&digest),
        &Text::from(JUDGE),
    )
    .unwrap_or_else(|refusal| panic!("the judgment refused: {refusal}"));
    assert_eq!(*at(&receipt, "campaign_sha256"), Value::String(digest));
    agreed(
        "the_campaigns_digest_stands_in_the_receipt",
        "receipt",
        &receipt,
        None,
    );
}

#[test]
fn runs_out_of_schedule_order_are_judged_by_their_positions() {
    let arranged = Arranged::new();
    let mut campaign = campaign(&arranged);
    let Value::Array(runs) = at_mut(&mut campaign, "runs") else {
        panic!("the runs are a list");
    };
    runs.reverse();
    let receipt = receipt_of(&arranged, &campaign);
    let found = written(&receipt, Some(arranged.dir()));
    assert!(
        found == as_text(at(&RECORDED, "text")),
        "the reversed runs give another receipt than the runs in schedule order\n{found}"
    );
    let name = "runs_out_of_schedule_order_are_judged_by_their_positions";
    agreed(name, "receipt", &receipt, Some(arranged.dir()));
}

#[test]
fn the_campaigns_reasons_stand_in_the_order_of_the_judgments_steps() {
    let name = "the_campaigns_reasons_stand_in_the_order_of_the_judgments_steps";
    let (one, other) = identities();
    let identity = |cell: &Cell| {
        Some(if cell.0 == "large-object" {
            other.clone()
        } else {
            one.clone()
        })
    };
    let repeated_and_unsafe = |campaign: &mut Value| {
        let Value::Array(runs) = at_mut(campaign, "runs") else {
            panic!("the runs are a list");
        };
        runs.push(runs[0].clone());
        let mut safety = SAFETY.clone();
        as_object_mut(&mut safety).insert("teardown_on_failure", Value::Bool(false));
        as_object_mut(campaign).insert("safety", safety);
    };
    let blocked = |campaign: &mut Value| {
        repeated_and_unsafe(campaign);
        as_object_mut(campaign).insert("campaign", text("c2"));
    };
    let undeclared = |q: &mut Object| {
        as_object_mut(q.get_mut("protocol").expect("a protocol"))
            .insert("position_hits", Value::Null);
    };
    let receipt = inner(&Inner {
        edit_campaign: &blocked,
        edit_q: &undeclared,
        ..Inner::default()
    });
    let repeated = |campaign: &str| {
        format!(
            "run {} repeats an identity; a stopped repeat is missing, never retried",
            episode(&Arranged::new(), campaign, [0, 0, 0])
        )
    };
    assert_eq!(
        texts(at(&receipt, "reasons")),
        [
            format!(
                "the campaign id is not {CAMPAIGN}, the one campaign of this manifest and revision pair"
            ),
            repeated("c2"),
            "the campaign's dedicated tag must carry the campaign id".to_owned(),
            "no teardown on failure".to_owned(),
            "i-1 lacks the campaign tag or the ownership guard".to_owned(),
        ]
    );
    agreed(name, "a blocker, a repeat and the gaps", &receipt, None);
    let receipt = inner(&Inner {
        identity: &identity,
        edit_campaign: &repeated_and_unsafe,
        ..Inner::default()
    });
    let reasons = texts(at(&receipt, "reasons"));
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    assert_eq!(reasons[0], repeated(CAMPAIGN));
    assert!(
        reasons[1].starts_with("cells ['large-object/idle/0'"),
        "{reasons:?}"
    );
    assert_eq!(reasons[2], "no teardown on failure");
    agreed(name, "a repeat, two identities and a gap", &receipt, None);
}

type Asked = Vec<(String, String)>;

fn asked(arranged: &Arranged, campaign: &Value) -> (Value, Asked) {
    let calls = RefCell::new(Vec::new());
    let lane = |platforms: &Value,
                name: &Text,
                profile: &Value,
                receipts: &[Value],
                digest: &Text,
                revision: &Text| {
        let episode = receipts.first().map_or_else(String::new, |receipt| {
            as_text(at(at(receipt, "hardware"), "episode")).to_owned()
        });
        calls.borrow_mut().push((digest.to_string(), episode));
        stand_in(platforms, name, profile, receipts, digest, revision)
    };
    let receipt = judge(
        &arranged.document,
        &Text::from(DIGEST),
        &IDS,
        campaign,
        &lane,
        None,
        &Text::from(JUDGE),
    )
    .unwrap_or_else(|refusal| panic!("the judgment refused: {refusal}"));
    (receipt, calls.into_inner())
}

fn scheduled_ids(arranged: &Arranged) -> Vec<String> {
    positions(arranged)
        .iter()
        .map(|p| {
            episode(
                arranged,
                CAMPAIGN,
                [p.block, u64::from(p.slot), u64::from(p.repeat)],
            )
        })
        .collect()
}

fn scheduled_bare(arranged: &Arranged) -> Vec<Value> {
    positions(arranged)
        .iter()
        .map(|p| {
            bare_run(
                CELL.0,
                CELL.1,
                CELL.2,
                [p.block, u64::from(p.slot), u64::from(p.repeat)],
            )
        })
        .collect()
}

#[test]
fn the_lane_is_asked_with_the_manifests_digest_about_each_scheduled_run_in_order() {
    let arranged = Arranged::new();
    let scheduled = scheduled_ids(&arranged);
    let episodes = |calls: &Asked| -> Vec<String> {
        calls.iter().map(|(_, episode)| episode.clone()).collect()
    };
    let (receipt, calls) = asked(&arranged, &campaign(&arranged));
    assert_ne!(DIGEST, JUDGE);
    assert!(
        calls.iter().all(|(digest, _)| digest == DIGEST),
        "{calls:?}"
    );
    assert_eq!(episodes(&calls), scheduled);
    assert!(
        written(&receipt, Some(arranged.dir())) == as_text(at(&RECORDED, "text")),
        "the receipt's text is not the gate's recorded text; {RECORD}"
    );
    let (_, calls) = asked(&arranged, &campaign_with(&arranged, 200, Some(2), None));
    assert_eq!(episodes(&calls), scheduled[..3]);
    let foreign = campaign(&arranged);
    edit_receipts(&foreign, 5, &|_, section| {
        section.insert("episode", text("e-other"));
    });
    let (_, calls) = asked(&arranged, &foreign);
    let mut expected = scheduled[..5].to_vec();
    expected.push("e-other".to_owned());
    assert_eq!(episodes(&calls), expected);
    let (receipt, calls) = asked(&arranged, &plain(scheduled_bare(&arranged), &[]));
    assert_eq!(episodes(&calls), [String::new()]);
    assert!(texts(at(cell(&receipt, IDLE), "reasons"))[0].contains("is uncredited"));
    let mut off = plain(scheduled_bare(&arranged), &[]);
    run_at(&mut off, 15).insert("block", integer_value(9));
    let (receipt, calls) = asked(&arranged, &off);
    assert_eq!(calls, Asked::new());
    assert_eq!(
        texts(at(cell(&receipt, IDLE), "reasons")),
        ["the runs are not exactly the cell's schedule"]
    );
}

#[test]
fn a_scratch_path_outside_ascii_is_written_as_dir() {
    let mut receipt = Object::new();
    receipt.insert(
        "reason",
        text("receipt /scratch/\u{e9}t\u{e9}/run/a.json is unreadable"),
    );
    let found = written(
        &Value::Object(receipt),
        Some(Path::new("/scratch/\u{e9}t\u{e9}/run")),
    );
    assert!(
        found.contains(r#""receipt {dir}/a.json is unreadable""#),
        "{found}"
    );
    assert!(!found.contains("\\u00e9"), "{found}");
}

fn copied_workload(q: &mut Object, name: &str) {
    let workloads = as_object_mut(q.get_mut("workloads").expect("workloads"));
    let spec = workloads
        .get(CELL.0)
        .cloned()
        .expect("the nominal workload");
    workloads.insert(name, spec);
}

fn runs_of(campaign: &mut Value, workload: &str) {
    let ladder = numbers(at(
        at(at(&filled(), "qualification"), "pacing"),
        "ladder_permille",
    ));
    let Value::Array(runs) = at_mut(campaign, "runs") else {
        panic!("the runs are a list");
    };
    for phase in ["idle", "takeover", "scan"] {
        runs.push(bare_run(workload, phase, 0, [0, 0, 0]));
    }
    for share in ladder {
        runs.push(bare_run(workload, "publish", share, [0, 0, 0]));
    }
}

#[test]
fn an_unassigned_code_point_in_a_cells_name_stands_as_it_is_in_the_identities_reason() {
    let name = "an_unassigned_code_point_in_a_cells_name_stands_as_it_is_in_the_identities_reason";
    let unassigned = "w\u{378}";
    let (one, other) = identities();
    let receipt = inner(&Inner {
        identity: &|cell| {
            Some(if cell.0 == unassigned {
                other.clone()
            } else {
                one.clone()
            })
        },
        edit_q: &|q| copied_workload(q, unassigned),
        edit_campaign: &|campaign| runs_of(campaign, unassigned),
        ..Inner::default()
    });
    let reasons = texts(at(&receipt, "reasons"));
    let gate = texts(at(recorded(name, "receipt"), "reasons"));
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0].starts_with("cells ['w\u{378}/idle/0', "),
        "{reasons:?}"
    );
    assert!(
        gate[0].starts_with("cells ['w\\u0378/idle/0', "),
        "{gate:?}"
    );
    assert!(
        reasons[0].ends_with(" than request-weighted/idle/0"),
        "{reasons:?}"
    );
    assert_eq!(reasons[0].replace('\u{378}', "\\u0378"), gate[0]);
    agreed(name, "receipt", &receipt, None);
}

#[test]
fn each_publish_cell_reaches_the_campaign_through_the_pacing() {
    let name = "each_publish_cell_reaches_the_campaign_through_the_pacing";
    let receipt = inner(&Inner {
        verdict_of: Some(&|cell| if cell.1 == "publish" { "fail" } else { "pass" }),
        ..Inner::default()
    });
    assert_eq!(verdict_at(&receipt, "large-object/publish/25"), "fail");
    assert_eq!(as_text(at(at(&receipt, "pacing"), "verdict")), "handoff");
    assert!(as_object(&receipt).get("handoff").is_none(), "{receipt:?}");
    assert_eq!(as_text(at(&receipt, "verdict")), "handoff");
    agreed(name, "every share fails", &receipt, None);
    for workload in [CELL.0, "large-object"] {
        let held = |cell: &Cell| {
            let at_full = cell.0 == workload && cell.1 == "publish" && cell.2 == 100;
            if at_full { "inconclusive" } else { "pass" }
        };
        let receipt = inner(&Inner {
            verdict_of: Some(&held),
            ..Inner::default()
        });
        let row = format!("{workload} inconclusive at 100");
        assert_eq!(
            verdict_at(&receipt, &format!("{workload}/publish/100")),
            "inconclusive",
            "{row}"
        );
        assert_eq!(
            *at(&receipt, "pacing"),
            parsed(
                r#"{"verdict": "inconclusive", "permille": null, "reason": "no hit-gate verdict at 100 permille"}"#
            ),
            "{row}"
        );
        agreed(name, &row, &receipt, None);
    }
}

#[test]
fn the_safety_manifest_is_asked_about_the_union_of_every_cells_bound() {
    let name = "the_safety_manifest_is_asked_about_the_union_of_every_cells_bound";
    let receipt = inner(&Inner {
        bound: &|cell| match (cell.0.to_str(), cell.1.to_str(), cell.2) {
            (Some("request-weighted"), Some("takeover"), 0) => Some(parsed(r#"["vol-a"]"#)),
            (Some("large-object"), Some("scan"), 0) => Some(parsed(r#"["vol-b"]"#)),
            _ => None,
        },
        ..Inner::default()
    });
    assert_eq!(
        texts(at(&receipt, "reasons")),
        [
            "the admitted runs bind ['vol-a', 'vol-b'], which the safety manifest lists neither as \
             creates nor as standing"
        ]
    );
    agreed(name, "two cells", &receipt, None);
}

#[test]
fn each_volume_of_a_role_is_bound() {
    let arranged = Arranged::new();
    let campaign = campaign(&arranged);
    every_run(&campaign, &|role, section| {
        if role != "owner" {
            return;
        }
        let mut extra = first_case(section).clone();
        let id = format!("{}-second", as_text(extra.get("id").expect("a case id")));
        extra.insert("id", text(&id));
        extra.insert("observed", Value::Array(Vec::new()));
        of(&mut extra, "mappings").insert("volume", text("vol-2"));
        match section.get_mut("cases") {
            Some(Value::Array(cases)) => cases.push(Value::Object(extra)),
            other => panic!("a section lists its cases, not {other:?}"),
        }
    });
    let receipt = receipt_of(&arranged, &campaign);
    let idle = cell(&receipt, IDLE);
    assert_eq!(as_text(at(idle, "verdict")), "pass", "{idle:?}");
    assert_eq!(
        texts(at(idle, "bound")),
        ["i-client", "i-owner", "vol-1", "vol-2"]
    );
    assert_eq!(
        texts(at(&receipt, "reasons")),
        [
            "the admitted runs bind ['vol-2'], which the safety manifest lists neither as creates nor as standing"
        ]
    );
    agreed(
        "each_volume_of_a_role_is_bound",
        "receipt",
        &receipt,
        Some(arranged.dir()),
    );
}

#[test]
fn identities_that_differ_in_key_order_alone_are_one_identity() {
    let (one, _) = identities();
    let reordered = parsed(
        r#"{"owner": {"instance": "i-owner", "volumes": ["vol-1"]}, "toolchain": {"rustc": "1"}}"#,
    );
    assert_ne!(json::line(&one), json::line(&reordered));
    let receipt = inner(&Inner {
        identity: &|cell| {
            Some(if cell.0 == "large-object" {
                reordered.clone()
            } else {
                one.clone()
            })
        },
        ..Inner::default()
    });
    assert_eq!(texts(at(&receipt, "reasons")), Vec::<String>::new());
    let name = "identities_that_differ_in_key_order_alone_are_one_identity";
    agreed(name, "inner", &receipt, None);
}

#[test]
fn a_runs_receipts_in_another_order_give_the_same_receipt() {
    let arranged = Arranged::new();
    let mut campaign = campaign(&arranged);
    match run_at(&mut campaign, 5).get_mut("receipts") {
        Some(Value::Array(receipts)) => receipts.reverse(),
        other => panic!("a run lists its receipts, not {other:?}"),
    }
    let receipt = receipt_of(&arranged, &campaign);
    assert_eq!(verdict_at(&receipt, IDLE), "pass");
    assert!(
        written(&receipt, Some(arranged.dir())) == as_text(at(&RECORDED, "text")),
        "the reordered receipts give another receipt than the recorded one; {RECORD}"
    );
    let name = "a_runs_receipts_in_another_order_give_the_same_receipt";
    agreed(name, "receipt", &receipt, Some(arranged.dir()));
}

#[test]
fn a_cells_name_that_holds_a_slash_is_written_once_with_the_later_result() {
    let receipt = inner(&Inner {
        edit_q: &|q| copied_workload(q, "a/b"),
        edit_campaign: &|campaign| {
            let Value::Array(runs) = at_mut(campaign, "runs") else {
                panic!("the runs are a list");
            };
            runs.push(bare_run("a", "b/idle", 0, [0, 0, 0]));
        },
        ..Inner::default()
    });
    let keys = as_object(at(&receipt, "cells"))
        .iter()
        .filter(|(key, _)| key.to_str() == Some("a/b/idle/0"))
        .count();
    assert_eq!(keys, 1);
    assert_eq!(
        texts(at(cell(&receipt, "a/b/idle/0"), "reasons")),
        ["the cell is outside the manifest"]
    );
    assert_eq!(
        texts(at(cell(&receipt, "a/b/takeover/0"), "reasons")),
        ["no runs of the declared cell"]
    );
    let name = "a_cells_name_that_holds_a_slash_is_written_once_with_the_later_result";
    agreed(name, "receipt", &receipt, None);
}

fn dependencies(campaign: &Value, index: usize, list: &'static str) {
    edit_receipts(campaign, index, &|_, section| {
        section.insert("dependencies", parsed(list));
    });
}

fn revisions_at(arranged: &Arranged) -> (usize, Vec<usize>) {
    let positions = positions(arranged);
    let main = positions
        .iter()
        .position(|p| p.null || p.arm == crate::hit_gate::Arm::A)
        .expect("a run of main");
    let candidates = positions
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.null && p.arm == crate::hit_gate::Arm::B)
        .map(|(index, _)| index)
        .collect();
    (main, candidates)
}

fn other_host(campaign: &Value) {
    edit_receipts(campaign, 5, &|role, section| {
        if role == "owner" {
            section.insert("host", parsed(r#"{"instance": "i-other"}"#));
        }
    });
}

#[test]
fn the_checks_across_a_cells_runs_stand_in_their_order() {
    let name = "the_checks_across_a_cells_runs_stand_in_their_order";
    let main_differs = format!("Refusal: the runs of revision {MAIN} built different dependencies");
    let candidate_differs =
        format!("Refusal: the runs of revision {CANDIDATE} built different dependencies");
    let reuse = |arranged: &Arranged, index: usize, previous: Value| {
        (index == 3).then(|| arranged.samples_text(200, previous, Some(&rows(200, 0)), &[]))
    };
    let plan = |arranged: &Arranged, index: usize, previous: Value| {
        let shift = u64::try_from(index).expect("an index fits a u64");
        let header = [("slots", integer_value(3))];
        (index == 4).then(|| arranged.samples_text(200, previous, Some(&rows(200, shift)), &header))
    };
    let rows_of: Vec<(&str, Option<Replace<'_>>, Edit, String)> = vec![
        (
            "the lines before the identity",
            Some(&reuse),
            Box::new(|campaign: &mut Value| other_host(campaign)),
            "Refusal: two runs hold the same sample lines".to_owned(),
        ),
        (
            "the identity before the dependencies",
            None,
            Box::new(|campaign: &mut Value| {
                other_host(campaign);
                dependencies(campaign, 5, r#"["e"]"#);
            }),
            "Refusal: the runs differ in host, volume, PCI functions, ENI address or toolchain"
                .to_owned(),
        ),
        (
            "main before the candidate",
            None,
            Box::new(|campaign: &mut Value| {
                let (main, candidates) = revisions_at(&Arranged::new());
                dependencies(campaign, main, r#"["e"]"#);
                dependencies(campaign, candidates[0], r#"["e"]"#);
            }),
            main_differs.clone(),
        ),
        (
            "the dependencies before the plan",
            Some(&plan),
            Box::new(|campaign: &mut Value| {
                let (main, _) = revisions_at(&Arranged::new());
                dependencies(campaign, main, r#"["e"]"#);
            }),
            main_differs,
        ),
        (
            "a candidate run alone",
            None,
            Box::new(|campaign: &mut Value| {
                let (_, candidates) = revisions_at(&Arranged::new());
                dependencies(campaign, candidates[0], r#"["e"]"#);
            }),
            candidate_differs,
        ),
    ];
    for (row, replaced, tamper, reason) in rows_of {
        let arranged = Arranged::new();
        let mut campaign = campaign_with(&arranged, 200, None, replaced);
        tamper(&mut campaign);
        let receipt = receipt_of(&arranged, &campaign);
        assert_eq!(
            texts(at(cell(&receipt, IDLE), "reasons")),
            [reason],
            "{row}"
        );
        agreed(name, row, &receipt, Some(arranged.dir()));
    }
}

#[test]
fn a_dependency_list_is_digested_in_the_order_the_receipt_gives() {
    let name = "a_dependency_list_is_digested_in_the_order_the_receipt_gives";
    let arranged = Arranged::new();
    let campaign = campaign(&arranged);
    let (_, candidates) = revisions_at(&arranged);
    for &index in &candidates {
        dependencies(&campaign, index, r#"["e", "d"]"#);
    }
    let receipt = receipt_of(&arranged, &campaign);
    let idle = cell(&receipt, IDLE);
    assert_eq!(as_text(at(idle, "verdict")), "pass", "{idle:?}");
    assert_eq!(
        as_text(at(at(at(idle, "identity"), "dependencies"), "candidate")),
        python::hexdigest(br#"["e", "d"]"#)
    );
    agreed(name, "unsorted", &receipt, Some(arranged.dir()));
    dependencies(&campaign, candidates[0], r#"["d", "e"]"#);
    let receipt = receipt_of(&arranged, &campaign);
    assert_eq!(
        texts(at(cell(&receipt, IDLE), "reasons")),
        [format!(
            "Refusal: the runs of revision {CANDIDATE} built different dependencies"
        )]
    );
    agreed(
        name,
        "one run in another order",
        &receipt,
        Some(arranged.dir()),
    );
}

fn repeated_twice(arranged: &mut Arranged) {
    let protocol = as_object_mut(at_mut(arranged.q_mut(), "protocol"));
    protocol.insert("repeats", integer_value(2));
}

#[test]
fn two_repeats_of_each_position_are_the_cells_schedule() {
    let name = "two_repeats_of_each_position_are_the_cells_schedule";
    let mut arranged = Arranged::new();
    repeated_twice(&mut arranged);
    let scheduled = scheduled_bare(&arranged);
    assert_eq!(scheduled.len(), 32);
    let receipt = receipt_of(&arranged, &plain(scheduled.clone(), &[]));
    assert_eq!(
        texts(at(cell(&receipt, IDLE), "reasons")),
        [format!(
            "Refusal: run {CAMPAIGN}-request-weighted-idle-x0-b0-s0-r0 is uncredited: receipts name []"
        )]
    );
    agreed(name, "every position", &receipt, None);
    let mut moved = plain(scheduled, &[]);
    let Value::Array(runs) = at(&moved, "runs") else {
        panic!("the runs are a list");
    };
    let place = |run: &Value| (at(run, "block").clone(), at(run, "slot").clone());
    let partner = (1..runs.len())
        .find(|&index| place(&runs[index]) == place(&runs[0]))
        .expect("the second repeat of the first position");
    let repeat = at(&runs[partner], "repeat").clone();
    run_at(&mut moved, 0).insert("repeat", repeat);
    let receipt = receipt_of(&arranged, &moved);
    assert_eq!(
        texts(at(cell(&receipt, IDLE), "reasons")),
        ["the runs are not exactly the cell's schedule"]
    );
    agreed(name, "a run on its neighbour's repeat", &receipt, None);
    let far = bare_run(CELL.0, "publish", 50, [12, 3, 7]);
    let receipt = receipt_of(&Arranged::new(), &plain(vec![far.clone(), far], &[]));
    assert_eq!(
        texts(at(&receipt, "reasons")),
        [format!(
            "run {CAMPAIGN}-request-weighted-publish-x50-b12-s3-r7 repeats an identity; a stopped \
             repeat is missing, never retried"
        )]
    );
    agreed(
        name,
        "a repeated id of distinct coordinates",
        &receipt,
        None,
    );
}

#[test]
fn faults_the_public_judge_reaches() {
    let name = "faults_the_public_judge_reaches";
    let mut arranged = Arranged::new();
    let surrogate = Text::from_code_points([0xd800, u32::from('w')])
        .expect("a lone surrogate is a code point of a text");
    let workloads = as_object_mut(at_mut(arranged.q_mut(), "workloads"));
    let spec = workloads
        .get(CELL.0)
        .cloned()
        .expect("the nominal workload");
    workloads.insert(surrogate.clone(), spec);
    let mut run = bare_run(CELL.0, CELL.1, CELL.2, [0, 0, 0]);
    as_object_mut(&mut run).insert("workload", Value::String(surrogate));
    let refusal = judged_by(&arranged, &plain(vec![run], &[])).expect_err("a surrogate key");
    assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
    assert_eq!(
        refusal.sentence().to_string(),
        "the schedule's key of a cell holds a lone surrogate, which has no UTF-8 form"
    );
    let row = "a workload with a lone surrogate";
    assert_eq!(
        as_text(at(recorded(name, row), "raises")),
        "UnicodeEncodeError"
    );
    let arranged = Arranged::new();
    let refusal = judge(
        &parsed(r#"["a manifest"]"#),
        &Text::from(DIGEST),
        &IDS,
        &plain(Vec::new(), &[]),
        &stand_in,
        None,
        &Text::from(JUDGE),
    )
    .expect_err("a manifest that is a list");
    assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
    assert_eq!(
        refusal.sentence().to_string(),
        "the manifest is no object: list"
    );
    let row = "a manifest that is a list";
    assert_eq!(as_text(at(recorded(name, row), "raises")), "TypeError");
    toolchain_role(&arranged);
}

fn toolchain_role(arranged: &Arranged) {
    let campaign = campaign(arranged);
    every_run(&campaign, &|_, section| {
        section.insert("toolchain", parsed(r#"{"instance": 7, "volumes": []}"#));
    });
    let mut document = arranged.document.clone();
    let interface = as_object_mut(at_mut(at_mut(&mut document, "qualification"), "interface"));
    let mut roles = Object::new();
    roles.insert("toolchain", Value::Array(Vec::new()));
    for (role, cases) in as_object(interface.get("roles").expect("roles")).iter() {
        roles.insert(role.clone(), cases.clone());
    }
    interface.insert("roles", Value::Object(roles));
    let digest = Text::from(DIGEST);
    let cells = |cell: &Cell, runs: &[Placed<'_>], pair: &Revisions<'_>| {
        judge_runs(&stand_in, &document, &digest, cell, runs, pair)
    };
    let shaped = shaped(&campaign).unwrap_or_else(|refusal| panic!("a shaped campaign: {refusal}"));
    let receipt = judged(
        &document,
        &digest,
        &shaped,
        Vec::new(),
        &cells,
        None,
        &Text::from(JUDGE),
    )
    .unwrap_or_else(|refusal| panic!("the judgment refused: {refusal}"));
    let idle = cell(&receipt, IDLE);
    assert_eq!(
        texts(at(idle, "reasons")),
        [
            "the identity entry of the role at place 0 of qualification.interface.roles holds \
             hardware that is no text: 7"
        ]
    );
    assert_eq!(texts(at(idle, "bound")), Vec::<String>::new());
    let name = "faults_the_public_judge_reaches";
    let row = "a role named toolchain";
    assert_eq!(as_text(at(recorded(name, row), "raises")), "TypeError");
}
