#![cfg(target_os = "linux")]
//! `measure-host judge` accepts a nine-tenths overlap and reports `apart` when the overlap is one
//! microsecond shorter.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, UNIX_EPOCH};

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::sha256;
use kestrike_tools::measure::tape::Tape;
use kestrike_tools::measure::workload::Workload;

use crate::model_links::runs::{UNREAD_WITHIN, unread};
use crate::paths::tests::Scratch;
use crate::restart::{bounded, bounded_started};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const WITHIN: Duration = Duration::from_secs(120);
const WORKLOAD: &str = include_str!("measure/workload.json");
const SAMPLES: &str = include_str!("measure/samples.jsonl");
const SHAPE: &str = "{\"read_ops\":8,\"read_commands\":4,\"read_ahead\":0,\"buffer_bytes\":16384,\"table_depth\":8,\"metadata_commands\":1,\"sha256\":\"4444444444444444444444444444444444444444444444444444444444444444\"}";
const MERGE: &str =
    include_str!("../../kestrike/src/storage/device/spdk/hardware_tests/cell/merge.rs");
const OPS: &str = include_str!("../../kestrike/src/storage/device/spdk/hardware_tests/cell/ops.rs");
const RECORD: &str =
    include_str!("../../kestrike/src/storage/device/spdk/hardware_tests/cell/record.rs");
const INPUTS: &str =
    include_str!("../../kestrike/src/storage/device/spdk/hardware_tests/cell/inputs.rs");
const JOURNAL: &str =
    include_str!("../../kestrike/src/storage/device/spdk/hardware_tests/cell/journal.rs");
const BOUNDED: &str =
    include_str!("../../kestrike/src/storage/device/spdk/hardware_tests/cell/binding/bounded.rs");
/// The cell's binding file, which holds `queue_noted`: the cell's `device.rs` calls it under the name `queued` where it writes the member `queue`.
const DEVICE: &str =
    include_str!("../../kestrike/src/storage/device/spdk/hardware_tests/cell/binding.rs");
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const GENERATOR: &str = "{\"pattern_bytes\":67108864,\"pattern_us\":2660739,\"hit_bytes\":6303744,\"compared_bytes\":6305472,\"span_us\":1000000,\"share_ppm\":249999}";
const FIVE: &str = "[\"load\",\"steady\",\"saturation\",\"restart\",\"refill\"]";
const DRAINED: &str = "{\"load\":{\"hit\":0,\"other\":0},\"steady\":{\"hit\":0,\"other\":7},\"saturation\":{\"hit\":0,\"other\":0},\"restart\":{\"hit\":0,\"other\":0},\"refill\":{\"hit\":0,\"other\":0}}";
const LATER: &str = ",\"restart\":{\"hit\":0,\"other\":0},\"refill\":{\"hit\":0,\"other\":0}";
const SERVING: &str = "{\"clock\":\"boottime\",\"period_us\":100000,\"deadline_us\":1000000,\"reports\":{\"sent\":12,\"ended\":11,\"given_up\":1},\"answer_us\":{\"p99\":930,\"max\":null},\"start_gap_us_max\":100400}";
const FRAGMENTS: &str = "{\"arena_bytes\":4429676544,\"arrival\":\"in the turn\",\"begins\":\"at the offer, every fragment ready\",\"buffer_bytes\":16384,\"check\":\"tag and crc32c\",\"checker_cpu\":7,\"edged\":[false,true],\"fragment_at\":4096,\"gap_ns\":0,\"lies\":\"the volume's arena, pool packet-receive\",\"pace_us\":0,\"turn_copy_bytes\":270336,\"turn_fragments\":32,\"word\":\"fragments\"}";
const FIRST: &str = "vol0a1";
const SECOND: &str = "vol0b2";
const THIRD: &str = "vol0c3";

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
    moved(samples, 5_000_000, by)
}

fn moved(samples: &str, from: u64, by: u64) -> String {
    let (header, rest) = samples.split_once('\n').expect("a header");
    let mut text = format!("{header}\n");
    let mut digits = String::new();
    for one in rest.chars() {
        if one.is_ascii_digit() {
            digits.push(one);
            continue;
        }
        if let Ok(number) = digits.parse::<u64>() {
            let stamp = number >= from;
            text += &(number + if stamp { by } else { 0 }).to_string();
        }
        digits.clear();
        text.push(one);
    }
    text
}

fn workload(kind: &str) -> String {
    let weighed = WORKLOAD.replace("\"weights\": [0, 1]", "\"weights\": [1, 4]");
    let capped = weighed.replace("\"refill_cap_s\": 60", "\"refill_cap_s\": 1");
    capped.replace("\"kind\": \"made\"", &format!("\"kind\": \"{kind}\""))
}

fn samples(kind: &str) -> String {
    let digest = |text: &str| sha256::hex(text.as_bytes());
    let mut text = SAMPLES.replace(&digest(WORKLOAD), &digest(&workload(kind)));
    for (golden, made) in [
        ("\"kind\":\"made\"", format!("\"kind\":\"{kind}\"").as_str()),
        ("\"get\",4,1048576", "\"get\",4,4096"),
        ("\"get\",7,1048576", "\"get\",7,4096"),
        ("\"fill\",4,1048576", "\"fill\",4,4096"),
        ("\"fill\",7,1048576", "\"fill\",7,4096"),
        ("\"end_us\":5003600", "\"end_us\":5003570"),
        ("\"end_us\":8000000", "\"end_us\":7667010"),
        ("\"end_us\":12300000", "\"end_us\":11867000"),
        ("\"end_us\":12410000", "\"end_us\":12403360"),
        (
            "[12400960,12400960,12401760,\"fill\",3,1048576,\"acked\"]\n",
            "",
        ),
    ] {
        assert!(text.contains(golden), "{golden}");
        text = text.replace(golden, made);
    }
    text
}

fn changed(samples: &str, from: &str, to: &str) -> String {
    assert!(samples.contains(from), "{from}");
    samples.replacen(from, to, 1)
}

struct Unit {
    dir: PathBuf,
    named: String,
    record: Members,
    identity: Members,
    samples: String,
}

impl Unit {
    fn new(root: &Path, kind: &str, (serial, cpu): (&str, u64), samples: String) -> Unit {
        let quoted = |text: &str| format!("\"{text}\"");
        let digest = |of: &str| quoted(&sha256::hex(of.as_bytes()));
        let run = [
            ("form", "1".to_owned()),
            ("run", quoted("made-run-1")),
            ("cycle", "3".to_owned()),
        ];
        let record = [
            ("kind", quoted(kind)),
            ("seed", "6".to_owned()),
            ("class", quoted("baseline")),
            ("commit", quoted(COMMIT)),
            ("executable_sha256", digest("executable")),
            ("tools_sha256", digest("tools")),
            ("workload_sha256", digest(&workload(kind))),
            ("samples_sha256", "null".to_owned()),
            ("shape", SHAPE.to_owned()),
            ("cpus", format!("{{\"owner\":{cpu},\"recovery\":3}}")),
            ("generator", GENERATOR.to_owned()),
            ("cut", "null".to_owned()),
            ("teardown", "null".to_owned()),
            ("unstopped", "null".to_owned()),
            ("release", "null".to_owned()),
            ("kernel_read", quoted("released")),
            ("judge", "null".to_owned()),
            ("measures", "8".to_owned()),
            ("verdict", "null".to_owned()),
            ("gets_reported_from_draining", DRAINED.to_owned()),
            ("limit", "null".to_owned()),
            ("exit", "0".to_owned()),
            ("clock", quoted("scripted")),
            ("compare", quoted("whole")),
            ("pool_bytes", "null".to_owned()),
            ("concurrency", "2".to_owned()),
            ("fills_in_flight", "2".to_owned()),
            ("journal", quoted("closed")),
            ("bodies", "{\"word\":\"whole\"}".to_owned()),
            ("phases", FIVE.to_owned()),
            ("shape_selected", "null".to_owned()),
        ];
        let serving = (kind == "ebs").then(|| ("serving", SERVING.to_owned()));
        let identity = [
            ("bytes", "1073741824".to_owned()),
            ("serial", quoted(serial)),
            ("namespace", quoted(&format!("nvme{cpu}n1"))),
        ];
        Unit {
            dir: root.join(serial),
            named: serial.to_owned(),
            record: run
                .clone()
                .into_iter()
                .chain(record)
                .chain(serving)
                .collect(),
            identity: run.into_iter().chain(identity).collect(),
            samples,
        }
    }
}

struct Case {
    scratch: Scratch,
    kind: &'static str,
    units: Vec<Unit>,
    owners: &'static str,
    extra: Vec<&'static str>,
}

impl Case {
    fn new() -> Case {
        Case::of("ebs")
    }

    fn of(kind: &'static str) -> Case {
        let scratch = Scratch::within(scratch_root(), "measure-host");
        let mut fast = samples(kind);
        for (from, to) in [
            ("\"begin_us\":5000000", "\"begin_us\":4999000"),
            (
                "[7666666,7666960,7667010,\"fill\",9,1048576,\"refused\"]\n",
                "",
            ),
            (
                "\"get\",9,1048576,\"miss\"",
                "\"get\",9,1048576,\"refused\"",
            ),
            ("\"end_us\":7667010", "\"end_us\":7666950"),
        ] {
            fast = changed(&fast, from, to);
        }
        let slow = changed(&samples(kind), "7333617,\"get\",4", "7383337,\"get\",4");
        let units = vec![
            Unit::new(&scratch.0, kind, (FIRST, 2), fast),
            Unit::new(&scratch.0, kind, (SECOND, 5), shifted(&slow, 357)),
        ];
        fs::write(scratch.0.join("workload.json"), workload(kind)).expect("the workload");
        Case {
            scratch,
            kind,
            units,
            owners: "2",
            extra: Vec::new(),
        }
    }

    fn third(&mut self, cpu: u64, by: u64) {
        let samples = shifted(&samples(self.kind), by);
        let unit = Unit::new(&self.scratch.0, self.kind, (THIRD, cpu), samples);
        self.units.push(unit);
        self.owners = "3";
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

    fn words(&self, record: &Path) -> Vec<OsString> {
        let mut words = vec![OsString::from("measure-host"), "judge".into()];
        for unit in &self.units {
            let mut word = unit.dir.clone().into_os_string();
            word.push(format!("={}", unit.named));
            words.extend(["--unit".into(), word]);
        }
        let executable = sha256::hex(b"executable");
        for (flag, value) in [
            ("--owners", self.owners),
            ("--run", "made-run-1"),
            ("--cycle", "3"),
            ("--commit", COMMIT),
            ("--executable", &executable),
        ] {
            words.extend([flag.into(), value.into()]);
        }
        let workload = self.scratch.0.join("workload.json").into_os_string();
        words.extend(["--workload".into(), workload]);
        words.extend(["--record".into(), record.as_os_str().to_owned()]);
        words.extend(self.extra.iter().map(OsString::from));
        words
    }

    fn run(&self) -> (Option<i32>, String, String, Value) {
        let path = self.scratch.0.join("host-record");
        let (code, out, err) = ended(started(&self.words(&path)));
        let record = fs::read(&path).expect("the record stands");
        fs::remove_file(&path).expect("the record goes");
        let record = parse(&record).expect("the record is one JSON value");
        (code, out, err, record)
    }
}

fn started(words: &[OsString]) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    command.args(words);
    command
}

fn ended(command: Command) -> (Option<i32>, String, String) {
    let output = bounded(command, WITHIN);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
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
    let reordered = changed(SHAPE, "\"read_ops\":8,", "");
    let reordered = changed(&reordered, "\"sha256\":\"4", "\"sha256\":\"5");
    let reordered = changed(&reordered, "\"}", "\",\"read_ops\":8}");
    set(&mut case.units[1].record, "shape", &reordered);
    set(&mut case.units[1].record, "shape_selected", "true");
    case.units[0].named = "vol-0a1".to_owned();
    case.write();
    let (code, out, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let expected = [
        ("load-throughput", "3593720510", "null", "null"),
        ("steady-throughput", "3782413", "null", "null"),
        ("saturation-throughput", "11558942", "null", "null"),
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
        ("steady-delivered-ppm", "900000", "null", "null"),
    ];
    let expected = expected.map(|(name, value, low, high)| {
        format!(
            "HOST {{\"target\": \"ebs.{name}\", \"value\": {value}, \"low\": {low}, \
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
            ("phases.0.begin_us", 5_000_357),
            ("phases.0.end_us", 5_003_570),
            ("phases.0.owners.0.bytes", 6_299_648),
            ("phases.0.requests.all", 14),
            ("phases.0.requests.refused", 0),
            ("phases.1.requests.all", 10),
            ("phases.1.requests.refused", 1),
            ("phases.2.requests.all", 18),
            ("phases.2.requests.refused", 2),
            ("phases.2.requests.failed", 0),
            ("phases.0.owners.1.bytes", 5_246_976),
            ("phases.0.owners.1.bytes_per_s", 1_633_045_751),
            ("phases.0.bytes", 11_546_624),
            ("phases.0.bytes_per_s", 3_593_720_510),
            ("phases.1.owners.0.bytes_per_s", 1_889_977),
            ("phases.1.owners.1.bytes_per_s", 1_892_435),
            ("phases.2.owners.0.bytes", 6_303_744),
            ("phases.2.owners.1.bytes", 5_251_072),
            ("latency.count", 9),
            ("latency.submit_us.p50.low", 280),
            ("latency.submit_us.p50.high", 890),
            ("latency.submit_us.p99.value", 50_000),
            ("latency.intended_us.p99.value", 50_004),
            ("phases.1.latency.hits.count", 7),
            ("phases.1.latency.hits.intended_us.p50.value", 284),
            ("phases.1.latency.large_hits.count", 4),
            ("phases.1.latency.large_hits.submit_us.p99.value", 280),
            ("phases.1.latency.fills.count", 2),
            ("phases.1.latency.fills.intended_us.p99.value", 1_184),
            ("delivered.requests", 9),
            ("delivered.ppm", 900_000),
            ("exit", 0),
        ],
    );
    let text = |text: &str| Value::Text(text.to_owned());
    let samples = sha256::hex(case.units[1].samples.as_bytes());
    let digest = sha256::hex(workload("ebs").as_bytes());
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").expect("the boot ID");
    for (path, value) in [
        ("boot_id", text(boot.trim())),
        ("run", text("made-run-1")),
        ("kind", text("ebs")),
        ("class", text("baseline")),
        ("commit", text(COMMIT)),
        ("executable_sha256", text(&sha256::hex(b"executable"))),
        ("tools_sha256", text(&sha256::hex(b"tools"))),
        ("workload_sha256", text(&digest)),
        ("owners.0.serial", text(FIRST)),
        ("phases.0.owners.0.serial", text(FIRST)),
        ("owners.1.namespace", text("nvme5n1")),
        ("owners.1.samples_sha256", text(&samples)),
        ("owners.0.clock", text("scripted")),
        ("clock", text("scripted")),
        ("compare", text("whole")),
        ("latency.submit_us.p99.high", Value::Null),
        ("fills_in_flight", Value::Integer(2)),
        ("journal", text("closed")),
        ("run_phases.4", text("refill")),
        ("owners.0.shape_selected", Value::Null),
        ("phases.2.settled", Value::Null),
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
    let mut words = vec!["measure-judge".into(), "samples".into()];
    words.extend([
        "--workload".into(),
        case.scratch.0.join("workload.json").into(),
    ]);
    words.extend([
        "--samples".into(),
        case.units[1].dir.join("cell-samples").into(),
    ]);
    let (code, judged, _) = ended(started(&words));
    let lines = judged.lines().map(|line| line.strip_prefix("MEASURE "));
    let lines = lines.map(|line| parse(line.expect("a line").as_bytes()).expect("one object"));
    let lines: Vec<Value> = lines.collect();
    assert_eq!((code, lines.is_empty()), (Some(0), false));
    assert_eq!(*at(&record, "owners.1.measures"), Value::Array(lines));
    let target = "ebs.fill-throughput";
    assert_eq!(*at(&record, "owners.0.measures.1.target"), text(target));
    numbers(&record, &[("owners.0.measures.1.value", 1_378_478_774)]);
    let note = "phase saturation: 1 refused and 0 error rows count for no measure";
    let Value::Array(notes) = at(&record, "owners.0.notes") else {
        panic!("the notes are no list");
    };
    assert!(notes.contains(&text(note)), "{notes:?}");
}

#[test]
fn a_third_owner_bounds_the_window_joins_the_sums_and_is_held_to_each_other() {
    for order in [[0, 2, 1], [1, 2, 0], [0, 1, 2], [1, 0, 2]] {
        let mut case = Case::new();
        case.third(7, 180);
        let mut units: Vec<Option<Unit>> = case.units.drain(..).map(Some).collect();
        case.units = order.map(|at| units[at].take().expect("a unit")).into();
        case.write();
        let (code, out, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{order:?}");
        for line in [
            "ebs.load-throughput\", \"value\": 5226766262,",
            "ebs.steady-delivered-ppm\", \"value\": 928571,",
        ] {
            assert!(out.contains(line), "{line}: {out}");
        }
        numbers(
            &record,
            &[
                ("phases.0.begin_us", 5_000_357),
                ("phases.0.end_us", 5_003_570),
                ("latency.count", 14),
            ],
        );
    }
    for (name, cpu) in [(FIRST, 2), (SECOND, 5)] {
        let node = format!("\"nvme{cpu}n1\"");
        let hyphened = name.replace("vol", "vol-");
        let reason = |what: &str| format!("its {what} is that of the unit {name}");
        refused("doubled", THIRD, &reason("owner processor"), |case| {
            case.third(cpu, 0);
            set(&mut case.units[2].identity, "namespace", "\"nvme9n1\"");
            set(&mut case.units[2].record, "class", "\"noise\"");
        });
        refused("doubled", THIRD, &reason("namespace"), |case| {
            case.third(7, 0);
            set(&mut case.units[2].identity, "namespace", &node);
        });
        refused("doubled", &hyphened, &reason("serial"), |case| {
            case.third(7, 0);
            case.units[2].named = hyphened.clone();
            set(
                &mut case.units[2].identity,
                "serial",
                &format!("\"{hyphened}\""),
            );
        });
    }
    for (key, value) in [("journal", "\"open\""), ("class", "\"noise\"")] {
        refused("unlike", THIRD, &format!("vol0a1 in {key}"), |case| {
            case.third(7, 0);
            set(&mut case.units[2].record, key, value);
        });
    }
    for (at, name) in [(0, FIRST), (1, SECOND)] {
        let mut case = Case::new();
        case.third(7, 0);
        case.write();
        case.units[2].dir = case.scratch.0.join("link");
        symlink(&case.units[at].dir, &case.units[2].dir).expect("the link is made");
        let reason = format!("its directory is that of the unit {name}");
        held(&case, "doubled", THIRD, &reason);
    }
}

#[test]
fn a_row_that_ended_at_a_window_s_first_instant_counts_and_one_microsecond_ahead_does_not() {
    for (sent, bytes, hits, delivered) in [
        ("6000004,6000357", 3_153_920, 8, 9),
        ("6000004,6000356", 3_149_824, 7, 9),
        ("6000357,6000637", 3_153_920, 8, 9),
    ] {
        let mut case = Case::new();
        case.units[0].samples = changed(&case.units[0].samples, "6000004,6000284", sent);
        case.write();
        let (code, _, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{sent}");
        numbers(
            &record,
            &[
                ("phases.1.begin_us", 6_000_357),
                ("phases.1.owners.0.bytes", bytes),
                ("phases.1.latency.hits.count", hits),
                ("delivered.requests", delivered),
                ("delivered.ppm", 900_000),
            ],
        );
    }
}

#[test]
fn a_row_that_failed_inside_a_window_counts_in_no_sum() {
    for (outcome, [refused, failed]) in [("\"refused\"", [2, 0]), ("\"error\"", [1, 1])] {
        let mut case = Case::new();
        case.units[0].samples = samples("ebs").replace("\"refused\"", outcome);
        case.write();
        let (code, _, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{outcome}");
        numbers(
            &record,
            &[
                ("phases.1.end_us", 7_667_010),
                ("phases.1.owners.0.bytes", 3_149_824),
                ("phases.1.latency.fills.count", 2),
                ("phases.2.owners.0.bytes", 6_303_744),
                ("phases.2.requests.all", 18),
                ("phases.2.requests.refused", refused),
                ("phases.2.requests.failed", failed),
                ("delivered.requests", 9),
            ],
        );
    }
}

#[test]
fn a_record_is_refused_by_the_call_s_words_ahead_of_its_exit_and_of_every_samples_file() {
    let digest = format!("\"{}\"", sha256::hex(b"another"));
    for (key, value) in [
        ("run", "\"another\""),
        ("cycle", "4"),
        ("commit", "\"1123456789abcdef0123456789abcdef01234567\""),
        ("executable_sha256", digest.as_str()),
    ] {
        for exit in ["0", "1"] {
            refused(
                "stale",
                FIRST,
                &format!("cell-record reads {key} "),
                |case| {
                    for unit in &mut case.units {
                        set(&mut unit.record, key, value);
                        set(&mut unit.record, "exit", exit);
                    }
                },
            );
        }
    }
    refused("missing", SECOND, "reads exit 1", |case| {
        case.units[0].samples = changed(SAMPLES, "\"hit\"", "\"mismatched\"");
        set(&mut case.units[1].record, "exit", "1");
        set(&mut case.units[1].record, "measures", "0");
        set(&mut case.units[1].record, "phases", "[\"load\"]");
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
    let printed = err
        .strip_prefix(&said)
        .and_then(|why| why.strip_suffix('\n'));
    let printed = printed.expect("one line of the refusal");
    assert_eq!(*at(&record, "refusal.reason"), text(printed));
    numbers(&record, &[("form", 1), ("exit", 1), ("cycle", 3)]);
    assert_eq!(*at(&record, "kind"), text(case.kind));
    for list in ["owners", "phases"] {
        assert_eq!(*at(&record, list), Value::Array(Vec::new()));
    }
    for key in [
        "class",
        "seed",
        "tools_sha256",
        "shape",
        "compare",
        "run_phases",
        "clock",
        "fills_in_flight",
        "journal",
        "bytes",
        "latency",
        "delivered",
    ] {
        assert_eq!(*at(&record, key), Value::Null, "{key}");
    }
}

fn cells<const N: usize>(row: &str) -> [&str; N] {
    let cells: Vec<&str> = row.split(" | ").collect();
    cells.try_into().expect("a row of the table")
}

const PREFLIGHT: &str = r#"missing | cell-record | measures | 0 | no judged line as the member measures
missing | cell-record | measures | "8" | no whole number as the member measures
missing | cell-record | generator | "9" for 249999 | no whole number as the member share_ppm
missing | cell-record | cycle | "3" | cell-record holds no value of the known form as the member cycle
missing | cell-record | run | null | cell-record holds no value of the known form as the member run
missing | cell-identity | form | null | cell-identity holds no value of the known form as the member form
missing | cell-record | verdict | "none" | as the member verdict
missing | cell-record | gets_reported_from_draining | null | no object as the member gets_reported
missing | cell-record | gets_reported_from_draining | "load":{"hit":1 for "load":{"hit":0 | draining load reads hit 1
missing | cell-record | gets_reported_from_draining | "steady":{"hit":1 for "steady":{"hit":0 | draining steady reads hit 1
missing | cell-record | gets_reported_from_draining | "saturation":{"hit":1 for "saturation":{"hit":0 | draining saturation reads hit 1
missing | cell-record | gets_reported_from_draining | "restart":{"hit":1 for "restart":{"hit":0 | draining restart reads hit 1
missing | cell-record | gets_reported_from_draining | "refill":{"hit":2 for "refill":{"hit":0 | draining refill reads hit 2
missing | cell-record | gets_reported_from_draining | "steady":{"hit":null for "steady":{"hit":0 | as the member hit
missing | cell-record | teardown | "made" | reads exit 0 with the teardown "made"
missing | cell-record | unstopped | "made" | reads exit 0 with the unstopped "made"
missing | cell-record | release | "made" | reads exit 0 with the release "made"
missing | cell-record | judge | "made" | reads exit 0 with the judge "made"
missing | cell-record | seed | 7 | no seed of the workload file as the member seed
missing | cell-record | cpus | null | no object as the member cpus
missing | cell-record | cpus | {"owner":"2","recovery":3} | no whole number as the member owner
missing | cell-record | cpus | {"owner":4294967296,"recovery":3} | no owner of 32 bits as the member cpus
missing | cell-record | serving | true | no object as the member serving
missing | cell-record | serving | {} | serving lacks the member clock
missing | cell-record | serving | "clock":"scripted" for "clock":"boottime" | serving reads clock "scripted" and not "boottime"
missing | cell-record | serving | "period_us":null for "period_us":100000 | as the member period_us
missing | cell-record | serving | "deadline_us":null for "deadline_us":1000000 | as the member deadline_us
missing | cell-record | serving | "start_gap_us_max":null for "start_gap_us_max":100400 | as the member start_gap_us_max
missing | cell-record | serving | "reports":7,"spare":{ for "reports":{ | no object as the member reports
missing | cell-record | serving | "spare":{ for "reports":{ | serving lacks the member reports
missing | cell-record | serving | "ended":null for "ended":11 | as the member ended
missing | cell-record | serving | "sent":"12" for "sent":12 | serving reports holds no whole number as the member sent
missing | cell-record | serving | "late":1 for "given_up":1 | serving reports lacks the member given_up
missing | cell-record | serving | "answered":{ for "answer_us":{ | serving lacks the member answer_us
missing | cell-record | serving | "answer_us":930,"spare":{ for "answer_us":{ | serving holds no object as the member answer_us
unlike | cell-record | form | 2 | cell-record reads form 2
unlike | cell-record | kind | "nvme" | cell-record reads kind "nvme"
unlike | cell-record | workload_sha256 | "55" | cell-record reads workload_sha256 "55"
missing | cell-record | limit | "passed" | reads exit 0 with the limit "passed"
missing | cell-record | cut | "clock" | reads exit 0 with the cut "clock"
missing | cell-record | kernel_read | null | no text as the member kernel_read
missing | cell-record | class | "made" | no known class as the member class
missing | cell-record | tools_sha256 | "made" | no SHA-256 as the member tools_sha256
missing | cell-record | shape | 256 for 0 | read_ahead
missing | cell-record | shape | "made" for "read_ahead" | made
missing | cell-record | shape | "g for "4 | no SHA-256 as the member sha256
missing | cell-record | shape | 8 | no object as the member shape
missing | cell-record | shape | "read_ops":1, for "read_ops":8, | no counts that the cell takes
missing | cell-record | shape | "read_commands":0 for "read_commands":4 | no counts that the cell takes
missing | cell-record | shape | "metadata_commands":0 for "metadata_commands":1 | no counts that the cell takes
missing | cell-record | shape | "write_join":0,"sha256" for "sha256" | write_join
missing | cell-record | shape | "write_join":4097,"sha256" for "sha256" | write_join
missing | cell-record | shape | "write_join":4294967296,"sha256" for "sha256" | write_join
missing | cell-record | shape | "best_fit":false,"sha256" for "sha256" | best_fit
missing | cell-record | shape | "hold_full":1,"sha256" for "sha256" | hold_full
missing | cell-record | compare | 7 | no word of its class as the member compare
missing | cell-record | compare | null | no word of its class as the member compare
missing | cell-record | compare | "sampled" | no word of its class as the member compare
missing | cell-record | compare | "edges" | no word of its class as the member compare
missing | cell-record | journal | ["closed"] | no word of its class as the member journal
missing | cell-record | journal | "half" | no word of its class as the member journal
missing | cell-record | clock | 7 | no text of a clock as the member clock
missing | cell-record | fills_in_flight | 0 | no count above 0 as the member fills_in_flight
missing | cell-record | fills_in_flight | 1025 | no count of 1024 or less as the member fills_in_flight
missing | cell-record | fills_in_flight | null | no whole number as the member fills_in_flight
missing | cell-record | pool_bytes | 1.5 | no whole number or null as the member pool_bytes
unlike | cell-record | concurrency | 3 | cell-record reads concurrency 3 and not 2
missing | cell-record | clock | "unstated" | no text of a clock as the member clock
missing | cell-record | phases | "five" | as the member phases
missing | cell-record | phases | ["load","steady","saturation"] | no count of 0 as the member measures
unlike | cell-record | phases | ["load","steady"] | reads phases ["load", "steady"] and not ["load"
unlike | cell-record | phases | ["steady","load","saturation"] | reads phases ["steady", "load", "saturation"] and not ["load"
unlike | cell-record | phases | [] | reads phases [] and not ["load"
missing | cell-identity | namespace | "nvme 2n1" | no name of letters and digits
missing | cell-identity | namespace | "" | no name of letters and digits
missing | cell-identity | serial | null | no text as the member serial
another-drive | cell-identity | serial | "vol0c3" | names the drive "vol0c3"
another-drive | cell-identity | serial | "vol0a1f" | names the drive "vol0a1f"
stale | cell-identity | cycle | 2 | cell-identity reads cycle 2
stale | cell-identity | run | "another" | cell-identity reads run "another"
unlike | cell-identity | form | 2 | cell-identity reads form 2
unlike | cell-identity | bytes | 4096 | cell-identity reads bytes 4096
generator | cell-record | generator | null | states no generator
generator | cell-record | generator | 9660739 for 2660739 | that its members do not give
generator | cell-record | generator | 134217728 for 67108864 | that its members do not give"#;

#[test]
fn each_word_of_the_preflight_refuses_a_made_unit_by_its_serial_and_gives_no_line() {
    let joined = changed(
        SHAPE,
        "\"read_ahead\"",
        "\"write_join\":4096,\"read_ahead\"",
    );
    for row in PREFLIGHT.lines() {
        let [word, file, key, value, reason] = cells(row);
        let value = match (key, value.split_once(" for ")) {
            ("shape", Some((to, from))) => changed(SHAPE, from, to),
            ("generator", Some((to, from))) => changed(GENERATOR, from, to),
            ("gets_reported_from_draining", Some((to, from))) => changed(DRAINED, from, to),
            ("serving", Some((to, from))) => changed(SERVING, from, to),
            _ => value.to_owned(),
        };
        refused(word, FIRST, reason, |case| {
            for unit in &mut case.units {
                let held = match file {
                    "cell-record" => &mut unit.record,
                    "cell-identity" => &mut unit.identity,
                    _ => panic!("{file} is no file of a unit"),
                };
                set(held, key, &value);
            }
        });
    }
    let bound = changed(GENERATOR, "2660739", "2660740");
    let bound = changed(&bound, "249999", "250000");
    let none = changed(&changed(GENERATOR, "6305472", "0"), "249999", "0");
    for (reason, held) in [
        ("bound of 250000", bound),
        ("that its members do not give", none),
        (
            "that its members do not give",
            changed(&changed(GENERATOR, "2660739", "0"), "249999", "0"),
        ),
    ] {
        refused("generator", FIRST, reason, |case| {
            set(&mut case.units[0].record, "generator", &held);
        });
    }
    refused("missing", SECOND, "lacks the member seed", |case| {
        case.units[1].record.retain(|(key, _)| *key != "seed");
    });
    refused("missing", SECOND, "as the member shape_selected", |case| {
        set(&mut case.units[1].record, "shape_selected", "\"true\"");
    });
    for stated in ["\"made\"", "null"] {
        let reason = format!("reads exit 0 with the unsynced {stated}");
        refused("missing", SECOND, &reason, |case| {
            case.units[1].record.push(("unsynced", stated.to_owned()));
        });
    }
    let reason = "reads exit 1 with the cut \"clock\" with the limit \"passed\"";
    refused("missing", SECOND, reason, |case| {
        let record = &mut case.units[1].record;
        set(record, "exit", "1");
        set(record, "cut", "\"clock\"");
        set(record, "limit", "\"passed\"");
        record.retain(|(key, _)| *key != "teardown");
    });
    refused("missing", SECOND, "lacks the member teardown", |case| {
        case.units[1].record.retain(|(key, _)| *key != "teardown");
    });
    refused("unlike", FIRST, "cell-record reads phases", |case| {
        for unit in &mut case.units {
            short(unit);
            let four = "[\"load\",\"steady\",\"saturation\",\"restart\"]";
            set(&mut unit.record, "phases", four);
        }
    });
    let reason = "reads exit 1 with the judge \"late\" with the limit \"passed\"";
    refused("missing", SECOND, reason, |case| {
        set(&mut case.units[1].record, "exit", "1");
        set(&mut case.units[1].record, "judge", "\"late\"");
        set(&mut case.units[1].record, "limit", "\"passed\"");
        set(&mut case.units[1].record, "generator", "null");
    });
    refused("unlike", SECOND, "in shape", |case| {
        set(&mut case.units[1].record, "shape", "null");
    });
    refused("unlike", SECOND, "in shape", |case| {
        set(&mut case.units[1].record, "shape", &joined);
    });
    let fit = changed(
        SHAPE,
        "\"read_ahead\"",
        "\"best_fit\":true,\"hold_full\":true,\"read_ahead\"",
    );
    refused("unlike", SECOND, "in shape", |case| {
        set(&mut case.units[1].record, "shape", &fit);
    });
    refused("doubled", SECOND, "its namespace", |case| {
        set(&mut case.units[1].identity, "namespace", "\"nvme2n1\"");
    });
    refused("doubled", SECOND, "its owner processor", |case| {
        set(
            &mut case.units[1].record,
            "cpus",
            "{\"owner\":2,\"recovery\":3}",
        );
    });
    refused("unlike", FIRST, "cell-identity reads bytes", |case| {
        case.units.truncate(1);
        case.owners = "1";
        set(&mut case.units[0].identity, "bytes", "4096");
    });
}

const WRITTEN: &str = r#"cell-record reads run | made-run-1 | made-run-2
cell-record reads seed 6 and not 5 | "seed":6 | "seed":5
line 3 | "acked" | "hit"
mismatched | "hit" | "mismatched"
of the tape | "get",4, | "get",7,
phase load holds a row | "fill",2,1048576 | "fill",2,4096
phase steady holds a row | 7000284,"get",0,1048576 | 7000284,"get",0,4096
phase saturation holds a row of another size | 8500000,"get",2,1048576,"refused" | 8500000,"get",2,4096,"refused"
phase restart holds a row | 9950560,"get",0,1048576 | 9950560,"get",0,1
phase refill holds a row | 12401700,"fill",2,1048576 | 12401700,"fill",2,1
phase load holds a fill | "acked" | "refused"
phase load holds a fill | "acked" | "error"
phase load ends elsewhere | "end_us":5003570 | "end_us":5003571
phase steady ends elsewhere | "end_us":7667010 | "end_us":7667011
phase restart ends elsewhere | "end_us":11867000 | "end_us":11867001
phase refill ends elsewhere | "end_us":12403360 | "end_us":12403361"#;

#[test]
fn a_samples_file_that_no_whole_run_of_the_record_writes_is_refused_as_judge() {
    let whole = samples("ebs");
    let ended = ahead_of("refill", &whole);
    let refill = whole.strip_prefix(ended).expect("the refill's text");
    let late = refill.replace("12403360", "13400040");
    let short = changed(
        &whole,
        "[8900000,8900000,9100000,\"get\",7,4096,\"hit\"]\n",
        "",
    );
    let last = "[8900000,8900000,9100000,\"get\",1,1048576,\"hit\"]\n";
    let short = changed(&short, last, "");
    let short = changed(&short, "\"end_us\":9100000", "\"end_us\":8900000");
    let rows = WRITTEN.lines().map(|row| {
        let [reason, from, to] = cells(row);
        (reason, changed(&whole, from, to))
    });
    let one = "\"fill\",3,1048576,\"refused\"]\n";
    let again = "[12400960,12400960,12401760,\"fill\",3,1048576,\"acked\"]\n";
    let twice = changed(&whole, one, &format!("{one}{again}"));
    let made = [
        ("phase saturation ends elsewhere", short),
        ("phase refill holds two fills of one key", twice),
        (
            "for refill ended, at or behind its cutoff",
            format!("{ended}{late}"),
        ),
    ];
    for (reason, text) in rows.chain(made) {
        refused("judge", "vol-0b2", reason, |case| {
            case.units[1].named = "vol-0b2".to_owned();
            case.units[1].samples = text;
        });
    }
    refused("stale", SECOND, "monotonic clock", |case| {
        case.units[1].samples = shifted(&samples("ebs"), 1 << 60);
    });
}

fn generator(hits: &str, compared: &str, span: &str, share: &str) -> String {
    let text = changed(GENERATOR, "6303744", hits);
    let text = changed(&text, "6305472", compared);
    let text = changed(&text, "\"span_us\":1000000", &format!("\"span_us\":{span}"));
    changed(&text, "249999", share)
}

#[test]
fn a_row_starts_ahead_of_its_phase_s_cutoff_and_can_end_behind_it() {
    let whole = samples("ebs");
    let closed = "{\"phase\":\"saturation\",\"end_us\":9100000}";
    let later = closed.replace("9100000", "9100200");
    let slot = "[8900000,8900000,9100000,\"get\",7,";
    let freed = changed(&whole, slot, &slot.replace("9100000", "9099998"));
    let saturated = |start: u64| {
        let row = format!("[{start},{start},9100200,\"get\",7,4096,\"refused\"]\n");
        changed(&freed, closed, &format!("{row}{later}"))
    };
    let restarted = |start: u64| {
        let row = format!("[11866716,{start},12200300,");
        let late = changed(&whole, "[11866716,11866720,11867000,", &row);
        changed(&late, "\"end_us\":11867000", "\"end_us\":12200300")
    };
    let filled = |start: u64| {
        let missed = "[10866716,10866720,10867000,\"get\",9,";
        let late = changed(&whole, missed, &missed.replace("10867000", "12200040"));
        let row = format!("[10866716,{start},12200300,\"fill\",");
        let late = changed(&late, "[10866716,10867010,10867900,\"fill\",", &row);
        changed(&late, "\"end_us\":11867000", "\"end_us\":12200300")
    };
    let long = generator("6303744", "6305472", "1000200", "249949");
    for (phase, [ahead, at], held) in [
        (
            "saturation",
            [9_099_999, 9_100_000].map(saturated),
            long.as_str(),
        ),
        (
            "restart",
            [12_200_049, 12_200_050].map(restarted),
            GENERATOR,
        ),
        ("restart", [12_200_049, 12_200_050].map(filled), GENERATOR),
    ] {
        let mut case = Case::new();
        case.units[1].samples = ahead;
        set(&mut case.units[1].record, "generator", held);
        case.write();
        let (code, _, err, _) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{phase}");
        let reason = format!("phase {phase} holds a row that started, or for refill ended");
        refused("judge", SECOND, &reason, |case| {
            case.units[1].samples = at;
            set(&mut case.units[1].record, "generator", held);
        });
    }
}

#[test]
fn a_saturation_with_no_row_can_close_behind_its_cutoff_and_reads_idle() {
    let whole = samples("ebs");
    let (ahead, behind) = whole.split_once("[8100000,").expect("the first get");
    let (_, behind) = behind.split_once("{\"phase\"").expect("the end");
    let none = format!("{ahead}{{\"phase\"{behind}");
    for (end, span, word, reason) in [
        (
            "9100001",
            "1000001",
            "idle",
            "in phase saturation it ended 0",
        ),
        (
            "9099999",
            "999999",
            "judge",
            "phase saturation ends elsewhere",
        ),
    ] {
        refused(word, SECOND, reason, |case| {
            let end = format!("\"end_us\":{end}");
            case.units[1].samples = changed(&none, "\"end_us\":9100000", &end);
            let held = generator("0", "0", span, "0");
            set(&mut case.units[1].record, "generator", &held);
        });
    }
}

#[test]
fn a_refill_s_cap_counts_from_its_command_and_not_from_its_begin() {
    let mut case = Case::new();
    let slow = moved(&samples("ebs"), 12_400_040, 999_000);
    assert!(slow.contains("\"begin_us\":12400000,\"command_us\":13399040"));
    case.units[1].samples = slow;
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let mut case = Case::new();
    case.units[1].samples = samples("ebs").replace("12403360", "13400039");
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let row = "12400960,\"fill\",3,1048576,\"refused\"";
    let unfilled = |end: &str| {
        let late = changed(&samples("ebs"), row, &row.replace("12400960", end));
        changed(&late, "\"end_us\":12403360", &format!("\"end_us\":{end}"))
    };
    let mut case = Case::new();
    case.units[1].samples = unfilled("13400039");
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let reason = "phase refill holds a row that started, or for refill ended";
    refused("judge", SECOND, reason, |case| {
        case.units[1].samples = unfilled("13400040");
    });
    let known = workload("ebs");
    assert!(known.contains("\"saturation_s\": 1,"));
    let longer = changed(&known, "\"refill_cap_s\": 1", "\"refill_cap_s\": 2");
    let digest = |text: &str| sha256::hex(text.as_bytes());
    let mut case = Case::new();
    fs::write(case.scratch.0.join("workload.json"), &longer).expect("the workload");
    for unit in &mut case.units {
        let stated = format!("\"{}\"", digest(&longer));
        set(&mut unit.record, "workload_sha256", &stated);
        unit.samples = changed(&unit.samples, &digest(&known), &digest(&longer));
    }
    assert_eq!(case.units[1].samples.matches("12403717").count(), 2);
    case.units[1].samples = case.units[1].samples.replace("12403717", "13900000");
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
}

#[test]
fn a_compare_of_fewer_bytes_than_the_hits_is_taken_under_edges_alone() {
    let fewer = generator("6303744", "6303743", "1000000", "249931");
    let reason = "that its members do not give";
    for compare in [Some("\"whole\""), None, Some("\"edges\"")] {
        let mut case = Case::new();
        for unit in &mut case.units {
            set(&mut unit.record, "class", "\"characterization\"");
            set(&mut unit.record, "generator", &fewer);
            unit.record.retain(|(key, _)| *key != "compare");
            unit.record
                .extend(compare.map(|word| ("compare", word.to_owned())));
        }
        case.write();
        if compare == Some("\"edges\"") {
            let (code, _, err, record) = case.run();
            assert_eq!((code, err.as_str()), (Some(0), ""));
            assert_eq!(*at(&record, "compare"), Value::Text("edges".to_owned()));
        } else {
            held(&case, "generator", FIRST, reason);
        }
    }
}

#[test]
fn compared_bytes_beside_no_hit_pass_the_generator_s_check_under_edges_alone() {
    let whole = samples("ebs");
    let (ahead, behind) = whole.split_once("[8100000,").expect("the first get");
    let (rows, behind) = behind.split_once("{\"phase\"").expect("the end");
    let failed = rows.replace("\"hit\"", "\"error\"");
    let failed = format!("{ahead}[8100000,{failed}{{\"phase\"{behind}");
    let empty = format!("{ahead}{{\"phase\"{behind}");
    let (gives, ended) = ("that its members do not give", "it ended 0 of all");
    let read = "that the gets of its saturation cannot have read";
    for (compare, unhit, hits, compared, share, word, reason) in [
        (
            Some("\"edges\""),
            Some(&failed),
            "0",
            "128",
            "5",
            "idle",
            ended,
        ),
        (
            Some("\"edges\""),
            Some(&empty),
            "0",
            "128",
            "5",
            "generator",
            read,
        ),
        (
            Some("\"whole\""),
            Some(&failed),
            "0",
            "128",
            "5",
            "generator",
            gives,
        ),
        (None, Some(&failed), "0", "128", "5", "generator", gives),
        (
            Some("\"edges\""),
            None,
            "6303744",
            "0",
            "0",
            "generator",
            gives,
        ),
    ] {
        refused(word, SECOND, reason, |case| {
            for unit in &mut case.units {
                set(&mut unit.record, "class", "\"characterization\"");
                unit.record.retain(|(key, _)| *key != "compare");
                let stated = compare.map(|word| ("compare", word.to_owned()));
                unit.record.extend(stated);
            }
            if let Some(samples) = unhit {
                case.units[1].samples = samples.clone();
            }
            let held = generator(hits, compared, "1000000", share);
            set(&mut case.units[1].record, "generator", &held);
        });
    }
}

fn reworked(case: &mut Case, from: &str, to: &str) {
    let digest = |text: &str| sha256::hex(text.as_bytes());
    let known = workload(case.kind);
    let other = changed(&known, from, to);
    fs::write(case.scratch.0.join("workload.json"), &other).expect("the workload");
    for unit in &mut case.units {
        let stated = format!("\"{}\"", digest(&other));
        set(&mut unit.record, "workload_sha256", &stated);
        unit.samples = changed(&unit.samples, &digest(&known), &digest(&other));
    }
}

fn edged(case: &mut Case, held: &str) {
    for unit in &mut case.units {
        set(&mut unit.record, "class", "\"characterization\"");
        set(&mut unit.record, "compare", "\"edges\"");
    }
    set(&mut case.units[1].record, "generator", held);
}

fn read_at_most(last: u64, hit_bytes: &str, change: impl Fn(&mut Case)) {
    let most = |compared: u64| {
        let share = (compared >> 26).to_string();
        let held = generator(hit_bytes, &compared.to_string(), "1000000", &share);
        changed(&held, "\"pattern_us\":2660739", "\"pattern_us\":1")
    };
    let mut case = Case::new();
    change(&mut case);
    edged(&mut case, &most(last));
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""), "{last}");
    let reason = "that the gets of its saturation cannot have read";
    refused("generator", SECOND, reason, |case| {
        change(case);
        edged(case, &most(last + 1));
    });
}

#[test]
fn nine_hits_under_edges_compare_from_1152_bytes_to_the_6305472_of_their_records() {
    assert!(OPS.contains("pub(crate) const BLOCK: usize = 64;"));
    assert!(MERGE.contains("const EDGES_BYTES: u64 = 2 * super::ops::BLOCK as u64;"));
    let fewest = |compared| generator("6303744", compared, "1000000", "45");
    let mut case = Case::new();
    edged(&mut case, &fewest("1152"));
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!(
        (code, err.as_str()),
        (Some(0), ""),
        "nine hits of 128 bytes each"
    );
    let reason = "that the gets of its saturation cannot have read";
    refused("generator", SECOND, reason, |case| {
        edged(case, &fewest("1151"))
    });
    let (small, large) = (4096 + 64, 1_048_576 + 256);
    let records = 3 * small + 6 * large;
    assert_eq!(
        records, 6_305_472,
        "three hits of 4096 bytes and six of 1048576"
    );
    read_at_most(records, "6303744", |_| ());
}

#[test]
fn a_get_that_failed_is_credited_its_record_and_a_fill_that_failed_is_credited_nothing() {
    let (large, records) = (1_048_576 + 256, 6_305_472);
    read_at_most(records + large, "6303744", |case| {
        let refused = "8500357,\"get\",2,1048576,\"refused\"";
        let failed = refused.replace("refused", "error");
        case.units[1].samples = changed(&case.units[1].samples, refused, &failed);
    });
    read_at_most(records - large, "5255168", |case| {
        let hit = "[8900357,8900357,9100357,\"get\",1,1048576,\"hit\"]\n";
        let miss = "[8900357,8900357,9000357,\"get\",1,1048576,\"miss\"]\n";
        let fill = "[8900357,9000357,9100357,\"fill\",1,1048576,\"error\"]\n";
        let answered = format!("{miss}{fill}");
        case.units[1].samples = changed(&case.units[1].samples, hit, &answered);
    });
}

#[test]
fn a_record_that_the_workload_file_puts_past_1_gib_is_credited_1_gib() {
    assert!(INPUTS.contains("pub(crate) const MAX_RECORD: u64 = 1024 * 1024 * 1024;"));
    let (most, large) = (1 << 30, 1_048_576 + 256);
    let records: u64 = 3 * most + 6 * large;
    assert_eq!(
        records, 3_227_518_464,
        "three records at the bound and six of 1048832"
    );
    for metadata in ["1073741824", "9223372036854775809"] {
        read_at_most(records, "6303744", |case| {
            let stated = "\"metadata_bytes\": [64, 256]";
            reworked(
                case,
                stated,
                &format!("\"metadata_bytes\": [{metadata}, 256]"),
            );
        });
    }
}

#[test]
fn a_member_is_read_from_the_file_that_the_cell_writes_it_to() {
    let mut case = Case::new();
    let planted = [
        ("serial", "\"made\""),
        ("namespace", "\"made\""),
        ("bytes", "1.5"),
    ];
    case.units[0]
        .record
        .extend(planted.map(|(key, value)| (key, value.to_owned())));
    case.write();
    aged(&case.units[0].dir.join("cell-identity"));
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    numbers(&record, &[("bytes", 1 << 30)]);
    for path in [
        "owners.0.serial",
        "phases.0.owners.0.serial",
        "phases.2.owners.0.serial",
    ] {
        assert_eq!(*at(&record, path), Value::Text(FIRST.to_owned()), "{path}");
    }
    assert_eq!(*at(&record, "owners.0.namespace"), Value::Null);
    refused("unlike", SECOND, "in compare", |case| {
        case.units[1].record.retain(|(key, _)| *key != "compare");
        case.units[1]
            .identity
            .push(("compare", "\"whole\"".to_owned()));
    });
}

#[test]
fn a_span_that_passes_64_bits_in_bytes_is_refused_for_one_owner_and_for_two() {
    let known = workload("ebs");
    let wide = changed(&known, "\"volume_gib\": 1,", "\"volume_gib\": 17179869184,");
    let digest = |text: &str| sha256::hex(text.as_bytes());
    for (owners, named) in [("1", 1), ("2", 2)] {
        let mut case = Case::new();
        case.units.truncate(named);
        case.owners = owners;
        fs::write(case.scratch.0.join("workload.json"), &wide).expect("the workload");
        for unit in &mut case.units {
            let stated = format!("\"{}\"", digest(&wide));
            set(&mut unit.record, "workload_sha256", &stated);
            unit.samples = changed(&unit.samples, &digest(&known), &digest(&wide));
            set(&mut unit.identity, "bytes", "18446744073709551615");
        }
        case.write();
        held(&case, "unlike", FIRST, "span passes 2^64 bytes");
    }
}

#[test]
fn a_record_with_no_digest_of_its_samples_is_refused_ahead_of_every_samples_file() {
    for (stated, reason) in [
        ("null", "as the member samples_sha256"),
        ("7", "as the member samples_sha256"),
        ("\"4444\"", "as the member samples_sha256"),
        ("", "lacks the member samples_sha256"),
    ] {
        let mut case = Case::new();
        case.write();
        fs::remove_file(case.units[0].dir.join("cell-samples")).expect("the samples go");
        set(&mut case.units[1].record, "samples_sha256", stated);
        case.units[1].record.retain(|(_, value)| !value.is_empty());
        let record = object(&case.units[1].record);
        fs::write(case.units[1].dir.join("cell-record"), record).expect("the record");
        held(&case, "missing", SECOND, reason);
    }
}

#[test]
fn a_unit_that_lacks_a_member_that_every_record_states_is_refused_as_missing_by_that_member() {
    let elsewhere = [
        "clock",
        "compare",
        "pool_bytes",
        "concurrency",
        "fills_in_flight",
        "journal",
        "bodies",
        "phases",
        "shape_selected",
        "serving",
        "samples_sha256",
    ];
    let case = Case::new();
    let keys = |members: &Members| -> Vec<&'static str> {
        let keys = members.iter().map(|(key, _)| *key);
        keys.filter(|key| !elsewhere.contains(key)).collect()
    };
    let [record, identity] = [&case.units[1].record, &case.units[1].identity].map(keys);
    assert_eq!((record.len(), identity.len()), (24, 6));
    let files = [("cell-record", record), ("cell-identity", identity)];
    for (file, key) in files
        .iter()
        .flat_map(|(file, keys)| keys.iter().map(move |key| (*file, *key)))
    {
        let reason = format!("{file} lacks the member {key}\n");
        refused("missing", SECOND, &reason, |case| {
            let unit = &mut case.units[1];
            let held = match file {
                "cell-record" => &mut unit.record,
                _ => &mut unit.identity,
            };
            held.retain(|(name, _)| *name != key);
        });
    }
}

#[test]
fn a_saturation_closes_at_the_later_of_its_cutoff_and_its_last_row_and_is_the_generator_s() {
    let row = "[8900000,8900000,9100000,\"get\",";
    let ahead = changed(&samples("ebs"), &format!("{row}7,4096,\"hit\"]\n"), "");
    let ahead = changed(&ahead, &format!("{row}1,1048576,\"hit\"]\n"), "");
    let behind = samples("ebs").replace("9100000", "9200000");
    for (samples, held, share) in [
        (
            ahead,
            generator("5251072", "5252480", "1000000", "208250"),
            208_250,
        ),
        (
            behind,
            generator("6303744", "6305472", "1100000", "227272"),
            227_272,
        ),
    ] {
        let mut case = Case::new();
        case.units[0].samples = samples;
        set(&mut case.units[0].record, "generator", &held);
        case.write();
        let (code, _, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""));
        let shares = [
            ("owners.0.share_ppm", share),
            ("owners.1.share_ppm", 249_999),
        ];
        numbers(&record, &shares);
        let mut case = Case::new();
        set(&mut case.units[0].record, "generator", &held);
        case.write();
        self::held(&case, "generator", FIRST, "than its saturation");
    }
    refused("judge", FIRST, "phase saturation ends elsewhere", |case| {
        let late = generator("6303744", "6305472", "1000001", "249999");
        set(&mut case.units[0].record, "generator", &late);
        let end = "\"saturation\",\"end_us\":9100000";
        case.units[0].samples = changed(
            &case.units[0].samples,
            end,
            &end.replace("9100000", "9100001"),
        );
    });
}

#[test]
fn a_fills_in_flight_of_1_passes() {
    let mut case = Case::new();
    for unit in &mut case.units {
        set(&mut unit.record, "fills_in_flight", "1");
    }
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    numbers(&record, &[("fills_in_flight", 1)]);
}

#[test]
fn every_key_of_the_merge_s_compared_is_refused_where_one_unit_holds_another_value() {
    let (_, behind) = MERGE
        .split_once("const COMPARED: [&str; 21] = [")
        .expect("the keys");
    let (keys, _) = behind.split_once("];").expect("the end of the keys");
    let keys: Vec<&str> = keys.split('"').skip(1).step_by(2).collect();
    assert_eq!(keys.len(), 21, "{keys:?}");
    assert!(MERGE.contains("const BOUND_PPM: u64 = 250_000;"));
    let digest = format!("\"{}\"", sha256::hex(b"another"));
    let shape = SHAPE.replace("\"read_ops\":8", "\"read_ops\":16");
    let shared = [
        ("bounds", "{\"gets\":2,\"fills\":2}"),
        (
            "recovery_share",
            "{\"bytes\":4096,\"interval\":8,\"owners\":2}",
        ),
    ];
    let shared = shared.map(|(key, value)| (key, value.to_owned()));
    let mut case = Case::new();
    for unit in &mut case.units {
        unit.record.extend(rates(256_000));
        unit.record.extend(shared.clone());
    }
    case.write();
    let (code, _, err, _) = case.run();
    let alike = "premise: units of one pair of rates, of counts and of one recovery share";
    assert_eq!((code, err.as_str()), (Some(0), ""), "{alike}");
    let [(_, other), _] = rates(16_000);
    let sets = [false, true].into_iter();
    for (rated, key) in sets.flat_map(|rated| keys.iter().map(move |key| (rated, *key))) {
        let (word, value) = match key {
            "run" | "commit" => ("stale", "\"another\""),
            "executable_sha256" => ("stale", digest.as_str()),
            "cycle" => ("stale", "4"),
            "form" => ("unlike", "2"),
            "seed" => ("unlike", "5"),
            "kind" => ("unlike", "\"another\""),
            "class" => ("unlike", "\"noise\""),
            "volume_rates" => ("unlike", other.as_str()),
            "shape" => ("unlike", shape.as_str()),
            "clock" => ("unlike", "\"segment\""),
            "compare" => ("unlike", "\"edges\""),
            "pool_bytes" => ("unlike", "64"),
            "concurrency" => ("unlike", "1"),
            "fills_in_flight" => ("unlike", "3"),
            "journal" => ("unlike", "\"open\""),
            "bodies" => ("unlike", "{\"word\":\"fragments\"}"),
            "bounds" => ("unlike", "{\"gets\":4,\"fills\":2}"),
            "recovery_share" => ("unlike", "{\"bytes\":4096,\"interval\":9,\"owners\":2}"),
            _ => ("unlike", digest.as_str()),
        };
        refused(word, SECOND, key, |case| {
            for unit in &mut case.units {
                if key == "compare" {
                    set(&mut unit.record, "class", "\"characterization\"");
                }
                if rated {
                    unit.record.extend(rates(256_000));
                    unit.record.extend(shared.clone());
                }
            }
            let record = &mut case.units[1].record;
            match key {
                "volume_rates" if !rated => record.extend(rates(16_000)),
                "bounds" | "recovery_share" if !rated => record.push((key, value.to_owned())),
                _ => set(record, key, value),
            }
        });
    }
}

#[test]
fn units_differ_in_each_setting_of_their_fragments_but_the_number_of_the_checker_s_processor() {
    let turn = changed(FRAGMENTS, "\"turn_fragments\":32", "\"turn_fragments\":16");
    let inline = changed(FRAGMENTS, "\"checker_cpu\":7", "\"checker_cpu\":null");
    let another = changed(FRAGMENTS, "\"checker_cpu\":7", "\"checker_cpu\":9");
    let laid = |case: &mut Case, second: &str| {
        for (unit, bodies) in case.units.iter_mut().zip([FRAGMENTS, second]) {
            set(&mut unit.record, "class", "\"characterization\"");
            set(&mut unit.record, "compare", "\"edges\"");
            set(&mut unit.record, "bodies", bodies);
        }
    };
    let mut case = Case::new();
    laid(&mut case, &another);
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let checker = Value::Text("another than the owner's".to_owned());
    assert_eq!(*at(&record, "bodies.checker_cpu"), checker);
    for second in [&turn, &inline] {
        refused("unlike", SECOND, "in bodies", |case| laid(case, second));
    }
}

#[test]
fn units_of_an_open_journal_that_differ_in_its_opening_are_refused() {
    let opening = |blocks: u64| {
        format!(
            "{{\"pass_run_units\":32,\"pass_unit_ns\":61036,\"region_blocks\":{blocks},\
             \"share_bytes\":67108864,\"share_interval_us\":1000000}}"
        )
    };
    let opened = |case: &mut Case, second: u64| {
        for (unit, blocks) in case.units.iter_mut().zip([259, second]) {
            set(&mut unit.record, "journal", "\"open\"");
            unit.record.push(("journal_opening", opening(blocks)));
        }
    };
    let mut case = Case::new();
    opened(&mut case, 259);
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let key = "in journal_opening";
    refused("unlike", SECOND, key, |case| opened(case, 263));
}

#[test]
fn a_setting_of_bodies_bounds_or_the_recovery_share_of_another_form_is_refused_as_missing() {
    for (key, value, reason) in [
        ("bodies", "null", "no object as the member bodies"),
        (
            "bodies",
            "{\"word\":\"parts\"}",
            "no known word as the member word",
        ),
        (
            "bodies",
            "{\"word\":\"whole\",\"gap_ns\":0}",
            "no word whole alone or fragments",
        ),
        (
            "bodies",
            "{\"word\":\"fragments\",\"turn_fragments\":4.5}",
            "no object of whole numbers as the member bodies",
        ),
        (
            "bodies",
            "{\"word\":\"fragments\",\"edged\":[true,{\"at\":-1}]}",
            "no object of whole numbers as the member bodies",
        ),
        ("bounds", "null", "no object as the member bounds"),
        (
            "bounds",
            "{\"gets\":0,\"fills\":2}",
            "no pair of counts above 0",
        ),
        (
            "bounds",
            "{\"gets\":-2,\"fills\":2}",
            "no whole number as the member gets",
        ),
        (
            "recovery_share",
            "null",
            "no object as the member recovery_share",
        ),
        (
            "recovery_share",
            "{\"bytes\":4096,\"interval\":8}",
            "lacks the member owners",
        ),
    ] {
        refused("missing", FIRST, reason, |case| {
            for unit in &mut case.units {
                unit.record.retain(|(name, _)| *name != key);
                unit.record.push((key, value.to_owned()));
            }
        });
    }
}

fn rates(operations: u32) -> [(&'static str, String); 2] {
    let rates = format!("{{\"operations\":{operations},\"bytes_per_s\":4194304000}}");
    let scope = "\"the attach alone\"".to_owned();
    [("volume_rates", rates), ("shape_scope", scope)]
}

#[test]
fn a_volume_rates_of_another_form_than_two_rates_above_0_is_refused_as_missing() {
    for (stated, reason) in [
        ("null", "holds no object as the member volume_rates"),
        (
            "[256000,4194304000]",
            "holds no object as the member volume_rates",
        ),
        (
            "{\"operations\":256000}",
            "volume_rates lacks the member bytes_per_s",
        ),
        (
            "{\"operations\":0,\"bytes_per_s\":4194304000}",
            "holds no pair of rates above 0 as the member volume_rates",
        ),
        (
            "{\"operations\":256000,\"bytes_per_s\":4194304000,\"iops\":1}",
            "holds no pair of rates above 0 as the member volume_rates",
        ),
    ] {
        refused("missing", SECOND, reason, |case| {
            let unit = &mut case.units[1];
            unit.record.push(("volume_rates", stated.to_owned()));
        });
    }
}

#[test]
fn a_member_that_no_unit_states_reads_unstated_and_one_that_one_unit_lacks_is_unlike() {
    let keys = ["compare", "phases", "clock", "fills_in_flight", "journal"];
    let mut case = Case::new();
    for unit in &mut case.units {
        unit.record
            .retain(|(key, _)| !keys.contains(key) && *key != "bodies");
    }
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    for key in keys.map(|key| if key == "phases" { "run_phases" } else { key }) {
        let unstated = Value::Text("unstated".to_owned());
        assert_eq!(*at(&record, key), unstated, "{key}");
    }
    assert_eq!(*at(&record, "owners.0.clock"), Value::Null);
    for key in keys {
        for lacks in [0, 1] {
            refused("unlike", SECOND, &format!("in {key}"), |case| {
                case.units[lacks].record.retain(|(name, _)| *name != key);
            });
        }
    }
    for key in ["concurrency", "bodies"] {
        refused("unlike", SECOND, &format!("in {key}"), |case| {
            case.units[1].record.retain(|(name, _)| *name != key);
        });
    }
    let mut case = Case::new();
    case.units[1]
        .record
        .retain(|(name, _)| *name != "pool_bytes");
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
}

fn ahead_of<'a>(phase: &str, samples: &'a str) -> &'a str {
    let opening = format!("{{\"phase\":\"{phase}\",\"begin_us\"");
    samples.split_once(&opening).expect("the phase").0
}

fn short(unit: &mut Unit) {
    unit.samples = ahead_of("restart", &unit.samples).to_owned();
    let three = "[\"load\",\"steady\",\"saturation\"]";
    set(&mut unit.record, "phases", three);
    set(&mut unit.record, "class", "\"characterization\"");
    set(&mut unit.record, "measures", "0");
    set(&mut unit.record, "verdict", "\"none\"");
    let drained = changed(DRAINED, LATER, "");
    set(&mut unit.record, "gets_reported_from_draining", &drained);
}

fn lines_of_whole_runs() -> String {
    let mut case = Case::new();
    case.write();
    let (code, lines, _, _) = case.run();
    assert_eq!((code, lines.lines().count()), (Some(0), 20));
    lines
}

#[test]
fn runs_that_ended_behind_their_saturation_give_the_figures_of_whole_ones_and_no_later_phase() {
    let mut case = Case::new();
    case.units.iter_mut().for_each(short);
    case.write();
    let (code, out, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert_eq!(out, lines_of_whole_runs());
    let text = |text: &str| Value::Text(text.to_owned());
    let phases = ["load", "steady", "saturation"].map(text);
    assert_eq!(*at(&record, "run_phases"), Value::Array(phases.into()));
    let extent = [
        ("extent.begin_us", 4_999_000),
        ("extent.end_us", 9_100_000 + 357),
    ];
    numbers(&record, &extent);
    let none = "rows count for no measure";
    let notes = [
        format!("phase load: 0 refused and 0 error {none}"),
        format!("phase steady: 1 refused and 0 error {none}"),
        format!("phase saturation: 1 refused and 0 error {none}"),
    ];
    let notes = notes.map(Value::Text);
    assert_eq!(*at(&record, "owners.1.notes"), Value::Array(notes.into()));
    assert_eq!(*at(&record, "owners.1.measures"), Value::Array(Vec::new()));
}

#[test]
fn a_short_run_of_the_compare_edges_gives_its_figures_and_its_notes_count_a_failed_row() {
    let mut case = Case::new();
    for unit in &mut case.units {
        short(unit);
        set(&mut unit.record, "compare", "\"edges\"");
        let fewer = generator("6303744", "6303743", "1000000", "249931");
        set(&mut unit.record, "generator", &fewer);
    }
    let refused = "7666950,\"get\",9,1048576,\"refused\"";
    let failed = refused.replace("refused", "error");
    case.units[0].samples = changed(&case.units[0].samples, refused, &failed);
    case.write();
    let (code, lines, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert_eq!(lines, lines_of_whole_runs());
    let note = "phase steady: 0 refused and 1 error rows count for no measure";
    let note = Value::Text(note.to_owned());
    assert_eq!(*at(&record, "owners.0.notes.1"), note);
}

#[test]
fn a_record_of_three_phases_that_no_short_run_writes_is_refused_as_missing() {
    let runs = "no list that its class runs as the member phases";
    for (key, value, reason) in [
        ("verdict", "null", "as the member verdict"),
        (
            "verdict",
            "\"some\"",
            "reads verdict \"some\" and not \"none\"",
        ),
        ("gets_reported_from_draining", "{}", "lacks the member load"),
        ("class", "\"baseline\"", runs),
        ("class", "\"noise\"", runs),
        ("class", "\"candidate\"", runs),
    ] {
        refused("missing", SECOND, reason, |case| {
            case.units.iter_mut().for_each(short);
            set(&mut case.units[1].record, key, value);
        });
    }
    let none = changed(DRAINED, LATER, "");
    for phase in ["load", "steady", "saturation"] {
        let hit = |hit| format!("\"{phase}\":{{\"hit\":{hit}");
        let drained = changed(&none, &hit(0), &hit(1));
        let reason = format!("draining {phase} reads hit 1 and not 0");
        refused("missing", SECOND, &reason, |case| {
            case.units.iter_mut().for_each(short);
            set(
                &mut case.units[1].record,
                "gets_reported_from_draining",
                &drained,
            );
        });
    }
    let hit = changed(DRAINED, "\"restart\":{\"hit\":0", "\"restart\":{\"hit\":1");
    let one = changed(DRAINED, ",\"refill\":{\"hit\":0,\"other\":0}", "");
    let reason = "no count of the phases that ran alone as the member gets_reported_from_draining";
    for later in [hit, one] {
        refused("missing", SECOND, reason, |case| {
            case.units.iter_mut().for_each(short);
            set(
                &mut case.units[1].record,
                "gets_reported_from_draining",
                &later,
            );
        });
    }
    refused(
        "missing",
        FIRST,
        "no judged line as the member measures",
        |case| {
            for unit in &mut case.units {
                short(unit);
                unit.record.retain(|(key, _)| *key != "phases");
            }
        },
    );
}

#[test]
fn a_run_of_three_phases_is_held_to_its_record_its_tape_and_the_other_units() {
    refused("unlike", SECOND, "vol0a1 in phases", |case| {
        short(&mut case.units[1]);
    });
    let [own, other] =
        [workload("ebs"), "other".to_owned()].map(|text| sha256::hex(text.as_bytes()));
    for (reason, from, to) in [
        ("1 of the gets of phase steady", "\"hit\"", "\"mismatched\""),
        ("of the tape", "\"get\",4,", "\"get\",7,"),
        ("of another size", "\"get\",4,", "\"get\",5,"),
        ("phase load holds a fill", "\"acked\"", "\"refused\""),
        (
            "phase saturation ends",
            "\"end_us\":9100357",
            "\"end_us\":9100358",
        ),
        (
            "another workload file's digest",
            own.as_str(),
            other.as_str(),
        ),
        ("another kind", "\"kind\":\"ebs\"", "\"kind\":\"hdd\""),
    ] {
        refused("judge", SECOND, reason, |case| {
            case.units.iter_mut().for_each(short);
            case.units[1].samples = changed(&case.units[1].samples, from, to);
        });
    }
    let five = shifted(&samples("ebs"), 357);
    let mismatched = changed(&five, "\"hit\"", "\"mismatched\"");
    for longer in [ahead_of("refill", &five), &five, &mismatched] {
        let reason = "it holds other phases than its record";
        refused("judge", SECOND, reason, |case| {
            case.units.iter_mut().for_each(short);
            case.units[1].samples = longer.to_owned();
        });
    }
    refused(
        "stale",
        SECOND,
        "above this boot's monotonic clock",
        |case| {
            case.units.iter_mut().for_each(short);
            case.units[1].samples = shifted(&case.units[1].samples, 1 << 60);
        },
    );
    refused("judge", SECOND, "lacks the phase saturation", |case| {
        case.units.iter_mut().for_each(short);
        case.units[1].samples = ahead_of("saturation", &case.units[1].samples).to_owned();
    });
    refused("judge", SECOND, "lacks the phase restart", |case| {
        case.units[1].samples = ahead_of("restart", &case.units[1].samples).to_owned();
    });
}

#[test]
fn a_shape_of_as_many_read_ops_as_the_workload_s_requests_in_flight_passes() {
    let mut case = Case::new();
    let shape = changed(SHAPE, "\"read_ops\":8", "\"read_ops\":2");
    for unit in &mut case.units {
        set(&mut unit.record, "shape", &shape);
    }
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
}

#[test]
fn a_volume_id_reads_alike_with_and_without_its_hyphen_for_a_volume_kind_alone() {
    refused("doubled", FIRST, "its serial", |case| {
        case.units[1].named = FIRST.to_owned();
        set(&mut case.units[1].identity, "serial", "\"vol-0a1\"");
    });
    let mut case = Case::of("hdd");
    case.units[1].named = FIRST.to_owned();
    set(&mut case.units[1].identity, "serial", "\"vol-0a1\"");
    case.write();
    held(&case, "doubled", FIRST, "its serial");
    let mut case = Case::of("nvme");
    case.units[1].named = "vol-0b2".to_owned();
    case.write();
    held(
        &case,
        "another-drive",
        "vol-0b2",
        "names the drive \"vol0b2\"",
    );
    for (kind, longest) in [
        ("ebs", "vol-0123456789abcdef0"),
        ("nvme", "S0123456789ABCDEF012"),
    ] {
        let mut case = Case::of(kind);
        case.units[1].named = longest.to_owned();
        set(
            &mut case.units[1].identity,
            "serial",
            &format!("\"{longest}\""),
        );
        case.write();
        let (code, _, err, _) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{longest}");
    }
    let mut case = Case::of("nvme");
    case.units[1].named = "vol-0a1".to_owned();
    set(&mut case.units[1].identity, "serial", "\"vol-0a1\"");
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    for (path, serial) in [("owners.0.serial", FIRST), ("owners.1.serial", "vol-0a1")] {
        assert_eq!(*at(&record, path), Value::Text(serial.to_owned()));
    }
}

#[test]
fn a_record_of_the_kind_ebs_without_its_serving_clock_is_refused_and_one_of_nvme_or_hdd_is_not() {
    let still = "cell-record states no serving, so its owner served under a clock that stood still";
    refused("serving", SECOND, still, |case| {
        case.units[1].record.retain(|(key, _)| *key != "serving");
    });
    refused("serving", FIRST, still, |case| {
        set(&mut case.units[0].record, "serving", "null");
    });
    refused("serving", SECOND, still, |case| {
        case.units.iter_mut().for_each(short);
        case.units[1].record.retain(|(key, _)| *key != "serving");
    });
    let ebs = lines_of_whole_runs();
    for (kind, ended) in [
        ("nvme", false),
        ("nvme", true),
        ("hdd", false),
        ("hdd", true),
    ] {
        let mut case = Case::of(kind);
        if ended {
            case.units.iter_mut().for_each(short);
        }
        for unit in &case.units {
            assert!(unit.record.iter().all(|(key, _)| *key != "serving"));
        }
        case.write();
        let (code, lines, err, _) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{kind}");
        assert_eq!(lines, ebs.replace("\"ebs.", &format!("\"{kind}.")));
    }
}

#[test]
fn each_word_that_the_cell_writes_for_compare_and_journal_passes() {
    let (_, compares) = OPS
        .split_once("const RULE: &'static str = \"whole or edges\";")
        .expect("the compare's rule");
    let (_, compares) = compares
        .split_once("fn word(self) -> &'static str {\n        match self {")
        .expect("the words of compare");
    let (compares, _) = compares.split_once("\n        }").expect("their end");
    let (_, journals) = MERGE
        .split_once("fn journaled(")
        .expect("the words of journal");
    let (journals, _) = journals.split_once(".contains").expect("their end");
    let (_, written) = JOURNAL.split_once("impl Word {").expect("the word");
    let (_, written) = written
        .split_once("pub(crate) fn word(self) -> &'static str {\n        match self {")
        .expect("the words of journal that the cell writes");
    let (written, _) = written.split_once("\n        }").expect("their end");
    let words = |text: &str| -> Vec<String> {
        let words = text.split('"').skip(1).step_by(2);
        words.map(|word| format!("\"{word}\"")).collect()
    };
    let (compares, journals) = (words(compares), words(journals));
    assert_eq!((compares.len(), journals.len()), (2, 2));
    let written = words(written);
    assert_eq!(written.len(), 2);
    for word in &written {
        assert!(journals.contains(word), "{word}");
    }
    for (key, word) in compares
        .iter()
        .map(|word| ("compare", word))
        .chain(journals.iter().map(|word| ("journal", word)))
    {
        let mut case = Case::new();
        for unit in &mut case.units {
            set(&mut unit.record, "class", "\"characterization\"");
            set(&mut unit.record, key, word);
        }
        case.write();
        let (code, _, err, _) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{key} {word}");
    }
}

fn nested(text: &str) -> Vec<String> {
    let (mut within, mut paths) = (Vec::new(), Vec::new());
    let mut pieces = text.split('"').skip(1);
    while let (Some(word), Some(behind)) = (pieces.next(), pieces.next()) {
        if let Some(value) = behind.trim_start().strip_prefix(':') {
            let path: Vec<&str> = within.iter().chain([&word]).copied().collect();
            paths.push(path.join("."));
            within.extend(value.trim_start().starts_with('{').then_some(word));
        }
        within.truncate(within.len().saturating_sub(behind.matches('}').count()));
    }
    paths
}

#[test]
fn the_made_serving_states_the_members_that_the_cell_writes() {
    let (_, behind) = BOUNDED.split_once("Some(json!({").expect("the member");
    let (written, _) = behind.split_once("}))").expect("its end");
    let made = nested(SERVING);
    assert_eq!(made, nested(written));
    for member in ["reports.given_up", "answer_us", "start_gap_us_max"] {
        assert!(made.iter().any(|path| path == member), "{member}: {made:?}");
    }
    let written = written.split('"').skip(1).step_by(2);
    let made = SERVING.split('"').skip(1).step_by(2);
    assert_eq!(made.collect::<Vec<_>>(), written.collect::<Vec<_>>());
}

fn booted() -> u64 {
    let stat = fs::read_to_string("/proc/stat").expect("the kernel's counts");
    let booted = stat.lines().find_map(|line| line.strip_prefix("btime "));
    booted.and_then(|at| at.parse().ok()).expect("a boot time")
}

fn aged(path: &Path) {
    dated(path, booted() - 1);
}

fn monotonic_us() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid, writable `timespec` that outlives the call.
    let failed = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    assert_eq!(failed, 0, "{}", io::Error::last_os_error());
    let whole = u64::try_from(now.tv_sec).expect("a reading at or above 0");
    whole * 1_000_000 + u64::try_from(now.tv_nsec).expect("a part of a second") / 1_000
}

#[test]
fn a_last_stamp_at_the_host_s_clock_passes_and_one_an_hour_above_it_is_stale() {
    let last = 12_403_360 + 357;
    let now = monotonic_us();
    let by = now.checked_sub(last);
    let by = by.expect("the host has been up longer than the made run");
    let hour = 3_600_000_000;
    let mut case = Case::new();
    for unit in &mut case.units {
        unit.samples = moved(&unit.samples, 4_999_000, by);
    }
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    numbers(&record, &[("phases.2.end_us", 9_100_000 + by)]);
    let reason = format!(
        "cell-samples ends at {}, above this boot's monotonic clock at ",
        12_403_360 + by + hour
    );
    refused("stale", FIRST, &reason, |case| {
        for unit in &mut case.units {
            unit.samples = moved(&unit.samples, 4_999_000, by + hour);
        }
    });
}

fn dated(path: &Path, at: u64) {
    let file = File::open(path).expect("the file opens");
    let at = UNIX_EPOCH + Duration::from_secs(at);
    file.set_modified(at).expect("the time is set");
}

#[test]
fn a_file_that_is_absent_a_link_or_doubled_or_a_record_of_another_boot_is_refused() {
    let mut case = Case::new();
    case.write();
    for name in ["cell-samples", "cell-identity", "cell-record"] {
        let (path, moved) = (case.units[1].dir.join(name), case.scratch.0.join(name));
        fs::rename(&path, &moved).expect("the file moves");
        held(&case, "missing", SECOND, name);
        symlink(&moved, &path).expect("the link is made");
        held(&case, "missing", SECOND, name);
        fs::remove_file(&path).expect("the link goes");
        fs::rename(&moved, &path).expect("the file returns");
    }
    let copied = case.units[1].dir.join("cell-samples");
    fs::write(copied, samples("ebs")).expect("another owner's samples");
    held(&case, "judge", SECOND, "cell-record reads samples_sha256");
    let mut case = Case::new();
    case.write();
    let link = case.scratch.0.join("link");
    symlink(&case.units[0].dir, &link).expect("the link is made");
    case.units[1].dir = link;
    held(&case, "doubled", SECOND, "its directory");
    let mut case = Case::new();
    case.write();
    aged(&case.units[1].dir.join("cell-record"));
    let reason = format!(
        "modified at {}, ahead of this boot at {}",
        booted() - 1,
        booted()
    );
    held(&case, "stale", SECOND, &reason);
}

#[test]
fn a_file_of_a_unit_that_is_no_regular_file_of_one_object_is_refused_by_its_own_reason() {
    let mut case = Case::new();
    case.write();
    let record = case.units[1].dir.join("cell-record");
    let whole = fs::read(&record).expect("the record");
    let mut long = whole.clone();
    long.resize((1 << 20) + 1, b' ');
    let limit = "it is no regular file of at most 1048576 bytes";
    for (text, reason) in [
        (b"[]\n".to_vec(), "cell-record holds no JSON object"),
        (b"{".to_vec(), "cell-record: "),
        (long, limit),
    ] {
        fs::write(&record, text).expect("another record");
        held(&case, "missing", SECOND, reason);
    }
    fs::remove_file(&record).expect("the record goes");
    fs::create_dir(&record).expect("a directory in its place");
    held(&case, "missing", SECOND, limit);
    fs::remove_dir(&record).expect("the directory goes");
    let made = Command::new("mkfifo").arg(&record).status();
    assert!(made.expect("mkfifo starts").success());
    held(&case, "missing", SECOND, limit);
    fs::remove_file(&record).expect("the FIFO goes");
    fs::write(&record, whole).expect("the record returns");
    let samples = case.units[1].dir.join("cell-samples");
    let sparse = File::options().write(true).open(samples);
    sparse
        .and_then(|file| file.set_len((1 << 33) + 1))
        .expect("a sparse file");
    held(&case, "missing", SECOND, "at most 8589934592 bytes");
    fs::remove_dir_all(&case.units[1].dir).expect("the unit's directory goes");
    held(&case, "missing", SECOND, "No such file or directory");
}

#[test]
fn a_namespace_that_an_earlier_boot_claimed_is_null_and_doubles_no_drive() {
    let mut case = Case::new();
    set(&mut case.units[1].identity, "namespace", "\"nvme2n1\"");
    case.write();
    aged(&case.units[1].dir.join("cell-identity"));
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let first = Value::Text("nvme2n1".to_owned());
    assert_eq!(*at(&record, "owners.0.namespace"), first);
    assert_eq!(*at(&record, "owners.1.namespace"), Value::Null);
    aged(&case.units[0].dir.join("cell-identity"));
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    for path in ["owners.0.namespace", "owners.1.namespace"] {
        assert_eq!(*at(&record, path), Value::Null, "{path}");
    }
    for unit in &case.units {
        dated(&unit.dir.join("cell-record"), booted());
        dated(&unit.dir.join("cell-identity"), booted());
    }
    held(&case, "doubled", SECOND, "its namespace");
}

#[test]
fn a_count_of_units_other_than_the_owners_is_refused_as_missing() {
    for (owners, named) in [("1", 2), ("3", 2), ("0", 0)] {
        let mut case = Case::new();
        case.units.truncate(named);
        case.write();
        case.owners = owners;
        let (code, out, err, record) = case.run();
        let named = format!("the call names {named} units and {owners} owners");
        let said = format!("measure-host: missing no unit: {named}\n");
        let got = (code, out.as_str(), err.as_str());
        assert_eq!(got, (Some(1), "", said.as_str()));
        assert_eq!(*at(&record, "refusal.serial"), Value::Null);
        assert_eq!(*at(&record, "refusal.reason"), Value::Text(named));
    }
}

#[test]
fn a_window_of_nine_tenths_passes_and_one_microsecond_less_reads_apart() {
    let mut case = Case::new();
    case.units[1].samples = shifted(&samples("ebs"), 357);
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let window = [
        ("phases.0.begin_us", 5_000_357),
        ("phases.0.end_us", 5_003_570),
    ];
    numbers(&record, &window);
    for by in [358, 3_571] {
        let reason = "in phase load it began last at";
        refused("apart", "vol-0b2", reason, |case| {
            case.units[1].named = "vol-0b2".to_owned();
            case.units[1].samples = shifted(&samples("ebs"), by);
        });
    }
    for (reason, from) in [
        (
            "in phase steady it began last at 6300000 and vol0b2 ended first at 7667010",
            6_000_000,
        ),
        (
            "in phase saturation it began last at 8400000 and vol0b2 ended first at 9100000",
            8_100_000,
        ),
    ] {
        refused("apart", FIRST, reason, |case| {
            case.units[0].samples = moved(&case.units[0].samples, from, 300_000);
            case.units[1].samples = samples("ebs");
        });
    }
}

#[test]
fn a_generator_s_share_under_the_bound_passes_and_one_at_it_does_not() {
    let mut case = Case::new();
    case.extra = vec!["--generator-ppm", "250000"];
    case.write();
    let (code, _, err, _) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    case.extra = vec!["--generator-ppm", "1000000"];
    let (code, _, _, record) = case.run();
    assert_eq!(code, Some(0));
    numbers(&record, &[("bound_ppm", 1_000_000)]);
    for (bound, stated) in [("249999", 249_999), ("1", 1)] {
        case.extra = vec!["--generator-ppm", bound];
        let reason = format!("at or above the bound of {bound}");
        held(&case, "generator", FIRST, &reason);
        numbers(&case.run().3, &[("bound_ppm", stated)]);
    }
}

#[test]
fn an_owner_that_ends_no_byte_of_a_phase_reads_idle() {
    let none = generator("0", "0", "1000000", "0");
    for (phase, begin, held) in [
        ("steady", 6_000_357, GENERATOR),
        ("saturation", 8_100_357, none.as_str()),
    ] {
        refused("idle", "vol-0b2", &format!("in phase {phase}"), |case| {
            case.units[1].named = "vol-0b2".to_owned();
            set(&mut case.units[1].record, "generator", held);
            let opened = format!("{{\"phase\":\"{phase}\",\"begin_us\":{begin}}}");
            let samples = case.units[1].samples.split_once(&opened);
            let (ahead, behind) = samples.expect("the phase opens");
            let (rows, rest) = behind.split_once('{').expect("the phase closes");
            let rows = rows.replace("\"hit\"", "\"refused\"");
            let rows = rows.replace("\"acked\"", "\"refused\"");
            case.units[1].samples = format!("{ahead}{opened}{rows}{{{rest}");
        });
    }
}

#[test]
fn an_owner_under_one_tenth_of_an_even_share_reads_idle_and_one_above_it_is_summed() {
    let opened = "{\"phase\":\"saturation\",\"begin_us\":8100357}";
    for (kept, bytes, share, idle) in [
        ("\"get\",1,1048576,", "1048576", "41574", false),
        ("\"get\",7,4096,", "4096", "162", true),
    ] {
        let mut case = Case::new();
        let samples = case.units[1].samples.split_once(opened);
        let (ahead, behind) = samples.expect("the phase opens");
        let (rows, rest) = behind.split_once('{').expect("the phase closes");
        let rows = rows.replace("\"hit\"", "\"refused\"");
        let one = changed(
            &rows,
            &format!("{kept}\"refused\""),
            &format!("{kept}\"hit\""),
        );
        case.units[1].samples = format!("{ahead}{opened}{one}{{{rest}");
        let stated = generator(bytes, bytes, "1000000", share);
        set(&mut case.units[1].record, "generator", &stated);
        case.write();
        if idle {
            let reason = "in phase saturation it ended 4096 of all 6307840 bytes";
            held(&case, "idle", SECOND, reason);
        } else {
            let (code, _, err, record) = case.run();
            assert_eq!((code, err.as_str()), (Some(0), ""));
            numbers(&record, &[("phases.2.owners.1.bytes", 1 << 20)]);
        }
    }
}

#[test]
fn a_get_is_due_up_to_the_least_of_the_owners_last_intended_sends_and_delivered_by_its_end_there() {
    let sent = "[7333333,7333337,7333617,\"get\",4,";
    let ending = |end: u64| {
        let late = format!("[7333333,7666000,{end},\"get\",4,");
        changed(&samples("ebs"), sent, &late)
    };
    for (samples, by, delivered, ppm, why) in [
        (
            samples("ebs"),
            0,
            10,
            833_333,
            "twelve due: the last of each owner at 7666666, one refused and one answered behind it",
        ),
        (
            samples("ebs"),
            1,
            9,
            900_000,
            "ten due: one owner's first is ahead of the window and the other's last behind 7666666",
        ),
        (
            ending(7_666_309),
            357,
            9,
            900_000,
            "a get that ended at 7666666 itself",
        ),
        (
            ending(7_666_310),
            357,
            8,
            800_000,
            "a get that ended one microsecond behind 7666666",
        ),
    ] {
        let mut case = Case::new();
        case.units[1].samples = shifted(&samples, by);
        case.write();
        let (code, _, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{why}");
        numbers(
            &record,
            &[
                ("phases.1.begin_us", 6_000_000 + by),
                ("phases.1.end_us", 7_666_950),
                ("delivered.requests", delivered),
                ("delivered.ppm", ppm),
            ],
        );
    }
}

#[test]
fn a_due_get_that_failed_or_was_refused_in_the_offered_time_is_not_delivered() {
    let hit = "7000284,\"get\",0,1048576,\"hit\"";
    let premise = "ten due from 6000001 to 7666666, five of each owner; of the first owner's five \
                   the get sent at 7000000 ended at 7000284 with no answer and the last ended \
                   refused behind 7666666, and the second owner's five each ended a hit or a miss";
    for outcome in ["error", "refused"] {
        let unanswered = format!("7000284,\"get\",0,1048576,\"{outcome}\"");
        let mut case = Case::new();
        case.units[0].samples = changed(&case.units[0].samples, hit, &unanswered);
        case.units[1].samples = shifted(&samples("ebs"), 1);
        case.write();
        let (code, _, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{outcome}");
        let delivered = [
            at(&record, "delivered.requests"),
            at(&record, "delivered.ppm"),
        ];
        let worked = [&Value::Integer(3 + 5), &Value::Integer(800_000)];
        assert_eq!(delivered, worked, "{outcome}: {premise}");
    }
}

#[test]
fn an_owner_s_last_intended_send_is_the_greatest_of_its_gets_where_an_earlier_get_is_its_last_row()
{
    let in_order = "[7333333,7333337,7333617,\"get\",4,4096,\"hit\"]\n\
                    [7666666,7666670,7666950,\"get\",9,1048576,\"refused\"]\n\
                    {\"phase\":\"steady\",\"end_us\":7666950}";
    let crossed = "[7666666,7666670,7666950,\"get\",9,1048576,\"refused\"]\n\
                   [7333333,7333337,7666951,\"get\",4,4096,\"hit\"]\n\
                   {\"phase\":\"steady\",\"end_us\":7666951}";
    let premise = "the first owner's get sent at 7333333 ends at 7666951, one microsecond behind \
                   the get it sent last, at 7666666, and is the last row of its steady. Load was \
                   offered to 7666666, so ten were due from 6000001, five of each owner; the \
                   first owner's get sent at 7333333 ended behind 7666666 and its last ended \
                   refused, and the second owner's five each ended a hit or a miss by then";
    let mut case = Case::new();
    case.units[0].samples = changed(&case.units[0].samples, in_order, crossed);
    case.units[1].samples = shifted(&samples("ebs"), 1);
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let delivered = [
        at(&record, "delivered.requests"),
        at(&record, "delivered.ppm"),
    ];
    let worked = [&Value::Integer(3 + 5), &Value::Integer(800_000)];
    assert_eq!(delivered, worked, "{premise}");
}

fn offered(begins: [u64; 2], lag: impl Fn(usize, u64) -> u64) -> Case {
    let mut case = Case::new();
    case.units.iter_mut().for_each(short);
    let rate = "\"requests_per_second\": 3";
    reworked(&mut case, rate, "\"requests_per_second\": 50");
    let text = fs::read(case.scratch.0.join("workload.json")).expect("the workload");
    let workload = Workload::read(&text).expect("a workload");
    let tape = Tape::of(&workload, 6).expect("a seed of the workload");
    let bytes = tape.bytes();
    for (at, unit) in case.units.iter_mut().enumerate() {
        let later = moved(&unit.samples, 8_000_000, 3_000_000);
        let (ahead, behind) = later.split_once("{\"phase\":\"steady\"").expect("steady");
        let (_, behind) = behind
            .split_once("{\"phase\":\"saturation\"")
            .expect("saturation");
        let (begin, mut end, mut rows) = (begins[at], 0, String::new());
        for (i, (offset, key)) in (0..100).zip(tape.open()) {
            let intended = begin + offset;
            let ended = intended + lag(at, i);
            let started = ended - lag(at, i).min(280);
            let (size, missed) = (bytes(key), key >= 8);
            let outcome = if missed { "miss" } else { "hit" };
            let get =
                format!("[{intended},{started},{ended},\"get\",{key},{size},\"{outcome}\"]\n");
            let filled = ended + 10 * u64::from(missed);
            let fill = format!("[{intended},{ended},{filled},\"fill\",{key},{size},\"acked\"]\n");
            rows += &get;
            rows += if missed { &fill } else { "" };
            end = end.max(filled);
        }
        unit.samples = format!(
            "{ahead}{{\"phase\":\"steady\",\"begin_us\":{begin}}}\n{rows}\
             {{\"phase\":\"steady\",\"end_us\":{end}}}\n{{\"phase\":\"saturation\"{behind}"
        );
    }
    case
}

#[test]
fn the_delivered_share_falls_where_both_owners_answer_behind_the_offered_rate() {
    let begins = [6_000_000, 6_000_357];
    let read = |case: &mut Case| {
        case.write();
        let (code, out, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""));
        (out, record)
    };
    let line = |ppm: u64| {
        format!(
            "HOST {{\"target\": \"ebs.steady-delivered-ppm\", \"value\": {ppm}, \"low\": null, \
             \"high\": null}}\n"
        )
    };
    let due = 99 + 99;
    let premise = "each owner sends 100 gets 20000 microseconds apart, the first from 6000000 and the \
                   second from 6000357, so both were offered load from 6000357 to 7980000: 99 of \
                   each were due, the first's from its second on and the second's up to its last \
                   but one";
    let timely: &dyn Fn(usize, u64) -> u64 = &|_, _| 284;
    let late: &dyn Fn(usize, u64) -> u64 = &|_, _| 200_000;
    let closed: &dyn Fn(usize, u64) -> u64 = &|at, i| [284, 0][usize::from((at, i) == (0, 99))];
    for (lag, delivered, ppm, why) in [
        (
            timely,
            due - 1,
            994_949,
            "on time: the first owner's last get alone ended behind 7980000",
        ),
        (
            late,
            89 + 89,
            898_989,
            "a tenth of two seconds late: each get due behind 7780000 ended behind 7980000",
        ),
        (
            closed,
            due,
            1_000_000,
            "on time, and the first owner's last get ended in the microsecond of its send",
        ),
    ] {
        let (out, record) = read(&mut offered(begins, lag));
        numbers(
            &record,
            &[("delivered.requests", delivered), ("delivered.ppm", ppm)],
        );
        assert!(out.ends_with(&line(ppm)), "{why}: {out}");
        assert_eq!(delivered * 1_000_000 / due, ppm, "{premise}; {why}");
    }
    let none = |_, _| 2_100_000;
    let (out, record) = read(&mut offered(begins, none));
    let premise = "each get ended 2100000 microseconds behind its send, and so behind 7980000";
    numbers(&record, &[("delivered.requests", 0), ("delivered.ppm", 0)]);
    assert!(out.ends_with(&line(0)), "{premise}: {out}");
    let apart = "the first owner's later gets end while the second, which begins behind the first's \
                 last intended send at 7980000, is offered its own: the windows of steady overlap \
                 and no get was due while both were offered load";
    let behind = |at: usize, i: u64| match (at, i) {
        (0, 50..) => 2_000_000 + (i - 49) * 39_800 - i * 20_000,
        _ => 284,
    };
    let (out, record) = read(&mut offered([6_000_000, 8_000_000], behind));
    numbers(
        &record,
        &[("phases.1.begin_us", 8_000_000), ("delivered.requests", 0)],
    );
    assert_eq!(*at(&record, "delivered.ppm"), Value::Null, "{apart}");
    assert_eq!(out.lines().count(), 19, "{apart}: {out}");
    assert!(!out.contains("steady-delivered-ppm"), "{apart}: {out}");
}

#[test]
fn a_failed_write_exits_3_a_closed_output_exits_0_and_an_entry_at_the_record_exits_2_unchanged() {
    let mut case = Case::new();
    case.write();
    let at = |name: &str| case.scratch.0.join(name);
    let unwritten = |why: &str| format!("measure-host: the lines are not written whole: {why}\n");
    let full = File::options().write(true).open("/dev/full");
    let full = Stdio::from(full.expect("/dev/full opens"));
    let pipe = unread(io::pipe().expect("a pipe"), "measure-host", UNREAD_WITHIN);
    let [written, ..] = [
        (
            "host-record",
            full,
            unwritten("No space left on device (os error 28)"),
        ),
        (
            "unread",
            Stdio::from(pipe),
            unwritten("Broken pipe (os error 32)"),
        ),
        ("closed", Stdio::null(), String::new()),
    ]
    .map(|(name, sink, said)| {
        let status = if said.is_empty() { 0 } else { 3 };
        let mut tool = started(&case.words(&at(name)));
        tool.stdout(sink).stderr(Stdio::piped());
        if status == 0 {
            // SAFETY: the closure calls `close` and reads `errno`, both async-signal-safe after fork.
            unsafe {
                tool.pre_exec(|| match libc::close(1) {
                    0 => Ok(()),
                    _ => Err(io::Error::last_os_error()),
                });
            }
        }
        let tool = tool.process_group(0).spawn().expect("the tool starts");
        let output = bounded_started(tool, WITHIN);
        let err = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!((output.status.code(), err), (Some(status), said), "{name}");
        let written = fs::read(at(name)).expect("the record stands");
        numbers(&parse(&written).expect("whole"), &[("exit", 0)]);
        written
    });
    let record = at("host-record");
    let (code, out, _) = ended(started(&case.words(&record)));
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert_eq!(fs::read(&record).expect("the record stands"), written);
    let (link, absent) = (at("linked-record"), at("no-record"));
    symlink(&absent, &link).expect("the link is made");
    let (code, out, _) = ended(started(&case.words(&link)));
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert_eq!(fs::read_link(&link).expect("the link stands"), absent);
    assert!(absent.symlink_metadata().is_err());
    case.owners = "3";
    let refused = case.scratch.0.join("refused-record");
    for (path, code) in [(&refused, 1), (&record, 2)] {
        let mut untold = started(&case.words(path));
        let sink = File::options().write(true).open("/dev/full");
        untold.stderr(sink.expect("/dev/full opens"));
        let untold = untold.stdout(Stdio::piped()).process_group(0).spawn();
        let output = bounded_started(untold.expect("the tool starts"), WITHIN);
        assert_eq!(
            (output.status.code(), output.stdout),
            (Some(code), Vec::new())
        );
    }
    case.owners = "2";
    let told = parse(&fs::read(&refused).expect("the record of the refusal"));
    let missing = Value::Text("missing".to_owned());
    assert_eq!(*self::at(&told.expect("whole"), "refusal.word"), missing);
    let absent = case.scratch.0.join("absent/host-record");
    let (code, out, err) = ended(started(&case.words(&absent)));
    assert_eq!((code, out.as_str()), (Some(3), ""), "{err}");
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("the record is not written"), "{err}");
    let entry = absent.symlink_metadata().expect_err("no record is left");
    assert_eq!(entry.kind(), std::io::ErrorKind::NotFound, "{entry}");
}

const FAULTS: &str = r#"--unit | made | --unit takes DIR=SERIAL, with a SERIAL of 1 to 20 printable ASCII characters with no space and no =, or a volume ID
--unit | =vol0a1 | --unit takes DIR=SERIAL
--unit | made= | --unit takes DIR=SERIAL
--unit | made=volé0a1 | --unit takes DIR=SERIAL
--unit | made=123456789012345678901 | --unit takes DIR=SERIAL
--unit | made=vol 0a1 | --unit takes DIR=SERIAL
--owners | 02 | --owners takes a whole number
--cycle | +3 | --cycle takes a whole number
--run | made run | --run takes 1 to 64
--run | --pilot | "--run" takes a value
--run | 01234567890123456789012345678901234567890123456789012345678901234 | --run takes 1 to 64
--commit | 0123456 | --commit takes 40
--commit | 0123456789ABCDEF0123456789abcdef01234567 | --commit takes 40
--executable | made | --executable takes a lowercase SHA-256
--workload | /absent | /absent
--owners | without it | --owners is missing
--run | without it | --run is missing
--cycle | without it | --cycle is missing
--workload | without it | --workload is missing
--commit | without it | --commit is missing
--executable | without it | --executable is missing
--record | without it | --record is missing
--generator-ppm | more 0 | --generator-ppm takes 1 to 1000000
--generator-ppm | more 1000001 | --generator-ppm takes 1 to 1000000
--burst-s | more 4 | --burst-s takes 5 to 86400
--burst-bytes | more 0 | --burst-bytes takes 1 or more
--owners | more 2 | "--owners" repeats
--made | more 2 | unknown argument "--made""#;

#[test]
fn a_faulty_call_exits_2_by_its_reason_and_writes_no_record() {
    let mut case = Case::new();
    case.units[0].dir = case.scratch.0.join("a=b");
    case.write();
    assert_eq!(case.run().0, Some(0));
    let record = case.scratch.0.join("host-record");
    let words = case.words(&record);
    let after = |flag: &str| {
        let at = words.iter().position(|word| word == flag);
        at.expect("the call holds the flag") + 1
    };
    let mut faults = vec![(
        vec!["measure-host".into()],
        "the first word is not judge, share, start or run",
    )];
    for row in FAULTS.lines() {
        let [flag, value, reason] = cells(row);
        let mut faulty = words.clone();
        match value.split_once(' ') {
            Some(("more", value)) => faulty.extend([flag.into(), value.into()]),
            Some(("without", _)) => drop(faulty.drain(after(flag) - 1..=after(flag))),
            _ => faulty[after(flag)] = value.into(),
        }
        faults.push((faulty, reason));
    }
    for (faulty, reason) in faults {
        let (code, out, err) = ended(started(&faulty));
        let first = err.lines().next().unwrap_or_default();
        assert!(first.contains(reason), "{reason}: {err}");
        assert_eq!((code, out.as_str()), (Some(2), ""), "{reason}");
        assert!(record.symlink_metadata().is_err(), "{reason}");
    }
    let mut longest = words.clone();
    longest[after("--run")] = "a".repeat(64).into();
    let (code, out, err) = ended(started(&longest));
    assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
    let stale = "measure-host: stale vol0a1: cell-record reads run \"made-run-1\" and not ";
    assert!(err.starts_with(stale), "{err}");
}

fn io(asked: u32, held: u32) -> String {
    format!(
        "{{\"table_depth\":24,\"queue\":{{\"pairs_requested\":{asked},\"pairs\":{held},\
         \"entries\":256,\"commands\":1024}}}}"
    )
}

#[test]
fn a_record_with_a_member_of_a_later_build_is_refused_as_missing_where_it_lacks_one_of_that_build()
{
    let (io, cpus) = (("io", "queue"), ("cpus", "node"));
    let rows = [
        ("compare", io),
        ("clock", io),
        ("journal", io),
        ("phases", io),
        ("shape_selected", io),
        ("pool_bytes", io),
        ("concurrency", io),
        ("fills_in_flight", cpus),
    ];
    for (key, _) in rows {
        assert!(RECORD.contains(&format!("record[\"{key}\"] = ")), "{key}");
    }
    assert!(RECORD.contains("\"node\": provenance.cpus.node(),"));
    assert!(DEVICE.contains("io[\"queue\"] = serde_json::Value::Null;"));
    let later = |case: &mut Case, marks: &[&str], node: &str| {
        let record = &mut case.units[1].record;
        if marks.contains(&"io") {
            record.push(("io", "{\"table_depth\":24,\"queue\":null}".to_owned()));
        }
        if marks.contains(&"cpus") {
            let placed = format!("{{\"owner\":5,\"recovery\":3,\"node\":{node}}}");
            set(record, "cpus", &placed);
        }
    };
    let taken = |premise: &str, change: &dyn Fn(&mut Case)| {
        let mut case = Case::new();
        change(&mut case);
        case.write();
        let (code, _, err, _) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{premise}");
    };
    let whole = "a record of the later build that holds each member";
    taken(whole, &|case| later(case, &["io", "cpus"], "0"));
    for (key, (mark, _)) in rows {
        let reason = format!("cell-record lacks the member {key}\n");
        for (marks, node) in [
            (&[mark][..], "0"),
            (&["io", "cpus"], "0"),
            (&[mark], "null"),
        ] {
            refused("missing", SECOND, &reason, |case| {
                later(case, marks, node);
                case.units[1].record.retain(|(name, _)| *name != key);
            });
        }
    }
    refused("missing", SECOND, "no object as the member io\n", |case| {
        case.units[1].record.push(("io", "null".to_owned()));
    });
    let reason = "no whole number as the member concurrency\n";
    refused("missing", SECOND, reason, |case| {
        later(case, &["io"], "0");
        set(&mut case.units[1].record, "concurrency", "null");
    });
    let earlier = "a record whose io holds no queue and whose cpus hold no node lacks pool_bytes";
    taken(earlier, &|case| {
        let record = &mut case.units[1].record;
        record.push(("io", "{\"table_depth\":24}".to_owned()));
        record.retain(|(name, _)| *name != "pool_bytes");
    });
    let granted = |case: &mut Case| {
        for unit in &mut case.units {
            unit.record.push(("io", self::io(2, 2)));
            unit.record.retain(|(name, _)| *name != "fills_in_flight");
        }
    };
    let between = "two units of a build that wrote a granted queue, pool_bytes and concurrency, \
                   and neither node nor fills_in_flight";
    taken(between, &granted);
    for (key, _) in rows.iter().filter(|(_, mark)| *mark == io) {
        let reason = format!("cell-record lacks the member {key}\n");
        refused("missing", SECOND, &reason, |case| {
            granted(case);
            case.units[1].record.retain(|(name, _)| name != key);
        });
    }
}

#[test]
fn the_made_queue_stands_where_the_cell_writes_it_and_states_its_members() {
    let (_, behind) = DEVICE
        .split_once("io[\"queue\"] = serde_json::json!({")
        .expect("the member");
    let (written, _) = behind.split_once("});").expect("its end");
    let written = written.split('"').skip(1).step_by(2);
    let made = io(2, 2);
    let (_, made) = made.split_once("\"queue\":").expect("the made member");
    let made = made.split('"').skip(1).step_by(2);
    assert_eq!(made.collect::<Vec<_>>(), written.collect::<Vec<_>>());
    assert!(RECORD.contains("\"io\": provenance.io,"));
}

#[test]
fn an_owner_s_queue_pairs_are_carried_and_another_count_than_was_asked_is_refused() {
    let mut case = Case::new();
    case.units[1].record.push(("io", io(2, 2)));
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let counts = ["pairs_requested", "pairs"].map(|name| (name.to_owned(), Value::Integer(2)));
    assert_eq!(*at(&record, "owners.1.queue"), Value::Object(counts.into()));
    assert_eq!(*at(&record, "owners.0.queue"), Value::Null);
    for (asked, held) in [(2, 1), (1, 2)] {
        let why =
            format!("cell-record io queue states {held} queue pairs where {asked} were asked");
        refused("queue", SECOND, &why, |case| {
            case.units[1].record.push(("io", io(asked, held)));
        });
    }
    for (own, why) in [
        ("7", "no object as the member io"),
        ("{\"queue\":7}", "no object as the member queue"),
        (
            "{\"queue\":{\"pairs\":2}}",
            "lacks the member pairs_requested",
        ),
    ] {
        refused("missing", SECOND, why, |case| {
            case.units[1].record.push(("io", own.to_owned()));
        });
    }
}

#[test]
fn an_owner_whose_io_states_no_queue_has_none_though_one_stands_at_the_record_s_top() {
    for own in [None, Some("{}"), Some("{\"queue\":null}")] {
        let mut case = Case::new();
        let top = "{\"pairs_requested\":2,\"pairs\":1}".to_owned();
        case.units[1].record.push(("queue", top));
        let own = own.map(|io| ("io", io.to_owned()));
        case.units[1].record.extend(own.clone());
        case.write();
        let (code, _, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{own:?}");
        assert_eq!(*at(&record, "owners.1.queue"), Value::Null, "{own:?}");
    }
}

#[test]
fn a_load_of_thirty_seconds_states_its_rate_behind_the_burst_s_seconds_or_bytes() {
    for (extra, begin_us, bytes_per_s) in [
        (vec![], 25_000_000, 818),
        (vec!["--burst-bytes", "12590000"], 5_003_560, 273),
        (vec!["--burst-bytes", "11542528"], 5_003_560, 273),
    ] {
        let mut case = Case::new();
        for unit in &mut case.units {
            unit.samples = moved(&samples("ebs"), 5_003_570, 30_000_000);
        }
        case.extra = extra;
        case.write();
        let (code, _, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""));
        numbers(
            &record,
            &[
                ("phases.0.end_us", 35_003_570),
                ("phases.0.settled.begin_us", begin_us),
                ("phases.0.settled.owners.0.bytes", 4_096),
                ("phases.0.settled.owners.1.bytes", 4_096),
                ("phases.0.settled.bytes", 8_192),
                ("phases.0.settled.bytes_per_s", bytes_per_s),
            ],
        );
        assert_eq!(
            *at(&record, "phases.0.settled.owners.0.serial"),
            Value::Text(FIRST.to_owned())
        );
        assert_eq!(*at(&record, "phases.1.settled"), Value::Null);
    }
}

#[test]
fn a_saturation_settles_behind_the_burst_s_seconds_at_the_bytes_of_its_hits_alone() {
    let known = workload("ebs");
    let long = changed(&known, "\"saturation_s\": 1,", "\"saturation_s\": 11,");
    let digest = |text: &str| sha256::hex(text.as_bytes());
    let mut case = Case::new();
    case.extra = vec!["--burst-s", "5"];
    fs::write(case.scratch.0.join("workload.json"), &long).expect("the workload");
    for (unit, by) in case.units.iter_mut().zip([0, 357]) {
        short(unit);
        let stated = format!("\"{}\"", digest(&long));
        set(&mut unit.record, "workload_sha256", &stated);
        let generator = generator("5255168", "6305472", "11000000", "22727");
        set(&mut unit.record, "generator", &generator);
        let row = |[start, end]: [u64; 2], rest: &str| {
            let [intended, start, end] = [start.min(15_000_000), start, end].map(|at| at + by);
            format!("[{intended},{start},{end},{rest}]\n")
        };
        let early = [8_900_000, 9_100_000];
        let hits = ["\"get\",7,4096,\"hit\"", "\"get\",1,1048576,\"hit\""];
        let early = hits.map(|rest| row(early, rest)).concat();
        let late = [
            row([15_000_000, 15_200_000], hits[0]),
            row([15_000_000, 15_100_000], "\"get\",1,1048576,\"miss\""),
            row([15_100_000, 15_200_000], "\"fill\",1,1048576,\"acked\""),
        ];
        let samples = changed(&unit.samples, &digest(&known), &digest(&long));
        let samples = changed(&samples, &early, &late.concat());
        let end = |at: u64| format!("{{\"phase\":\"saturation\",\"end_us\":{}}}", at + by);
        unit.samples = changed(&samples, &end(9_100_000), &end(19_100_000));
    }
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    numbers(
        &record,
        &[
            ("phases.2.end_us", 19_100_000),
            ("phases.2.settled.begin_us", 13_100_357),
            ("phases.2.settled.owners.0.bytes", 4_096),
            ("phases.2.settled.owners.1.bytes", 4_096),
            ("phases.2.settled.bytes", 8_192),
            ("phases.2.settled.bytes_per_s", 1_365),
        ],
    );
}

fn counts(phase: usize, change: impl FnOnce(&mut Case)) -> [u64; 3] {
    let mut case = Case::new();
    change(&mut case);
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    ["all", "refused", "failed"].map(|name| {
        let path = format!("phases.{phase}.requests.{name}");
        match at(&record, &path) {
            Value::Integer(count) => *count,
            other => panic!("{path} is {other:?}"),
        }
    })
}

#[test]
fn a_miss_counts_once_at_the_end_of_its_fill_at_either_edge_of_a_window() {
    assert_eq!(counts(1, |_| ()), [10, 1, 0]);
    let closing = counts(1, |case| {
        let samples = &case.units[0].samples;
        let samples = changed(samples, "7666950,\"get\",9", "7667340,\"get\",9");
        case.units[0].samples = changed(&samples, "\"end_us\":7666950", "\"end_us\":7667340");
    });
    assert_eq!(
        closing,
        [10, 1, 0],
        "a miss inside the window whose fill ends behind it"
    );
    for (outcome, own) in [("refused", [11, 2, 0]), ("error", [11, 1, 1])] {
        let opening = counts(1, |case| {
            let hit = "[6000000,6000004,6000284,\"get\",4,4096,\"hit\"]\n";
            let miss = hit.replace("hit", "miss");
            let fill = format!("[6000000,6000294,6000500,\"fill\",4,4096,\"{outcome}\"]\n");
            let samples = changed(&case.units[0].samples, hit, &format!("{miss}{fill}"));
            case.units[0].samples = samples;
        });
        let why = "a fill inside the window whose miss ended ahead of it";
        assert_eq!(opening, own, "{why}: {outcome}");
    }
}

#[test]
fn a_miss_of_the_saturation_counts_with_its_fill_and_an_unanswered_one_in_none() {
    let missed = |at: usize, answered: [u64; 2], own: [u64; 3], why: &str| {
        let found = counts(2, |case| {
            let unit = &mut case.units[at];
            let by = [0, 357][at];
            let [start, end] = [8_900_000 + by, 9_100_000 + by];
            let hit = format!("[{start},{start},{end},\"get\",1,1048576,\"hit\"]\n");
            let [missed, filled] = answered;
            let miss = format!("[{start},{start},{missed},\"get\",1,1048576,\"miss\"]\n");
            let fill = format!("[{start},{missed},{filled},\"fill\",1,1048576,\"acked\"]\n");
            let rows = if filled > missed { miss + &fill } else { miss };
            unit.samples = changed(&unit.samples, &hit, &rows);
            let hits = "\"hit_bytes\":6303744";
            let generator = changed(GENERATOR, hits, "\"hit_bytes\":5255168");
            set(&mut unit.record, "generator", &generator);
        });
        assert_eq!(found, own, "{why}");
    };
    assert_eq!(counts(2, |_| ()), [18, 2, 0]);
    let miss = 9_000_357;
    missed(
        1,
        [miss, 9_100_000],
        [19, 2, 0],
        "a fill at the window's end",
    );
    missed(
        1,
        [miss, 9_100_001],
        [18, 2, 0],
        "a fill one microsecond behind it",
    );
    missed(
        0,
        [9_100_000; 2],
        [17, 2, 0],
        "a miss at the cutoff with no fill",
    );
}

#[test]
fn an_owner_s_drive_is_its_identity_s_and_a_queue_of_the_identity_is_none() {
    let mut case = Case::new();
    let own = [
        ("serial", "\"another\""),
        ("namespace", "\"nvme9n9\""),
        ("bytes", "7"),
    ];
    let own = own.map(|(name, value)| (name, value.to_owned()));
    case.units[0].record.extend(own);
    case.units[1]
        .identity
        .push(("io", "{\"queue\":{\"pairs\":-3}}".to_owned()));
    case.write();
    let (code, _, err, record) = case.run();
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let text = |text: &str| Value::Text(text.to_owned());
    for path in ["owners.0.serial", "phases.0.owners.0.serial"] {
        assert_eq!(*at(&record, path), text(FIRST), "{path}");
    }
    assert_eq!(*at(&record, "owners.0.namespace"), text("nvme2n1"));
    numbers(&record, &[("bytes", 1 << 30)]);
    assert_eq!(*at(&record, "owners.1.queue"), Value::Null);
}

#[test]
fn the_extent_is_the_first_begin_and_the_last_end_in_either_order_of_the_units() {
    let mut case = Case::new();
    case.write();
    for first in [FIRST, SECOND] {
        let (code, _, err, record) = case.run();
        assert_eq!((code, err.as_str()), (Some(0), ""));
        let named = Value::Text(first.to_owned());
        assert_eq!(*at(&record, "owners.0.serial"), named);
        let extent = [
            ("extent.begin_us", 4_999_000),
            ("extent.end_us", 12_403_360 + 357),
        ];
        numbers(&record, &extent);
        case.units.reverse();
    }
}

/// The test shifts the output record into its assigned slot so each `judge` run can use the same sample timestamps.
fn begun_later(record: &str, by: u64) -> String {
    let later = |record: String, key: &str| {
        let mut parts = record.split(key);
        let mut text = parts.next().expect("the record's head").to_owned();
        for part in parts {
            let end = part.find(|one: char| !one.is_ascii_digit());
            let (instant, rest) = part.split_at(end.expect("a member's end"));
            let instant = instant.parse::<u64>().expect("an instant");
            text += &format!("{key}{}{rest}", instant + by);
        }
        text
    };
    let begun = later(record.to_owned(), "\"begin_us\": ");
    later(begun, "\"end_us\": ")
}

#[test]
fn share_reads_ten_records_that_judge_wrote_of_a_shape_that_states_best_fit_and_hold_full() {
    let stated = changed(
        SHAPE,
        "\"sha256\"",
        "\"best_fit\":true,\"hold_full\":true,\"sha256\"",
    );
    let long = moved(&samples("ebs"), 5_003_570, 30_000_000);
    let start = |slot: u64| 1_000_000 + slot * 200_000_000;
    let slots = |pair: u64| match pair % 2 {
        0 => (2 * pair, 2 * pair + 1),
        _ => (2 * pair + 1, 2 * pair),
    };
    let judged = (0..10).map(|pair| {
        let mut case = Case::of("ebs");
        case.units.truncate(1);
        case.owners = "1";
        case.extra = vec!["--burst-bytes", "2097150"];
        let unit = &mut case.units[0];
        set(&mut unit.record, "shape", &stated);
        set(&mut unit.record, "shape_selected", "true");
        unit.samples.clone_from(&long);
        case.write();
        let path = case.scratch.0.join("host-record");
        let (code, _, err) = ended(started(&case.words(&path)));
        assert_eq!((code, err.as_str()), (Some(0), ""));
        let record = fs::read_to_string(path).expect("the judge's record");
        begun_later(&record, start(slots(pair).1) + 55_001_000)
    });
    let judged: Vec<String> = judged.collect();
    let first = parse(judged[0].as_bytes()).expect("the record is one JSON value");
    numbers(
        &first,
        &[
            ("phases.0.settled.begin_us", 261_001_900),
            ("phases.0.settled.bytes", 4_202_496),
            ("phases.0.settled.bytes_per_s", 140_070),
        ],
    );
    for placed in ["shape.best_fit", "shape.hold_full"] {
        assert_eq!(*at(&first, placed), Value::Bool(true), "{placed}");
    }
    let Value::Text(boot) = at(&first, "boot_id") else {
        panic!("the record states no boot");
    };
    let instance = match at(&first, "instance_type") {
        Value::Text(instance) => instance,
        _ => "unstated",
    };
    let machine = |word: &str| {
        format!(
            "\"form\": 1, \"word\": \"{word}\", \"instance_type\": \"{instance}\", \
             \"boot_id\": \"{boot}\", \"drives\": [{{\"serial\": \"{FIRST}\", \"nsid\": 1, \
             \"processor_queues\": [[8, 9], [9, 10]], \"write_cache\": \"write through\", \
             \"span_bytes\": 1073741824}}], \"refusal\": null, \"exit\": 0"
        )
    };
    let series = Scratch::within(scratch_root(), "measure-host-shared");
    let file = |name: &str, text: &str| {
        fs::write(series.0.join(name), text).expect("a file of the series");
        let digest = sha256::hex(text.as_bytes());
        format!("{{\"file\": \"{name}\", \"sha256\": \"{digest}\"}}")
    };
    let ran = workload("ebs");
    let sizes = changed(
        &ran,
        "\"requests_per_second\": 3,",
        "\"requests_per_second\": 4,",
    );
    let split = sha256::hex(sizes.as_bytes());
    let split = format!("\"split\": {{\"workload_sha256\": \"{split}\"}}");
    let rung = format!(
        "\"road\": \"spdk\", \"serial\": \"{FIRST}\", \"depth\": 32, \"queues\": 2, \
         \"shortest_queue_ms\": 30000, \"read\": null, \"write\": {{\"ran_ms\": 30000}}, \"parts\": [{{}}], \
         \"payload_bytes_per_s\": 419430"
    );
    let sweep = format!(
        "{{{}, {split}, \"condition\": {{\"name\": \"fresh\"}}, \"climbs\": [{{\"load\": \
         \"sequential-write\", \"size\": \"workload\", \"bound\": \"drive\", \"ceiling\": \
         {{\"payload_bytes_per_s\": 419430}}, \"held_rung\": 0, \"least_in_flight\": 2, \
         \"rungs\": [{{{rung}, \"load_ahead_s\": 5}}]}}]}}",
        machine("sweep")
    );
    let side = |slot: u64, record: String, more: &str| {
        let made = start(slot);
        let state = format!(
            "{{{}, \"condition\": {{\"name\": \"fresh\"}}, \"conditioned_us\": {made}}}",
            machine("condition")
        );
        let state = file(&format!("state-{slot}"), &state);
        format!(
            "{{\"record\": {record}, \"condition\": {state}, \"conditioned_us\": {made}, \
             \"released_us\": {}, \"first_us\": {}{more}}}",
            made + 60_000_000,
            made + 60_000_900
        )
    };
    let busy = ", \"busy\": [\"FILL-BUSY {\\\"phase\\\":\\\"load\\\",\\\"busy_ns\\\":36000000000,\
                \\\"made_ns\\\":0,\\\"span_us\\\":40000000}\"]";
    let pairs = judged.iter().zip(0..).map(|(cache, pair)| {
        let (raw_slot, cache_slot) = slots(pair);
        let raw = format!(
            "{{{}, \"condition\": {{\"name\": \"as-found\"}}, {split}, \"fio_start_us\": {}, \
             \"length\": {{\"bytes\": 6299648}}, \"settled\": {{\"burst_s\": null, \
             \"burst_bytes\": 2097150, \"begin_us\": 25000000, \"payload_bytes_per_s\": 419430, \
             \"bytes_per_s\": 419430}}, \"rungs\": [{{{rung}, \"nsid\": 1, \"load\": \
             \"sequential-write\", \"pacing\": null, \"requests_per_s\": 1, \
             \"bytes_per_s\": 419430}}]}}",
            machine("point"),
            start(raw_slot) + 60_000_900
        );
        let raw = side(raw_slot, file(&format!("raw-{pair}"), &raw), "");
        let cache = side(cache_slot, file(&format!("cache-{pair}"), cache), busy);
        let first = if pair % 2 == 0 { "raw" } else { "cache" };
        format!("{{\"first\": \"{first}\", \"raw\": {raw}, \"cache\": {cache}}}")
    });
    let pairs = pairs.collect::<Vec<_>>().join(", ");
    let text = format!(
        "{{\"form\": 1, \"metric\": \"fill\", \"load\": \"saturation\", \"burst_s\": 5, \
         \"condition\": \"fresh\", \"build\": {{\"commit\": \"{COMMIT}\", \
         \"executable_sha256\": \"{}\"}}, \"workload\": {}, \"sizes\": {}, \"ceiling\": \
         {{\"sweeps\": [{}], \"point\": null}}, \"pairs_set\": 10, \"pairs\": [{pairs}]}}",
        sha256::hex(b"executable"),
        file("workload", &ran),
        file("sizes", &sizes),
        file("sweep-0", &sweep)
    );
    fs::write(series.0.join("series"), text).expect("the series");
    let record = series.0.join("share-record");
    let words = ["measure-host", "share", "--series"].map(OsString::from);
    let named = [
        series.0.join("series").into(),
        "--record".into(),
        record.clone().into(),
    ];
    let words: Vec<OsString> = words.into_iter().chain(named).collect();
    let (code, out, err) = ended(started(&words));
    assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
    let record = fs::read(record).expect("the share's record");
    let record = parse(&record).expect("the record is one JSON value");
    let text = |text: &str| Value::Text(text.to_owned());
    let shape = "(best_fit true, buffer_bytes 16384, hold_full true, metadata_commands 1, \
                 read_ahead 0, read_commands 4, read_ops 8, table_depth 8)";
    for (path, value) in [
        ("series.0.shape", text(shape)),
        ("rows.0.row", text("fill.saturation.rate")),
        ("rows.0.builds.0.pairs", Value::Integer(10)),
        (
            "rows.0.builds.0.ratio",
            Value::Decimal("0.333953".to_owned()),
        ),
        // The raw rate of 419,430 can stand for just under 419,432: the writer rounds the one size's rate down and
        // then the sum.
        (
            "rows.0.builds.0.bound",
            Value::Decimal("0.333951".to_owned()),
        ),
        (
            "rows.0.builds.0.share",
            Value::Decimal("0.333952".to_owned()),
        ),
    ] {
        assert_eq!(*at(&record, path), value, "{path}");
    }
}
