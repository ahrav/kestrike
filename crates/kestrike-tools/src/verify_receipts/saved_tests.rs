//! Each case writes a lane's receipt into a scratch evidence directory and reads the file.

use std::fs;
use std::os::unix::fs::symlink;

use super::{open_evidence, receipt_report, save_receipt};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::verify_receipts::domains::BARRIERS;
use crate::verify_receipts::receipt::{COMMITTED, LaneRun, ci_of};
use crate::verify_receipts::shared::{Crash, read_json, same_json};

const INVENTORY: &str = r#"{"qualified": {"fuzz": {"rows": []}}}"#;

fn no_gap(_: &[Text]) -> Result<Vec<Text>, Crash> {
    Ok(Vec::new())
}

#[test]
fn the_written_file_is_the_derived_receipt_and_replaces_a_saved_one() {
    let scratch = Scratch::new("saved");
    for name in COMMITTED {
        let path = scratch.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "committed\n").unwrap();
    }
    let evidence = scratch.0.join("lanes/evidence");
    open_evidence(&evidence, false).unwrap();
    assert!(!evidence.exists());
    open_evidence(&evidence, true).unwrap();
    fs::write(
        evidence.join("receipt.json"),
        r#"{"completion": "completed"}"#,
    )
    .unwrap();
    fs::write(evidence.join("failure.txt"), "the build failed\n").unwrap();
    let inventory = json::parse(INVENTORY).unwrap();
    let (job, revision, ci) = (Text::from("campaigns"), Text::from("r1"), ci_of(|_| None));
    let lane = LaneRun {
        top: &scratch.0,
        inventory: &inventory,
        job: &job,
        module: None,
        revision: &revision,
        ci: &ci,
    };
    let (receipt, scanned) = save_receipt(&lane, &evidence, &no_gap).unwrap();
    assert!(scanned.is_empty());
    let written = fs::read_to_string(evidence.join("receipt.json")).unwrap();
    assert!(written.starts_with("{\n  \"assumptions\": ["), "{written}");
    assert!(written.ends_with("\n}\n"));
    let read = read_json(&evidence.join("receipt.json")).unwrap();
    assert!(same_json(&read, &receipt));
    let extra = receipt_report(&evidence, &receipt).unwrap();
    let wanted = format!(
        r#"{{"receipt": "{}/receipt.json", "completion": "tool failure"}}"#,
        evidence.display()
    );
    assert_eq!(json::line(&Value::Object(extra)), wanted);
    // A receipt.json that is no regular file is left as it is, and the receipt is unwritten.
    fs::remove_file(evidence.join("receipt.json")).unwrap();
    fs::create_dir(evidence.join("receipt.json")).unwrap();
    let fault = save_receipt(&lane, &evidence, &no_gap)
        .unwrap_err()
        .to_string();
    assert!(fault.starts_with("Refusal: --output "), "{fault}");
    assert!(evidence.join("receipt.json").is_dir());
}

#[test]
fn an_evidence_tree_with_a_link_and_a_file_at_the_directorys_name_are_faults() {
    let scratch = Scratch::new("saved");
    let evidence = scratch.0.join("evidence");
    open_evidence(&evidence, true).unwrap();
    fs::write(evidence.join("run.txt"), "a run\n").unwrap();
    open_evidence(&evidence, true).unwrap();
    symlink(evidence.join("run.txt"), evidence.join("linked")).unwrap();
    let fault = open_evidence(&evidence, true).unwrap_err().to_string();
    let wanted = format!(
        "Refusal: lane evidence '{}' holds 'linked', a symbolic link or special file",
        evidence.display()
    );
    assert_eq!(fault, wanted);
    let file = scratch.0.join("a-file");
    fs::write(&file, "no directory").unwrap();
    let fault = open_evidence(&file, true).unwrap_err().to_string();
    assert!(
        fault.starts_with("FileExistsError: [Errno 17] File exists: "),
        "{fault}"
    );
    let fault = open_evidence(&file, false).unwrap_err().to_string();
    assert!(
        fault.ends_with("is a symbolic link or no directory"),
        "{fault}"
    );
}

#[test]
fn a_barrier_receipt_of_no_shape_is_a_crash_and_leaves_no_file() {
    let scratch = Scratch::new("saved");
    let declaration = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(BARRIERS);
    fs::create_dir_all(scratch.0.join(BARRIERS).parent().unwrap()).unwrap();
    fs::copy(declaration, scratch.0.join(BARRIERS)).unwrap();
    let evidence = scratch.0.join("evidence");
    open_evidence(&evidence, true).unwrap();
    let report = r#"{"credited": false, "identity": {"revision": 3}}"#;
    fs::write(evidence.join("report.json"), report).unwrap();
    let inventory = json::parse(INVENTORY).unwrap();
    let (job, revision, ci) = (Text::from("barriers"), Text::from("r1"), ci_of(|_| None));
    let lane = LaneRun {
        top: &scratch.0,
        inventory: &inventory,
        job: &job,
        module: None,
        revision: &revision,
        ci: &ci,
    };
    let fault = save_receipt(&lane, &evidence, &no_gap).unwrap_err();
    assert_eq!(
        fault.to_string(),
        "Crash: the receipt derived from the barrier lane's evidence: the receipt's revision is int, not str or NoneType"
    );
    assert!(!evidence.join("receipt.json").exists());
    // A scan with a text revision writes the derived receipt and returns the scan's refusals.
    let report = report.replace("3", r#""r1""#);
    fs::write(evidence.join("report.json"), report).unwrap();
    let (receipt, scanned) = save_receipt(&lane, &evidence, &no_gap).unwrap();
    assert_eq!(scanned[0].code, "raw-failed");
    let read = read_json(&evidence.join("receipt.json")).unwrap();
    assert!(same_json(&read, &receipt));
}
