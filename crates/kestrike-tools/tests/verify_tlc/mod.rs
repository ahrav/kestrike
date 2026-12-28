#![cfg(target_os = "linux")]

use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;

use crate::judge_tlc::fixture::{
    BINARY, Fixture, REVISION, Ran, checkout, member, object, parsed, ran, text, texts,
};
use crate::restart::bounded;

/// The bytes a planted link's target holds before `judge` runs.
const PLANTED: &[u8] = b"bytes the link's target holds\n";

/// `created` writes `bytes` to a new file at `path` and sets `mode` after creation so that no umask
/// narrows it.
fn created(path: &Path, bytes: &[u8], mode: u32) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(bytes).expect("the file is written");
    fs::set_permissions(path, Permissions::from_mode(mode)).expect("the mode is set");
}

fn is_regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|status| status.file_type().is_file())
}

fn is_absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/// For each of the judge's two outputs, a symbolic link at its name in the evidence directory makes
/// `judge` exit 2 with one refusal line that names the link's path, and leaves the link and its
/// target's bytes as they were. A refused `report.json` leaves `receipt.json` absent; a refused
/// `receipt.json` leaves `report.json` a regular file whose bytes equal the report of the healthy
/// `judge` at the end. An evidence directory named through a link makes `judge` exit 2 with a
/// refusal containing `, a symbolic link`; both outputs stay absent from the target directory.
/// When `judge` uses the evidence directory directly, it writes both outputs as regular files.
#[test]
fn a_judge_output_through_a_link_is_refused_by_the_writer_and_leaves_the_target() {
    let mut fixture = Fixture::new();
    let mut beside = Vec::new();
    for (name, other) in [
        ("report.json", "receipt.json"),
        ("receipt.json", "report.json"),
    ] {
        fixture.write();
        let output = fixture.evidence.join(name);
        let target = fixture.scratch(&format!("target-{name}"));
        created(&target, PLANTED, 0o600);
        symlink(&target, &output).expect("the link is planted");
        let ran = ran(&mut fixture.command(&fixture.words("judge")));
        let refusal = format!(
            "judge-tlc: --output {} names an existing entry that is not a regular file\n",
            python::repr(&text(output.to_str().expect("UTF-8")))
        );
        assert_eq!((ran.code, ran.err()), (Some(2), refusal), "{name}");
        assert!(
            fs::symlink_metadata(&output).is_ok_and(|status| status.file_type().is_symlink()),
            "{name} stays a link"
        );
        assert_eq!(
            fs::read(&target).expect("the target reads"),
            PLANTED,
            "{name}"
        );
        let other = fixture.evidence.join(other);
        if name == "report.json" {
            assert!(is_absent(&other), "a refused {name} leaves no receipt");
        } else {
            assert!(
                is_regular(&other),
                "a refused {name} leaves a regular report"
            );
            beside = fs::read(&other).expect("the report reads");
        }
    }
    fixture.write();
    let evidence = fixture.evidence.clone();
    let linked = fixture.scratch("linked-evidence");
    symlink(&evidence, &linked).expect("the link is planted");
    let through = ran(&mut fixture.command(&fixture.words_at("judge", &linked)));
    assert_eq!(through.code, Some(2), "{through}");
    assert!(
        through.err().contains(", a symbolic link"),
        "{}",
        through.err()
    );
    for name in ["report.json", "receipt.json"] {
        assert!(!evidence.join(name).exists(), "{name} is absent");
    }
    let judged = fixture.judge();
    assert_eq!(judged.ran.code, Some(0), "{}", judged.ran);
    for name in ["report.json", "receipt.json"] {
        assert!(is_regular(&evidence.join(name)), "{name} is a regular file");
    }
    assert_eq!(
        fs::read(evidence.join("report.json")).expect("the report reads"),
        beside,
        "the report beside a refused receipt is the whole report"
    );
}

const VERIFIER_WITHIN: Duration = Duration::from_secs(1500);

/// `made` creates the directory `path` with mode 0700 and sets that mode so that no umask narrows it.
fn made(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    fs::set_permissions(path, Permissions::from_mode(0o700)).expect("the mode is set");
}

/// `credit` starts the tool `verify-receipts` of [`BINARY`] with `credit` on the fixture's receipt
/// for the module `scheduled` from the checkout's top. The child's environment unsets
/// `GITHUB_STEP_SUMMARY` and sets `TMPDIR` to a new directory under the fixture's root, which
/// dropping the fixture removes. The child's standard output and standard error are pipes.
/// [`bounded`] runs the child in a process group of its own and stops that group past
/// [`VERIFIER_WITHIN`].
fn credit(fixture: &Fixture, label: &str) -> Ran {
    let temp = fixture.scratch(&format!("tmp-{label}"));
    made(&temp);
    let receipt = fixture.evidence.join("receipt.json");
    let mut command = Command::new(BINARY);
    command
        .current_dir(&checkout().top)
        .env_remove("GITHUB_STEP_SUMMARY")
        .env("TMPDIR", &temp)
        .arg(&checkout().top)
        .args([
            "verify-receipts",
            "credit",
            "--job",
            "tlc",
            "--module",
            "scheduled",
            "--receipt",
        ])
        .arg(&receipt)
        .arg("--evidence")
        .arg(&fixture.evidence)
        .args(["--revision", REVISION]);
    let output = bounded(command, VERIFIER_WITHIN);
    Ran {
        code: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

pub(crate) fn capture(command: Command, limit: Duration) -> Ran {
    let output = bounded(command, limit);
    Ran {
        code: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

fn tlc_records() -> Vec<String> {
    let path = checkout().top.join("verification/obligations.json");
    let catalog = parsed(&fs::read(&path).expect("the catalog reads"));
    let Value::Array(records) = member(&catalog, "records") else {
        panic!("the catalog's records are a list");
    };
    records
        .iter()
        .filter(|record| member(record, "job") == &text("tlc"))
        .map(|record| python::str_of(member(record, "id")).to_string())
        .collect()
}

fn recorded(fixture: &Fixture) {
    let record = fixture.evidence.join("commit.txt");
    fs::write(record, format!("{REVISION}\n")).expect("the lane's commit");
}

fn judged_scheduled() -> Fixture {
    let mut fixture = Fixture::new();
    fixture.scheduled();
    recorded(&fixture);
    let judged = fixture.judge();
    assert_eq!(judged.ran.code, Some(0), "{}", judged.ran);
    fs::write(fixture.evidence.join("exit.txt"), "0\n").expect("the lane's end");
    fixture
}

/// The verifier starts the tool `judge-tlc` from its own image. On the `scheduled` receipt
/// `judge` wrote, the verifier exits 0 with empty `refusals` and reports in `obligations` the ids of
/// the catalog's `tlc` records in catalog order.
#[test]
fn a_scheduled_tlc_receipt_credits_every_record_its_run_judges() {
    let fixture = judged_scheduled();
    let ran = credit(&fixture, "built");
    assert_eq!(ran.code, Some(0), "{ran}");
    let printed = parsed(&ran.stdout);
    assert_eq!(member(&printed, "refusals"), &Value::Array(Vec::new()));
    let records = tlc_records();
    assert!(!records.is_empty());
    let ids: Vec<&str> = records.iter().map(String::as_str).collect();
    assert_eq!(
        member(&printed, "obligations"),
        &texts(&ids),
        "{}",
        json::line(&printed)
    );
}

#[test]
fn credit_refuses_a_missing_or_changed_runner_source_digest() {
    let fixture = judged_scheduled();
    let path = fixture.evidence.join("receipt.json");
    let pristine = fs::read(&path).expect("the receipt reads");
    let control = credit(&fixture, "source-control");
    assert_eq!(control.code, Some(0), "{control}");
    let name = "crates/kestrike-tools/src/tla_check/command.rs";
    for (label, reason) in [
        ("missing", format!("the receipt binds no digest for {name}")),
        (
            "changed",
            format!("{name} changed since the receipt or is missing"),
        ),
    ] {
        let mut receipt = parsed(&pristine);
        let Value::Object(outer) = &mut receipt else {
            panic!("a receipt object")
        };
        let Some(Value::Object(inputs)) = outer.get_mut("inputs") else {
            panic!("receipt inputs")
        };
        assert!(inputs.remove(name).is_some());
        if label == "changed" {
            inputs.insert(name, text(&"0".repeat(64)));
        }
        fs::write(&path, json::line(&receipt)).expect("the altered receipt is written");
        let run = credit(&fixture, label);
        assert_eq!(run.code, Some(1), "{run}");
        assert!(run.out().contains(&reason), "{run}");
    }
}

#[test]
fn an_exit_changed_behind_the_judgment_unbinds_the_report_and_the_receipt() {
    let fixture = judged_scheduled();
    fs::write(fixture.evidence.join("tlc.exit"), b"1\n").expect("the exit is written");
    let ran = credit(&fixture, "changed");
    assert_eq!(ran.code, Some(1), "{ran}");
    let printed = parsed(&ran.stdout);
    let Value::Array(refusals) = member(&printed, "refusals") else {
        panic!("the refusals are a list: {}", json::line(&printed));
    };
    let reasons: Vec<String> = refusals
        .iter()
        .filter(|refusal| member(refusal, "code") == &text("unbound-input"))
        .map(|refusal| python::str_of(member(refusal, "reason")).to_string())
        .collect();
    for reason in [
        "report.json differs from the report derived from the evidence",
        "the imported receipt differs from the receipt derived from the evidence",
    ] {
        assert!(
            reasons.iter().any(|held| held == reason),
            "{reason}: {reasons:?}"
        );
    }
}

const RUN: [(&str, &str); 3] = [
    ("GITHUB_RUN_ID", "7"),
    ("GITHUB_RUN_ATTEMPT", "1"),
    ("GITHUB_JOB", "tlc"),
];

fn aggregated(lanes: &Path) -> [Value; 2] {
    let mut command = Command::new(BINARY);
    command
        .current_dir(&checkout().top)
        .env_remove("GITHUB_STEP_SUMMARY")
        .arg(&checkout().top)
        .args(["verify-receipts", "aggregate", "--event", "schedule"])
        .args(["--revision", REVISION, "--run", "7", "--run-attempt", "1"])
        .arg("--lanes")
        .arg(lanes);
    let ran = capture(command, VERIFIER_WITHIN);
    let printed = parsed(&ran.stdout);
    let Value::Array(entries) = member(&printed, "lanes") else {
        panic!("the lanes are a list: {ran}");
    };
    let own = |entry: &&Value| member(entry, "lane") == &text("tlc scheduled");
    let entry = entries.iter().find(own).expect("the TLC lane's entry");
    ["complete", "reason"].map(|name| member(entry, name).clone())
}

#[test]
fn credit_and_aggregate_refuse_a_complete_receipt_beside_another_end_than_the_lane_s_judgment() {
    let mut fixture = Fixture::new();
    fixture.scheduled();
    recorded(&fixture);
    fixture.write();
    let judged = ran(fixture.command(&fixture.words("judge")).envs(RUN));
    assert_eq!(judged.code, Some(0), "{judged}");
    let lanes = fixture.scratch("lanes");
    made(&lanes);
    let artifact = lanes.join("evidence-tlc-7-1");
    fs::rename(&fixture.evidence, &artifact).expect("the lane's artifact");
    fixture.evidence = artifact;
    let end = fixture.evidence.join("exit.txt");
    let other =
        "exit.txt holds \"143\\n\", where a lane that ends behind its judge's credit records 0";
    let unended = "the evidence holds no exit.txt, which the lane writes behind its judge";
    for (label, exit, why) in [
        ("ended", Some("0\n"), None),
        ("stopped", Some("143\n"), Some(other)),
        ("unended", None, Some(unended)),
    ] {
        match exit {
            Some(exit) => fs::write(&end, exit).expect("the lane's end"),
            None => fs::remove_file(&end).expect("the lane's end goes"),
        }
        let ran = credit(&fixture, label);
        let printed = parsed(&ran.stdout);
        let refusals = member(&printed, "refusals");
        let entry = aggregated(&lanes);
        let Some(why) = why else {
            assert_eq!(refusals, &Value::Array(Vec::new()), "{label}: {ran}");
            assert_eq!(entry, [Value::Bool(true), Value::Null], "{label}");
            continue;
        };
        let reason = format!(
            "the lane's judge saved a credited receipt and the lane's own end gives it no verdict: {why}"
        );
        let refusal = object(vec![
            ("code", text("tool-failure")),
            ("reason", text(&reason)),
            ("record", Value::Null),
        ]);
        assert_eq!(ran.code, Some(1), "{label}: {ran}");
        assert_eq!(refusals, &Value::Array(vec![refusal]), "{label}");
        let refused = text("credit refused: ['tool-failure']");
        assert_eq!(entry, [Value::Bool(false), refused], "{label}");
    }
}
