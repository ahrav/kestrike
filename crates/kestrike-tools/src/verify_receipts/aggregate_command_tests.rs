//! The cases run the command over planted lane artifacts with the checkout this crate stands
//! in, whose root is two directories above `CARGO_MANIFEST_DIR`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::commanded;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::verify_receipts::admit::Checkout;
use crate::verify_receipts::aggregate::Children;
use crate::verify_receipts::domains::lane_domains;
use crate::verify_receipts::ingest::Reading;
use crate::verify_receipts::shapes::Expected;
use crate::verify_receipts::shared::Crash;
use crate::verify_receipts::starts::Limit;

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Children that hand on each artifact's `receipt.json` unjudged and judge every lane with no
/// refusal.
struct Honest;

impl Children for Honest {
    fn elapsed(&mut self) -> Duration {
        Duration::ZERO
    }

    fn read(&mut self, evidence: &Path, _: Reading, _: Limit) -> Result<Value, Crash> {
        let receipt = fs::read_to_string(evidence.join("receipt.json")).unwrap();
        Ok(json::parse(&format!(r#"{{"receipt": {receipt}, "refusals": null}}"#)).unwrap())
    }

    fn judge(&mut self, _: &Object, _: &Path, _: Limit) -> Result<Value, Crash> {
        Ok(Value::Array(Vec::new()))
    }
}

/// `plant_run` plants a complete receipt of attempt `attempt` for each lane the `pull_request`
/// event selects, each in an artifact named for its lane, run 77 and the attempt.
fn plant_run(lanes: &Path, attempt: &str) {
    let top = checkout();
    let committed = Checkout::read(&top).unwrap();
    let domains = lane_domains(
        "pull_request",
        &top,
        &committed.qualified,
        &committed.inventory,
    )
    .unwrap();
    for ((job, module), domain) in domains {
        assert!(module.is_none());
        let names: Vec<Value> = match &domain.names {
            Some(names) => names.iter().cloned().map(Value::String).collect(),
            None => vec![Value::String("a::case".into())],
        };
        let count = domain
            .count
            .map_or(names.len().to_string(), |count| count.to_string());
        let receipt = format!(
            r#"{{"job": "{job}", "module": null, "revision": "r1", "completion": "completed",
                "ci": {{"GITHUB_RUN_ID": "77", "GITHUB_RUN_ATTEMPT": "{attempt}"}},
                "executed": {}, "executions": {count}}}"#,
            json::line(&Value::Array(names))
        );
        let artifact = lanes.join(format!("evidence-{job}-77-{attempt}"));
        fs::create_dir_all(&artifact).unwrap();
        fs::write(artifact.join("receipt.json"), receipt).unwrap();
    }
}

fn run(lanes: &Path, summary: Option<&OsStr>) -> (u8, Value, String) {
    let [revision, run, attempt] = ["r1", "77", "2"].map(|text| Value::String(text.into()));
    let expected = Expected {
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let output = commanded(
        &checkout(),
        lanes,
        "pull_request",
        expected,
        summary,
        &mut Honest,
    );
    let document = json::parse(output.stdout.trim_end_matches('\n')).unwrap();
    assert!(output.stdout.ends_with('\n'));
    (output.code, document, output.stderr)
}

fn member<'a>(document: &'a Value, name: &str) -> &'a Value {
    match document {
        Value::Object(members) => members.get(name).unwrap(),
        _ => panic!("no object"),
    }
}

#[test]
fn a_complete_run_is_credited_and_its_lines_go_to_the_summary_and_standard_error() {
    let scratch = Scratch::new("aggregate-command");
    let lanes = scratch.0.join("lanes");
    plant_run(&lanes, "2");
    let summary = scratch.0.join("summary.md");
    fs::write(&summary, "an earlier step\n").unwrap();
    let (code, document, stderr) = run(&lanes, Some(summary.as_os_str()));
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(json::line(member(&document, "command")), r#""aggregate""#);
    assert_eq!(json::line(member(&document, "credited")), "true");
    assert_eq!(json::line(member(&document, "refusals")), "[]");
    assert_eq!(json::line(member(&document, "event")), r#""pull_request""#);
    assert!(
        stderr.starts_with("### Rust gate evidence: complete (pull_request)\n- "),
        "{stderr}"
    );
    assert!(stderr.contains("- rc11: "));
    assert_eq!(
        fs::read_to_string(&summary).unwrap(),
        format!("an earlier step\n{stderr}")
    );
    // One lane fewer is a refusal: the lines stand ahead of the refusal's line, and the
    // summary holds the lines alone.
    fs::remove_dir_all(lanes.join("evidence-rc11-77-2")).unwrap();
    fs::remove_file(&summary).unwrap();
    let (code, document, stderr) = run(&lanes, Some(summary.as_os_str()));
    assert_eq!(code, 1);
    assert_eq!(json::line(member(&document, "code")), "1");
    let reason = "no receipt: the lane did not run (an unavailable runner, a skipped prerequisite or a missing artifact)";
    assert_eq!(
        json::line(member(&document, "refusals")),
        format!(r#"[{{"code": "incomplete", "reason": "{reason}", "record": "rc11"}}]"#)
    );
    let written = fs::read_to_string(&summary).unwrap();
    assert!(written.starts_with("### Rust gate evidence: incomplete (pull_request)\n"));
    assert_eq!(
        stderr,
        format!("{written}verify-receipts: incomplete: {reason}\n")
    );
}

#[test]
fn a_summary_that_cannot_be_written_is_a_crash_with_no_report() {
    let scratch = Scratch::new("aggregate-command");
    let lanes = scratch.0.join("lanes");
    plant_run(&lanes, "2");
    let (code, document, stderr) = run(&lanes, Some(scratch.0.as_os_str()));
    assert_eq!((code, stderr.as_str()), (2, ""));
    assert_eq!(json::line(member(&document, "refusals")), "[]");
    assert_eq!(json::line(member(&document, "credited")), "false");
    let crash = json::line(member(&document, "crash"));
    assert!(
        crash.starts_with(r#""IsADirectoryError: [Errno 21] Is a directory: "#),
        "{crash}"
    );
    // An unset or empty variable names no summary, and the run is reported.
    for summary in [None, Some(OsStr::new(""))] {
        let (code, _, stderr) = run(&lanes, summary);
        assert_eq!(code, 0);
        assert!(stderr.starts_with("### Rust gate evidence: complete "));
    }
}

#[test]
fn an_artifact_s_name_that_is_no_utf_8_is_written_with_its_byte_escaped() {
    let scratch = Scratch::new("aggregate-command");
    let lanes = scratch.0.join("lanes");
    plant_run(&lanes, "1");
    let named = OsString::from_vec(b"evidence-rc11\xff-77-1".to_vec());
    fs::rename(lanes.join("evidence-rc11-77-1"), lanes.join(&named)).unwrap();
    let summary = scratch.0.join("summary.md");
    let (code, document, stderr) = run(&lanes, Some(summary.as_os_str()));
    assert_eq!(code, 1);
    let line = "- `evidence-rc11\\udcff-77-1`: attempt 1, kept and not read\n";
    assert!(stderr.contains(line), "{stderr}");
    assert!(fs::read_to_string(&summary).unwrap().contains(line));
    let others = json::line(member(&document, "other_attempts"));
    assert!(
        others.contains(r#"{"attempt": "1", "lane": "evidence-rc11\udcff-77-1"}"#),
        "{others}"
    );
}

/// `copied_top` makes a scratch checkout of the inventory, registry and catalog this crate's
/// checkout commits, the inventory with its member `baseline` removed where `unbased`.
fn copied_top(scratch: &Scratch, unbased: bool) -> PathBuf {
    let top = scratch.0.join(if unbased { "unbased" } else { "based" });
    for path in [
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
    ] {
        let target = top.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        let mut text = fs::read_to_string(checkout().join(path)).unwrap();
        if unbased && path == "scripts/test-inventory.json" {
            let Ok(Value::Object(mut inventory)) = json::parse(&text) else {
                panic!("the inventory is an object");
            };
            assert!(inventory.remove("baseline").is_some());
            text = json::line(&Value::Object(inventory));
        }
        fs::write(target, text).unwrap();
    }
    top
}

/// A selector refusal of the checkout's inventory ends the command with exit 1, nothing on
/// standard output and the refusal's line on standard error. The control arm runs the same
/// copies with the inventory's baseline kept, which the selector reads past to a document on
/// standard output.
#[test]
fn a_refused_inventory_ends_the_command_with_exit_1_and_the_refusal_on_standard_error() {
    let scratch = Scratch::new("aggregate-command");
    let lanes = scratch.0.join("lanes");
    fs::create_dir_all(&lanes).unwrap();
    let [revision, run, attempt] = ["r1", "77", "2"].map(|text| Value::String(text.into()));
    let expected = Expected {
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let ran = |top: &Path| commanded(top, &lanes, "pull_request", expected, None, &mut Honest);
    let refused = ran(&copied_top(&scratch, true));
    assert_eq!((refused.code, refused.stdout.as_str()), (1, ""));
    assert!(
        refused.stderr.starts_with("select_tests.Refusal: ") && refused.stderr.ends_with('\n'),
        "{}",
        refused.stderr
    );
    assert_eq!(refused.stderr.lines().count(), 1, "{}", refused.stderr);
    let control = ran(&copied_top(&scratch, false));
    assert!(!control.stdout.is_empty(), "{}", control.stderr);
    assert!(
        !control.stderr.starts_with("select_tests."),
        "{}",
        control.stderr
    );
}
