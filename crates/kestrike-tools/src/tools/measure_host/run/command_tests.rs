use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::super::admitted::{Admitted, Swept};
use super::super::call::arguments;
use super::worked;
use crate::measure::workload::Workload;
use crate::paths::tests::Scratch;

const CELL: &str = include_str!(
    "../../../../../kestrike/src/storage/device/spdk/hardware_tests/cell/subcommands.rs"
);
const PAIRS: &str = include_str!(
    "../../../../../kestrike/src/storage/device/spdk/hardware_tests/siblings/judge.rs"
);
const ACTS: &str = include_str!(
    "../../../../../kestrike/src/storage/device/spdk/hardware_tests/siblings/verdict.rs"
);
const SPAN: u64 = 64 << 30;

/// The one line of `source` that opens with `ahead` and ends with `behind`, less both.
fn cut(source: &'static str, ahead: &str, behind: &str) -> &'static str {
    let own = move |line: &'static str| line.trim().strip_prefix(ahead)?.strip_suffix(behind);
    let mut lines = source.lines().filter_map(own);
    let one = lines.next().expect("the source's line");
    assert_eq!(lines.next(), None, "{ahead}");
    one
}

/// The cell's own line, which names the cell's subcommands alone, and the status of a list.
fn cell_s_answer() -> (String, String) {
    let word = |line: &'static str| line.split_once(" => \"")?.1.strip_suffix("\",");
    let words: Vec<&str> = CELL.lines().filter_map(word).collect();
    let list = cut(CELL, "\"kestrike-measure: ", "{}\",");
    let list = format!("kestrike-measure: {list}{}", words.join(", "));
    let status = cut(CELL, "pub(crate) const LISTED: i32 = ", ";");
    (list, status.to_owned())
}

/// The line the program prints, and the status of a list: the cell's line and, behind it, the word of the
/// reader of pairs and the word of the reader of acts, each read from the constant that the reader's entry
/// compares its argument with.
fn program_s_answer() -> (String, String) {
    let (list, status) = cell_s_answer();
    let word = |reader| cut(reader, "pub(crate) const WORD: &str = \"", "\";");
    (format!("{list}, {}, {}", word(PAIRS), word(ACTS)), status)
}

/// The text of a measure that writes `list` on standard error and exits `status`.
fn answers(list: &str, status: &str) -> String {
    format!("#!/bin/sh\necho '{list}' >&2\nexit {status}\n")
}

fn ended(image: String) -> Result<Result<u8, String>, String> {
    let scratch = Scratch::new("measure-host-run-measure");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sizes = fs::read(top.join("verification/measurement/targets/workload-nvme.json"));
    let sizes = sizes.expect("the sealed workload");
    let line = "--kind nvme --drive /dev/nvme99n1=A@0-1 --ceiling /c --metric hit --load half \
                --pairs 2 --raw-cpus 0-1 --fio /fio --measure /m --wc-manifest /w --shape /s --dir /d \
                --commit 0123456789abcdef0123456789abcdef01234567";
    let args: Vec<OsString> = line.split_whitespace().map(OsString::from).collect();
    let swept = Swept {
        bytes: b"{}".to_vec(),
        per_s: 6_825_550_000.0,
        in_flight: 64,
        shape: (32, 2),
        queues: vec![(0, 0), (1, 1)],
        ahead_s: 50,
        span: SPAN,
        drive_bytes: SPAN + 4096,
        boot: "b".to_owned(),
        condition: "fresh".to_owned(),
    };
    let admitted = Admitted {
        dir: scratch.0.join("run"),
        kind: Workload::read(&sizes).expect("a workload"),
        sizes,
        image: image.into_bytes(),
        swept: vec![swept],
        least: 0,
        pointed: false,
        pages: 9,
        read_ops: 64,
        environ: Vec::new(),
    };
    worked(&arguments(&args).expect("a call"), admitted, &top)
}

/// Whether this process is the child that runs the case `name` alone. A process that is not starts that child
/// from this executable and holds it to one passed case: `worked` sets the process's signal handlers, so each
/// case runs it in a process of its own.
fn inside(name: &str) -> bool {
    const INSIDE: &str = "KESTRIKE_RUN_CASE_MEASURE";
    if std::env::var_os(INSIDE).is_some() {
        return true;
    }
    let mut run = Command::new(std::env::current_exe().expect("the test executable"));
    let test = crate::restart::case_id(module_path!(), name);
    run.args(["--exact", &test, "--nocapture"]).env(INSIDE, "1");
    let run = crate::restart::bounded(run, Duration::from_secs(120));
    let output = String::from_utf8_lossy(&run.stdout);
    let said = String::from_utf8_lossy(&run.stderr);
    let passed = run.status.success() && output.contains("1 passed");
    assert!(passed, "{output}\n{said}");
    false
}

/// The run goes past the admission of the measure only behind the line the program prints at the status of a
/// list: the same line at status 0, another program's line and a line that comes late are each refused ahead
/// of the first condition.
#[test]
fn a_measure_that_does_not_list_its_subcommands_is_refused_ahead_of_the_first_condition() {
    const NAME: &str =
        "a_measure_that_does_not_list_its_subcommands_is_refused_ahead_of_the_first_condition";
    if !inside(NAME) {
        return;
    }
    let (list, status) = program_s_answer();
    let whole = answers(&list, &status);
    let late = whole.replace("echo", "head -c 70000 /dev/zero >&2\nsleep 15\necho");
    for (image, why) in [
        (answers(&list, "0"), "exit status: 0"),
        (answers("another program", &status), "another program"),
        (late, "--help ran past 10 s"),
    ] {
        let refused = ended(image).expect_err(why);
        assert!(refused.contains(why), "{why}: {refused}");
    }
    let run = ended(whole).expect("the measure's own answer");
    let refused = run.expect_err("no such drive");
    assert!(
        refused.contains("the condition condition ended"),
        "{refused}"
    );
}

/// The admission asks the line for the words `measure` and `kinds-measure` alone, so the run goes past a
/// measure whose line names the cell's subcommands and neither reader's word, as it goes past the line the
/// program prints.
#[test]
fn a_measure_that_lists_the_cell_s_subcommands_alone_passes_the_admission_of_the_measure() {
    const NAME: &str =
        "a_measure_that_lists_the_cell_s_subcommands_alone_passes_the_admission_of_the_measure";
    if !inside(NAME) {
        return;
    }
    let (list, status) = cell_s_answer();
    assert_ne!(
        list,
        program_s_answer().0,
        "the cell's line names no reader"
    );
    let run = ended(answers(&list, &status)).expect("the cell's own line");
    let refused = run.expect_err("no such drive");
    assert!(
        refused.contains("the condition condition ended"),
        "{refused}"
    );
}
