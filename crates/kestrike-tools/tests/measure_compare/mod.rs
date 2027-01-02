#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
//! The built tool `measure-compare rows` over the recorded artifacts beside this file: a record,
//! a record tightened past the passing run's figures, a targets file, the lines of a passing and
//! of a worse run, and the report of each comparison. The cases hold each run to its whole
//! report and status, each input that cannot be judged to one line that names its file beside
//! an empty standard output, each usage fault to its cause and the usage, and a report that
//! standard output refuses to status 1.

use std::fs;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::paths::tests::Scratch;
use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const NAMES: [&str; 3] = ["lines", "baseline.json", "targets.json"];
const PASSING: [&str; 3] = [
    include_str!("passing.lines"),
    include_str!("baseline.json"),
    include_str!("targets.json"),
];

/// A run's exit status, its standard output and its standard error.
type Ran = (Option<i32>, String, String);

/// The tool on the files of [`NAMES`] in a scratch directory that holds each text given, with
/// `out` as its standard output where one is given: what it wrote, and the directory's path.
fn compared(label: &str, texts: [Option<&str>; 3], out: Option<fs::File>) -> (Ran, String) {
    let scratch = Scratch::within(scratch_root(), &format!("measure-compare-{label}"));
    let mut command = Command::new(BINARY);
    command.args([".", "measure-compare", "rows"]);
    for ((name, text), flag) in NAMES
        .iter()
        .zip(texts)
        .zip(["--lines", "--baseline", "--targets"])
    {
        let path = scratch.0.join(name);
        if let Some(text) = text {
            fs::write(&path, text).expect("the scratch file is written");
        }
        command.arg(flag).arg(path);
    }
    (started(command, out), scratch.0.display().to_string())
}

/// The run of `command`, with `out` as its standard output where one is given.
fn started(mut command: Command, out: Option<fs::File>) -> Ran {
    let ran = match out {
        None => bounded(command, Duration::from_secs(120)),
        Some(out) => command
            .stdin(Stdio::null())
            .stdout(out)
            .output()
            .expect("the tool starts"),
    };
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes UTF-8");
    (ran.status.code(), text(ran.stdout), text(ran.stderr))
}

/// Each recorded run prints its whole report and ends at its status: the passing run at 0,
/// whose two rows stand at their floors exactly; the worse run at 1; the passing run against
/// the tightened record at 1; and the passing run's first line alone at 1, with `null` for the
/// value of the row that it left out.
#[test]
fn each_recorded_run_prints_its_whole_report_and_ends_at_its_status() {
    let [lines, baseline, targets] = PASSING;
    let (short, tightened) = (
        lines.lines().next().expect("a line"),
        include_str!("tightened.json"),
    );
    let runs = [
        ("passing", lines, baseline, include_str!("passing.out"), 0),
        (
            "worse",
            include_str!("worse.lines"),
            baseline,
            include_str!("worse.out"),
            1,
        ),
        (
            "tightened",
            lines,
            tightened,
            include_str!("tightened.out"),
            1,
        ),
        ("short", short, baseline, include_str!("short.out"), 1),
    ];
    for (label, lines, baseline, report, status) in runs {
        let (ran, _) = compared(label, [lines, baseline, targets].map(Some), None);
        assert_eq!(
            ran,
            (Some(status), report.to_owned(), String::new()),
            "{label}"
        );
    }
}

/// One change of the passing run's files a line: a label, the file, a text that stands in the
/// file once, the text in its place, and the reason of the refusal. The two rows of the retired
/// key hold `target` ahead of the first row's `id`, which a reader of `id` alone takes, and
/// `target` in the place of the second row's `id`, which a check behind the read of `id`
/// refuses in other words.
const FAULTS: &str = r#"unformed|baseline.json|"form": 1,||form: the member is missing
kinds|targets.json|"io2-served",|"io2",|kind: names another kind than the record's
direction|targets.json|"direction": "below", ||targets[0]: states no direction
floor|targets.json|, "noise_floor": 3000000||targets[1]: states no noise_floor
retired|targets.json|{"id": "io2-served.hit-latency-p50"|{"target": "io2-served.hit-latency-p50", "id": "io2-served.hit-latency-p50"|targets[0].target: the key is retired; a row names itself under id
retired-alone|targets.json|{"id": "io2-served.hit-throughput"|{"target": "io2-served.hit-throughput"|targets[1].target: the key is retired; a row names itself under id
other-line|lines|MEASURE {"target": "io2-served.hit-t|GETS {"target": "io2-served.hit-t|line 2: is no MEASURE line
twice|lines|io2-served.hit-throughput|io2-served.hit-latency-p50|line 2: repeats the target of an earlier line
no-install|lines|{"owner_unstated": 1}|{"owner_unstated": 1, "no_install": 1}|line 2: carries the mark no_install
no-digests|lines|"high": 0.440|"high": 0.440, "members": {"no_digests": 1}|line 1: carries the mark no_digests
marks-unread|lines|{"owner_unstated": 1}|["no_install"]|line 2: is no MEASURE line"#;

/// An input that cannot be judged ends the tool at status 1 with an empty standard output and
/// one line on standard error, which names the file and the reason: a run with no record, a
/// file above 1 MiB, and each change of [`FAULTS`].
#[test]
fn each_input_that_cannot_be_judged_names_its_file_and_prints_no_line() {
    let (absent, long) = (
        "No such file or directory (os error 2)",
        "MEASURE {}\n".repeat(95_326),
    );
    let mut faults = vec![
        ("no-record", 1, None, absent),
        (
            "unread",
            0,
            Some(long),
            "the file is longer than 1048576 bytes",
        ),
    ];
    for fault in FAULTS.lines() {
        let [label, file, from, to, reason] = fault.split('|').collect::<Vec<_>>()[..] else {
            panic!("premise: {fault} holds five parts");
        };
        let at = NAMES
            .iter()
            .position(|name| *name == file)
            .expect("a file of the three");
        assert_eq!(
            PASSING[at].matches(from).count(),
            1,
            "premise: {from} stands once"
        );
        faults.push((label, at, Some(PASSING[at].replacen(from, to, 1)), reason));
    }
    for (label, at, text, reason) in &faults {
        let mut texts = PASSING.map(Some);
        texts[*at] = text.as_deref();
        let (ran, scratch) = compared(label, texts, None);
        let line = format!("measure-compare: {scratch}/{}: {reason}\n", NAMES[*at]);
        assert_eq!(ran, (Some(1), String::new(), line), "{label}");
    }
}

/// A usage fault ends the tool at status 2 with an empty standard output and a standard error
/// that opens with the fault's cause and the usage text's opening line. The case compares the
/// cause and the opening of that line, `usage: measure-compare rows --lines FILE`, and no later
/// byte of the usage.
#[test]
fn each_usage_fault_prints_its_cause_and_the_usage_and_ends_at_status_2() {
    let faults: [(&[&str], &str); 6] = [
        (&[], "the first word is not rows"),
        (&["lines", "--lines", "a"], "the first word is not rows"),
        (
            &["rows", "--lines", "a", "--baseline", "b"],
            "--targets is missing",
        ),
        (
            &["rows", "--lines", "a", "--lines", "b"],
            "\"--lines\" repeats",
        ),
        (&["rows", "--lines"], "\"--lines\" takes a value"),
        (&["rows", "--record", "a"], "unknown argument \"--record\""),
    ];
    for (words, cause) in faults {
        let mut command = Command::new(BINARY);
        command.args([".", "measure-compare"]).args(words);
        let (status, out, err) = started(command, None);
        let opening = format!("measure-compare: {cause}\nusage: measure-compare rows --lines FILE");
        assert_eq!((status, out.as_str()), (Some(2), ""), "{words:?}");
        assert!(err.starts_with(&opening), "{words:?}: {err}");
    }
}

/// A report that standard output refuses ends the tool at status 1, with one line that names
/// the stream: the passing run, which ends at 0 on a pipe, over `/dev/full`, which takes no
/// byte.
#[test]
fn a_report_that_standard_output_refuses_ends_at_status_1_and_names_the_stream() {
    let full = fs::OpenOptions::new().write(true).open("/dev/full");
    let full = full.expect("premise: /dev/full opens for writing");
    let (ran, _) = compared("full", PASSING.map(Some), Some(full));
    let line = "measure-compare: standard output: No space left on device (os error 28)\n";
    assert_eq!(ran, (Some(1), String::new(), line.to_owned()));
}
