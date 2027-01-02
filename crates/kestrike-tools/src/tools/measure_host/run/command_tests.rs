use std::fs::{self, File};
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::super::super::share::{Load, Metric};
use super::super::super::start::Owner;
use super::super::admitted::{Admitted, Swept};
use super::super::call::Call;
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

/// What `run` returns and what this process wrote on its standard error while `run` ran: the descriptor stands
/// on the file `into` for that time. The case runs alone in its process, so no other thread writes there.
fn heard<T>(into: &Path, run: impl FnOnce() -> T) -> (T, String) {
    let file = File::create(into).expect("a file for standard error");
    let own = io::stderr().as_fd().try_clone_to_owned();
    let own = own.expect("a second descriptor of standard error");
    let turned = |to: &dyn AsRawFd| {
        // SAFETY: `dup2` takes two descriptors that this process holds open and touches no memory.
        let placed = unsafe { libc::dup2(to.as_raw_fd(), libc::STDERR_FILENO) };
        assert_eq!(placed, libc::STDERR_FILENO, "standard error is turned");
    };
    turned(&file);
    let ended = run();
    turned(&own);
    let said = fs::read_to_string(into).expect("what the run wrote on standard error");
    (ended, said)
}

/// Two processors this process may run on, as `--raw-cpus` takes them. The condition reads its processors ahead
/// of its drives and refuses one that the process may not run on.
fn own_cpus() -> String {
    let status = fs::read_to_string("/proc/self/status").expect("the process's status");
    let mut lines = status.lines();
    let list = lines.find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
    let own = list.and_then(|list| crate::tools::measure_raw::processors(list.trim()));
    let own = own.expect("the processors the process may run on");
    assert!(
        own.len() >= 2,
        "premise: the process may run on two processors"
    );
    format!("{},{}", own[0], own[1])
}

/// One run of `worked` over the real host.
struct Ended {
    /// What `worked` returned.
    run: Result<Result<u8, String>, String>,
    /// What the process wrote on its standard error meanwhile, where `measure-raw condition` names its refusal.
    said: String,
    /// The drive that the call named.
    drive: String,
}

/// `worked` over the real host, for a measure of the text `image`. The first condition of a run discards the
/// drive that its call names whole and fills it, so the call names no path that can be opened: the drive, the
/// `fio` and each other path of the call lie below `no-directory`, a regular file of the case's scratch
/// directory, and an open below a regular file fails on every host.
fn ended(image: String) -> Ended {
    let scratch = Scratch::new("measure-host-run-measure");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sizes = fs::read(top.join("verification/measurement/targets/workload-nvme.json"));
    let sizes = sizes.expect("the sealed workload");
    let file = scratch.0.join("no-directory");
    fs::write(&file, "").expect("a regular file");
    let below = |name: &str| file.join(name);
    let text = |name: &str| below(name).to_str().expect("a path in UTF-8").to_owned();
    let drive = Owner {
        device: text("drive"),
        serial: "A".to_owned(),
        cpus: vec![0, 1],
    };
    let call = Call {
        drives: vec![drive],
        ceilings: vec![below("ceiling")],
        kind: "nvme".to_owned(),
        metric: Metric::Hit,
        load: Load::Half,
        pairs: 2,
        burst_s: 20,
        raw_cpus: own_cpus(),
        fio: text("fio"),
        measure: below("measure"),
        commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        wc_manifest: below("wc-manifest"),
        shape: below("shape"),
        dir: below("dir"),
    };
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
    let (run, said) = heard(&scratch.0.join("standard-error"), || {
        worked(&call, admitted, &top)
    });
    let drive = text("drive");
    Ended { run, said, drive }
}

/// The run of `ended` went past the admission of its measure and ended at its first condition, where the drive
/// of its call does not open: `measure-raw condition` names the drive and the regular file above it on
/// standard error and exits 1, and `worked` gives that status. A condition that opened its drive says
/// another line, so a run that got past the open fails here.
fn ended_where_the_drive_does_not_open(ended: Ended, row: &str) {
    let refused = ended.run.expect(row).expect_err("no drive opens");
    assert_eq!(
        refused, "the condition condition ended with status 1",
        "{row}"
    );
    let drive = ended.drive;
    let why =
        format!("measure-raw condition: {drive:?} does not open: Not a directory (os error 20)\n");
    assert_eq!(ended.said, why, "{row}");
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
        let ended = ended(image);
        let refused = ended.run.expect_err(why);
        assert!(refused.contains(why), "{why}: {refused}");
        assert_eq!(ended.said, "", "{why}: no condition ran");
    }
    ended_where_the_drive_does_not_open(ended(whole), "the line the program prints");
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
    ended_where_the_drive_does_not_open(ended(answers(&list, &status)), "the cell's own line");
}
