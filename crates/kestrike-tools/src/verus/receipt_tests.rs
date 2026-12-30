use std::ffi::OsString;
use std::fs;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};

use super::{BOUND, Derived, committed, derive};
#[cfg(target_os = "linux")]
use super::{pure, under};
use crate::environ::Environ;
use crate::genmc::refusal::Error;
use crate::json::{self, Object, Value};
use crate::python::hexdigest;
use crate::text::Text;
use crate::verus::command::command;
use crate::verus::command::tests::{at, items, members, utf8};
use crate::verus::judgment::tests::{Placed, head, name_of, rows};

#[cfg(target_os = "linux")]
#[test]
fn a_copy_below_another_repository_has_no_revision() {
    let repository = crate::paths::tests::Scratch::new("verus-copy");
    let copy = crate::kani::top::tests::copy_below_a_repository(&repository);
    let environ = crate::measurement_frame::tracked_tree::environ();
    let revision = |top: &Path| super::revision_of(top, &environ).expect("git runs");
    assert_eq!(revision(&copy), Value::Null);
    assert_ne!(revision(&repository.0), Value::Null);
}

fn placed(row: &Object) -> Placed {
    let placed = crate::verus::judgment::tests::placed(row);
    let record = row.get("record").unwrap_or_else(|| at(head(), "record"));
    fs::write(placed.evidence().join("identity.json"), json::line(record)).expect("written");
    for name in BOUND {
        let path = placed.top().join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::write(path, "{}\n").expect("the bound file is written");
    }
    placed
}

fn row(name: &str) -> &'static Object {
    rows()
        .find(|row| name_of(row) == name)
        .unwrap_or_else(|| panic!("the document records the row {name}"))
}

struct Ran {
    exit: u8,
    stdout: String,
    stderr: String,
}

fn ran(placed: &Placed, args: &[&str], environ: &Environ) -> Ran {
    let evidence = placed.evidence().display().to_string();
    let args: Vec<OsString> = args
        .iter()
        .map(|arg| OsString::from(arg.replace("{evidence}", &evidence)))
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = command(&placed.top(), &args, environ, &mut out, &mut err);
    Ran {
        exit,
        stdout: placed.shown(&String::from_utf8(out).expect("the entry writes UTF-8")),
        stderr: placed.shown(&String::from_utf8(err).expect("the entry writes UTF-8")),
    }
}

fn parsed(text: &str) -> Object {
    members(&json::parse(text).expect("the text is JSON")).clone()
}

#[cfg(target_os = "linux")]
fn document(placed: &Placed, name: &str) -> Option<String> {
    fs::read_to_string(placed.evidence().join(name)).ok()
}

fn derived(placed: &Placed, environ: &Environ) -> Derived {
    let revision = Value::String(Text::from("0".repeat(40).as_str()));
    derive(&placed.top(), &placed.evidence(), revision, environ).expect("the judgment derives")
}

fn texts(value: &Value) -> Vec<&str> {
    items(value).iter().map(utf8).collect()
}

const ITEMS: [&str; 4] = [
    "arithmetic::extent_counts",
    "owners::handoff",
    "proof::lemma",
    "window::open",
];

/// A credited run's receipt names every declared item and binds the evidence files, the files of
/// [`BOUND`] that `placed` writes, the declaration, the inventory and every scanned source. `ci` records
/// `GITHUB_JOB`, `GITHUB_RUN_ATTEMPT` and `GITHUB_RUN_ID`, with `null` for an unset variable.
#[test]
fn a_complete_run_credits_every_declared_item() {
    let placed = placed(row("credit-complete-run"));
    let environ: Environ = vec![
        ("GITHUB_RUN_ID".into(), "7".into()),
        ("GITHUB_JOB".into(), "verus".into()),
    ];
    let Derived { report, receipt } = derived(&placed, &environ);
    let (report, receipt) = (members(&report), members(&receipt));
    assert_eq!(
        json::line_sorted(&Value::Object(report.clone())),
        format!(
            "{{\"code\": 0, \"credited\": true, \"reason\": null, \"results\": {{\"items\": {}, \"verified\": 7}}, \"verdict\": \"credited\"}}",
            json::line(&Value::Array(
                ITEMS
                    .iter()
                    .map(|item| Value::String(Text::from(*item)))
                    .collect()
            ))
        )
    );
    assert_eq!(utf8(at(receipt, "completion")), "completed");
    assert_eq!(texts(at(receipt, "executed")), ITEMS);
    assert_eq!(json::line(at(receipt, "executions")), "4");
    assert_eq!(
        json::line(at(members(at(receipt, "selection")), "credited")),
        "true"
    );
    assert_eq!(
        json::line(at(members(at(receipt, "bounds")), "verified")),
        "7"
    );
    assert_eq!(
        texts(at(members(at(receipt, "tool")), "provenance")),
        ["- verus"]
    );
    assert_eq!(
        json::line_sorted(at(receipt, "ci")),
        "{\"GITHUB_JOB\": \"verus\", \"GITHUB_RUN_ATTEMPT\": null, \"GITHUB_RUN_ID\": \"7\"}"
    );
    let command = json::line(at(members(at(receipt, "bounds")), "command"));
    assert!(command.starts_with("[\"verus\", ") && command.ends_with("\"src/lib.rs\"]"));
    assert_eq!(
        json::line_sorted(&Value::Object(receipt.without("inputs"))),
        format!(
            "{{\"assumptions\": [\"the written contracts of the included production cores; callers \
             outside the package are not verified\", \"trusted rows of the inventory: the verifier, the \
             solver and vstd's specifications of the standard operations\"], \"bounds\": {{\"command\": \
             {command}, \"verified\": 7}}, \"ci\": {{\"GITHUB_JOB\": \"verus\", \"GITHUB_RUN_ATTEMPT\": null, \
             \"GITHUB_RUN_ID\": \"7\"}}, \"completion\": \"completed\", \"detail\": null, \"executed\": {items}, \
             \"executions\": 4, \"failed\": [], \"job\": \"verus\", \"lane\": \"verus\", \"module\": null, \
             \"replay\": \"bash scripts/rust-lane.sh verus\", \"revision\": \"{revision}\", \"selection\": \
             {{\"credited\": true, \"reason\": null}}, \"tool\": {{\"name\": \"verus\", \"provenance\": [\"- \
             verus\"]}}, \"violation\": null}}",
            items = json::line(at(receipt, "executed")),
            revision = "0".repeat(40),
        )
    );
    let inputs = members(at(receipt, "inputs"));
    let mut names: Vec<&str> = inputs
        .iter()
        .map(|(name, _)| name.to_str().expect("UTF-8"))
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "cargo.d",
            "crates/kestrike/src/arithmetic.rs",
            "crates/kestrike/src/window.rs",
            "identity.json",
            "pins.txt",
            "scripts/test-inventory.json",
            "scripts/test-registry.json",
            "tree.txt",
            "verification/obligations.json",
            "verification/verus/expected.json",
            "verification/verus/inventory.json",
            "verification/verus/src/lib.rs",
            "verification/verus/src/owners.rs",
            "verification/verus/src/proof.rs",
            "verus.argv",
            "verus.d",
            "verus.exit",
            "verus.txt",
        ]
    );
    let window =
        fs::read(placed.top().join("crates/kestrike/src/window.rs")).expect("the source reads");
    assert_eq!(
        utf8(at(inputs, "crates/kestrike/src/window.rs")),
        hexdigest(&window)
    );
}

/// A refused run's receipt credits nothing, executes nothing and carries the refusal's reason and
/// completion; the report holds the refusal's code and verdict.
#[test]
fn a_refused_run_earns_no_credit_and_its_receipt_says_why() {
    for (name, code, verdict, completion) in [
        ("results-exit-1", "1", "verification failure", "completed"),
        ("exit-124", "3", "incomplete", "timeout"),
        (
            "digest-production-source-off",
            "2",
            "tool failure",
            "tool failure",
        ),
    ] {
        let placed = placed(row(name));
        let Derived { report, receipt } = derived(&placed, &Environ::new());
        let (report, receipt) = (members(&report), members(&receipt));
        assert_eq!(json::line(at(report, "code")), code, "{name}");
        assert_eq!(utf8(at(report, "verdict")), verdict, "{name}");
        assert_eq!(json::line(at(report, "credited")), "false", "{name}");
        assert_eq!(json::line(at(report, "results")), "{}", "{name}");
        assert_eq!(utf8(at(receipt, "completion")), completion, "{name}");
        assert_eq!(json::line(at(receipt, "executions")), "0", "{name}");
        assert_eq!(json::line(at(receipt, "executed")), "[]", "{name}");
        assert_eq!(
            json::line(at(members(at(receipt, "bounds")), "verified")),
            "null",
            "{name}"
        );
        assert_eq!(at(receipt, "detail"), at(report, "reason"), "{name}");
        let selection = members(at(receipt, "selection"));
        assert_eq!(json::line(at(selection, "credited")), "false", "{name}");
        assert_eq!(at(selection, "reason"), at(report, "reason"), "{name}");
    }
}

/// A refusal's reason that holds a lone surrogate stands in the report and the receipt as the text of
/// its escape, `\udcff` spelled with a backslash, since `Refusal::reason` is a `String`.
#[test]
fn a_lone_surrogate_in_a_reason_is_written_as_its_escape_s_text() {
    let placed = placed(row("inventory-a-lone-surrogate-in-a-credited-name"));
    let Derived { report, receipt } = derived(&placed, &Environ::new());
    let reason = utf8(at(members(&report), "reason"));
    assert!(
        reason.ends_with(" declares no function for proof::\\udcff"),
        "{reason}"
    );
    assert_eq!(
        at(members(&receipt), "detail"),
        at(members(&report), "reason")
    );
    let line = json::line(at(members(&report), "reason"));
    assert!(line.ends_with("proof::\\\\udcff\""), "{line}");
}

/// An evidence file that cannot be read is a tool failure `unreadable evidence: <words>`, and an
/// `identity.json` nested past the reader's bound is one `malformed evidence: <words>`.
#[cfg(target_os = "linux")]
#[test]
fn missing_or_malformed_evidence_is_a_tool_failure() {
    let placed_absent = placed(row("deps-verus-d-absent"));
    let Derived { report, receipt } = derived(&placed_absent, &Environ::new());
    let reason = utf8(at(members(&report), "reason"));
    assert!(reason.starts_with("unreadable evidence: "), "{reason}");
    assert_eq!(json::line(at(members(&report), "code")), "2");
    assert_eq!(utf8(at(members(&report), "verdict")), "tool failure");
    assert_eq!(utf8(at(members(&receipt), "completion")), "tool failure");
    let placed = placed(row("credit-complete-run"));
    fs::write(placed.evidence().join("identity.json"), "[".repeat(100_000)).expect("written");
    let ended = ran(
        &placed,
        &["judge", "--evidence", "{evidence}", "--revision", "r"],
        &Environ::new(),
    );
    assert_eq!(ended.exit, 2, "{}", ended.stderr);
    let report = parsed(&document(&placed, "report.json").expect("the report is written"));
    let receipt = parsed(&document(&placed, "receipt.json").expect("the receipt is written"));
    assert!(utf8(at(&report, "reason")).starts_with("malformed evidence: "));
    assert_eq!(json::line(at(&receipt, "executions")), "0");
    assert!(
        ended
            .stderr
            .starts_with("judge-verus: malformed evidence: "),
        "{}",
        ended.stderr
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_refused_receipt_binds_only_readable_inputs_inside_the_top() {
    let outside = placed(row("credit-declared-source-outside-the-top"));
    let credited = derive(
        &outside.top(),
        &outside.evidence(),
        Value::Null,
        &Environ::new(),
    );
    assert!(matches!(credited, Err(Error::Value(_))), "{credited:?}");
    fs::write(outside.evidence().join("verus.exit"), "1\n").expect("written");
    fs::remove_file(outside.top().join("crates/kestrike/src/window.rs")).expect("removed");
    fs::remove_file(outside.evidence().join("tree.txt")).expect("removed");
    let Derived { receipt, .. } = derived(&outside, &Environ::new());
    let inputs = members(at(members(&receipt), "inputs"));
    let bound = |name: &str| inputs.iter().any(|(held, _)| *held == name);
    assert!(bound("crates/kestrike/src/arithmetic.rs"));
    assert!(bound("verus.exit"));
    assert!(!bound("crates/kestrike/src/window.rs"));
    assert!(!bound("tree.txt"));
    assert!(
        !inputs
            .iter()
            .any(|(held, _)| held.to_string().ends_with("outside.rs"))
    );
    let linked = placed(row("credit-production-source-a-link"));
    fs::write(linked.evidence().join("verus.exit"), "1\n").expect("written");
    let Derived { receipt, .. } = derived(&linked, &Environ::new());
    let names = bound_names(&receipt);
    assert!(
        names.contains(&"crates/kestrike/src/arithmetic.rs".to_owned()),
        "{names:?}"
    );
    assert!(
        !names.contains(&"crates/kestrike/src/window.rs".to_owned()),
        "{names:?}"
    );
    let unread = placed(row("results-exit-1"));
    fs::write(unread.top().join("verification/verus/expected.json"), "{").expect("written");
    let Derived { receipt, .. } = derived(&unread, &Environ::new());
    let names = bound_names(&receipt);
    assert!(
        names.contains(&"verification/verus/expected.json".to_owned()),
        "{names:?}"
    );
    assert!(
        names.contains(&"verification/verus/inventory.json".to_owned()),
        "{names:?}"
    );
    assert!(!names.iter().any(|name| name.ends_with(".rs")), "{names:?}");
    let unencodable = placed(row("results-exit-1"));
    let declaration = unencodable.top().join("verification/verus/expected.json");
    let spelled = fs::read_to_string(&declaration).expect("the declaration reads");
    fs::write(
        &declaration,
        spelled.replace("\"sources\": [", "\"sources\": [\"\\ud800.rs\", "),
    )
    .expect("written");
    let args = ["judge", "--evidence", "{evidence}", "--revision", "r"];
    let ended = ran(&unencodable, &args, &Environ::new());
    assert_eq!(ended.exit, 1, "{}", ended.stderr);
    let receipt = parsed(&document(&unencodable, "receipt.json").expect("the receipt is written"));
    let names = bound_names(&Value::Object(receipt));
    assert!(
        names.contains(&"verification/verus/src/proof.rs".to_owned()),
        "{names:?}"
    );
    assert!(
        names.contains(&"crates/kestrike/src/window.rs".to_owned()),
        "{names:?}"
    );
    let credited = placed(row("credit-complete-run"));
    fs::remove_file(credited.top().join("scripts/test-registry.json")).expect("removed");
    let refused = derive(
        &credited.top(),
        &credited.evidence(),
        Value::Null,
        &Environ::new(),
    );
    let Err(Error::Os(error)) = refused else {
        panic!("a credited run with an absent bound file ends: {refused:?}");
    };
    assert!(
        error.to_string().contains("scripts/test-registry.json: "),
        "{error}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn an_unreadable_command_record_exits_2_without_a_report() {
    let args = ["judge", "--evidence", "{evidence}", "--revision", "r"];
    let placed = placed(row("credit-complete-run"));
    let argv = placed.evidence().join("verus.argv");
    fs::remove_file(&argv).expect("the record is removed");
    std::os::unix::fs::symlink("/proc/self/mem", &argv).expect("the link is made");
    assert!(fs::metadata(&argv).expect("the link resolves").is_file());
    assert!(fs::read(&argv).is_err());
    let ended = ran(&placed, &args, &Environ::new());
    assert_eq!(
        (ended.exit, ended.stdout.as_str()),
        (2, ""),
        "{}",
        ended.stderr
    );
    assert!(ended.stderr.starts_with("judge-verus: ") && ended.stderr.matches('\n').count() == 1);
    assert!(
        ended.stderr.contains("evidence/verus.argv: "),
        "{}",
        ended.stderr
    );
    assert!(
        document(&placed, "report.json").is_none() && document(&placed, "receipt.json").is_none()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_receipt_binds_each_evidence_file_s_bytes_and_an_earlier_report() {
    let placed = placed(row("credit-complete-run"));
    fs::write(placed.evidence().join("report.json"), "an earlier report\n").expect("written");
    let mut expected: Vec<(String, String)> = fs::read_dir(placed.evidence())
        .expect("the evidence lists")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let bytes = fs::read(entry.path()).expect("an evidence file reads");
            (
                entry.file_name().to_string_lossy().into_owned(),
                hexdigest(&bytes),
            )
        })
        .collect();
    expected.sort();
    assert_eq!(expected.len(), 9);
    let Derived { receipt, .. } = derived(&placed, &Environ::new());
    let inputs = members(at(members(&receipt), "inputs"));
    for (name, digest) in &expected {
        assert_eq!(utf8(at(inputs, name)), digest, "{name}");
    }
    assert_eq!(
        fs::read_to_string(placed.evidence().join("report.json")).expect("the report reads"),
        "an earlier report\n"
    );
    let revision = "0".repeat(40);
    let args = [
        "judge",
        "--evidence",
        "{evidence}",
        "--revision",
        revision.as_str(),
    ];
    assert_eq!(ran(&placed, &args, &Environ::new()).exit, 0);
    let written = document(&placed, "report.json").expect("the report is written");
    let saved = parsed(&document(&placed, "receipt.json").expect("the receipt is written"));
    assert_eq!(
        utf8(at(members(at(&saved, "inputs")), "report.json")),
        hexdigest(written.as_bytes())
    );
    let Derived { report, receipt } = derived(&placed, &Environ::new());
    assert_eq!(json::line_sorted(&report), written_line(&written));
    assert_eq!(
        json::line_sorted(&receipt),
        json::line_sorted(&Value::Object(saved))
    );
}

#[cfg(target_os = "linux")]
fn written_line(document: &str) -> String {
    json::line_sorted(&json::parse(document).expect("the document is JSON"))
}

#[cfg(target_os = "linux")]
#[test]
fn judge_without_a_revision_and_without_git_exits_2_with_one_line() {
    let placed = placed(row("credit-complete-run"));
    let empty = placed.top().join("no-programs");
    fs::create_dir(&empty).expect("made");
    let environ: Environ = vec![("PATH".into(), empty.into())];
    let ended = ran(&placed, &["judge", "--evidence", "{evidence}"], &environ);
    assert_eq!(
        (ended.exit, ended.stdout.as_str()),
        (2, ""),
        "{}",
        ended.stderr
    );
    assert!(
        ended.stderr.starts_with("judge-verus: git: "),
        "{}",
        ended.stderr
    );
    assert_eq!(ended.stderr.matches('\n').count(), 1);
    assert!(
        document(&placed, "report.json").is_none() && document(&placed, "receipt.json").is_none()
    );
}

#[test]
fn committed_lists_a_declared_name_that_encodes_to_no_bytes() {
    let placed_whole = placed(row("credit-complete-run"));
    let placed = placed(row("credit-complete-run"));
    let declaration = placed.top().join("verification/verus/expected.json");
    let spelled = fs::read_to_string(&declaration).expect("the declaration reads");
    fs::write(
        &declaration,
        spelled.replace("\"sources\": [", "\"sources\": [\"\\ud800.rs\", "),
    )
    .expect("written");
    let ended = ran(&placed, &["committed"], &Environ::new());
    assert_eq!((ended.exit, ended.stderr.as_str()), (0, ""));
    let whole = ran(&placed_whole, &["committed"], &Environ::new()).stdout;
    let (listed, close) = whole.split_at(whole.len() - 2);
    assert_eq!(close, "]\n");
    assert_eq!(ended.stdout, format!("{listed}, \"{{top}}/\\ud800.rs\"]\n"));
}

#[cfg(target_os = "linux")]
const DOT_TOP: &str = "KESTRIKE_VERUS_DOT_CASE_TOP";

#[cfg(target_os = "linux")]
const DOT_STARTED: &str = "KESTRIKE_VERUS_DOT_CASE_STARTED";

#[cfg(target_os = "linux")]
#[test]
fn an_evidence_directory_spelled_as_a_dot_names_its_files_bare() {
    if crate::restart::started_again(DOT_STARTED).is_some() {
        let top = std::env::var_os(DOT_TOP).expect("the role is given a top");
        let args = ["judge", "--evidence", ".", "--revision", "r"].map(OsString::from);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        command(Path::new(&top), &args, &Environ::new(), &mut out, &mut err);
        return;
    }
    for (evidence, joined) in [
        (".", "identity.json"),
        ("./", "identity.json"),
        ("ev/.", "ev/identity.json"),
        ("/ev", "/ev/identity.json"),
    ] {
        let path = under(&pure(Path::new(evidence)), "identity.json");
        assert_eq!(path, Path::new(joined), "{evidence}");
    }
    let placed = placed(row("pins-outside-utf8"));
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args([
            "--exact",
            "verus::receipt::tests::an_evidence_directory_spelled_as_a_dot_names_its_files_bare",
        ])
        .env(DOT_TOP, placed.top())
        .current_dir(placed.evidence())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let start = crate::restart::Start::of(&mut command, DOT_STARTED);
    let status = command.status().expect("the test executable starts");
    assert!(status.success());
    start.expect_taken();
    let report = parsed(&document(&placed, "report.json").expect("the report is written"));
    let reason = utf8(at(&report, "reason"));
    assert!(reason.starts_with("pins.txt is not UTF-8: "), "{reason}");
    assert!(document(&placed, "receipt.json").is_some());
}

#[cfg(not(target_os = "linux"))]
#[test]
fn judge_refuses_off_linux_behind_its_usage_faults() {
    let placed = placed(row("credit-complete-run"));
    let args = ["judge", "--evidence", "{evidence}", "--revision", "r"];
    let ended = ran(&placed, &args, &Environ::new());
    assert_eq!(
        (ended.exit, ended.stdout.as_str(), ended.stderr.as_str()),
        (2, "", "judge-verus: judge needs Linux\n")
    );
    let ended = ran(&placed, &["judge"], &Environ::new());
    assert_eq!(ended.exit, 2);
    assert_ne!(ended.stderr, "judge-verus: judge needs Linux\n");
}

fn bound_names(receipt: &Value) -> Vec<String> {
    members(at(members(receipt), "inputs"))
        .iter()
        .map(|(name, _)| name.to_string())
        .collect()
}

#[test]
fn the_provenance_is_the_stripped_text_s_lines_or_none() {
    let cases: [(Option<&[u8]>, &[&str]); 6] = [
        (None, &[]),
        (Some(b""), &[]),
        (Some(b"\n- a\r\n- b\n\n"), &["- a", "- b"]),
        (Some(b"- a\x0c- b\n"), &["- a", "- b"]),
        (Some(b"- \xff\n"), &["- \u{fffd}"]),
        (Some(b"  - a  \n"), &["- a"]),
    ];
    for (pins, lines) in cases {
        let placed = placed(row("results-exit-1"));
        fs::remove_file(placed.evidence().join("pins.txt")).expect("removed");
        if let Some(pins) = pins {
            fs::write(placed.evidence().join("pins.txt"), pins).expect("written");
        }
        let Derived { receipt, .. } = derived(&placed, &Environ::new());
        let provenance = at(members(at(members(&receipt), "tool")), "provenance");
        assert_eq!(texts(provenance), lines, "{pins:?}");
    }
}

#[test]
fn a_pins_txt_past_its_lines_or_its_bytes_is_a_tool_failure_with_a_report_and_a_receipt() {
    let at_bound = "- pin\n".repeat(4096);
    let over = [
        (format!("{at_bound}- pin\n"), "more than 4096 lines"),
        ("\u{1}".repeat((1 << 20) + 1), "more than 1048576 bytes"),
    ];
    let judged = |name: &str, pins: &str| {
        let placed = placed(row(name));
        fs::write(placed.evidence().join("pins.txt"), pins).expect("written");
        let Derived { report, receipt } = derived(&placed, &Environ::new());
        let code = json::line(at(members(&report), "code"));
        let reason = json::line(at(members(&report), "reason"));
        let completion = json::line(at(members(&receipt), "completion"));
        let tool = at(members(&receipt), "tool");
        let provenance = texts(at(members(tool), "provenance")).len();
        (code, reason, completion, provenance)
    };
    let credited = judged("credit-complete-run", &at_bound);
    assert_eq!(credited.0, "0");
    assert_eq!(credited.3, 4096);
    let refused = judged("results-exit-1", &at_bound);
    assert_eq!((refused.0.as_str(), refused.3), ("1", 4096));
    for (pins, bound) in &over {
        let reason = format!("\"pins.txt holds {bound}\"");
        assert_eq!(
            judged("credit-complete-run", pins),
            ("2".to_owned(), reason, "\"tool failure\"".to_owned(), 0),
            "{bound}"
        );
        let kept = judged("results-exit-1", pins);
        assert_eq!(
            (kept.0, kept.1, kept.2, kept.3),
            (refused.0.clone(), refused.1.clone(), refused.2.clone(), 0),
            "{bound}"
        );
    }
}

/// `judge` writes `report.json` and `receipt.json` as indented JSON with sorted keys, the receipt's
/// `inputs` holding the digest of the written report, prints the report as one line with sorted keys,
/// and for a refusal prints `judge-verus: <reason>` on standard error and exits with the report's code.
#[cfg(target_os = "linux")]
#[test]
fn judge_writes_the_report_and_the_receipt_and_exits_with_the_report_s_code() {
    for (name, exit) in [
        ("credit-complete-run", 0),
        ("results-exit-1", 1),
        ("exit-124", 3),
    ] {
        let placed = placed(row(name));
        let args = ["judge", "--evidence", "{evidence}", "--revision", "r"];
        let ended = ran(&placed, &args, &Environ::new());
        assert_eq!(ended.exit, exit, "{name}: {}", ended.stderr);
        let report = document(&placed, "report.json").expect("the report is written");
        let parsed_report = json::parse(&report).expect("the report is JSON");
        assert_eq!(
            report,
            format!("{}\n", json::indented_by_nonfinite(&parsed_report, 2))
        );
        assert_eq!(
            ended.stdout,
            format!("{}\n", json::line_sorted(&parsed_report))
        );
        let receipt = parsed(&document(&placed, "receipt.json").expect("the receipt is written"));
        let inputs = members(at(&receipt, "inputs"));
        assert_eq!(
            utf8(at(inputs, "report.json")),
            hexdigest(report.as_bytes()),
            "{name}"
        );
        assert_eq!(utf8(at(&receipt, "revision")), "r");
        let reason = at(members(&parsed_report), "reason");
        let expected = match reason {
            Value::String(reason) => format!("judge-verus: {reason}\n"),
            _ => String::new(),
        };
        assert_eq!(ended.stderr, expected, "{name}");
    }
}

/// The receipt's `inputs["report.json"]` equals the SHA-256 of the bytes `report.json` holds once
/// `judge` has ended, for a credited run and for a refused one.
#[cfg(target_os = "linux")]
#[test]
fn the_receipt_binds_the_bytes_of_the_saved_report() {
    for name in ["credit-complete-run", "results-exit-1"] {
        let placed = placed(row(name));
        let args = ["judge", "--evidence", "{evidence}", "--revision", "r"];
        let ended = ran(&placed, &args, &Environ::new());
        assert!(ended.exit < 2, "{name}: {}", ended.stderr);
        let saved = fs::read(placed.evidence().join("report.json")).expect("the report reads");
        let receipt = parsed(&document(&placed, "receipt.json").expect("the receipt is written"));
        let inputs = members(at(&receipt, "inputs"));
        assert_eq!(utf8(at(inputs, "report.json")), hexdigest(&saved), "{name}");
    }
}

/// When `pins.txt` is a directory, `judge` prints one line beginning with `judge-verus: ` on standard
/// error and exits 2 before writing either document. When `report.json` is a directory, `judge` exits
/// 2 before writing `receipt.json`.
#[cfg(target_os = "linux")]
#[test]
fn an_input_or_a_report_the_judge_cannot_use_exits_2_without_a_report() {
    let args = ["judge", "--evidence", "{evidence}", "--revision", "r"];
    let control = placed(row("credit-complete-run"));
    assert_eq!(ran(&control, &args, &Environ::new()).exit, 0);
    assert!(
        document(&control, "report.json").is_some() && document(&control, "receipt.json").is_some()
    );
    let pins = placed(row("credit-complete-run"));
    fs::remove_file(pins.evidence().join("pins.txt")).expect("removed");
    fs::create_dir(pins.evidence().join("pins.txt")).expect("made");
    let ended = ran(&pins, &args, &Environ::new());
    assert_eq!(
        (ended.exit, ended.stdout.as_str()),
        (2, ""),
        "{}",
        ended.stderr
    );
    assert!(ended.stderr.starts_with("judge-verus: ") && ended.stderr.matches('\n').count() == 1);
    assert!(
        ended.stderr.contains("{parent}/evidence/pins.txt: "),
        "{}",
        ended.stderr
    );
    assert!(document(&pins, "report.json").is_none() && document(&pins, "receipt.json").is_none());
    let report = placed(row("credit-complete-run"));
    fs::create_dir(report.evidence().join("report.json")).expect("made");
    let ended = ran(&report, &args, &Environ::new());
    assert_eq!(
        (ended.exit, ended.stdout.as_str()),
        (2, ""),
        "{}",
        ended.stderr
    );
    assert!(document(&report, "receipt.json").is_none());
}

/// A link planted at `report.json` or at `receipt.json` ends `judge` with exit 2 and the writer's
/// refusal, and the link and the file it names stay as they were.
#[cfg(target_os = "linux")]
#[test]
fn a_judge_output_through_a_link_is_refused_by_the_writer_and_leaves_the_target() {
    for name in ["report.json", "receipt.json"] {
        let placed = placed(row("credit-complete-run"));
        let target = placed.evidence().join("kept.target");
        fs::write(&target, "kept\n").expect("the target is written");
        std::os::unix::fs::symlink(&target, placed.evidence().join(name))
            .expect("the link is made");
        let args = ["judge", "--evidence", "{evidence}", "--revision", "r"];
        let ended = ran(&placed, &args, &Environ::new());
        assert_eq!(ended.exit, 2, "{name}: {}", ended.stderr);
        assert!(
            ended
                .stderr
                .contains("names an existing entry that is not a regular file"),
            "{name}: {}",
            ended.stderr
        );
        assert_eq!(
            fs::read_to_string(&target).expect("the target reads"),
            "kept\n"
        );
        let link = fs::symlink_metadata(placed.evidence().join(name)).expect("the link stands");
        assert!(link.file_type().is_symlink(), "{name}");
    }
}

/// Without `--revision`, `judge` takes the commit `HEAD` names under the top, and null where the top is
/// no repository.
#[cfg(target_os = "linux")]
#[test]
fn judge_without_a_revision_takes_the_commit_head_names() {
    let args = ["judge", "--evidence", "{evidence}", "--revision", ""];
    let outside = placed(row("credit-complete-run"));
    let environ: Environ = vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        (
            "GIT_CEILING_DIRECTORIES".into(),
            outside.top().parent().expect("a parent").into(),
        ),
    ];
    assert_eq!(ran(&outside, &args, &environ).exit, 0);
    let receipt = parsed(&document(&outside, "receipt.json").expect("written"));
    assert_eq!(json::line(at(&receipt, "revision")), "null");
    let inside = placed(row("credit-complete-run"));
    let top = inside.top();
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args([
                "-c",
                "user.name=case",
                "-c",
                "user.email=case@example.invalid",
                "-C",
            ])
            .arg(&top)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &top)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git starts");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "--template="]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "case"]);
    let head = Command::new("git")
        .arg("-C")
        .arg(&top)
        .args(["rev-parse", "HEAD"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .expect("git starts");
    let head = String::from_utf8(head.stdout).expect("UTF-8");
    assert_eq!(ran(&inside, &args, &environ).exit, 0);
    let receipt = parsed(&document(&inside, "receipt.json").expect("written"));
    assert_eq!(utf8(at(&receipt, "revision")), head.trim());
}

/// With `--revision ""` and a stand-in `git` that exits 128, the byte 0xff on Git's standard error
/// ends `judge` with exit 1, one line on standard error and neither document; ASCII on Git's standard
/// error gives `credited: true` in `report.json` and `revision: null` in `receipt.json`.
#[cfg(target_os = "linux")]
#[test]
fn an_undecodable_git_stream_ends_judge_with_exit_1_and_no_document() {
    use std::os::unix::fs::DirBuilderExt;
    let args = ["judge", "--evidence", "{evidence}", "--revision", ""];
    for (written, exit) in [(r"\377", 1), ("fatal: not a repository\\n", 0)] {
        let placed = placed(row("credit-complete-run"));
        let bin = placed.top().parent().expect("a parent").join("bin");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&bin)
            .expect("the stand-in's directory is made");
        crate::fixtures::tests::script(
            &bin.join("git"),
            &format!("#!/bin/sh\nprintf '{written}' >&2\nexit 128\n"),
        );
        let mut path = bin.into_os_string();
        path.push(":/usr/bin:/bin");
        let environ: Environ = vec![("PATH".into(), path)];
        let ended = ran(&placed, &args, &environ);
        assert_eq!(ended.exit, exit, "{written}: {}", ended.stderr);
        let standing = |name: &str| fs::symlink_metadata(placed.evidence().join(name)).is_ok();
        if exit == 1 {
            assert!(
                ended
                    .stderr
                    .starts_with("judge-verus: Git's standard error does not decode as UTF-8: ")
                    && ended.stderr.matches('\n').count() == 1,
                "{}",
                ended.stderr
            );
            assert_eq!(ended.stdout, "");
            assert!(!standing("report.json") && !standing("receipt.json"));
        } else {
            assert_eq!(ended.stderr, "");
            let report = parsed(&document(&placed, "report.json").expect("written"));
            assert_eq!(json::line(at(&report, "credited")), "true");
            let receipt = parsed(&document(&placed, "receipt.json").expect("written"));
            assert_eq!(json::line(at(&receipt, "revision")), "null");
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn judge_strips_git_s_revision_as_python_s_strip_does() {
    use std::os::unix::fs::DirBuilderExt;
    let id = "0123456789abcdef0123456789abcdef01234567";
    let placed = placed(row("credit-complete-run"));
    let bin = placed.top().parent().expect("a parent").join("bin");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&bin)
        .expect("the stand-in's directory is made");
    crate::fixtures::tests::script(
        &bin.join("git"),
        &format!("#!/bin/sh\nprintf '\\037{id}\\037\\n'\n"),
    );
    let mut path = bin.into_os_string();
    path.push(":/usr/bin:/bin");
    let environ: Environ = vec![("PATH".into(), path)];
    let args = ["judge", "--evidence", "{evidence}", "--revision", ""];
    let ended = ran(&placed, &args, &environ);
    assert_eq!(ended.exit, 0, "{}", ended.stderr);
    let receipt = parsed(&document(&placed, "receipt.json").expect("written"));
    assert_eq!(utf8(at(&receipt, "revision")), id);
}

/// A credited run with a declared source outside the top ends `derive` with exit 2 and `judge` with
/// exit 1, each with one line; a dependency name that holds a NUL ends both with exit 1.
#[cfg(target_os = "linux")]
#[test]
fn an_error_of_another_class_ends_each_word_with_one_line() {
    for (name, words, derive, judge) in [
        (
            "credit-declared-source-outside-the-top",
            " is not in the subpath of ",
            2,
            1,
        ),
        ("deps-verus-d-a-nul-in-a-name", "embedded null byte", 1, 1),
    ] {
        for (word, exit) in [("derive", derive), ("judge", judge)] {
            let placed = placed(row(name));
            let args = [word, "--evidence", "{evidence}", "--revision", "r"];
            let ended = ran(&placed, &args, &Environ::new());
            assert_eq!(
                (ended.exit, ended.stdout.as_str()),
                (exit, ""),
                "{name} {word}"
            );
            assert!(
                ended.stderr.starts_with("judge-verus: "),
                "{}",
                ended.stderr
            );
            assert!(ended.stderr.contains(words), "{}", ended.stderr);
            assert_eq!(ended.stderr.matches('\n').count(), 1, "{}", ended.stderr);
            assert!(document(&placed, "report.json").is_none(), "{name} {word}");
        }
    }
}

#[test]
fn derive_prints_the_report_and_the_receipt_and_writes_nothing() {
    let placed = placed(row("results-exit-1"));
    let listing = || {
        let mut names: Vec<_> = fs::read_dir(placed.evidence())
            .expect("the evidence lists")
            .map(|entry| {
                let entry = entry.expect("an entry");
                let bytes = fs::read(entry.path()).expect("an evidence file reads");
                (entry.file_name(), hexdigest(&bytes))
            })
            .collect();
        names.sort();
        names
    };
    let before = listing();
    let ended = ran(
        &placed,
        &["derive", "--evidence", "{evidence}", "--revision", "r"],
        &Environ::new(),
    );
    assert_eq!((ended.exit, ended.stderr.as_str()), (0, ""));
    let printed = parsed(&ended.stdout);
    let keys: Vec<String> = printed.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["receipt", "report"]);
    assert_eq!(json::line(at(members(at(&printed, "report")), "code")), "1");
    assert_eq!(listing(), before);
    for (args, option) in [
        (&["derive", "--evidence", "{evidence}"][..], "--revision"),
        (&["derive", "--revision", "r"][..], "--evidence"),
        (
            &["derive", "--evidence", "", "--revision", "r"][..],
            "--evidence",
        ),
        (&["judge", "--revision", "r"][..], "--evidence"),
    ] {
        let ended = ran(&placed, args, &Environ::new());
        assert_eq!(ended.exit, 2, "{args:?}");
        let fault = format!("judge-verus: error: {} needs {option}\n", args[0]);
        assert!(ended.stderr.ends_with(&fault), "{}", ended.stderr);
    }
    assert_eq!(listing(), before);
    let judged = ran(
        &placed,
        &["judge", "--evidence", "{evidence}", "--revision", "r"],
        &Environ::new(),
    );
    assert_eq!(judged.exit, 1, "{}", judged.stderr);
    assert_eq!(listing().len(), before.len() + 2);
}

/// `committed` prints the declaration, the inventory, every package source in path order and each
/// declared source in name order, with all paths rooted at the top.
#[test]
fn committed_lists_the_declaration_the_inventory_and_the_scanned_sources() {
    let placed = placed(row("credit-complete-run"));
    let ended = ran(&placed, &["committed"], &Environ::new());
    assert_eq!((ended.exit, ended.stderr.as_str()), (0, ""));
    let listed: Vec<String> = items(&json::parse(&ended.stdout).expect("JSON"))
        .iter()
        .map(|path| utf8(path).to_owned())
        .collect();
    assert_eq!(
        listed,
        [
            "{top}/verification/verus/expected.json",
            "{top}/verification/verus/inventory.json",
            "{top}/verification/verus/src/lib.rs",
            "{top}/verification/verus/src/owners.rs",
            "{top}/verification/verus/src/proof.rs",
            "{top}/crates/kestrike/src/arithmetic.rs",
            "{top}/crates/kestrike/src/window.rs",
        ]
    );
    assert_eq!(
        committed(&placed.top()).expect("listed").len(),
        listed.len()
    );
    fs::write(placed.top().join("verification/verus/expected.json"), "{").expect("written");
    let ended = ran(&placed, &["committed"], &Environ::new());
    assert_eq!(ended.exit, 2);
    assert!(
        ended
            .stderr
            .starts_with("judge-verus: unreadable {top}/verification/verus/expected.json: ")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn an_evidence_file_under_a_write_lease_is_bound_once_its_holder_releases_it() {
    use std::os::fd::AsRawFd;
    let placed = placed(row("credit-complete-run"));
    let earlier = placed.evidence().join("report.json");
    let Some(held) = crate::verus::judgment::tests::leased(&earlier, b"an earlier report\n") else {
        eprintln!("the lease is passed over: the file system refuses a write lease");
        return;
    };
    let fd = held.as_raw_fd();
    let Derived { report, receipt } = std::thread::scope(|scope| {
        let deriving = scope.spawn(|| derived(&placed, &Environ::new()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        // SAFETY: `held` keeps `fd` open through this `fcntl` call.
        while unsafe { libc::fcntl(fd, libc::F_GETLEASE) } == libc::F_WRLCK {
            if std::time::Instant::now() >= deadline {
                // SAFETY: `held` keeps `fd` open through this `fcntl` call.
                unsafe { libc::fcntl(fd, libc::F_SETLEASE, libc::F_UNLCK) };
                let _ = deriving.join();
                panic!("no open broke the write lease within 10 seconds");
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        // SAFETY: `held` keeps `fd` open through this `fcntl` call.
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETLEASE, libc::F_UNLCK) },
            0
        );
        deriving.join().expect("the derivation returns")
    });
    drop(held);
    let inputs = members(at(members(&receipt), "inputs"));
    assert_eq!(
        utf8(at(inputs, "report.json")),
        hexdigest(b"an earlier report\n")
    );
    assert_eq!(json::line(at(members(&report), "credited")), "true");
}

#[test]
fn a_refused_run_with_a_looping_package_source_ends_with_the_loop_s_error() {
    let revision = || Value::String(Text::from("r"));
    let control = placed(row("exit-124"));
    let derived = derive(
        &control.top(),
        &control.evidence(),
        revision(),
        &Environ::new(),
    )
    .expect("the refused run derives");
    assert_eq!(
        json::line(at(members(&derived.report), "credited")),
        "false"
    );
    let looping = placed(row("exit-124"));
    let link = looping.top().join("verification/verus/src/loop.rs");
    std::os::unix::fs::symlink("loop.rs", &link).expect("the link is made");
    let ended = derive(
        &looping.top(),
        &looping.evidence(),
        revision(),
        &Environ::new(),
    );
    assert!(matches!(ended, Err(Error::Runtime(_))), "{:?}", ended.err());
}

#[test]
fn only_a_document_s_nesting_refusal_reads_as_malformed_evidence() {
    let (top, evidence) = (Path::new("/t"), Path::new("/e"));
    let sentence = format!(" nests deeper than {} levels", super::NESTING);
    for document in [
        "/t/verification/verus/expected.json",
        "/t/verification/verus/inventory.json",
        "/e/identity.json",
    ] {
        let judged = Err(Error::Runtime(format!("{document}{sentence}")));
        let outcome = super::outcome(top, evidence, judged).expect("a report's outcome");
        let reason = outcome.reason.expect("a reason");
        assert!(reason.starts_with("malformed evidence: "), "{reason}");
    }
    for words in [
        format!("a link loop at /t/src/x{sentence}"),
        format!("{} at byte 7 of a loop", json::DEPTH_REASON),
    ] {
        let judged = Err(Error::Runtime(words.clone()));
        let passed = super::outcome(top, evidence, judged);
        assert!(matches!(passed, Err(Error::Runtime(_))), "{words}");
    }
}

#[cfg(target_os = "linux")]
const MASKED_TOP: &str = "KESTRIKE_VERUS_MASKED_CASE_TOP";

#[cfg(target_os = "linux")]
const MASKED_STARTED: &str = "KESTRIKE_VERUS_MASKED_CASE_STARTED";

/// A child that claims the start `MASKED_STARTED` names runs `judge` over the top `MASKED_TOP` names
/// under the file creation mask 0o777 (0o077 for the control) and exits with `command`'s return value
/// plus 40.
#[cfg(target_os = "linux")]
#[test]
fn a_written_report_that_does_not_open_ends_judge_with_exit_2_and_no_receipt() {
    if crate::restart::started_again(MASKED_STARTED).is_some() {
        let top = std::env::var_os(MASKED_TOP).expect("the role is given a top");
        let mask = if std::env::var_os("KESTRIKE_VERUS_MASKED_CASE_CONTROL").is_some() {
            0o077
        } else {
            0o777
        };
        // SAFETY: `umask` changes only the child process's mask. The child exits through
        // `std::process::exit`.
        unsafe { libc::umask(mask) };
        let args = ["judge", "--evidence", ".", "--revision", "r"].map(OsString::from);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = command(Path::new(&top), &args, &Environ::new(), &mut out, &mut err);
        std::process::exit(i32::from(exit) + 40);
    }
    let role = |placed: &Placed, control: bool| {
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args([
                "--exact",
                "verus::receipt::tests::a_written_report_that_does_not_open_ends_judge_with_exit_2_and_no_receipt",
                "--test-threads=1",
            ])
            .env(MASKED_TOP, placed.top())
            .env_remove("KESTRIKE_VERUS_MASKED_CASE_CONTROL")
            .current_dir(placed.evidence())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if control {
            command.env("KESTRIKE_VERUS_MASKED_CASE_CONTROL", "1");
        }
        let start = crate::restart::Start::of(&mut command, MASKED_STARTED);
        let code = command.status().expect("the role starts").code();
        start.expect_taken();
        code
    };
    let control = placed(row("credit-complete-run"));
    assert_eq!(role(&control, true), Some(40));
    assert!(document(&control, "receipt.json").is_some());
    let masked = placed(row("credit-complete-run"));
    let code = role(&masked, false);
    let report = masked.evidence().join("report.json");
    if fs::File::open(&report).is_ok() {
        eprintln!("the masked report is passed over: this process opens a file of mode 000");
        return;
    }
    assert_eq!(code, Some(42));
    let standing = |name: &str| fs::symlink_metadata(masked.evidence().join(name));
    assert!(standing("report.json").is_ok());
    assert!(
        standing("receipt.json").is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    );
}
