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
const SPAN: u64 = 64 << 30;

fn cell_s_answer() -> (String, String) {
    let cut = |ahead: &str, behind: &str| {
        let own = move |line: &'static str| line.trim().strip_prefix(ahead)?.strip_suffix(behind);
        let mut lines = CELL.lines().filter_map(own);
        let one = lines.next().expect("the cell's line");
        assert_eq!(lines.next(), None, "{ahead}");
        one
    };
    let word = |line: &'static str| line.split_once(" => \"")?.1.strip_suffix("\",");
    let words: Vec<&str> = CELL.lines().filter_map(word).collect();
    let list = cut("\"kestrike-measure: ", "{}\",");
    let list = format!("kestrike-measure: {list}{}", words.join(", "));
    let status = cut("pub(crate) const LISTED: i32 = ", ";");
    (list, status.to_owned())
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
        held: "2 device queues, 1 of them odd".to_owned(),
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

#[test]
fn a_measure_that_does_not_list_its_subcommands_is_refused_ahead_of_the_first_condition() {
    const NAME: &str =
        "a_measure_that_does_not_list_its_subcommands_is_refused_ahead_of_the_first_condition";
    const INSIDE: &str = "KESTRIKE_RUN_CASE_MEASURE";
    if std::env::var_os(INSIDE).is_none() {
        let mut run = Command::new(std::env::current_exe().expect("the test executable"));
        let test = crate::restart::case_id(module_path!(), NAME);
        run.args(["--exact", &test, "--nocapture"]).env(INSIDE, "1");
        let run = crate::restart::bounded(run, Duration::from_secs(120));
        let output = String::from_utf8_lossy(&run.stdout);
        let said = String::from_utf8_lossy(&run.stderr);
        let passed = run.status.success() && output.contains("1 passed");
        assert!(passed, "{output}\n{said}");
        return;
    }
    let (list, status) = cell_s_answer();
    let answers =
        |list: &str, status: &str| format!("#!/bin/sh\necho '{list}' >&2\nexit {status}\n");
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
