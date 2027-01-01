//! Each case plants one lane artifact in a scratch directory and reads the document `ingest`
//! returns for it.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{Artifact, Reading, ingest};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::verify_receipts::barrier::tests::Lane;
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

/// The reading that judges a selected barrier lane's artifact.
const JUDGING: Reading = Reading {
    selected: true,
    judge: true,
};

/// The first reading of a selected barrier lane's artifact, which judges nothing.
const CLASSIFYING: Reading = Reading {
    selected: true,
    judge: false,
};

/// The reading of an event that leaves the barrier lane out.
const UNSELECTED: Reading = Reading {
    selected: false,
    judge: false,
};

/// `unjudged` reads `evidence` under [`UNSELECTED`] with callers that fail the case when the
/// read asks for the callers' run, as the judgment of a scan does.
fn unjudged(top: &Path, evidence: &Path) -> String {
    let callers =
        |_: &[Text]| -> Result<Vec<Text>, Crash> { panic!("an unselected lane's scan is judged") };
    let document = ingest(top, evidence, &Text::from("r1"), UNSELECTED, &callers);
    json::line(&document.unwrap())
}

fn read(top: &Path, evidence: &Path, reading: Reading) -> Result<String, String> {
    let callers = |_: &[Text]| -> Result<Vec<Text>, Crash> { Ok(Vec::new()) };
    ingest(top, evidence, &Text::from("r1"), reading, &callers)
        .map(|document| json::line(&document))
        .map_err(|fault| fault.to_string())
}

fn document(top: &Path, evidence: &Path) -> Result<String, String> {
    read(top, evidence, JUDGING)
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
    // With no report.json the saved receipt stands under one refusal, as the lane's own with
    // no module, whichever of the name and the receipt's job marks the artifact as the barrier
    // lane's and whether or not the event selects the lane.
    let refused = r#""refusals": [{"code": "unbound-input", "record": null, "reason": "the barrier lane's artifact holds no report.json to judge its scan from", "more": 0}]}"#;
    let moduled = r#"{"job": "barriers", "executions": 1, "module": "x"}"#;
    for (artifact, receipt, rewritten) in [
        (
            "evidence-barriers-77-2",
            SAVED,
            SAVED.replace("campaigns", "barriers"),
        ),
        ("evidence-other-77-2", saved, saved.to_owned()),
        (
            "evidence-other-77-2",
            moduled,
            moduled.replace(r#""x""#, "null"),
        ),
        (
            "evidence-barriers-77-2",
            r#"{"job": "campaigns"}"#,
            r#"{"job": "barriers", "module": null}"#.to_owned(),
        ),
    ] {
        let (scratch, evidence) = planted(artifact, &[("receipt.json", receipt)]);
        let wanted = format!(r#"{{"receipt": {rewritten}, {refused}"#);
        for reading in [JUDGING, CLASSIFYING, UNSELECTED] {
            assert_eq!(read(&scratch.0, &evidence, reading).unwrap(), wanted);
        }
    }
    // With a report.json the receipt is the derived one: the saved receipt's claims stay out,
    // and a saved receipt that differs, or holds null, is one more refusal.
    let report =
        r#"{"credited": false, "reason": "the scan refused", "identity": {"revision": "r1"}}"#;
    let codes = |receipt: Option<&str>| {
        let mut files = vec![("report.json", report), ("commit.txt", "r1\n")];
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
        let counted = |row: &Value| {
            let Value::Object(row) = row else {
                panic!("no row");
            };
            let [code, more] = ["code", "more"].map(|name| json::line(row.get(name).unwrap()));
            format!("{} and {more} more", code.trim_matches('"'))
        };
        refusals.iter().map(counted).collect::<Vec<_>>()
    };
    let scanned = ["raw-failed and 0 more", "identity and 1 more"];
    assert_eq!(codes(None), scanned);
    assert_eq!(
        codes(Some(saved)),
        [&scanned[..], &["unbound-input and 0 more"]].concat()
    );
    assert_eq!(
        codes(Some("null")),
        [&scanned[..], &["unbound-input and 0 more"]].concat()
    );
    // A derived receipt of no shape leaves the artifact unread.
    let unshaped = r#"{"credited": false, "identity": {"revision": 3}}"#;
    let (scratch, evidence) = planted("evidence-barriers-77-2", &[("report.json", unshaped)]);
    assert_eq!(
        document(&scratch.0, &evidence).unwrap(),
        r#"{"refused": "the receipt derived from the barrier lane's evidence: the receipt's revision is int, not str or NoneType"}"#
    );
}

#[test]
fn a_selected_barrier_scan_is_judged_by_the_judging_read_alone_and_only_from_a_regular_report() {
    let report =
        r#"{"credited": false, "reason": "the scan refused", "identity": {"revision": "r1"}}"#;
    let (scratch, evidence) = planted("evidence-barriers-77-2", &[("report.json", report)]);
    // The first read names the scan and derives nothing, whatever the artifact's receipt.
    for saved in [None, Some(SAVED), Some("null")] {
        if let Some(saved) = saved {
            fs::write(evidence.join("receipt.json"), saved).unwrap();
        }
        assert_eq!(
            read(&scratch.0, &evidence, CLASSIFYING).unwrap(),
            r#"{"scan": true}"#
        );
        let judged = read(&scratch.0, &evidence, JUDGING).unwrap();
        assert!(
            judged.starts_with(r#"{"receipt": {"#) && judged.contains(r#""code": "raw-failed""#),
            "{judged}"
        );
    }
    // A report.json that is a directory is no scan to judge: neither read asks for the
    // judgment, and the artifact holds no receipt, or its saved one under the refusal.
    fs::remove_file(evidence.join("report.json")).unwrap();
    fs::remove_file(evidence.join("receipt.json")).unwrap();
    fs::create_dir(evidence.join("report.json")).unwrap();
    fs::write(evidence.join("report.json").join("report.json"), report).unwrap();
    for reading in [CLASSIFYING, JUDGING] {
        assert_eq!(
            read(&scratch.0, &evidence, reading).unwrap(),
            r#"{"unread": true}"#
        );
    }
    fs::write(evidence.join("receipt.json"), SAVED).unwrap();
    for reading in [CLASSIFYING, JUDGING] {
        let kept = read(&scratch.0, &evidence, reading).unwrap();
        assert!(
            kept.ends_with(r#""reason": "the barrier lane's artifact holds no report.json to judge its scan from", "more": 0}]}"#),
            "{kept}"
        );
    }
    // An artifact of another lane is no scan under either read.
    let (scratch, evidence) = planted(
        "evidence-campaigns-77-2",
        &[("report.json", report), ("receipt.json", SAVED)],
    );
    let wanted = format!(r#"{{"receipt": {SAVED}, "refusals": null}}"#);
    for reading in [CLASSIFYING, JUDGING, UNSELECTED] {
        assert_eq!(read(&scratch.0, &evidence, reading).unwrap(), wanted);
    }
}

#[test]
fn an_unselected_barrier_artifact_is_a_bare_receipt_of_its_report_s_run_or_is_refused_under_the_mark()
 {
    // The report's run is the receipt's, and the scan, the extents and the saved receipt's
    // claims stay out.
    let report = r#"{"credited": true, "identity": {"ci": {"GITHUB_RUN_ID": "77", "GITHUB_RUN_ATTEMPT": "2"}}}"#;
    let claimed = r#"{"job": "barriers", "executed": ["fill-run"], "executions": 1}"#;
    let (scratch, evidence) = planted(
        "evidence-barriers-77-2",
        &[("report.json", report), ("receipt.json", claimed)],
    );
    assert_eq!(
        unjudged(&scratch.0, &evidence),
        r#"{"receipt": {"job": "barriers", "module": null, "ci": {"GITHUB_RUN_ID": "77", "GITHUB_RUN_ATTEMPT": "2"}}, "refusals": null}"#
    );
    // A report that records no run gives an empty one.
    for runless in [
        "{}",
        "[]",
        r#"{"identity": 7}"#,
        r#"{"identity": {"ci": null}}"#,
    ] {
        fs::write(evidence.join("report.json"), runless).unwrap();
        assert_eq!(
            unjudged(&scratch.0, &evidence),
            r#"{"receipt": {"job": "barriers", "module": null, "ci": {}}, "refusals": null}"#,
            "{runless}"
        );
    }
    // A run of no receipt's shape, and a report that cannot be read, refuse the artifact as
    // the barrier lane's.
    for (unshaped, reason) in [
        (
            r#"{"identity": {"ci": "77"}}"#,
            "the receipt's ci is str, not dict",
        ),
        (
            r#"{"identity": {"ci": []}}"#,
            "the receipt's ci is list, not dict",
        ),
        (
            r#"{"identity": {"ci": {"GITHUB_RUN_ID": 77}}}"#,
            "the receipt's ci holds a value that is no string or null",
        ),
    ] {
        fs::write(evidence.join("report.json"), unshaped).unwrap();
        assert_eq!(
            unjudged(&scratch.0, &evidence),
            format!(r#"{{"refused": "{reason}", "barrier": true}}"#)
        );
    }
    fs::write(evidence.join("report.json"), "{").unwrap();
    let unreadable = unjudged(&scratch.0, &evidence);
    assert!(
        unreadable.starts_with(r#"{"refused": "unreadable "#)
            && unreadable.ends_with(r#", "barrier": true}"#),
        "{unreadable}"
    );
    // With neither file the artifact is refused under the mark, where a selected lane's
    // holds no receipt.
    fs::remove_file(evidence.join("report.json")).unwrap();
    fs::remove_file(evidence.join("receipt.json")).unwrap();
    assert_eq!(
        unjudged(&scratch.0, &evidence),
        r#"{"refused": "the barrier lane's artifact holds no report.json and no receipt.json", "barrier": true}"#
    );
    assert_eq!(
        read(&scratch.0, &evidence, JUDGING).unwrap(),
        r#"{"unread": true}"#
    );
    // A saved receipt of no shape is refused under the mark only where it is the barrier
    // lane's, and a refused tree under none.
    fs::write(
        evidence.join("receipt.json"),
        r#"{"job": "barriers", "executions": true}"#,
    )
    .unwrap();
    let gap = r#"{"refused": "the receipt's executions is bool, not int""#;
    assert_eq!(
        unjudged(&scratch.0, &evidence),
        format!(r#"{gap}, "barrier": true}}"#)
    );
    let other = scratch.0.join("evidence-other-77-2");
    fs::rename(&evidence, &other).unwrap();
    assert_eq!(
        unjudged(&scratch.0, &other),
        format!(r#"{gap}, "barrier": true}}"#)
    );
    fs::write(
        other.join("receipt.json"),
        r#"{"job": "search", "executions": true}"#,
    )
    .unwrap();
    assert_eq!(unjudged(&scratch.0, &other), format!("{gap}}}"));
    fs::rename(&other, &evidence).unwrap();
    symlink(evidence.join("receipt.json"), evidence.join("linked")).unwrap();
    assert_eq!(
        unjudged(&scratch.0, &evidence),
        r#"{"refused": "lane evidence 'evidence-barriers-77-2' holds 'linked', a symbolic link or special file"}"#
    );
}

/// A report of an unselected barrier lane's artifact whose read finds no room is the fault of
/// that read, and no artifact left unread. The report holds an array of 16,384 numbers. Under
/// the thread's limit the reader is refused the one reservation that takes the array past
/// 4,096 values, room for one more value, and the read ends with the crash that names the
/// file and that reservation. With the limit lifted the same report is read and the artifact
/// takes its receipt. A read that takes every crash of the report as a report it cannot read
/// answers the artifact as refused under the barrier lane's mark.
#[test]
fn a_report_whose_read_finds_no_room_is_the_fault_of_the_read_and_no_artifact_left_unread() {
    use crate::heap::{limited, refusals};
    use crate::verify_receipts::test_support::{ROOM, no_room, wide};

    let report = format!(r#"{{"samples": {}}}"#, wide("0", "0"));
    let (scratch, evidence) = planted("evidence-barriers-77-2", &[("report.json", &report)]);
    let unselected = || read(&scratch.0, &evidence, UNSELECTED);
    let fault = format!(
        "Crash: unreadable {}: {}",
        evidence.join("report.json").display(),
        no_room(&report)
    );
    assert_eq!(refusals(|| limited(ROOM, unselected)), (Err(fault), 1));
    let document = unselected().expect("with room the report is read");
    assert!(
        document.starts_with(r#"{"receipt": {"job": "barriers""#),
        "{document}"
    );
}

/// The two reads of a selected barrier lane's passing scan. The first answers a scan and judges
/// nothing: a judgment of the scan asks for the gaps of its callers, and the first read asks for
/// none. The judging one asks once, and its answer is read back from the line that carries it to the
/// aggregate: the receipt of the scan with an empty list of refusals, which
/// the aggregate takes as the lane's finished judgment: null refusals, no `refusals` member or
/// the scan's mark in its place would leave a passing lane incomplete.
#[test]
fn a_passing_scan_is_a_scan_to_the_first_read_and_a_receipt_with_an_empty_list_to_the_judging_one()
{
    let lane = Lane::new();
    let top = &lane.scratch.0;
    let evidence = top.join("evidence-barriers-77-2");
    fs::rename(lane.evidence(), &evidence).unwrap();
    let asked = std::cell::Cell::new(0);
    let callers = |_: &[Text]| -> Result<Vec<Text>, Crash> {
        asked.set(asked.get() + 1);
        Ok(Vec::new())
    };
    let read = |reading| ingest(top, &evidence, &Text::from("r1"), reading, &callers).unwrap();
    assert_eq!(json::line(&read(CLASSIFYING)), r#"{"scan": true}"#);
    assert_eq!(asked.get(), 0, "the first read judges the scan");
    let judged = json::parse(&json::line(&read(JUDGING))).unwrap();
    assert_eq!(asked.get(), 1, "the judging read judges the scan");
    let Value::Object(members) = &judged else {
        panic!("no document");
    };
    let names: Vec<_> = members.iter().map(|(name, _)| name.to_str()).collect();
    assert_eq!(names, [Some("receipt"), Some("refusals")]);
    assert_eq!(json::line(members.get("refusals").unwrap()), "[]");
    let Artifact::Receipt { receipt, codes } = Artifact::of(&Text::from("the read"), judged) else {
        panic!("no receipt");
    };
    assert_eq!(codes, Some(Vec::new()));
    let Some(Value::Object(ci)) = receipt.get("ci") else {
        panic!("no run");
    };
    let line = |value: Option<&Value>| json::line(value.unwrap());
    assert_eq!(line(ci.get("GITHUB_RUN_ID")), r#""77""#);
    assert_eq!(line(ci.get("GITHUB_RUN_ATTEMPT")), r#""2""#);
    for (name, wanted) in [
        ("job", r#""barriers""#),
        ("module", "null"),
        ("completion", r#""completed""#),
        ("revision", r#""r1""#),
        ("executions", "4"),
        (
            "executed",
            r#"["fill-run", "segment-attempt", "sequence-begin", "sequence-terminate"]"#,
        ),
    ] {
        assert_eq!(line(receipt.get(name)), wanted, "{name}");
    }
}
