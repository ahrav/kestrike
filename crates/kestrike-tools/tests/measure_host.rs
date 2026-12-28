#![cfg(target_os = "linux")]
//! `measure-host judge` accepts a nine-tenths overlap and reports `apart` when the overlap is one
//! microsecond shorter.

use std::fs::{self, File};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, UNIX_EPOCH};

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::sha256;

use crate::paths::tests::Scratch;
use crate::restart::{bounded, bounded_started};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const WITHIN: Duration = Duration::from_secs(120);
const WORKLOAD: &str = include_str!("measure/workload.json");
const SAMPLES: &str = include_str!("measure/samples.jsonl");
const MEASURES: &str = include_str!("measure/measures.txt");
const SHAPE: &str = "{\"read_ops\":8,\"read_commands\":4,\"read_ahead\":0,\"buffer_bytes\":16384,\"table_depth\":8,\"metadata_commands\":1,\"sha256\":\"of the file\"}";
const MERGE: &str =
    include_str!("../../kestrike/src/storage/device/spdk/hardware_tests/cell/merge.rs");
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const FIRST: &str = "vol0a1";
const SECOND: &str = "vol0b2";

type Members = Vec<(&'static str, String)>;

fn object(members: &Members) -> String {
    let members = members
        .iter()
        .map(|(key, value)| format!("\"{key}\":{value}"));
    format!("{{{}}}\n", members.collect::<Vec<_>>().join(","))
}

fn set(members: &mut Members, key: &str, value: &str) {
    let held = members.iter_mut().find(|(name, _)| *name == key);
    held.expect("the fixture holds the member").1 = value.to_owned();
}

fn shifted(samples: &str, by: u64) -> String {
    let (header, rest) = samples.split_once('\n').expect("a header");
    let mut text = format!("{header}\n");
    let mut digits = String::new();
    for one in rest.chars() {
        if one.is_ascii_digit() {
            digits.push(one);
            continue;
        }
        if let Ok(number) = digits.parse::<u64>() {
            let stamp = number >= 5_000_000;
            text += &(number + if stamp { by } else { 0 }).to_string();
        }
        digits.clear();
        text.push(one);
    }
    text
}

struct Unit {
    dir: PathBuf,
    named: String,
    record: Members,
    identity: Members,
    samples: String,
}

impl Unit {
    fn new(root: &Path, serial: &str, cpu: u64, samples: String) -> Unit {
        let quoted = |text: &str| format!("\"{text}\"");
        let digest = |of: &str| quoted(&sha256::hex(of.as_bytes()));
        let run = [
            ("form", "1".to_owned()),
            ("run", quoted("made-run-1")),
            ("cycle", "3".to_owned()),
        ];
        let record = [
            ("kind", quoted("made")),
            ("seed", "6".to_owned()),
            ("class", quoted("baseline")),
            ("commit", quoted(COMMIT)),
            ("executable_sha256", digest("executable")),
            ("tools_sha256", digest("tools")),
            ("workload_sha256", digest(WORKLOAD)),
            ("samples_sha256", "null".to_owned()),
            ("shape", SHAPE.to_owned()),
            ("cpus", format!("{{\"owner\":{cpu},\"recovery\":3}}")),
            ("generator", "{\"share_ppm\":249999}".to_owned()),
            ("cut", "null".to_owned()),
            ("measures", "8".to_owned()),
            ("exit", "0".to_owned()),
        ];
        let identity = [
            ("bytes", "1073741824".to_owned()),
            ("serial", quoted(serial)),
            ("namespace", quoted(&format!("nvme{cpu}n1"))),
        ];
        Unit {
            dir: root.join(serial),
            named: serial.to_owned(),
            record: run.clone().into_iter().chain(record).collect(),
            identity: run.into_iter().chain(identity).collect(),
            samples,
        }
    }
}

struct Case {
    scratch: Scratch,
    units: Vec<Unit>,
    owners: &'static str,
    extra: Vec<&'static str>,
}

impl Case {
    fn new() -> Case {
        let scratch = Scratch::within(scratch_root(), "measure-host");
        let slow = SAMPLES.replace("7000284,\"get\",0,1048576", "7050004,\"get\",0,4096");
        let fast = SAMPLES
            .replace("\"begin_us\":5000000", "\"begin_us\":4999000")
            .replace("\"get\",9,1048576,\"miss\"]\n[7666666,7666960,7667010,\"fill\",9,1048576,\"refused\"]", "\"get\",9,1048576,\"refused\"]");
        let slow = slow
            .replace("7666950,\"get\",9", "7999740,\"get\",9")
            .replace("7666960,7667010", "7999750,7999990");
        let units = vec![
            Unit::new(&scratch.0, FIRST, 2, fast),
            Unit::new(&scratch.0, SECOND, 5, shifted(&slow, 360)),
        ];
        fs::write(scratch.0.join("workload.json"), WORKLOAD).expect("the workload is written");
        Case {
            scratch,
            units,
            owners: "2",
            extra: Vec::new(),
        }
    }

    fn write(&mut self) {
        for unit in &mut self.units {
            fs::create_dir(&unit.dir).expect("the unit's directory is made");
            fs::write(unit.dir.join("cell-samples"), &unit.samples).expect("the samples");
            let digest = format!("\"{}\"", sha256::hex(unit.samples.as_bytes()));
            set(&mut unit.record, "samples_sha256", &digest);
            fs::write(unit.dir.join("cell-record"), object(&unit.record)).expect("the record");
            let identity = object(&unit.identity);
            fs::write(unit.dir.join("cell-identity"), identity).expect("the identity");
        }
    }

    fn command(&self, record: &Path) -> Command {
        let mut command = Command::new(BINARY);
        command.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
        command.args(["measure-host", "judge", "--owners", self.owners]);
        for unit in &self.units {
            let mut word = unit.dir.clone().into_os_string();
            word.push(format!("={}", unit.named));
            command.arg("--unit").arg(word);
        }
        command.args(["--run", "made-run-1", "--cycle", "3", "--commit", COMMIT]);
        command.args(["--executable", &sha256::hex(b"executable")]);
        command
            .arg("--workload")
            .arg(self.scratch.0.join("workload.json"));
        command.arg("--record").arg(record).args(&self.extra);
        command
    }

    fn run(&self) -> (Option<i32>, String, String, Value) {
        let record = self.scratch.0.join("host-record");
        let output = bounded(self.command(&record), WITHIN);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
        let record = fs::read(record).expect("the record stands");
        let record = parse(&record).expect("the record is one JSON value");
        let (out, err) = (text(output.stdout), text(output.stderr));
        (output.status.code(), out, err, record)
    }
}

fn at<'v>(value: &'v Value, path: &str) -> &'v Value {
    path.split('.').fold(value, |value, key| match value {
        Value::Object(members) => {
            let held = members.iter().find(|(name, _)| name == key);
            &held.unwrap_or_else(|| panic!("no {key} of {path}")).1
        }
        Value::Array(items) => &items[key.parse::<usize>().expect("an index")],
        _ => panic!("{path} leads through no container"),
    })
}

fn numbers(record: &Value, rows: &[(&str, u64)]) {
    for (path, number) in rows {
        assert_eq!(*at(record, path), Value::Integer(*number), "{path}");
    }
}

#[test]
fn two_owners_that_overlap_in_part_give_the_sums_and_quantiles_worked_by_hand() {
    let mut case = Case::new();
    let stated = [
        ("clock", "\"scripted\"".to_owned()),
        ("shape_selected", "true".to_owned()),
    ];
    let shape = SHAPE.replace("of the file", "of another file");
    set(&mut case.units[1].record, "shape", &shape);
    case.units[1].record.extend(stated);
    case.write();
    let (code, out, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let expected = [
        ("load-throughput", "4530883950", "null", "null"),
        ("steady-throughput", "4197107", "null", "null"),
        ("saturation-throughput", "16783257", "null", "null"),
        ("submit-request-latency-p50", "0.280", "0.280", "0.890"),
        ("submit-request-latency-p90", "50.000", "0.280", "null"),
        ("submit-request-latency-p99", "50.000", "0.890", "null"),
        ("request-latency-p50", "0.284", "0.284", "1.184"),
        ("request-latency-p90", "50.004", "0.284", "null"),
        ("request-latency-p99", "50.004", "1.184", "null"),
        ("submit-hit-latency-p50", "0.280", "0.280", "50.000"),
        ("submit-hit-latency-p90", "50.000", "0.280", "null"),
        ("submit-hit-latency-p99", "50.000", "0.280", "null"),
        ("hit-latency-p50", "0.284", "0.284", "50.004"),
        ("hit-latency-p90", "50.004", "0.284", "null"),
        ("hit-latency-p99", "50.004", "0.284", "null"),
        ("submit-hit-latency-large-p99", "0.280", "0.280", "null"),
        ("hit-latency-large-p99", "0.284", "0.284", "null"),
        ("submit-fill-latency-p99", "0.890", "0.890", "null"),
        ("fill-latency-p99", "1.184", "1.184", "null"),
        ("steady-delivered-ppm", "750135", "null", "null"),
    ];
    let expected = expected.map(|(name, value, low, high)| {
        format!(
            "HOST {{\"target\": \"made.{name}\", \"value\": {value}, \"low\": {low}, \
             \"high\": {high}}}\n"
        )
    });
    assert_eq!(out, expected.concat());
    numbers(
        &record,
        &[
            ("form", 1),
            ("cycle", 3),
            ("seed", 6),
            ("bytes", 1 << 30),
            ("bound_ppm", 250_000),
            ("shape.buffer_bytes", 16384),
            ("owners.1.cpu", 5),
            ("owners.1.share_ppm", 249_999),
            ("phases.0.begin_us", 5_000_360),
            ("phases.0.end_us", 5_003_600),
            ("phases.0.owners.0.bytes", 8 << 20),
            ("phases.0.owners.1.bytes", 6 << 20),
            ("phases.0.owners.1.bytes_per_s", 1_941_807_407),
            ("phases.0.bytes", 14 << 20),
            ("phases.0.bytes_per_s", 4_530_883_950),
            ("phases.1.owners.0.bytes_per_s", 2_097_529),
            ("phases.1.owners.1.bytes_per_s", 2_099_577),
            ("phases.2.owners.0.bytes", 9 << 20),
            ("phases.2.owners.1.bytes", 7 << 20),
            ("latency.count", 9),
            ("latency.submit_us.p99.value", 50_000),
            ("latency.intended_us.p99.value", 50_004),
            ("phases.1.latency.hits.count", 7),
            ("phases.1.latency.hits.intended_us.p50.value", 284),
            ("phases.1.latency.large_hits.count", 6),
            ("phases.1.latency.large_hits.submit_us.p99.value", 280),
            ("phases.1.latency.fills.count", 2),
            ("phases.1.latency.fills.intended_us.p99.value", 1_184),
            ("delivered.requests", 9),
            ("exit", 0),
        ],
    );
    let text = |text: &str| Value::Text(text.to_owned());
    let samples = sha256::hex(case.units[1].samples.as_bytes());
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").expect("the boot ID");
    for (path, value) in [
        ("boot_id", text(boot.trim())),
        ("run", text("made-run-1")),
        ("kind", text("made")),
        ("class", text("baseline")),
        ("commit", text(COMMIT)),
        ("executable_sha256", text(&sha256::hex(b"executable"))),
        ("tools_sha256", text(&sha256::hex(b"tools"))),
        ("workload_sha256", text(&sha256::hex(WORKLOAD.as_bytes()))),
        ("owners.0.serial", text(FIRST)),
        ("owners.1.namespace", text("nvme5n1")),
        ("owners.1.samples_sha256", text(&samples)),
        ("owners.0.clock", Value::Null),
        ("owners.0.shape_selected", Value::Null),
        ("owners.1.clock", text("scripted")),
        ("owners.1.shape_selected", Value::Bool(true)),
        ("condition", Value::Null),
        ("ceiling", Value::Null),
        ("share", Value::Null),
        ("refusal", Value::Null),
    ] {
        assert_eq!(*at(&record, path), value, "{path}");
    }
    let product = fs::read_to_string("/sys/devices/virtual/dmi/id/product_name");
    let product = product.map_or(Value::Null, |name| text(name.trim()));
    assert_eq!(*at(&record, "instance_type"), product);
    let lines = MEASURES.lines().map(|line| line.strip_prefix("MEASURE "));
    let lines = lines.map(|line| parse(line.expect("a line").as_bytes()).expect("one object"));
    let lines = lines.collect();
    assert_eq!(*at(&record, "owners.1.measures"), Value::Array(lines));
    let target = "made.fill-throughput";
    assert_eq!(*at(&record, "owners.0.measures.1.target"), text(target));
    numbers(&record, &[("owners.0.measures.1.value", 1_823_610_434)]);
    let note = "phase saturation: 1 refused and 0 error rows count for no measure";
    let Value::Array(notes) = at(&record, "owners.0.notes") else {
        panic!("the notes are no list");
    };
    assert!(notes.contains(&text(note)), "{notes:?}");
}

#[test]
fn a_third_owner_joins_the_sums_and_is_held_to_the_first() {
    let mut case = Case::new();
    let third = Unit::new(&case.scratch.0, "vol0c3", 7, shifted(SAMPLES, 180));
    case.units.push(third);
    case.owners = "3";
    case.write();
    let (code, out, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    for line in [
        "made.load-throughput\", \"value\": 6472691358,",
        "made.steady-delivered-ppm\", \"value\": 833483,",
    ] {
        assert!(out.contains(line), "{line}: {out}");
    }
    refused("doubled", "vol0c3", "that of the unit vol0a1", |case| {
        let third = Unit::new(&case.scratch.0, "vol0c3", 2, SAMPLES.to_owned());
        case.units.push(third);
        case.owners = "3";
    });
}

#[test]
fn a_record_is_refused_by_its_run_ahead_of_its_exit_and_of_every_samples_file() {
    refused("stale", SECOND, "run \"another\"", |case| {
        case.units[0].samples = SAMPLES.replacen("\"hit\"", "\"mismatched\"", 1);
        set(&mut case.units[1].record, "run", "\"another\"");
        set(&mut case.units[1].record, "exit", "1");
    });
}

fn refused(word: &str, serial: &str, reason: &str, change: impl FnOnce(&mut Case)) {
    let mut case = Case::new();
    change(&mut case);
    case.write();
    held(&case, word, serial, reason);
}

fn held(case: &Case, word: &str, serial: &str, reason: &str) {
    let (code, out, err, record) = case.run();
    let said = format!("measure-host: {word} {serial}: ");
    assert!(
        err.starts_with(&said) && err.contains(reason),
        "{said}{reason}: {err}"
    );
    assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
    let text = |text: &str| Value::Text(text.to_owned());
    assert_eq!(*at(&record, "refusal.word"), text(word));
    assert_eq!(*at(&record, "refusal.serial"), text(serial));
    numbers(&record, &[("form", 1), ("exit", 1), ("cycle", 3)]);
    assert_eq!(*at(&record, "kind"), text("made"));
    assert_eq!(*at(&record, "phases"), Value::Array(Vec::new()));
    assert_eq!(*at(&record, "latency"), Value::Null);
}

#[test]
fn each_word_refuses_a_made_unit_by_its_serial_and_gives_no_line() {
    let record = |key: &'static str, value: &'static str| {
        move |case: &mut Case| set(&mut case.units[1].record, key, value)
    };
    let identity = |key: &'static str, value: &'static str| {
        move |case: &mut Case| set(&mut case.units[1].identity, key, value)
    };
    refused("missing", SECOND, "exit 1 with the cut \"limit\"", |case| {
        set(&mut case.units[1].record, "exit", "1");
        set(&mut case.units[1].record, "cut", "\"limit\"");
    });
    refused("missing", SECOND, "no judged line", record("measures", "0"));
    let text = record("measures", "\"8\"");
    refused(
        "missing",
        SECOND,
        "no whole number as the member measures",
        text,
    );
    let text = record("generator", "{\"share_ppm\":\"9\"}");
    refused(
        "missing",
        SECOND,
        "no whole number as the member share_ppm",
        text,
    );
    refused(
        "missing",
        SECOND,
        "no boolean as the member shape_selected",
        |case| {
            let stated = ("shape_selected", "\"true\"".to_owned());
            case.units[1].record.push(stated);
        },
    );
    refused("missing", SECOND, "lacks the member seed", |case| {
        case.units[1].record.retain(|(key, _)| *key != "seed");
    });
    refused("doubled", "vol-0a1", "its serial", |case| {
        case.units[1].named = "vol-0a1".to_owned();
        set(&mut case.units[1].identity, "serial", "\"vol0a1\"");
    });
    let namespace = identity("namespace", "\"nvme2n1\"");
    refused("doubled", SECOND, "its namespace", namespace);
    let cpus = record("cpus", "{\"owner\":2,\"recovery\":3}");
    refused("doubled", SECOND, "its owner processor", cpus);
    let serial = identity("serial", "\"vol0c3\"");
    refused("another-drive", SECOND, "vol0c3", serial);
    refused(
        "stale",
        SECOND,
        "cell-identity reads cycle 2",
        identity("cycle", "2"),
    );
    refused("stale", SECOND, "monotonic clock", |case| {
        case.units[1].samples = shifted(SAMPLES, 1 << 60);
    });
    refused("unlike", SECOND, "in bytes", identity("bytes", "4096"));
    refused("generator", SECOND, "no share", record("generator", "null"));
    let bound = record("generator", "{\"share_ppm\":250000}");
    refused("generator", SECOND, "bound of 250000", bound);
    refused("generator", FIRST, "bound of 249999", |case| {
        case.extra = vec!["--generator-ppm", "249999"];
    });
    refused("judge", SECOND, "another run or seed", |case| {
        case.units[1].samples = SAMPLES.replacen("made-run-1", "made-run-2", 1);
    });
    refused("unlike", SECOND, "in shape", record("shape", "null"));
    refused("judge", SECOND, "line 3", |case| {
        case.units[1].samples = SAMPLES.replacen("\"acked\"", "\"hit\"", 1);
    });
    refused("judge", SECOND, "mismatched", |case| {
        case.units[1].samples = SAMPLES.replacen("\"hit\"", "\"mismatched\"", 1);
    });
    refused("judge", SECOND, "of the tape", |case| {
        case.units[1].samples = SAMPLES.replacen("\"get\",4,", "\"get\",5,", 1);
    });
}

#[test]
fn every_key_that_the_merge_compares_is_refused_where_one_unit_holds_another_value() {
    let (_, behind) = MERGE
        .split_once("const COMPARED: [&str; 11] = [")
        .expect("the keys");
    let (keys, _) = behind.split_once("];").expect("the end of the keys");
    let keys: Vec<&str> = keys.split('"').skip(1).step_by(2).collect();
    assert_eq!(keys.len(), 11, "{keys:?}");
    assert!(MERGE.contains("const BOUND_PPM: u64 = 250_000;"));
    let digest = format!("\"{}\"", sha256::hex(b"another"));
    let shape = SHAPE.replace("\"read_ops\":8", "\"read_ops\":16");
    for key in keys {
        let (word, value) = match key {
            "run" | "commit" => ("stale", "\"another\""),
            "executable_sha256" => ("stale", digest.as_str()),
            "cycle" => ("stale", "4"),
            "form" => ("unlike", "2"),
            "seed" => ("unlike", "5"),
            "kind" | "class" => ("unlike", "\"another\""),
            "shape" => ("unlike", shape.as_str()),
            _ => ("unlike", digest.as_str()),
        };
        refused(word, SECOND, key, |case| {
            set(&mut case.units[1].record, key, value)
        });
    }
}

#[test]
fn files_that_are_absent_doubled_or_of_another_boot_are_refused() {
    let mut case = Case::new();
    case.write();
    for name in ["cell-samples", "cell-identity", "cell-record"] {
        fs::remove_file(case.units[1].dir.join(name)).expect("the file goes");
        held(&case, "missing", SECOND, name);
        fs::remove_file(case.scratch.0.join("host-record")).expect("the record goes");
    }
    let mut case = Case::new();
    case.write();
    let copied = case.units[1].dir.join("cell-samples");
    fs::write(copied, SAMPLES).expect("another owner's samples");
    held(&case, "judge", SECOND, "another SHA-256");
    let mut case = Case::new();
    case.write();
    let link = case.scratch.0.join("link");
    std::os::unix::fs::symlink(&case.units[0].dir, &link).expect("the link is made");
    case.units[1].dir = link;
    held(&case, "doubled", SECOND, "its directory");
    let mut case = Case::new();
    case.write();
    let stat = fs::read_to_string("/proc/stat").expect("the kernel's counts");
    let booted = stat.lines().find_map(|line| line.strip_prefix("btime "));
    let booted: u64 = booted.and_then(|at| at.parse().ok()).expect("a boot time");
    let record = File::open(case.units[1].dir.join("cell-record")).expect("the record opens");
    let before = UNIX_EPOCH + Duration::from_secs(booted - 1);
    record.set_modified(before).expect("the time is set");
    held(&case, "stale", SECOND, "ahead of this boot");
}

#[test]
fn a_count_of_units_other_than_the_owners_is_refused_as_missing() {
    for owners in ["1", "3"] {
        let mut case = Case::new();
        case.write();
        case.owners = owners;
        let (code, out, err, record) = case.run();
        let said =
            format!("measure-host: missing no unit: the call names 2 units and {owners} owners\n");
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (Some(1), "", said.as_str())
        );
        assert_eq!(*at(&record, "refusal.serial"), Value::Null);
    }
}

#[test]
fn a_window_of_nine_tenths_passes_and_one_microsecond_less_reads_apart() {
    refused("apart", SECOND, "in phase load", |case| {
        case.units[1].samples = shifted(SAMPLES, 361);
    });
    refused("apart", SECOND, "in phase load", |case| {
        case.units[1].samples = shifted(SAMPLES, 20_000_000);
    });
}

#[test]
fn an_owner_that_ends_no_byte_of_a_phase_reads_idle() {
    refused("idle", SECOND, "in phase saturation", |case| {
        let opened = "{\"phase\":\"saturation\",\"begin_us\":8100360}";
        let samples = case.units[1].samples.split_once(opened);
        let (ahead, behind) = samples.expect("the phase opens");
        let (rows, rest) = behind.split_once('{').expect("the phase closes");
        let rows = rows.replace("\"hit\"", "\"refused\"");
        case.units[1].samples = format!("{ahead}{opened}{rows}{{{rest}");
    });
}

#[test]
fn an_entry_at_the_record_exits_2_unchanged_and_lines_not_written_exit_3_with_the_record() {
    let mut case = Case::new();
    case.write();
    let record = case.scratch.0.join("host-record");
    let mut full = case.command(&record);
    let sink = File::options().write(true).open("/dev/full");
    full.stdout(sink.expect("/dev/full opens"))
        .stderr(Stdio::piped());
    let full = full.process_group(0).spawn().expect("the tool starts");
    let output = bounded_started(full, WITHIN);
    let err = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(3), "{err}");
    assert!(err.contains("the lines are not written whole"), "{err}");
    let written = fs::read(&record).expect("the record stands");
    numbers(&parse(&written).expect("whole"), &[("exit", 0)]);
    let output = bounded(case.command(&record), WITHIN);
    assert_eq!(
        (output.status.code(), output.stdout.as_slice()),
        (Some(2), &b""[..])
    );
    assert_eq!(fs::read(&record).expect("the record stands"), written);
}
