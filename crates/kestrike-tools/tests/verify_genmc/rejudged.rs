//! These cases check the `reason` the verifier's `aggregate` gives the `genmc pr` lane, judged again
//! from a downloaded copy of its evidence.

use std::fs;

use kestrike_tools::json::{self, Value};

use super::{Host, aggregated, download, profile, put, read_json, sha256, with};
use crate::genmc_declaration::{Scratch, member, string, text};

const LANE: &str = "genmc pr";
const EVENT: &str = "workflow_dispatch";

fn unbound(reason: &Value) -> bool {
    matches!(reason, Value::String(_)) && string(reason).contains("unbound-input")
}

/// The lane's reason is null with the toolchain and the evidence directory removed, and names
/// `unbound-input` once the first case's exit file reads `7`.
#[test]
fn a_genmc_lane_is_judged_again_without_its_toolchain_or_its_evidence_path() {
    let scratch = Scratch::new("verify-toolchain");
    let (host, lanes) = (
        Host::new(scratch.path().join("host")),
        scratch.path().join("lanes"),
    );
    let path = download(&host.judged("pr", &[]), &lanes, "genmc");
    for directory in ["genmc-bin", "genmc-lib", "genmc-std", "rust", "genmc"] {
        fs::remove_dir_all(host.dir.join(directory)).expect("the fixture's directory is removed");
    }
    assert_eq!(aggregated(&lanes, EVENT, LANE), Value::Null);
    let name = &profile("pr")[0];
    put(&path.join(format!("genmc-{name}.exit")), "7\n");
    let reason = aggregated(&lanes, EVENT, LANE);
    assert!(unbound(&reason), "{reason:?}");
}

/// Refreshing the exit file's digest makes that input pass the receipt's digest check. The
/// `--read-only` credit reports two `unbound-input` mismatches: `report.json` differs from the
/// derived report, and the imported receipt differs from the derived receipt.
#[test]
fn a_crediting_receipt_whose_digests_match_refusing_raw_evidence_is_refused_by_the_judgment() {
    let scratch = Scratch::new("verify-raw");
    let (host, lanes) = (
        Host::new(scratch.path().join("host")),
        scratch.path().join("lanes"),
    );
    let path = download(&host.judged("pr", &[]), &lanes, "genmc");
    assert_eq!(aggregated(&lanes, EVENT, LANE), Value::Null);
    let receipt = read_json(&path.join("receipt.json"));
    let mut exits: Vec<String> = fs::read_dir(&path)
        .expect("the evidence lists")
        .map(|entry| {
            entry
                .expect("the evidence lists")
                .file_name()
                .into_string()
                .expect("a name of UTF-8")
        })
        .filter(|name| name.starts_with("genmc-") && name.ends_with(".exit"))
        .collect();
    exits.sort_unstable();
    let changed = path.join(&exits[0]);
    put(&changed, "7\n");
    let inputs = with(
        member(&receipt, "inputs"),
        &exits[0],
        text(&sha256(&changed)),
    );
    put(
        &path.join("receipt.json"),
        &json::line(&with(&receipt, "inputs", inputs)),
    );
    let reason = aggregated(&lanes, EVENT, LANE);
    assert!(unbound(&reason), "{reason:?}");
    let verdict = host.credit_in(&path, "pr", "receipt.json", true);
    assert_eq!(verdict.code, 1, "{}", verdict.text);
    let reasons = verdict.reasons(Some("unbound-input"));
    assert!(
        reasons.contains(&"report.json differs from the report derived from the evidence"),
        "{reasons:?}"
    );
    assert!(
        reasons
            .contains(&"the imported receipt differs from the receipt derived from the evidence"),
        "{reasons:?}"
    );
    let all = verdict.reasons(None);
    assert!(
        !all.iter()
            .any(|reason| reason.contains("changed since the receipt")),
        "{all:?}"
    );
}
