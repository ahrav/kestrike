//! Each case plants one lane's evidence in a scratch directory and reads the receipt
//! `build_receipt` derives from it. `planted` uses a small inventory and a scratch checkout;
//! the cases that run the selection judge use the checkout this crate stands in.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{
    COMMITTED, FuzzLogs, Held, LaneRun, build_receipt, ci_of, declared_lanes, digests,
    selection_args,
};
use crate::json::{self, Text, Value};
use crate::measurement_frame::test_support::Opens;
use crate::paths::tests::Scratch;
use crate::verify_receipts::fuzz::Logs;
use crate::verify_receipts::fuzz_tests::{Lane as FuzzLane, ROWS as FUZZ_ROWS};
use crate::verify_receipts::shared::read_json;
use crate::{python, selector};

const INVENTORY: &str = r#"{
    "qualified": {
        "isa-x86-64": {"target": "isa", "rows": []},
        "fuzz": {"rows": []}
    },
    "miri": {"controls": [
        {"test": "a::first", "diagnostic": "Undefined Behavior: first"},
        {"test": "a::second", "diagnostic": "Undefined Behavior: second"}
    ]}
}"#;

const RUN: &str = "running 2 tests\ntest a::one ... ok\ntest a::two ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A scratch checkout that holds the three committed files, and an evidence directory in it.
struct Planted {
    scratch: Scratch,
    inventory: Value,
}

impl Planted {
    fn new(files: &[(&str, &str)]) -> Self {
        let scratch = Scratch::new("receipt");
        for name in COMMITTED {
            let path = scratch.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("the committed {name}\n")).unwrap();
        }
        fs::create_dir(scratch.0.join("evidence")).unwrap();
        for (name, text) in files {
            fs::write(scratch.0.join("evidence").join(name), text).unwrap();
        }
        Self {
            scratch,
            inventory: json::parse(INVENTORY).unwrap(),
        }
    }

    fn evidence(&self) -> PathBuf {
        self.scratch.0.join("evidence")
    }

    fn receipt(&self, job: &str) -> Result<Value, String> {
        built(
            &self.scratch.0,
            &self.inventory,
            job,
            None,
            &self.evidence(),
        )
    }
}

fn built(
    top: &Path,
    inventory: &Value,
    job: &str,
    module: Option<&str>,
    evidence: &Path,
) -> Result<Value, String> {
    let (job, module, revision) = (Text::from(job), module.map(Text::from), Text::from("r1"));
    let ci = ci_of(|_| None);
    let lane = LaneRun {
        top,
        inventory,
        job: &job,
        module: module.as_ref(),
        revision: &revision,
        ci: &ci,
    };
    build_receipt(&lane, evidence).map_err(|fault| fault.to_string())
}

fn at<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(value, |value, name| match value {
        Value::Object(members) => members
            .get(name)
            .unwrap_or_else(|| panic!("no member {name}")),
        other => panic!("{name} of {}", json::line(other)),
    })
}

fn line(value: &Value, path: &[&str]) -> String {
    json::line(at(value, path))
}

/// The files of one planted lane, each a name and its text.
type Files<'a> = &'a [(&'a str, &'a str)];

const CREDITED: &str = r#"{"credited": true, "code": 0, "reason": null, "cfg": "ordinary", "targets": {"lib": {"executed": 2}}}"#;

#[test]
fn a_saved_credited_report_without_the_raw_files_earns_no_selection_credit() {
    // The workspace lane's verdict comes from the listings and the run. With `list.txt` and
    // `ignored.txt` absent no judgment runs, so the saved report's credit and counts stay out.
    let planted = Planted::new(&[
        ("report.json", CREDITED),
        ("run.txt", RUN),
        ("exit.txt", "0\n"),
    ]);
    let receipt = planted.receipt("workspace").unwrap();
    assert_eq!(line(&receipt, &["completion"]), r#""completed""#);
    assert_eq!(line(&receipt, &["selection", "credited"]), "false");
    assert_eq!(
        line(&receipt, &["selection", "unbound"]),
        r#"["the lane holds no list.txt to judge its selection from", "the lane holds no ignored.txt to judge its selection from"]"#
    );
    assert_eq!(line(&receipt, &["selection", "report", "credited"]), "true");
    assert_eq!(line(&receipt, &["selection", "report", "differs"]), "[]");
    assert_eq!(line(&receipt, &["executions"]), "0");
    assert_eq!(line(&receipt, &["bounds", "targets"]), "{}");
    assert_eq!(line(&receipt, &["executed"]), r#"["a::one", "a::two"]"#);
}

#[test]
fn an_exit_text_that_is_no_exit_code_is_unbound_and_records_no_exit() {
    for text in ["1234567890", "0x1", "--1", "+1", "1 2", ""] {
        let planted = Planted::new(&[
            ("report.json", CREDITED),
            ("run.txt", RUN),
            ("list.txt", ""),
            ("ignored.txt", ""),
            ("exit.txt", text),
        ]);
        let receipt = planted.receipt("workspace").unwrap();
        assert_eq!(line(&receipt, &["bounds", "exit"]), "null", "{text:?}");
        let unbound = format!(
            r#"["exit.txt holds {}, which is no exit code"]"#,
            python::repr_3_9(&Value::String(text.into()))
        );
        assert_eq!(line(&receipt, &["selection", "unbound"]), unbound);
        assert_eq!(line(&receipt, &["selection", "credited"]), "false");
    }
    let long = "9".repeat(60);
    let planted = Planted::new(&[
        ("report.json", CREDITED),
        ("run.txt", RUN),
        ("list.txt", ""),
        ("ignored.txt", ""),
        ("exit.txt", &long),
    ]);
    let receipt = planted.receipt("workspace").unwrap();
    let unbound = format!(
        r#"["exit.txt holds '{}', which is no exit code"]"#,
        "9".repeat(40)
    );
    assert_eq!(line(&receipt, &["selection", "unbound"]), unbound);
}

#[test]
fn the_exit_of_a_lane_without_a_selection_judge_is_an_integer_or_a_fault() {
    let planted = Planted::new(&[
        ("report.json", CREDITED),
        ("run.txt", RUN),
        ("exit.txt", " -7\n"),
    ]);
    let receipt = planted.receipt("campaigns").unwrap();
    assert_eq!(line(&receipt, &["bounds", "exit"]), "-7");
    assert!(at(&receipt, &["selection"]).clone() != Value::Null);
    assert_eq!(line(&receipt, &["selection", "credited"]), "true");
    assert_eq!(line(&receipt, &["executions"]), "2");
    // The exit is read as Python 3.9's `int` reads it: U+0663, a decimal digit of Unicode 13.0, is 3.
    let planted = Planted::new(&[("report.json", CREDITED), ("exit.txt", "\u{663}\n")]);
    let receipt = planted.receipt("campaigns").unwrap();
    assert_eq!(line(&receipt, &["bounds", "exit"]), "3");
    let planted = Planted::new(&[("report.json", CREDITED), ("exit.txt", "one\n")]);
    assert_eq!(
        planted.receipt("campaigns").unwrap_err(),
        "ValueError: invalid literal for int() with base 10: 'one'"
    );
}

#[test]
fn the_first_completion_rule_that_holds_decides() {
    let refused = r#"{"credited": false, "code": 2, "reason": "the judge stopped"}"#;
    let cancelled =
        r#"{"credited": false, "code": 4, "reason": "a cancel or timeout marker at line 3"}"#;
    let cases: [(Files<'_>, &str, &str); 9] = [
        (&[], "skipped", r#""the lane wrote no report.json""#),
        (
            &[("run.txt", RUN)],
            "tool failure",
            r#""the run was not judged""#,
        ),
        (
            &[("failure.txt", "the build failed\n")],
            "tool failure",
            r#""the build failed""#,
        ),
        (
            &[("failure.txt", "late\n"), ("report.json", CREDITED)],
            "tool failure",
            r#""late""#,
        ),
        (
            &[("failure.txt", "late\n"), ("report.json", refused)],
            "tool failure",
            r#""the judge stopped""#,
        ),
        (
            &[("report.json", refused)],
            "tool failure",
            r#""the judge stopped""#,
        ),
        (
            &[("report.json", cancelled), ("exit.txt", "1")],
            "timeout",
            r#""a cancel or timeout marker at line 3""#,
        ),
        (
            &[
                ("report.json", CREDITED),
                ("exit.txt", "143"),
                ("failure.txt", "stopped"),
            ],
            "timeout",
            r#""stopped""#,
        ),
        (&[("exit.txt", "124")], "timeout", r#""the run exited 124""#),
    ];
    for (files, completion, detail) in cases {
        let receipt = Planted::new(files).receipt("campaigns").unwrap();
        assert_eq!(
            line(&receipt, &["completion"]),
            format!("{completion:?}"),
            "{files:?}"
        );
        assert_eq!(line(&receipt, &["detail"]), detail, "{files:?}");
        assert_eq!(line(&receipt, &["violation"]), "null");
    }
}

#[test]
fn a_run_the_selector_refuses_gives_no_executed_name_and_no_completed_lane() {
    let marked = format!("{RUN}##[error]The operation was canceled.\n");
    let torn = RUN.replace("2 passed", "two passed");
    for (run, completion) in [
        (marked.as_str(), "timeout"),
        (torn.as_str(), "tool failure"),
    ] {
        let planted = Planted::new(&[("report.json", CREDITED), ("run.txt", run)]);
        let receipt = planted.receipt("campaigns").unwrap();
        assert_eq!(line(&receipt, &["completion"]), format!("{completion:?}"));
        assert_eq!(line(&receipt, &["executed"]), "[]");
        assert!(matches!(at(&receipt, &["detail"]), Value::String(detail) if !detail.is_empty()));
    }
}

#[test]
fn a_run_with_a_line_past_the_read_child_s_bound_derives_a_receipt_inside_it() {
    use crate::verify_receipts::starts::REJUDGE;
    let bound = usize::try_from(REJUDGE.bytes()).expect("the bound is a length");
    let marked = format!("{RUN}##[error]{} was canceled\n", "x".repeat(70 << 20));
    assert!(marked.len() > bound);
    let planted = Planted::new(&[("report.json", CREDITED), ("run.txt", &marked)]);
    let receipt = planted.receipt("campaigns").unwrap();
    assert_eq!(line(&receipt, &["completion"]), r#""timeout""#);
    let reply = json::line(&receipt).len();
    assert!(reply < 1 << 15, "a receipt of {reply} bytes");
    let detail = format!(
        "cancel or timeout marker: '##[error]{}' (cut behind 8192 characters, {} more)\"",
        "x".repeat(8183),
        (70 << 20) + 22 - 8192
    );
    assert!(line(&receipt, &["detail"]).ends_with(&detail));
}

#[test]
fn a_malformed_summary_that_quotes_the_marker_s_words_is_a_tool_failure() {
    let marked = "test result: cancel or timeout marker";
    let behind = format!("test result: {} cancel or timeout marker", "x".repeat(9000));
    let target = "     Running unittests src/lib.rs (target/debug/deps/cancel or timeout marker-01)\n\
                  test result: torn";
    for quoted in [marked, behind.as_str(), target] {
        let run = format!("{RUN}{quoted}\n");
        let planted = Planted::new(&[("report.json", CREDITED), ("run.txt", &run)]);
        let receipt = planted.receipt("campaigns").unwrap();
        let shown: String = quoted.chars().take(80).collect();
        assert_eq!(
            line(&receipt, &["completion"]),
            r#""tool failure""#,
            "{shown}"
        );
        let Value::String(detail) = at(&receipt, &["detail"]) else {
            panic!("the detail is a text");
        };
        assert!(detail.to_string().starts_with("malformed summary in "));
    }
}

#[test]
fn only_a_positive_integer_counts_as_a_targets_executions() {
    let report = r#"{"credited": true, "code": 0, "targets": {
        "a": {"executed": 3}, "b": {"executed": true}, "c": {"executed": -4},
        "d": {"executed": 2.0}, "e": {"executed": "5"}, "f": 7, "g": {"executed": 4}
    }}"#;
    let planted = Planted::new(&[("report.json", report), ("run.txt", RUN)]);
    let receipt = planted.receipt("campaigns").unwrap();
    assert_eq!(line(&receipt, &["executions"]), "7");
    // A fuzz lane counts its record's `runs` where that is an integer from 0 below 2^62.
    for (runs, counted) in [
        ("12", "12"),
        ("true", "0"),
        ("-1", "0"),
        ("4611686018427387904", "0"),
        ("4611686018427387903", "4611686018427387903"),
        ("1.0", "0"),
    ] {
        let record = format!(r#"{{"runs": {runs}}}"#);
        let planted = Planted::new(&[("fuzz.json", &record), ("exit.txt", "0")]);
        let receipt = planted.receipt("fuzz").unwrap();
        assert_eq!(line(&receipt, &["executions"]), counted, "{runs}");
        assert_eq!(line(&receipt, &["tool", "name"]), r#""cargo fuzz""#);
    }
}

#[test]
fn the_receipt_binds_the_digest_of_each_file_it_names_and_of_no_other() {
    let planted = Planted::new(&[
        ("report.json", CREDITED),
        ("run.txt", RUN),
        ("pins.txt", "rustc 1.99.0\r\ncargo 1.99.0\n\n"),
        ("control-1.txt", "first"),
        ("control-2.txt", "second"),
        ("control-3.txt", "third"),
        ("campaign.txt", "a fuzz log"),
        ("notes.txt", "outside the declared evidence"),
    ]);
    let evidence = planted.evidence();
    let receipt = planted.receipt("miri").unwrap();
    let Value::Object(inputs) = at(&receipt, &["inputs"]) else {
        panic!("inputs are no object");
    };
    let mut names: Vec<&str> = inputs
        .iter()
        .map(|(name, _)| name.to_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "control-1.txt",
            "control-2.txt",
            "pins.txt",
            "report.json",
            "run.txt",
            "scripts/test-inventory.json",
            "scripts/test-registry.json",
            "verification/obligations.json",
        ]
    );
    for (name, digest) in inputs.iter() {
        let name = name.to_str().unwrap();
        let path = if name.contains('/') {
            planted.scratch.0.join(name)
        } else {
            evidence.join(name)
        };
        let held = python::hexdigest(&fs::read(path).unwrap());
        assert_eq!(*digest, Value::String(held.into()), "{name}");
    }
    assert_eq!(
        line(&receipt, &["tool", "provenance"]),
        r#"["rustc 1.99.0", "cargo 1.99.0"]"#
    );
    // A directory at a control log's name is no file of the lane, and the receipt binds none.
    fs::remove_file(evidence.join("control-2.txt")).unwrap();
    fs::create_dir(evidence.join("control-2.txt")).unwrap();
    let receipt = planted.receipt("miri").unwrap();
    assert!(matches!(at(&receipt, &["inputs"]), Value::Object(inputs)
        if inputs.get("control-2.txt").is_none() && inputs.get("control-1.txt").is_some()));
}

/// A receipt lists each line of `pins.txt` as its tool provenance up to 4,096 lines. One line
/// more is a fault that names the file and the bound.
#[test]
fn a_pins_file_past_its_line_bound_is_a_fault_and_one_at_the_bound_is_listed() {
    let receipt = |lines: usize| {
        let pins = "- pin\n".repeat(lines);
        Planted::new(&[
            ("report.json", CREDITED),
            ("exit.txt", "0\n"),
            ("pins.txt", &pins),
        ])
        .receipt("campaigns")
    };
    let listed = receipt(4096).unwrap();
    let Value::Array(provenance) = at(&listed, &["tool", "provenance"]) else {
        panic!("the provenance is a list");
    };
    assert_eq!(provenance.len(), 4096);
    assert!(
        provenance
            .iter()
            .all(|line| json::line(line) == r#""- pin""#)
    );
    let fault = receipt(4097).expect_err("a pins.txt of 4,097 lines is a fault");
    let (class, reason) = fault.split_once(": ").expect("a class and a reason");
    assert_eq!(class, "ValueError");
    assert!(
        reason.ends_with("/evidence/pins.txt: it holds more than 4096 lines"),
        "{reason}"
    );
}

/// A JSON string of 11,184,811 U+0001 characters occupies 67,108,868 bytes: six bytes per
/// character plus two quotes.
#[test]
fn a_pins_file_of_one_line_past_its_byte_bound_is_a_fault_and_one_at_the_bound_is_listed() {
    use crate::verify_receipts::starts::REJUDGE;
    let bound = usize::try_from(REJUDGE.bytes()).expect("the bound is a length");
    let receipt = |characters: usize| {
        let pins = "\u{1}".repeat(characters);
        Planted::new(&[
            ("report.json", CREDITED),
            ("exit.txt", "0\n"),
            ("pins.txt", &pins),
        ])
        .receipt("campaigns")
    };
    let listed = receipt(1 << 20).unwrap();
    assert_eq!(
        json::line(at(&listed, &["tool", "provenance"])).len(),
        6 * (1 << 20) + 4
    );
    assert!(json::line(&listed).len() < bound);
    for characters in [(1 << 20) + 1, 11_184_811] {
        let fault = receipt(characters).expect_err("a pins.txt past 1 MiB is a fault");
        let (class, reason) = fault.split_once(": ").expect("a class and a reason");
        assert_eq!(class, "ValueError");
        assert!(
            reason.ends_with("/evidence/pins.txt: it holds more than 1048576 bytes"),
            "{reason}"
        );
    }
}

#[test]
fn a_loom_lane_s_receipt_binds_the_record_of_the_loom_variables_its_environment_kept() {
    let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let kept = "167e19fc515ff65d72df0532cdb3e8be91a15575acce7e17c2134dce51388f6e";
    for (record, digest) in [("", empty), ("LOOM_MAX_PERMUTATIONS=1\n", kept)] {
        let planted = Planted::new(&[("loom-env.txt", record)]);
        let receipt = planted.receipt("loom").unwrap();
        assert_eq!(
            line(&receipt, &["inputs", "loom-env.txt"]),
            format!("\"{digest}\""),
            "{record:?}"
        );
    }
    let planted = Planted::new(&[]);
    let receipt = planted.receipt("loom").unwrap();
    assert!(matches!(at(&receipt, &["inputs"]), Value::Object(inputs)
        if inputs.get("loom-env.txt").is_none()));
}

#[test]
fn the_receipt_step_binds_the_commit_record_of_its_revision_and_refuses_another() {
    let planted = Planted::new(&[("commit.txt", "r1\n"), ("exit.txt", "0")]);
    let receipt = planted.receipt("workspace").unwrap();
    let bound = "fa347eb70a4d91f765ee8d48e892e3a7e07df3d4d76d1feb2a0feea19d9c83f6";
    assert_eq!(
        line(&receipt, &["inputs", "commit.txt"]),
        format!("\"{bound}\"")
    );
    assert_eq!(line(&receipt, &["revision"]), "\"r1\"");
    let moved = "0123456789abcdef0123456789abcdef01234567";
    for (record, stated) in [
        (format!("{moved}\n"), format!("{moved}\\n")),
        ("r1".to_owned(), "r1".to_owned()),
        ("r1\n\n".to_owned(), "r1\\n\\n".to_owned()),
        ("R1\n".to_owned(), "R1\\n".to_owned()),
        (String::new(), String::new()),
    ] {
        let planted = Planted::new(&[("commit.txt", &record), ("exit.txt", "0")]);
        let refused = planted.receipt("workspace").unwrap_err();
        let reason = format!(
            "the evidence's commit.txt holds \"{stated}\", and the receipt's revision is 'r1': the lane ran on another commit than the receipt would name"
        );
        assert!(refused.contains(&reason), "{record:?}: {refused}");
    }
    let planted = Planted::new(&[("exit.txt", "0")]);
    let receipt = planted.receipt("workspace").unwrap();
    assert!(matches!(at(&receipt, &["inputs"]), Value::Object(inputs)
        if inputs.get("commit.txt").is_none()));
}

#[test]
fn a_record_that_an_earlier_lane_left_is_bound_by_no_receipt_of_a_lane_that_writes_none() {
    let bound = |job: &str, record: &str| {
        let planted = Planted::new(&[
            ("commit.txt", record),
            ("loom-env.txt", "LOOM_LOG=1\n"),
            ("exit.txt", "0"),
        ]);
        let receipt = planted.receipt(job)?;
        let Value::Object(inputs) = at(&receipt, &["inputs"]) else {
            panic!("the inputs are an object");
        };
        Ok::<_, String>(["commit.txt", "loom-env.txt"].map(|name| inputs.get(name).is_some()))
    };
    for job in ["miri", "asan", "sweep", "campaigns"] {
        for record in ["r1\n", "r2\n"] {
            assert_eq!(bound(job, record), Ok([false, false]), "{job}: {record:?}");
        }
    }
    for (job, binds) in [
        ("workspace", [true, false]),
        ("long-run", [true, false]),
        ("search-nightly", [true, false]),
        ("loom", [true, true]),
        ("tlc", [true, false]),
    ] {
        assert_eq!(bound(job, "r1\n"), Ok(binds), "{job}");
        assert!(
            bound(job, "r2\n").is_err(),
            "{job}: a record of another commit"
        );
    }
}

#[test]
fn a_linked_evidence_file_and_a_report_that_is_no_object_are_faults() {
    for (job, name) in [("workspace", "commit.txt"), ("loom", "loom-env.txt")] {
        let planted = Planted::new(&[("elsewhere", "r1\n"), ("exit.txt", "0")]);
        let evidence = planted.evidence();
        symlink(evidence.join("elsewhere"), evidence.join(name)).unwrap();
        let fault = planted.receipt(job).unwrap_err();
        assert!(
            fault.contains(name) && fault.contains("is a symbolic link"),
            "{name}: {fault}"
        );
    }
    for name in ["exit.txt", "failure.txt", "pins.txt", "run.txt"] {
        let planted = Planted::new(&[("report.json", CREDITED), ("elsewhere", "0")]);
        let evidence = planted.evidence();
        symlink(evidence.join("elsewhere"), evidence.join(name)).unwrap();
        let fault = planted.receipt("campaigns").unwrap_err();
        assert!(fault.contains(name), "{name}: {fault}");
    }
    // The saved report is read once and through no link, as each other evidence file is: a
    // read that followed the link for the report's members would end at what the link leads
    // to, which holds no object.
    let planted = Planted::new(&[("elsewhere", "0")]);
    let evidence = planted.evidence();
    symlink(evidence.join("elsewhere"), evidence.join("report.json")).unwrap();
    let fault = planted.receipt("campaigns").unwrap_err();
    assert!(
        fault.contains("'report.json' is a symbolic link"),
        "{fault}"
    );
    // A directory at the report's name is the evidence reader's fault, as at each other name.
    let planted = Planted::new(&[]);
    fs::create_dir(planted.evidence().join("report.json")).unwrap();
    let fault = planted.receipt("campaigns").unwrap_err();
    assert!(
        fault.starts_with("OSError: ") && fault.contains("report.json: [Errno 21]"),
        "{fault}"
    );
    for report in ["[]", "3", r#""credited""#] {
        let planted = Planted::new(&[("report.json", report)]);
        let fault = planted.receipt("campaigns").unwrap_err();
        assert!(
            fault.ends_with("report.json holds no JSON object"),
            "{fault}"
        );
    }
    let planted = Planted::new(&[("report.json", "{")]);
    let fault = planted.receipt("campaigns").unwrap_err();
    assert!(fault.starts_with("Crash: unreadable "), "{fault}");
}

#[test]
fn a_report_that_holds_null_is_no_report() {
    let planted = Planted::new(&[("report.json", "null")]);
    let receipt = planted.receipt("campaigns").unwrap();
    assert_eq!(line(&receipt, &["completion"]), "\"skipped\"");
    let absent = Planted::new(&[]).receipt("campaigns").unwrap();
    assert_eq!(line(&absent, &["completion"]), "\"skipped\"");
}

#[test]
fn an_enveloped_lane_carries_its_records_and_an_unreadable_one_is_null() {
    let planted = Planted::new(&[
        ("qualified.json", r#"{"target": "t"}"#),
        ("guest.json", "{"),
    ]);
    let receipt = planted.receipt("qemu").unwrap();
    assert_eq!(line(&receipt, &["qualified"]), r#"{"target": "t"}"#);
    assert_eq!(line(&receipt, &["guest"]), "null");
    let receipt = planted.receipt("asan").unwrap();
    assert_eq!(line(&receipt, &["qualified"]), r#"{"target": "t"}"#);
    assert!(matches!(&receipt, Value::Object(receipt) if receipt.get("guest").is_none()));
    let receipt = planted.receipt("campaigns").unwrap();
    assert!(matches!(&receipt, Value::Object(receipt) if receipt.get("qualified").is_none()));
    let absent = Planted::new(&[]).receipt("qemu").unwrap();
    assert_eq!(line(&absent, &["qualified"]), "null");
    assert_eq!(line(&absent, &["guest"]), "null");
    assert_eq!(
        bound(at(&absent, &["inputs"]), &EMBEDDED),
        [None, None],
        "an absent record binds no digest"
    );
}

const EMBEDDED: [&str; 2] = ["qualified.json", "guest.json"];

#[test]
fn an_enveloped_lane_opens_its_envelope_and_its_guest_record_once_each() {
    let planted = Planted::new(&[
        ("qualified.json", r#"{"target": "t"}"#),
        ("guest.json", r#"{"kernel": "k"}"#),
    ]);
    let evidence = planted.evidence();
    for job in ["qemu", "asan"] {
        let mut opens = Opens::own(&evidence);
        let receipt = planted.receipt(job).unwrap();
        let opens = opens.counted();
        once(&receipt, &evidence, &opens, &EMBEDDED);
        assert_eq!(
            line(&receipt, &["qualified"]),
            r#"{"target": "t"}"#,
            "{job}"
        );
    }
}

#[test]
fn an_embedded_record_and_its_digest_are_of_the_one_read_whatever_stands_at_the_name_afterwards() {
    let first = r#"{"target": "first"}"#;
    for name in EMBEDDED {
        let planted = Planted::new(&[(name, first)]);
        let evidence = planted.evidence();
        let mut held = Held::new(&evidence);
        let record = held.record(name).unwrap();
        // The digest binds the bytes `held.record(name)` read before the overwrite.
        fs::write(evidence.join(name), r#"{"target": "second"}"#).unwrap();
        let (job, revision, ci) = (Text::from("qemu"), Text::from("r1"), ci_of(|_| None));
        let lane = LaneRun {
            top: &planted.scratch.0,
            inventory: &planted.inventory,
            job: &job,
            module: None,
            revision: &revision,
            ci: &ci,
        };
        let inputs = Value::Object(digests(&lane, &mut held, false).unwrap());
        assert_eq!(json::line(&record), first, "{name}");
        let digest = python::hexdigest(first.as_bytes());
        assert_eq!(bound(&inputs, &[name]), [Some(format!("{digest:?}"))]);
        let fault = held.record(name).unwrap_err().to_string();
        assert_eq!(
            fault,
            format!("Crash: the receipt reads {name} for its content a second time")
        );
    }
}

const REPLACED_ROUNDS: usize = 256;

struct Stopped<'s>(&'s AtomicBool);

impl Drop for Stopped<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[test]
fn a_receipt_s_embedded_record_is_of_the_bytes_its_digest_binds_while_a_writer_replaces_the_file() {
    let records = [r#"{"target": "a"}"#, r#"{"target": "b"}"#];
    for name in EMBEDDED {
        let planted = Planted::new(&[(name, records[0])]);
        let evidence = planted.evidence();
        let stop = AtomicBool::new(false);
        let member = name.strip_suffix(".json").unwrap();
        // A rename puts each record at the name, so every open finds one record whole. A
        // receipt built from two opens of the name can bind one record's digest and embed the
        // other record.
        let receipts: Vec<Result<Value, String>> = thread::scope(|scope| {
            scope.spawn(|| {
                let next = planted.scratch.0.join("next");
                for record in records.iter().cycle() {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    fs::write(&next, record).unwrap();
                    fs::rename(&next, evidence.join(name)).unwrap();
                }
            });
            let _stopped = Stopped(&stop);
            let bound = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let (mut receipts, mut read) = (Vec::new(), [false; 2]);
            while receipts.len() < REPLACED_ROUNDS
                || (read != [true; 2] && std::time::Instant::now() < bound)
            {
                let receipt = planted.receipt("qemu");
                if let Ok(receipt) = &receipt {
                    let embedded = line(receipt, &[member]);
                    for (seen, record) in read.iter_mut().zip(records) {
                        *seen |= embedded == record;
                    }
                }
                receipts.push(receipt);
            }
            assert_eq!(read, [true; 2], "{name}: a receipt embeds each record");
            receipts
        });
        for receipt in receipts {
            let receipt = receipt.unwrap();
            let embedded = line(&receipt, &[member]);
            assert!(records.contains(&embedded.as_str()), "{name}: {embedded}");
            let digest = python::hexdigest(embedded.as_bytes());
            assert_eq!(
                line(&receipt, &["inputs", name]),
                format!("{digest:?}"),
                "{name}: the receipt embeds {embedded}"
            );
        }
    }
}

#[test]
fn the_selection_words_follow_the_lanes_the_inventory_declares() {
    let inventory = json::parse(INVENTORY).unwrap();
    let words = |job: &str, module: Option<&str>| {
        selection_args(
            &inventory,
            &Text::from(job),
            module.map(Text::from).as_ref(),
        )
        .unwrap()
        .map(|words| Text::join(" ", &words).to_str().unwrap().to_owned())
    };
    assert_eq!(words("workspace", None).as_deref(), Some("--cfg=ordinary"));
    assert_eq!(words("sweep", None).as_deref(), Some("--cfg=miri-sweep"));
    assert_eq!(
        words("loom", Some("ring")).as_deref(),
        Some("--cfg=loom --module=ring")
    );
    assert_eq!(
        words("loom", None).as_deref(),
        Some("--cfg=loom --module=None")
    );
    assert_eq!(
        words("isa-x86-64", Some("ignored")).as_deref(),
        Some("--cfg=qualified --module=isa-x86-64")
    );
    for job in ["fuzz", "campaigns", "rc11", "barriers"] {
        assert_eq!(words(job, None), None, "{job}");
    }
}

#[test]
fn a_completed_lane_is_judged_again_from_its_raw_files_in_the_checkout() {
    // The saved report claims credit under another cfg. The judge reads the planted listings,
    // which name no target of the workspace, and the receipt carries the judge's refusal with
    // the fields in which the saved report differs from it.
    let top = checkout();
    let inventory = read_json(&top.join(COMMITTED[0])).unwrap();
    let planted = Planted::new(&[
        ("report.json", CREDITED),
        ("run.txt", RUN),
        ("list.txt", "a::one: test\na::two: test\n"),
        ("ignored.txt", ""),
        ("exit.txt", "0\n"),
    ]);
    let receipt = built(&top, &inventory, "workspace", None, &planted.evidence()).unwrap();
    assert_eq!(line(&receipt, &["completion"]), r#""completed""#);
    assert_eq!(line(&receipt, &["selection", "unbound"]), "[]");
    assert_eq!(line(&receipt, &["selection", "credited"]), "false");
    assert_eq!(line(&receipt, &["selection", "cfg"]), r#""ordinary""#);
    assert!(
        matches!(at(&receipt, &["selection", "reason"]), Value::String(reason) if !reason.is_empty())
    );
    let differs = line(&receipt, &["selection", "report", "differs"]);
    assert!(
        differs.contains(r#""code""#) && differs.contains(r#""credited""#),
        "{differs}"
    );
    assert_eq!(line(&receipt, &["selection", "report", "credited"]), "true");
    assert_eq!(line(&receipt, &["bounds", "exit"]), "0");
}

/// `once` requires one observed `IN_OPEN` event per name and the SHA-256 of the file's bytes
/// under the name in the receipt's `inputs`.
fn once(receipt: &Value, evidence: &Path, opens: &BTreeMap<String, usize>, names: &[&str]) {
    for name in names {
        assert_eq!(opens.get(*name), Some(&1), "{name} of {opens:?}");
        let held = python::hexdigest(&fs::read(evidence.join(name)).unwrap());
        assert_eq!(
            line(receipt, &["inputs", name]),
            format!("{held:?}"),
            "{name}"
        );
    }
}

const JUDGED: [&str; 4] = ["list.txt", "ignored.txt", "run.txt", "exit.txt"];

/// The saved report is read once: the lane's receipt takes the report's verdict and its module
/// from the bytes whose digest it binds, so a report replaced between two reads cannot give
/// the receipt the module of one version beside the digest of another. The lane has no
/// selection judge, so the receipt's selection is the saved report's own. A derivation that
/// read the report for its members and again for its digest opens it twice.
#[test]
fn a_saved_report_is_opened_once_for_its_verdict_its_module_and_its_digest() {
    let report = r#"{"credited": true, "code": 0, "reason": null, "cfg": "ordinary", "module": "a_model", "targets": {}}"#;
    let planted = Planted::new(&[("report.json", report), ("exit.txt", "0\n")]);
    let evidence = planted.evidence();
    let mut opens = Opens::own(&evidence);
    let receipt = planted.receipt("campaigns").unwrap();
    let opens = opens.counted();
    once(&receipt, &evidence, &opens, &["report.json", "exit.txt"]);
    assert_eq!(line(&receipt, &["selection", "module"]), r#""a_model""#);
    assert_eq!(line(&receipt, &["selection", "credited"]), "true");
}

#[test]
fn a_lane_without_a_selection_judge_opens_its_run_and_its_texts_once_each() {
    let planted = Planted::new(&[
        ("report.json", CREDITED),
        ("run.txt", RUN),
        ("exit.txt", "0\n"),
        ("failure.txt", "late\n"),
        ("pins.txt", "rustc 1.99.0\n"),
    ]);
    let evidence = planted.evidence();
    let mut opens = Opens::own(&evidence);
    let receipt = planted.receipt("campaigns").unwrap();
    let opens = opens.counted();
    once(
        &receipt,
        &evidence,
        &opens,
        &["run.txt", "exit.txt", "failure.txt", "pins.txt"],
    );
    assert_eq!(line(&receipt, &["executed"]), r#"["a::one", "a::two"]"#);
    assert_eq!(line(&receipt, &["detail"]), r#""late""#);
}

#[test]
fn a_judgment_that_ends_at_the_listings_opens_each_judged_file_once() {
    let top = checkout();
    let inventory = read_json(&top.join(COMMITTED[0])).unwrap();
    let planted = Planted::new(&[
        ("report.json", CREDITED),
        ("run.txt", RUN),
        ("list.txt", "a::one: test\na::two: test\n"),
        ("ignored.txt", ""),
        ("exit.txt", "0\n"),
    ]);
    let evidence = planted.evidence();
    let mut opens = Opens::own(&evidence);
    let receipt = built(&top, &inventory, "workspace", None, &evidence).unwrap();
    let opens = opens.counted();
    once(&receipt, &evidence, &opens, &JUDGED);
    assert_eq!(line(&receipt, &["selection", "unbound"]), "[]");
    assert_eq!(line(&receipt, &["selection", "credited"]), "false");
    let reason = line(&receipt, &["selection", "reason"]);
    assert!(
        reason.starts_with(r#""--list lists "#)
            && reason.ends_with(r#" before any Running header""#),
        "{reason}"
    );
    assert_eq!(line(&receipt, &["executed"]), r#"["a::one", "a::two"]"#);
}

fn names(value: &Value, path: &[&str]) -> Vec<String> {
    match at(value, path) {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(name) => name.to_str().unwrap().to_owned(),
                other => panic!("{other:?} is no name"),
            })
            .collect(),
        other => panic!("{other:?} is no list"),
    }
}

const LOOM_HEADER: &str =
    "     Running unittests src/lib.rs (/tmp/loom-target/release/deps/kestrike-9b91aa9cade47514)";

/// `LoomRun` holds libtest output synthesized from the committed `credit_model` inventory.
struct LoomRun {
    list: String,
    ignored: String,
    run: String,
    passed: Vec<String>,
}

fn loom_run(top: &Path) -> LoomRun {
    let [inventory, registry, catalog] = COMMITTED.map(|name| top.join(name));
    let declared = selector::load_inventory(&inventory, &registry, &catalog).unwrap();
    let tests = names(&declared, &["loom", "credit_model", "tests"]);
    let ignored = names(&declared, &["loom", "credit_model", "ignored"]);
    let listing = |names: &[String]| {
        let mut text = format!("{LOOM_HEADER}\n");
        text.extend(names.iter().map(|name| format!("{name}: test\n")));
        let plural = if names.len() == 1 { "" } else { "s" };
        text + &format!("\n{} test{plural}, 0 benchmarks\n", names.len())
    };
    let mut passed: Vec<String> = tests
        .iter()
        .filter(|name| !ignored.contains(name))
        .cloned()
        .collect();
    let mut run = format!("{LOOM_HEADER}\n\nrunning {} tests\n", tests.len());
    run.extend(passed.iter().map(|name| format!("test {name} ... ok\n")));
    run.extend(
        ignored
            .iter()
            .map(|name| format!("test {name} ... ignored\n")),
    );
    run += &format!(
        "\ntest result: ok. {} passed; 0 failed; {} ignored; 0 measured; 0 filtered out; finished in 0.79s\n",
        passed.len(),
        ignored.len()
    );
    passed.sort();
    assert!(!passed.is_empty());
    LoomRun {
        list: listing(&tests),
        ignored: listing(&ignored),
        run,
        passed,
    }
}

#[test]
fn a_judgment_that_reads_the_run_opens_each_judged_file_once() {
    let top = checkout();
    let loom = loom_run(&top);
    let planted = Planted::new(&[
        ("report.json", CREDITED),
        ("run.txt", &loom.run),
        ("list.txt", &loom.list),
        ("ignored.txt", &loom.ignored),
        ("exit.txt", "0\n"),
    ]);
    let evidence = planted.evidence();
    let committed = read_json(&top.join(COMMITTED[0])).unwrap();
    let mut opens = Opens::own(&evidence);
    let receipt = built(&top, &committed, "loom", Some("credit_model"), &evidence).unwrap();
    let opens = opens.counted();
    once(&receipt, &evidence, &opens, &JUDGED);
    assert_eq!(line(&receipt, &["selection", "unbound"]), "[]");
    assert_eq!(line(&receipt, &["selection", "reason"]), "null");
    assert_eq!(line(&receipt, &["selection", "credited"]), "true");
    assert_eq!(names(&receipt, &["executed"]), loom.passed);
}

fn fuzz_lane_with_loom_run(top: &Path) -> FuzzLane {
    let loom = loom_run(top);
    let lane = FuzzLane::honest();
    let frame = fs::read_to_string(lane.0.0.join("run.txt")).unwrap();
    lane.write("run.txt", &format!("{frame}{}", loom.run));
    lane.write("list.txt", &loom.list);
    lane.write("ignored.txt", &loom.ignored);
    lane.write("exit.txt", "0\n");
    lane
}

#[test]
fn a_fuzz_lane_under_a_selection_job_s_name_is_judged_over_its_run() {
    let top = checkout();
    let declared = format!(r#"{{"qualified": {{"loom": {{"rows": {FUZZ_ROWS}}}}}}}"#);
    let inventory = json::parse(&declared).unwrap();
    let lane = fuzz_lane_with_loom_run(&top);
    let evidence = &lane.0.0;
    let receipt = built(&top, &inventory, "loom", Some("credit_model"), evidence).unwrap();
    assert_eq!(line(&receipt, &["completion"]), r#""completed""#);
    assert_eq!(line(&receipt, &["tool", "name"]), r#""cargo fuzz""#);
    assert_eq!(line(&receipt, &["executions"]), "500");
    assert_eq!(line(&receipt, &["selection", "unbound"]), "[]");
    assert_eq!(line(&receipt, &["selection", "cfg"]), r#""loom""#);
    assert_eq!(line(&receipt, &["selection", "reason"]), "null");
    assert_eq!(line(&receipt, &["selection", "credited"]), "true");
    assert_eq!(line(&receipt, &["executed"]), "[]");
    for name in JUDGED {
        let held = python::hexdigest(&fs::read(evidence.join(name)).unwrap());
        assert_eq!(line(&receipt, &["inputs", name]), format!("{held:?}"));
    }
    // The job name determines whether the selection judge evaluates the fuzz lane.
    let declared = format!(r#"{{"qualified": {{"fuzz": {{"rows": {FUZZ_ROWS}}}}}}}"#);
    let inventory = json::parse(&declared).unwrap();
    let receipt = built(&top, &inventory, "fuzz", None, evidence).unwrap();
    assert_eq!(line(&receipt, &["completion"]), r#""completed""#);
    assert!(
        matches!(at(&receipt, &["selection"]), Value::Object(selection)
        if selection.get("unbound").is_none())
    );
}

const FUZZ_LOGS: [&str; 8] = [
    "run.txt",
    "campaign.txt",
    "record.txt",
    "wire.txt",
    "campaign-seeded.txt",
    "record-seeded.txt",
    "wire-seeded.txt",
    "campaign-control.txt",
];

#[test]
fn a_completed_fuzz_lane_opens_each_raw_log_once_for_its_completion_its_selection_and_its_digest() {
    let top = checkout();
    let lane = fuzz_lane_with_loom_run(&top);
    let evidence = &lane.0.0;
    // The `loom` selection cfg makes selection and fuzz completion share `run.txt`.
    let lanes = [
        ("fuzz", None, &["exit.txt"][..], "false"),
        ("loom", Some("credit_model"), &JUDGED[..], "true"),
    ];
    for (job, module, judged, credited) in lanes {
        let declared = format!(r#"{{"qualified": {{"{job}": {{"rows": {FUZZ_ROWS}}}}}}}"#);
        let inventory = json::parse(&declared).unwrap();
        let mut opens = Opens::own(evidence);
        let receipt = built(&top, &inventory, job, module, evidence).unwrap();
        let opens = opens.counted();
        assert_eq!(line(&receipt, &["completion"]), r#""completed""#, "{job}");
        assert_eq!(line(&receipt, &["executions"]), "500", "{job}");
        let selected = line(&receipt, &["selection", "credited"]);
        assert_eq!(selected, credited, "{job}");
        once(&receipt, evidence, &opens, &FUZZ_LOGS);
        once(&receipt, evidence, &opens, judged);
    }
}

fn bound(inputs: &Value, names: &[&str]) -> Vec<Option<String>> {
    let Value::Object(inputs) = inputs else {
        panic!("{inputs:?} is no object");
    };
    names
        .iter()
        .map(|name| inputs.get(name).map(json::line))
        .collect()
}

#[test]
fn a_completed_fuzz_lane_binds_each_raw_log_its_completion_judged_under_every_job_s_name() {
    let top = checkout();
    let lane = FuzzLane::honest();
    lane.write("exit.txt", "0\n");
    let evidence = &lane.0.0;
    let read: Vec<Option<String>> = FUZZ_LOGS
        .iter()
        .map(|name| python::hexdigest(&fs::read(evidence.join(name)).unwrap()))
        .map(|digest| Some(format!("{digest:?}")))
        .collect();
    for job in ["fuzz", "sweep", "miri", "qemu", "asan"] {
        let declared = format!(
            r#"{{"qualified": {{"{job}": {{"rows": {FUZZ_ROWS}}}}}, "miri": {{"controls": []}}}}"#
        );
        let inventory = json::parse(&declared).unwrap();
        let receipt = built(&top, &inventory, job, None, evidence).unwrap();
        assert_eq!(line(&receipt, &["completion"]), r#""completed""#, "{job}");
        assert_eq!(bound(at(&receipt, &["inputs"]), &FUZZ_LOGS), read, "{job}");
    }
}

#[test]
fn a_log_read_through_held_is_bound_by_its_record_whatever_stands_at_its_name_afterwards() {
    let logs = [
        ("campaign.txt", "fuzz: campaign\n"),
        ("wire.txt", "fuzz: wire\n"),
        ("record.txt", "fuzz: record\n"),
    ];
    let planted = Planted::new(&logs);
    let evidence = planted.evidence();
    let mut held = Held::new(&evidence);
    for (name, text) in logs {
        assert_eq!(held.bytes(name).unwrap().as_deref(), Some(text.as_bytes()));
    }
    assert_eq!(held.bytes("campaign-control.txt").unwrap(), None);
    fs::remove_file(evidence.join("campaign.txt")).unwrap();
    fs::remove_file(evidence.join("wire.txt")).unwrap();
    fs::create_dir(evidence.join("wire.txt")).unwrap();
    fs::write(evidence.join("record.txt"), "fuzz: another record\n").unwrap();
    fs::write(
        evidence.join("campaign-control.txt"),
        "fuzz: a late control\n",
    )
    .unwrap();
    let (job, revision, ci) = (Text::from("fuzz"), Text::from("r1"), ci_of(|_| None));
    let lane = LaneRun {
        top: &planted.scratch.0,
        inventory: &planted.inventory,
        job: &job,
        module: None,
        revision: &revision,
        ci: &ci,
    };
    let inputs = Value::Object(digests(&lane, &mut held, true).unwrap());
    let names = [
        "campaign.txt",
        "wire.txt",
        "record.txt",
        "campaign-control.txt",
    ];
    let read = logs.map(|(_, text)| Some(format!("{:?}", python::hexdigest(text.as_bytes()))));
    assert_eq!(bound(&inputs, &names), [&read[..], &[None]].concat());
}

#[test]
fn a_fuzz_log_keeps_the_digest_of_the_bytes_its_completion_read() {
    let frame = "INFO: seed corpus: files: 3 min: 1b max: 9b\nDone 500 runs in 60 second(s)\n";
    let planted = Planted::new(&[("run.txt", frame), ("wire.txt", "fuzz: wire\n")]);
    let evidence = planted.evidence();
    let mut held = Held::new(&evidence);
    let mut logs = FuzzLogs {
        held: &mut held,
        keep: true,
        frame: None,
    };
    assert_eq!(&*logs.read("run.txt", 1 << 20).unwrap(), frame.as_bytes());
    assert_eq!(&*logs.read("wire.txt", 1 << 20).unwrap(), b"fuzz: wire\n");
    fs::write(evidence.join("record.txt"), "fuzz: record\n").unwrap();
    assert!(logs.read("record.txt", 4).is_err());
    let gone = logs.read("campaign.txt", 1 << 20).unwrap_err().to_string();
    assert!(gone.contains("campaign.txt"), "{gone}");
    // The overwrites distinguish a digest of the completion's input from a digest of the
    // replacement bytes.
    fs::write(evidence.join("run.txt"), frame.replace("500", "900")).unwrap();
    fs::write(evidence.join("wire.txt"), "fuzz: other\n").unwrap();
    let mut opens = Opens::own(&evidence);
    for name in ["run.txt", "wire.txt"] {
        let fault = logs.read(name, 1 << 20).unwrap_err().to_string();
        assert_eq!(
            fault,
            format!("Crash: the receipt reads {name} for its content a second time")
        );
    }
    assert_eq!(opens.counted(), BTreeMap::new());
    assert_eq!(logs.frame.as_deref(), Some(frame.as_bytes()));
    for (name, read) in [
        ("run.txt", frame),
        ("wire.txt", "fuzz: wire\n"),
        ("record.txt", "fuzz: record\n"),
    ] {
        let digest = python::hexdigest(read.as_bytes());
        assert_eq!(
            held.digest(name).unwrap(),
            Some(Value::String(digest.as_str().into())),
            "{name}"
        );
    }
}

#[test]
fn a_name_read_for_its_content_keeps_its_first_digest_and_is_read_no_second_time() {
    let planted = Planted::new(&[("run.txt", RUN)]);
    let evidence = planted.evidence();
    let mut held = Held::new(&evidence);
    assert_eq!(
        held.bytes("run.txt").unwrap().as_deref(),
        Some(RUN.as_bytes())
    );
    assert_eq!(held.bytes("exit.txt").unwrap(), None);
    // Another run replaces the one read, and the absent exit code appears.
    fs::write(evidence.join("run.txt"), RUN.replace("a::two", "a::six")).unwrap();
    fs::write(evidence.join("exit.txt"), "0\n").unwrap();
    let mut opens = Opens::own(&evidence);
    for name in ["run.txt", "exit.txt"] {
        let fault = held.bytes(name).unwrap_err().to_string();
        assert_eq!(
            fault,
            format!("Crash: the receipt reads {name} for its content a second time")
        );
        assert!(held.text(name).is_err() && held.selected(name).is_err());
    }
    let first = python::hexdigest(RUN.as_bytes());
    for _ in 0..2 {
        assert_eq!(
            held.digest("run.txt").unwrap(),
            Some(Value::String(first.as_str().into()))
        );
        assert_eq!(held.digest("exit.txt").unwrap(), None);
    }
    assert_eq!(opens.counted(), BTreeMap::new());
    // A name first asked for its digest is read then, once.
    fs::write(evidence.join("pins.txt"), "rustc 1.99.0\n").unwrap();
    let pins = python::hexdigest(b"rustc 1.99.0\n");
    assert_eq!(
        held.digest("pins.txt").unwrap(),
        Some(Value::String(pins.as_str().into()))
    );
    fs::write(evidence.join("pins.txt"), "rustc 1.98.0\n").unwrap();
    assert_eq!(
        held.digest("pins.txt").unwrap(),
        Some(Value::String(pins.as_str().into()))
    );
}

#[test]
fn a_fifo_at_a_committed_file_s_path_is_a_fault_with_no_wait_for_a_writer() {
    let planted = Planted::new(&[("report.json", CREDITED), ("run.txt", RUN)]);
    let path = planted.scratch.0.join(COMMITTED[2]);
    fs::remove_file(&path).unwrap();
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that lives for the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (answer, answered) = mpsc::channel();
    let (top, inventory, evidence) = (
        planted.scratch.0.clone(),
        planted.inventory.clone(),
        planted.evidence(),
    );
    thread::spawn(move || {
        answer
            .send(built(&top, &inventory, "campaigns", None, &evidence))
            .ok();
    });
    let receipt = answered.recv_timeout(Duration::from_secs(20));
    if receipt.is_err() {
        // A writer's open ends the wait of a reader that blocks in its own open.
        File::options().write(true).open(&path).ok();
    }
    assert_eq!(
        receipt.expect("the read waits for no writer"),
        Err(format!(
            "ValueError: {}: it is no regular file",
            path.display()
        ))
    );
}

#[test]
fn a_run_that_is_no_utf_8_is_a_tool_failure_that_binds_the_digest_of_its_bytes() {
    let run = [b'o', b'k', 0xff, b'\n'];
    let planted = Planted::new(&[("report.json", CREDITED)]);
    fs::write(planted.evidence().join("run.txt"), run).unwrap();
    let receipt = planted.receipt("campaigns").unwrap();
    assert_eq!(line(&receipt, &["completion"]), r#""tool failure""#);
    let detail = line(&receipt, &["detail"]);
    assert!(
        detail.starts_with(r#""unreadable input "#)
            && detail.contains("run.txt: invalid utf-8 sequence"),
        "{detail}"
    );
    assert_eq!(line(&receipt, &["executed"]), "[]");
    let held = python::hexdigest(&run);
    assert_eq!(line(&receipt, &["inputs", "run.txt"]), format!("{held:?}"));
}

#[test]
fn declared_lanes_are_the_selector_s_lists_and_fault_on_a_malformed_qualified_entry() {
    let inventory = r#"{"qualified": {"zeta": {"target": "unit"}, "omega": {}, "mid": {"target": null}, "alpha": {"rows": []}}}"#;
    let inventory = json::parse(inventory).unwrap();
    let names = |targeted: bool| -> Vec<String> {
        let lanes = declared_lanes(&inventory, targeted).unwrap();
        lanes.iter().map(|lane| lane.to_string()).collect()
    };
    let listed = |lanes: &[Text]| -> Vec<String> { lanes.iter().map(Text::to_string).collect() };
    let lanes = crate::selector::qualified_lanes(&inventory);
    assert_eq!(names(true), ["zeta", "mid"]);
    assert_eq!(names(false), ["omega", "alpha"]);
    assert_eq!(names(true), listed(&lanes.tests));
    assert_eq!(names(false), listed(&lanes.fuzz));
    for (inventory, fault) in [
        ("[]", "TypeError: a list holds no member 'qualified'"),
        ("{}", "KeyError: 'qualified'"),
        (
            r#"{"qualified": []}"#,
            "AttributeError: the inventory's qualified lanes are no object",
        ),
        (
            r#"{"qualified": {"a": {}, "b": 1, "c": 2}}"#,
            "TypeError: the qualified lane 'b' is no object",
        ),
    ] {
        let inventory = json::parse(inventory).unwrap();
        for targeted in [true, false] {
            let refused = declared_lanes(&inventory, targeted).map(|_| ());
            assert_eq!(refused.unwrap_err().to_string(), fault, "{targeted}");
        }
    }
}

const NO_PYTHON: &str =
    "     Running unittests src/lib.rs (target/debug/deps/no_python-0123456789abcdef)";

#[test]
fn a_judgment_under_the_ordinary_cfg_reads_each_outcome_record_once_and_binds_its_digest() {
    let run = format!(
        "{NO_PYTHON}\n\nrunning 2 tests\ntest a ... ok\ntest b ... outok\n\ntest result: ok. \
         2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
    );
    let list = format!("{NO_PYTHON}\na: test\nb: test\n\n2 tests, 0 benchmarks\n");
    let ignored = format!("{NO_PYTHON}\n\n0 tests, 0 benchmarks\n");
    let record = "no_python-0123456789abcdef.31.outcomes";
    let files = [
        ("run.txt", run.as_str()),
        ("list.txt", list.as_str()),
        ("ignored.txt", ignored.as_str()),
        (record, "ok a\nok b\n"),
    ];
    let words =
        |words: &[&str]| -> Vec<Text> { words.iter().map(|word| Text::from(*word)).collect() };
    let ordinary = words(&["--cfg=ordinary", "--crate=no-python", "--today=2026-01-01"]);
    let loom = words(&["--cfg=loom", "--module=credit_model", "--today=2026-01-01"]);
    let judged = |files: Files<'_>, cfg: &[Text]| {
        let planted = Planted::new(files);
        let evidence = planted.evidence();
        let mut held = Held::new(&evidence);
        let run = held.selected("run.txt").unwrap();
        let judged = super::judged_selection(&checkout(), cfg, &mut held, run.as_ref(), Some("0"));
        let judged = judged.unwrap();
        assert_eq!(judged.unbound, Vec::<Text>::new());
        let report = Value::Object(judged.report.expect("the judge wrote a report"));
        let bound = held.digests.get(record).map(json::line);
        (report, judged.summaries.map(Value::Object), bound)
    };
    let (report, summaries, bound) = judged(&files, &ordinary);
    assert_eq!(line(&report, &["reason"]), "null");
    assert_eq!(line(&report, &["code"]), "0");
    assert_eq!(
        line(&report, &["targets", "no_python", "unread_lines"]),
        "1"
    );
    let passed = names(&summaries.expect("the run parsed"), &["no_python", "ok"]);
    assert_eq!(passed, ["a", "b"]);
    let digest = python::hexdigest(b"ok a\nok b\n");
    assert_eq!(bound, Some(format!("{digest:?}")));

    let (report, _, bound) = judged(&files[..3], &ordinary);
    let counted = r#""no_python reports 1 executed outcomes for a summary of 2""#;
    assert_eq!(line(&report, &["reason"]), counted);
    assert_eq!(bound, None);

    let (report, _, bound) = judged(&files, &loom);
    assert_eq!(line(&report, &["credited"]), "false");
    assert_eq!(bound, None);
}

/// A judged document whose parse finds no room is a crash of the read, which names the
/// reservation, and no judge that wrote another document. `written` is the one reader of what
/// the selection judge wrote. The document holds a summary whose `ok` names are 16,384 texts.
/// Under the thread's limit the reader is refused the one reservation that takes the array
/// past 4,096 values, room for one more value, and with the limit lifted the same document is
/// the judgment. The control is a document that is no JSON ahead of its wide array, which is
/// the fault of a judge that wrote no judged document under the limit, on no refused request,
/// and without it. A reader on the parser that takes no refusal ends the test executable at
/// the refused reservation, through the allocation error handler. The crash carries the mark
/// of a refused reservation (`Fault::found_no_room`) and the control's fault carries none; a
/// reader that builds its crash with no mark fails.
#[test]
fn a_judged_document_whose_parse_finds_no_room_is_a_crash_of_the_read_and_no_other_document() {
    use crate::heap::{limited, refusals};
    use crate::verify_receipts::test_support::{ROOM, WIDE, no_room, wide};

    let document = |first: &str| {
        format!(
            r#"{{"report": {{"credited": true}}, "summaries": {{"lib": {{"ok": {}}}}}}}"#,
            wide(first, r#""a""#)
        )
    };
    let read = |written: &str| {
        let judged = super::written(written.as_bytes());
        let counted = |judged: super::Judged| {
            let summaries = judged.summaries.expect("the document holds summaries");
            names(&Value::Object(summaries), &["lib", "ok"]).len()
        };
        judged
            .map(counted)
            .map_err(|fault| (fault.to_string(), fault.found_no_room()))
    };

    let valid = document(r#""a""#);
    let fault = format!(
        "Crash: the selection judge wrote a document whose read found no room: {}",
        no_room(&valid)
    );
    let under = refusals(|| limited(ROOM, || read(&valid)));
    assert_eq!(under, (Err((fault, true)), 1));
    assert_eq!(read(&valid), Ok(WIDE));

    let no_json = document("nope");
    let blamed = "ValueError: the selection judge wrote no judged document".to_owned();
    let blamed = Err((blamed, false));
    let under = refusals(|| limited(ROOM, || read(&no_json)));
    assert_eq!(under, (blamed.clone(), 0));
    assert_eq!(read(&no_json), blamed);
}

/// An embedded record whose parse finds no room is the fault of that read, and no record the
/// lane lacks. The enveloped lane's `qualified.json` holds an array of 16,384 numbers. Under
/// the thread's limit the reader is refused the one reservation that takes the array past
/// 4,096 values, room for one more value, and the receipt ends with the crash that names the
/// file and that reservation. With the limit lifted the same record stands in the receipt. A
/// receipt that takes every crash of the parse as a record it refuses is built under the
/// limit with a null `qualified`.
#[test]
fn an_embedded_record_whose_parse_finds_no_room_is_the_fault_of_the_read_and_no_null_record() {
    use crate::heap::{limited, refusals};
    use crate::verify_receipts::test_support::{ROOM, WIDE, no_room, wide};

    let record = format!(r#"{{"samples": {}}}"#, wide("0", "0"));
    let planted = Planted::new(&[("qualified.json", &record)]);
    let embedded = || {
        let receipt = planted.receipt("asan");
        receipt.map(|receipt| match at(&receipt, &["qualified"]) {
            Value::Null => None,
            record => crate::python::len(at(record, &["samples"])),
        })
    };
    let fault = format!(
        "Crash: unreadable {}: {}",
        planted.evidence().join("qualified.json").display(),
        no_room(&record)
    );
    assert_eq!(refusals(|| limited(ROOM, embedded)), (Err(fault), 1));
    assert_eq!(embedded(), Ok(Some(WIDE)));
}
