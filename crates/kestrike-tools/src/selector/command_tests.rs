use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::{HELP, USAGE, serve};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;

const LOOM_HEADER: &str =
    "     Running unittests src/lib.rs (/tmp/loom-target/release/deps/kestrike-9b91aa9cade47514)";

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn words(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

fn served(args: &[&str]) -> (u8, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = serve(&top(), &words(args), &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8 streams");
    (code, text(out), text(err))
}

fn at<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(value, |value, key| match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("{key} in {value:?}")),
        other => panic!("{other:?} is no object"),
    })
}

fn names(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.to_str().expect("UTF-8").to_owned(),
                other => panic!("{other:?} is no name"),
            })
            .collect(),
        other => panic!("{other:?} is no list"),
    }
}

fn declared() -> Value {
    let (code, out, err) = served(&["inventory"]);
    assert_eq!(code, 0, "{err}");
    json::parse(out.trim_end()).expect("the declared inventory is JSON")
}

fn listing(names: &[String], header: &str) -> String {
    let mut text = format!("{header}\n");
    text.extend(names.iter().map(|name| format!("{name}: test\n")));
    let plural = if names.len() == 1 { "" } else { "s" };
    text.push_str(&format!("\n{} test{plural}, 0 benchmarks\n", names.len()));
    text
}

/// `Loom` writes the listings and a run of the Loom module `credit_model` as its lane makes them: the run
/// marks a runnable test `FAILED` where its name matches `failed` and `ok` otherwise, then lists each
/// ignored test as `ignored` and ends with one summary.
struct Loom {
    scratch: Scratch,
    tests: Vec<String>,
    ignored: Vec<String>,
}

impl Loom {
    fn new() -> Self {
        let inventory = declared();
        let module = at(&inventory, &["loom", "credit_model"]);
        let tests = names(at(module, &["tests"]));
        let ignored = names(at(module, &["ignored"]));
        let scratch = Scratch::new("selector-command");
        let loom = Self {
            scratch,
            tests,
            ignored,
        };
        loom.write("list.txt", &listing(&loom.tests, LOOM_HEADER));
        loom.write("ignored.txt", &listing(&loom.ignored, LOOM_HEADER));
        loom
    }

    fn path(&self, name: &str) -> String {
        self.scratch
            .0
            .join(name)
            .to_str()
            .expect("a UTF-8 path")
            .to_owned()
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.scratch.0.join(name), text).expect("the input is written");
    }

    fn run_text(&self, failed: Option<&str>) -> String {
        let ran: Vec<&String> = self
            .tests
            .iter()
            .filter(|name| !self.ignored.contains(name))
            .collect();
        let mut text = format!("{LOOM_HEADER}\n\nrunning {} tests\n", self.tests.len());
        for name in &ran {
            let outcome = if failed == Some(name.as_str()) {
                "FAILED"
            } else {
                "ok"
            };
            text.push_str(&format!("test {name} ... {outcome}\n"));
        }
        for name in &self.ignored {
            text.push_str(&format!("test {name} ... ignored, needs the fence\n"));
        }
        let failures = usize::from(failed.is_some());
        let status = if failures == 0 { "ok" } else { "FAILED" };
        text.push_str(&format!(
            "\ntest result: {status}. {} passed; {failures} failed; {} ignored; 0 measured; 1484 filtered out; finished in 0.79s\n",
            ran.len() - failures,
            self.ignored.len()
        ));
        text
    }

    fn judged(&self, command: &str, extra: &[&str]) -> (u8, Value, String) {
        let (list, ignored) = (self.path("list.txt"), self.path("ignored.txt"));
        let mut args = vec![
            command,
            "--cfg",
            "loom",
            "--module",
            "credit_model",
            "--list",
            &list,
            "--ignored",
            &ignored,
        ];
        args.extend_from_slice(extra);
        let (code, out, err) = served(&args);
        assert!(
            out.ends_with('\n') && out.matches('\n').count() == 1,
            "{out:?}"
        );
        (
            code,
            json::parse(out.trim_end()).expect("the report is JSON"),
            err,
        )
    }
}

#[test]
fn help_prints_the_judge_s_options_and_exits_0() {
    let (code, out, err) = served(&["-h"]);
    assert_eq!((code, out.as_str(), err.as_str()), (0, HELP, ""));
}

#[test]
fn an_argument_fault_writes_the_usage_and_exits_2() {
    for (args, words) in [
        (
            &[][..],
            "the following arguments are required: command, --cfg, --list, --ignored",
        ),
        (
            &["foo", "--cfg", "loom", "--list", "a", "--ignored", "b"][..],
            "argument command: invalid choice: 'foo' (choose from 'listing', 'run')",
        ),
        (
            &["run", "--cfg", "x", "--list", "a", "--ignored", "b"][..],
            "argument --cfg: invalid choice: 'x' (choose from 'ordinary', 'loom', 'miri', 'miri-sweep', 'qualified', 'asan', 'qemu')",
        ),
        (
            &["run", "--cfg", "loom", "--list", "a", "--ignored", "b"][..],
            "run needs --output and --exit",
        ),
        (
            &[
                "run",
                "--cfg",
                "loom",
                "--list",
                "a",
                "--ignored",
                "b",
                "--output",
                "c",
                "--exit",
                "x",
            ][..],
            "argument --exit: invalid int value: 'x'",
        ),
        (
            &[
                "listing",
                "--cfg",
                "ordinary",
                "--list",
                "a",
                "--ignored",
                "b",
                "--arch",
                "riscv64",
            ][..],
            "argument --arch: invalid choice: 'riscv64' (choose from 'x86_64', 'aarch64')",
        ),
        (
            &[
                "listing",
                "--cfg",
                "ordinary",
                "--list",
                "a",
                "--ignored",
                "b",
                "--inventory",
                "x",
            ][..],
            "unrecognized arguments: --inventory x",
        ),
        (
            &[
                "listing",
                "--cfg",
                "ordinary",
                "--list",
                "a",
                "--ignored",
                "b",
                "--registry",
                "x",
            ][..],
            "unrecognized arguments: --registry x",
        ),
        (
            &[
                "listing",
                "--cfg",
                "ordinary",
                "--list",
                "a",
                "--ignored",
                "b",
                "--outcomes",
                "c",
            ][..],
            "--outcomes needs run and --cfg ordinary",
        ),
        (
            &[
                "run",
                "--cfg",
                "loom",
                "--list",
                "a",
                "--ignored",
                "b",
                "--output",
                "c",
                "--exit",
                "0",
                "--outcomes",
                "d",
            ][..],
            "--outcomes needs run and --cfg ordinary",
        ),
        (
            &[
                "listing",
                "--cfg",
                "ordinary",
                "--list",
                "a",
                "--ignored",
                "b",
                "--shares",
                "tools=2",
            ][..],
            "--shares needs run and --cfg ordinary",
        ),
        (
            &[
                "run",
                "--cfg",
                "asan",
                "--list",
                "a",
                "--ignored",
                "b",
                "--output",
                "c",
                "--exit",
                "0",
                "--shares",
                "tools=2",
            ][..],
            "--shares needs run and --cfg ordinary",
        ),
        (
            &[
                "run",
                "--cfg",
                "ordinary",
                "--list",
                "a",
                "--ignored",
                "b",
                "--output",
                "c",
                "--exit",
                "0",
                "--outcomes",
                "d",
                "--shares",
                "tools=2",
            ][..],
            "--shares takes no --outcomes",
        ),
    ] {
        let (code, out, err) = served(args);
        assert_eq!(code, 2, "{args:?}");
        assert_eq!(out, "", "{args:?}");
        assert_eq!(
            err,
            format!("{USAGE}\nselect-tests: error: {words}\n"),
            "{args:?}"
        );
    }
}

/// The reader refuses each value ahead of any read of the files `a`, `b` and `c`. It takes a count of 256,
/// and the judge then stops at the first of the three, which does not stand. A second status, or a second
/// target, is refused where the last one alone would be read.
#[test]
fn shares_take_a_test_target_and_a_count_of_2_to_256() {
    let judged = |value: &str| {
        let mut args = vec!["run", "--cfg", "ordinary", "--list", "a", "--ignored", "b"];
        args.extend(["--output", "c", "--exit", "0", "--shares", value]);
        served(&args)
    };
    for value in [
        "tools",
        "tools=",
        "tools=0",
        "tools=1",
        "tools=+2",
        "tools=2x",
        "tools=257",
        "=2",
        "doc:kestrike_tools=2",
    ] {
        let form = "TARGET=N, TARGET no doc: target and N from 2 to 256";
        let words = format!("argument --shares: invalid value: '{value}' ({form})");
        let refusal = format!("{USAGE}\nselect-tests: error: {words}\n");
        assert_eq!(judged(value), (2, String::new(), refusal), "{value}");
    }
    let (code, _, err) = judged("tools=256");
    assert_eq!(code, 2);
    let unread = "select-tests: unreadable input a: ";
    assert!(err.starts_with(unread), "{err}");
    for more in [["--exit", "0"], ["--shares", "other=2"]] {
        let mut args = vec!["run", "--cfg", "ordinary", "--list", "a", "--ignored", "b"];
        args.extend(["--output", "c", "--exit", "1", "--shares", "tools=2"]);
        args.extend(more);
        let words = "--shares takes one --exit and no second --shares";
        let refusal = format!("{USAGE}\nselect-tests: error: {words}\n");
        assert_eq!(served(&args), (2, String::new(), refusal), "{more:?}");
    }
}

#[test]
fn a_credited_loom_listing_and_run_write_one_report_and_nothing_on_standard_error() {
    let loom = Loom::new();
    let (code, report, err) = loom.judged("listing", &["--today", "2026-01-01"]);
    assert_eq!(code, 0, "{report:?}");
    assert!(
        err.lines()
            .all(|line| line.starts_with("select-tests: policy gap: ")),
        "{err}"
    );
    assert_eq!(at(&report, &["verdict"]), &Value::String("credited".into()));
    assert_eq!(
        at(&report, &["module"]),
        &Value::String("credit_model".into())
    );
    assert_eq!(at(&report, &["reason"]), &Value::Null);
    loom.write("run.txt", &loom.run_text(None));
    let output = loom.path("run.txt");
    let (code, report, _) = loom.judged(
        "run",
        &["--output", &output, "--exit", "0", "--today", "2026-01-01"],
    );
    assert_eq!(code, 0, "{report:?}");
    let runnable = loom.tests.len() - loom.ignored.len();
    assert_eq!(
        at(&report, &["targets", "credit_model", "executed"]),
        &crate::selector::count(runnable)
    );
}

#[test]
fn a_refused_run_reports_its_code_and_writes_its_reason_on_standard_error() {
    let loom = Loom::new();
    let failed = loom
        .tests
        .iter()
        .find(|name| !loom.ignored.contains(name))
        .expect("a runnable test")
        .clone();
    loom.write("run.txt", &loom.run_text(Some(&failed)));
    let output = loom.path("run.txt");
    let (code, report, err) = loom.judged(
        "run",
        &[
            "--output",
            &output,
            "--exit",
            "101",
            "--today",
            "2026-01-01",
        ],
    );
    assert_eq!(code, 4, "{report:?}");
    assert_eq!(
        at(&report, &["verdict"]),
        &Value::String("execution mismatch".into())
    );
    let Value::String(reason) = at(&report, &["reason"]) else {
        panic!("a refusal has a reason");
    };
    assert!(
        err.starts_with(&format!("select-tests: {reason}\n")),
        "{err}"
    );
}

#[test]
fn an_unknown_module_and_an_unreadable_input_are_tool_failures() {
    let loom = Loom::new();
    let (list, ignored) = (loom.path("list.txt"), loom.path("ignored.txt"));
    let (code, out, err) = served(&[
        "listing",
        "--cfg",
        "loom",
        "--module",
        "nowhere",
        "--list",
        &list,
        "--ignored",
        &ignored,
    ]);
    assert_eq!(code, 2);
    assert!(
        out.contains(
            "\"reason\": \"the loom cfg needs --module; module 'nowhere' is not in the inventory\""
        ),
        "{out}"
    );
    assert!(
        err.starts_with("select-tests: the loom cfg needs --module"),
        "{err}"
    );
    let (code, out, _) = served(&[
        "listing",
        "--cfg",
        "qualified",
        "--list",
        &list,
        "--ignored",
        &ignored,
    ]);
    assert_eq!(code, 2);
    assert!(
        out.contains("the qualified cfg needs --module naming a test lane; None is not one"),
        "{out}"
    );
    let absent = loom.path("absent.txt");
    let (code, out, _) = served(&[
        "listing",
        "--cfg",
        "loom",
        "--module",
        "credit_model",
        "--list",
        &absent,
        "--ignored",
        &ignored,
    ]);
    assert_eq!(code, 2);
    assert!(out.contains("unreadable input"), "{out}");
}

#[test]
fn an_unparsable_day_is_a_fault_of_the_judgment() {
    let loom = Loom::new();
    let (code, report, err) = loom.judged("listing", &["--today", "2026-1-1"]);
    assert_eq!(code, 2);
    let reason = "unexpected ValueError: Invalid isoformat string: '2026-1-1'";
    assert_eq!(at(&report, &["reason"]), &Value::String(reason.into()));
    assert_eq!(
        at(&report, &["targets"]),
        &Value::Object(json::Object::new())
    );
    assert!(!matches!(at(&report, &["baseline"]), Value::Null));
    assert!(
        err.starts_with(&format!("select-tests: {reason}\n")),
        "{err}"
    );
}

#[test]
fn a_day_outside_the_calendar_is_a_fault_in_python_s_words() {
    for (day, words) in [
        ("2020-13-01", "month must be in 1..12"),
        ("2020-00-10", "month must be in 1..12"),
        ("2020-02-30", "day is out of range for month"),
        ("2021-02-29", "day is out of range for month"),
        ("2020-01-00", "day is out of range for month"),
        ("0000-01-01", "year 0 is out of range"),
        ("2020-1a-01", "Invalid isoformat string: '2020-1a-01'"),
    ] {
        let found = super::day_of(&crate::text::Text::from(day)).expect_err(day);
        assert_eq!(found.to_string(), format!("ValueError: {words}"), "{day}");
    }
    assert!(super::day_of(&crate::text::Text::from("2020-02-29")).is_ok());
}

/// A writer whose every write fails.
struct Failing;

impl Write for Failing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::EBADF))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_failed_write_of_the_report_exits_120() {
    let loom = Loom::new();
    let (list, ignored) = (loom.path("list.txt"), loom.path("ignored.txt"));
    let args = words(&[
        "listing",
        "--cfg",
        "loom",
        "--module",
        "credit_model",
        "--list",
        &list,
        "--ignored",
        &ignored,
    ]);
    let mut err = Vec::new();
    assert_eq!(serve(&top(), &args, &mut Failing, &mut err), 120);
    let mut out = Vec::new();
    assert_eq!(serve(&top(), &words(&["-h"]), &mut Failing, &mut out), 120);
}

#[test]
fn a_qualified_listing_of_a_lane_that_is_no_test_lane_is_refused() {
    let loom = Loom::new();
    for lane in ["fuzz-smoke", "absent"] {
        let (code, report, err) = loom.judged(
            "listing",
            &[
                "--cfg",
                "qualified",
                "--module",
                lane,
                "--today",
                "2026-01-01",
            ],
        );
        let reason =
            format!("the qualified cfg needs --module naming a test lane; '{lane}' is not one");
        assert_eq!(code, 2, "{lane}: {report:?}");
        assert_eq!(
            at(&report, &["reason"]),
            &Value::String(reason.as_str().into())
        );
        assert!(
            err.starts_with(&format!("select-tests: {reason}\n")),
            "{err}"
        );
    }
}

#[test]
fn the_judged_document_of_a_credited_run_holds_the_summaries_of_its_output() {
    let loom = Loom::new();
    loom.write("run.txt", &loom.run_text(None));
    let (list, ignored, output) = (
        loom.path("list.txt"),
        loom.path("ignored.txt"),
        loom.path("run.txt"),
    );
    let (code, out, _) = served(&[
        "judged",
        "--cfg",
        "loom",
        "--module",
        "credit_model",
        "--list",
        &list,
        "--ignored",
        &ignored,
        "--output",
        &output,
        "--exit",
        "0",
        "--today",
        "2026-01-01",
    ]);
    assert_eq!(code, 0, "{out}");
    let judged = json::parse(out.trim_end()).expect("the document is JSON");
    assert_eq!(
        at(&judged, &["report", "verdict"]),
        &Value::String("credited".into()),
        "{out}"
    );
    let (code, summaries, _) = served(&["summaries", "--output", &output]);
    assert_eq!(code, 0);
    let summaries = json::parse(summaries.trim_end()).expect("the summaries are JSON");
    assert!(!matches!(at(&judged, &["summaries"]), Value::Null), "{out}");
    assert_eq!(at(&judged, &["summaries"]), &summaries);
}

const TOOLS: &str = "     Running tests/tools.rs (target/debug/deps/tools-0123456789abcdef)";

/// The listing holds the tests that the inventory requires of the target `tools` and the ones it
/// declares ignored. The case places each ID with a SHA-256 of its own. The document of `judged` keeps
/// the summaries as the text gives them: each test is filtered out by one of the two calls. A run in one
/// call under the word, and a target that the listing lacks, are refused with the listing's report.
#[test]
fn a_run_of_tools_in_two_shares_writes_the_report_of_one_whole_run() {
    use sha2::{Digest, Sha256};
    let inventory = declared();
    let tools = at(&inventory, &["ordinary", "kestrike-tools"]);
    let ignored = names(at(tools, &["ignored", "tools"]));
    let mut listed = names(at(tools, &["required", "tools", "tests"]));
    listed.extend(ignored.iter().cloned());
    let section = |selected: Vec<&String>| {
        let mut text = format!("{TOOLS}\n\nrunning {} tests\n", selected.len());
        let mut skipped = 0;
        for name in &selected {
            let skips = ignored.contains(name);
            skipped += usize::from(skips);
            let word = if skips { "ignored" } else { "ok" };
            text.push_str(&format!("test {name} ... {word}\n"));
        }
        text.push_str(&format!(
            "\ntest result: ok. {} passed; 0 failed; {skipped} ignored; 0 measured; {} filtered \
             out; finished in 0.79s\n",
            selected.len() - skipped,
            listed.len() - selected.len()
        ));
        text
    };
    let shares = |count: u8| -> String {
        let share = |of: u8| {
            let held = |name: &&String| Sha256::digest(name.as_bytes())[31] % count == of;
            section(listed.iter().filter(held).collect())
        };
        (0..count).map(share).collect()
    };
    let scratch = Scratch::new("selector-shares");
    let path = |name: &str, text: &str| {
        let path = scratch.0.join(name);
        fs::write(&path, text).expect("the input is written");
        path.to_str().expect("a UTF-8 path").to_owned()
    };
    let list = path("list.txt", &listing(&listed, TOOLS));
    let skipped = path("ignored.txt", &listing(&ignored, TOOLS));
    let whole = path("whole.txt", &section(listed.iter().collect()));
    let halves = path("halves.txt", &shares(2));
    let thirds = path("thirds.txt", &shares(3));
    let judged = |word: &str, output: &str, shares: &[&str]| {
        let mut args = vec![word, "--cfg", "ordinary", "--crate", "kestrike-tools"];
        args.extend(["--target", "tools", "--list", &list, "--ignored", &skipped]);
        args.extend(["--output", output, "--exit", "0", "--today", "2026-01-01"]);
        args.extend(shares);
        served(&args)
    };
    let (code, report, err) = judged("run", &whole, &[]);
    assert_eq!(code, 0, "{err}");
    let two = ["--shares", "tools=2"];
    for (output, shares) in [(&halves, two), (&thirds, ["--shares", "tools=3"])] {
        let credited = (0, report.clone(), err.clone());
        assert_eq!(judged("run", output, &shares), credited, "{shares:?}");
    }
    let (code, document, err) = judged("judged", &halves, &two);
    assert_eq!((code, err.as_str()), (0, ""));
    let document = json::parse(document.trim_end()).expect("the document is JSON");
    let judged_report = json::line_sorted(at(&document, &["report"]));
    assert_eq!(judged_report, report.trim_end());
    let (code, summaries, err) = served(&["summaries", "--output", &halves]);
    assert_eq!((code, err.as_str()), (0, ""));
    let summaries = json::parse(summaries.trim_end()).expect("the summaries are JSON");
    assert_eq!(at(&document, &["summaries"]), &summaries);
    let count = |member: &str| at(&summaries, &["tools", member]);
    assert_eq!(count("lines"), &crate::selector::count(2));
    assert_eq!(count("filtered"), &crate::selector::count(listed.len()));
    let (_, untouched, _) = judged("listing", &whole, &[]);
    let untouched = json::parse(untouched.trim_end()).expect("the report is JSON");
    for (output, word, code, reason) in [
        (
            &whole,
            "tools=2",
            4,
            "tools produced 1 summaries for 2 shares",
        ),
        (
            &halves,
            "kestrike_tools=2",
            2,
            "--shares names 'kestrike_tools', a target absent from --list",
        ),
    ] {
        let (ended, report, err) = judged("run", output, &["--shares", word]);
        assert_eq!(ended, code, "{err}");
        assert!(
            err.starts_with(&format!("select-tests: {reason}\n")),
            "{err}"
        );
        let report = json::parse(report.trim_end()).expect("the report is JSON");
        assert_eq!(at(&report, &["targets"]), at(&untouched, &["targets"]));
    }
}

const NO_PYTHON: &str =
    "     Running unittests src/lib.rs (target/debug/deps/no_python-0123456789abcdef)";

#[test]
fn a_run_of_one_crate_under_outcomes_is_judged_on_the_program_s_record() {
    let scratch = Scratch::new("selector-outcomes");
    let path = |name: &str| {
        let path = scratch.0.join(name);
        path.to_str().expect("a UTF-8 path").to_owned()
    };
    let write = |name: &str, text: &str| {
        fs::write(scratch.0.join(name), text).expect("the input is written");
    };
    write("list.txt", &listing(&["a".into(), "b".into()], NO_PYTHON));
    write("ignored.txt", &listing(&[], NO_PYTHON));
    let run = format!(
        "{NO_PYTHON}\n\nrunning 2 tests\ntest a ... ok\ntest b ... outok\n\ntest result: ok. \
         2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
    );
    write("run.txt", &run);
    let (list, ignored, output) = (path("list.txt"), path("ignored.txt"), path("run.txt"));
    let records = path("records");
    fs::create_dir(&records).expect("the directory is made");
    let judged = |outcomes: bool| {
        let mut args = vec!["run", "--cfg", "ordinary", "--crate", "no-python"];
        args.extend(["--list", &list, "--ignored", &ignored]);
        args.extend(["--output", &output, "--exit", "0", "--today", "2026-01-01"]);
        if outcomes {
            args.extend(["--outcomes", &records]);
        }
        let (code, out, err) = served(&args);
        let report = json::parse(out.trim_end()).expect("the report is JSON");
        (code, report, err)
    };
    let counted = "select-tests: no_python reports 1 executed outcomes for a summary of 2\n";
    let (code, _, err) = judged(false);
    assert_eq!((code, err.as_str()), (4, counted));
    let (code, _, err) = judged(true);
    let missing = format!(
        "select-tests: no_python: the program no_python-0123456789abcdef has no record in \
         {records}\n"
    );
    assert_eq!((code, err), (4, missing));
    write(
        "records/no_python-0123456789abcdef.31.outcomes",
        "ok a\nok b\n",
    );
    let (code, report, err) = judged(true);
    assert_eq!((code, err.as_str()), (0, ""), "{report:?}");
    let counts = concat!(
        r#"{"declared_ignored": 0, "executed": 2, "failed": 0, "filtered": 0, "listed": 2, "#,
        r#""observed_ignored": 0, "runnable": 2, "unread_lines": 1}"#
    );
    assert_eq!(
        at(&report, &["targets", "no_python"]),
        &json::parse(counts).expect("the expected counts are JSON")
    );
}
