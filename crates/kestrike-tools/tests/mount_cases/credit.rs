use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::{hexdigest, repr};

use super::{Ran, Scratch, body, declaration, lane_script, listed, passed, ran, top};

const INTERPRETER: &str = "/usr/bin/python3";
const VERIFIER: &str = "scripts/verify-receipts.py";
const UNBOUND: &str = "unheld.txt cannot be read for the run of the cases that mount outside the hold: the \
                       evidence holds no bytes of a digest the receipt names for it";
const CHANGED: &str = "unheld.txt changed since the receipt or is missing";

const BUILDER: &str = "\
import importlib.util, shutil, sys
spec = importlib.util.spec_from_file_location('receipt_cases', sys.argv[1])
cases = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cases)
shutil.copytree(cases.complete_evidence('workspace'), sys.argv[2])
print(cases.REVISION)
print(cases.RUN)
";

const DRIVER: &str = "\
import importlib.util, sys
spec = importlib.util.spec_from_file_location('verify_receipts', sys.argv[1])
verify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify)
if sys.argv[2]:
    verify.LANE_SCRIPT = open(sys.argv[2], encoding='utf-8').read()
verify.admit = lambda *args, **kwargs: []
verify.census_judgment = lambda *args, **kwargs: ([], [])
sys.exit(verify.main(sys.argv[3:]))
";

type Credit<'c> = &'c dyn Fn(&Bench) -> Report;
type Change<'c> = &'c dyn Fn(&Path);

struct Bench {
    scratch: Scratch,
    revision: String,
    run: String,
    made: usize,
}

struct Report {
    code: Option<i32>,
    report: Value,
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("the object holds {key}: {value:?}")),
        other => panic!("{other:?} is no object"),
    }
}

fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_str().expect("the text is UTF-8").to_owned(),
        other => panic!("{other:?} is no string"),
    }
}

impl Report {
    fn completion(&self) -> String {
        string(member(&self.report, "completion"))
    }

    fn refusals(&self) -> &[Value] {
        match member(&self.report, "refusals") {
            Value::Array(refusals) => refusals,
            other => panic!("{other:?} is no list"),
        }
    }

    fn codes(&self) -> Vec<String> {
        let mut codes: Vec<String> = self
            .refusals()
            .iter()
            .map(|refusal| string(member(refusal, "code")))
            .collect();
        codes.sort();
        codes.dedup();
        codes
    }

    fn reasons(&self, code: &str) -> Vec<String> {
        self.refusals()
            .iter()
            .filter(|refusal| string(member(refusal, "code")) == code)
            .filter(|refusal| *member(refusal, "record") == Value::Null)
            .map(|refusal| string(member(refusal, "reason")))
            .collect()
    }
}

impl Bench {
    fn new() -> Self {
        let scratch = Scratch::new();
        let mut command = Command::new(INTERPRETER);
        command
            .args(["-I", "-B", "-c", BUILDER])
            .arg(top().join("scripts/test-verify-receipts.py"))
            .arg(scratch.0.join("built"))
            .current_dir(top())
            .env_remove("GITHUB_STEP_SUMMARY");
        let built = ran(&mut command, &scratch.0);
        assert_eq!(built.code, Some(0), "{}{}", built.out, built.err);
        let mut lines = built.out.lines();
        let mut word = || {
            lines
                .next()
                .expect("the builder prints two lines")
                .to_owned()
        };
        let (revision, run) = (word(), word());
        Self {
            scratch,
            revision,
            run,
            made: 0,
        }
    }

    fn evidence(&mut self) -> PathBuf {
        self.made += 1;
        let evidence = self
            .scratch
            .0
            .join(format!("copy-{}", self.made))
            .join("evidence");
        fs::create_dir_all(&evidence).expect("the copy's directory is made");
        for entry in fs::read_dir(self.scratch.0.join("built")).expect("the built evidence lists") {
            let entry = entry.expect("an entry of the built evidence reads");
            fs::copy(entry.path(), evidence.join(entry.file_name())).expect("a file is copied");
        }
        evidence
    }

    fn report(&self, mut command: Command, evidence: &Path) -> Report {
        command
            .current_dir(top())
            .env("GITHUB_RUN_ID", &self.run)
            .env("GITHUB_RUN_ATTEMPT", "1")
            .env_remove("GITHUB_STEP_SUMMARY");
        let Ran { code, out, err } = ran(
            &mut command,
            evidence.parent().expect("a copy has a parent"),
        );
        let line = out
            .lines()
            .next()
            .unwrap_or_else(|| panic!("no report: {err}"));
        let report = json::parse(line).unwrap_or_else(|error| panic!("{error}: {line}\n{err}"));
        Report { code, report }
    }

    fn driven(&self, lane: Option<&Path>, evidence: &Path, words: &[&str]) -> Report {
        let mut command = Command::new(INTERPRETER);
        command
            .args(["-I", "-B", "-c", DRIVER])
            .arg(top().join(VERIFIER))
            .arg(lane.map_or_else(PathBuf::new, Path::to_path_buf))
            .args(words)
            .args([
                "--job",
                "workspace",
                "--revision",
                &self.revision,
                "--evidence",
            ])
            .arg(evidence);
        self.report(command, evidence)
    }

    fn direct(&self, lane: Option<&Path>, evidence: &Path) -> Report {
        self.driven(lane, evidence, &["credit"])
    }

    fn saved(&self, lane: Option<&Path>, evidence: &Path) -> Report {
        let receipt = evidence.join("receipt.json");
        let receipt = receipt.to_str().expect("a scratch path is UTF-8");
        self.driven(
            lane,
            evidence,
            &["credit", "--read-only", "--receipt", receipt],
        )
    }

    fn imported(&self, lane: Option<&Path>, evidence: &Path) -> Report {
        let written = self.driven(lane, evidence, &["receipt"]);
        assert_eq!(written.code, Some(0), "{:?}", written.report);
        self.saved(lane, evidence)
    }
}

fn output(outcomes: &[String], bodies: &[String]) -> String {
    let mut text = format!(
        "     Running unittests src/lib.rs (target/debug/deps/kestrike-0123456789abcdef)\n\nrunning {} tests\n",
        outcomes.len()
    );
    for outcome in outcomes {
        text.push_str(&format!("test {outcome}\n"));
    }
    text.push_str("\nsuccesses:\n\n");
    for case in bodies {
        text.push_str(&format!("---- {case} stdout ----\n{}\n\n", body(case)));
    }
    text.push_str("\nsuccesses:\n");
    for case in bodies {
        text.push_str(&format!("    {case}\n"));
    }
    text.push_str("\ntest result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 11501 filtered out; finished in 0.13s\n");
    text
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    repr(&Value::Array(
        items
            .into_iter()
            .map(|item| Value::String(item.into()))
            .collect(),
    ))
}

fn gap(cases: &[String], outcomes: &[String], bodies: &[String]) -> String {
    let found = outcomes
        .iter()
        .map(|outcome| format!("test {outcome}"))
        .chain(bodies.iter().map(|case| body(case)));
    format!(
        "unheld.txt holds the outcome and body lines {}, not one passing outcome line and one body line of each \
         of {} outside the hold",
        list(found),
        list(cases.iter().cloned())
    )
}

fn cases() -> Vec<String> {
    let cases = listed(&lane_script());
    assert_eq!(cases.len(), 5, "{cases:?}");
    cases
}

fn passing(cases: &[String]) -> Vec<String> {
    cases.iter().map(|case| format!("{case} ... ok")).collect()
}

fn bound(evidence: &Path) -> Option<String> {
    let receipt = fs::read_to_string(evidence.join("receipt.json")).expect("the receipt reads");
    let receipt = json::parse(&receipt).expect("the receipt is JSON");
    match member(&receipt, "inputs") {
        Value::Object(inputs) => inputs.get("unheld.txt").map(string),
        other => panic!("{other:?} is no object"),
    }
}

fn assert_refused(bench: &mut Bench, name: &str, data: &[u8], holds: &dyn Fn(&str) -> bool) {
    let evidence = bench.evidence();
    fs::write(evidence.join("unheld.txt"), data).expect("unheld.txt is written");
    let paths: [(&str, Credit<'_>); 2] = [
        ("direct", &|bench| bench.direct(None, &evidence)),
        ("import", &|bench| bench.imported(None, &evidence)),
    ];
    for (path, credit) in paths {
        let report = credit(bench);
        assert_eq!(
            (report.code, report.completion(), report.codes()),
            (
                Some(1),
                "completed".to_owned(),
                vec!["missing-result".to_owned()]
            ),
            "{name} on the {path} path: {:?}",
            report.report
        );
        let reasons = report.reasons("missing-result");
        assert!(
            reasons.len() == 1 && holds(&reasons[0]),
            "{name} on the {path} path: {reasons:?}"
        );
        assert_eq!(
            bound(&evidence),
            Some(hexdigest(data)),
            "{name} on the {path} path"
        );
    }
}

fn assert_refused_as(
    bench: &mut Bench,
    cases: &[String],
    name: &str,
    outcomes: &[String],
    bodies: &[String],
) {
    let reason = gap(cases, outcomes, bodies);
    assert_refused(bench, name, output(outcomes, bodies).as_bytes(), &|found| {
        found == reason
    });
}

#[test]
fn the_five_case_output_credits_on_each_path_and_the_receipt_binds_it() {
    let cases = cases();
    let mut bench = Bench::new();
    let evidence = bench.evidence();
    let green = output(&passing(&cases), &cases);
    fs::write(evidence.join("unheld.txt"), &green).expect("unheld.txt is written");
    for (path, report) in [
        ("direct", bench.direct(None, &evidence)),
        ("import", bench.imported(None, &evidence)),
    ] {
        assert_eq!(
            (report.code, report.refusals().len()),
            (Some(0), 0),
            "{path}: {:?}",
            report.report
        );
        assert_eq!(report.completion(), "completed", "{path}");
    }
    assert_eq!(bound(&evidence), Some(hexdigest(green.as_bytes())));
    for case in &cases {
        for line in [passed(case), body(case)] {
            assert_eq!(
                green.lines().filter(|found| *found == line).count(),
                1,
                "{line}"
            );
        }
    }
}

#[test]
fn the_verifier_started_as_a_process_credits_the_built_evidence_on_each_path() {
    let mut bench = Bench::new();
    let evidence = bench.evidence();
    let started = |more: &[&str]| {
        let mut command = Command::new("python3");
        command
            .arg(top().join(VERIFIER))
            .args([
                "credit",
                "--job",
                "workspace",
                "--revision",
                &bench.revision,
                "--evidence",
            ])
            .arg(&evidence)
            .args(more);
        bench.report(command, &evidence)
    };
    let direct = started(&[]);
    assert_eq!(
        (direct.code, direct.refusals().len()),
        (Some(0), 0),
        "{:?}",
        direct.report
    );
    let receipt = evidence.join("receipt.json");
    let saved = started(&[
        "--read-only",
        "--receipt",
        receipt.to_str().expect("a scratch path is UTF-8"),
    ]);
    assert_eq!(
        (saved.code, saved.refusals().len()),
        (Some(0), 0),
        "{:?}",
        saved.report
    );
    let held = fs::read(evidence.join("unheld.txt")).expect("unheld.txt reads");
    assert_eq!(bound(&evidence), Some(hexdigest(&held)));
}

fn assert_the_altered_lines_of_case_are_refused(index: usize) {
    let cases = cases();
    let mut bench = Bench::new();
    let case = &cases[index];
    let others: Vec<String> = cases
        .iter()
        .filter(|other| *other != case)
        .cloned()
        .collect();
    let rows: [(&str, Option<String>, &[String]); 5] = [
        ("no outcome line", None, &cases),
        (
            "another name",
            Some("bind::another::case ... ok".to_owned()),
            &cases,
        ),
        ("ignored", Some(format!("{case} ... ignored")), &cases),
        ("failed", Some(format!("{case} ... FAILED")), &cases),
        ("no body line", Some(format!("{case} ... ok")), &others),
    ];
    for (name, outcome, bodies) in rows {
        let mut outcomes = passing(&cases);
        match outcome {
            Some(outcome) => outcomes[index] = outcome,
            None => drop(outcomes.remove(index)),
        }
        assert_refused_as(&mut bench, &cases, name, &outcomes, bodies);
    }
}

#[test]
fn the_first_listed_case_s_missing_or_altered_line_is_refused_on_each_path() {
    assert_the_altered_lines_of_case_are_refused(0);
}

#[test]
fn the_second_listed_case_s_missing_or_altered_line_is_refused_on_each_path() {
    assert_the_altered_lines_of_case_are_refused(1);
}

#[test]
fn the_third_listed_case_s_missing_or_altered_line_is_refused_on_each_path() {
    assert_the_altered_lines_of_case_are_refused(2);
}

#[test]
fn the_fourth_listed_case_s_missing_or_altered_line_is_refused_on_each_path() {
    assert_the_altered_lines_of_case_are_refused(3);
}

#[test]
fn the_fifth_listed_case_s_missing_or_altered_line_is_refused_on_each_path() {
    assert_the_altered_lines_of_case_are_refused(4);
}

#[test]
fn a_second_an_extra_and_a_malformed_line_and_the_one_line_log_are_refused_on_each_path() {
    let cases = cases();
    let mut bench = Bench::new();
    let green = passing(&cases);
    let with = |more: &str| [&green[..], &[more.to_owned()]].concat();
    let mut worded = green.clone();
    worded[0].push_str(" (cached)");
    let twice = [&cases[..], &[cases[3].clone()]].concat();
    let rows: [(&str, &[String], &[String]); 6] = [
        ("a second outcome line", &with(&green[2]), &cases),
        ("a second body line", &green, &twice),
        (
            "another case's passing line",
            &with("bind::another::case ... ok"),
            &cases,
        ),
        ("the first case's passing line alone", &green[..1], &[]),
        ("a word behind a passing line", &worded, &cases),
        ("no line", &[], &[]),
    ];
    for (name, outcomes, bodies) in rows {
        assert_refused_as(&mut bench, &cases, name, outcomes, bodies);
    }
    let whole = output(&green, &cases);
    let returned: Vec<String> = green.iter().map(|outcome| format!("{outcome}\r")).collect();
    let returned_bodies: Vec<String> = cases.iter().map(|case| format!("{case}\r")).collect();
    let reason = gap(&cases, &returned, &returned_bodies);
    let bytes = whole.replace('\n', "\r\n");
    assert_refused(&mut bench, "carriage returns", bytes.as_bytes(), &|found| {
        found == reason
    });
    let mut bytes = whole.into_bytes();
    bytes.extend(b"\xff\n");
    let undecoded = "unheld.txt cannot be read for the run of the cases that mount outside the hold: 'utf-8' codec \
                     can't decode ";
    assert_refused(&mut bench, "bytes that are no UTF-8", &bytes, &|found| {
        found.starts_with(undecoded)
    });
    assert_refused(&mut bench, "an empty file", b"", &|found| {
        found == gap(&cases, &[], &[])
    });
}

#[test]
fn evidence_without_the_output_is_refused_on_each_path() {
    let mut bench = Bench::new();
    let evidence = bench.evidence();
    fs::remove_file(evidence.join("unheld.txt")).expect("unheld.txt is removed");
    for (path, report) in [
        ("direct", bench.direct(None, &evidence)),
        ("import", bench.imported(None, &evidence)),
    ] {
        assert_eq!(
            (report.code, report.completion(), report.codes()),
            (
                Some(1),
                "completed".to_owned(),
                vec!["missing-result".to_owned(), "unbound-input".to_owned()]
            ),
            "{path}: {:?}",
            report.report
        );
        let unbound = report.reasons("unbound-input");
        assert!(
            unbound.contains(&"the receipt binds no digest for unheld.txt".to_owned()),
            "{path}: {unbound:?}"
        );
        assert_eq!(report.reasons("missing-result"), [UNBOUND], "{path}");
    }
}

#[test]
fn an_output_changed_or_removed_behind_the_receipt_and_a_receipt_that_binds_none_are_refused_on_import()
 {
    let cases = cases();
    let kept = |evidence: &Path| {
        let mut text = fs::read_to_string(evidence.join("unheld.txt")).expect("unheld.txt reads");
        text.push_str("a line written behind the lane's read\n");
        for case in &cases {
            for line in [passed(case), body(case)] {
                assert_eq!(
                    text.lines().filter(|found| *found == line).count(),
                    1,
                    "{line}"
                );
            }
        }
        fs::write(evidence.join("unheld.txt"), text).expect("unheld.txt is written");
    };
    let removed = |evidence: &Path| {
        fs::remove_file(evidence.join("unheld.txt")).expect("unheld.txt is removed")
    };
    let unbound = |evidence: &Path| {
        let path = evidence.join("receipt.json");
        let mut receipt =
            json::parse(&fs::read_to_string(&path).expect("the receipt reads")).expect("JSON");
        let Value::Object(members) = &mut receipt else {
            panic!("the receipt is an object");
        };
        let Some(Value::Object(inputs)) = members.get_mut("inputs") else {
            panic!("the receipt holds inputs");
        };
        inputs
            .remove("unheld.txt")
            .expect("the receipt binds unheld.txt");
        fs::write(&path, json::line(&receipt)).expect("the receipt is written");
    };
    let rows: [(&str, Change<'_>, &str); 3] = [
        ("changed", &kept, CHANGED),
        ("removed", &removed, CHANGED),
        (
            "unbound",
            &unbound,
            "the receipt binds no digest for unheld.txt",
        ),
    ];
    let mut bench = Bench::new();
    for (name, change, reason) in rows {
        let evidence = bench.evidence();
        let honest = bench.imported(None, &evidence);
        assert_eq!(
            (honest.code, honest.refusals().len()),
            (Some(0), 0),
            "{name}: {:?}",
            honest.report
        );
        change(&evidence);
        let report = bench.saved(None, &evidence);
        assert_eq!(
            (report.code, report.codes()),
            (
                Some(1),
                vec!["missing-result".to_owned(), "unbound-input".to_owned()]
            ),
            "{name}: {:?}",
            report.report
        );
        assert!(
            report.reasons("unbound-input").contains(&reason.to_owned()),
            "{name}"
        );
        assert_eq!(report.reasons("missing-result"), [UNBOUND], "{name}");
    }
}

#[test]
fn a_list_that_is_not_five_cases_each_once_refuses_the_passing_output_on_each_path() {
    let script = lane_script();
    let cases = cases();
    let mut bench = Bench::new();
    let rows: [(&str, Option<Vec<String>>); 4] = [
        ("four", Some(cases[..4].to_vec())),
        (
            "six",
            Some([&cases[..], &["bind::another::case".to_owned()]].concat()),
        ),
        ("one twice", Some([&cases[..4], &cases[..1]].concat())),
        ("no list", None),
    ];
    for (name, names) in rows {
        let declared = names.as_ref().map_or_else(String::new, |names| {
            let lines: String = names.iter().map(|name| format!("  {name}\n")).collect();
            format!("MOUNT_CASES=(\n{lines})")
        });
        let evidence = bench.evidence();
        let lane = evidence
            .parent()
            .expect("a copy has a parent")
            .join("rust-lane.sh");
        fs::write(&lane, script.replacen(declaration(&script), &declared, 1))
            .expect("the lane's copy is written");
        let reason = format!(
            "scripts/rust-lane.sh lists {} as MOUNT_CASES, not five cases, each once, for unheld.txt to hold the run of",
            list(names.unwrap_or_default())
        );
        for (path, report) in [
            ("direct", bench.direct(Some(&lane), &evidence)),
            ("import", bench.imported(Some(&lane), &evidence)),
        ] {
            assert_eq!(
                (report.code, report.completion(), report.codes()),
                (
                    Some(1),
                    "completed".to_owned(),
                    vec!["missing-result".to_owned()]
                ),
                "{name} on the {path} path: {:?}",
                report.report
            );
            assert_eq!(
                report.reasons("missing-result"),
                std::slice::from_ref(&reason),
                "{name} on the {path} path"
            );
        }
    }
}
