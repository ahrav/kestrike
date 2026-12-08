//! Each case plants one lane artifact in a scratch directory and reads the document `ingest`
//! returns for it.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::ingest;
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::verify_receipts::domains::BARRIERS;
use crate::verify_receipts::shared::Crash;

const SAVED: &str =
    r#"{"job": "campaigns", "module": null, "executed": ["a::one"], "executions": 1}"#;

/// A scratch checkout with the committed barrier declaration, and one artifact below it.
fn planted(artifact: &str, files: &[(&str, &str)]) -> (Scratch, PathBuf) {
    let scratch = Scratch::new("ingest");
    let declaration = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(BARRIERS);
    fs::create_dir_all(scratch.0.join(BARRIERS).parent().unwrap()).unwrap();
    fs::copy(declaration, scratch.0.join(BARRIERS)).unwrap();
    let evidence = scratch.0.join(artifact);
    fs::create_dir(&evidence).unwrap();
    for (name, text) in files {
        fs::write(evidence.join(name), text).unwrap();
    }
    (scratch, evidence)
}

fn document(top: &Path, evidence: &Path) -> Result<String, String> {
    let callers = |_: &[Text]| -> Result<Vec<Text>, Crash> { Ok(Vec::new()) };
    ingest(top, evidence, &Text::from("r1"), &callers)
        .map(|document| json::line(&document))
        .map_err(|fault| fault.to_string())
}

#[test]
fn a_saved_receipt_is_handed_on_unjudged_and_an_artifact_without_one_is_unread() {
    let (scratch, evidence) = planted("evidence-campaigns-77-2", &[("receipt.json", SAVED)]);
    let wanted = format!(r#"{{"receipt": {SAVED}, "refusals": null}}"#);
    assert_eq!(document(&scratch.0, &evidence).unwrap(), wanted);
    for held in [None, Some("null")] {
        fs::remove_file(evidence.join("receipt.json")).unwrap_or_default();
        if let Some(held) = held {
            fs::write(evidence.join("receipt.json"), held).unwrap();
        }
        assert_eq!(
            document(&scratch.0, &evidence).unwrap(),
            r#"{"unread": true}"#
        );
    }
    // A receipt.json that is a directory is no receipt of the lane.
    fs::remove_file(evidence.join("receipt.json")).unwrap();
    fs::create_dir(evidence.join("receipt.json")).unwrap();
    assert_eq!(
        document(&scratch.0, &evidence).unwrap(),
        r#"{"unread": true}"#
    );
}

#[test]
fn an_unsafe_tree_and_a_receipt_of_no_shape_leave_the_artifact_unread_with_the_reason() {
    let (scratch, evidence) = planted("evidence-campaigns-77-2", &[("receipt.json", SAVED)]);
    symlink(evidence.join("receipt.json"), evidence.join("linked")).unwrap();
    assert_eq!(
        document(&scratch.0, &evidence).unwrap(),
        r#"{"refused": "lane evidence 'evidence-campaigns-77-2' holds 'linked', a symbolic link or special file"}"#
    );
    fs::remove_file(evidence.join("linked")).unwrap();
    for (saved, reason) in [
        ("[]", "receipt.json holds list, no JSON object"),
        (r#"{"job": ""}"#, "the receipt names no job"),
        (
            r#"{"job": "campaigns", "executions": true}"#,
            "the receipt's executions is bool, not int",
        ),
        (
            r#"{"job": "campaigns", "executed": [1]}"#,
            "the receipt's executed names hold a value that is no string",
        ),
    ] {
        fs::write(evidence.join("receipt.json"), saved).unwrap();
        let wanted = format!(r#"{{"refused": "{reason}"}}"#);
        assert_eq!(document(&scratch.0, &evidence).unwrap(), wanted, "{saved}");
    }
    fs::write(evidence.join("receipt.json"), "{").unwrap();
    let fault = document(&scratch.0, &evidence).unwrap_err();
    assert!(fault.starts_with("Crash: unreadable "), "{fault}");
}

#[test]
fn a_barrier_artifact_is_judged_from_its_scan_and_never_from_its_saved_receipt() {
    let saved = r#"{"job": "barriers", "module": null, "completion": "completed", "executed": ["fill-run"], "executions": 1}"#;
    // With no report.json the saved receipt stands under one refusal, whichever of the name
    // and the receipt's job marks the artifact as the barrier lane's.
    let refused = r#""refusals": [{"code": "unbound-input", "record": null, "reason": "the barrier lane's artifact holds no report.json to judge its scan from"}]}"#;
    for (artifact, receipt) in [
        ("evidence-barriers-77-2", SAVED),
        ("evidence-other-77-2", saved),
    ] {
        let (scratch, evidence) = planted(artifact, &[("receipt.json", receipt)]);
        let wanted = format!(r#"{{"receipt": {receipt}, {refused}"#);
        assert_eq!(document(&scratch.0, &evidence).unwrap(), wanted);
    }
    // With a report.json the receipt is the derived one: the saved receipt's claims stay out,
    // and a saved receipt that differs, or holds null, is one more refusal.
    let report =
        r#"{"credited": false, "reason": "the scan refused", "identity": {"revision": "r1"}}"#;
    let codes = |receipt: Option<&str>| {
        let mut files = vec![("report.json", report)];
        files.extend(receipt.map(|receipt| ("receipt.json", receipt)));
        let (scratch, evidence) = planted("evidence-barriers-77-2", &files);
        let Value::Object(document) =
            json::parse(&document(&scratch.0, &evidence).unwrap()).unwrap()
        else {
            panic!("no document");
        };
        let receipt = json::line(document.get("receipt").unwrap());
        assert!(
            receipt.contains(r#""completion": "tool failure""#)
                && receipt.contains(r#""executions": 0"#)
        );
        let Some(Value::Array(refusals)) = document.get("refusals") else {
            panic!("no refusals");
        };
        let reasons: Vec<String> = refusals.iter().map(json::line).collect();
        reasons
            .iter()
            .map(|row| row.split('"').nth(3).unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let scanned = ["raw-failed", "identity", "identity"];
    assert_eq!(codes(None), scanned);
    assert_eq!(
        codes(Some(saved)),
        [&scanned[..], &["unbound-input"]].concat()
    );
    assert_eq!(
        codes(Some("null")),
        [&scanned[..], &["unbound-input"]].concat()
    );
    // A derived receipt of no shape leaves the artifact unread.
    let unshaped = r#"{"credited": false, "identity": {"revision": 3}}"#;
    let (scratch, evidence) = planted("evidence-barriers-77-2", &[("report.json", unshaped)]);
    assert_eq!(
        document(&scratch.0, &evidence).unwrap(),
        r#"{"refused": "the receipt derived from the barrier lane's evidence: the receipt's revision is int, not str or NoneType"}"#
    );
}
