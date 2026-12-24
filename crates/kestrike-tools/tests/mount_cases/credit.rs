//! Cases on how `verify-receipts credit` judges the workspace lane's `unheld.txt`. Each case plants
//! the stand-in checkout and the workspace evidence of the row `credit-workspace` of
//! `verify_receipts_replay/credit_replay_recorded.json`, puts the checkout's own `MOUNT_CASE`
//! declaration in the stand-in lane script, runs the built tools binary with the planted checkout
//! as its top, and reads the report of the direct path and of the imported one.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::{hexdigest, repr_3_9};

use super::{Scratch, declaration, lane_script, listed, made};
use crate::pre_push_checks::push::{BINARY, Tool, finished};

const RECORDED: &str = include_str!("../verify_receipts_replay/credit_replay_recorded.json");
const ROW: &str = "credit-workspace";
const LANE: &str = "scripts/rust-lane.sh";
const ONE: &str = "MOUNT_CASE=unit::two\n";
const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
const SEARCH: &str = "/usr/bin:/bin";
const CHANGED: &str = "unheld.txt changed since the receipt or is missing";
const NO_DIGEST: &str = "the receipt binds no digest for unheld.txt";

type Change<'c> = &'c dyn Fn(&Path);

fn members<'v>(value: &'v Value, what: &str) -> &'v Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{what} is no object: {other:?}"),
    }
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    members(value, key)
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}: {value:?}"))
}

fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_str().expect("the text is UTF-8").to_owned(),
        other => panic!("{other:?} is no string"),
    }
}

fn plant(root: &Path, files: &Object) {
    for (name, text) in files.iter() {
        let name = name.to_str().expect("a planted name is UTF-8");
        let path = root.join(name);
        if name.ends_with('/') {
            fs::create_dir_all(&path).expect("a planted directory is made");
            continue;
        }
        fs::create_dir_all(path.parent().expect("a planted file has a parent"))
            .expect("a planted file's directory is made");
        fs::write(&path, string(text)).expect("a planted file is written");
    }
}

struct Copy {
    checkout: PathBuf,
    evidence: PathBuf,
}

struct Bench {
    scratch: Scratch,
    recorded: Value,
    made: usize,
}

struct Report {
    code: Option<i32>,
    report: Value,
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
        Self {
            scratch: made(),
            recorded: json::parse(RECORDED).expect("the recorded rows are JSON"),
            made: 0,
        }
    }

    /// `copy` plants a checkout whose lane script holds `declared` where the recorded script
    /// holds [`ONE`], and the row's evidence beside it.
    fn copy(&mut self, declared: &str) -> Copy {
        self.made += 1;
        let root = self.scratch.0.join(format!("copy-{}", self.made));
        let (checkout, work) = (root.join("checkout"), root.join("work"));
        for directory in [&checkout, &work] {
            fs::create_dir_all(directory).expect("a copy's directory is made");
        }
        plant(
            &checkout,
            members(member(&self.recorded, "checkout"), "checkout"),
        );
        crate::verify_receipts_replay::manifests(&checkout)
            .expect("the checkout's crate gets its manifest");
        let lane = checkout.join(LANE);
        let script = fs::read_to_string(&lane).expect("the stand-in lane script reads");
        assert_eq!(script.matches(ONE).count(), 1, "{script}");
        let declared = format!("{declared}\nLIBRARY_TREE_PEAK_MIB=128\n");
        fs::write(&lane, script.replacen(ONE, &declared, 1))
            .expect("the stand-in lane script is written");
        let Value::Array(rows) = member(&self.recorded, "rows") else {
            panic!("the recorded rows are a list");
        };
        let row = rows
            .iter()
            .find(|row| string(member(row, "name")) == ROW)
            .expect("the recorded rows hold the complete workspace lane");
        plant(&work, members(member(row, "work"), "work"));
        let peak = work.join("e/peak-rss.txt");
        let recorded = fs::read_to_string(&peak).expect("the recorded peak record reads");
        assert_eq!(recorded, "replay-0a1b2c3d4e5f6a7b\texit 0\t32768\n");
        fs::write(&peak, "replay-0a1b2c3d4e5f6a7b\texit 0\t32768\t32768\n")
            .expect("the peak record takes its own figure");
        Copy {
            checkout,
            evidence: work.join("e"),
        }
    }

    /// `listing` is [`Bench::copy`] with the checkout's own declaration and `data` as `unheld.txt`.
    fn listing(&mut self, data: &[u8]) -> Copy {
        let copy = self.copy(declaration(&lane_script()));
        fs::write(copy.evidence.join("unheld.txt"), data).expect("unheld.txt is written");
        copy
    }

    fn run(copy: &Copy, words: &[&str]) -> Report {
        let child = Command::new(BINARY)
            .arg(&copy.checkout)
            .arg("verify-receipts")
            .args(words)
            .args(["--job", "workspace", "--revision", REVISION, "--evidence"])
            .arg(&copy.evidence)
            .env_clear()
            .env("PATH", SEARCH)
            .current_dir(&copy.checkout)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the tool starts");
        let run = finished(Tool::from(child));
        let line = run
            .stdout
            .lines()
            .next()
            .unwrap_or_else(|| panic!("no report: {}", run.stderr));
        let report =
            json::parse(line).unwrap_or_else(|error| panic!("{error}: {line}\n{}", run.stderr));
        Report {
            code: run.code,
            report,
        }
    }

    fn direct(copy: &Copy) -> Report {
        Self::run(copy, &["credit"])
    }

    fn saved(copy: &Copy) -> Report {
        let receipt = copy.evidence.join("receipt.json");
        let receipt = receipt.to_str().expect("a scratch path is UTF-8");
        Self::run(copy, &["credit", "--read-only", "--receipt", receipt])
    }

    fn imported(copy: &Copy) -> Report {
        let written = Self::run(copy, &["receipt"]);
        assert_eq!(written.code, Some(0), "{:?}", written.report);
        Self::saved(copy)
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
        text.push_str(&format!("---- {case} stdout ----\nbody ran {case}\n\n"));
    }
    text.push_str("\nsuccesses:\n");
    for case in bodies {
        text.push_str(&format!("    {case}\n"));
    }
    text.push_str("\ntest result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 11497 filtered out; finished in 0.13s\n");
    text
}

fn named(cases: &[String]) -> String {
    cases.join(" and of ")
}

fn unbound(cases: &[String]) -> String {
    format!(
        "unheld.txt cannot be read for the run of {} outside the hold: the evidence holds no bytes of a \
         digest the receipt names for it",
        named(cases)
    )
}

fn gap(cases: &[String], outcomes: &[String]) -> String {
    let found = outcomes
        .iter()
        .map(|outcome| Value::String(outcome.as_str().into()))
        .collect();
    format!(
        "unheld.txt holds the case lines {}, not the one passing run of {} outside the hold",
        repr_3_9(&Value::Array(found)),
        named(cases)
    )
}

fn cases() -> Vec<String> {
    let cases = listed(&lane_script());
    assert_eq!(cases.len(), 9, "{cases:?}");
    cases
}

fn passing(cases: &[String]) -> Vec<String> {
    cases.iter().map(|case| format!("{case} ... ok")).collect()
}

fn bound(evidence: &Path) -> Option<String> {
    let receipt = fs::read_to_string(evidence.join("receipt.json")).expect("the receipt reads");
    let receipt = json::parse(&receipt).expect("the receipt is JSON");
    members(member(&receipt, "inputs"), "inputs")
        .get("unheld.txt")
        .map(string)
}

fn assert_credited(name: &str, copy: &Copy, data: &[u8]) {
    for (path, report) in [
        ("direct", Bench::direct(copy)),
        ("import", Bench::imported(copy)),
    ] {
        assert_eq!(
            (report.code, report.refusals().len()),
            (Some(0), 0),
            "{name} on the {path} path: {:?}",
            report.report
        );
        assert_eq!(
            report.completion(),
            "completed",
            "{name} on the {path} path"
        );
    }
    assert_eq!(bound(&copy.evidence), Some(hexdigest(data)), "{name}");
}

fn assert_refused(name: &str, copy: &Copy, data: &[u8], holds: &dyn Fn(&str) -> bool) {
    for (path, report) in [
        ("direct", Bench::direct(copy)),
        ("import", Bench::imported(copy)),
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
        let reasons = report.reasons("missing-result");
        assert!(
            reasons.len() == 1 && holds(&reasons[0]),
            "{name} on the {path} path: {reasons:?}"
        );
        assert_eq!(
            bound(&copy.evidence),
            Some(hexdigest(data)),
            "{name} on the {path} path"
        );
    }
}

fn assert_refused_as(bench: &mut Bench, cases: &[String], name: &str, outcomes: &[String]) {
    let data = output(outcomes, cases);
    let copy = bench.listing(data.as_bytes());
    let reason = gap(cases, outcomes);
    assert_refused(name, &copy, data.as_bytes(), &|found| found == reason);
}

#[test]
fn the_nine_case_output_credits_on_each_path_and_the_receipt_binds_it() {
    let cases = cases();
    let mut bench = Bench::new();
    let green = output(&passing(&cases), &cases);
    let copy = bench.listing(green.as_bytes());
    assert_credited("the lane's output", &copy, green.as_bytes());
    for case in &cases {
        let line = format!("test {case} ... ok");
        assert_eq!(
            green.lines().filter(|found| *found == line).count(),
            1,
            "{line}"
        );
    }
}

/// The credit reads the cases' passing lines. The lane reads each case's `body ran` line as
/// well, and a completed lane's receipt binds the file the lane read.
#[test]
fn the_credit_reads_each_case_s_passing_line_and_no_body_line() {
    let cases = cases();
    let mut bench = Bench::new();
    let lines = output(&passing(&cases), &[]);
    let copy = bench.listing(lines.as_bytes());
    assert_credited("the passing lines alone", &copy, lines.as_bytes());
}

#[test]
fn each_listed_case_s_missing_or_altered_line_is_refused_on_each_path() {
    let cases = cases();
    let mut bench = Bench::new();
    for (index, case) in cases.iter().enumerate() {
        let rows: [(&str, Option<String>); 4] = [
            ("no outcome line", None),
            (
                "another name",
                Some("bind::another::case ... ok".to_owned()),
            ),
            ("ignored", Some(format!("{case} ... ignored"))),
            ("failed", Some(format!("{case} ... FAILED"))),
        ];
        for (name, outcome) in rows {
            let mut outcomes = passing(&cases);
            match outcome {
                Some(outcome) => outcomes[index] = outcome,
                None => drop(outcomes.remove(index)),
            }
            assert_refused_as(&mut bench, &cases, &format!("{name} of {case}"), &outcomes);
        }
    }
}

#[test]
fn a_second_an_extra_and_a_malformed_line_and_the_one_line_log_are_refused_on_each_path() {
    let cases = cases();
    let mut bench = Bench::new();
    let green = passing(&cases);
    let with = |more: &str| [&green[..], &[more.to_owned()]].concat();
    let mut worded = green.clone();
    worded[0].push_str(" (cached)");
    let rows: [(&str, &[String]); 5] = [
        ("a second outcome line", &with(&green[2])),
        (
            "another case's passing line",
            &with("bind::another::case ... ok"),
        ),
        ("the first case's passing line alone", &green[..1]),
        ("a word behind a passing line", &worded),
        ("no line", &[]),
    ];
    for (name, outcomes) in rows {
        assert_refused_as(&mut bench, &cases, name, outcomes);
    }
    let whole = output(&green, &cases);
    let returned: Vec<String> = green.iter().map(|outcome| format!("{outcome}\r")).collect();
    let reason = gap(&cases, &returned);
    let bytes = whole.replace('\n', "\r\n");
    let copy = bench.listing(bytes.as_bytes());
    assert_refused("carriage returns", &copy, bytes.as_bytes(), &|found| {
        found == reason
    });
    let mut bytes = whole.into_bytes();
    bytes.extend(b"\xff\n");
    let undecoded = format!(
        "unheld.txt cannot be read for the run of {} outside the hold: 'utf-8' codec can't decode ",
        named(&cases)
    );
    let copy = bench.listing(&bytes);
    assert_refused("bytes that are no UTF-8", &copy, &bytes, &|found| {
        found.starts_with(&undecoded)
    });
    let copy = bench.listing(b"");
    assert_refused("an empty file", &copy, b"", &|found| {
        found == gap(&cases, &[])
    });
}

#[test]
fn evidence_without_the_output_is_refused_on_each_path() {
    let cases = cases();
    let mut bench = Bench::new();
    let copy = bench.listing(b"");
    fs::remove_file(copy.evidence.join("unheld.txt")).expect("unheld.txt is removed");
    for (path, report) in [
        ("direct", Bench::direct(&copy)),
        ("import", Bench::imported(&copy)),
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
        let refused = report.reasons("unbound-input");
        assert!(
            refused.contains(&NO_DIGEST.to_owned()),
            "{path}: {refused:?}"
        );
        assert_eq!(
            report.reasons("missing-result"),
            [unbound(&cases)],
            "{path}"
        );
    }
}

#[test]
fn an_output_changed_or_removed_behind_the_receipt_and_a_receipt_that_binds_none_are_refused_on_import()
 {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let kept = |evidence: &Path| {
        let text = format!("{green}a line written behind the lane's read\n");
        fs::write(evidence.join("unheld.txt"), text).expect("unheld.txt is written");
    };
    let removed = |evidence: &Path| {
        fs::remove_file(evidence.join("unheld.txt")).expect("unheld.txt is removed");
    };
    let unbinding = |evidence: &Path| {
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
        ("unbound", &unbinding, NO_DIGEST),
    ];
    let mut bench = Bench::new();
    for (name, change, reason) in rows {
        let copy = bench.listing(green.as_bytes());
        let honest = Bench::imported(&copy);
        assert_eq!(
            (honest.code, honest.refusals().len()),
            (Some(0), 0),
            "{name}: {:?}",
            honest.report
        );
        change(&copy.evidence);
        let report = Bench::saved(&copy);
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
            "{name}: {:?}",
            report.report
        );
        assert_eq!(
            report.reasons("missing-result"),
            [unbound(&cases)],
            "{name}"
        );
    }
}

#[test]
fn a_list_that_names_a_case_twice_and_a_script_with_no_list_refuse_the_passing_output_on_each_path()
{
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let twice = [&cases[..4], &cases[..1]].concat();
    let lines: String = twice.iter().map(|name| format!("  {name}\n")).collect();
    let rows = [
        (
            "one twice",
            format!("MOUNT_CASE=(\n{lines})"),
            format!(
                "scripts/rust-lane.sh lists {} twice in MOUNT_CASE, the cases unheld.txt holds the run of",
                cases[0]
            ),
        ),
        (
            "no list",
            "MOUNT_CASES=unit::two".to_owned(),
            "scripts/rust-lane.sh names no MOUNT_CASE, the case unheld.txt holds the run of"
                .to_owned(),
        ),
        (
            "an empty list",
            "MOUNT_CASE=(\n)".to_owned(),
            "scripts/rust-lane.sh names no MOUNT_CASE, the case unheld.txt holds the run of"
                .to_owned(),
        ),
    ];
    let mut bench = Bench::new();
    for (name, declared, reason) in rows {
        let copy = bench.copy(&declared);
        fs::write(copy.evidence.join("unheld.txt"), &green).expect("unheld.txt is written");
        assert_refused(name, &copy, green.as_bytes(), &|found| found == reason);
    }
}
