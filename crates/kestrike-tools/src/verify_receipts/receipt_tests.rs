//! Each case plants one lane's evidence in a scratch directory and reads the receipt
//! `build_receipt` derives from it. `planted` uses a small inventory and a scratch checkout;
//! the cases that run the selection judge use the checkout this crate stands in.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{COMMITTED, LaneRun, build_receipt, ci_of, declared_lanes, selection_args};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::verify_receipts::shared::read_json;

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

#[test]
fn a_linked_evidence_file_and_a_report_that_is_no_object_are_faults() {
    for name in ["exit.txt", "failure.txt", "pins.txt", "run.txt"] {
        let planted = Planted::new(&[("report.json", CREDITED), ("elsewhere", "0")]);
        let evidence = planted.evidence();
        symlink(evidence.join("elsewhere"), evidence.join(name)).unwrap();
        let fault = planted.receipt("campaigns").unwrap_err();
        assert!(fault.contains(name), "{name}: {fault}");
    }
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
