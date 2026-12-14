#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::python::hexdigest;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const COMMIT: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4";
const SPAN: u64 = 1 << 30;
const FILES: [&str; 4] = ["cell-job", "cell-receipt", "cell-record", "cell-samples"];
const MEMBERS: [&str; 16] = [
    "form",
    "run",
    "kind",
    "class",
    "commit",
    "tools_sha256",
    "workload_sha256",
    "samples_sha256",
    "job_sha256",
    "arguments",
    "device",
    "output_sha256",
    "status",
    "fio_version",
    "measures",
    "exit",
];
const RECEIPT_MEMBERS: [&str; 5] = [
    "job_sha256",
    "arguments",
    "device",
    "output_sha256",
    "status",
];

const STAND_IN: &str = r#"#!/bin/bash
dir=${0%/*}
out=
for arg in "$@"; do
  case $arg in
    --output=*) out=${arg#--output=} ;;
  esac
done
echo start >> "$dir/starts"
echo "stand-in on standard output"
readlink "/proc/$PPID/exe" > "$dir/parent.exe"
if [ -f "$dir/stall" ]; then
  echo $$ > "$dir/stall.pid"
  exec sleep 600
fi
if [ -f "$dir/orphan" ]; then
  set -m
  sleep 600 &
  echo $! > "$dir/orphan.pid"
  set +m
fi
cat "$dir/report" > "$out" || exit 1
[ -f "$dir/status" ] && exit "$(cat "$dir/status")"
exit 0
"#;

fn golden(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/measure")
        .join(name);
    fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

struct Cell {
    root: PathBuf,
    variables: Vec<(&'static str, String)>,
}

impl Drop for Cell {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Cell {
    fn new() -> Cell {
        let parent = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let root = make_temp_dir("measure-raw-", &parent).expect("the scratch directory is made");
        let at = |name: &str| root.join(name).to_str().expect("UTF-8").to_owned();
        DirBuilder::new()
            .mode(0o700)
            .create(root.join("state"))
            .expect("the state directory is made");
        fs::write(root.join("workload.json"), golden("workload.json")).expect("the workload");
        let device = fs::File::create_new(root.join("device.img")).expect("the device is made");
        device.set_len(SPAN).expect("the device is sized");
        crate::stand_in::executable(&root.join("fio"), STAND_IN);
        let output = String::from_utf8(golden("fio.json")).expect("UTF-8");
        let named = "\"filename\" : \"/dev/made\"";
        assert_eq!(output.matches(named).count(), 1);
        let report = output.replacen(
            named,
            &format!("\"filename\" : \"{}\"", at("device.img")),
            1,
        );
        fs::write(root.join("report"), report).expect("the report is written");
        let variables = vec![
            ("KESTRIKE_CELL_RUN", "noise-01".to_owned()),
            ("KESTRIKE_CELL_CLASS", "noise".to_owned()),
            ("KESTRIKE_CELL_COMMIT", COMMIT.to_owned()),
            ("KESTRIKE_CELL_DEVICE", at("device.img")),
            ("KESTRIKE_CELL_BYTES", SPAN.to_string()),
            ("KESTRIKE_CELL_STATE", at("state")),
            ("KESTRIKE_CELL_LIMIT_S", "600".to_owned()),
            ("KESTRIKE_CELL_WORKLOAD", at("workload.json")),
            ("KESTRIKE_CELL_FIO", at("fio")),
            ("KESTRIKE_CELL_TOOLS", BINARY.to_owned()),
        ];
        Cell { root, variables }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn set(&mut self, name: &'static str, value: &str) {
        self.variables.retain(|(known, _)| *known != name);
        self.variables.push((name, value.to_owned()));
    }

    fn unset(&mut self, name: &str) {
        self.variables.retain(|(known, _)| *known != name);
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut command = Command::new(BINARY);
        command
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .arg("measure-raw")
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .envs(self.variables.iter().map(|(name, value)| (name, value)));
        crate::restart::bounded(command, Duration::from_secs(240))
    }

    fn state(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.at("state"))
            .expect("the state directory lists")
            .map(|entry| entry.expect("an entry reads").file_name())
            .map(|name| name.into_string().expect("UTF-8"))
            .collect();
        names.sort();
        names
    }

    fn started(&self) -> bool {
        self.at("starts").exists()
    }

    fn record(&self) -> Vec<(String, Value)> {
        let path = self.at("state/cell-record");
        let meta = fs::symlink_metadata(&path).expect("the record's status reads");
        assert!(meta.is_file());
        assert_eq!(meta.mode() & 0o7777, 0o600);
        let text = fs::read_to_string(&path).expect("the record reads");
        let line = text
            .strip_suffix('\n')
            .expect("the record ends in a line feed");
        assert!(!line.contains('\n'), "{text}");
        let Ok(Value::Object(members)) = parse(line.as_bytes()) else {
            panic!("the record is no JSON object: {text}");
        };
        let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, MEMBERS);
        members
    }
}

fn stderr(run: &Output) -> String {
    String::from_utf8_lossy(&run.stderr).into_owned()
}

fn member<'v>(members: &'v [(String, Value)], key: &str) -> &'v Value {
    let found = members.iter().find(|(name, _)| name == key);
    &found
        .unwrap_or_else(|| panic!("the record holds no {key}"))
        .1
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn refused(cell: &Cell, run: &Output, reason: &str) {
    assert_eq!(run.status.code(), Some(1), "{reason}: {}", stderr(run));
    assert!(run.stdout.is_empty(), "{reason}");
    assert!(stderr(run).contains(reason), "{reason}: {}", stderr(run));
    let record = cell.record();
    assert_eq!(*member(&record, "exit"), Value::Integer(1));
    for key in RECEIPT_MEMBERS
        .into_iter()
        .chain(["samples_sha256", "fio_version"])
    {
        assert_eq!(*member(&record, key), Value::Null, "{key}");
    }
    assert_eq!(*member(&record, "measures"), Value::Integer(0));
    assert_eq!(*member(&record, "run"), text("noise-01"));
    assert_eq!(
        *member(&record, "tools_sha256"),
        text(&hexdigest(&fs::read(BINARY).unwrap()))
    );
}

fn gone(pid: &Path) -> bool {
    let id = fs::read_to_string(pid).expect("the stand-in recorded its process");
    let stat = fs::read_to_string(format!("/proc/{}/stat", id.trim()));
    match stat {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        Err(_) => true,
    }
}

#[test]
fn a_run_over_a_regular_file_leaves_its_files_and_prints_the_judge_s_lines() {
    let mut cell = Cell::new();
    fs::copy(BINARY, cell.at("tools")).expect("the tools are copied");
    fs::set_permissions(cell.at("tools"), Permissions::from_mode(0o500)).expect("the mode is set");
    let tools = cell.at("tools").to_str().expect("UTF-8").to_owned();
    cell.set("KESTRIKE_CELL_TOOLS", &tools);
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, golden("raw-measures.txt"));
    let parent = fs::read_to_string(cell.at("parent.exe")).expect("the stand-in's parent reads");
    assert_eq!(
        parent.trim_end(),
        tools,
        "fio-run runs from the tools binary"
    );
    assert!(
        stderr(&run).contains("stand-in on standard output\n"),
        "{}",
        stderr(&run)
    );
    assert_eq!(cell.state(), FILES);
    let report = fs::read(cell.at("report")).expect("the report reads");
    assert_eq!(
        fs::read(cell.at("state/cell-samples")).expect("the samples read"),
        report
    );
    assert_eq!(
        fs::read(cell.at("state/cell-job")).expect("the job reads"),
        golden("job.fio")
    );
    let receipt = fs::read(cell.at("state/cell-receipt")).expect("the receipt reads");
    let receipt = parse(receipt.strip_suffix(b"\n").expect("a line")).expect("the receipt parses");
    let record = cell.record();
    for (key, value) in [
        ("form", Value::Integer(1)),
        ("run", text("noise-01")),
        ("kind", text("made")),
        ("class", text("noise")),
        ("commit", text(COMMIT)),
        (
            "tools_sha256",
            text(&hexdigest(&fs::read(BINARY).expect("the tools read"))),
        ),
        (
            "workload_sha256",
            text(&hexdigest(&golden("workload.json"))),
        ),
        ("samples_sha256", text(&hexdigest(&report))),
        ("fio_version", text("fio-3.32")),
        ("measures", Value::Integer(7)),
        ("exit", Value::Integer(0)),
    ] {
        assert_eq!(*member(&record, key), value, "{key}");
    }
    let Value::Object(bound) = &receipt else {
        panic!("the receipt is no object");
    };
    for key in RECEIPT_MEMBERS {
        assert_eq!(member(&record, key), member(bound, key), "{key}");
    }
    assert_eq!(*member(bound, "status"), Value::Integer(0));
    assert_eq!(*member(bound, "output_sha256"), text(&hexdigest(&report)));
    assert_eq!(
        fs::read_to_string(cell.at("starts")).expect("the starts read"),
        "start\n"
    );
}

#[test]
fn a_candidate_run_prints_the_lines_its_targets_file_names() {
    let mut cell = Cell::new();
    let targets = "{\"kind\": \"made\", \"targets\": [{\"id\": \"made.raw-read-p50\"}, \
                   {\"id\": \"made.raw-write-rate\"}]}";
    fs::write(cell.at("targets.json"), targets).expect("the targets are written");
    cell.set("KESTRIKE_CELL_CLASS", "candidate");
    let path = cell.at("targets.json").to_str().expect("UTF-8").to_owned();
    cell.set("KESTRIKE_CELL_TARGETS", &path);
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let lines = String::from_utf8(golden("raw-measures.txt")).expect("UTF-8");
    let kept: String = lines
        .split_inclusive('\n')
        .filter(|line| line.contains("made.raw-read-p50") || line.contains("made.raw-write-rate"))
        .collect();
    assert_eq!(kept.lines().count(), 2);
    assert_eq!(String::from_utf8_lossy(&run.stdout), kept);
    assert_eq!(*member(&cell.record(), "class"), text("candidate"));
    assert_eq!(cell.state(), FILES);
}

#[test]
fn each_refusal_ahead_of_fio_names_its_reason_and_writes_no_file() {
    type Change = fn(&mut Cell);
    let rows: [(&str, Change, i32, &str); 16] = [
        (
            "a byte count above the span",
            |cell| cell.set("KESTRIKE_CELL_BYTES", &(SPAN + 4096).to_string()),
            1,
            "KESTRIKE_CELL_BYTES is 1073745920 and the span of",
        ),
        (
            "a byte count below the span",
            |cell| cell.set("KESTRIKE_CELL_BYTES", &(SPAN - 4096).to_string()),
            1,
            "fio's prefill writes the whole span",
        ),
        (
            "a missing workload file",
            |cell| fs::remove_file(cell.at("workload.json")).unwrap(),
            1,
            "workload.json\": ",
        ),
        (
            "a workload that is a directory",
            |cell| {
                fs::remove_file(cell.at("workload.json")).unwrap();
                fs::create_dir(cell.at("workload.json")).unwrap();
            },
            1,
            "workload.json\": ",
        ),
        (
            "a workload of another form",
            |cell| fs::write(cell.at("workload.json"), "{\"kind\": \"made\"}\n").unwrap(),
            1,
            "workload.json\": ",
        ),
        (
            "a missing fio",
            |cell| fs::remove_file(cell.at("fio")).unwrap(),
            1,
            "KESTRIKE_CELL_FIO",
        ),
        (
            "a fio that is no executable",
            |cell| fs::set_permissions(cell.at("fio"), Permissions::from_mode(0o644)).unwrap(),
            1,
            "is no executable regular file",
        ),
        (
            "a missing device",
            |cell| fs::remove_file(cell.at("device.img")).unwrap(),
            1,
            "KESTRIKE_CELL_DEVICE",
        ),
        (
            "a device that is a directory",
            |cell| {
                fs::remove_file(cell.at("device.img")).unwrap();
                fs::create_dir(cell.at("device.img")).unwrap();
            },
            1,
            "names neither a block device nor a regular file",
        ),
        (
            "a tools file that is no executable",
            |cell| {
                fs::write(cell.at("tools"), "no program\n").unwrap();
                fs::set_permissions(cell.at("tools"), Permissions::from_mode(0o400)).unwrap();
                let tools = cell.at("tools").to_str().unwrap().to_owned();
                cell.set("KESTRIKE_CELL_TOOLS", &tools);
            },
            1,
            "is no executable file",
        ),
        (
            "a missing tools binary",
            |cell| {
                let absent = cell.at("absent").to_str().unwrap().to_owned();
                cell.set("KESTRIKE_CELL_TOOLS", &absent);
            },
            1,
            "KESTRIKE_CELL_TOOLS",
        ),
        (
            "a missing state directory",
            |cell| fs::remove_dir(cell.at("state")).unwrap(),
            1,
            "the state directory",
        ),
        (
            "a state directory that holds an entry",
            |cell| fs::write(cell.at("state/cell-record"), "an earlier run's\n").unwrap(),
            1,
            "holds \"cell-record\": a raw measure starts in an empty state directory",
        ),
        (
            "a state directory its group can write",
            |cell| fs::set_permissions(cell.at("state"), Permissions::from_mode(0o770)).unwrap(),
            1,
            "that its group and others cannot write",
        ),
        (
            "an unset variable",
            |cell| cell.unset("KESTRIKE_CELL_LIMIT_S"),
            2,
            "measure-raw: KESTRIKE_CELL_LIMIT_S is unset\nusage: measure-raw\n",
        ),
        (
            "a limit that leaves fio no second",
            |cell| cell.set("KESTRIKE_CELL_LIMIT_S", "120"),
            1,
            "KESTRIKE_CELL_LIMIT_S of 120 leaves fio no second",
        ),
    ];
    for (row, change, code, reason) in rows {
        let mut cell = Cell::new();
        change(&mut cell);
        let before = fs::read_dir(cell.at("state")).map(|_| cell.state()).ok();
        let run = cell.run(&[]);
        assert_eq!(run.status.code(), Some(code), "{row}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{row}");
        assert!(stderr(&run).contains(reason), "{row}: {}", stderr(&run));
        assert!(!cell.started(), "{row}: fio started");
        let after = fs::read_dir(cell.at("state")).map(|_| cell.state()).ok();
        assert_eq!(after, before, "{row}");
        if row == "a state directory that holds an entry" {
            let kept = fs::read(cell.at("state/cell-record")).expect("the entry reads");
            assert_eq!(kept, b"an earlier run's\n");
        }
    }
    let cell = Cell::new();
    let run = cell.run(&["--help"]);
    assert_eq!(run.status.code(), Some(2), "{}", stderr(&run));
    assert!(stderr(&run).starts_with("measure-raw: the command takes no argument\nusage: "));
    assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started());
}

#[test]
fn a_run_whose_fio_or_judge_fails_records_exit_1_and_prints_no_line() {
    let cell = Cell::new();
    fs::write(cell.at("status"), "3\n").expect("the status is written");
    let run = cell.run(&[]);
    refused(&cell, &run, "measure-raw: fio-run ended with exit 1");
    assert!(
        stderr(&run).contains("fio ended with exit status: 3"),
        "{}",
        stderr(&run)
    );
    assert_eq!(cell.state(), ["cell-job", "cell-record", "cell-samples"]);

    let cell = Cell::new();
    let report = fs::read_to_string(cell.at("report")).expect("the report reads");
    assert_eq!(report.matches("\"fio-3.32\"").count(), 1);
    fs::write(
        cell.at("report"),
        report.replacen("\"fio-3.32\"", "\"fio-3.33\"", 1),
    )
    .unwrap();
    let run = cell.run(&[]);
    refused(&cell, &run, "measure-raw: the judge ended with exit 1");
    assert!(
        stderr(&run).contains("fio version is \"fio-3.33\""),
        "{}",
        stderr(&run)
    );
    assert_eq!(cell.state(), FILES);
}

#[test]
fn a_fio_that_passes_its_limit_is_stopped_and_leaves_no_process() {
    let mut cell = Cell::new();
    fs::write(cell.at("stall"), "").expect("the mark is written");
    cell.set("KESTRIKE_CELL_LIMIT_S", "122");
    let run = cell.run(&[]);
    refused(
        &cell,
        &run,
        "measure-raw: fio-run passed its 1 s and was stopped",
    );
    assert!(gone(&cell.at("stall.pid")), "the stalled fio still runs");
    assert!(!cell.state().contains(&"cell-receipt".to_owned()));
}

#[test]
fn a_process_that_outlives_fio_outside_its_group_is_ended_and_the_run_refused() {
    let cell = Cell::new();
    fs::write(cell.at("orphan"), "").expect("the mark is written");
    let run = cell.run(&[]);
    refused(
        &cell,
        &run,
        "measure-raw: 1 processes outlived fio-run and were ended with SIGKILL",
    );
    assert!(
        gone(&cell.at("orphan.pid")),
        "the process fio left still runs"
    );
    assert_eq!(cell.state(), FILES);
}
