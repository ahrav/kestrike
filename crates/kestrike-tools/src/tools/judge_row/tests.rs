//! The judge's unit cases: the recorded decisions, the refusals of a detail, the words of a
//! command line and the row of a ledger. No case starts a process.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

use super::{
    Capture, Ended, Key, Outcome, Run, Selection, Verdict, decide, detail, ending, judged,
    rendered, request, row,
};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;

const PIN: &str = "1.99.0";

/// A ledger's path from the tree's top, as a command line names it.
const LEDGER: &str = "contract/ledger.json";

/// The directory that takes the place of `{scratch}` in a recorded stream: a run's scratch
/// directory, with the copy in `tree` and the build in `target`.
const SCRATCH: &str = "/tmp/judge-row-recorded";

/// One row of `recorded.json`: a selection, what a run left, and the exit and detail it decides.
struct Case {
    name: String,
    selection: Selection,
    capture: Capture,
    exit: u8,
    detail: String,
}

fn text(case: &Object, name: &str) -> String {
    match case.get(name) {
        Some(Value::String(text)) => text.to_str().expect("text").replace("{scratch}", SCRATCH),
        other => panic!("{name} is {other:?}"),
    }
}

/// The member `ended` of a row: a status, `limit`, a signal to the judge, or null for a command
/// that did not start.
fn ended(case: &Object) -> Option<Ended> {
    let small = |number: &crate::json::Integer| number.to_string().parse().expect("a small number");
    match case.get("ended") {
        Some(Value::Integer(status)) => Some(Ended::Status(small(status))),
        Some(Value::String(limit)) if *limit == "limit" => Some(Ended::Limit),
        Some(Value::Object(signal)) => match signal.get("signal") {
            Some(Value::Integer(signal)) => Some(Ended::Signal(small(signal))),
            other => panic!("a signal is {other:?}"),
        },
        Some(Value::Null) => None,
        other => panic!("ended is {other:?}"),
    }
}

fn cases() -> Vec<Case> {
    let recorded = json::parse(include_str!("recorded.json")).expect("the recorded cases parse");
    let Value::Object(recorded) = recorded else {
        panic!("the recorded cases are no object");
    };
    let Some(Value::Array(cases)) = recorded.get("cases") else {
        panic!("the record holds no cases");
    };
    let case = |case: &Value| {
        let Value::Object(case) = case else {
            panic!("{case:?} is no case");
        };
        let Some(Value::Array(tests)) = case.get("tests") else {
            panic!("a case selects no tests");
        };
        let id = |test: &Value| match test {
            Value::String(id) => id.to_str().expect("text").to_owned(),
            other => panic!("{other:?} is no test id"),
        };
        let Some(Value::Integer(exit)) = case.get("exit") else {
            panic!("a case states no exit");
        };
        Case {
            name: text(case, "name"),
            selection: Selection {
                target: text(case, "target"),
                tests: tests.iter().map(id).collect(),
            },
            capture: Capture {
                probe: text(case, "probe"),
                stdout: text(case, "stdout"),
                stderr: text(case, "stderr"),
                ended: ended(case),
            },
            exit: exit.to_string().parse().expect("an exit code"),
            detail: text(case, "detail"),
        }
    };
    cases.iter().map(case).collect()
}

/// The outcome and the detail a run of `case` writes: its decision's, with the copy's path cut.
fn decided(case: &Case) -> (Outcome, Result<String, String>) {
    let Verdict {
        outcome,
        detail: raw,
    } = decide(&case.selection, PIN, &case.capture);
    (outcome, detail(&raw, &Path::new(SCRATCH).join("tree")))
}

/// A tracker word made of two pieces, so the word stands whole in no line of this file.
fn word(head: &str, tail: &str) -> String {
    [head, tail].concat()
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// Each recorded row holds what a run of the judge's command left at the commit the record
/// names, whole or cut short, and the judge decides each as the row states.
#[test]
fn each_recorded_case_decides_as_its_row_states() {
    let cases = cases();
    let required = ["credit", "failed check", "missing witness", "version drift"];
    let stopped = [
        "timeout",
        "status 124",
        "status 130",
        "status 137",
        "status 143",
        "killed test executable",
    ];
    let unjudged = [
        "build failure",
        "empty streams",
        "crashed test executable",
        "killed compiler",
        "summary cut short",
    ];
    let failed = [
        "two failed checks",
        "failed check that prints the report of a killed test executable",
    ];
    for name in required
        .iter()
        .chain(&stopped)
        .chain(&unjudged)
        .chain(&failed)
    {
        assert!(
            cases.iter().any(|case| case.name == *name),
            "no recorded case {name}"
        );
    }
    for case in &cases {
        let (outcome, detail) = decided(case);
        let stated = (case.exit, Ok(case.detail.as_str()));
        assert_eq!((outcome.exit(), detail.as_deref()), stated, "{}", case.name);
    }
}

/// Cargo's report that a signal ended the target's test executable reads as that executable's
/// status, 128 plus the signal's number: incomplete for the three signals that stop a run from
/// outside, and for no other. A signal of a crash, and a report that names another program or
/// another target's executable, leave the run to the rules behind, which give no verdict.
#[test]
fn a_reported_signal_of_the_test_executable_is_incomplete_for_a_stop_from_outside_alone() {
    let cases = cases();
    let killed = cases
        .iter()
        .find(|case| case.name == "killed test executable");
    let killed = killed.expect("the killed case");
    let report = "(signal: 9, SIGKILL: kill)";
    assert!(killed.capture.stderr.contains(report), "the row's report");
    let decided = |stderr: String, target: &str| {
        let capture = Capture {
            probe: killed.capture.probe.clone(),
            stdout: killed.capture.stdout.clone(),
            stderr,
            ended: killed.capture.ended,
        };
        let selection = Selection {
            target: target.to_owned(),
            tests: killed.selection.tests.clone(),
        };
        decide(&selection, PIN, &capture)
    };
    let signalled = |signal: &str| killed.capture.stderr.replace(report, signal);
    for (signal, number) in [
        ("(signal: 2, SIGINT: terminal interrupt signal)", 2),
        (report, 9),
        ("(signal: 15, SIGTERM: termination signal)", 15),
    ] {
        let stated = Verdict {
            outcome: Outcome::Incomplete,
            detail: format!("the test executable of storage_unit ended by signal {number}"),
        };
        assert_eq!(decided(signalled(signal), "storage_unit"), stated);
    }
    for signal in [
        "(signal: 6, SIGABRT: process abort signal)",
        "(signal: 11, SIGSEGV: invalid memory reference)",
        "(signal: 4294967424, SIGKILL: kill)",
        "(exit status: 101)",
    ] {
        let verdict = decided(signalled(signal), "storage_unit");
        assert_eq!(verdict.outcome, Outcome::Failure, "{signal}");
    }
    let other = killed.capture.stderr.clone();
    assert_eq!(decided(other, "net_unit").outcome, Outcome::Failure);
    let longer = killed
        .capture
        .stderr
        .replace("storage_unit-", "storage_unit_more-");
    assert_eq!(
        decided(longer, "storage_unit").outcome,
        Outcome::Failure,
        "an executable whose name the target's name opens"
    );
}

/// An ignored test did not run, so its line is no result line of a selected test.
#[test]
fn an_ignored_selected_test_is_a_mismatch() {
    let header =
        "     Running src/storage_unit.rs (target/debug/deps/storage_unit-0123456789abcdef)";
    let summary = "test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 3 filtered out; \
                   finished in 0.00s";
    let capture = Capture {
        probe: format!("cargo {PIN} (0123abcd 2026-01-01)"),
        stdout: format!("\nrunning 1 test\ntest a::b ... ignored\n\n{summary}\n"),
        stderr: format!("{header}\n"),
        ended: Some(Ended::Status(0)),
    };
    let selection = Selection {
        target: "storage_unit".to_owned(),
        tests: vec!["a::b".to_owned()],
    };
    let stated = Verdict {
        outcome: Outcome::Mismatch,
        detail: "a::b: not run".to_owned(),
    };
    assert_eq!(decide(&selection, PIN, &capture), stated);
}

/// The copy's path is cut from a detail. A detail that then still holds an absolute path, or
/// that holds a text in a form the tracker-reference rule fails, ends the run with exit 2 and one
/// line, and the receipt of each recorded case holds no scratch root.
#[test]
fn a_detail_with_an_absolute_path_or_a_tracker_reference_is_refused_with_exit_2() {
    let tree = Path::new(SCRATCH).join("tree");
    let run = |said: &str| {
        let cut = detail(&format!("a::b: failed: {said}"), &tree);
        ending(cut.map(|detail| (Outcome::Mismatch, format!("{detail}\n"))))
    };
    let cut = run(&format!(
        "{SCRATCH}/tree/crates/kestrike/src/lib.rs is short"
    ));
    let cut = cut.expect_err("a mismatch");
    assert_eq!(cut.code, 1);
    assert_eq!(
        cut.stdout,
        "a::b: failed: crates/kestrike/src/lib.rs is short\n"
    );
    let (issue, review) = (word("iss", "ue"), word("P", "R"));
    let request = word("pull req", "uest");
    let held = [
        (
            format!("{SCRATCH}/target/debug/deps/x is short"),
            "an absolute path",
        ),
        ("/etc/hosts is short".to_owned(), "an absolute path"),
        ("left: \"/home/user\"".to_owned(), "an absolute path"),
        ("see //build.host/x".to_owned(), "an absolute path"),
        (format!("see {}12", '#'), "a tracker reference"),
        (format!("see {issue} 12"), "a tracker reference"),
        (
            format!("see {} 12", word("tic", "ket")),
            "a tracker reference",
        ),
        (format!("see {request} 12"), "a tracker reference"),
        (format!("see {review} 12"), "a tracker reference"),
        (
            format!("see {} 12", word("merge req", "uest")),
            "a tracker reference",
        ),
        (
            format!("see github.com/owner/name/{issue}s/12"),
            "a tracker reference",
        ),
        (format!("see owner/name{}12", '#'), "a tracker reference"),
        (
            format!("the blotter {issue} of that tracker"),
            "a tracker reference",
        ),
        (
            format!("the blotter {request} of that tracker"),
            "a tracker reference",
        ),
        (
            format!("the blotter {review} of that tracker"),
            "a tracker reference",
        ),
        (format!("{issue}: 12 is its number"), "a tracker reference"),
        (
            format!("{}=12 is its number", word("pull_req", "uest")),
            "a tracker reference",
        ),
        (format!("see {request}\n12"), "a tracker reference"),
    ];
    for (said, what) in held {
        let refused = run(&said).expect_err("a refusal");
        assert_eq!(
            (refused.code, refused.stdout.as_str(), refused.named),
            (2, "", true),
            "{said}"
        );
        let opening = format!("the detail holds {what}");
        assert!(
            refused.stderr.starts_with(&opening),
            "{said}: {}",
            refused.stderr
        );
        assert!(!refused.stderr.contains('\n'), "{said}: {}", refused.stderr);
    }
    let mut cut = 0;
    for case in cases() {
        let raw = decide(&case.selection, PIN, &case.capture).detail;
        cut += usize::from(raw.contains(SCRATCH));
        let (outcome, detail) = decided(&case);
        let detail = detail.expect("a recorded detail is clean");
        let inputs = BTreeMap::from([("Cargo.lock".to_owned(), "0".repeat(64))]);
        let key = Key {
            row: "d-recorded",
            mode: "live",
            command: &case.selection.tests,
            inputs: &inputs,
            version: Some(PIN),
            outcome: outcome.word(),
            detail: &detail,
        };
        let run = Run {
            started: "2026-12-15T00:00:00Z",
            seconds: 1.5,
            commit: &"0".repeat(40),
        };
        let receipt = rendered(&key, &run).expect("a receipt");
        assert!(!receipt.contains(SCRATCH), "{}: {receipt}", case.name);
    }
    assert!(
        cut > 0,
        "no recorded detail holds the copy's path ahead of its cut"
    );
}

#[test]
fn a_receipt_is_its_key_and_its_run_as_one_indented_object() {
    let digests = ["1".repeat(64), "2".repeat(64)];
    let inputs = BTreeMap::from([
        ("Cargo.toml".to_owned(), digests[1].clone()),
        ("Cargo.lock".to_owned(), digests[0].clone()),
    ]);
    let command = ["cargo", "test"].map(str::to_owned);
    let mut key = Key {
        row: "d-row",
        mode: "mutant",
        command: &command,
        inputs: &inputs,
        version: None,
        outcome: Outcome::Mismatch.word(),
        detail: "a::b: failed: said \"so\"",
    };
    let run = Run {
        started: "2026-12-15T00:00:00Z",
        seconds: 1.5,
        commit: "0123",
    };
    let lines = [
        "{",
        "  \"key\": {",
        "    \"row\": \"d-row\",",
        "    \"mode\": \"mutant\",",
        "    \"command\": [",
        "      \"cargo\",",
        "      \"test\"",
        "    ],",
        "    \"inputs\": {",
        &format!("      \"Cargo.lock\": \"{}\",", digests[0]),
        &format!("      \"Cargo.toml\": \"{}\"", digests[1]),
        "    },",
        "    \"tool\": {",
        "      \"name\": \"cargo-test\",",
        "      \"version\": null,",
        "      \"sha256\": null",
        "    },",
        "    \"outcome\": \"mismatch\",",
        "    \"detail\": \"a::b: failed: said \\\"so\\\"\"",
        "  },",
        "  \"run\": {",
        "    \"started\": \"2026-12-15T00:00:00Z\",",
        "    \"seconds\": 1.5,",
        "    \"commit\": \"0123\"",
        "  }",
        "}",
        "",
    ];
    assert_eq!(rendered(&key, &run), Ok(lines.join("\n")));
    key.version = Some(PIN);
    let pinned = rendered(&key, &run).expect("a receipt");
    assert!(pinned.contains("\"version\": \"1.99.0\","), "{pinned}");
    let named = format!("d-{} 12", word("P", "R"));
    key.row = &named;
    let refused = rendered(&key, &run).expect_err("a refusal");
    assert!(
        refused.starts_with("the receipt holds a tracker reference: "),
        "{refused}"
    );
}

/// A run that selects no test, or whose command did not start, gives no credit whatever its
/// streams hold.
#[test]
fn a_capture_of_no_selected_test_is_no_credit() {
    let cases = cases();
    let credit = cases.iter().find(|case| case.name == "credit");
    let credit = credit.expect("the credited case");
    let selection = Selection {
        target: credit.selection.target.clone(),
        tests: Vec::new(),
    };
    let stated = Verdict {
        outcome: Outcome::Failure,
        detail: "no test of the row ran".to_owned(),
    };
    assert_eq!(decide(&selection, PIN, &credit.capture), stated);
}

#[test]
fn a_command_line_in_the_grammar_reads_as_its_row_its_ledger_its_selection_its_receipt_and_its_mode()
 {
    let grammar = [
        "d-row",
        "--ledger",
        LEDGER,
        "--lane",
        "workspace",
        "--test",
        "a::b",
        "--test",
        "a::c",
    ];
    let live = request(&words(&[&grammar[..], &["--receipt", "out.json"]].concat()));
    let live = live.expect("a request");
    assert_eq!((live.row.as_str(), live.mutant), ("d-row", false));
    assert_eq!(live.ledger, LEDGER);
    assert_eq!(live.receipt, Path::new("out.json"));
    assert_eq!(live.selection.tests, ["a::b", "a::c"]);
    assert_eq!(
        (live.selection.target.as_str(), live.selection.executable()),
        ("lib", "kestrike")
    );

    let grammar = [
        "d-row",
        "--ledger",
        "other/ledger.json",
        "--lane",
        "workspace",
        "--target",
        "net_unit",
        "--test",
        "a::b",
    ];
    let mutant = request(&words(
        &[&grammar[..], &["--receipt", "out.json", "--mutant"]].concat(),
    ));
    let mutant = mutant.expect("a request");
    assert!(mutant.mutant);
    assert_eq!(mutant.ledger, "other/ledger.json");
    assert_eq!(mutant.selection.executable(), "net_unit");

    let file = OsString::from_vec(b"out-\xff.json".to_vec());
    let mut bytes = words(&[
        "d-row",
        "--ledger",
        LEDGER,
        "--lane",
        "workspace",
        "--test",
        "a::b",
        "--receipt",
    ]);
    bytes.push(file.clone());
    let kept = request(&bytes).expect("a request");
    assert_eq!(
        kept.receipt,
        Path::new(&file),
        "a path that is no UTF-8 is kept as given"
    );
}

/// Each form outside the grammar is refused by its own reason. The ledger's path is a word of
/// the grammar with no value to fall back on: a command line without one, with two, or with a
/// path that is empty, absolute or holds a `..` component names no ledger of the tree.
#[test]
fn a_command_line_outside_the_grammar_is_refused_with_its_reason() {
    let lanes = [
        "miri", "loom", "quint", "long-run", "verus", "kani", "tlc", "genmc", "bench",
    ];
    let lanes = lanes.map(|lane| {
        let said = format!("argument --lane: the judge runs no lane '{lane}'");
        let rest = ["--lane", lane, "--test", "a::b", "--receipt", "out.json"];
        ([&["--ledger", LEDGER], &rest[..]].concat(), said)
    });
    let workspace = ["--lane", "workspace"];
    let held = ["--ledger", LEDGER, "--lane", "workspace"];
    let rest = ["--test", "a::b", "--receipt", "out.json"];
    let ledgers = [
        (vec![], "--ledger stands 0 times, not once"),
        (
            vec!["--ledger", LEDGER, "--ledger", "other/ledger.json"],
            "--ledger stands 2 times, not once",
        ),
        (
            vec!["--ledger", ""],
            "argument --ledger: no path of a ledger in the tree: ''",
        ),
        (
            vec!["--ledger", "/contract/ledger.json"],
            "argument --ledger: no path of a ledger in the tree: /contract/ledger.json is absolute",
        ),
        (
            vec!["--ledger", "contract/../../ledger.json"],
            "argument --ledger: no path of a ledger in the tree: contract/../../ledger.json holds \
             a .. component",
        ),
    ];
    let ledgers = ledgers.map(|(ledger, said)| ([&ledger[..], &workspace, &rest].concat(), said));
    let others = [
        (
            [&held[..], &["--target", "kestrike"], &rest].concat(),
            "argument --target: no cargo target of a row: 'kestrike'",
        ),
        (
            [
                &held[..],
                &["--test", "storage::a b", "--receipt", "out.json"],
            ]
            .concat(),
            "argument --test: no test id of [A-Za-z0-9_:]+: 'storage::a b'",
        ),
        (
            [&held[..], &workspace, &rest].concat(),
            "--lane stands 2 times, not once",
        ),
        (
            [&["--ledger", LEDGER], &rest[..]].concat(),
            "--lane stands 0 times, not once",
        ),
        (
            [&held[..], &["--target", "lib", "--target", "lib"], &rest].concat(),
            "--target stands 2 times, not once",
        ),
        (
            [&held[..], &rest, &["--test", "a::b"]].concat(),
            "--test names a::b twice",
        ),
        (
            [&held[..], &["--receipt", "out.json"]].concat(),
            "--test stands 0 times, and a row selects a test",
        ),
        (
            [&held[..], &["--test", "a::b"]].concat(),
            "--receipt stands 0 times, not once",
        ),
        (
            [&held[..], &rest, &["--replay"]].concat(),
            "unrecognized arguments: --replay",
        ),
        (
            [&held[..], &rest, &["b\nc"]].concat(),
            "unrecognized arguments: b\nc",
        ),
        (
            [&held[..], &rest, &["--mutant", "--mutant"]].concat(),
            "--mutant stands 2 times, not once",
        ),
    ];
    let others = ledgers.into_iter().chain(others);
    let others = others.map(|(words, said)| (words, said.to_owned()));
    for (given, said) in lanes.into_iter().chain(others) {
        let refused = request(&words(&[&["d-row"], &given[..]].concat()));
        assert_eq!(refused, Err(said), "{given:?}");
    }
    let unnamed = request(&words(&[&held[..], &rest].concat()));
    assert!(unnamed.is_err(), "a command line without a row");
}

/// A row's mutant holds the text its own check prints under the change. A mutant without one, or
/// with an empty one, names no check, and its row is refused as a row without a mutant.
#[test]
fn a_row_is_read_by_its_id_with_its_statement_path_and_its_mutant() {
    let ledger = r#"{"rows": [
        {"id": "d-a", "statement": {"path": "s.rs"},
         "mutant": {"path": "m.rs", "old": "1", "new": "2", "expect": "the limit"}},
        {"id": "d-b", "statement": {"path": "s.rs"},
         "mutant": {"path": "m.rs", "old": "1", "expect": "the limit"}},
        {"id": "d-c", "mutant": {"path": "m.rs", "old": "1", "new": "2", "expect": "the limit"}},
        {"id": "d-d"}, {"id": "d-d"},
        {"id": "d-f", "statement": {"path": "s.rs"},
         "mutant": {"path": "m.rs", "old": "1", "new": "2"}},
        {"id": "d-g", "statement": {"path": "s.rs"},
         "mutant": {"path": "m.rs", "old": "1", "new": "2", "expect": ""}}]}"#;
    let read = row(ledger, "d-a").expect("a row");
    let mutant = [
        read.mutant.path.as_str(),
        read.mutant.old.as_str(),
        read.mutant.new.as_str(),
        read.mutant.expect.as_str(),
    ];
    assert_eq!(
        (read.statement.as_str(), mutant),
        ("s.rs", ["m.rs", "1", "2", "the limit"])
    );
    let unchanged = |id: &str| {
        format!("the row {id} holds no mutant of a path, an old, a new and an expected text")
    };
    let refused = [
        ("d-b", unchanged("d-b")),
        ("d-c", "the row d-c names no statement path".to_owned()),
        ("d-d", "the ledger holds no single row d-d".to_owned()),
        ("d-e", "the ledger holds no single row d-e".to_owned()),
        ("d-f", unchanged("d-f")),
        ("d-g", unchanged("d-g")),
    ];
    for (id, said) in refused {
        assert_eq!(row(ledger, id).err(), Some(said));
    }
    assert!(row("[", "d-a").is_err_and(|said| said.starts_with("the ledger is no JSON")));
}

/// A run reads the words and then the row, from the ledger the words name: of two ledgers that
/// hold one row id, each is read by its own path. The run starts no lane, so a command line in
/// the grammar ends as every other lane word does: one line, exit 2 and no receipt.
#[test]
fn a_run_reads_the_words_and_the_row_and_refuses_the_lane_word_workspace_with_exit_2() {
    let scratch = Scratch::new("judge-row");
    let receipt = scratch.0.join("receipt.json");
    let file = receipt.to_str().expect("a text path");
    let run = |ledger: &str, row: &str| {
        let grammar = [
            row,
            "--ledger",
            ledger,
            "--lane",
            "workspace",
            "--test",
            "a::b",
            "--receipt",
            file,
        ];
        let refused = ending(judged(&scratch.0, &words(&grammar))).expect_err("a refusal");
        assert_eq!(
            (refused.code, refused.stdout.as_str(), refused.named),
            (2, "", true)
        );
        assert!(!receipt.exists(), "{row}: a receipt is written");
        refused.stderr
    };
    let (first, second) = ("first/ledger.json", "second/ledger.json");
    assert!(run(first, "d-a").starts_with("first/ledger.json cannot be read: "));
    let whole = r#"{"rows": [{"id": "d-a", "statement": {"path": "s.rs"},
        "mutant": {"path": "m.rs", "old": "1", "new": "2", "expect": "the limit"}}]}"#;
    let short = r#"{"rows": [{"id": "d-a", "mutant": {"path": "m.rs"}}]}"#;
    for (ledger, text) in [(first, whole), (second, short)] {
        let file = scratch.0.join(ledger);
        fs::create_dir(file.parent().expect("a directory")).expect("a directory");
        fs::write(file, text).expect("a ledger");
    }
    assert_eq!(run(first, "d-a"), "the judge runs no lane 'workspace'");
    assert_eq!(run(second, "d-a"), "the row d-a names no statement path");
    assert_eq!(run(first, "d-b"), "the ledger holds no single row d-b");
}
