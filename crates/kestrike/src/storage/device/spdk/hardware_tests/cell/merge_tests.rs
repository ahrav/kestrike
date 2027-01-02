//! The merge requires the state directories of the cell run's measure units and the `KESTRIKE_CELL_*` variables listed in the merge usage text.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use super::super::TICK;
use super::binding::OwnerLock;
use super::commands_tests::{private_scratch, stalled, stalled_child_root};
use super::measure::{PATTERN_BYTES, generator, hugepaged, published, sealed, share_ppm};
use super::measure_tests::{WORKLOAD, inputs, provenance};
use super::merge::{
    BOUND_PPM, Given, Listed, Part, apart, command, in_step, merged, parts, prepared, read_units,
    summed,
};
use super::owner::{Shape, cpus, cpus_of};
use super::owner_tests::Scratch;
use super::phases::{PHASES, Plan, Ran, Step, gated};
use super::phases_tests::{PipeLock, SAMPLES, TAPE, captured, gate, line_of as word_of, plan};
use super::record::{IDENTITY, RECORD, ended, identity};
use super::samples::{FILE_LIMIT, Samples, header_line};
use super::sim::Sim;
use super::state;
use super::tape::Tape;
use super::tools::sha256_of;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{CpuSet, IO_UNIT, MAX_READ_AHEAD};

const MERGED: &str = include_str!("fixtures/merged.jsonl");
const CELL_SAMPLES: &str = super::record::SAMPLES;
const EXECUTABLE: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

fn executable() -> std::io::Result<String> {
    Ok(EXECUTABLE.to_owned())
}

fn built() -> Result<String, String> {
    Ok(EXECUTABLE.to_owned())
}

fn header() -> String {
    header_line(Tape::parse(TAPE).unwrap().header(), "made-run-1")
}

fn saturation() -> (u64, u64) {
    saturation_of(SAMPLES)
}

fn saturation_of(text: &str) -> (u64, u64) {
    let saturation = &parts(text, &header()).unwrap()[2];
    (
        saturation.hit_bytes,
        saturation.end_us - saturation.begin_us,
    )
}

fn share(stated: u64) -> Value {
    share_over(SAMPLES, stated)
}

fn share_over(text: &str, stated: u64) -> Value {
    share_of(saturation_of(text), stated)
}

fn share_of((hit_bytes, span_us): (u64, u64), stated: u64) -> Value {
    let whole = PATTERN_BYTES as u128 * u128::from(span_us);
    let pattern_us = (u128::from(stated) * whole).div_ceil(u128::from(hit_bytes) * 1_000_000);
    let pattern_us = u64::try_from(pattern_us).unwrap();
    assert_eq!(share_ppm(hit_bytes, pattern_us, span_us), Some(stated));
    json!({
        "pattern_bytes": PATTERN_BYTES,
        "pattern_us": pattern_us,
        "hit_bytes": hit_bytes,
        "compared_bytes": hit_bytes,
        "span_us": span_us,
        "share_ppm": stated,
    })
}

fn opened(open: super::owner::Opened) -> super::owner::OpenRecord {
    super::owner::OpenRecord {
        open,
        reason_code: "Open".to_owned(),
        reason: None,
        stop: None,
        generation: Some(3),
        session: Some(1),
        owner_file: open == super::owner::Opened::Warm,
        fallback: false,
        unproven: false,
        cut: None,
    }
}

fn planted(unit: &Scratch, text: &str, serial: &str, owner: u32) -> Value {
    use super::owner::Opened::{Cold, Warm};
    let mut inputs = inputs(unit.path());
    let line = identity(&inputs.base(), serial, &format!("nvme{owner}n1"));
    state::publish(&unit.anchored(), IDENTITY, line.as_bytes()).unwrap();
    state::publish(&unit.anchored(), CELL_SAMPLES, text.as_bytes()).unwrap();
    let cpus = CpuSet::from_cpus(&[owner as usize, owner as usize + 1]).unwrap();
    let provenance = super::record::Provenance {
        samples_sha256: Some(sha256_of(text.as_bytes())),
        cpus: cpus_of(Ok(cpus), Ok(owner)).unwrap(),
        generator: share(1000),
        ..provenance()
    };
    let ran = Ran {
        samples: Samples::bounded(0),
        opens: [Cold, Warm, Cold].map(opened).to_vec(),
        peaks: Vec::new(),
        drained: Vec::new(),
        written: Vec::new(),
        drive_seconds: Vec::new(),
        restart_wait_us: None,
        busy: Vec::new(),
        concurrency: 2,
        fills: 2,
        journal: Default::default(),
        lives: Vec::new(),
        cut: None,
    };
    let judged = || Ok(Vec::new());
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        Ok("ok".to_owned()),
        judged,
        provenance,
    );
    assert_eq!(end.exit, 0);
    let mut end = end;
    assert_eq!(end.record["phases"], json!([]), "a record of no timed loop");
    end.record["phases"] = json!(super::phases::PHASES);
    inputs.state = unit.anchored();
    let end = sealed(&inputs, end, true);
    end.record
}

fn rewritten(dir: &Path, record: &Value) {
    state::publish(dir, RECORD, format!("{record}\n").as_bytes()).unwrap();
}

fn resampled(dir: &Path, record: &mut Value, text: &str) {
    state::publish(dir, CELL_SAMPLES, text.as_bytes()).unwrap();
    record["samples_sha256"] = sha256_of(text.as_bytes()).into();
    rewritten(dir, record);
}

fn merging(run: &Path, units: &[&Path], bound: Option<&str>) -> (i32, Value) {
    merging_through(run, units, bound, &mut state::publish)
}

type Publish<'p> = dyn FnMut(&Path, &str, &[u8]) -> std::io::Result<()> + 'p;
type Remove<'r> = dyn FnMut(&Path, &str) -> std::io::Result<()> + 'r;

/// The effects of a merge whose case scripts a publication's result and each removal by its name.
struct Effects<'e> {
    built: &'e dyn Fn() -> std::io::Result<String>,
    placed: &'e dyn Fn(&Path) -> std::io::Result<(u64, u64)>,
    lock: &'e mut dyn FnMut(&Path) -> std::io::Result<OwnerLock>,
    publish: &'e mut Publish<'e>,
    remove: &'e mut Remove<'e>,
    told: &'e mut dyn FnMut(&str),
}

/// Runs the merge's command under `effects`. The script's publications hand no file back, and its `remove` takes
/// each retirement as well, so these cases hold when the merge asks for a removal and what it says of one that
/// fails. The cases that call [`retired`](super::merge::retired) hold which entry a retirement removes.
fn commanded(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    out: &mut impl std::io::Write,
    effects: Effects<'_>,
) -> i32 {
    let Effects {
        built,
        placed,
        lock,
        publish,
        remove,
        told,
    } = effects;
    let remove = std::cell::RefCell::new(remove);
    let effects = super::merge::Effects {
        built,
        placed,
        lock,
        publish: &mut |dir, name, bytes| (None, publish(dir, name, bytes)),
        remove: &mut |dir, name| (remove.borrow_mut())(dir, name),
        retire: &mut |dir, name, _| {
            let removed = (remove.borrow_mut())(dir, name);
            removed.err().into_iter().collect()
        },
        told,
    };
    command(var, out, effects)
}

fn merging_through(
    run: &Path,
    units: &[&Path],
    bound: Option<&str>,
    publish: &mut Publish<'_>,
) -> (i32, Value) {
    let effects = Effects {
        built: &executable,
        placed: &super::merge::identity,
        lock: &mut OwnerLock::acquire,
        publish,
        remove: &mut state::remove,
        told: &mut super::merge::told,
    };
    merging_with(run, units, bound, effects)
}

fn merging_with(
    run: &Path,
    units: &[&Path],
    bound: Option<&str>,
    effects: Effects<'_>,
) -> (i32, Value) {
    let joined: Vec<&str> = units.iter().map(|unit| unit.to_str().unwrap()).collect();
    let mut variables = HashMap::from([
        ("KESTRIKE_CELL_STATE", run.to_str().unwrap().to_owned()),
        ("KESTRIKE_CELL_UNITS", joined.join(":")),
    ]);
    if let Some(bound) = bound {
        variables.insert("KESTRIKE_CELL_GENERATOR_PPM", bound.to_owned());
    }
    let mut out = Vec::new();
    let exit = commanded(
        &|name| variables.get(name).cloned().map(Into::into),
        &mut out,
        effects,
    );
    let printed = String::from_utf8(out).unwrap();
    let record = (printed
        .strip_prefix("\nRECORD ")
        .and_then(|line| line.strip_suffix('\n')))
    .map_or(Value::Null, |line| serde_json::from_str(line).unwrap());
    (exit, record)
}

struct Pair {
    run: Scratch,
    units: [Scratch; 2],
    held: [std::path::PathBuf; 2],
    records: [Value; 2],
    quiet: Option<super::binding::Quiet>,
}

impl Pair {
    fn golden() -> Self {
        let quiet = super::binding::spawn_quiet();
        let units = [Scratch::new(), Scratch::new()];
        let records = [
            planted(&units[0], SAMPLES, "vol0a", 0),
            planted(&units[1], SAMPLES, "vol0b", 2),
        ];
        Self {
            run: private_scratch(),
            held: [units[0].anchored(), units[1].anchored()],
            units,
            records,
            quiet: Some(quiet),
        }
    }

    /// `rows` releases the spawn guard after setup so other fixtures can start between calls to `merged`.
    fn rows() -> Self {
        let mut pair = Self::golden();
        pair.quiet = None;
        pair
    }

    fn merged(&self, bound: Option<&str>) -> (i32, Value) {
        let _quiet = match self.quiet {
            Some(_) => None,
            None => Some(super::binding::spawn_quiet()),
        };
        let units = [self.units[0].path(), self.units[1].path()];
        merging(self.run.path(), &units, bound)
    }

    fn unit(&mut self, at: usize) -> (&Path, &mut Value) {
        (&self.held[at], &mut self.records[at])
    }
}

fn read(dir: &Path, name: &str) -> Option<String> {
    state::read_bounded(dir, name, 1 << 20)
        .unwrap()
        .map(|bytes| String::from_utf8(bytes).unwrap())
}

fn unlisted<T>(read: Result<T, (String, Vec<Listed>)>) -> Result<T, String> {
    read.map_err(|(why, listed)| {
        assert!(listed.is_empty(), "{why}: {listed:?}");
        why
    })
}

fn earlier_record() -> String {
    let given = Given {
        state: "/earlier".into(),
        units: Vec::new(),
        bound_ppm: BOUND_PPM,
    };
    let refusal = Some("an earlier merge's refusal".to_owned());
    let phases = Value::Array(Vec::new());
    format!(
        "{}\n",
        super::merge::record(&given, &[], phases, (None, refusal))
    )
}

#[test]
fn the_merge_of_two_units_of_the_golden_samples_writes_the_merged_fixture_and_the_units_sums() {
    let pair = Pair::golden();
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(read(pair.run.path(), CELL_SAMPLES).as_deref(), Some(MERGED));
    assert_eq!(
        record["samples_sha256"],
        sha256_of(MERGED.as_bytes()).as_str()
    );
    let stored: Value = serde_json::from_str(&read(pair.run.path(), RECORD).unwrap()).unwrap();
    assert_eq!(stored, record);
    let golden = parts(SAMPLES, &header()).unwrap();
    let merged = parts(MERGED, &header()).unwrap();
    for (k, phase) in PHASES.iter().enumerate() {
        let entry = &record["phases"][k];
        assert_eq!(entry["phase"], *phase);
        let one = &golden[k];
        let sums = [one.rows, one.hit_bytes, one.fill_bytes].map(|figure| 2 * figure);
        let read = ["rows", "hit_bytes", "fill_bytes"].map(|key| entry[key].as_u64().unwrap());
        assert_eq!(read, sums, "{phase}");
        let whole = &merged[k];
        assert_eq!(
            [whole.rows, whole.hit_bytes, whole.fill_bytes],
            sums,
            "{phase}"
        );
        assert_eq!(
            (whole.begin_us, whole.command_us, whole.end_us),
            (one.begin_us, one.command_us, one.end_us)
        );
        for unit in 0..2 {
            assert_eq!(entry["units"][unit]["rows"], one.rows, "{phase}");
        }
    }
    assert!(
        golden.iter().any(|part| part.hit_bytes > 0)
            && golden.iter().any(|part| part.fill_bytes > 0)
    );
    assert_eq!(MERGED, expected(&[SAMPLES; 2]));
    stated(&record, &[SAMPLES; 2]);
    let mib = 1u64 << 20;
    let figures = [
        (8, 0, 8 * mib),
        (8, 4 * mib, mib),
        (10, 9 * mib, 0),
        (10, 7 * mib, mib),
        (9, 0, 7 * mib),
    ];
    for (one, (rows, hit_bytes, fill_bytes)) in golden.iter().zip(figures) {
        let read = (one.rows, one.hit_bytes, one.fill_bytes);
        assert_eq!(read, (rows, hit_bytes, fill_bytes));
    }
    let outcomes = ["miss", "refused", "error"];
    assert!(
        outcomes
            .iter()
            .all(|outcome| SAMPLES.contains(&format!("\"{outcome}\"]")))
    );
    let units = record["units"].as_array().unwrap();
    let states: Vec<&str> = units
        .iter()
        .map(|unit| unit["state"].as_str().unwrap())
        .collect();
    assert_eq!(
        states,
        [
            pair.units[0].path().to_str().unwrap(),
            pair.units[1].path().to_str().unwrap()
        ]
    );
    let owners: Vec<&Value> = units.iter().map(|unit| &unit["cpus"]["owner"]).collect();
    assert_eq!(owners, [0, 2]);
    for key in [
        "run",
        "cycle",
        "kind",
        "class",
        "seed",
        "commit",
        "workload_sha256",
    ] {
        assert_eq!(record[key], pair.records[0][key], "{key}");
    }
    assert_eq!(
        (record["bound_ppm"].as_u64(), record["exit"].as_u64()),
        (Some(BOUND_PPM), Some(0))
    );

    let again = pair.merged(None);
    assert_eq!(again, (exit, record));
}

fn refused(pair: &Pair, bound: Option<&str>) -> String {
    state::publish(&pair.run.anchored(), CELL_SAMPLES, b"stale\n").unwrap();
    let (exit, record) = pair.merged(bound);
    assert_eq!(exit, 1, "{record}");
    assert_eq!(record["exit"], 1);
    assert!(record["samples_sha256"].is_null());
    assert_eq!(read(pair.run.path(), CELL_SAMPLES), None);
    let stored: Value = serde_json::from_str(&read(pair.run.path(), RECORD).unwrap()).unwrap();
    assert_eq!(stored, record);
    record["refusal"].as_str().unwrap().to_owned()
}

fn shifted(text: &str, by: u64) -> String {
    let moved = |number: &str| (number.parse::<u64>().unwrap() - by).to_string();
    let mut lines = Vec::new();
    for line in text.lines() {
        let line = match line.strip_prefix('[') {
            Some(row) => {
                let mut fields: Vec<String> = row.split(',').map(str::to_owned).collect();
                for field in &mut fields[..3] {
                    *field = moved(field);
                }
                format!("[{}", fields.join(","))
            }
            None => {
                let mut value: Value = serde_json::from_str(line).unwrap();
                for key in ["begin_us", "command_us", "end_us"] {
                    if let Some(at) = value.get(key).and_then(Value::as_u64) {
                        value[key] = (at - by).into();
                    }
                }
                match value.get("phase") {
                    Some(_) => line_of(&value),
                    None => line.to_owned(),
                }
            }
        };
        lines.push(line);
    }
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn line_of(phase: &Value) -> String {
    let name = phase["phase"].as_str().unwrap();
    match (
        phase.get("begin_us"),
        phase.get("command_us"),
        phase.get("end_us"),
    ) {
        (Some(begin), Some(command), _) => {
            format!("{{\"phase\":\"{name}\",\"begin_us\":{begin},\"command_us\":{command}}}")
        }
        (Some(begin), None, _) => format!("{{\"phase\":\"{name}\",\"begin_us\":{begin}}}"),
        (None, _, Some(end)) => format!("{{\"phase\":\"{name}\",\"end_us\":{end}}}"),
        _ => panic!("{phase}"),
    }
}

fn set(pair: &mut Pair, at: usize, key: &str, value: Value) {
    let (dir, record) = pair.unit(at);
    record[key] = value;
    rewritten(dir, record);
}

#[test]
fn each_refusal_of_the_merge_names_its_unit_and_leaves_no_samples_file() {
    type Plant = fn(&mut Pair);
    let cases: Vec<(&str, Plant)> = vec![
        ("no cell-record", |pair| {
            std::fs::remove_file(pair.units[1].path().join(RECORD)).unwrap()
        }),
        ("no cell-identity", |pair| {
            std::fs::remove_file(pair.units[0].path().join(IDENTITY)).unwrap()
        }),
        ("cell-samples: NotFound", |pair| {
            std::fs::remove_file(pair.units[0].path().join(CELL_SAMPLES)).unwrap()
        }),
        ("cell-record reads exit 1", |pair| {
            set(pair, 1, "exit", 1.into())
        }),
        ("cell-record reads exit 2", |pair| {
            set(pair, 1, "exit", 2.into())
        }),
        ("cell-record is of another form", |pair| {
            set(pair, 0, "form", 2.into())
        }),
        (
            "cell-record is not of the form the measure command writes",
            |pair| {
                let line = format!("{} \n", pair.records[0]);
                state::publish(&pair.units[0].anchored(), RECORD, line.as_bytes()).unwrap();
            },
        ),
        (
            "cell-record is not of the form the measure command writes",
            |pair| {
                let line = format!("{}\n", pair.records[0]).replacen("{", "{\"exit\":0,", 1);
                state::publish(&pair.units[0].anchored(), RECORD, line.as_bytes()).unwrap();
            },
        ),
        ("cell-identity is of another run or cycle", |pair| {
            let mut inputs = inputs(pair.units[1].path()).base();
            inputs.cycle = 1;
            let line = identity(&inputs, "vol0b", "nvme2n1");
            state::publish(&pair.units[1].anchored(), IDENTITY, line.as_bytes()).unwrap();
        }),
        ("cell-identity is of another run or cycle", |pair| {
            let mut inputs = inputs(pair.units[1].path()).base();
            assert_eq!((inputs.run.as_str(), inputs.cycle), ("made-run-1", 0));
            inputs.run = "made-run-2".to_owned();
            let line = identity(&inputs, "vol0b", "nvme2n1");
            state::publish(&pair.units[1].anchored(), IDENTITY, line.as_bytes()).unwrap();
        }),
        (
            "is not the file its record's samples_sha256 names",
            |pair| {
                let text = SAMPLES.replacen("5000890", "5000891", 1);
                state::publish(&pair.units[1].anchored(), CELL_SAMPLES, text.as_bytes()).unwrap();
            },
        ),
        ("lacks its record's header", |pair| {
            let (dir, record) = pair.unit(1);
            resampled(
                dir,
                record,
                &SAMPLES.replacen("made-run-1", "made-run-2", 1),
            );
        }),
        ("holds no whole refill in its place", |pair| {
            let cut = &SAMPLES[..SAMPLES.find("{\"phase\":\"refill\",\"end_us\"").unwrap()];
            let (dir, record) = pair.unit(1);
            resampled(dir, record, cut);
        }),
        ("holds no whole steady in its place", |pair| {
            let text = SAMPLES.replacen(
                "\"phase\":\"steady\",\"begin_us\"",
                "\"phase\":\"saturation\",\"begin_us\"",
                1,
            );
            let (dir, record) = pair.unit(0);
            resampled(dir, record, &text);
        }),
        ("holds bytes behind the refill", |pair| {
            let (dir, record) = pair.unit(0);
            resampled(
                dir,
                record,
                &format!("{SAMPLES}[1,1,1,\"get\",1,1,\"hit\"]\n"),
            );
        }),
        ("reads a generator of null", |pair| {
            set(pair, 1, "generator", Value::Null)
        }),
        (
            "share of 250000 ppm is at or above the bound of 250000",
            |pair| set(pair, 0, "generator", share(BOUND_PPM)),
        ),
        ("differs from unit 1 in commit", |pair| {
            set(pair, 1, "commit", "1".repeat(40).into())
        }),
        ("differs from unit 1 in shape", |pair| {
            set(pair, 1, "shape", shape("a", 0))
        }),
        ("differs from unit 1 in tools_sha256", |pair| {
            set(pair, 1, "tools_sha256", "1".repeat(64).into())
        }),
        ("units 1 and 2 hold one device", |pair| {
            let inputs = inputs(pair.units[1].path()).base();
            let line = identity(&inputs, "vol0a", "nvme2n1");
            state::publish(&pair.units[1].anchored(), IDENTITY, line.as_bytes()).unwrap();
        }),
        ("units 1 and 2 hold one device", |pair| {
            let inputs = inputs(pair.units[1].path()).base();
            let line = identity(&inputs, "vol0b", "nvme0n1");
            state::publish(&pair.units[1].anchored(), IDENTITY, line.as_bytes()).unwrap();
        }),
        ("units 1 and 2 hold one owner CPU, 0", |pair| {
            set(pair, 1, "cpus", json!({"owner": 0, "recovery": 1}))
        }),
        ("hugepages set in one unit and not another", |pair| {
            set(
                pair,
                1,
                "hugepages",
                json!({"share": 4, "arena": 3, "free": 100}),
            )
        }),
        ("shares that differ", |pair| {
            set(
                pair,
                0,
                "hugepages",
                json!({"share": 4, "arena": 3, "free": 100}),
            );
            set(
                pair,
                1,
                "hugepages",
                json!({"share": 5, "arena": 3, "free": 100}),
            );
        }),
        (
            "the 2 shares of 6 pages pass the most free pages a unit read, 11",
            |pair| {
                set(
                    pair,
                    0,
                    "hugepages",
                    json!({"share": 6, "arena": 3, "free": 11}),
                );
                set(
                    pair,
                    1,
                    "hugepages",
                    json!({"share": 6, "arena": 3, "free": 6}),
                );
            },
        ),
        ("holds hugepages of another form", |pair| {
            set(
                pair,
                0,
                "hugepages",
                json!({"share": 4, "arena": 5, "free": 100}),
            )
        }),
        ("the units were not in step", |pair| {
            let (dir, record) = pair.unit(1);
            resampled(dir, record, &shifted(SAMPLES, 1_000_000));
        }),
        ("the owner lock: WouldBlock", |_| {}),
    ];
    for (named, plant) in cases {
        let mut pair = Pair::golden();
        plant(&mut pair);
        let held = named
            .contains("owner lock")
            .then(|| OwnerLock::acquire(pair.units[1].path()).unwrap());
        let refusal = refused(&pair, None);
        drop(held);
        assert!(refusal.contains(named), "{named}: {refusal}");
        let unit_named = refusal.starts_with("unit ")
            || refusal.starts_with("units ")
            || refusal.starts_with("the ");
        assert!(unit_named, "{refusal}");
    }
}

#[test]
fn the_merge_refuses_a_share_at_its_bound_and_takes_one_below_it_at_the_default_and_a_given_bound()
{
    for (bound, at) in [
        (None, BOUND_PPM),
        (Some("100"), 100),
        (Some("1000000"), 1_000_000),
    ] {
        let mut pair = Pair::golden();
        set(&mut pair, 0, "generator", share(at - 1));
        set(&mut pair, 1, "generator", share(at - 1));
        let (exit, record) = pair.merged(bound);
        assert_eq!(
            (exit, record["bound_ppm"].as_u64()),
            (0, Some(at)),
            "{record}"
        );
        set(&mut pair, 1, "generator", share(at));
        let refusal = refused(&pair, bound);
        assert!(refusal.starts_with("unit 2 "), "{refusal}");
        let named = format!("share of {at} ppm is at or above the bound of {at}");
        assert!(refusal.contains(&named), "{refusal}");
    }
}

#[test]
fn the_merge_refuses_a_unit_under_its_bound_by_body_bytes_and_at_it_by_the_compared_bytes() {
    let header = Tape::parse(TAPE).unwrap().header().clone();
    let (hit_bytes, span_us) = saturation();
    let body = 1 << 20;
    assert_eq!((hit_bytes, span_us), (9 * body, 1_000_000));
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, "made-run-1").unwrap();
    samples.begin("saturation", 10, None).unwrap();
    for key in 0..9 {
        let row = super::timed::Sample {
            intended_us: 10,
            start_us: 10,
            end_us: 10,
            op: super::ops::Op::Get,
            key,
            bytes: body,
            outcome: super::ops::Outcome::Hit,
        };
        samples.take(row).unwrap();
    }
    samples
        .end_compared(10 + span_us, &|_| Some(2 * body))
        .unwrap();
    let mut readings = [Some(0), Some(0), Some(4239)].into_iter();
    let mut clock = || readings.next().flatten();
    let figures = generator(&samples, 16_384, 6, (&mut clock, u64::MAX));
    let member = |name: &str| figures[name].as_u64().unwrap();
    let by_body = share_ppm(member("hit_bytes"), member("pattern_us"), span_us);
    let stated = (member("hit_bytes"), member("compared_bytes"), by_body);
    assert_eq!(stated, (hit_bytes, 2 * hit_bytes, Some(596)));
    let mut pair = Pair::golden();
    set(&mut pair, 1, "generator", figures);
    let refusal = refused(&pair, Some("1100"));
    assert!(refusal.starts_with("unit 2 "), "{refusal}");
    let named = "share of 1192 ppm is at or above the bound of 1100";
    assert!(refusal.contains(named), "{refusal}");
}

#[test]
fn a_malformed_variable_or_a_run_directory_of_a_unit_is_a_usage_refusal_with_no_record() {
    let pair = Pair::golden();
    let (run, one, two) = (pair.run.path(), pair.units[0].path(), pair.units[1].path());
    let (one, two) = (one.to_str().unwrap(), two.to_str().unwrap());
    let many = vec![one; 65].join(":");
    let dotted = format!("{one}/../x");
    let units = [
        "".to_owned(),
        "relative".to_owned(),
        format!("{one}:"),
        format!("{one}:{one}"),
        many,
        dotted,
    ];
    let mut variables = HashMap::from([("KESTRIKE_CELL_STATE", run.to_str().unwrap().to_owned())]);
    let exit = |variables: &HashMap<&str, String>| {
        let mut out = Vec::new();
        let effects = Effects {
            built: &executable,
            placed: &super::merge::identity,
            lock: &mut OwnerLock::acquire,
            publish: &mut state::publish,
            remove: &mut state::remove,
            told: &mut super::merge::told,
        };
        let exit = commanded(
            &|name| variables.get(name).cloned().map(Into::into),
            &mut out,
            effects,
        );
        (exit, out.is_empty())
    };
    let read_given = |variables: &HashMap<&str, String>| {
        let given = super::merge::given(&|name| variables.get(name).cloned().map(Into::into));
        given.map(drop)
    };
    for unit in units {
        variables.insert("KESTRIKE_CELL_UNITS", unit.clone());
        assert_eq!(exit(&variables), (2, true), "{unit}");
        let shown = match unit.len() > 200 {
            true => format!("{} (the first 200 of {} bytes)", &unit[..200], unit.len()),
            false => unit.clone(),
        };
        let refused = format!("KESTRIKE_CELL_UNITS: {shown}: {UNITS_RULE}");
        assert_eq!(read_given(&variables), Err(refused), "{unit}");
    }
    variables.insert("KESTRIKE_CELL_UNITS", format!("{one}:{two}"));
    let number = "a whole number of digits alone, at most 18446744073709551615";
    let bounds = [
        ("0", "1 to 1000000"),
        ("1000001", "1 to 1000000"),
        ("x", number),
        ("", number),
    ];
    for (bound, rule) in bounds {
        variables.insert("KESTRIKE_CELL_GENERATOR_PPM", bound.to_owned());
        assert_eq!(exit(&variables), (2, true), "{bound}");
        let refused = format!("KESTRIKE_CELL_GENERATOR_PPM: {bound}: {rule}");
        assert_eq!(read_given(&variables), Err(refused), "{bound}");
    }
    variables.remove("KESTRIKE_CELL_GENERATOR_PPM");
    let upward = "the run's directory is a path with no .. component";
    for (state, rule) in [
        ("relative".to_owned(), Some("an absolute path")),
        (one.to_owned(), None),
        (format!("{one}/../run"), Some(upward)),
    ] {
        variables.insert("KESTRIKE_CELL_STATE", state.clone());
        assert_eq!(exit(&variables), (2, true), "{state}");
        let refused = rule.map(|rule| format!("KESTRIKE_CELL_STATE: {state}: {rule}"));
        assert_eq!(read_given(&variables).err(), refused, "{state}");
    }
    let kept = read(pair.units[0].path(), RECORD).unwrap();
    assert_eq!(kept, format!("{}\n", pair.records[0]));
    assert_eq!(read(run, RECORD), None);
}

#[test]
fn a_merged_file_past_the_limit_is_refused_ahead_of_its_text() {
    let pair = Pair::golden();
    let given = Given {
        state: pair.run.path().to_owned(),
        units: pair
            .units
            .iter()
            .map(|unit| unit.path().to_owned())
            .collect(),
        bound_ppm: BOUND_PPM,
    };
    let whole = MERGED.len() as u64;
    let (_, units) = read_units(&given, whole, EXECUTABLE).unwrap();
    assert_eq!(merged(&units, whole).unwrap(), MERGED);
    let past = format!("the merged file would pass {} bytes", whole - 1);
    assert_eq!(merged(&units, whole - 1), Err(past));
    let one = SAMPLES.len() as u64;
    let early = unlisted(read_units(&given, one, EXECUTABLE)).err();
    let passes = Some(format!("the merged file would pass {one} bytes"));
    assert_eq!(early, passes);
    let other = vec![b'x'; SAMPLES.len()];
    for unit in &pair.units {
        state::publish(&unit.anchored(), CELL_SAMPLES, &other).unwrap();
    }
    let unread = unlisted(read_units(&given, one, EXECUTABLE)).err();
    assert_eq!(unread, passes);
    let read = unlisted(read_units(&given, whole, EXECUTABLE)).err();
    let digest = "cell-samples is not the file its record's samples_sha256 names";
    assert_eq!(read, Some(unit_named(&pair, 0, digest)));
    let phase_lines = 5 * 2 * 96;
    let rows = other.len() as u64 - (header().len() as u64 + 1 + phase_lines);
    let fits = 2 * rows;
    assert!(fits >= other.len() as u64, "{fits}");
    let read = unlisted(read_units(&given, fits, EXECUTABLE)).err();
    assert_eq!(read, Some(unit_named(&pair, 0, digest)));
    let early = unlisted(read_units(&given, fits - 1, EXECUTABLE)).err();
    let passes = format!("the merged file would pass {} bytes", fits - 1);
    assert_eq!(early, Some(passes));
    assert_eq!(FILE_LIMIT, 8 * 1024 * 1024 * 1024);
}

#[test]
fn a_unit_s_samples_file_above_the_limit_is_refused_by_name_ahead_of_its_read() {
    let pair = Pair::golden();
    let (mut given, _) = golden_given(&pair);
    given.units.truncate(1);
    let length = SAMPLES.len() as u64;
    let at_limit = unlisted(read_units(&given, length, EXECUTABLE)).map(|(_, units)| units.len());
    assert_eq!(at_limit, Ok(1));
    let above = unlisted(read_units(&given, length - 1, EXECUTABLE)).map(|(_, units)| units.len());
    let named = format!(
        "unit 1 {}: cell-samples holds {length} bytes, above a samples file's limit of {}",
        given.units[0].display(),
        length - 1
    );
    assert_eq!(above, Err(named.clone()));
    let other = vec![b'x'; SAMPLES.len()];
    state::publish(&pair.units[0].anchored(), CELL_SAMPLES, &other).unwrap();
    let unread = unlisted(read_units(&given, length - 1, EXECUTABLE)).map(|(_, units)| units.len());
    assert_eq!(unread, Err(named));
    let read = unlisted(read_units(&given, length, EXECUTABLE)).map(|(_, units)| units.len());
    let digest = "cell-samples is not the file its record's samples_sha256 names";
    assert_eq!(read, Err(unit_named(&pair, 0, digest)));
}

fn unit_run(
    dir: &Path,
    serial: &str,
    mask: &[usize],
    (clock, limit_us): (&AtomicU64, u64),
    step: Option<Step>,
) -> Value {
    CpuSet::from_cpus(mask).unwrap().apply_current().unwrap();
    let pair = cpus().unwrap();
    let base = plan();
    let plan = Plan {
        shape: Shape {
            cpus: Some(pair),
            ..base.shape.clone()
        },
        limit_us,
        ..base
    };
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.serial = serial.to_owned();
    let until = std::time::Instant::now() + WALL;
    let mut tick = || {
        let walled = std::time::Instant::now() < until;
        walled.then(|| clock.fetch_add(250, Ordering::SeqCst) + 250)
    };
    let mut step = step;
    let ran = gated(&mut rig, dir, &plan, &tape, &mut tick, step.as_mut());
    let buffer = plan.shape.values().buffer_bytes;
    let generated = generator(
        &ran.samples,
        buffer,
        tape.header().seed,
        (&mut tick, u64::MAX),
    );
    drop(step);
    let inputs = inputs(dir);
    let namespace = format!("nvme{}n1", pair.owner());
    let line = identity(&inputs.base(), serial, &namespace);
    state::publish(dir, IDENTITY, line.as_bytes()).unwrap();
    let lock = OwnerLock::acquire(dir).ok();
    let digest = lock
        .as_ref()
        .and_then(|lock| published(lock, ran.samples.text()));
    let provenance = super::record::Provenance {
        samples_sha256: digest,
        cpus: pair,
        generator: generated,
        ..provenance()
    };
    let judged = || Ok(Vec::new());
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        Ok("ok".to_owned()),
        judged,
        provenance,
    );
    let record = sealed(&inputs, end, lock.is_some()).record;
    drop(lock);
    record
}

type Ends = (Option<PipeWriter>, BufReader<PipeReader>);

const WALL: std::time::Duration = std::time::Duration::from_secs(60);

fn stepped_units(
    dirs: [&Path; 2],
    masks: [&[usize]; 2],
    closed: Option<(usize, &str)>,
) -> Vec<Value> {
    let clock = AtomicU64::new(5_000_000);
    std::thread::scope(|scope| {
        let (mut ends, mut units) = (Vec::<Ends>::new(), Vec::new());
        for (k, (dir, mask)) in dirs.into_iter().zip(masks).enumerate() {
            let ((release, word), step) = gate();
            ends.push((Some(release), BufReader::new(word)));
            let clock = (&clock, u64::MAX);
            let serial = format!("vol0e{k}");
            units.push(scope.spawn(move || unit_run(dir, &serial, mask, clock, Some(step))));
        }
        for word in PHASES {
            let line = format!("{word}\n");
            let mut standing = Vec::new();
            for (k, (release, ready)) in ends.iter_mut().enumerate() {
                let mut heard = String::new();
                if release.is_none() || ready.read_line(&mut heard).unwrap() == 0 {
                    *release = None;
                    continue;
                }
                assert_eq!(heard, line, "unit {k}");
                standing.push(k);
            }
            for k in standing {
                let release = &mut ends[k].0;
                match closed == Some((k, word)) {
                    true => *release = None,
                    false => release
                        .as_mut()
                        .unwrap()
                        .write_all(line.as_bytes())
                        .unwrap(),
                }
            }
        }
        drop(ends);
        units.into_iter().map(|unit| unit.join().unwrap()).collect()
    })
}

fn four_cpus() -> Vec<usize> {
    let bound = usize::try_from(spdk_sys::RTE_MAX_LCORE).unwrap();
    let low: Vec<usize> = (CpuSet::current().unwrap().cpus())
        .filter(|cpu| *cpu < bound)
        .take(4)
        .collect();
    assert_eq!(
        low.len(),
        4,
        "two units of two CPUs each need four permitted CPUs below the driver's lcore bound {bound}, and this thread's mask holds {} below it: {low:?}",
        low.len()
    );
    low
}

fn unit_parts(dir: &Path) -> Vec<Part> {
    parts(&read(dir, CELL_SAMPLES).unwrap(), &header()).unwrap()
}

#[test]
fn two_gated_units_over_the_simulated_rig_merge_into_one_run_of_their_sums() {
    let permitted = four_cpus();
    let _quiet = super::binding::spawn_quiet();
    let (run, units) = (private_scratch(), [Scratch::new(), Scratch::new()]);
    let dirs = [units[0].path(), units[1].path()];
    let masks = [&permitted[..2], &permitted[2..4]];
    let records = stepped_units(dirs, masks, None);
    for (k, record) in records.iter().enumerate() {
        assert_eq!(
            (&record["exit"], &record["cut"]),
            (&json!(0), &Value::Null),
            "{record}"
        );
        let owner = record["cpus"]["owner"].as_u64().unwrap() as usize;
        assert!(masks[k].contains(&owner), "{owner} {:?}", masks[k]);
        assert!(
            record["generator"]["share_ppm"]
                .as_u64()
                .is_some_and(|share| share < BOUND_PPM)
        );
        assert!(
            record["restart_wait_us"]
                .as_u64()
                .is_some_and(|wait| wait > 0),
            "unit {}: a gated unit records the restart gate's wait: {record}",
            k + 1
        );
    }
    assert_ne!(records[0]["cpus"]["owner"], records[1]["cpus"]["owner"]);
    assert_ne!(dirs[0], dirs[1]);
    let each = dirs.map(unit_parts);
    for (k, pair) in PHASES.windows(2).enumerate() {
        let ended = each.iter().map(|parts| parts[k].end_us).max().unwrap();
        let begun = each
            .iter()
            .map(|parts| parts[k + 1].begin_us)
            .min()
            .unwrap();
        assert!(
            ended <= begun,
            "{} begins at {begun}, before {} ended at {ended}",
            pair[1],
            pair[0]
        );
    }
    let (exit, record) = merging(run.path(), &dirs, None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let merged = parts(&read(run.path(), CELL_SAMPLES).unwrap(), &header()).unwrap();
    for (k, phase) in PHASES.iter().enumerate() {
        let sum =
            |figure: fn(&Part) -> u64| each.iter().map(|parts| figure(&parts[k])).sum::<u64>();
        let sums = [
            sum(|part| part.rows),
            sum(|part| part.hit_bytes),
            sum(|part| part.fill_bytes),
        ];
        let read = ["rows", "hit_bytes", "fill_bytes"]
            .map(|key| record["phases"][k][key].as_u64().unwrap());
        assert_eq!(read, sums, "{phase}");
        let whole = &merged[k];
        assert_eq!(
            [whole.rows, whole.hit_bytes, whole.fill_bytes],
            sums,
            "{phase}"
        );
    }
    let rows = |name: usize, key: &str| record["phases"][name][key].as_u64().unwrap();
    assert!(rows(2, "hit_bytes") > 0 && rows(0, "fill_bytes") > 0);
    let texts = dirs.map(|dir| read(dir, CELL_SAMPLES).unwrap());
    let texts = [texts[0].as_str(), texts[1].as_str()];
    assert_eq!(read(run.path(), CELL_SAMPLES).unwrap(), expected(&texts));
    stated(&record, &texts);
    for (unit, text) in texts.iter().enumerate() {
        let entry = &record["units"][unit];
        assert_eq!(entry["samples_sha256"], sha256_of(text.as_bytes()).as_str());
        for key in ["generator", "cpus"] {
            assert_eq!(entry[key], records[unit][key], "{key} of unit {}", unit + 1);
        }
    }
}

#[test]
fn a_unit_whose_go_closes_at_saturation_is_cut_with_step_and_the_merge_writes_no_samples_file() {
    let permitted = four_cpus();
    let _quiet = super::binding::spawn_quiet();
    let (run, units) = (private_scratch(), [Scratch::new(), Scratch::new()]);
    let dirs = [units[0].path(), units[1].path()];
    let records = stepped_units(
        dirs,
        [&permitted[..2], &permitted[2..4]],
        Some((0, "saturation")),
    );
    assert_eq!(
        (&records[0]["cut"], &records[0]["exit"]),
        (&json!("step"), &json!(1))
    );
    assert_eq!(
        (&records[1]["cut"], &records[1]["exit"]),
        (&Value::Null, &json!(0))
    );
    let (exit, record) = merging(run.path(), &dirs, None);
    assert_eq!(exit, 1);
    let refusal = record["refusal"].as_str().unwrap();
    let named = format!("unit 1 {}: cell-record reads exit 1", dirs[0].display());
    assert_eq!(refusal, named);
    assert_eq!(read(run.path(), CELL_SAMPLES), None);
}

#[test]
fn a_unit_whose_gate_s_worker_a_peer_holds_in_the_pipe_lock_ends_with_step_held_in_its_record() {
    let permitted = four_cpus();
    let _quiet = super::binding::spawn_quiet();
    let unit = Scratch::new();
    let ((mut release, mut word), step) = gate();
    release.write_all(b"lo").unwrap();
    let lock = PipeLock::on_write(release.try_clone().unwrap());
    let clock = AtomicU64::new(5_000_000);
    let limit_us = 6_000_000_000;
    let (done, ended) = std::sync::mpsc::channel();
    let (heard, record, behind) = std::thread::scope(|scope| {
        let (dir, mask, clock) = (unit.path(), &permitted[..2], &clock);
        scope
            .spawn(move || done.send(unit_run(dir, "vol0e0", mask, (clock, limit_us), Some(step))));
        let heard = word_of(&mut word, std::time::Instant::now() + WALL);
        clock.fetch_max(limit_us, Ordering::SeqCst);
        let record = ended.recv_timeout(WALL);
        let soon = std::time::Instant::now() + std::time::Duration::from_secs(1);
        let behind = captured(&mut word, soon);
        drop(lock);
        (heard, record, behind)
    });
    assert_eq!(heard.as_deref(), Some("load\n"));
    let record = record.expect("the unit's record ahead of the peer's end");
    assert_eq!(
        (&record["cut"], &record["exit"]),
        (&json!("limit; stop step-held"), &json!(1)),
        "{record}"
    );
    assert_eq!(behind, Some(Vec::new()), "ready ends with the gate");
}

#[test]
fn two_ungated_units_run_one_behind_the_other_are_refused_as_not_in_step() {
    let permitted = four_cpus();
    let _quiet = super::binding::spawn_quiet();
    let (run, units) = (private_scratch(), [Scratch::new(), Scratch::new()]);
    let dirs = [units[0].path(), units[1].path()];
    let clock = AtomicU64::new(5_000_000);
    for (k, mask) in [&permitted[..2], &permitted[2..4]].into_iter().enumerate() {
        let (dir, clock) = (dirs[k], (&clock, u64::MAX));
        let serial = format!("vol0e{k}");
        let record = std::thread::scope(|scope| {
            scope
                .spawn(move || unit_run(dir, &serial, mask, clock, None))
                .join()
                .unwrap()
        });
        assert_eq!(record["exit"], 0, "{record}");
    }
    let (exit, record) = merging(run.path(), &dirs, None);
    assert_eq!(exit, 1);
    let refusal = record["refusal"].as_str().unwrap();
    let late = format!("{} begins steady at", dirs[0].display());
    assert!(
        refusal.starts_with("the units were not in step: ") && refusal.contains(&late),
        "{refusal}"
    );
    assert_eq!(read(run.path(), CELL_SAMPLES), None);
}

#[test]
fn under_a_mask_of_two_cpus_each_simulated_two_unit_case_fails_at_its_first_step_and_names_the_count_and_the_bound()
 {
    let permitted = four_cpus();
    let bound = spdk_sys::RTE_MAX_LCORE;
    let named = format!(
        "four permitted CPUs below the driver's lcore bound {bound}, and this thread's mask holds 2 below it: {:?}",
        &permitted[..2]
    );
    let cases: [(&str, fn()); 3] = [
        (
            "gated",
            two_gated_units_over_the_simulated_rig_merge_into_one_run_of_their_sums,
        ),
        (
            "cut",
            a_unit_whose_go_closes_at_saturation_is_cut_with_step_and_the_merge_writes_no_samples_file,
        ),
        (
            "ungated",
            two_ungated_units_run_one_behind_the_other_are_refused_as_not_in_step,
        ),
    ];
    for (name, case) in cases {
        let mask = CpuSet::from_cpus(&permitted[..2]).unwrap();
        let ended = std::thread::spawn(move || {
            mask.apply_current().unwrap();
            case();
        })
        .join();
        let panic = ended.expect_err(name);
        let text = panic.downcast_ref::<String>().expect(name);
        assert!(text.contains(&named), "{name}: {text}");
    }
}

#[test]
fn a_run_directory_that_holds_an_identity_is_a_usage_refusal_and_keeps_its_files() {
    let pair = Pair::golden();
    let third = private_scratch();
    let record = planted(&third, SAMPLES, "vol0c", 4);
    let units = [pair.units[0].path(), pair.units[1].path()];
    let (exit, printed) = merging(third.path(), &units, None);
    assert_eq!((exit, printed), (2, Value::Null));
    assert_eq!(read(third.path(), RECORD), Some(format!("{record}\n")));
    assert_eq!(read(third.path(), CELL_SAMPLES).as_deref(), Some(SAMPLES));
}

#[test]
fn a_run_directory_whose_samples_entry_is_no_regular_file_keeps_its_record() {
    for entry in [CELL_SAMPLES.to_owned(), format!("{CELL_SAMPLES}.tmp")] {
        let pair = Pair::golden();
        let run = pair.run.path();
        state::publish(&pair.run.anchored(), RECORD, earlier_record().as_bytes()).unwrap();
        std::fs::create_dir(run.join(&entry)).unwrap();
        let (exit, printed) = pair.merged(None);
        assert_eq!((exit, printed), (2, Value::Null), "{entry}");
        assert_eq!(read(run, RECORD), Some(earlier_record()), "{entry}");
    }
}

#[test]
fn a_unit_with_no_record_is_refused_ahead_of_its_owner_lock() {
    let pair = Pair::golden();
    std::fs::remove_file(pair.units[1].path().join(RECORD)).unwrap();
    let held = OwnerLock::acquire(pair.units[1].path()).unwrap();
    let refusal = refused(&pair, None);
    drop(held);
    let named = refusal.starts_with("unit 2 ") && refusal.ends_with(": no cell-record");
    assert!(named, "{refusal}");
    std::fs::create_dir(pair.units[1].path().join(RECORD)).unwrap();
    let refusal = refused(&pair, None);
    let named =
        refusal.starts_with("unit 2 ") && refusal.ends_with(": cell-record is no regular file");
    assert!(named, "{refusal}");
}

#[test]
fn a_samples_file_with_a_get_under_load_or_a_row_of_eight_fields_is_refused() {
    let opening = SAMPLES.lines().nth(1).unwrap();
    assert!(opening.starts_with("{\"phase\":\"load\""), "{opening}");
    let rows = [
        ("[1,1,1,\"get\",0,4096,\"hit\"]", "holds a get under load"),
        (
            "[1,1,1,\"fill\",0,4096,\"acked\",1]",
            "holds no whole load in its place",
        ),
    ];
    for (row, named) in rows {
        let mut pair = Pair::golden();
        let planted = format!("{opening}\n{row}\n");
        let text = SAMPLES.replacen(&format!("{opening}\n"), &planted, 1);
        let (dir, record) = pair.unit(1);
        resampled(dir, record, &text);
        let refusal = refused(&pair, None);
        let unit_named = refusal.starts_with("unit 2 ") && refusal.contains(named);
        assert!(unit_named, "{row}: {refusal}");
    }
}

#[test]
fn a_record_or_an_identity_that_lacks_a_key_of_the_measure_command_is_refused() {
    for key in ["commit", "shape", "hugepages", "cpus", "seed"] {
        let mut pair = Pair::golden();
        for at in 0..2 {
            let (dir, record) = pair.unit(at);
            record.as_object_mut().unwrap().remove(key);
            rewritten(dir, record);
        }
        let refusal = refused(&pair, None);
        let named = "cell-record is not of the form the measure command writes";
        assert!(
            refusal.starts_with("unit 1 ") && refusal.contains(named),
            "{key}: {refusal}"
        );
    }
    let pair = Pair::golden();
    let dir = pair.units[1].path();
    let mut identity: Value = serde_json::from_str(&read(dir, IDENTITY).unwrap()).unwrap();
    identity.as_object_mut().unwrap().remove("bytes");
    state::publish(
        &pair.units[1].anchored(),
        IDENTITY,
        format!("{identity}\n").as_bytes(),
    )
    .unwrap();
    let refusal = refused(&pair, None);
    let named = "cell-identity is not of the form the measure command writes";
    assert!(
        refusal.starts_with("unit 2 ") && refusal.contains(named),
        "{refusal}"
    );
}

/// The merge decodes the member `serving` of a unit's record. Two units that hold it merge with exit 0, and a member that holds a key the measure command leaves out is refused as another form.
#[test]
fn two_units_whose_records_hold_serving_merge_and_a_member_of_another_form_is_refused() {
    let serving = json!({
        "clock": "boottime",
        "period_us": 100_000,
        "deadline_us": 1_000_000,
        "reports": {"sent": 12, "ended": 11, "given_up": 1},
        "answer_us": {"p99": 930, "max": null},
        "start_gap_us_max": 100_400,
    });
    {
        let mut pair = Pair::golden();
        for at in 0..2 {
            set(&mut pair, at, "serving", serving.clone());
        }
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    }
    let mut other = serving.clone();
    other["reports"]["late"] = 1.into();
    for malformed in [json!(null), json!({"clock": "boottime"}), other] {
        let mut pair = Pair::golden();
        set(&mut pair, 1, "serving", malformed.clone());
        let refusal = refused(&pair, None);
        let named = "cell-record is not of the form the measure command writes";
        assert!(
            refusal.starts_with("unit 2 ") && refusal.contains(named),
            "{malformed}: {refusal}"
        );
    }
}

fn shape(digest: &str, read_ahead: u64) -> Value {
    json!({
        "read_ops": 2,
        "read_commands": 4,
        "read_ahead": read_ahead,
        "buffer_bytes": 16_384,
        "table_depth": 8,
        "metadata_commands": 1,
        "sha256": digest.repeat(64),
    })
}

#[test]
fn units_compare_by_the_members_of_their_shape_and_each_keeps_its_file_s_digest() {
    let mut pair = Pair::golden();
    set(&mut pair, 0, "shape", shape("a", 0));
    set(&mut pair, 1, "shape", shape("b", 0));
    let (exit, record) = pair.merged(None);
    assert_eq!(exit, 0, "{record}");
    let digests = [0, 1].map(|unit| record["units"][unit]["shape_sha256"].clone());
    assert_eq!(digests, ["a".repeat(64), "b".repeat(64)]);
    assert_eq!(record["shape"], shape("a", 0));
    set(&mut pair, 1, "shape", shape("a", 1));
    let refusal = refused(&pair, None);
    let named = refusal.starts_with("unit 2 ") && refusal.ends_with("differs from unit 1 in shape");
    assert!(named, "{refusal}");
    set(&mut pair, 1, "shape", Value::Null);
    let refusal = refused(&pair, None);
    assert!(
        refusal.ends_with("differs from unit 1 in shape"),
        "{refusal}"
    );
}

#[test]
fn the_merge_s_entry_turns_the_file_size_signal_into_an_error_ahead_of_the_command() {
    let entry = "fn merge() {\n    run();\n}\n\npub(crate) fn run() -> ! {\n    super::said::entered();\n    let ready = \
                 super::tools::limits_as_errors().and_then(|()| \
                 writable(libc::STDOUT_FILENO));\n    if let Err(why) = ready {\n        \
                 std::process::exit(usage(&why));\n    }\n    std::process::exit(command(";
    assert_eq!(include_str!("merge.rs").matches(entry).count(), 1);
}

#[test]
fn a_unit_s_directory_given_through_a_link_with_or_without_a_trailing_slash_or_dot_is_refused() {
    for spelling in ["", "/", "/.", "/./"] {
        let (pair, side) = (Pair::golden(), Scratch::new());
        let link = side.path().join("unit");
        std::os::unix::fs::symlink(pair.units[1].path(), &link).unwrap();
        let given = format!("{}{spelling}", link.display());
        let units = [pair.units[0].path(), Path::new(&given)];
        let (exit, record) = merging(pair.run.path(), &units, None);
        let refusal = record["refusal"].as_str().unwrap_or_default();
        let named = refusal.starts_with("unit 2 ") && refusal.contains("a directory of mode 0700");
        assert!(exit == 1 && named, "{spelling:?}: {record}");
        assert_eq!(read(pair.run.path(), CELL_SAMPLES), None, "{spelling:?}");
    }
    let pair = Pair::golden();
    let given = format!("{}/.", pair.units[1].path().display());
    let units = [pair.units[0].path(), Path::new(&given)];
    let (exit, record) = merging(pair.run.path(), &units, None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
}

#[test]
fn a_refused_merge_removes_the_staging_file_an_interrupted_merge_left() {
    let mut pair = Pair::golden();
    let staged = pair.run.path().join(format!("{CELL_SAMPLES}.tmp"));
    std::fs::write(&staged, b"partial\n").unwrap();
    set(&mut pair, 1, "exit", 1.into());
    let (exit, record) = pair.merged(None);
    let refusal = record["refusal"].as_str().unwrap();
    assert!(exit == 1 && refusal.contains("reads exit 1"), "{record}");
    assert!(!staged.exists());
}

#[test]
fn a_run_directory_that_is_a_unit_s_by_device_and_inode_under_another_path_is_refused() {
    let pair = Pair::golden();
    let given = Given {
        state: pair.run.path().to_owned(),
        units: vec![pair.units[0].path().to_owned()],
        bound_ppm: BOUND_PPM,
    };
    let user = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&given.state).unwrap());
    assert_eq!(
        prepared(&given, user, &super::merge::identity, &built),
        Ok(())
    );
    let paths = [&given.state, &given.units[0]].map(|dir| std::fs::canonicalize(dir).unwrap());
    assert_ne!(paths[0], paths[1]);
    let aliased = prepared(&given, user, &|_| Ok((7, 9)), &built);
    let refused = "KESTRIKE_CELL_STATE: the directory of a unit".to_owned();
    assert_eq!(aliased, Err(refused));
}

#[test]
fn a_record_whose_publication_fails_reads_exit_1_or_stands_no_longer() {
    let landed = Some(Put::Landed(std::io::ErrorKind::Other));
    let lost = Some(Put::Lost(std::io::ErrorKind::Other));
    for again in [true, false] {
        let pair = Pair::golden();
        let puts: &[Option<Put>] = match again {
            true => &[landed],
            false => &[landed, lost],
        };
        let failed = failing(&pair, false, puts, &[]);
        assert_eq!((failed.exit, failed.records), (1, 2), "{again}");
        assert_eq!(failed.printed["exit"], 1);
        assert!(failed.printed["samples_sha256"].is_null());
        let refusal = failed.printed["refusal"].as_str().unwrap();
        assert!(refusal.starts_with("cell-record: "), "{refusal}");
        assert_eq!(read_file(&pair, CELL_SAMPLES), None);
        assert_eq!(stored(&pair), again.then_some(failed.printed));
    }
}

#[test]
fn a_refusal_stands_ahead_of_the_failure_of_its_record_s_first_publication() {
    use std::io::Error;
    for samples_fail in [false, true] {
        let mut pair = Pair::golden();
        if !samples_fail {
            set(&mut pair, 1, "exit", 1.into());
        }
        let (run, units) = (
            pair.run.path(),
            [pair.units[0].path(), pair.units[1].path()],
        );
        let mut records = 0;
        let mut failing = |dir: &Path, name: &str, bytes: &[u8]| {
            if name != RECORD {
                return match samples_fail {
                    true => Err(Error::other("ahead of the rename")),
                    false => state::publish(dir, name, bytes),
                };
            }
            records += 1;
            let published = state::publish(dir, name, bytes);
            match records {
                1 => published.and_then(|()| Err(Error::other("behind the rename"))),
                _ => published,
            }
        };
        let (exit, printed) = merging_through(run, &units, None, &mut failing);
        assert_eq!((exit, records), (1, 2), "{printed}");
        let earlier = match samples_fail {
            true => "cell-samples: Other".to_owned(),
            false => format!("unit 2 {}: cell-record reads exit 1", units[1].display()),
        };
        let named = format!("{earlier}; cell-record: Other");
        assert_eq!(printed["refusal"], named.as_str());
        assert_eq!(read(run, CELL_SAMPLES), None);
        let stored = read(run, RECORD).map(|line| serde_json::from_str::<Value>(&line).unwrap());
        assert_eq!(stored, Some(printed));
    }
}

#[test]
fn the_read_refuses_a_list_of_no_unit() {
    let run = Scratch::new();
    let given = Given {
        state: run.path().to_owned(),
        units: Vec::new(),
        bound_ppm: BOUND_PPM,
    };
    let read = unlisted(read_units(&given, FILE_LIMIT, EXECUTABLE)).map(|(_, units)| units.len());
    assert_eq!(read, Err("KESTRIKE_CELL_UNITS names no unit".to_owned()));
}

fn golden_given(pair: &Pair) -> (Given, u32) {
    let given = Given {
        state: pair.run.path().to_owned(),
        units: (pair.units.iter())
            .map(|unit| unit.path().to_owned())
            .collect(),
        bound_ppm: BOUND_PPM,
    };
    let user = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&given.state).unwrap());
    (given, user)
}

#[test]
fn a_unit_whose_device_and_inode_are_unread_is_a_usage_refusal_that_names_the_unit() {
    use std::io::{Error, ErrorKind};
    let pair = Pair::golden();
    let (given, user) = golden_given(&pair);
    let second = given.units[1].clone();
    let failing = |kind: ErrorKind| {
        let second = second.clone();
        move |dir: &Path| match dir == second {
            true => Err(Error::from(kind)),
            false => super::merge::identity(dir),
        }
    };
    let absent = prepared(&given, user, &failing(ErrorKind::NotFound), &built);
    assert_eq!(absent, Ok(()));
    let unread = prepared(&given, user, &failing(ErrorKind::PermissionDenied), &built);
    let named = format!(
        "unit 2 {}: its device and inode: PermissionDenied",
        second.display()
    );
    assert_eq!(unread, Err(named));

    let run = pair.run.path();
    state::publish(&pair.run.anchored(), RECORD, earlier_record().as_bytes()).unwrap();
    let units = [pair.units[0].path(), pair.units[1].path()];
    let effects = Effects {
        built: &executable,
        placed: &failing(ErrorKind::PermissionDenied),
        lock: &mut OwnerLock::acquire,
        publish: &mut state::publish,
        remove: &mut state::remove,
        told: &mut super::merge::told,
    };
    let (exit, printed) = merging_with(run, &units, None, effects);
    assert_eq!((exit, printed), (2, Value::Null));
    assert_eq!(read(run, RECORD), Some(earlier_record()));
}

#[test]
fn a_run_directory_claimed_between_its_check_and_its_lock_is_a_usage_refusal_and_keeps_its_files() {
    let pair = Pair::golden();
    let run = pair.run.path();
    state::publish(&pair.run.anchored(), RECORD, earlier_record().as_bytes()).unwrap();
    state::publish(&pair.run.anchored(), CELL_SAMPLES, b"earlier samples\n").unwrap();
    let units = [pair.units[0].path(), pair.units[1].path()];
    let mut locked = 0;
    let mut claiming = |dir: &Path| {
        locked += 1;
        state::publish(dir, IDENTITY, b"claimed\n")?;
        OwnerLock::acquire(dir)
    };
    let effects = Effects {
        built: &executable,
        placed: &super::merge::identity,
        lock: &mut claiming,
        publish: &mut state::publish,
        remove: &mut state::remove,
        told: &mut super::merge::told,
    };
    let (exit, printed) = merging_with(run, &units, None, effects);
    assert_eq!((exit, printed, locked), (2, Value::Null, 1));
    assert_eq!(read(run, RECORD), Some(earlier_record()));
    let kept = read(run, CELL_SAMPLES);
    assert_eq!(kept.as_deref(), Some("earlier samples\n"));
}

#[test]
fn a_run_directory_given_through_a_link_under_another_spelling_is_a_usage_refusal_and_keeps_its_files()
 {
    for spelling in ["", "/", "/.", "/./"] {
        let (pair, side) = (Pair::golden(), private_scratch());
        let run = pair.run.path();
        state::publish(&pair.run.anchored(), RECORD, earlier_record().as_bytes()).unwrap();
        state::publish(&pair.run.anchored(), CELL_SAMPLES, b"earlier samples\n").unwrap();
        let link = side.path().join("run");
        std::os::unix::fs::symlink(run, &link).unwrap();
        let given = format!("{}{spelling}", link.display());
        let units = [pair.units[0].path(), pair.units[1].path()];
        let (exit, printed) = merging(Path::new(&given), &units, None);
        assert_eq!((exit, printed), (2, Value::Null), "{spelling:?}");
        let kept = (read(run, RECORD), read(run, CELL_SAMPLES));
        let earlier = (Some(earlier_record()), Some("earlier samples\n".to_owned()));
        assert_eq!(kept, earlier, "{spelling:?}");
    }
    let pair = Pair::golden();
    let given = format!("{}/.", pair.run.path().display());
    let units = [pair.units[0].path(), pair.units[1].path()];
    let (exit, record) = merging(Path::new(&given), &units, None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
}

/// A unit's samples file whose get ended `mismatched` is read with that row among its phase's rows and outside its hit bytes, as the same get written `error` is. A fill that reads `mismatched` is no row of the form.
#[test]
fn a_get_that_ended_mismatched_is_a_row_of_a_unit_s_samples_and_a_fill_that_did_is_none() {
    let golden = parts(SAMPLES, &header()).unwrap();
    let hit = "[7000000,7000004,7000284,\"get\",0,1048576,\"hit\"]\n";
    assert_eq!(SAMPLES.matches(hit).count(), 1);
    let written = |word: &str| SAMPLES.replacen(hit, &hit.replace("\"hit\"", word), 1);
    let figures = |parts: &[Part]| -> Vec<(u64, u64, u64)> {
        let figures = parts.iter();
        figures
            .map(|part| (part.rows, part.hit_bytes, part.fill_bytes))
            .collect()
    };
    let mut less = figures(&golden);
    less[1].1 -= 1_048_576;
    for word in ["\"mismatched\"", "\"error\""] {
        let read = parts(&written(word), &header()).unwrap();
        assert_eq!(figures(&read), less, "{word}");
    }
    let fill = "[6333333,6333627,6334517,\"fill\",8,1048576,\"acked\"]\n";
    assert_eq!(SAMPLES.matches(fill).count(), 1);
    let filled = SAMPLES.replacen(fill, &fill.replace("\"acked\"", "\"mismatched\""), 1);
    let unread = "the samples file holds no whole steady in its place".to_owned();
    assert_eq!(parts(&filled, &header()).map(drop), Err(unread));
}

#[test]
fn a_samples_line_of_4096_bytes_is_read_and_one_of_4097_bytes_is_refused() {
    let rest = &SAMPLES[SAMPLES.find('\n').unwrap()..];
    let at_limit = "h".repeat(super::samples::LINE_LIMIT);
    assert_eq!(at_limit.len(), 4096);
    let read = parts(&format!("{at_limit}{rest}"), &at_limit);
    assert_eq!(read.map(|parts| parts.len()), Ok(PHASES.len()));
    let past = "h".repeat(4097);
    let read = parts(&format!("{past}{rest}"), &past);
    let lacks = "the samples file lacks its record's header".to_owned();
    assert_eq!(read.map(|parts| parts.len()), Err(lacks));
}

#[test]
fn each_aggregation_refuses_a_list_of_no_unit() {
    let none = Err("KESTRIKE_CELL_UNITS names no unit".to_owned());
    assert_eq!(apart(&[]), none);
    assert_eq!(in_step(&[]), none);
    assert_eq!(merged(&[], FILE_LIMIT).map(drop), none);
    assert_eq!(summed(&[]).map(drop), none);
}

#[test]
fn a_record_whose_publication_fails_is_retracted_ahead_of_the_samples_file_s_removal() {
    let pair = Pair::golden();
    let (run, units) = (
        pair.run.path(),
        [pair.units[0].path(), pair.units[1].path()],
    );
    let (mut records, mut standing) = (0, None);
    let mut failing = |dir: &Path, name: &str, bytes: &[u8]| {
        if name != RECORD {
            return state::publish(dir, name, bytes);
        }
        records += 1;
        if records == 2 {
            standing = Some(read(dir, CELL_SAMPLES).is_some());
        }
        let published = state::publish(dir, name, bytes);
        match records {
            1 => published.and_then(|()| Err(std::io::Error::other("behind the rename"))),
            _ => published,
        }
    };
    let (exit, printed) = merging_through(run, &units, None, &mut failing);
    assert_eq!((exit, records), (1, 2), "{printed}");
    assert_eq!(standing, Some(true));
    assert_eq!(read(run, CELL_SAMPLES), None);
    let stored = read(run, RECORD).map(|line| serde_json::from_str::<Value>(&line).unwrap());
    assert_eq!(stored, Some(printed));
}

#[test]
fn a_record_refused_for_another_entry_at_its_staging_name_is_removed_and_not_published_again() {
    let pair = Pair::golden();
    let (run, units) = (
        pair.run.path(),
        [pair.units[0].path(), pair.units[1].path()],
    );
    let staging = run.join(format!("{RECORD}.tmp"));
    let mut records = 0;
    let mut colliding = |dir: &Path, name: &str, bytes: &[u8]| {
        if name == RECORD {
            records += 1;
            if records == 1 {
                std::fs::create_dir(dir.join(format!("{RECORD}.tmp"))).unwrap();
            }
        }
        state::publish(dir, name, bytes)
    };
    let (exit, printed) = merging_through(run, &units, None, &mut colliding);
    assert_eq!((exit, records), (1, 1), "{printed}");
    assert_eq!(
        printed["refusal"],
        format!("{RECORD}: AlreadyExists").as_str()
    );
    assert!(staging.is_dir());
    assert_eq!(read(run, RECORD), None);
    assert_eq!(read(run, CELL_SAMPLES), None);
}

#[test]
fn a_merge_clears_and_publishes_in_the_locked_directory_behind_a_re_pointed_state_path() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let pair = Pair::golden();
    let (run, units) = (
        pair.run.path(),
        [pair.units[0].path(), pair.units[1].path()],
    );
    let aside = run.with_extension("aside");
    let (path, moved) = (run.to_owned(), aside.clone());
    let mut re_pointing = move |state: &Path| {
        let lock = OwnerLock::acquire(state)?;
        std::fs::rename(&path, &moved)?;
        std::fs::create_dir(&path)?;
        std::fs::write(path.join(RECORD), b"the stand-in's record")?;
        std::fs::write(path.join(CELL_SAMPLES), b"the stand-in's samples")?;
        Ok(lock)
    };
    let effects = Effects {
        built: &executable,
        placed: &super::merge::identity,
        lock: &mut re_pointing,
        publish: &mut state::publish,
        remove: &mut state::remove,
        told: &mut super::merge::told,
    };
    let (_exit, _printed) = merging_with(run, &units, None, effects);
    let stand_in = (read(run, RECORD), read(run, CELL_SAMPLES));
    let locked = read(&aside, RECORD).is_some();
    std::fs::remove_dir_all(run).unwrap();
    std::fs::rename(&aside, run).unwrap();
    assert_eq!(
        stand_in,
        (
            Some("the stand-in's record".to_owned()),
            Some("the stand-in's samples".to_owned())
        )
    );
    assert!(locked, "the merge's record stands in the locked directory");
}

#[test]
fn a_merge_reads_a_unit_from_the_directory_its_lock_holds_behind_a_re_pointed_unit_path() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let pair = Pair::golden();
    let (run, units) = (
        pair.run.path(),
        [pair.units[0].path(), pair.units[1].path()],
    );
    let whole = merging_through(run, &units, None, &mut state::publish);
    let (unit, aside) = (units[0].to_owned(), units[0].with_extension("aside"));
    let (path, moved) = (unit.clone(), aside.clone());
    super::merge::UNIT_LOCKED.set(Some(Box::new(move || {
        std::fs::rename(&path, &moved).unwrap();
        std::fs::create_dir(&path).unwrap();
    })));
    let again = merging_through(run, &units, None, &mut state::publish);
    let re_pointed = super::merge::UNIT_LOCKED.take().is_none();
    std::fs::remove_dir_all(&unit).unwrap();
    std::fs::rename(&aside, &unit).unwrap();
    assert!(re_pointed, "the premise: the unit's path was re-pointed");
    assert_eq!(whole.0, 0, "the control: the units merge");
    assert_eq!(
        again, whole,
        "the unit is read from the directory its lock holds"
    );
}

#[test]
fn a_record_or_samples_file_replaced_behind_its_rename_is_neither_published_again_nor_removed() {
    for replaced in [RECORD, CELL_SAMPLES] {
        let pair = Pair::golden();
        let mut puts = 0;
        let mut replacing = |dir: &Path, name: &str, bytes: &[u8]| {
            (name == replaced).then(|| {
                puts += 1;
                published_under_another(dir, name, bytes).0
            })
        };
        let (exit, printed, notes) = retiring(&pair, &mut replacing);
        assert_eq!((exit, puts), (1, 1), "{replaced}: {printed}");
        assert!(
            read_file(&pair, CELL_SAMPLES).is_some(),
            "{replaced}: the samples file stays: the other writer's, or the merge's beside that writer's record"
        );
        let mut expected = vec![format!("{replaced}: {KEPT}")];
        expected.extend((replaced == RECORD).then(|| SAMPLES_NAMED.to_owned()));
        assert_eq!(notes, expected);
    }
}

#[test]
fn a_record_replaced_behind_its_rename_whose_removal_fails_keeps_its_samples_file() {
    use std::cell::Cell;
    use std::io::{Error, ErrorKind};
    let pair = Pair::golden();
    let (run, units) = (
        pair.run.path(),
        [pair.units[0].path(), pair.units[1].path()],
    );
    let other = run.join("another-file");
    std::fs::write(&other, b"").unwrap();
    let other = std::fs::File::open(&other).unwrap();
    let (publishing, mut puts) = (Cell::new(false), 0);
    let mut replacing = |dir: &Path, name: &str, bytes: &[u8]| {
        publishing.set(true);
        if name != RECORD {
            return state::publish(dir, name, bytes);
        }
        puts += 1;
        state::publish(dir, name, bytes)?;
        state::installed(&dir.join(name), &other)
    };
    let mut removals = Vec::new();
    let mut kept = |dir: &Path, name: &str| {
        if publishing.get() {
            removals.push(name.to_owned());
        }
        match publishing.get() && name == RECORD {
            true => Err(Error::from(ErrorKind::PermissionDenied)),
            false => state::remove(dir, name),
        }
    };
    let effects = Effects {
        built: &executable,
        placed: &super::merge::identity,
        lock: &mut OwnerLock::acquire,
        publish: &mut replacing,
        remove: &mut kept,
        told: &mut super::merge::told,
    };
    let (exit, printed) = merging_with(run, &units, None, effects);
    assert_eq!((exit, puts), (1, 1), "{printed}");
    assert_eq!(printed["exit"], json!(1));
    assert_eq!(removals, [RECORD]);
    let stored = read(run, RECORD).map(|line| serde_json::from_str::<Value>(&line).unwrap());
    assert_eq!(
        stored.map(|stored| stored["exit"].clone()),
        Some(json!(0)),
        "the premise: the record that stands is the exit 0 line of the one publication"
    );
    assert_eq!(
        read(run, CELL_SAMPLES).as_deref(),
        Some(MERGED),
        "the samples file stays beside a record that is not the exit 1 line"
    );
}

#[test]
fn a_removal_that_fails_behind_a_failed_publication_is_named_in_the_refusal() {
    use std::cell::Cell;
    use std::io::{Error, ErrorKind};
    for failed in [CELL_SAMPLES, RECORD] {
        let pair = Pair::golden();
        let (run, units) = (
            pair.run.path(),
            [pair.units[0].path(), pair.units[1].path()],
        );
        let (publishing, mut failures) = (Cell::new(false), 0);
        let mut failing = |dir: &Path, name: &str, bytes: &[u8]| {
            publishing.set(true);
            if name != failed {
                return state::publish(dir, name, bytes);
            }
            failures += 1;
            match failures {
                1 => state::publish(dir, name, bytes)
                    .and_then(|()| Err(Error::other("behind the rename"))),
                _ => Err(Error::other("ahead of the rename")),
            }
        };
        let mut removals = Vec::new();
        let mut kept = |dir: &Path, name: &str| {
            if publishing.get() {
                removals.push(name.to_owned());
            }
            match publishing.get() && name == failed {
                true => Err(Error::from(ErrorKind::PermissionDenied)),
                false => state::remove(dir, name),
            }
        };
        let effects = Effects {
            built: &executable,
            placed: &super::merge::identity,
            lock: &mut OwnerLock::acquire,
            publish: &mut failing,
            remove: &mut kept,
            told: &mut super::merge::told,
        };
        let (exit, printed) = merging_with(run, &units, None, effects);
        assert_eq!((exit, &printed["exit"]), (1, &json!(1)), "{printed}");
        let named = format!("{failed}: Other; {failed}: its removal failed: PermissionDenied");
        assert_eq!(printed["refusal"], named.as_str());
        assert!(printed["samples_sha256"].is_null());
        assert_eq!(removals, [failed]);
        let stored = read(run, RECORD).map(|line| serde_json::from_str::<Value>(&line).unwrap());
        match failed == RECORD {
            true => {
                assert_eq!(stored.map(|stored| stored["exit"].clone()), Some(json!(0)));
                assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(MERGED));
            }
            false => {
                assert_eq!(stored, Some(printed));
                assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(MERGED));
            }
        }
    }
}

#[test]
fn a_samples_file_that_lands_behind_a_failed_publication_is_removed_ahead_of_the_record_s_write() {
    let pair = Pair::golden();
    let (run, units) = (
        pair.run.path(),
        [pair.units[0].path(), pair.units[1].path()],
    );
    let mut seen = Vec::new();
    let mut landing = |dir: &Path, name: &str, bytes: &[u8]| {
        let published = state::publish(dir, name, bytes);
        seen.push((name.to_owned(), read(dir, CELL_SAMPLES)));
        match name == CELL_SAMPLES {
            true => published.and_then(|()| Err(std::io::Error::other("behind the rename"))),
            false => published,
        }
    };
    let (exit, printed) = merging_through(run, &units, None, &mut landing);
    let landed = (CELL_SAMPLES.to_owned(), Some(MERGED.to_owned()));
    assert_eq!(seen, [landed, (RECORD.to_owned(), None)]);
    let read_back = (&printed["samples_sha256"], &printed["refusal"]);
    assert_eq!(exit, 1, "{printed}");
    assert_eq!(read_back, (&Value::Null, &json!("cell-samples: Other")));
    assert_eq!(read(run, CELL_SAMPLES), None);
    let stored = read(run, RECORD).map(|line| serde_json::from_str::<Value>(&line).unwrap());
    assert_eq!(stored.as_ref(), Some(&printed));
    let phases = printed["phases"].as_array().unwrap();
    assert_eq!(phases.len(), PHASES.len(), "{printed}");
    let (exit, again) = pair.merged(None);
    let read_back = (exit, &again["refusal"]);
    let why = "the record of exit 1 and five phases is a merge's";
    assert_eq!(read_back, (0, &Value::Null), "{why}: {again}");
    assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(MERGED));
    assert_eq!(again["phases"], printed["phases"]);
}

fn form_refused(key: &str, value: Value) -> String {
    let mut pair = Pair::golden();
    set(&mut pair, 0, key, value.clone());
    set(&mut pair, 1, key, value);
    let refusal = refused(&pair, None);
    assert!(refusal.starts_with("unit 1 "), "{key}: {refusal}");
    refusal
}

fn another(stated: &str) -> String {
    format!(
        "cell-record is of another executable ({stated}) than the one that runs the merge ({EXECUTABLE})"
    )
}

#[test]
fn a_unit_of_another_executable_than_the_merge_s_is_refused_ahead_of_the_build_s_bounds() {
    let digest = "1".repeat(64);
    let units_of = |pair: &mut Pair, digest: &str| {
        for at in 0..2 {
            set(pair, at, "executable_sha256", digest.into());
        }
    };
    let mut pair = Pair::golden();
    set(&mut pair, 1, "executable_sha256", digest.as_str().into());
    let refusal = refused(&pair, None);
    let second = refusal.starts_with("unit 2 ") && refusal.ends_with(&another(&digest));
    assert!(second, "{refusal}");
    drop(pair);

    // The merge reports an executable_sha256 mismatch before it reports the defect introduced by each case.
    let mut shape = shape("a", u64::from(MAX_READ_AHEAD) + 1);
    shape["read_ops"] = 1_250_000.into();
    let later: [(&str, Value); 4] = [
        ("shape", shape),
        ("made", 1.into()),
        ("exit", 1.into()),
        ("form", (super::owner::FORM + 1).into()),
    ];
    for (key, value) in later {
        let mut pair = Pair::golden();
        for at in 0..2 {
            set(&mut pair, at, key, value.clone());
        }
        let refusal = refused(&pair, None);
        assert!(!refusal.contains("another executable"), "{key}: {refusal}");
        units_of(&mut pair, &digest);
        let refusal = refused(&pair, None);
        let first = refusal.starts_with("unit 1 ") && refusal.ends_with(&another(&digest));
        assert!(first, "{key}: {refusal}");
    }

    let merging_as = |pair: &Pair, built: &dyn Fn() -> std::io::Result<String>| {
        let effects = Effects {
            built,
            placed: &super::merge::identity,
            lock: &mut OwnerLock::acquire,
            publish: &mut state::publish,
            remove: &mut state::remove,
            told: &mut super::merge::told,
        };
        let units = [pair.units[0].path(), pair.units[1].path()];
        merging_with(pair.run.path(), &units, None, effects)
    };
    let mut pair = Pair::golden();
    units_of(&mut pair, &digest);
    let (exit, record) = merging_as(&pair, &|| Ok(digest.clone()));
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["executable_sha256"], digest.as_str());
    let denied = || Err(std::io::ErrorKind::PermissionDenied.into());
    let (exit, record) = merging_as(&pair, &denied);
    assert_eq!((exit, record), (2, Value::Null));
    let (exit, record) = merging_as(&pair, &executable);
    assert_eq!((exit, record), (2, Value::Null));
    let stood = read_file(&pair, RECORD).map(|line| serde_json::from_str::<Value>(&line).unwrap());
    assert_eq!(
        stood.map(|record| record["executable_sha256"].clone()),
        Some(digest.as_str().into())
    );
    for name in [RECORD, CELL_SAMPLES] {
        state::remove(pair.run.path(), name).unwrap();
    }
    let (exit, record) = merging_as(&pair, &denied);
    let unread = "the executable that runs the merge: PermissionDenied";
    assert_eq!((exit, &record["refusal"]), (1, &json!(unread)), "{record}");
    assert_eq!(record["units"], json!([]));
    assert_eq!(read_file(&pair, CELL_SAMPLES), None);
    drop(pair);

    let reads = std::cell::Cell::new(0);
    let counted = || {
        reads.set(reads.get() + 1);
        Ok(EXECUTABLE.to_owned())
    };
    let pair = Pair::golden();
    let wide = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(pair.units[0].path(), wide).unwrap();
    let (exit, record) = merging_as(&pair, &counted);
    let refusal = record["refusal"].as_str().unwrap();
    assert!(exit == 1 && refusal.starts_with("unit 1 "), "{record}");
    assert_eq!(reads.get(), 0, "{record}");
    drop(pair);
    let (exit, record) = merging_as(&Pair::golden(), &counted);
    assert_eq!((exit, reads.get()), (0, 1), "{record}");
}

#[test]
fn the_digest_of_an_executable_whose_path_is_removed_is_the_sha_256_of_the_running_image() {
    use std::os::fd::AsRawFd;
    const CASE: &str = "storage::device::spdk::hardware_tests::cell::merge_tests::the_digest_of_an_executable_whose_path_is_removed_is_the_sha_256_of_the_running_image";
    const DIGEST: &str = "KESTRIKE_CELL_CASE_DIGEST";
    if let Some(expected) = std::env::var_os(DIGEST) {
        let started_from = std::env::current_exe().unwrap();
        assert!(
            !started_from.exists(),
            "premise: the image's pathname is removed: {started_from:?}"
        );
        let built = super::tools::built().unwrap();
        assert_eq!(std::ffi::OsString::from(built), expected);
        return;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let mut image = super::tools::memory_file(super::tools::anonymous).unwrap();
    let mut digest = <sha2::Sha256 as sha2::Digest>::new();
    crate::exact_child::executable_blocks(|block| {
        sha2::Digest::update(&mut digest, block);
        image.write_all(block).unwrap();
    })
    .unwrap();
    let digest = sha2::Digest::finalize(digest);
    let expected: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut command = std::process::Command::new(format!("/proc/self/fd/{}", image.as_raw_fd()));
    command
        .args(["--exact", CASE, "--test-threads=1"])
        .env(DIGEST, expected)
        .stderr(std::fs::File::create_new(scratch.path().join("stderr")).unwrap());
    let limit = std::time::Duration::from_secs(120);
    let ran = super::units_tests::ran_within("the copy", command, true, limit);
    drop(image);
    let said = std::fs::read_to_string(scratch.path().join("stderr")).unwrap();
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(passed, "{status:?}\n{printed}\n{said}");
}

#[test]
fn a_descriptor_in_another_access_mode_than_writing_is_no_standard_output_of_the_merge() {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let opened = |read: bool, write: bool| {
        let mut options = std::fs::OpenOptions::new();
        let file = options.read(read).write(write).open("/dev/null");
        OwnedFd::from(file.unwrap())
    };
    let checked = |descriptor: &OwnedFd| super::merge::writable(descriptor.as_raw_fd());
    let unwritable = Err("standard output is not open for writing".to_owned());
    assert_eq!(checked(&opened(true, false)), unwritable);
    assert_eq!(checked(&opened(false, true)), Ok(()));
    assert_eq!(checked(&opened(true, true)), Ok(()));
    // SAFETY: the path is a NUL-terminated literal, and access mode 3 opens the file for neither reads nor
    // writes.
    let neither = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_ACCMODE) };
    assert!(neither >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `open` returned `neither` to this caller alone.
    let neither = unsafe { OwnedFd::from_raw_fd(neither) };
    assert_eq!(checked(&neither), unwritable);
    // The test assumes `libc::c_int::MAX` is an invalid descriptor.
    let closed = super::merge::writable(libc::c_int::MAX).unwrap_err();
    assert!(
        closed.starts_with("standard output is unread: "),
        "{closed}"
    );
}

pub(crate) const STARTED: &str = "storage::device::spdk::hardware_tests::cell::merge_tests::a_merge_started_with_an_unwritable_standard_output_is_refused_and_one_started_with_it_closed_prints_to_dev_null";

fn merge_started(
    run: &Path,
    units: [&Path; 2],
    said: &Path,
    (out, limited): (Option<std::fs::File>, bool),
) -> (Result<i32, Option<i32>>, String) {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Command;
    let joined = units.map(|unit| unit.to_str().unwrap()).join(":");
    let words = [
        "--exact",
        "storage::device::spdk::hardware_tests::cell::merge::merge",
        "--test-threads=1",
        "--ignored",
        "--nocapture",
    ];
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(words)
        .env("KESTRIKE_CELL_STATE", run)
        .env("KESTRIKE_CELL_UNITS", joined)
        .env_remove("KESTRIKE_CELL_GENERATOR_PPM")
        .stderr(std::fs::File::create_new(said).unwrap());
    let held = out.as_ref().map(std::os::fd::AsRawFd::as_raw_fd);
    // SAFETY: the closure runs in the forked child ahead of its exec and makes async-signal-safe calls alone:
    // `dup2` of `held`, which `out` keeps open until `ran` returns, or `close`, then `signal`, the calls of
    // `masked`, and `setrlimit`, whose `none` lives through the call.
    unsafe {
        command.pre_exec(move || {
            let placed = match held {
                Some(held) => libc::dup2(held, libc::STDOUT_FILENO),
                None => libc::close(libc::STDOUT_FILENO),
            };
            if placed == -1 {
                return Err(std::io::Error::last_os_error());
            }
            if !limited {
                return Ok(());
            }
            if libc::signal(libc::SIGXFSZ, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(std::io::Error::last_os_error());
            }
            super::tools_tests::masked(libc::SIG_UNBLOCK, libc::SIGXFSZ)?;
            let none = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            match libc::setrlimit(libc::RLIMIT_FSIZE, &raw const none) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        })
    };
    let limit = std::time::Duration::from_secs(120);
    let ran = super::units_tests::ran_within("the merge", command, false, limit);
    drop(out);
    let (status, _) = ran.unwrap_or_else(|ran| panic!("{}", String::from(ran)));
    let ending = status.code().ok_or(status.signal());
    (ending, std::fs::read_to_string(said).unwrap())
}

#[test]
fn a_merge_started_with_an_unwritable_standard_output_is_refused_and_one_started_with_it_closed_prints_to_dev_null()
 {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let mut pair = Pair::golden();
    let built = super::tools::built().unwrap();
    for at in 0..2 {
        set(&mut pair, at, "executable_sha256", built.as_str().into());
    }
    let Pair {
        run: owned,
        units,
        quiet,
        ..
    } = pair;
    drop(quiet);
    let (run, units) = (owned.path(), [units[0].path(), units[1].path()]);
    let scratch = Scratch::new();
    let at = |name: &str| scratch.path().join(name);
    let stored = || {
        let line = read(run, RECORD)?;
        let record: Value = serde_json::from_str(&line).unwrap();
        Some((line, record["exit"].clone(), record["refusal"].clone()))
    };

    let (earlier, stale) = (earlier_record(), "an earlier merge's samples\n");
    state::publish(&owned.anchored(), RECORD, earlier.as_bytes()).unwrap();
    state::publish(&owned.anchored(), CELL_SAMPLES, stale.as_bytes()).unwrap();
    let entries = || {
        let entries = std::fs::read_dir(run).unwrap();
        let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = entries();
    let reading = std::fs::File::open("/dev/null").unwrap();
    let (exit, said) = merge_started(run, units, &at("refused"), (Some(reading), false));
    assert_eq!(exit, Ok(2), "{said}");
    let named = said.starts_with("merge: standard output is not open for writing\n");
    assert!(named, "{said}");
    assert_eq!(read(run, RECORD).as_ref(), Some(&earlier));
    assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(stale));
    assert_eq!(entries(), before);

    let reading = std::fs::File::open("/dev/null").unwrap();
    let (exit, said) = merge_started(run, units, &at("limited"), (Some(reading), true));
    let limited = if cfg!(kestrike_tsan) {
        Err(Some(libc::SIGXFSZ))
    } else {
        Ok(2)
    };
    assert_eq!((exit, said.as_str()), (limited, ""));
    assert_eq!(read(run, RECORD), Some(earlier));
    assert_eq!(entries(), before);

    let (exit, said) = merge_started(run, units, &at("closed"), (None, false));
    assert_eq!(exit, Ok(0), "{said}");
    let (_, exit, refusal) = stored().unwrap();
    assert_eq!((exit, refusal), (json!(0), Value::Null));
    assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(MERGED));
    let usage = super::merge::USAGE.replace('\n', " ");
    let stated = "A standard output that is closed when the merge starts reaches the merge as /dev/null, \
                  which the Rust runtime opens in the place of a closed standard descriptor: the merge prints \
                  RECORD there, as under >/dev/null.";
    assert!(usage.contains(stated));

    let printed = at("printed");
    let writing = std::fs::File::create_new(&printed).unwrap();
    let (exit, said) = merge_started(run, units, &at("merged"), (Some(writing), false));
    assert_eq!(exit, Ok(0), "{said}");
    let printed = std::fs::read_to_string(&printed).unwrap();
    let mut lines = printed.lines();
    let line = lines.find_map(|line| line.strip_prefix("RECORD ")).unwrap();
    let (line, exit, refusal) = (format!("{line}\n"), json!(0), Value::Null);
    assert_eq!(stored(), Some((line, exit, refusal)));
    assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(MERGED));
}

#[test]
fn a_record_of_exit_0_beside_a_failure_mark_is_refused() {
    let marked = "cell-record reads exit 0 beside a failure";
    for key in [
        "cut",
        "teardown",
        "unstopped",
        "release",
        "judge",
        "limit",
        "unsynced",
    ] {
        let refusal = form_refused(key, "a failure".into());
        assert!(refusal.ends_with(marked), "{key}: {refusal}");
    }
    let refusal = form_refused("kernel_read", Value::Null);
    assert!(refusal.ends_with(marked), "{refusal}");
    let mut pair = Pair::golden();
    for at in 0..2 {
        let (dir, record) = pair.unit(at);
        record.as_object_mut().unwrap().remove("judge");
        rewritten(dir, record);
    }
    let refusal = refused(&pair, None);
    let other = "cell-record is not of the form the measure command writes";
    assert!(refusal.ends_with(other), "{refusal}");
}

#[test]
fn a_generator_whose_share_its_members_or_its_samples_do_not_state_is_refused() {
    let unstated = "cell-record holds a generator whose share_ppm its members do not state";
    let changed = |key: &str, by: i64| {
        let mut figures = share(1000);
        let value = figures[key].as_u64().unwrap().checked_add_signed(by);
        figures[key] = value.unwrap().into();
        figures
    };
    for (key, by) in [
        ("share_ppm", 1),
        ("share_ppm", -1),
        ("pattern_bytes", 1),
        ("compared_bytes", -1),
        ("hit_bytes", 1),
    ] {
        let refusal = form_refused("generator", changed(key, by));
        assert!(refusal.ends_with(unstated), "{key} {by}: {refusal}");
    }
    let mut short = share(1000);
    short.as_object_mut().unwrap().remove("compared_bytes");
    let refusal = form_refused("generator", short);
    let formed = "cell-record is not of the form the measure command writes";
    assert!(refusal.ends_with(formed), "{refusal}");
    let mut idle = share(1000);
    (idle["pattern_us"], idle["share_ppm"]) = (0.into(), 0.into());
    let refusal = form_refused("generator", idle);
    assert!(refusal.ends_with(unstated), "{refusal}");

    let (hit_bytes, span_us) = saturation();
    let other = "cell-record holds a generator of another span_us or hit_bytes than its samples' \
                 saturation";
    for (hit_bytes, span_us) in [(hit_bytes - 1, span_us), (hit_bytes, 2 * span_us)] {
        let figures = json!({
            "pattern_bytes": PATTERN_BYTES,
            "pattern_us": 1,
            "hit_bytes": hit_bytes,
            "compared_bytes": hit_bytes,
            "span_us": span_us,
            "share_ppm": share_ppm(hit_bytes, 1, span_us).unwrap(),
        });
        let refusal = form_refused("generator", figures);
        assert!(refusal.ends_with(other), "{hit_bytes} {span_us}: {refusal}");
    }
}

#[test]
fn a_record_or_identity_member_of_another_form_than_the_measure_command_writes_is_refused() {
    let other = "cell-record is not of the form the measure command writes";
    let members: [(&str, Value); 11] = [
        ("run", "made run".into()),
        ("run", "r".repeat(65).into()),
        ("kind", "Made".into()),
        ("class", "other".into()),
        ("commit", "1".repeat(39).into()),
        ("commit", "G".repeat(40).into()),
        ("workload_sha256", "A".repeat(64).into()),
        ("samples_sha256", "a".repeat(63).into()),
        ("tools_sha256", 7.into()),
        ("cycle", "0".into()),
        ("seed", Value::Null),
    ];
    for (key, value) in members {
        let refusal = form_refused(key, value.clone());
        assert!(refusal.ends_with(other), "{key} {value}: {refusal}");
    }
    let other = "cell-identity is not of the form the measure command writes";
    for bytes in [json!(4097), json!(0), json!("4096")] {
        let pair = Pair::golden();
        let dir = pair.units[1].path();
        let mut identity: Value = serde_json::from_str(&read(dir, IDENTITY).unwrap()).unwrap();
        identity["bytes"] = bytes.clone();
        state::publish(
            &pair.units[1].anchored(),
            IDENTITY,
            format!("{identity}\n").as_bytes(),
        )
        .unwrap();
        let refusal = refused(&pair, None);
        let named = refusal.starts_with("unit 2 ") && refusal.ends_with(other);
        assert!(named, "{bytes}: {refusal}");
    }
}

#[test]
fn an_owner_cpu_at_the_driver_s_bound_or_a_recovery_count_outside_the_set_is_refused() {
    let bound = u64::from(spdk_sys::RTE_MAX_LCORE);
    let most = crate::storage::MAX_CPUS as u64;
    let unnamed = "cell-identity or cell-record names no device or owner CPU";
    for cpus in [
        json!({"owner": bound, "recovery": 1}),
        json!({"owner": 0, "recovery": 0}),
        json!({"owner": 0, "recovery": most}),
    ] {
        let refusal = form_refused("cpus", cpus.clone());
        assert!(refusal.ends_with(unnamed), "{cpus}: {refusal}");
    }
    let formed = "cell-record is not of the form the measure command writes";
    for cpus in [
        json!({"owner": 0}),
        json!({"owner": 0, "recovery": 1, "other": 1}),
        json!({"owner": "0", "recovery": 1}),
    ] {
        let refusal = form_refused("cpus", cpus.clone());
        assert!(refusal.ends_with(formed), "{cpus}: {refusal}");
    }
    let mut pair = Pair::golden();
    set(
        &mut pair,
        0,
        "cpus",
        json!({"owner": bound - 1, "recovery": most - 1}),
    );
    let (exit, record) = pair.merged(None);
    assert_eq!(exit, 0, "{record}");
}

#[test]
fn a_unit_whose_arena_or_storage_lies_off_the_node_of_its_owner_s_cpu_is_refused() {
    let unnamed = format!("cell-record {}", super::merge::OFF_NODE);
    assert_eq!(
        unnamed,
        "cell-record states an arena_node or a storage_node other than the memory node of its cpus, which reads 0 where they state none"
    );
    let placed = |node: Value, arena: u64, storage: u64| json!({"owner": 0, "recovery": 1, "node": node, "arena_node": arena, "storage_node": storage});
    for cpus in [
        placed(json!(1), 0, 1),
        placed(json!(1), 1, 0),
        placed(Value::Null, 1, 1),
    ] {
        let refusal = form_refused("cpus", cpus.clone());
        assert!(refusal.ends_with(&unnamed), "{cpus}: {refusal}");
    }
    let bound = u64::from(spdk_sys::RTE_MAX_LCORE);
    let both =
        json!({"owner": bound, "recovery": 1, "node": 1, "arena_node": 0, "storage_node": 0});
    let refusal = form_refused("cpus", both);
    let counted = "cell-identity or cell-record names no device or owner CPU";
    assert!(refusal.ends_with(counted), "{refusal}");
    for cpus in [placed(json!(1), 1, 1), placed(Value::Null, 0, 0)] {
        let mut pair = Pair::golden();
        set(&mut pair, 0, "cpus", cpus.clone());
        let (exit, record) = pair.merged(None);
        assert_eq!(exit, 0, "{cpus}: {record}");
        assert_eq!(record["units"][0]["cpus"], cpus);
    }
}

#[test]
fn a_unit_s_hugepages_outside_its_own_arena_share_and_free_count_are_refused() {
    let other = "cell-record holds hugepages of another form";
    for pages in [
        json!({"share": 4, "arena": 5, "free": 100}),
        json!({"share": 4, "arena": 3, "free": 3}),
        json!({"share": 0, "arena": 0, "free": 9}),
        json!({"share": 4, "arena": 0, "free": 8}),
    ] {
        let refusal = form_refused("hugepages", pages.clone());
        assert!(refusal.ends_with(other), "{pages}: {refusal}");
    }
    let formed = "cell-record is not of the form the measure command writes";
    for pages in [
        json!({"share": 4, "arena": 3, "free": 100, "other": 1}),
        json!({"share": 4, "arena": 3, "free": "100"}),
        json!({"share": 4}),
    ] {
        let refusal = form_refused("hugepages", pages.clone());
        assert!(refusal.ends_with(formed), "{pages}: {refusal}");
    }
    let mut pair = Pair::golden();
    let pages = json!({"share": 4, "arena": 1, "free": 8});
    set(&mut pair, 0, "hugepages", pages.clone());
    set(&mut pair, 1, "hugepages", pages);
    let (exit, record) = pair.merged(None);
    assert_eq!(exit, 0, "{record}");
    let pages = json!({"share": 4, "arena": 4, "free": 8});
    set(&mut pair, 0, "hugepages", pages.clone());
    set(&mut pair, 1, "hugepages", pages);
    let (exit, record) = pair.merged(None);
    assert_eq!(exit, 0, "{record}");
}

#[test]
fn a_shape_that_lacks_a_member_or_holds_one_past_its_type_is_refused_in_every_unit() {
    let other = "cell-record is not of the form the measure command writes";
    let changed = |change: fn(&mut serde_json::Map<String, Value>)| {
        let mut shape = shape("a", 0);
        change(shape.as_object_mut().unwrap());
        shape
    };
    let shapes = [
        changed(|shape| drop(shape.remove("table_depth"))),
        changed(|shape| drop(shape.insert("read_ahead".to_owned(), 256.into()))),
        changed(|shape| drop(shape.insert("table_depth".to_owned(), 65_536.into()))),
        changed(|shape| drop(shape.insert("read_ops".to_owned(), "2".into()))),
        changed(|shape| drop(shape.insert("other".to_owned(), 1.into()))),
        changed(|shape| drop(shape.insert("sha256".to_owned(), "0".into()))),
        changed(|shape| drop(shape.remove("sha256"))),
        json!("shape"),
        json!({"sha256": "0"}),
    ];
    for shape in shapes {
        let refusal = form_refused("shape", shape.clone());
        assert!(refusal.ends_with(other), "{shape}: {refusal}");
    }
}

struct Tally {
    begin_us: u64,
    command_us: Option<u64>,
    end_us: u64,
    rows: Vec<String>,
    hit_bytes: u64,
    fill_bytes: u64,
}

fn tallied(text: &str) -> Vec<Tally> {
    let mut phases: Vec<Tally> = Vec::new();
    for line in text.lines().skip(1) {
        let value: Value = serde_json::from_str(line).unwrap();
        let read = |key: &str| value.get(key).and_then(Value::as_u64);
        match (value.as_array(), read("begin_us"), read("end_us")) {
            (Some(row), ..) => {
                let phase = phases.last_mut().unwrap();
                let bytes = row[5].as_u64().unwrap();
                match (row[3].as_str().unwrap(), row[6].as_str().unwrap()) {
                    ("get", "hit") => phase.hit_bytes += bytes,
                    ("fill", "acked") => phase.fill_bytes += bytes,
                    _ => {}
                }
                phase.rows.push(format!("{line}\n"));
            }
            (None, Some(begin_us), _) => phases.push(Tally {
                begin_us,
                command_us: read("command_us"),
                end_us: begin_us,
                rows: Vec::new(),
                hit_bytes: 0,
                fill_bytes: 0,
            }),
            (None, None, Some(end_us)) => phases.last_mut().unwrap().end_us = end_us,
            _ => panic!("{line}"),
        }
    }
    phases
}

fn expected(texts: &[&str]) -> String {
    let each: Vec<Vec<Tally>> = texts.iter().map(|text| tallied(text)).collect();
    let mut merged = format!("{}\n", texts[0].lines().next().unwrap());
    for (k, phase) in PHASES.iter().enumerate() {
        let of = || each.iter().map(|phases| &phases[k]);
        let begin_us = of().map(|unit| unit.begin_us).min().unwrap();
        let command = of().filter_map(|unit| unit.command_us).min();
        let command = command.map_or(String::new(), |at| format!(",\"command_us\":{at}"));
        let end_us = of().map(|unit| unit.end_us).max().unwrap();
        merged += &format!("{{\"phase\":\"{phase}\",\"begin_us\":{begin_us}{command}}}\n");
        of().for_each(|unit| merged += &unit.rows.concat());
        merged += &format!("{{\"phase\":\"{phase}\",\"end_us\":{end_us}}}\n");
    }
    merged
}

fn stated(record: &Value, texts: &[&str]) {
    let each: Vec<Vec<Tally>> = texts.iter().map(|text| tallied(text)).collect();
    for (k, phase) in PHASES.iter().enumerate() {
        let entry = &record["phases"][k];
        assert_eq!(entry["phase"], *phase);
        let of = || each.iter().map(|phases| &phases[k]);
        let mut sums = [0; 3];
        for (unit, tally) in of().enumerate() {
            let figures = [tally.rows.len() as u64, tally.hit_bytes, tally.fill_bytes];
            let own = &entry["units"][unit];
            let read = ["begin_us", "end_us", "rows", "hit_bytes", "fill_bytes"]
                .map(|key| own[key].as_u64());
            let [rows, hit_bytes, fill_bytes] = figures;
            let held = [tally.begin_us, tally.end_us, rows, hit_bytes, fill_bytes].map(Some);
            assert_eq!(read, held, "{phase} of unit {}", unit + 1);
            sums = [sums[0] + rows, sums[1] + hit_bytes, sums[2] + fill_bytes];
        }
        let units = entry["units"].as_array().unwrap();
        assert_eq!(units.len(), texts.len(), "{phase}");
        let read = ["rows", "hit_bytes", "fill_bytes"].map(|key| entry[key].as_u64());
        assert_eq!(read, sums.map(Some), "{phase}");
        let span = (
            of().map(|unit| unit.begin_us).min(),
            of().filter_map(|unit| unit.command_us).min(),
            of().map(|unit| unit.end_us).max(),
        );
        let read = ["begin_us", "command_us", "end_us"].map(|key| entry[key].as_u64());
        assert_eq!((read[0], read[1], read[2]), span, "{phase}");
    }
}

fn retimed(text: &str, phase: &str, key: &str, at: u64) -> String {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut value: Value = serde_json::from_str(line).unwrap();
        let named = value.get("phase").and_then(Value::as_str) == Some(phase);
        let line = match named && value.get(key).is_some() {
            true => {
                value[key] = at.into();
                line_of(&value)
            }
            false => line.to_owned(),
        };
        lines.push(format!("{line}\n"));
    }
    lines.concat()
}

fn without(text: &str, phase: &str, op: &str, outcome: &str) -> String {
    let opening = format!("{{\"phase\":\"{phase}\",\"begin_us\":");
    let opened = (text.lines()).position(|line| line.starts_with(&opening));
    let first = opened.unwrap() + 1;
    let row = format!("\"{op}\",");
    let ending = format!("\"{outcome}\"]");
    let mut rows = text
        .lines()
        .skip(first)
        .take_while(|line| line.starts_with('['));
    let dropped = rows.position(|line| line.contains(&row) && line.ends_with(&ending));
    let dropped = first + dropped.unwrap();
    let kept = (text.lines().enumerate()).filter(|(at, _)| *at != dropped);
    kept.map(|(_, line)| format!("{line}\n")).collect()
}

fn second_unit() -> String {
    let golden = tallied(SAMPLES);
    let filled = without(SAMPLES, "steady", "fill", "acked");
    let mut text = without(&filled, "steady", "get", "hit");
    for (phase, tally) in PHASES.iter().zip(&golden) {
        let end_us = match *phase {
            "saturation" => tally.end_us - 7,
            _ => tally.end_us + 9,
        };
        text = retimed(&text, phase, "begin_us", tally.begin_us - 7);
        text = retimed(&text, phase, "end_us", end_us);
    }
    let (restart, refill) = (golden[3].command_us.unwrap(), golden[4].command_us.unwrap());
    text = retimed(&text, "restart", "command_us", restart - 20);
    retimed(&text, "refill", "command_us", refill + 3)
}

#[test]
fn the_merge_of_two_units_that_differ_holds_each_phase_s_span_and_rows_and_each_unit_s_own_figures()
{
    let mut pair = Pair::golden();
    let second = second_unit();
    assert_eq!(saturation_of(&second), saturation());
    let (dir, record) = pair.unit(1);
    record["generator"] = share(2000);
    resampled(dir, record, &second);
    let texts = [SAMPLES, second.as_str()];
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let merged = read(pair.run.path(), CELL_SAMPLES).unwrap();
    assert_eq!(merged, expected(&texts));
    let spans: Vec<&str> = (merged.lines())
        .filter(|line| line.starts_with("{\"phase\""))
        .collect();
    let held = [
        (0, "{\"phase\":\"load\",\"begin_us\":4999993}"),
        (1, "{\"phase\":\"load\",\"end_us\":5003609}"),
        (
            6,
            "{\"phase\":\"restart\",\"begin_us\":9199993,\"command_us\":9200030}",
        ),
        (
            8,
            "{\"phase\":\"refill\",\"begin_us\":12399993,\"command_us\":12400040}",
        ),
        (9, "{\"phase\":\"refill\",\"end_us\":12410009}"),
    ];
    for (at, line) in held {
        assert_eq!(spans[at], line);
    }
    assert_eq!(
        record["samples_sha256"],
        sha256_of(merged.as_bytes()).as_str()
    );
    stated(&record, &texts);
    let mib = 1u64 << 20;
    let load = &record["phases"][0];
    let steady = &record["phases"][1];
    assert_eq!(
        (&load["rows"], &load["fill_bytes"]),
        (&16.into(), &(16 * mib).into())
    );
    assert_eq!(
        (&steady["rows"], &steady["hit_bytes"], &steady["fill_bytes"]),
        (&14.into(), &(7 * mib).into(), &mib.into())
    );
    let devices = [("vol0a", "nvme0n1"), ("vol0b", "nvme2n1")];
    for (unit, text) in texts.iter().enumerate() {
        let entry = &record["units"][unit];
        let own = &pair.records[unit];
        assert_eq!(entry["samples_sha256"], sha256_of(text.as_bytes()).as_str());
        assert_eq!(entry["state"], pair.units[unit].path().to_str().unwrap());
        assert_eq!(
            (&entry["serial"], &entry["namespace"]),
            (&devices[unit].0.into(), &devices[unit].1.into())
        );
        for key in ["generator", "cpus", "hugepages"] {
            assert_eq!(entry[key], own[key], "{key} of unit {}", unit + 1);
        }
    }
    let shares = [0, 1].map(|unit| record["units"][unit]["generator"]["share_ppm"].as_u64());
    assert_eq!(shares, [Some(1000), Some(2000)]);
}

#[test]
fn a_third_unit_of_an_earlier_unit_s_device_or_owner_cpu_is_refused_and_three_units_apart_merge() {
    type Plant = fn(&Path, &mut Value);
    let cases: [(&str, &str, Plant); 7] = [
        ("", "vol0c", |_, _| {}),
        ("units 1 and 3 hold one device", "vol0a", |_, _| {}),
        ("units 1 and 3 hold one device", "vol0c", |dir, _| {
            let line = identity(&inputs(dir).base(), "vol0c", "nvme0n1");
            state::publish(dir, IDENTITY, line.as_bytes()).unwrap();
        }),
        (
            "units 1 and 3 hold one owner CPU, 0",
            "vol0c",
            |dir, record| {
                record["cpus"] = json!({"owner": 0, "recovery": 1});
                rewritten(dir, record);
            },
        ),
        ("units 2 and 3 hold one device", "vol0b", |_, _| {}),
        ("units 2 and 3 hold one device", "vol0c", |dir, _| {
            let line = identity(&inputs(dir).base(), "vol0c", "nvme2n1");
            state::publish(dir, IDENTITY, line.as_bytes()).unwrap();
        }),
        (
            "units 2 and 3 hold one owner CPU, 2",
            "vol0c",
            |dir, record| {
                record["cpus"] = json!({"owner": 2, "recovery": 1});
                rewritten(dir, record);
            },
        ),
    ];
    for (named, serial, plant) in cases {
        let (pair, third) = (Pair::golden(), Scratch::new());
        let mut record = planted(&third, SAMPLES, serial, 4);
        plant(&third.anchored(), &mut record);
        let run = pair.run.path();
        let units = [pair.units[0].path(), pair.units[1].path(), third.path()];
        let (exit, record) = merging(run, &units, None);
        match named {
            "" => {
                assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
                let merged = read(run, CELL_SAMPLES).unwrap();
                assert_eq!(merged, expected(&[SAMPLES; 3]));
                stated(&record, &[SAMPLES; 3]);
                let owners = [0, 1, 2].map(|unit| record["units"][unit]["cpus"]["owner"].as_u64());
                assert_eq!(owners, [Some(0), Some(2), Some(4)]);
            }
            _ => {
                assert_eq!((exit, &record["refusal"]), (1, &named.into()), "{record}");
                assert_eq!(read(run, CELL_SAMPLES), None);
            }
        }
    }
}

fn recast(pair: &mut Pair, at: usize, key: &str, value: Value) {
    let (dir, record) = pair.unit(at);
    recast_in(dir, record, key, value);
}

fn recast_in(dir: &Path, record: &mut Value, key: &str, value: Value) {
    record[key] = value;
    let mut base = inputs(dir).base();
    base.run = record["run"].as_str().unwrap().to_owned();
    base.cycle = record["cycle"].as_u64().unwrap();
    let was: Value = serde_json::from_str(&read(dir, IDENTITY).unwrap()).unwrap();
    let device = ["serial", "namespace"].map(|key| was[key].as_str().unwrap());
    let line = identity(&base, device[0], device[1]);
    state::publish(dir, IDENTITY, line.as_bytes()).unwrap();
    let stated = super::tape::Header {
        kind: record["kind"].as_str().unwrap().to_owned(),
        seed: record["seed"].as_u64().unwrap(),
        workload_sha256: record["workload_sha256"].as_str().unwrap().to_owned(),
    };
    let text = SAMPLES.replacen(&header(), &header_line(&stated, &base.run), 1);
    resampled(dir, record, &text);
}

#[test]
fn units_that_differ_in_a_compared_key_are_refused_by_that_key_and_merge_where_both_hold_it() {
    let cases: [(&str, Value); 8] = [
        ("run", "made-run-2".into()),
        ("cycle", 1.into()),
        ("kind", "made-2".into()),
        ("class", "noise".into()),
        ("seed", 7.into()),
        ("commit", "1".repeat(40).into()),
        ("tools_sha256", "1".repeat(64).into()),
        ("workload_sha256", "1".repeat(64).into()),
    ];
    for (key, value) in cases {
        let mut pair = Pair::golden();
        assert_ne!(pair.records[1][key], value, "{key}");
        recast(&mut pair, 1, key, value.clone());
        let refusal = refused(&pair, None);
        let named = format!("differs from unit 1 in {key}");
        assert!(
            refusal.starts_with("unit 2 ") && refusal.ends_with(&named),
            "{key}: {refusal}"
        );
        recast(&mut pair, 0, key, value.clone());
        let (exit, record) = pair.merged(None);
        assert_eq!(
            (exit, &record["refusal"]),
            (0, &Value::Null),
            "{key}: {record}"
        );
        assert_eq!(record[key], value, "{key}");
    }
}

#[test]
fn a_phase_that_begins_at_the_reading_the_phase_ahead_ended_at_merges_and_one_reading_earlier_is_refused()
 {
    let golden = tallied(SAMPLES);
    for (k, pair_of) in PHASES.windows(2).enumerate() {
        let ended = golden[k].end_us;
        let mut pair = Pair::golden();
        let at_end = retimed(SAMPLES, pair_of[1], "begin_us", ended);
        let (dir, record) = pair.unit(1);
        record["generator"] = share_over(&at_end, 1000);
        resampled(dir, record, &at_end);
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
        assert_eq!(record["phases"][k + 1]["begin_us"], ended, "{}", pair_of[1]);
        let ahead = retimed(SAMPLES, pair_of[1], "begin_us", ended - 1);
        let (dir, record) = pair.unit(1);
        record["generator"] = share_over(&ahead, 1000);
        resampled(dir, record, &ahead);
        let refusal = refused(&pair, None);
        let early = format!(
            "the units were not in step: {} begins {} at {}, before ",
            pair.units[1].path().display(),
            pair_of[1],
            ended - 1
        );
        let late = format!(" ended {} at {ended}", pair_of[0]);
        assert!(
            refusal.starts_with(&early) && refusal.ends_with(&late),
            "{refusal}"
        );
    }
}

const UNITS_RULE: &str = "1 to 64 absolute paths with no .. component joined by ':', each once and none at, inside or holding the device directory";

#[test]
fn the_merge_takes_64_units_and_refuses_65() {
    let listed = |count: usize| {
        let units: Vec<String> = (0..count).map(|unit| format!("/units/{unit}")).collect();
        let variables = HashMap::from([
            ("KESTRIKE_CELL_STATE", "/merged".to_owned()),
            ("KESTRIKE_CELL_UNITS", units.join(":")),
        ]);
        let given = super::merge::given(&|name| variables.get(name).cloned().map(Into::into));
        given.map(|given| given.units.len())
    };
    assert_eq!(listed(1), Ok(1));
    assert_eq!(listed(64), Ok(64));
    let shown: String = (0..=20).map(|unit| format!("/units/{unit}:")).collect();
    assert_eq!(shown.len(), 200, "premise: the cut stands behind a unit");
    let refused =
        format!("KESTRIKE_CELL_UNITS: {shown} (the first 200 of 639 bytes): {UNITS_RULE}");
    assert_eq!(listed(65), Err(refused));
}

#[test]
fn a_merge_whose_run_or_unit_directory_overlaps_the_device_directory_is_refused_as_the_inputs_are_read()
 {
    use super::owner::Overlap;
    use std::io::ErrorKind;
    let device = Path::new(super::device::DEVICE_DIR);
    let present = std::fs::symlink_metadata(device).is_ok();
    let scratch = Scratch::new();
    let (apart, unit) = (scratch.path().join("run"), scratch.path().join("unit"));
    let variables = |state: &Path, unit: &Path| {
        HashMap::from([
            ("KESTRIKE_CELL_STATE", state.to_str().unwrap().to_owned()),
            ("KESTRIKE_CELL_UNITS", unit.to_str().unwrap().to_owned()),
        ])
    };
    let read = |state: &Path, unit: &Path| {
        let variables = variables(state, unit);
        let given = super::merge::given(&|name| variables.get(name).cloned().map(Into::into));
        given.map(|given| (given.state, given.units))
    };
    assert_eq!(read(&apart, &unit), Ok((apart.clone(), vec![unit.clone()])));
    let beside = device.parent().unwrap();
    let staging = beside.join(".kestrike-cell.staging.1");
    let rows = [
        device.to_owned(),
        device.join("run"),
        beside.to_owned(),
        staging.clone(),
        staging.join("run"),
    ];
    for row in &rows {
        let state = Err(super::inputs_tests::overlapped(row));
        assert_eq!(read(row, &unit), state, "{row:?}");
        let units = format!("KESTRIKE_CELL_UNITS: {}: {UNITS_RULE}", row.display());
        assert_eq!(read(&apart, row), Err(units), "{row:?}");
    }

    let inside = device.join("run");
    let effects = Effects {
        built: &|| unreachable!("the merge reads its executable"),
        placed: &|dir| unreachable!("the merge reads the identity of {dir:?}"),
        lock: &mut |dir| unreachable!("the merge locks {dir:?}"),
        publish: &mut |dir, name, _| unreachable!("the merge publishes {name} in {dir:?}"),
        remove: &mut |dir, name| unreachable!("the merge removes {name} in {dir:?}"),
        told: &mut |note| unreachable!("the merge notes {note}"),
    };
    let refused = merging_with(&inside, &[&unit], None, effects);
    assert_eq!(refused, (2, Value::Null));
    assert_eq!(std::fs::symlink_metadata(device).is_ok(), present);
    assert!(!apart.exists() && !unit.exists());

    let by = |placed: &dyn Fn(&Path) -> Overlap| {
        let variables = variables(&apart, &unit);
        let var = |name: &str| variables.get(name).cloned().map(Into::into);
        super::merge::given_by(&var, placed).map(|given| (given.state, given.units))
    };
    let denied = ErrorKind::PermissionDenied;
    let view = Err("device-directory view PermissionDenied".to_owned());
    assert_eq!(by(&|_| Overlap::DeviceUnread(denied)), view);
    let state = Err(super::inputs_tests::unresolved(&apart, "PermissionDenied"));
    assert_eq!(by(&|_| Overlap::StateUnread(denied)), state);
    let of_unit = |kind: Overlap| by(&|dir| if dir == unit { kind } else { Overlap::Apart });
    let units = Err(format!(
        "KESTRIKE_CELL_UNITS: {}: {UNITS_RULE}",
        unit.display()
    ));
    assert_eq!(of_unit(Overlap::DeviceUnread(denied)), units);
    assert_eq!(of_unit(Overlap::Overlapping), units);
    let listed = Ok((apart.clone(), vec![unit.clone()]));
    assert_eq!(of_unit(Overlap::StateUnread(denied)), listed);
}

const RECORD_KEYS: [&str; 54] = [
    "form",
    "run",
    "cycle",
    "kind",
    "seed",
    "class",
    "commit",
    "executable_sha256",
    "tools_sha256",
    "rustc",
    "install_patches",
    "commit_patches",
    "load_source",
    "load_start",
    "load_end",
    "workload_sha256",
    "wc_manifest_sha256",
    "samples_sha256",
    "targets_sha256",
    "io",
    "shape",
    "cpus",
    "warm",
    "generator",
    "hugepages",
    "opens",
    "gets_reported_from_draining",
    "payload_writes",
    "drive_seconds",
    "restart_wait_us",
    "cut",
    "teardown",
    "unstopped",
    "release",
    "kernel_read",
    "judge",
    "measures",
    "verdict",
    "limit",
    "authority",
    "coverage",
    "exit",
    "clock",
    "clock_cause",
    "shape_selected",
    "shape_run",
    "shape_product",
    "compare",
    "pool_bytes",
    "concurrency",
    "fills_in_flight",
    "journal",
    "bodies",
    "phases",
];
const IDENTITY_KEYS: [&str; 6] = ["form", "run", "cycle", "bytes", "serial", "namespace"];

fn keys_of(object: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = (object.as_object().unwrap().keys())
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

fn sorted<const N: usize>(mut keys: [&str; N]) -> Vec<&str> {
    keys.sort_unstable();
    keys.to_vec()
}

fn unit_refused(pair: &Pair, at: usize, named: &str) {
    let refusal = refused(pair, None);
    let unit = format!("unit {} ", at + 1);
    assert!(
        refusal.starts_with(&unit) && refusal.ends_with(named),
        "{named}: {refusal}"
    );
}

fn recorded(at: usize, change: impl FnOnce(&mut Value)) -> Pair {
    let mut pair = Pair::golden();
    let (dir, record) = pair.unit(at);
    change(record);
    rewritten(dir, record);
    pair
}

fn identified(at: usize, change: impl FnOnce(&mut Value)) -> Pair {
    let pair = Pair::golden();
    let dir = pair.units[at].path();
    let mut identity: Value = serde_json::from_str(&read(dir, IDENTITY).unwrap()).unwrap();
    change(&mut identity);
    state::publish(
        &pair.units[at].anchored(),
        IDENTITY,
        format!("{identity}\n").as_bytes(),
    )
    .unwrap();
    pair
}

#[test]
fn a_record_and_an_identity_hold_each_key_the_measure_command_writes_of_its_json_type_and_no_other()
{
    let other = "cell-record is not of the form the measure command writes";
    let golden = Pair::golden();
    assert_eq!(keys_of(&golden.records[0]), sorted(RECORD_KEYS));
    let line = read(golden.units[0].path(), IDENTITY).unwrap();
    let written: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(keys_of(&written), sorted(IDENTITY_KEYS));
    drop(golden);
    for key in RECORD_KEYS {
        let pair = recorded(1, |record| {
            drop(record.as_object_mut().unwrap().remove(key))
        });
        let named = match key {
            "form" => "cell-record is of another form",
            _ => other,
        };
        unit_refused(&pair, 1, named);
    }
    let counts = "gets_reported_from_draining";
    let unwritten: [fn(&mut Value); 8] = [
        |record| record["other"] = 1.into(),
        |record| record["unsynced"] = Value::Null,
        |record| record["gets_reported_from_draining"]["open"] = json!({"hit": 0, "other": 0}),
        |record| record["gets_reported_from_draining"]["load"]["late"] = 0.into(),
        |record| record["payload_writes"]["open"] = json!({"commands": 0, "members": 0}),
        |record| record["payload_writes"]["load"]["late"] = 0.into(),
        |record| record["drive_seconds"]["open"] = json!([]),
        |record| record["drive_seconds"]["load"] = json!([[0, 0, 0, 0, 0, 0, 0, 0, 0, 0]]),
    ];
    for change in unwritten {
        unit_refused(&recorded(1, change), 1, other);
    }
    let typed: [(&str, Value); 40] = [
        ("rustc", 1.into()),
        ("install_patches", 1.into()),
        ("commit_patches", Value::Null),
        ("commit_patches", 1.into()),
        ("load_source", Value::Null),
        ("load_start", 1.into()),
        ("load_end", json!([])),
        ("io", "io".into()),
        ("io", json!([])),
        ("opens", json!({})),
        ("opens", Value::Null),
        ("measures", "0".into()),
        ("measures", Value::Null),
        ("verdict", 1.into()),
        ("authority", Value::Null),
        ("coverage", 1.into()),
        ("wc_manifest_sha256", 7.into()),
        ("targets_sha256", 7.into()),
        ("kernel_read", 1.into()),
        ("exit", "0".into()),
        (counts, json!([])),
        (counts, json!({})),
        (counts, json!({"load": {"hit": 0}})),
        ("payload_writes", json!([])),
        ("payload_writes", json!({"load": {"commands": 0}})),
        ("payload_writes", Value::Null),
        ("drive_seconds", json!([])),
        ("drive_seconds", json!({"load": [[0, 0, 0]]})),
        ("drive_seconds", json!({"load": [[0, 0, 0, 0]]})),
        (
            "drive_seconds",
            json!({"load": [[0, 0, 0, null, 0, 0, 0, 0, 0]], "steady": [], "saturation": []}),
        ),
        ("drive_seconds", Value::Null),
        ("cut", 1.into()),
        ("limit", json!({})),
        ("restart_wait_us", "0".into()),
        ("restart_wait_us", (-1).into()),
        ("warm", Value::Null),
        ("warm", 16.into()),
        ("warm", json!({})),
        ("warm", json!({"install_run": "16"})),
        ("warm", json!({"install_run": 16, "other": 1})),
    ];
    for (key, value) in typed {
        let pair = recorded(1, |record| record[key] = value.clone());
        let refusal = refused(&pair, None);
        let named = refusal.starts_with("unit 2 ") && refusal.ends_with(other);
        assert!(named, "{key} {value}: {refusal}");
    }
    for count in [
        json!({"hit": "0", "other": 0}),
        json!({"hit": 0, "other": -1}),
    ] {
        let pair = recorded(1, |record| record[counts]["steady"] = count);
        unit_refused(&pair, 1, other);
    }
    let mut pair = recorded(0, |record| {
        record["rustc"] = "another compiler".into();
        record["install_patches"] = Value::Null;
        record["commit_patches"] = "start-form".into();
        record["load_source"] = "elsewhere".into();
        (record["load_start"], record["load_end"]) = (Value::Null, Value::Null);
        record["io"] = json!({"depth": 8});
        record["opens"][1]["reason_code"] = "another".into();
        record["opens"][2]["session"] = Value::Null;
        record["measures"] = 7.into();
        record["verdict"] = "none".into();
        (record["authority"], record["coverage"]) = ("a".into(), "c".into());
        record["wc_manifest_sha256"] = "d".repeat(64).into();
        record["kernel_read"] = "another reading".into();
        let tick = json!({"install_run": 16});
        assert_ne!(record["warm"], tick);
        record["warm"] = tick;
    });
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let (dir, record) = pair.unit(0);
    assert_eq!(read(dir, RECORD), Some(format!("{record}\n")));
    drop(pair);

    let other = "cell-identity is not of the form the measure command writes";
    for key in IDENTITY_KEYS {
        let pair = identified(1, |identity| {
            drop(identity.as_object_mut().unwrap().remove(key))
        });
        let named = match key {
            "form" => "cell-identity is of another form",
            _ => other,
        };
        unit_refused(&pair, 1, named);
    }
    let changes: [fn(&mut Value); 5] = [
        |identity| identity["other"] = 1.into(),
        |identity| identity["serial"] = 1.into(),
        |identity| identity["namespace"] = Value::Null,
        |identity| identity["run"] = 1.into(),
        |identity| identity["cycle"] = "0".into(),
    ];
    for change in changes {
        unit_refused(&identified(1, change), 1, other);
    }
}

/// A derived struct decoder accepts array elements in field declaration order.
#[test]
fn a_record_member_the_measure_command_writes_as_an_object_is_refused_as_an_array_of_its_values() {
    let other = "cell-record is not of the form the measure command writes";
    let counts = "gets_reported_from_draining";
    let full = || {
        let mut pair = Pair::golden();
        for at in 0..2 {
            set(&mut pair, at, "shape", shape("a", 0));
            let pages = json!({"share": 4, "arena": 1, "free": 100});
            set(&mut pair, at, "hugepages", pages);
        }
        pair
    };
    let (exit, record) = full().merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let objects: [(&str, &[&str]); 5] = [
        ("cpus", &["owner", "recovery"]),
        ("warm", &["install_run"]),
        (
            "generator",
            &[
                "pattern_bytes",
                "pattern_us",
                "hit_bytes",
                "compared_bytes",
                "span_us",
                "share_ppm",
            ],
        ),
        ("hugepages", &["share", "arena", "free"]),
        (
            "shape",
            &[
                "read_ops",
                "read_commands",
                "read_ahead",
                "buffer_bytes",
                "table_depth",
                "metadata_commands",
                "sha256",
            ],
        ),
    ];
    for (key, members) in objects {
        let mut pair = full();
        let (dir, record) = pair.unit(1);
        let values: Vec<Value> = (members.iter())
            .map(|member| record[key][*member].clone())
            .collect();
        assert!(values.iter().all(|value| !value.is_null()), "{key}");
        record[key] = values.into();
        rewritten(dir, record);
        let refusal = refused(&pair, None);
        let named = refusal.starts_with("unit 2 ") && refusal.ends_with(other);
        assert!(named, "{key}: {refusal}");
    }
    let drained: [fn(&mut Value); 2] = [
        |record| record["gets_reported_from_draining"]["steady"] = json!([0, 0]),
        |record| {
            let counts = &mut record["gets_reported_from_draining"];
            let values: Vec<Value> = PHASES.iter().map(|phase| counts[*phase].clone()).collect();
            *counts = values.into();
        },
    ];
    for change in drained {
        let mut pair = full();
        let (dir, record) = pair.unit(1);
        assert_eq!(record[counts]["steady"], json!({"hit": 0, "other": 0}));
        change(record);
        rewritten(dir, record);
        unit_refused(&pair, 1, other);
    }
}

#[test]
fn a_record_of_exit_0_that_counts_a_hit_reported_from_the_draining_state_is_refused() {
    let marked = "cell-record reads exit 0 beside a failure";
    let counts = "gets_reported_from_draining";
    for phase in PHASES {
        let none = json!({"hit": 0, "other": 0});
        let mut pair = recorded(1, |record| {
            assert_eq!(record[counts][phase], none);
            record[counts][phase]["hit"] = 1.into();
        });
        unit_refused(&pair, 1, marked);
        let (dir, record) = pair.unit(1);
        record[counts][phase] = json!({"hit": 0, "other": 3});
        rewritten(dir, record);
        let (exit, record) = pair.merged(None);
        assert_eq!(
            (exit, &record["refusal"]),
            (0, &Value::Null),
            "{phase}: {record}"
        );
    }
}

#[test]
fn a_record_of_exit_0_states_its_executable_tools_and_manifest_digests_and_targets_or_null() {
    let other = "cell-record is not of the form the measure command writes";
    let digests = [
        Value::Null,
        "E".repeat(64).into(),
        "e".repeat(63).into(),
        "e".repeat(65).into(),
    ];
    for key in ["executable_sha256", "tools_sha256"] {
        for value in &digests {
            let refusal = form_refused(key, value.clone());
            assert!(refusal.ends_with(other), "{key} {value}: {refusal}");
        }
    }
    for key in ["wc_manifest_sha256", "targets_sha256"] {
        for value in ["C".repeat(64), "c".repeat(63), String::new()] {
            let refusal = form_refused(key, value.clone().into());
            assert!(refusal.ends_with(other), "{key} {value}: {refusal}");
        }
        let differing = recorded(0, |record| record[key] = "d".repeat(64).into());
        let (exit, record) = differing.merged(None);
        drop(differing);
        assert_eq!(
            (exit, &record["refusal"]),
            (0, &Value::Null),
            "{key}: {record}"
        );
    }
    let unstated = recorded(0, |record| record["targets_sha256"] = Value::Null);
    let (exit, record) = unstated.merged(None);
    drop(unstated);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let pair = recorded(0, |record| record["wc_manifest_sha256"] = Value::Null);
    assert_eq!(refused(&pair, None), unit_named(&pair, 0, other));
    let usage = super::merge::USAGE.replace('\n', " ");
    let stated =
        "or a wc_manifest_sha256 that is not, or a targets_sha256 that is neither that nor null";
    assert!(usage.contains(stated));
}

#[test]
fn a_generator_of_hit_bytes_or_compared_bytes_the_measure_command_never_states_is_refused() {
    let never = "cell-record holds a generator of hit_bytes or compared_bytes the measure command \
                 never states";
    let stated = |hit_bytes: u64, compared_bytes: u64, span_us: u64| {
        json!({
            "pattern_bytes": PATTERN_BYTES,
            "pattern_us": 1,
            "hit_bytes": hit_bytes,
            "compared_bytes": compared_bytes,
            "span_us": span_us,
            "share_ppm": share_ppm(compared_bytes, 1, span_us).unwrap(),
        })
    };
    let (hit_bytes, span_us) = saturation();
    for (hit, compared) in [(u64::MAX, u64::MAX), (0, hit_bytes), (0, 1), (hit_bytes, 0)] {
        let refusal = form_refused("generator", stated(hit, compared, span_us));
        assert!(refusal.ends_with(never), "{hit} {compared}: {refusal}");
    }
    let hit = |line: &&str| line.contains("\"get\",") && line.ends_with("\"hit\"]");
    let lines = SAMPLES.lines().filter(|line| !hit(line));
    let hitless: String = lines.map(|line| format!("{line}\n")).collect();
    let (hit_bytes, span_us) = saturation_of(&hitless);
    assert_eq!(hit_bytes, 0);
    let mut pair = Pair::golden();
    for at in 0..2 {
        let (dir, record) = pair.unit(at);
        record["generator"] = stated(0, 0, span_us);
        resampled(dir, record, &hitless);
    }
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["units"][1]["generator"]["share_ppm"], 0);
}

#[test]
fn a_shape_with_a_zero_in_a_member_the_measure_command_admits_above_zero_alone_is_refused() {
    let other = "cell-record is not of the form the measure command writes";
    let members = [
        "read_ops",
        "read_commands",
        "buffer_bytes",
        "table_depth",
        "metadata_commands",
    ];
    let mut least = shape("a", 0);
    for member in members {
        let mut zeroed = shape("a", 0);
        zeroed[member] = 0.into();
        let refusal = form_refused("shape", zeroed.clone());
        assert!(refusal.ends_with(other), "{member}: {refusal}");
    }
    let burst = TICK.submit_burst.max(TICK.terminal_burst);
    assert_eq!((burst, IO_UNIT), (8, 4096));
    for (member, value) in [
        ("read_ops", 2),
        ("read_commands", 1),
        ("buffer_bytes", 2 * IO_UNIT as u64),
        ("table_depth", u64::from(burst)),
        ("metadata_commands", 1),
    ] {
        least[member] = value.into();
    }
    assert_eq!(least["read_ahead"], 0);
    assert_eq!(input_refusal(&least), None);
    // The input check admits a `read_ops` of 1 beside a workload whose concurrency is 1.
    let mut one = least.clone();
    one["read_ops"] = 1.into();
    let below = "shape-record: read_ops 1 is below rates.concurrency 2";
    assert_eq!(input_refusal(&one).as_deref(), Some(below));
    let single = WORKLOAD.replacen("\"concurrency\":2", "\"concurrency\":1", 1);
    assert_ne!(single, WORKLOAD);
    assert_eq!(input_refusal_beside(&one, Some(&single)), None);
    let mut pair = Pair::golden();
    for shape in [least, one] {
        reshaped(&mut pair, &shape);
        shape_admitted(&pair, &shape);
    }
}

fn reshaped(pair: &mut Pair, shape: &Value) {
    for at in 0..2 {
        set(pair, at, "shape", shape.clone());
    }
}

fn shape_admitted(pair: &Pair, shape: &Value) {
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["shape"]), (0, shape), "{record}");
}

fn input_refusal(shape: &Value) -> Option<String> {
    input_refusal_beside(shape, None)
}

/// With `Some` workload, the input check reads it in the place of the fixture's workload file.
fn input_refusal_beside(shape: &Value, workload: Option<&str>) -> Option<String> {
    let scratch = Scratch::new();
    let mut members = shape.clone();
    members.as_object_mut().unwrap().remove("sha256");
    let file = scratch.path().join("shape.json");
    std::fs::write(&file, members.to_string()).unwrap();
    let whole = super::inputs_tests::admitted(&scratch);
    if let Some(workload) = workload {
        std::fs::write(&whole["KESTRIKE_CELL_WORKLOAD"], workload).unwrap();
    }
    super::inputs_tests::refusal(&whole, &[("SHAPE", file.to_str().unwrap())])
}

#[test]
fn a_nonzero_write_join_is_admitted_by_the_head_form_and_refused_by_the_start_form_at_the_input_check_and_the_merge()
 {
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    let mut joined = shape("a", 0);
    assert_eq!(
        joined["buffer_bytes"], 16_384,
        "premise: the golden shape's buffer"
    );
    joined["write_join"] = 16_384.into();
    let checked = input_refusal(&joined);
    let planned = "write_join: the start form joins no checkpoint units";
    let refused_at_plan = checked.as_ref().is_some_and(|why| why.contains(planned));
    assert_eq!(
        (checked.is_none(), refused_at_plan),
        (head, !head),
        "the input check: {checked:?}"
    );
    let mut pair = Pair::golden();
    set(&mut pair, 0, "shape", joined.clone());
    set(&mut pair, 1, "shape", joined.clone());
    let (exit, record) = pair.merged(None);
    let other = "cell-record is not of the form the measure command writes";
    match head {
        true => assert_eq!((exit, &record["shape"]), (0, &joined), "{record}"),
        false => {
            let refusal = refused(&pair, None);
            let named = refusal.starts_with("unit 1 ") && refusal.ends_with(other);
            assert!(exit != 0 && named, "the merge: {exit} {refusal}");
        }
    }
}

#[test]
fn a_write_join_the_input_check_refuses_is_refused_by_the_merge_and_one_of_four_units_merges() {
    super::binding::head_form! {
        let other = "cell-record is not of the form the measure command writes";
        let unit = IO_UNIT as u64;
        let changed = |join: u64, buffer: u64| {
            let mut shape = shape("a", 0);
            shape["write_join"] = join.into();
            shape["buffer_bytes"] = buffer.into();
            shape
        };
        let (small, large) = (4 * unit, 1 << 21);
        let transfer = u64::from(crate::storage::device::spdk::MAX_COMMAND);
        for (join, buffer) in [(unit + unit / 2, small), (5 * unit, small), (transfer + unit, large)] {
            let shape = changed(join, buffer);
            let checked = input_refusal(&shape);
            let agreed = checked.as_ref().is_some_and(|why| why.starts_with("shape-record: WriteJoin"));
            assert!(agreed, "{join}: {checked:?}");
            let refusal = form_refused("shape", shape);
            assert!(refusal.ends_with(other), "{join}: {refusal}");
        }
        let zero = changed(0, small);
        assert_eq!(input_refusal(&zero), None);
        let refusal = form_refused("shape", zero);
        assert!(refusal.ends_with(other), "a stated zero join: {refusal}");
        let mut null = changed(0, small);
        null["write_join"] = Value::Null;
        let refusal = form_refused("shape", null);
        assert!(refusal.ends_with(other), "a null join: {refusal}");
        for (join, buffer) in [(4 * unit, small), (transfer, large)] {
            let shape = changed(join, buffer);
            assert_eq!(input_refusal(&shape), None, "{join}");
            let mut pair = Pair::golden();
            reshaped(&mut pair, &shape);
            shape_admitted(&pair, &shape);
        }
        let mut pair = Pair::golden();
        let mut joined = shape("a", 0);
        joined["write_join"] = 16_384.into();
        set(&mut pair, 0, "shape", shape("a", 0));
        set(&mut pair, 1, "shape", joined.clone());
        let refusal = refused(&pair, None);
        let named = refusal.starts_with("unit 2 ") && refusal.ends_with("differs from unit 1 in shape");
        assert!(named, "{refusal}");
        set(&mut pair, 0, "shape", joined.clone());
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["shape"]), (0, &joined), "{record}");
    }
}

#[test]
fn a_shape_the_input_check_refuses_by_its_members_alone_is_refused_and_one_it_admits_at_each_bound_merges()
 {
    let other = "cell-record is not of the form the measure command writes";
    let burst = u64::from(TICK.submit_burst.max(TICK.terminal_burst));
    let ahead = u64::from(MAX_READ_AHEAD);
    let unit = IO_UNIT as u64;
    let changed = |changes: &[(&str, u64)]| {
        let mut shape = shape("a", 0);
        for (member, value) in changes {
            shape[*member] = (*value).into();
        }
        shape
    };
    let shares = "MetadataCommandsOutOfRange";
    let length = "arena config: MisalignedBufferLen";
    let page = 1 << 21;
    let backing = |bytes: u64| {
        format!("the buffer pools take {bytes} bytes, above the input check's 34359738368")
    };
    let backed = [125_873_160_192, 49_153_048_576, 34_376_515_584].map(backing);
    let bounds = (super::owner::ENGINE_BUDGET, super::shape::DRY_BACKING);
    assert_eq!(bounds, (268_435_456, 34_359_738_368));
    let usage = super::merge::USAGE.replace('\n', " ");
    let stated =
        "records take more than 268435456 bytes or whose backing takes more than 34359738368 bytes";
    assert!(usage.contains(stated));
    let outside: [(&[(&str, u64)], &str); 16] = [
        (
            &[("table_depth", burst - 1), ("read_commands", 1)],
            "BurstAboveDepth",
        ),
        (&[("table_depth", 193)], "Table"),
        (&[("buffer_bytes", 1)], length),
        (&[("buffer_bytes", unit / 2)], length),
        (&[("buffer_bytes", unit)], "ChunkLenNotDividingBuffer"),
        (&[("buffer_bytes", 3 * unit)], length),
        (&[("buffer_bytes", 1 << 22)], length),
        (&[("read_commands", 5)], shares),
        (&[("read_commands", burst - 1)], shares),
        (&[("metadata_commands", 2)], shares),
        (&[("table_depth", 16), ("read_commands", 13)], shares),
        (&[("read_ahead", ahead + 1)], "ReadAheadOutOfRange"),
        (
            &[("read_ops", (1 << 31) - 4)],
            "read_ops, read_ahead: the buffer pools",
        ),
        (&[("read_ops", 20_000), ("buffer_bytes", page)], &backed[0]),
        (
            &[("read_ops", 2_000_000), ("buffer_bytes", 8192)],
            &backed[1],
        ),
        (&[("read_ops", 5457), ("buffer_bytes", page)], &backed[2]),
    ];
    let bytes = |bound: &str| {
        format!("cell-record holds a shape above a byte bound of the merging build: {bound}")
    };
    for (changes, variant) in outside {
        let shape = changed(changes);
        let named = format!("shape-record: {variant}");
        let checked = input_refusal(&shape);
        let agreed = checked.as_ref().is_some_and(|why| why.starts_with(&named));
        assert!(agreed, "{changes:?}: {checked:?}");
        let stated = match backed.iter().any(|bound| bound == variant) {
            true => bytes(variant),
            false => other.to_owned(),
        };
        let refusal = form_refused("shape", shape);
        assert!(refusal.ends_with(&stated), "{changes:?}: {refusal}");
    }
    let commands: [(&str, u64); 3] = [
        ("read_commands", 1),
        ("metadata_commands", 18),
        ("table_depth", 22),
    ];
    let inside: [&[(&str, u64)]; 8] = [
        &[("table_depth", burst), ("read_commands", 4)],
        &[("table_depth", 16), ("read_commands", 12)],
        &[("table_depth", 192)],
        &[("read_commands", 3), ("metadata_commands", 2)],
        &[("buffer_bytes", 2 * unit)],
        &[("buffer_bytes", 1 << 21)],
        &[("read_ahead", ahead)],
        &[("read_ops", 5451), commands[0], commands[1], commands[2]],
    ];
    for changes in inside {
        let shape = changed(changes);
        assert_eq!(input_refusal(&shape), None, "{changes:?}");
        let mut pair = Pair::golden();
        reshaped(&mut pair, &shape);
        shape_admitted(&pair, &shape);
    }
    // One 2 MiB page per buffer plus the reservation pool's page exactly fills the 32 GiB backing bound.
    let most = changed(&[
        ("read_ops", 5451),
        ("buffer_bytes", page),
        commands[0],
        commands[1],
        commands[2],
    ]);
    let mut members = most.clone();
    members.as_object_mut().unwrap().remove("sha256");
    let stated = super::shape::Record::parse(members.to_string().as_bytes());
    let pools = stated.unwrap().values().cell_pools(0).unwrap().unwrap();
    assert_eq!(pools.charges()[0], bounds.1);
    assert_eq!(super::shape::budgeted(&pools), Ok(()));
    let mut pair = Pair::golden();
    reshaped(&mut pair, &most);
    shape_admitted(&pair, &most);
    drop(pair);
    let recorded = changed(&[("read_ops", 4_500_000), ("buffer_bytes", 8192)]);
    let mut members = recorded.clone();
    members.as_object_mut().unwrap().remove("sha256");
    let stated = super::shape::Record::parse(members.to_string().as_bytes());
    let [_, records] = (stated.unwrap().values().cell_pools(0).unwrap().unwrap()).charges();
    assert!(records > bounds.0, "{records}");
    let bound = format!(
        "the buffer pools' records take {records} bytes, above {}",
        bounds.0
    );
    let checked = input_refusal(&recorded);
    let named = format!("shape-record: {bound}");
    let agreed = checked.as_ref().is_some_and(|why| why.starts_with(&named));
    assert!(agreed, "{checked:?}");
    let refusal = form_refused("shape", recorded);
    assert!(refusal.ends_with(&bytes(&bound)), "{refusal}");
}

#[test]
fn a_shape_whose_pools_do_not_build_is_charged_as_an_error() {
    let charged = |changes: &[(&str, u64)]| {
        let mut shape = shape("a", 0);
        for (member, value) in changes {
            shape[*member] = (*value).into();
        }
        let shape: super::merge::Shaped = serde_json::from_value(shape).unwrap();
        shape.charged(super::shape::Arena::Cell)
    };
    assert_eq!(
        charged(&[]),
        Ok(1),
        "the shape's arena takes one page of 2 MiB"
    );
    let unbuilt = charged(&[("metadata_commands", 0), ("table_depth", 0)]).unwrap_err();
    let named = unbuilt.starts_with("the buffer pools: arena config: ");
    assert!(named, "{unbuilt}");
    let uncounted = charged(&[("read_ops", (1 << 31) - 4)]);
    let above = "the buffer pools: counts above 32 bits".to_owned();
    assert_eq!(uncounted, Err(above));
}

/// An attach charges its budget for the arrays that `read_ops` alone sizes, so every attach refuses a shape whose
/// arrays pass that budget. The merge refuses a `read_ops` of 1,250,000 and the least `read_ops` past the budget,
/// each beside pools that both byte bounds admit, and merges the `read_ops` one below the least.
#[test]
fn a_shape_whose_read_arrays_alone_pass_the_attach_budget_is_refused_and_one_read_below_it_merges()
{
    use crate::storage::warm_cycle::read_arrays;
    let budget = super::owner::ENGINE_BUDGET;
    let over_budget = |read_ops: u32| {
        let taken = read_arrays(read_ops);
        format!(
            "cell-record holds a shape above a byte bound of the merging build: the read records, the ready \
             set and the waiting set take {taken} bytes, above {budget}"
        )
    };
    let sized = |read_ops: u32| {
        let mut shape = shape("a", 0);
        shape["read_ops"] = read_ops.into();
        shape["buffer_bytes"] = 8192.into();
        shape
    };
    let pooled = |shape: &Value| {
        let mut members = shape.clone();
        members.as_object_mut().unwrap().remove("sha256");
        let stated = super::shape::Record::parse(members.to_string().as_bytes());
        super::shape::budgeted(&stated.unwrap().values().cell_pools(0).unwrap().unwrap())
    };
    // `summed` uses the record size inferred at 64 slots to check `read_arrays` at other counts. The ready set
    // takes one 64-bit word per group of up to 64 slots; the waiting set takes two.
    let words = |read_ops: u32| read_ops.div_ceil(64) as usize * size_of::<u64>();
    let records = read_arrays(64) - 3 * words(64);
    assert_eq!(records % 64, 0, "{records}");
    let each = records / 64;
    assert!(
        each >= size_of::<u64>() + size_of::<u32>(),
        "a read record's slot holds a generation and a free-list place: {each}"
    );
    let summed = |read_ops: u32| read_ops as usize * each + 3 * words(read_ops);
    let past = 1_250_000;
    assert!(summed(past) > budget, "{}", summed(past));
    assert_eq!(pooled(&sized(past)), Ok(()));
    let refusal = form_refused("shape", sized(past));
    assert!(refusal.ends_with(&over_budget(past)), "{refusal}");
    let (mut under, mut over) = (2, past);
    while over - under > 1 {
        let middle = under + (over - under) / 2;
        match summed(middle) <= budget {
            true => under = middle,
            false => over = middle,
        }
    }
    assert!(summed(under) <= budget && summed(over) > budget);
    assert!(
        under > 2,
        "premise: the budget holds the arrays of more than the least shape"
    );
    for edge in [under, over, past] {
        assert_eq!(read_arrays(edge), summed(edge), "{edge}");
    }
    for edge in [under, over] {
        assert_eq!(pooled(&sized(edge)), Ok(()), "{edge}");
    }
    let refusal = form_refused("shape", sized(over));
    assert!(refusal.ends_with(&over_budget(over)), "{over}: {refusal}");
    let mut pair = Pair::golden();
    reshaped(&mut pair, &sized(under));
    shape_admitted(&pair, &sized(under));
    let usage = super::merge::USAGE.replace('\n', " ");
    let stated = "a read_ops whose read records, ready set and waiting set take more than the 268435456 \
                  bytes of an attach's budget";
    assert!(usage.contains(stated));
    assert_eq!(budget, 268_435_456);
}

pub(crate) const FILTERED: &str = "storage::device::spdk::hardware_tests::cell::merge_tests::units_with_a_shape_merge_on_a_thread_whose_affinity_read_ends_the_process";

/// `affinity_read_ends` starts a shell on the calling thread through `units::ran`, which holds the spawn guard over
/// the start. The shell runs under that thread's filter and keeps it across its exec of `taskset`, which reads the
/// affinity mask of its own process and then prints it. The returned pair holds the signal that ended the process
/// and the bytes it wrote: the shell's `r` line shows that the start reached the exec, and a line of `taskset`
/// behind it shows that `sched_getaffinity` returned.
fn affinity_read_ends() -> (Option<libc::c_int>, String) {
    use std::io::Read;
    use std::os::unix::process::ExitStatusExt;
    let (mut said, says) = std::io::pipe().unwrap();
    let mut command = std::process::Command::new("/bin/sh");
    command
        .args(["-c", "echo r >&2; exec taskset -p $$ >&2"])
        .stderr(says);
    let name = "the affinity read";
    let limit = std::time::Duration::from_secs(60);
    let ran = super::units_tests::ran_within(name, command, false, limit);
    let (status, _) = ran.unwrap_or_else(|ran| panic!("{}", String::from(ran)));
    let mut written = String::new();
    said.read_to_string(&mut written).unwrap();
    (status.signal(), written)
}

/// The merge checks a shape's buffer length against the rig's chunk length constant, so two units with a shape
/// merge on a thread whose filter ends the process at `sched_getaffinity`. A program started on that thread that
/// reads its affinity mask ends with `SIGSYS`.
#[test]
fn units_with_a_shape_merge_on_a_thread_whose_affinity_read_ends_the_process() {
    super::tools_tests::in_a_child_this_process_reaps(FILTERED, || {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `none` lives through the call, which lowers this one-case child's core limit ahead of the
        // filter.
        let lowered = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const none) };
        assert_eq!(lowered, 0, "{}", std::io::Error::last_os_error());
        let (signal, said) = affinity_read_ends();
        let read = said
            .strip_prefix("r\n")
            .is_some_and(|mask| mask.ends_with('\n'));
        assert!(
            signal.is_none() && read,
            "premise: ahead of the filter a read of the affinity returns: {signal:?} {said:?}"
        );
        super::tools_tests::end_at_calls(&[libc::SYS_sched_getaffinity]);
        assert_eq!(
            affinity_read_ends(),
            (Some(libc::SIGSYS), "r\n".to_owned()),
            "premise: under the filter a read of the affinity ends its process"
        );
        let mut pair = Pair::golden();
        let shape = shape("a", 0);
        reshaped(&mut pair, &shape);
        shape_admitted(&pair, &shape);
    });
}

#[test]
fn an_identity_whose_serial_or_namespace_the_measure_command_admits_for_no_device_is_refused() {
    let unnamed = "cell-identity or cell-record names no device or owner CPU";
    let rewritten = |serial: &str, namespace: &str| {
        let pair = Pair::golden();
        let base = inputs(pair.units[1].path()).base();
        let line = identity(&base, serial, namespace);
        state::publish(&pair.units[1].anchored(), IDENTITY, line.as_bytes()).unwrap();
        pair
    };
    let past = "serial-of-21-letters-";
    assert_eq!(past.len(), 21);
    for (serial, namespace) in [
        ("", "nvme2n1"),
        ("vol 0b", "nvme2n1"),
        ("vol=0b", "nvme2n1"),
        (past, "nvme2n1"),
        ("vol0b\u{e9}", "nvme2n1"),
        ("vol0b", ""),
        ("vol0b", "nvme2n1/x"),
        ("vol0b", "nvme-2n1"),
        ("vol0b", "nvme2 n1"),
        ("vol0b", "nvm\u{e9}2n1"),
    ] {
        let pair = rewritten(serial, namespace);
        let refusal = refused(&pair, None);
        let named = refusal.starts_with("unit 2 ") && refusal.ends_with(unnamed);
        assert!(named, "{serial:?} {namespace:?}: {refusal}");
    }
    let volume = "vol0123456789abcdef01";
    assert_eq!(volume.len(), 21);
    for (serial, namespace) in [("vol-0b", "sdb"), (volume, "N1")] {
        let pair = rewritten(serial, namespace);
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
        let unit = &record["units"][1];
        assert_eq!(
            (&unit["serial"], &unit["namespace"]),
            (&json!(serial), &json!(namespace))
        );
    }
}

#[test]
fn one_unit_given_twice_under_two_spellings_is_a_usage_refusal_that_names_both_and_keeps_the_earlier_files()
 {
    let (pair, side) = (Pair::golden(), Scratch::new());
    let run = pair.run.path();
    state::publish(&pair.run.anchored(), RECORD, earlier_record().as_bytes()).unwrap();
    state::publish(&pair.run.anchored(), CELL_SAMPLES, b"earlier samples\n").unwrap();
    let second = pair.units[1].path();
    let link = side.path().join("parent");
    std::os::unix::fs::symlink(second.parent().unwrap(), &link).unwrap();
    let spelled = link.join(second.file_name().unwrap());
    assert_ne!(spelled, second);
    let units = [pair.units[0].path(), second, &spelled];
    let (exit, printed) = merging(run, &units, None);
    assert_eq!((exit, printed), (2, Value::Null));
    let kept = (read(run, RECORD), read(run, CELL_SAMPLES));
    let earlier = (Some(earlier_record()), Some("earlier samples\n".to_owned()));
    assert_eq!(kept, earlier);
    let (mut given, user) = golden_given(&pair);
    given.units.push(spelled.clone());
    let named = format!(
        "KESTRIKE_CELL_UNITS: unit 2 {}: and unit 3 {}: one directory by device and inode",
        second.display(),
        spelled.display()
    );
    assert_eq!(
        prepared(&given, user, &super::merge::identity, &built),
        Err(named)
    );
}

#[test]
fn a_samples_file_whose_removal_fails_behind_a_record_written_again_is_named_in_the_stored_record()
{
    let landed = Some(Put::Landed(std::io::ErrorKind::Other));
    let pair = Pair::golden();
    let kept = [(CELL_SAMPLES, Removal::Refused)];
    let failed = failing(&pair, false, &[landed], &kept);
    assert_eq!((failed.exit, failed.records), (1, 3), "{}", failed.printed);
    let named = "cell-record: Other; cell-samples: its removal failed: PermissionDenied";
    assert_eq!(failed.printed["refusal"], named);
    assert_eq!(stored(&pair), Some(failed.printed));
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
}

fn with_change(text: &str, phase: &str, from: &str, to: &str) -> String {
    let head = format!("{{\"phase\":\"{phase}\",\"begin_us\":");
    let (mut inside, mut changed) = (false, false);
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.starts_with('{') {
            inside = line.starts_with(&head);
        }
        match inside && !changed && line.contains(from) {
            true => {
                changed = true;
                lines.push(format!("{}\n", line.replacen(from, to, 1)));
            }
            false => lines.push(format!("{line}\n")),
        }
    }
    assert!(changed, "{phase}: {from}");
    lines.concat()
}

fn unit_named(pair: &Pair, at: usize, why: &str) -> String {
    format!("unit {} {}: {why}", at + 1, pair.units[at].path().display())
}

#[test]
fn a_fill_under_load_that_is_not_acknowledged_is_refused_and_the_same_row_under_refill_merges() {
    let acked = "\"fill\",2,1048576,\"acked\"]";
    let mib = 1u64 << 20;
    for outcome in ["refused", "error"] {
        let other = format!("\"fill\",2,1048576,\"{outcome}\"]");
        let mut pair = Pair::golden();
        let (dir, record) = pair.unit(1);
        resampled(dir, record, &with_change(SAMPLES, "load", acked, &other));
        let refusal = refused(&pair, None);
        let why = "the samples file holds a fill under load that is not acknowledged";
        assert_eq!(refusal, unit_named(&pair, 1, why), "{outcome}");
        let (dir, record) = pair.unit(1);
        resampled(dir, record, &with_change(SAMPLES, "refill", acked, &other));
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
        let refill = &record["phases"][4]["units"];
        let read = [0, 1].map(|unit| ["rows", "fill_bytes"].map(|key| refill[unit][key].as_u64()));
        let held = [[9, 7 * mib], [9, 6 * mib]].map(|unit| unit.map(Some));
        assert_eq!(read, held, "{outcome}");
    }
}

#[test]
fn a_row_above_the_largest_object_s_bytes_is_refused_and_a_row_of_that_size_merges() {
    let largest = super::merge::ROW_BYTES_MAX;
    assert_eq!(largest, 536_870_912);
    assert!(largest <= super::inputs::MAX_RECORD);
    let acked = "\"fill\",8,1048576,\"acked\"]";
    let sized = |bytes: u64| {
        let other = format!("\"fill\",8,{bytes},\"acked\"]");
        with_change(SAMPLES, "steady", acked, &other)
    };
    let mut pair = Pair::golden();
    let (dir, record) = pair.unit(1);
    resampled(dir, record, &sized(largest + 1));
    let refusal = refused(&pair, None);
    let why = format!(
        "the samples file holds a row of {} bytes, above the largest object's {largest}",
        largest + 1
    );
    assert_eq!(refusal, unit_named(&pair, 1, &why));
    let (dir, record) = pair.unit(1);
    resampled(dir, record, &sized(largest));
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let steady = &record["phases"][1];
    let filled = [&steady["units"][1]["fill_bytes"], &steady["fill_bytes"]];
    assert_eq!(filled, [&json!(largest), &json!(largest + (1 << 20))]);
    // A miss and a refused fill enter neither byte sum, and the row bound holds for both.
    for (op, outcome) in [("get", "miss"), ("fill", "refused")] {
        let golden = format!("\"{op}\",9,1048576,\"{outcome}\"]");
        let unsummed = |bytes: u64| {
            let other = format!("\"{op}\",9,{bytes},\"{outcome}\"]");
            with_change(SAMPLES, "steady", &golden, &other)
        };
        let (dir, record) = pair.unit(1);
        resampled(dir, record, &unsummed(largest + 1));
        assert_eq!(refused(&pair, None), unit_named(&pair, 1, &why), "{op}");
        let accepted = unsummed(largest);
        let (dir, record) = pair.unit(1);
        resampled(dir, record, &accepted);
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
        let texts = [SAMPLES, accepted.as_str()];
        let merged = read(pair.run.path(), CELL_SAMPLES);
        assert_eq!(merged, Some(expected(&texts)), "{op}");
        stated(&record, &texts);
        let steady = &record["phases"][1]["units"];
        let sums =
            [0, 1].map(|unit| ["hit_bytes", "fill_bytes"].map(|key| steady[unit][key].as_u64()));
        assert_eq!(sums, [[Some(4 << 20), Some(1 << 20)]; 2], "{op}");
    }
}

#[test]
fn a_seed_at_the_workload_s_limit_is_refused_and_the_seed_below_it_merges() {
    let limit = super::inputs::SEED_LIMIT;
    assert_eq!(limit, 1 << 24);
    let mut pair = Pair::golden();
    for at in 0..2 {
        recast(&mut pair, at, "seed", (limit - 1).into());
    }
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["seed"]), (0, &json!(limit - 1)), "{record}");
    for at in 0..2 {
        recast(&mut pair, at, "seed", limit.into());
    }
    let refusal = refused(&pair, None);
    let why = "cell-record is not of the form the measure command writes";
    assert_eq!(refusal, unit_named(&pair, 0, why));
}

#[test]
fn an_arena_above_the_backing_limit_s_pages_is_refused_and_an_arena_of_that_count_merges() {
    let most = super::merge::ARENA_PAGES_MAX;
    assert_eq!(most, 16_384);
    let pages = |pages: u64| json!({"share": pages, "arena": pages, "free": 2 * pages});
    let refusal = form_refused("hugepages", pages(most + 1));
    let other = "cell-record holds hugepages of another form";
    assert!(refusal.ends_with(other), "{refusal}");
    let mut pair = Pair::golden();
    set(&mut pair, 0, "hugepages", pages(most));
    set(&mut pair, 1, "hugepages", pages(most));
    let (exit, record) = pair.merged(None);
    let read = &record["units"][1]["hugepages"];
    assert_eq!((exit, read), (0, &pages(most)), "{record}");
}

fn identified_as(pair: &Pair, at: usize, serial: &str, namespace: &str) {
    let dir = pair.units[at].path();
    let line = identity(&inputs(dir).base(), serial, namespace);
    state::publish(&pair.units[at].anchored(), IDENTITY, line.as_bytes()).unwrap();
}

#[test]
fn two_spellings_of_one_volume_id_are_one_device_under_a_volume_kind_and_two_under_every_other() {
    let kinded = |kind: &str, first: &str, second: &str| {
        let mut pair = Pair::golden();
        for at in 0..2 {
            recast(&mut pair, at, "kind", kind.into());
        }
        identified_as(&pair, 0, first, "nvme0n1");
        identified_as(&pair, 1, second, "nvme2n1");
        pair
    };
    let spellings = [("vol0a", "vol-0a"), ("vol-0a", "vol0a")];
    for kind in [super::binding::KIND, "hdd"] {
        for (first, second) in spellings {
            let pair = kinded(kind, first, second);
            let refusal = refused(&pair, None);
            let one = "units 1 and 2 hold one device";
            assert_eq!(refusal, one, "{kind} {first} {second}");
        }
        let pair = kinded(kind, "vol-0a", "vol0b");
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
        let serials = [0, 1].map(|unit| record["units"][unit]["serial"].as_str());
        assert_eq!(serials, [Some("vol-0a"), Some("vol0b")], "{kind}");
    }
    assert_eq!(super::binding::KIND, "ebs");
    for kind in ["nvme", "made"] {
        for (first, second) in spellings {
            let pair = kinded(kind, first, second);
            let (exit, record) = pair.merged(None);
            assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
            let serials = [0, 1].map(|unit| record["units"][unit]["serial"].as_str());
            assert_eq!(serials, [Some(first), Some(second)], "{kind}");
        }
        let pair = kinded(kind, "vol0a", "vol0a");
        let refusal = refused(&pair, None);
        assert_eq!(refusal, "units 1 and 2 hold one device", "{kind}");
    }
    let mut pair = Pair::golden();
    recast(&mut pair, 1, "kind", super::binding::KIND.into());
    identified_as(&pair, 0, "vol0a", "nvme0n1");
    identified_as(&pair, 1, "vol-0a", "nvme2n1");
    let refusal = refused(&pair, None);
    assert_eq!(
        refusal, "units 1 and 2 hold one device",
        "unit 2's kind reads unit 2's serial"
    );
    let again = refused(&pair, None);
    assert_eq!(again, refusal, "a merge over its own mixed-kind refusal");
    drop(pair);
    let ebs = super::binding::KIND;
    type Unit<'u> = (&'u str, &'u str, u64);
    let orders: [(&[Unit<'_>], &str); 3] = [
        (
            &[
                (ebs, "vol0a", 0),
                ("made", "vol0b", 0),
                ("made", "vol-0b", 0),
            ],
            "units 2 and 3 hold one device",
        ),
        (
            &[
                ("made", "vol0a", 0),
                ("made", "vol-0a", 0),
                (ebs, "vol-0a", 0),
            ],
            "units 1 and 2 hold one device",
        ),
        (
            &[
                (ebs, "vol0a", 0),
                (ebs, "vol0b", 1),
                ("made", "vol0c", 0),
                ("made", "vol-0c", 0),
            ],
            "units 3 and 4 hold one device",
        ),
    ];
    for (order, refusal) in orders {
        let _quiet = super::binding::spawn_quiet();
        let run = private_scratch();
        let units: Vec<Scratch> = (order.iter().zip((0..).step_by(2)))
            .map(|(&(kind, serial, reseeded), owner)| {
                let unit = Scratch::new();
                let mut record = planted(&unit, SAMPLES, serial, owner);
                let seed = record["seed"].as_u64().unwrap() + reseeded;
                recast_in(&unit.anchored(), &mut record, "kind", kind.into());
                recast_in(&unit.anchored(), &mut record, "seed", seed.into());
                unit
            })
            .collect();
        let units: Vec<&Path> = units.iter().map(Scratch::path).collect();
        let merges = ["first", "second"].map(|_| {
            state::publish(&run.anchored(), CELL_SAMPLES, b"stale\n").unwrap();
            let (exit, record) = merging(run.path(), &units, None);
            let stored = read(run.path(), RECORD).unwrap();
            let stored: Value = serde_json::from_str(&stored).unwrap();
            assert_eq!(stored, record, "{order:?}");
            let listed = record["units"].as_array().unwrap().iter();
            let listed: Vec<_> = listed.map(|unit| unit["state"].as_str()).collect();
            let states: Vec<_> = units.iter().map(|unit| unit.to_str()).collect();
            assert_eq!(listed, states, "the record that the next merge reads");
            let left = read(run.path(), CELL_SAMPLES);
            (exit, record["refusal"].clone(), left)
        });
        let expected = (1, Value::from(refusal), None);
        assert_eq!(merges, [expected.clone(), expected], "{order:?}");
    }
    let serials = [
        ("vol-0a", "vol0a"),
        ("vol-0a", "vol-0a"),
        ("vol0a", "vol-0a"),
    ];
    for kind in [super::binding::KIND, "hdd"] {
        for volume in [0, 1] {
            for (first, second) in serials {
                let mut pair = Pair::golden();
                recast(&mut pair, volume, "kind", kind.into());
                identified_as(&pair, 0, first, "nvme0n1");
                identified_as(&pair, 1, second, "nvme2n1");
                let refusal = refused(&pair, None);
                let one = "units 1 and 2 hold one device";
                let unit = volume + 1;
                assert_eq!(refusal, one, "unit {unit} of {kind}: {first} {second}");
            }
            let mut pair = Pair::golden();
            recast(&mut pair, volume, "kind", kind.into());
            identified_as(&pair, 0, "vol-0a", "nvme0n1");
            identified_as(&pair, 1, "vol0b", "nvme2n1");
            let refusal = refused(&pair, None);
            let other_kind = unit_named(&pair, 1, "differs from unit 1 in kind");
            assert_eq!(
                refusal,
                other_kind,
                "unit {} of {kind}: two serials",
                volume + 1
            );
        }
    }
}

#[test]
fn units_whose_identities_differ_in_bytes_are_refused() {
    for more in [true, false] {
        let pair = identified(1, |identity| {
            let bytes = identity["bytes"].as_u64().unwrap();
            let other = if more { bytes + 4096 } else { bytes - 4096 };
            identity["bytes"] = other.into();
        });
        let why = "differs from unit 1 in bytes";
        assert_eq!(refused(&pair, None), unit_named(&pair, 1, why), "{more}");
    }
}

/// A shared device or owner CPU takes refusal precedence over each unit's samples_sha256 mismatch, and the run's
/// record lists each unit's serial and namespace from its identity and its cpus, samples_sha256, shape_sha256,
/// generator and hugepages from its record.
#[test]
fn two_units_of_one_device_or_owner_cpu_are_refused_ahead_of_every_samples_file_and_listed() {
    type Change = fn(&mut Pair);
    let cases: [(&str, Change); 3] = [
        ("units 1 and 2 hold one device", |pair| {
            identified_as(pair, 1, "vol0a", "nvme2n1");
        }),
        ("units 1 and 2 hold one device", |pair| {
            identified_as(pair, 1, "vol0b", "nvme0n1");
        }),
        ("units 1 and 2 hold one owner CPU, 0", |pair| {
            let cpus = pair.records[0]["cpus"].clone();
            set(pair, 1, "cpus", cpus);
        }),
    ];
    let shapes = [shape("a", 0), shape("b", 1)];
    let arenas = shapes.each_ref().map(|shape| {
        let read: super::merge::Shaped = serde_json::from_value(shape.clone()).unwrap();
        read.charged(super::shape::Arena::Cell).unwrap()
    });
    let pages = [(0, 2, 6), (1, 3, 7)].map(|(at, more, free)| {
        let arena = arenas[at];
        json!({"share": arena + more, "arena": arena, "free": arena + free})
    });
    let values = [
        ("shape", shapes),
        ("hugepages", pages),
        ("generator", [share(1000), share(2000)]),
        (
            "samples_sha256",
            [sha256_of(b"one\n"), sha256_of(b"two\n")].map(Value::from),
        ),
    ];
    for (why, change) in cases {
        let mut pair = Pair::golden();
        change(&mut pair);
        for (key, both) in &values {
            for (at, value) in both.iter().enumerate() {
                set(&mut pair, at, key, value.clone());
            }
        }
        let samples = pair
            .units
            .each_ref()
            .map(|unit| unit.path().join(CELL_SAMPLES));
        for (at, body) in [b"overwritten one\n", b"overwritten two\n"]
            .iter()
            .enumerate()
        {
            state::publish(&pair.units[at].anchored(), CELL_SAMPLES, *body).unwrap();
        }
        let reads = Reads::of(&samples);
        let (exit, record) = pair.merged(None);
        assert_eq!(
            (exit, record["refusal"].as_str()),
            (1, Some(why)),
            "{record}"
        );
        let units = record["units"].as_array().unwrap();
        assert_eq!(units.len(), 2, "{record}");
        for (at, unit) in units.iter().enumerate() {
            let identity = read(pair.units[at].path(), IDENTITY).unwrap();
            let identity: Value = serde_json::from_str(&identity).unwrap();
            let written = &pair.records[at];
            let listed = ["serial", "namespace"].map(|key| &unit[key]);
            assert_eq!(listed, [&identity["serial"], &identity["namespace"]]);
            for key in ["cpus", "samples_sha256", "generator", "hugepages"] {
                assert_eq!(unit[key], written[key], "{why}: unit {at} {key}");
            }
            assert_eq!(
                unit["shape_sha256"], written["shape"]["sha256"],
                "{why}: unit {at}"
            );
            assert_eq!(unit["state"].as_str(), pair.units[at].path().to_str());
        }
        for key in ["samples_sha256", "shape_sha256", "generator", "hugepages"] {
            let [first, second] = [0, 1].map(|at| &units[at][key]);
            assert!(!first.is_null(), "{why}: {key}");
            assert_ne!(first, second, "{why}: the units differ in {key}");
        }
        let again = pair.merged(None);
        assert_eq!(again, (exit, record), "the refusal record is a merge's");
        assert_eq!(reads.queued(), 0, "{why}: no samples file's bytes are read");
        let body = std::fs::read(&samples[1]).unwrap();
        assert_eq!(body, b"overwritten two\n");
        assert!(
            reads.queued() > 0,
            "{why}: the watch reads the case's own read"
        );
    }
}

/// `Reads` owns an inotify descriptor whose watches queue `IN_ACCESS` events for reads of the watched files.
struct Reads(std::os::fd::OwnedFd);

impl Reads {
    fn of(paths: &[std::path::PathBuf]) -> Self {
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: `inotify_init1` takes no memory arguments.
        let made = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        let error = std::io::Error::last_os_error();
        assert!(made >= 0, "inotify_init1: {error}");
        // SAFETY: `made` is the open descriptor that `inotify_init1` returned, and no other owner holds it.
        let reads = Self(unsafe { std::os::fd::OwnedFd::from_raw_fd(made) });
        for path in paths {
            let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
            let descriptor = reads.0.as_raw_fd();
            // SAFETY: `name` is a NUL-terminated string that outlives the call.
            let watch =
                unsafe { libc::inotify_add_watch(descriptor, name.as_ptr(), libc::IN_ACCESS) };
            let error = std::io::Error::last_os_error();
            assert!(watch >= 0, "{}: {error}", path.display());
        }
        reads
    }

    /// `queued` returns the byte count from one queue read, or 0 if the queue is empty.
    fn queued(&self) -> usize {
        use std::os::fd::AsRawFd;
        let mut events = [0_u8; 4096];
        let (descriptor, room) = (self.0.as_raw_fd(), events.len());
        // SAFETY: `events` is valid for writes of `room` bytes through the call.
        let read = unsafe { libc::read(descriptor, events.as_mut_ptr().cast(), room) };
        match usize::try_from(read) {
            Ok(read) => read,
            Err(_) => {
                let error = std::io::Error::last_os_error();
                assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock, "{error}");
                0
            }
        }
    }
}

#[test]
fn a_run_directory_whose_record_is_no_merge_s_is_a_usage_refusal_that_removes_nothing() {
    let merge_s: Value = serde_json::from_str(&earlier_record()).unwrap();
    let (mut wider, mut narrower) = (merge_s.clone(), merge_s.clone());
    wider["other"] = 1.into();
    narrower.as_object_mut().unwrap().remove("bound_ppm");
    let mut replaced = narrower.clone();
    replaced["other"] = 1.into();
    assert_eq!(keys_of(&replaced).len(), keys_of(&merge_s).len());
    let texts: [(&str, String); 7] = [
        ("a unit's refusal record", String::new()),
        ("no JSON", "earlier\n".to_owned()),
        ("no object", "[]\n".to_owned()),
        ("a key more", format!("{wider}\n")),
        ("a key fewer", format!("{narrower}\n")),
        ("a key replaced", format!("{replaced}\n")),
        ("no line feed", earlier_record().trim_end().to_owned()),
    ];
    for (name, text) in texts {
        let pair = Pair::golden();
        let text = match name {
            "a unit's refusal record" => {
                let mut cut = pair.records[0].clone();
                (cut["exit"], cut["cut"]) = (1.into(), "step".into());
                format!("{cut}\n")
            }
            _ => text,
        };
        refused_keeping(&pair, &text, b"a unit's samples\n", name);
    }
    let pair = Pair::golden();
    let run = pair.run.path();
    state::publish(&pair.run.anchored(), RECORD, earlier_record().as_bytes()).unwrap();
    state::publish(&pair.run.anchored(), CELL_SAMPLES, b"earlier samples\n").unwrap();
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(MERGED));
    drop(pair);

    let mut former: Value = serde_json::from_str(&earlier_record()).unwrap();
    let fields = former.as_object_mut().unwrap();
    for key in ["clock", "compare", "journal"] {
        assert_eq!(fields.remove(key), Some(Value::Null), "{key}");
    }
    let pair = Pair::golden();
    let former = format!("{former}\n");
    state::publish(&pair.run.anchored(), RECORD, former.as_bytes()).unwrap();
    let (exit, record) = pair.merged(None);
    assert_eq!(
        (exit, &record["refusal"]),
        (0, &Value::Null),
        "the earlier build's record of no unit is replaced: {record}"
    );
}

#[test]
fn a_run_s_record_of_the_merge_s_keys_with_one_value_the_merge_never_writes_removes_nothing() {
    let golden = Pair::golden();
    let (exit, merged) = golden.merged(None);
    assert_eq!((exit, &merged["refusal"]), (0, &Value::Null), "{merged}");
    drop(golden);
    let unitless: Value = serde_json::from_str(&earlier_record()).unwrap();
    assert_eq!(keys_of(&unitless).len(), 26);
    let form = unitless["form"].as_u64().unwrap();
    let rows: [(&str, Value); 17] = [
        ("exit", "0".into()),
        ("units", 5.into()),
        ("samples_sha256", "x".repeat(64).into()),
        ("form", (form + 1).into()),
        ("exit", 0.into()),
        ("refusal", Value::Null),
        ("samples_sha256", "a".repeat(64).into()),
        ("refusal", 5.into()),
        ("phases", 5.into()),
        ("bound_ppm", "x".into()),
        ("run", 5.into()),
        ("shape", "x".into()),
        ("exit", 2.into()),
        ("bound_ppm", 0.into()),
        ("bound_ppm", 1_000_001.into()),
        ("run", "made-run-1".into()),
        ("seed", 0.into()),
    ];
    let mut changed = Vec::new();
    let mut unlisted = merged.clone();
    // The golden units state no rate, so their merge holds no `volume_rates`: the case of the rates holds that key.
    let unrated = |key: &&&str| !["form", "volume_rates"].contains(*key);
    for key in super::merge::COMPARED.iter().filter(unrated) {
        unlisted[*key] = Value::Null;
    }
    unlisted["units"] = json!([]);
    for phase in unlisted["phases"].as_array_mut().unwrap() {
        phase["units"] = json!([]);
    }
    changed.push(("exit 0 beside no unit".to_owned(), unlisted.clone()));
    unlisted["samples_sha256"] = Value::Null;
    (unlisted["exit"], unlisted["refusal"]) = (1.into(), "refused".into());
    changed.push(("five phases beside no unit".to_owned(), unlisted));
    for (key, value) in rows {
        let mut record = unitless.clone();
        record[key] = value.clone();
        changed.push((format!("unitless {key} {value}"), record));
    }
    type Change = fn(&mut Value);
    let nested: [(&str, Change); 18] = [
        ("exit 0 beside a null digest", |record| {
            record["samples_sha256"] = Value::Null;
        }),
        ("exit 0 beside a digest of other characters", |record| {
            record["samples_sha256"] = "x".repeat(64).into();
        }),
        ("exit 0 beside a digest of capital digits", |record| {
            record["samples_sha256"] = "A".repeat(64).into();
        }),
        ("exit 0 beside a digest of 63 digits", |record| {
            record["samples_sha256"] = "a".repeat(63).into();
        }),
        ("exit 1 beside a digest", |record| {
            let refusal = "cell-samples: PermissionDenied";
            (record["exit"], record["refusal"]) = (1.into(), refusal.into());
        }),
        ("a unit of a number", |record| record["units"][0] = 5.into()),
        ("a unit of another member", |record| {
            record["units"][0]["other"] = 1.into();
        }),
        ("a unit's serial of a number", |record| {
            record["units"][0]["serial"] = 5.into();
        }),
        ("a phase of a number", |record| {
            record["phases"][0] = 5.into()
        }),
        ("a phase of another member", |record| {
            record["phases"][0]["other"] = 1.into();
        }),
        ("a phase's unit of a number", |record| {
            record["phases"][0]["units"][0] = 5.into();
        }),
        ("a phase's unit of another member", |record| {
            record["phases"][0]["units"][0]["other"] = 1.into();
        }),
        (
            "the load and the steady under each other's names",
            |record| {
                record["phases"][0]["phase"] = "steady".into();
                record["phases"][1]["phase"] = "load".into();
            },
        ),
        ("a phase of one unit fewer", |record| {
            let entry = record["phases"][0]["units"].as_array_mut().unwrap().pop();
            for key in ["rows", "hit_bytes", "fill_bytes"] {
                let less = figure(record, 0, key) - entry.as_ref().unwrap()[key].as_u64().unwrap();
                record["phases"][0][key] = less.into();
            }
        }),
        ("four phases", |record| {
            drop(record["phases"].as_array_mut().unwrap().pop());
        }),
        ("six phases", |record| {
            let phases = record["phases"].as_array_mut().unwrap();
            phases.push(phases[4].clone());
        }),
        ("no phases beside exit 0", |record| {
            record["phases"] = json!([])
        }),
        ("a null kind beside units", |record| {
            record["kind"] = Value::Null
        }),
    ];
    for (name, change) in nested {
        let mut record = merged.clone();
        change(&mut record);
        changed.push((name.to_owned(), record));
    }
    for key in super::merge::COMPARED.iter().filter(unrated) {
        let stated = &merged[*key];
        let mut record = merged.clone();
        record[*key] = match stated {
            Value::String(_) => 5.into(),
            _ => "x".into(),
        };
        changed.push((format!("units beside a {key} of another type"), record));
        let stated = match *key {
            "shape" => shape("a", 0),
            "pool_bytes" => json!(1_u64 << 31),
            "recovery_share" => json!({"bytes": 67_108_864, "interval": 1_000_000, "owners": 1}),
            _ => stated.clone(),
        };
        assert!(!stated.is_null(), "{key}");
        let mut record = unitless.clone();
        record[*key] = stated;
        changed.push((format!("no unit beside a stated {key}"), record));
        if !["shape", "pool_bytes", "recovery_share"].contains(key) {
            let mut record = merged.clone();
            record[*key] = Value::Null;
            changed.push((format!("units beside a null {key}"), record));
        }
    }
    let pair = Pair::rows();
    for (name, record) in changed {
        assert_eq!(keys_of(&record), keys_of(&unitless), "{name}");
        let text = format!("{record}\n");
        refused_keeping(&pair, &text, b"earlier samples\n", &name);
    }
}

#[test]
fn a_merge_clears_its_own_record_at_each_end_of_the_generator_bound() {
    for (bound, exit) in [("1", 1), ("1000000", 0)] {
        let pair = Pair::golden();
        let first = pair.merged(Some(bound));
        assert_eq!(first.0, exit, "{bound}: {}", first.1);
        let stated = first.1["bound_ppm"].as_u64();
        assert_eq!(stated, bound.parse().ok(), "{bound}");
        let again = pair.merged(Some(bound));
        assert_eq!(again, first, "{bound}: the earlier record is a merge's");
    }
    let shares = golden_merged()["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|unit| unit["generator"]["share_ppm"].as_u64().unwrap())
        .max();
    let lowest = (shares.unwrap() + 1).to_string();
    let pair = Pair::golden();
    let first = pair.merged(Some(&lowest));
    let units = first.1["units"].as_array().map(Vec::len);
    assert_eq!((first.0, units), (0, Some(2)), "{lowest}: {}", first.1);
    let again = pair.merged(Some(&lowest));
    assert_eq!(
        again, first,
        "{lowest}: units at the lowest bound they pass"
    );
    drop(pair);
    let mut restated = golden_merged();
    restated["bound_ppm"] = 1.into();
    let text = format!("{restated}\n");
    let name = "units of the merge's own record at bound 1";
    refused_keeping(&Pair::rows(), &text, b"earlier samples\n", name);
}

fn golden_merged() -> Value {
    let golden = Pair::golden();
    let (exit, merged) = golden.merged(None);
    assert_eq!((exit, &merged["refusal"]), (0, &Value::Null), "{merged}");
    merged
}

fn cleared_over(record: &Value, name: &str) {
    let pair = Pair::golden();
    let run = pair.run.path();
    state::publish(
        &pair.run.anchored(),
        RECORD,
        format!("{record}\n").as_bytes(),
    )
    .unwrap();
    state::publish(&pair.run.anchored(), CELL_SAMPLES, b"earlier samples\n").unwrap();
    let (exit, merged) = pair.merged(None);
    let read_back = (exit, &merged["refusal"]);
    assert_eq!(read_back, (0, &Value::Null), "{name}: {merged}");
    assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(MERGED), "{name}");
}

fn figure(record: &Value, phase: usize, key: &str) -> u64 {
    record["phases"][phase][key].as_u64().unwrap()
}

fn entry_figure(record: &Value, phase: usize, unit: usize, key: &str) -> u64 {
    record["phases"][phase]["units"][unit][key]
        .as_u64()
        .unwrap()
}

fn entry_set(record: &mut Value, (phase, unit): (usize, usize), key: &str, value: u64) {
    let was = entry_figure(record, phase, unit, key);
    let sum = figure(record, phase, key) - was + value;
    record["phases"][phase]["units"][unit][key] = value.into();
    record["phases"][phase][key] = sum.into();
}

fn begun_at(record: &mut Value, phase: usize, at: u64) {
    record["phases"][phase]["begin_us"] = at.into();
    for unit in 0..2 {
        record["phases"][phase]["units"][unit]["begin_us"] = at.into();
    }
}

fn loaded_as(record: &mut Value, rows: u64, fill_bytes: u64) {
    for unit in 0..2 {
        entry_set(record, (0, unit), "rows", rows);
        entry_set(record, (0, unit), "fill_bytes", fill_bytes);
    }
}

fn steadied(record: &mut Value, rows: u64, hit_bytes: u64, fill_bytes: u64) {
    entry_set(record, (1, 0), "rows", rows);
    entry_set(record, (1, 0), "hit_bytes", hit_bytes);
    entry_set(record, (1, 0), "fill_bytes", fill_bytes);
}

fn lined_rows(record: &Value) -> u64 {
    (0..PHASES.len())
        .map(|phase| figure(record, phase, "rows"))
        .sum()
}

#[test]
fn a_run_s_record_whose_phases_its_units_entries_do_not_span_or_sum_removes_nothing() {
    let merged = golden_merged();
    for (k, phase) in PHASES.iter().enumerate() {
        for key in ["begin_us", "end_us"] {
            let entries = [0, 1].map(|unit| entry_figure(&merged, k, unit, key));
            assert_eq!(entries, [figure(&merged, k, key); 2], "{phase} {key}");
        }
    }
    type Change = fn(&mut Value);
    let refused: [(&str, Change); 32] = [
        ("a load of a command_us", |record| {
            record["phases"][0]["command_us"] = figure(record, 0, "begin_us").into();
        }),
        ("a steady of a command_us", |record| {
            record["phases"][1]["command_us"] = figure(record, 1, "begin_us").into();
        }),
        ("a saturation of a command_us", |record| {
            record["phases"][2]["command_us"] = figure(record, 2, "begin_us").into();
        }),
        ("a restart of a null command_us", |record| {
            record["phases"][3]["command_us"] = Value::Null;
        }),
        ("a refill of a null command_us", |record| {
            record["phases"][4]["command_us"] = Value::Null;
        }),
        ("a restart's command_us ahead of its begin_us", |record| {
            record["phases"][3]["command_us"] = (figure(record, 3, "begin_us") - 1).into();
        }),
        ("a restart's command_us behind its end_us", |record| {
            record["phases"][3]["command_us"] = (figure(record, 3, "end_us") + 1).into();
        }),
        ("a refill's command_us behind an entry's end_us", |record| {
            let at = figure(record, 4, "command_us");
            record["phases"][4]["units"][0]["end_us"] = (at - 1).into();
        }),
        (
            "a refill's command_us behind unit 2's end_us and ahead of unit 1's",
            |record| {
                let at = figure(record, 4, "command_us");
                assert!(at < entry_figure(record, 4, 0, "end_us"), "{record}");
                record["phases"][4]["units"][1]["end_us"] = (at - 1).into();
            },
        ),
        ("a load's begin_us behind its entries' earliest", |record| {
            record["phases"][0]["begin_us"] = (figure(record, 0, "begin_us") + 1).into();
        }),
        (
            "a load's begin_us ahead of its entries' earliest",
            |record| {
                record["phases"][0]["begin_us"] = (figure(record, 0, "begin_us") - 1).into();
            },
        ),
        ("a load's end_us ahead of its entries' latest", |record| {
            record["phases"][0]["end_us"] = (figure(record, 0, "end_us") - 1).into();
        }),
        ("a load's end_us behind its entries' latest", |record| {
            record["phases"][0]["end_us"] = (figure(record, 0, "end_us") + 1).into();
        }),
        ("a steady entry that ends before it begins", |record| {
            let end_us = entry_figure(record, 1, 0, "end_us");
            record["phases"][1]["units"][0]["begin_us"] = (end_us + 1).into();
        }),
        ("a steady of rows one above its entries' sum", |record| {
            record["phases"][1]["rows"] = (figure(record, 1, "rows") + 1).into();
        }),
        (
            "a steady of hit_bytes one below its entries' sum",
            |record| {
                record["phases"][1]["hit_bytes"] = (figure(record, 1, "hit_bytes") - 1).into();
            },
        ),
        (
            "a steady of fill_bytes one above its entries' sum",
            |record| {
                record["phases"][1]["fill_bytes"] = (figure(record, 1, "fill_bytes") + 1).into();
            },
        ),
        ("a saturation of rows that wrap past u64", |record| {
            let rows = entry_figure(record, 2, 1, "rows");
            record["phases"][2]["units"][0]["rows"] = u64::MAX.into();
            record["phases"][2]["rows"] = (rows - 1).into();
        }),
        ("a steady that begins before the load ends", |record| {
            begun_at(record, 1, figure(record, 0, "end_us") - 1);
        }),
        ("a refill that begins before the restart ends", |record| {
            begun_at(record, 4, figure(record, 3, "end_us") - 1);
        }),
        ("a load entry of unit 1 at hit_bytes 1", |record| {
            entry_set(record, (0, 0), "hit_bytes", 1);
        }),
        ("a refill entry of unit 1 at hit_bytes 1", |record| {
            entry_set(record, (4, 0), "hit_bytes", 1);
        }),
        ("unit 2's load entry one row above unit 1's", |record| {
            let rows = entry_figure(record, 0, 1, "rows");
            entry_set(record, (0, 1), "rows", rows + 1);
        }),
        ("a load of 0 rows and 0 bytes in both entries", |record| {
            for unit in 0..2 {
                entry_set(record, (0, unit), "rows", 0);
                entry_set(record, (0, unit), "fill_bytes", 0);
            }
        }),
        ("a steady entry of 0 rows beside its bytes", |record| {
            let bytes = ["hit_bytes", "fill_bytes"].map(|key| entry_figure(record, 1, 0, key));
            assert_ne!(bytes, [0, 0], "{record}");
            entry_set(record, (1, 0), "rows", 0);
        }),
        (
            "a saturation entry one byte above its unit's generator hit_bytes",
            |record| {
                let hit_bytes = record["units"][0]["generator"]["hit_bytes"]
                    .as_u64()
                    .unwrap();
                entry_set(record, (2, 0), "hit_bytes", hit_bytes + 1);
            },
        ),
        (
            "a saturation one microsecond longer than its units' generator span_us",
            |record| {
                let end_us = figure(record, 2, "end_us") + 1;
                record["phases"][2]["end_us"] = end_us.into();
                for unit in 0..2 {
                    record["phases"][2]["units"][unit]["end_us"] = end_us.into();
                }
            },
        ),
        (
            "a load of 8 rows and 7 fill bytes in each entry",
            |record| {
                loaded_as(record, 8, 7);
            },
        ),
        (
            "a steady entry of one row of one hit byte and one fill byte",
            |record| steadied(record, 1, 1, 1),
        ),
        (
            "a steady entry one byte above its rows' largest objects beside its fill bytes",
            |record| {
                let [rows, fill_bytes] =
                    ["rows", "fill_bytes"].map(|key| entry_figure(record, 1, 0, key));
                let filled = fill_bytes.div_ceil(super::merge::ROW_BYTES_MAX);
                let most = (rows - filled) * super::merge::ROW_BYTES_MAX;
                entry_set(record, (1, 0), "hit_bytes", most + 1);
            },
        ),
        ("steady entries of 2^63 - 1 rows", |record| {
            for unit in 0..2 {
                entry_set(record, (1, unit), "rows", (1 << 63) - 1);
            }
        }),
        (
            "rows whose shortest lines pass the merged file's limit by one",
            |record| {
                let rows = lined_rows(record);
                let room = FILE_LIMIT / super::merge::ROW_LINE_MIN - rows;
                let at = entry_figure(record, 1, 0, "rows");
                entry_set(record, (1, 0), "rows", at + room + 1);
            },
        ),
    ];
    let pair = Pair::rows();
    for (name, change) in refused {
        let mut record = merged.clone();
        change(&mut record);
        assert_ne!(record, merged, "{name}");
        let text = format!("{record}\n");
        refused_keeping(&pair, &text, b"earlier samples\n", name);
    }
    drop(pair);
    let admitted: [(&str, Change); 9] = [
        ("a restart's command_us at its begin_us", |record| {
            record["phases"][3]["command_us"] = figure(record, 3, "begin_us").into();
        }),
        (
            "a refill's command_us ahead of unit 2's begin_us",
            |record| {
                let at = figure(record, 4, "command_us");
                record["phases"][4]["units"][1]["begin_us"] = (at + 1).into();
            },
        ),
        (
            "a refill's command_us at its entries' earliest end_us",
            |record| {
                let end_us = figure(record, 4, "end_us");
                record["phases"][4]["command_us"] = end_us.into();
                record["phases"][4]["units"][1]["end_us"] = (end_us + 1).into();
                record["phases"][4]["end_us"] = (end_us + 1).into();
            },
        ),
        ("a steady that begins as the load ends", |record| {
            begun_at(record, 1, figure(record, 0, "end_us"));
        }),
        ("a steady entry that ends as it begins", |record| {
            let end_us = entry_figure(record, 1, 0, "end_us");
            record["phases"][1]["units"][0]["begin_us"] = end_us.into();
        }),
        (
            "a steady entry whose hit bytes take the largest objects of every row its fill bytes leave",
            |record| {
                let [rows, fill_bytes] =
                    ["rows", "fill_bytes"].map(|key| entry_figure(record, 1, 0, key));
                let filled = fill_bytes.div_ceil(super::merge::ROW_BYTES_MAX);
                let most = (rows - filled) * super::merge::ROW_BYTES_MAX;
                entry_set(record, (1, 0), "hit_bytes", most);
            },
        ),
        (
            "a load of 8 rows and 8 fill bytes in each entry",
            |record| {
                loaded_as(record, 8, 8);
            },
        ),
        (
            "a steady entry of two rows of one hit byte and one fill byte",
            |record| steadied(record, 2, 1, 1),
        ),
        (
            "rows whose shortest lines fill the merged file's limit",
            |record| {
                let rows = lined_rows(record);
                let room = FILE_LIMIT / super::merge::ROW_LINE_MIN - rows;
                let at = entry_figure(record, 1, 0, "rows");
                entry_set(record, (1, 0), "rows", at + room);
            },
        ),
    ];
    for (name, change) in admitted {
        let mut record = merged.clone();
        change(&mut record);
        assert_ne!(record, merged, "{name}");
        cleared_over(&record, name);
    }
}

fn shaped_merged() -> Value {
    let mut pair = Pair::golden();
    set(&mut pair, 0, "shape", shape("a", 0));
    set(&mut pair, 1, "shape", shape("b", 0));
    let (exit, merged) = pair.merged(None);
    assert_eq!((exit, &merged["shape"]), (0, &shape("a", 0)), "{merged}");
    merged
}

#[test]
fn a_run_s_record_whose_shape_is_not_the_one_unit_1_s_shape_digest_names_removes_nothing() {
    let shaped = shaped_merged();
    let unshaped = golden_merged();
    let digests = [&shaped, &unshaped].map(|record| record["units"][0]["shape_sha256"].clone());
    assert_eq!(digests, ["a".repeat(64).into(), Value::Null]);
    assert!(unshaped["shape"].is_null(), "{unshaped}");
    let (mut nulled, mut other, mut stated_other) =
        (shaped.clone(), shaped.clone(), shaped.clone());
    nulled["units"][0]["shape_sha256"] = Value::Null;
    other["units"][0]["shape_sha256"] = "b".repeat(64).into();
    stated_other["shape"]["sha256"] = "b".repeat(64).into();
    let mut unstated = unshaped.clone();
    unstated["units"][0]["shape_sha256"] = "a".repeat(64).into();
    let rows = [
        ("a stated shape beside unit 1's null shape digest", nulled),
        (
            "a stated shape beside another shape digest of unit 1",
            other,
        ),
        (
            "a stated shape of another sha256 than unit 1's",
            stated_other,
        ),
        ("a null shape beside unit 1's shape digest", unstated),
    ];
    let pair = Pair::rows();
    for (name, record) in rows {
        let text = format!("{record}\n");
        refused_keeping(&pair, &text, b"earlier samples\n", name);
    }
    drop(pair);
    cleared_over(&shaped, "a stated shape beside unit 1's shape digest");
    let mut differed = unshaped;
    differed["units"][1]["shape_sha256"] = "b".repeat(64).into();
    (differed["phases"], differed["samples_sha256"]) = (json!([]), Value::Null);
    let state = differed["units"][1]["state"].as_str().unwrap();
    let refusal = format!("unit 2 {state}: differs from unit 1 in shape");
    (differed["exit"], differed["refusal"]) = (1.into(), refusal.into());
    cleared_over(&differed, "a null shape beside unit 2's shape digest");
}

fn unit_listing(record: &Value, count: usize) -> Value {
    let mut listing = record.clone();
    let unit = &listing["units"][0];
    let state = unit["state"].as_str().unwrap();
    let units = (0..count).map(|k| {
        let mut unit = unit.clone();
        unit["state"] = format!("{state}-{k}").into();
        unit
    });
    listing["units"] = Value::Array(units.collect());
    (listing["phases"], listing["samples_sha256"]) = (json!([]), Value::Null);
    let refusal = "units 1 and 2 hold one device";
    (listing["exit"], listing["refusal"]) = (1.into(), refusal.into());
    listing
}

type Rows = Vec<(String, Value)>;

fn phased_listing(record: &Value, count: usize) -> Value {
    let mut listing = record.clone();
    let unit = &record["units"][0];
    let state = unit["state"].as_str().unwrap();
    let units = (0..count).map(|k| {
        let mut unit = unit.clone();
        unit["state"] = format!("{state}-{k}").into();
        unit["serial"] = format!("vol0{k:02x}").into();
        unit["namespace"] = format!("nvme{k}n1").into();
        unit["cpus"] = json!({"owner": k, "recovery": 1});
        unit
    });
    listing["units"] = Value::Array(units.collect());
    let times = count as u64;
    for phase in listing["phases"].as_array_mut().unwrap() {
        let entry = phase["units"][0].clone();
        for key in ["rows", "hit_bytes", "fill_bytes"] {
            phase[key] = (entry[key].as_u64().unwrap() * times).into();
        }
        phase["units"] = Value::Array(vec![entry; count]);
    }
    assert!(lined_rows(&listing) * super::merge::ROW_LINE_MIN <= FILE_LIMIT);
    listing
}

fn copied_members(merged: &Value) -> (Rows, Rows) {
    let generator = &merged["units"][0]["generator"];
    let figure = |key: &str| generator[key].as_u64().unwrap();
    let bound_ppm = merged["bound_ppm"].as_u64().unwrap();
    assert_eq!(bound_ppm, BOUND_PPM, "{merged}");
    let (hit_bytes, pattern_us, span_us) =
        (figure("hit_bytes"), figure("pattern_us"), figure("span_us"));
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut changed = generator.clone();
        change(&mut changed);
        changed
    };
    let under = hit_bytes - 1;
    let compared = json!({
        "compared_bytes": under,
        "share_ppm": share_ppm(under, pattern_us, span_us).unwrap(),
    });
    let pages =
        |share: u64, arena: u64, free: u64| json!({"share": share, "arena": arena, "free": free});
    let state = merged["units"][0]["state"].as_str().unwrap();
    let refused: [(&str, usize, &str, Value); 18] = [
        (
            "unit 1's opens of a refused restart",
            0,
            "opens",
            json!({"load": "cold", "restart": "refused", "refill": "cold"}),
        ),
        (
            "unit 2's opens of no refill",
            1,
            "opens",
            json!({"load": "cold", "restart": "warm"}),
        ),
        ("unit 1's serial of nothing", 0, "serial", "".into()),
        ("unit 2's serial of a /b", 1, "serial", "a /b".into()),
        ("unit 1's namespace of nothing", 0, "namespace", "".into()),
        ("unit 2's namespace of a/b", 1, "namespace", "a/b".into()),
        (
            "unit 2's generator share at the record's bound_ppm",
            1,
            "generator",
            share(bound_ppm),
        ),
        (
            "unit 1's generator share one above its quotient",
            0,
            "generator",
            changed(&|generator| generator["share_ppm"] = (figure("share_ppm") + 1).into()),
        ),
        (
            "unit 2's generator of pattern_bytes 0",
            1,
            "generator",
            changed(&|generator| generator["pattern_bytes"] = 0.into()),
        ),
        (
            "unit 1's generator of pattern_us 0",
            0,
            "generator",
            changed(&|generator| generator["pattern_us"] = 0.into()),
        ),
        (
            "unit 2's generator of compared_bytes under its hit_bytes",
            1,
            "generator",
            changed(&|generator| {
                for key in ["compared_bytes", "share_ppm"] {
                    generator[key] = compared[key].clone();
                }
            }),
        ),
        (
            "unit 1's hugepages of an arena of 0",
            0,
            "hugepages",
            pages(4, 0, 8),
        ),
        (
            "unit 2's hugepages of an arena above the share",
            1,
            "hugepages",
            pages(4, 5, 8),
        ),
        ("unit 1's state of x", 0, "state", "x".into()),
        ("unit 2's state of /a/../b", 1, "state", "/a/../b".into()),
        (
            "unit 2's state of unit 1's path and a second path behind a colon",
            1,
            "state",
            format!("{state}:/b").into(),
        ),
        ("unit 2's state of unit 1's path", 1, "state", state.into()),
        (
            "unit 2's state of unit 1's path with a trailing /",
            1,
            "state",
            format!("{state}/").into(),
        ),
    ];
    let admitted: [(&str, usize, &str, Value); 5] = [
        (
            "unit 1's opens of a cold restart under the closed journal",
            0,
            "opens",
            json!({"load": "cold", "restart": "cold", "refill": "cold"}),
        ),
        (
            "unit 2's namespace of one letter",
            1,
            "namespace",
            "n".into(),
        ),
        (
            "unit 2's generator share one below the record's bound_ppm",
            1,
            "generator",
            share(bound_ppm - 1),
        ),
        (
            "unit 1's hugepages of an arena at its share and its free count",
            0,
            "hugepages",
            pages(4, 4, 4),
        ),
        ("unit 2's state of /a/./b", 1, "state", "/a/./b".into()),
    ];
    let mut paged = merged.clone();
    for unit in 0..2 {
        paged["units"][unit]["hugepages"] = pages(4, 1, 8);
    }
    let rows = |rows: &[(&str, usize, &str, Value)]| {
        let each = rows.iter().map(|(name, at, key, value)| {
            let mut record = match *key {
                "hugepages" => paged.clone(),
                _ => merged.clone(),
            };
            record["units"][*at][*key] = value.clone();
            ((*name).to_owned(), record)
        });
        each.collect::<Rows>()
    };
    let (mut refused, mut admitted) = (rows(&refused), rows(&admitted));
    let stated = "s".repeat(20);
    let serial = rows(&[(
        "unit 2's serial of 20 characters outside the volume ID form",
        1,
        "serial",
        stated.as_str().into(),
    )]);
    match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => refused.extend(serial),
        false => admitted.extend(serial),
    }
    (refused, admitted)
}

#[test]
fn a_run_s_record_of_a_value_no_unit_the_merge_admits_holds_removes_nothing() {
    let merged = golden_merged();
    let shaped = shaped_merged();
    let mut changed: Vec<(String, Value)> = Vec::new();
    let digests = [
        "x".repeat(64),
        "A".repeat(64),
        "a".repeat(63),
        "a".repeat(65),
    ];
    for key in ["executable_sha256", "tools_sha256", "workload_sha256"] {
        for digest in &digests {
            let mut record = merged.clone();
            record[key] = digest.as_str().into();
            changed.push((format!("a {key} of {digest}"), record));
        }
    }
    let texts: [(&str, Value); 11] = [
        ("commit", "a".repeat(41).into()),
        ("commit", "a".repeat(39).into()),
        ("commit", "x".repeat(40).into()),
        ("commit", "A".repeat(40).into()),
        ("seed", (1u64 << 24).into()),
        ("class", "other".into()),
        ("run", "a run".into()),
        ("run", "".into()),
        ("run", "r".repeat(65).into()),
        ("kind", "Ebs".into()),
        ("kind", "".into()),
    ];
    for (key, value) in texts {
        let mut record = merged.clone();
        record[key] = value.clone();
        changed.push((format!("a {key} of {value}"), record));
    }
    let mut record = shaped.clone();
    record["shape"]["sha256"] = "x".repeat(64).into();
    record["units"][0]["shape_sha256"] = "x".repeat(64).into();
    changed.push(("a shape and unit 1's digest of 64 x".to_owned(), record));
    let shapes: [(&str, &[(&str, u64)]); 2] = [
        ("no shape of the input check", &[("table_depth", 193)]),
        (
            "a shape above a byte bound",
            &[("read_ops", 20_000), ("buffer_bytes", 1 << 21)],
        ),
    ];
    for (name, members) in shapes {
        let mut record = shaped.clone();
        for (member, value) in members {
            record["shape"][*member] = (*value).into();
        }
        changed.push((name.to_owned(), record));
    }
    let bound = u64::from(spdk_sys::RTE_MAX_LCORE);
    let most = crate::storage::MAX_CPUS as u64;
    let units: [(&str, usize, &str, Value); 7] = [
        (
            "unit 1's samples digest of 64 x",
            0,
            "samples_sha256",
            "x".repeat(64).into(),
        ),
        (
            "unit 2's samples digest of nothing",
            1,
            "samples_sha256",
            "".into(),
        ),
        (
            "unit 2's samples digest of 63 digits",
            1,
            "samples_sha256",
            "a".repeat(63).into(),
        ),
        (
            "unit 2's shape digest of 64 x",
            1,
            "shape_sha256",
            "x".repeat(64).into(),
        ),
        (
            "unit 1's owner at the driver's bound",
            0,
            "cpus",
            json!({"owner": bound, "recovery": 1}),
        ),
        (
            "unit 2's recovery count of 0",
            1,
            "cpus",
            json!({"owner": 2, "recovery": 0}),
        ),
        (
            "unit 2's recovery count at the set's capacity",
            1,
            "cpus",
            json!({"owner": 2, "recovery": most}),
        ),
    ];
    for (name, at, key, value) in units {
        let mut record = merged.clone();
        record["units"][at][key] = value;
        changed.push((name.to_owned(), record));
    }
    let (members, admitted) = copied_members(&merged);
    changed.extend(members);
    changed.push(("65 units".to_owned(), unit_listing(&merged, 65)));
    let phased = phased_listing(&merged, 65);
    changed.push(("65 units beside phases".to_owned(), phased));
    let arrayed = |object: &Value, members: &[&str]| {
        let values: Vec<Value> = members
            .iter()
            .map(|member| object[*member].clone())
            .collect();
        assert_eq!(
            object.as_object().map(|object| object.len()),
            Some(values.len())
        );
        Value::from(values)
    };
    let unit = [
        "state",
        "serial",
        "namespace",
        "cpus",
        "samples_sha256",
        "shape_sha256",
        "generator",
        "hugepages",
        "clock_cause",
        "shape_selected",
        "shape_run",
        "shape_product",
        "opens",
    ];
    let phase = [
        "phase",
        "begin_us",
        "command_us",
        "end_us",
        "units",
        "rows",
        "hit_bytes",
        "fill_bytes",
    ];
    let entry = ["begin_us", "end_us", "rows", "hit_bytes", "fill_bytes"];
    let mut record = merged.clone();
    record["units"][1] = arrayed(&merged["units"][1], &unit);
    changed.push(("unit 2 as an array of its values".to_owned(), record));
    let mut record = merged.clone();
    record["phases"][3] = arrayed(&merged["phases"][3], &phase);
    changed.push(("the restart as an array of its values".to_owned(), record));
    let mut record = merged.clone();
    let at = &merged["phases"][1]["units"][1];
    record["phases"][1]["units"][1] = arrayed(at, &entry);
    changed.push((
        "unit 2's steady entry as an array of its values".to_owned(),
        record,
    ));
    let pair = Pair::rows();
    let run = pair.run.path().to_str().unwrap();
    for at in [0, 1] {
        let mut record = merged.clone();
        record["units"][at]["state"] = run.into();
        changed.push((
            format!("unit {}'s state of the run's directory", at + 1),
            record,
        ));
        let mut record = merged.clone();
        let state = record["units"][at]["state"].as_str().unwrap();
        record["units"][at]["state"] = format!("{state}\u{0}").into();
        changed.push((format!("unit {}'s state holding a NUL", at + 1), record));
    }
    for (name, record) in changed {
        assert_ne!(record, merged, "{name}");
        let text = format!("{record}\n");
        refused_keeping(&pair, &text, b"earlier samples\n", &name);
    }
    drop(pair);
    let mut edges = vec![("64 units".to_owned(), unit_listing(&merged, 64))];
    let phased = phased_listing(&merged, 64);
    edges.push(("64 units beside phases".to_owned(), phased));
    let texts: [(&str, Value); 2] = [
        ("seed", ((1u64 << 24) - 1).into()),
        ("commit", "0".repeat(40).into()),
    ];
    for (key, value) in texts {
        let mut record = merged.clone();
        record[key] = value.clone();
        edges.push((format!("a {key} of {value}"), record));
    }
    let mut record = merged.clone();
    let cpus = json!({"owner": bound - 1, "recovery": most - 1});
    record["units"][0]["cpus"] = cpus;
    edges.push(("unit 1's cpus at each bound".to_owned(), record));
    edges.extend(admitted);
    for (name, record) in edges {
        assert_ne!(record, merged, "{name}");
        cleared_over(&record, &name);
    }
}

#[test]
fn a_run_s_record_of_exit_1_beside_an_empty_refusal_removes_nothing() {
    let unitless: Value = serde_json::from_str(&earlier_record()).unwrap();
    let merged = golden_merged();
    let mut phased = merged.clone();
    (phased["exit"], phased["samples_sha256"]) = (1.into(), Value::Null);
    let records = [
        ("no unit", unitless, "x"),
        (
            "two units and no phase",
            unit_listing(&merged, 2),
            "units 1 and 2 hold one device",
        ),
        (
            "two units and five phases",
            phased,
            "cell-samples: PermissionDenied",
        ),
    ];
    for (name, mut record, written) in records {
        record["refusal"] = "".into();
        let text = format!("{record}\n");
        refused_keeping(&Pair::golden(), &text, b"earlier samples\n", name);
        record["refusal"] = written.into();
        cleared_over(&record, name);
    }
}

fn refusing(record: &Value, refusal: &str) -> Value {
    let mut record = record.clone();
    (record["phases"], record["samples_sha256"]) = (json!([]), Value::Null);
    (record["exit"], record["refusal"]) = (1.into(), refusal.into());
    record
}

fn unit_of(record: &Value, at: usize) -> String {
    let state = record["units"][at]["state"].as_str().unwrap();
    format!("unit {} {state}: ", at + 1)
}

/// The merge accepts a refusal record only if its `refusal` text matches a failure the merge can report at the step
/// indicated by `units` and `phases`.
#[test]
fn a_run_s_record_whose_refusal_the_merge_writes_at_no_step_its_units_and_phases_name_removes_nothing()
 {
    let merged = golden_merged();
    let mut phased = merged.clone();
    (phased["exit"], phased["samples_sha256"]) = (1.into(), Value::Null);
    let with = |record: &Value, refusal: &str| {
        let mut record = record.clone();
        record["refusal"] = refusal.into();
        record
    };
    let one_device = unit_listing(&merged, 2);
    let mut one_owner = merged.clone();
    one_owner["units"][1]["cpus"] = merged["units"][0]["cpus"].clone();
    let owner = merged["units"][0]["cpus"]["owner"].as_u64().unwrap();
    let owned = format!("units 1 and 2 hold one owner CPU, {owner}");
    let one_owner = refusing(&one_owner, &owned);
    let unit_2 = unit_of(&merged, 1);
    let kind = format!("{unit_2}differs from unit 1 in kind");
    let mut unpaged = merged.clone();
    unpaged["units"][0]["hugepages"] = json!({"share": 4, "arena": 1, "free": 8});
    let pages_differ =
        format!("{unit_2}hugepages set in one unit and not another, or shares that differ");
    let refused = [
        (
            "five phases beside one device",
            with(&phased, "units 1 and 2 hold one device"),
        ),
        ("five phases beside a text of no step", with(&phased, "x")),
        (
            "five phases beside a note and a text of no step",
            with(&phased, "cell-samples: PermissionDenied; x"),
        ),
        (
            "five phases beside a note of a kind in lowercase",
            with(&phased, "cell-samples: permission denied"),
        ),
        (
            "five phases beside another writer's entry of a kind that the merge writes with none",
            with(
                &phased,
                "cell-samples: another writer's entry stays: StorageFull",
            ),
        ),
        (
            "units of one device beside a text of no step",
            with(&one_device, "x"),
        ),
        (
            "units of one device beside another pair",
            with(&one_device, "units 1 and 3 hold one device"),
        ),
        (
            "units of one device beside one owner CPU",
            with(&one_device, &owned),
        ),
        (
            "units of one device beside a later step's refusal",
            with(&one_device, &kind),
        ),
        (
            "units of one owner CPU beside one device",
            with(&one_owner, "units 1 and 2 hold one device"),
        ),
        (
            "units apart beside one device",
            refusing(&merged, "units 1 and 2 hold one device"),
        ),
        (
            "units apart beside a refusal that names no unit's path",
            refusing(&merged, "unit 2 differs from unit 1 in kind"),
        ),
        (
            "units apart beside a note alone",
            refusing(&merged, "cell-record: PermissionDenied"),
        ),
        (
            "units of one setting of hugepages beside the refusal of two",
            refusing(&merged, &pages_differ),
        ),
    ];
    let pair = Pair::rows();
    for (name, record) in refused {
        assert_ne!(record, merged, "{name}");
        let text = format!("{record}\n");
        refused_keeping(&pair, &text, b"earlier samples\n", name);
    }
    drop(pair);
    let noted =
        "cell-samples: PermissionDenied; cell-samples: its removal failed: PermissionDenied";
    let rewritten = "cell-record: StorageFull; cell-record: its rewrite failed: Other";
    let state = merged["units"][0]["state"].as_str().unwrap();
    let stepped = format!(
        "the units were not in step: {state} begins steady at 1, before {state} ended load at 2"
    );
    let load =
        format!("{unit_2}its load holds 2 fills of 3 bytes, and unit 1's 1 fills of 3 bytes");
    let admitted = [
        ("five phases beside two notes", with(&phased, noted)),
        (
            "five phases beside a rewrite's notes",
            with(&phased, rewritten),
        ),
        (
            "five phases beside a failed print",
            with(&phased, "standard output: BrokenPipe"),
        ),
        (
            "units of one device beside its refusal and a note",
            with(
                &one_device,
                "units 1 and 2 hold one device; cell-record: its removal failed: PermissionDenied",
            ),
        ),
        ("units of one owner CPU beside its refusal", one_owner),
        (
            "units apart beside a compared key's refusal",
            refusing(&merged, &kind),
        ),
        (
            "units apart beside a load's refusal",
            refusing(&merged, &load),
        ),
        (
            "units apart beside a step's refusal",
            refusing(&merged, &stepped),
        ),
        (
            "units apart beside the merged file's limit",
            refusing(
                &merged,
                &format!("the merged file would pass {FILE_LIMIT} bytes"),
            ),
        ),
        (
            "units apart beside a sum past u64",
            refusing(&merged, "the sums of steady pass u64"),
        ),
        (
            "units of two settings of hugepages beside their refusal",
            refusing(&unpaged, &pages_differ),
        ),
    ];
    for (name, record) in admitted {
        cleared_over(&record, name);
    }
}

/// A merge's record whose refusal states another writer's samples file alone is the merge's own. The next merge refuses
/// beside the samples file that stands there, whoever wrote it, and both files stay as they were. With no samples file
/// beside it the record is cleared like every other refusal.
///
/// The case makes that refusal itself, and the merge's reader accepts it. The case of the withdrawal reads the refusal
/// that a real merge writes, which states the cause of its failure as well.
#[test]
fn a_record_refused_for_another_writer_s_entry_alone_keeps_both_files_while_a_samples_file_stands()
{
    let mut record = golden_merged();
    (record["exit"], record["samples_sha256"]) = (1.into(), Value::Null);
    record["refusal"] = format!("{CELL_SAMPLES}: {KEPT}").into();
    let pair = Pair::golden();
    let text = format!("{record}\n");
    refused_keeping(&pair, &text, b"another writer's samples\n", "a file there");
    std::fs::remove_file(pair.run.path().join(CELL_SAMPLES)).unwrap();
    let (exit, merged) = pair.merged(None);
    assert_eq!(
        (exit, &merged["refusal"]),
        (0, &Value::Null),
        "no file there"
    );
}

type Changes<'c> = &'c [(usize, &'c str, Value)];

#[test]
fn a_run_s_record_of_phases_whose_units_the_merge_refuses_together_removes_nothing() {
    let merged = golden_merged();
    let pages = |share: u64, free: u64| json!({"share": share, "arena": 1, "free": free});
    let unit_1 = |key: &str| merged["units"][0][key].clone();
    let rows: [(&str, Changes<'_>); 9] = [
        (
            "unit 2 of unit 1's owner CPU",
            &[(1, "cpus", unit_1("cpus"))],
        ),
        (
            "unit 2 of unit 1's namespace",
            &[(1, "namespace", unit_1("namespace"))],
        ),
        (
            "unit 2 of unit 1's serial",
            &[(1, "serial", unit_1("serial"))],
        ),
        (
            "a shape digest in unit 2 alone",
            &[(1, "shape_sha256", "b".repeat(64).into())],
        ),
        (
            "hugepages in unit 2 alone",
            &[(1, "hugepages", pages(4, 8))],
        ),
        (
            "shares of 4 and 5",
            &[
                (0, "hugepages", pages(4, 10)),
                (1, "hugepages", pages(5, 10)),
            ],
        ),
        (
            "shares of 4 and 4 past a free count of 7",
            &[(0, "hugepages", pages(4, 7)), (1, "hugepages", pages(4, 7))],
        ),
        (
            "shares of 1 and 1 past a free count of 1",
            &[(0, "hugepages", pages(1, 1)), (1, "hugepages", pages(1, 1))],
        ),
        (
            "unit 1's owner CPU in unit 2 under another recovery count",
            &[(
                1,
                "cpus",
                json!({"owner": unit_1("cpus")["owner"], "recovery": 3}),
            )],
        ),
    ];
    let changed = |changes: Changes<'_>| {
        let mut record = merged.clone();
        for (at, key, value) in changes {
            record["units"][*at][*key] = value.clone();
        }
        record
    };
    let mut shaped = shaped_merged();
    shaped["units"][1]["shape_sha256"] = Value::Null;
    let pair = Pair::rows();
    let refused = rows.iter().map(|(name, changes)| (*name, changed(changes)));
    for (name, record) in refused.chain([("a shape digest in unit 1 alone", shaped)]) {
        assert_ne!(record, merged, "{name}");
        let text = format!("{record}\n");
        refused_keeping(&pair, &text, b"earlier samples\n", name);
    }
    drop(pair);
    let admitted: [(&str, Changes<'_>); 3] = [
        (
            "shares of 4 and 4 within a free count of 8",
            &[(0, "hugepages", pages(4, 8)), (1, "hugepages", pages(4, 8))],
        ),
        (
            "shares of 4 and 4 within unit 2's free count of 8",
            &[(0, "hugepages", pages(4, 7)), (1, "hugepages", pages(4, 8))],
        ),
        (
            "unit 2 of another owner CPU, namespace and serial",
            &[
                (1, "cpus", json!({"owner": 5, "recovery": 1})),
                (1, "namespace", "nvme5n1".into()),
                (1, "serial", "vol0c".into()),
            ],
        ),
    ];
    for (name, changes) in admitted {
        cleared_over(&changed(changes), name);
    }
    cleared_over(&shaped_merged(), "a shape digest in each unit");
}

fn arena_merged(file: &[u8], share: u64) -> (Value, u64) {
    let read = super::shape::Record::parse(file).unwrap();
    let shaped = read.json();
    let measured = Shape {
        record: Some(read),
        ..plan().shape
    };
    let pages = hugepaged(Some(share), (measured.cell_pools(), (0, 0)), |_| {
        Some(2 * share)
    });
    let pages = pages.unwrap().unwrap();
    let mut pair = Pair::golden();
    reshaped(&mut pair, &shaped);
    for at in 0..2 {
        set(&mut pair, at, "hugepages", pages.clone());
    }
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    (record, pages["arena"].as_u64().unwrap())
}

#[test]
fn a_run_s_record_whose_hugepages_state_another_arena_than_its_shape_s_pools_take_removes_nothing()
{
    let large = br#"{"read_ops":2,"read_commands":4,"read_ahead":1,"buffer_bytes":2097152,"table_depth":8,"metadata_commands":1}"#;
    let small = br#"{"read_ops":2,"read_commands":4,"read_ahead":1,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let (large, taken) = arena_merged(large, 64);
    let (small, least) = arena_merged(small, 2);
    assert_eq!((taken, least), (33, 1), "{large} {small}");
    let pages = |share: u64, arena: u64| json!({"share": share, "arena": arena, "free": 2 * share});
    let arenas = |record: &Value, share: u64, first: u64, second: u64| {
        let mut record = record.clone();
        record["units"][0]["hugepages"] = pages(share, first);
        record["units"][1]["hugepages"] = pages(share, second);
        record
    };
    let mut refused = Vec::new();
    for arena in [1, 2, 27, 16384] {
        let name = format!("unit 1's arena of {arena} beside pools of {taken} pages");
        refused.push((name, arenas(&large, 16384, arena, taken)));
    }
    let other = format!(
        "unit 2's arena of {} beside pools of {taken} pages",
        taken + 1
    );
    refused.push((other, arenas(&large, 16384, taken, taken + 1)));
    refused.push((
        "unit 1's 2 beside unit 2's 1".to_owned(),
        arenas(&small, 2, 2, 1),
    ));
    refused.push((
        "unit 1's 1 beside unit 2's 2".to_owned(),
        arenas(&small, 2, 1, 2),
    ));
    let state = small["units"][1]["state"].as_str().unwrap().to_owned();
    let shape_differs = format!("unit 2 {state}: differs from unit 1 in shape");
    let unphased = refusing(&arenas(&small, 2, 2, 1), &shape_differs);
    refused.push(("unit 1's 2 beside no phase".to_owned(), unphased));
    let pair = Pair::rows();
    for (name, record) in &refused {
        let text = format!("{record}\n");
        refused_keeping(&pair, &text, b"earlier samples\n", name);
    }
    drop(pair);
    let admitted = [
        (
            "both units' arenas of 33 under shares of 16384",
            arenas(&large, 16384, taken, taken),
        ),
        ("both units' arenas of 1", arenas(&small, 2, 1, 1)),
        (
            "unit 2's 2 beside no phase",
            refusing(&arenas(&small, 2, 1, 2), &shape_differs),
        ),
    ];
    for (name, record) in admitted {
        cleared_over(&record, name);
    }
}

#[test]
fn a_run_s_record_of_another_build_is_refused_by_name_and_removes_nothing() {
    let merged = golden_merged();
    assert_eq!(merged["executable_sha256"], EXECUTABLE);
    let mut unshaped = shaped_merged();
    let other = "1".repeat(64);
    let mut record = merged.clone();
    record["executable_sha256"] = other.as_str().into();
    let pair = Pair::golden();
    let text = format!("{record}\n");
    refused_keeping(&pair, &text, b"earlier samples\n", "another executable");
    let named = format!(
        "KESTRIKE_CELL_STATE: its cell-record is of another executable ({other}) than the one that runs the merge ({EXECUTABLE}), and the merge removes the files of its own build alone"
    );
    let identity = super::merge::identity;
    let unmarked = super::merge::unmarked;
    assert_eq!(
        unmarked(pair.run.path(), &identity, &built),
        Err(named.clone())
    );
    unshaped["executable_sha256"] = other.as_str().into();
    unshaped["shape"]["table_depth"] = 193.into();
    let text = format!("{unshaped}\n");
    let name = "another executable beside a shape the merging build refuses";
    refused_keeping(&pair, &text, b"earlier samples\n", name);
    assert_eq!(
        unmarked(pair.run.path(), &identity, &built),
        Err(named),
        "{name}"
    );
    unshaped["executable_sha256"] = EXECUTABLE.into();
    let text = format!("{unshaped}\n");
    refused_keeping(
        &pair,
        &text,
        b"earlier samples\n",
        "a shape the merging build refuses",
    );
    state::publish(
        &pair.run.anchored(),
        RECORD,
        format!("{record}\n").as_bytes(),
    )
    .unwrap();
    let unread = || Err("the executable that runs the merge: PermissionDenied".to_owned());
    let failed = format!(
        "KESTRIKE_CELL_STATE: its cell-record is of the executable {other}, and the executable that runs the merge: PermissionDenied"
    );
    assert_eq!(unmarked(pair.run.path(), &identity, &unread), Err(failed));
    state::publish(&pair.run.anchored(), RECORD, earlier_record().as_bytes()).unwrap();
    assert_eq!(unmarked(pair.run.path(), &identity, &unread), Ok(()));
    drop(pair);
    cleared_over(&merged, "the merge's own executable");
}

#[test]
fn a_run_s_record_listing_the_run_s_directory_as_a_unit_is_refused_by_device_and_inode() {
    use std::io::ErrorKind;
    let merged = golden_merged();
    let (pair, side) = (Pair::golden(), private_scratch());
    let run = pair.run.path();
    let link = side.path().join("run");
    std::os::unix::fs::symlink(run, &link).unwrap();
    let mut record = merged.clone();
    record["units"][1]["state"] = link.to_str().unwrap().into();
    state::publish(
        &pair.run.anchored(),
        RECORD,
        format!("{record}\n").as_bytes(),
    )
    .unwrap();
    let unmarked = super::merge::unmarked;
    let listed = "KESTRIKE_CELL_STATE: its cell-record lists the run's directory as unit 2, and a merge takes no unit of its run's directory";
    let identity = super::merge::identity;
    assert_eq!(unmarked(run, &identity, &built), Err(listed.to_owned()));
    let gone = |dir: &Path| match dir == run {
        true => identity(dir),
        false => Err(ErrorKind::NotFound.into()),
    };
    assert_eq!(unmarked(run, &gone, &built), Ok(()));
    let unread = |dir: &Path| match dir == run {
        true => identity(dir),
        false => Err(ErrorKind::PermissionDenied.into()),
    };
    let state = merged["units"][0]["state"].as_str().unwrap();
    let failed = format!(
        "KESTRIKE_CELL_STATE: its cell-record lists unit 1 {state}: its device and inode: PermissionDenied"
    );
    assert_eq!(unmarked(run, &unread, &built), Err(failed));
    let lost = |_: &Path| Err(ErrorKind::PermissionDenied.into());
    let unplaced = "KESTRIKE_CELL_STATE: PermissionDenied".to_owned();
    assert_eq!(unmarked(run, &lost, &built), Err(unplaced));
}

fn refused_keeping(pair: &Pair, text: &str, samples: &[u8], name: &str) {
    let run = pair.run.path();
    let staged = [format!("{RECORD}.tmp"), format!("{CELL_SAMPLES}.tmp")];
    state::publish(&pair.run.anchored(), RECORD, text.as_bytes()).unwrap();
    state::publish(&pair.run.anchored(), CELL_SAMPLES, samples).unwrap();
    for name in &staged {
        std::fs::write(run.join(name), b"staged").unwrap();
    }
    let (exit, printed) = pair.merged(None);
    assert_eq!((exit, printed), (2, Value::Null), "{name}");
    let [record, samples_staged] = staged.each_ref().map(String::as_str);
    let kept = [RECORD, CELL_SAMPLES, record, samples_staged].map(|file| read(run, file));
    let samples = String::from_utf8(samples.to_vec()).unwrap();
    let stood = [text, samples.as_str(), "staged", "staged"].map(|text| Some(text.to_owned()));
    assert_eq!(kept, stood, "{name}");
    for name in &staged {
        std::fs::remove_file(run.join(name)).unwrap();
    }
}

#[test]
fn a_unit_s_record_put_into_the_run_directory_between_its_check_and_its_lock_is_refused_and_stays()
{
    let pair = Pair::golden();
    let run = pair.run.path();
    let text = format!("{}\n", pair.records[0]);
    state::publish(&pair.run.anchored(), CELL_SAMPLES, b"a unit's samples\n").unwrap();
    let units = [pair.units[0].path(), pair.units[1].path()];
    let mut locked = 0;
    let mut claiming = |dir: &Path| {
        locked += 1;
        state::publish(dir, RECORD, text.as_bytes())?;
        OwnerLock::acquire(dir)
    };
    let effects = Effects {
        built: &executable,
        placed: &super::merge::identity,
        lock: &mut claiming,
        publish: &mut state::publish,
        remove: &mut state::remove,
        told: &mut super::merge::told,
    };
    let (exit, printed) = merging_with(run, &units, None, effects);
    assert_eq!((exit, printed, locked), (2, Value::Null, 1));
    assert_eq!(read(run, RECORD).as_deref(), Some(text.as_str()));
    let kept = read(run, CELL_SAMPLES);
    assert_eq!(kept.as_deref(), Some("a unit's samples\n"));
}

#[test]
fn a_merge_s_record_of_a_value_the_merge_never_writes_put_between_the_check_and_the_lock_stays() {
    let merged = golden_merged();
    let planted: [(&str, Value); 3] = [
        ("refusal", "".into()),
        ("bound_ppm", 0.into()),
        ("state", Value::Null),
    ];
    for (key, value) in planted {
        let pair = Pair::golden();
        let run = pair.run.path();
        let mut changed: Value = serde_json::from_str(&earlier_record()).unwrap();
        match key {
            "state" => {
                changed = merged.clone();
                changed["units"][1][key] = run.to_str().unwrap().into();
            }
            _ => changed[key] = value,
        }
        let text = format!("{changed}\n");
        state::publish(&pair.run.anchored(), RECORD, earlier_record().as_bytes()).unwrap();
        state::publish(&pair.run.anchored(), CELL_SAMPLES, b"earlier samples\n").unwrap();
        let units = [pair.units[0].path(), pair.units[1].path()];
        let mut locked = 0;
        let mut claiming = |dir: &Path| {
            locked += 1;
            state::publish(dir, RECORD, text.as_bytes())?;
            OwnerLock::acquire(dir)
        };
        let effects = Effects {
            built: &executable,
            placed: &super::merge::identity,
            lock: &mut claiming,
            publish: &mut state::publish,
            remove: &mut state::remove,
            told: &mut super::merge::told,
        };
        let (exit, printed) = merging_with(run, &units, None, effects);
        assert_eq!((exit, printed, locked), (2, Value::Null, 1), "{key}");
        assert_eq!(read(run, RECORD).as_deref(), Some(text.as_str()), "{key}");
        let kept = read(run, CELL_SAMPLES);
        assert_eq!(kept.as_deref(), Some("earlier samples\n"), "{key}");
    }
}

fn merge_record_of(length: usize) -> String {
    let given = Given {
        state: "/earlier".into(),
        units: Vec::new(),
        bound_ppm: BOUND_PPM,
    };
    let line = |refusal: String| {
        let phases = Value::Array(Vec::new());
        let record = super::merge::record(&given, &[], phases, (None, Some(refusal)));
        format!("{record}\n")
    };
    let text = line("x".repeat(length - line(String::new()).len()));
    assert_eq!(text.len(), length);
    text
}

#[test]
fn a_run_directory_s_record_above_the_reader_s_limit_keeps_every_file_and_one_at_the_limit_is_cleared()
 {
    let limit = state::TEXT_LIMIT;
    assert_eq!(limit, 1 << 20);
    let staged = [format!("{RECORD}.tmp"), format!("{CELL_SAMPLES}.tmp")];
    let above = [
        format!("{}behind its first line\n", merge_record_of(limit)),
        merge_record_of(limit + 1),
    ];
    for text in above {
        let pair = Pair::golden();
        let run = pair.run.path();
        state::publish(&pair.run.anchored(), RECORD, text.as_bytes()).unwrap();
        state::publish(&pair.run.anchored(), CELL_SAMPLES, b"earlier samples\n").unwrap();
        for name in &staged {
            std::fs::write(run.join(name), b"staged").unwrap();
        }
        let (exit, printed) = pair.merged(None);
        assert_eq!((exit, printed), (2, Value::Null), "{}", text.len());
        let names = [CELL_SAMPLES, staged[0].as_str(), staged[1].as_str()];
        let kept = names.map(|file| read(run, file));
        let stood = ["earlier samples\n", "staged", "staged"].map(|text| Some(text.to_owned()));
        assert_eq!(kept, stood, "{}", text.len());
        assert_eq!(std::fs::read(run.join(RECORD)).unwrap(), text.as_bytes());
    }
    let pair = Pair::golden();
    let run = pair.run.path();
    state::publish(
        &pair.run.anchored(),
        RECORD,
        merge_record_of(limit).as_bytes(),
    )
    .unwrap();
    state::publish(&pair.run.anchored(), CELL_SAMPLES, b"earlier samples\n").unwrap();
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(MERGED));
}

#[test]
fn a_run_whose_record_would_pass_the_reader_s_limit_is_refused_with_a_record_that_states_no_unit() {
    let pair = Pair::golden();
    let run = pair.run.path();
    let names = ["n", "m"].map(|letter| letter.repeat(600_000));
    identified_as(&pair, 0, "vol0a", &names[0]);
    identified_as(&pair, 1, "vol0b", &names[1]);
    let refusal = refused(&pair, None);
    let limit = state::TEXT_LIMIT;
    let named = format!("the run's cell-record would hold more than {limit} bytes");
    assert_eq!(refusal, named);
    let line = std::fs::read(run.join(RECORD)).unwrap();
    assert!(line.len() <= limit, "{}", line.len());
    let record: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(record["units"], json!([]));
    assert_eq!(refused(&pair, None), named);
    identified_as(&pair, 1, "vol0b", "nvme2n1");
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null));
    let stated = record["units"][0]["namespace"].as_str();
    assert_eq!(stated, Some(names[0].as_str()));
}

struct Broken;

impl Write for Broken {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn unprinted(pair: &Pair, effects: Effects<'_>) -> i32 {
    let units = pair
        .units
        .each_ref()
        .map(|unit| unit.path().to_str().unwrap());
    let variables = HashMap::from([
        (
            "KESTRIKE_CELL_STATE",
            pair.run.path().to_str().unwrap().to_owned(),
        ),
        ("KESTRIKE_CELL_UNITS", units.join(":")),
    ]);
    let var = |name: &str| variables.get(name).cloned().map(Into::into);
    commanded(&var, &mut Broken, effects)
}

fn stored(pair: &Pair) -> Option<Value> {
    read(pair.run.path(), RECORD).map(|line| serde_json::from_str(&line).unwrap())
}

#[test]
fn a_record_whose_print_fails_is_written_again_with_exit_1_and_its_samples_file_is_removed() {
    use std::io::ErrorKind;
    let pair = Pair::golden();
    let run = pair.run.path();
    let held = std::cell::RefCell::new(Vec::new());
    let probe = |name: &str| {
        let taken = OwnerLock::acquire(run).map(drop);
        let taken = taken.map_err(|error| error.kind());
        held.borrow_mut().push((name.to_owned(), taken));
    };
    let mut publish = |dir: &Path, name: &str, bytes: &[u8]| {
        probe(name);
        state::publish(dir, name, bytes)
    };
    let mut remove = |dir: &Path, name: &str| {
        probe(name);
        state::remove(dir, name)
    };
    let mut notes = Vec::new();
    let mut told = |note: &str| {
        let exit = stored(&pair).map(|record| record["exit"].clone());
        let samples = read_file(&pair, CELL_SAMPLES).is_some();
        let free = OwnerLock::acquire(run).is_ok();
        notes.push((note.to_owned(), exit, samples, free));
    };
    let effects = Effects {
        built: &executable,
        placed: &super::merge::identity,
        lock: &mut OwnerLock::acquire,
        publish: &mut publish,
        remove: &mut remove,
        told: &mut told,
    };
    assert_eq!(unprinted(&pair, effects), 1);
    let staged = [format!("{RECORD}.tmp"), format!("{CELL_SAMPLES}.tmp")];
    let under_lock = [
        staged[0].as_str(),
        RECORD,
        staged[1].as_str(),
        CELL_SAMPLES,
        CELL_SAMPLES,
        RECORD,
        RECORD,
        CELL_SAMPLES,
    ];
    let blocked = under_lock.map(|name| (name.to_owned(), Err(ErrorKind::WouldBlock)));
    assert_eq!(held.into_inner(), blocked);
    let line = "standard output: BrokenPipe".to_owned();
    assert_eq!(notes, [(line, Some(json!(1)), false, true)]);
    let record = stored(&pair).unwrap();
    let read = (
        &record["exit"],
        &record["samples_sha256"],
        &record["refusal"],
    );
    let named = json!("standard output: BrokenPipe");
    assert_eq!(read, (&json!(1), &Value::Null, &named), "{record}");
    assert_eq!(record["units"].as_array().map(Vec::len), Some(2));
    assert_eq!(read_file(&pair, CELL_SAMPLES), None);
    let phases = record["phases"].as_array().map(Vec::len);
    assert_eq!(phases, Some(PHASES.len()), "{record}");
    let (exit, again) = pair.merged(None);
    let why = "the record of exit 1 that a failed print wrote again is a merge's";
    assert_eq!(
        (exit, &again["refusal"]),
        (0, &Value::Null),
        "{why}: {again}"
    );
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
    assert_eq!(again["phases"], record["phases"]);
}

/// The merge of `pair` as [`retiring_to`] runs it, printed to a buffer. Returns the exit, the record as printed
/// and the lines on standard error.
fn retiring(pair: &Pair, scripted: &mut Scripted<'_>) -> (i32, Value, Vec<String>) {
    let mut out = Vec::new();
    let (exit, notes) = retiring_to(pair, &mut out, scripted, &mut super::merge::retired);
    let printed = String::from_utf8(out).unwrap();
    let record = printed.trim().strip_prefix("RECORD ").unwrap();
    (exit, serde_json::from_str(record).unwrap(), notes)
}

/// The merge of `pair` through its own publication and through `retire`, with `scripted` in the place of the
/// publication for the calls where it returns an answer. Returns the exit and the lines on standard error.
fn retiring_to(
    pair: &Pair,
    out: &mut impl Write,
    scripted: &mut Scripted<'_>,
    retire: &mut Retire<'_>,
) -> (i32, Vec<String>) {
    let units = [&pair.units[0], &pair.units[1]].map(|unit| unit.path().to_str().unwrap());
    let run = pair.run.path().to_str().unwrap().to_owned();
    let variables = HashMap::from([
        ("KESTRIKE_CELL_STATE", run),
        ("KESTRIKE_CELL_UNITS", units.join(":")),
    ]);
    let var = |name: &str| variables.get(name).cloned().map(Into::into);
    let mut notes = Vec::new();
    let effects = super::merge::Effects {
        built: &executable,
        placed: &super::merge::identity,
        lock: &mut OwnerLock::acquire,
        publish: &mut |dir, name, bytes| {
            scripted(dir, name, bytes).unwrap_or_else(|| state::published(dir, name, bytes))
        },
        remove: &mut state::remove,
        retire,
        told: &mut |note| notes.push(note.to_owned()),
    };
    (command(&var, out, effects), notes)
}

type Published = (Option<std::fs::File>, std::io::Result<()>);
type Scripted<'s> = dyn FnMut(&Path, &str, &[u8]) -> Option<Published> + 's;
type Retire<'r> = dyn FnMut(&Path, &str, &[std::fs::File]) -> Vec<std::io::Error> + 'r;

/// A standard output that refuses every write and runs its act ahead of each refusal.
struct Refusing<A: FnMut()>(A);

impl<A: FnMut()> Write for Refusing<A> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        (self.0)();
        Broken.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Renames a file of another writer to `named` and returns its device and inode.
fn another_takes(named: &Path) -> (u64, u64) {
    let side = named.with_file_name("side");
    std::fs::write(&side, "another writer's file\n").unwrap();
    std::fs::rename(&side, named).unwrap();
    super::measure_steps_tests::identity_of(named)
}

/// A publication through [`state::published`] at whose directory sync, which fails, another writer renames a file
/// of its own over the written one. Returns the publication's answer and that file's device and inode.
fn published_under_another(dir: &Path, name: &str, bytes: &[u8]) -> (Published, (u64, u64)) {
    use super::binding::{RecordStep, eio_on};
    let other = b"another writer's file\n".to_vec();
    let (observe, planted) =
        super::measure_steps_tests::replaced_at_a_sync_by(dir.join(name), other);
    let unsynced = vec![(RecordStep::DirectorySync, eio_on(dir))];
    let publish = || state::published(dir, name, bytes);
    let (published, reached) = super::owner_tests::scripted(unsynced, observe, publish);
    let failed = |(step, took): &(RecordStep, Option<super::binding::Scripted>)| {
        *step == RecordStep::DirectorySync && *took == Some(eio_on(dir))
    };
    assert!(reached.iter().any(failed), "the sync took the error");
    (
        published,
        planted.get().expect("the other file took the name"),
    )
}

const KEPT: &str = "another writer's entry stays: Other";
/// What the merge says where it does not remove its samples file, since it cannot show that no record names one.
const SAMPLES_NAMED: &str =
    "cell-samples: its removal is skipped, since a cell-record that names it may stand";

/// The merge removes no entry of another writer. The first write of the record fails at its directory sync while
/// another writer's file takes the record's name: the merge writes no record again, that file keeps its inode
/// and its bytes, and the merge names it on standard error and in the printed record of exit 1. The other file can
/// be a copy of the merge's record, so the merge's samples file stays and the merge says so, also where the further
/// sync of the record's retirement fails, which the merge names behind that file.
#[test]
fn a_merge_leaves_another_writer_s_file_that_took_its_record_s_name_at_a_failed_sync() {
    use super::binding::{RecordStep, eio_on};
    let eio = std::io::Error::from_raw_os_error(libc::EIO).kind();
    let unsynced = format!("{RECORD}: its removal failed: {eio:?}");
    for behind in [None, Some(unsynced)] {
        let pair = Pair::golden();
        let (mut records, mut planted) = (0, None);
        let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
            if name != RECORD {
                return None;
            }
            records += 1;
            let (published, other) = published_under_another(dir, name, bytes);
            planted = Some(other);
            Some(published)
        };
        let mut retire = |dir: &Path, name: &str, held: &[std::fs::File]| {
            let fails = behind.is_some() && name == RECORD;
            let outcomes = (fails.then(|| (RecordStep::DirectorySync, eio_on(dir)))).into_iter();
            let retire = || super::merge::retired(dir, name, held);
            super::owner_tests::scripted(outcomes.collect(), Box::new(|_| {}), retire).0
        };
        let mut out = Vec::new();
        let (exit, notes) = retiring_to(&pair, &mut out, &mut scripted, &mut retire);
        let printed = String::from_utf8(out).unwrap();
        assert_eq!((exit, records), (1, 1), "{printed}");
        let named = pair.run.path().join(RECORD);
        assert_eq!(
            Some(super::measure_steps_tests::identity_of(&named)),
            planted,
            "the other writer's file: {printed}"
        );
        assert_eq!(
            read_file(&pair, RECORD).as_deref(),
            Some("another writer's file\n")
        );
        let mut expected = vec![format!("{RECORD}: {KEPT}")];
        expected.extend(behind.clone());
        let refusal = format!("{RECORD}: Other; {}", expected.join("; "));
        expected.push(SAMPLES_NAMED.to_owned());
        assert_eq!(notes, expected);
        let printed = printed.trim().strip_prefix("RECORD ").unwrap();
        let printed: Value = serde_json::from_str(printed).unwrap();
        assert_eq!(
            (&printed["exit"], &printed["refusal"]),
            (&json!(1), &json!(refusal))
        );
        assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
    }
}

/// The samples file that a publication read as another writer's stays also behind a later retraction of the record,
/// which asks for the removal of the samples file: the record written again names it. A next merge reads that from the
/// record and refuses with both files as they stand. Once the other writer's file has left, it goes on.
#[test]
fn a_merge_leaves_another_writer_s_samples_file_behind_a_later_retraction_of_its_record() {
    let pair = Pair::golden();
    let (mut records, mut planted) = (0, None);
    let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
        if name != RECORD {
            let (published, other) = published_under_another(dir, name, bytes);
            planted = Some(other);
            return Some(published);
        }
        records += 1;
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        (records == 1).then_some((None, Err(full)))
    };
    let (exit, printed, notes) = retiring(&pair, &mut scripted);
    assert_eq!((exit, records), (1, 3), "{printed}");
    let named = pair.run.path().join(CELL_SAMPLES);
    assert_eq!(
        Some(super::measure_steps_tests::identity_of(&named)),
        planted,
        "the other writer's file: {printed}"
    );
    let staying = format!("{CELL_SAMPLES}: {KEPT}");
    assert_eq!(notes, [staying.as_str(), staying.as_str()]);
    let refusal = format!("{CELL_SAMPLES}: Other; {RECORD}: StorageFull; {staying}; {staying}");
    assert_eq!(printed["refusal"], refusal.as_str());
    assert_eq!(stored(&pair).as_ref(), Some(&printed));
    let (exit, again) = pair.merged(None);
    assert_eq!((exit, again), (2, Value::Null), "the next merge refuses");
    assert_eq!(
        Some(super::measure_steps_tests::identity_of(&named)),
        planted,
        "the other writer's file stays"
    );
    assert_eq!(stored(&pair), Some(printed), "and so does the record");
    let refused = super::merge::unmarked(pair.run.path(), &super::merge::identity, &built);
    let why = "KESTRIKE_CELL_STATE: its cell-record says that the cell-samples beside it is another writer's, and the merge removes an earlier merge's files alone";
    assert_eq!(refused, Err(why.to_owned()));
    std::fs::remove_file(&named).unwrap();
    let (exit, again) = pair.merged(None);
    let read = (exit, &again["refusal"]);
    assert_eq!(read, (0, &Value::Null), "with that file gone it goes on");
}

/// The merge removes its own samples file also where the publication read another writer's file at the name and
/// the merge's file stands there again behind that look: no samples file stays beside a record without its digest.
#[test]
fn a_merge_removes_its_own_samples_file_that_returned_behind_a_reported_replacement() {
    let pair = Pair::golden();
    let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
        (name == CELL_SAMPLES).then(|| {
            let (wrote, _) = state::published(dir, name, bytes);
            let other = std::fs::File::open(dir).unwrap();
            (wrote, state::installed(&dir.join(name), &other))
        })
    };
    let (exit, printed, notes) = retiring(&pair, &mut scripted);
    assert_eq!(read_file(&pair, CELL_SAMPLES), None, "{printed}");
    let refusal = format!("{CELL_SAMPLES}: Other");
    let read = (exit, &printed["samples_sha256"], &printed["refusal"]);
    assert_eq!(read, (1, &Value::Null, &json!(refusal)));
    assert_eq!(notes, [""; 0]);
    assert_eq!(stored(&pair), Some(printed));
}

/// The merge writes no record over a file of another writer that its look ahead of the write finds at the name. A
/// failed print asks for the record of exit 1. In the first row the other writer's file takes the record's name
/// ahead of that print, behind the merge's record of exit 0. In the second row it takes the name behind the
/// record of exit 1, which another writer's entry at the samples' name has the merge write once more.
#[test]
fn a_merge_writes_no_record_over_another_writer_s_file_that_took_the_name_behind_its_write() {
    for (writes, samples_taken) in [(1, false), (2, true)] {
        let pair = Pair::golden();
        let run = pair.run.path();
        let planted = std::cell::Cell::new(None);
        let mut out = Refusing(|| {
            let name = if samples_taken { CELL_SAMPLES } else { RECORD };
            planted.set(Some(another_takes(&run.join(name))));
        });
        let mut records = 0;
        let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
            if name != RECORD {
                return None;
            }
            records += 1;
            let published = state::published(dir, name, bytes);
            if records == 2 {
                planted.set(Some(another_takes(&dir.join(name))));
            }
            Some(published)
        };
        let retire = &mut super::merge::retired;
        let (exit, notes) = retiring_to(&pair, &mut out, &mut scripted, retire);
        assert_eq!((exit, records), (1, writes), "{notes:?}");
        let stands = super::measure_steps_tests::identity_of(&run.join(RECORD));
        assert_eq!(Some(stands), planted.get(), "the other writer's file");
        let samples = read_file(&pair, CELL_SAMPLES);
        assert_eq!(samples.as_deref() == Some(MERGED), !samples_taken);
        assert!(samples.is_some(), "the merge's file or the other writer's");
        let named = [(CELL_SAMPLES, samples_taken), (RECORD, true)];
        let kept = (named.iter()).filter(|(_, taken)| *taken);
        let mut expected = vec![UNPRINTED.to_owned()];
        expected.extend(kept.map(|(name, _)| format!("{name}: {KEPT}")));
        expected.extend((!samples_taken).then(|| SAMPLES_NAMED.to_owned()));
        assert_eq!(notes, expected);
    }
}

/// A removal that finds another writer's file at the record's name ends the merge's writes of the record: at a
/// later failed print it writes none, also where that file has left the name.
#[test]
fn a_merge_whose_removal_found_another_writer_s_record_writes_none_at_a_later_failed_print() {
    use super::binding::{RecordStep, eio_on};
    let pair = Pair::golden();
    let named = pair.run.path().join(RECORD);
    let mut out = Refusing(|| std::fs::remove_file(&named).unwrap());
    let mut records = 0;
    let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
        if name != RECORD {
            return None;
        }
        records += 1;
        if records == 2 {
            another_takes(&dir.join(name));
            return Some((None, Err(std::io::ErrorKind::StorageFull.into())));
        }
        let unsynced = vec![(RecordStep::DirectorySync, eio_on(dir))];
        let publish = || state::published(dir, name, bytes);
        Some(super::owner_tests::scripted(unsynced, Box::new(|_| {}), publish).0)
    };
    let retire = &mut super::merge::retired;
    let (exit, notes) = retiring_to(&pair, &mut out, &mut scripted, retire);
    assert_eq!((exit, records), (1, 2), "{notes:?}");
    assert_eq!(notes, [UNPRINTED, &format!("{RECORD}: {KEPT}")]);
    assert_eq!(read_file(&pair, RECORD), None);
    assert_eq!(read_file(&pair, CELL_SAMPLES), None);
}

/// The look ahead of a further write takes each file that the merge wrote for its own. Where the merge's record of
/// exit 0 is back at the name behind its record of exit 1, the next write goes over it.
#[test]
fn a_merge_writes_again_over_an_older_record_of_its_own_that_returned_to_the_name() {
    let pair = Pair::golden();
    let run = pair.run.path();
    let mut out = Refusing(|| {
        another_takes(&run.join(CELL_SAMPLES));
    });
    let mut records = 0;
    let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
        if name != RECORD {
            return None;
        }
        records += 1;
        let (first, named) = (dir.join("first"), dir.join(name));
        if records == 2 {
            std::fs::hard_link(&named, &first).unwrap();
        }
        let published = state::published(dir, name, bytes);
        if records == 2 {
            std::fs::rename(&first, &named).unwrap();
        }
        Some(published)
    };
    let retire = &mut super::merge::retired;
    let (exit, notes) = retiring_to(&pair, &mut out, &mut scripted, retire);
    assert_eq!((exit, records), (1, 3), "{notes:?}");
    assert_eq!(notes, [UNPRINTED, &format!("{CELL_SAMPLES}: {KEPT}")]);
    let record = stored(&pair).unwrap();
    let read = (&record["exit"], &record["samples_sha256"]);
    assert_eq!(read, (&json!(1), &Value::Null), "{record}");
}

/// The merge removes the files it published: a record whose directory sync fails and whose second write fails
/// ahead of its rename is gone, and its samples file with it.
#[test]
fn a_merge_removes_its_own_record_and_samples_file_behind_two_failed_writes_of_the_record() {
    use super::binding::{RecordStep, eio_on};
    let pair = Pair::golden();
    let mut records = 0;
    let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
        if name != RECORD {
            return None;
        }
        records += 1;
        if records == 2 {
            return Some((None, Err(std::io::ErrorKind::StorageFull.into())));
        }
        let unsynced = vec![(RecordStep::DirectorySync, eio_on(dir))];
        let publish = || state::published(dir, name, bytes);
        Some(super::owner_tests::scripted(unsynced, Box::new(|_| {}), publish).0)
    };
    let (exit, printed, notes) = retiring(&pair, &mut scripted);
    assert_eq!((exit, records), (1, 2), "{printed}");
    assert_eq!(notes, [""; 0]);
    assert_eq!(read_file(&pair, RECORD), None);
    assert_eq!(read_file(&pair, CELL_SAMPLES), None);
}

/// The volume gets the blocks of the unlinked samples file back at the file's last close, and on a full one the record of
/// exit 1 behind that unlink needs them. So the merge holds that file open over no later write of its record. The case holds
/// a descriptor of its own, so no other file takes the inode number, and that one alone is left at each such write. In the
/// second row another writer's file takes the samples' name behind the unlink. It stays at the retraction that a failed write
/// of the record brings, and the merge, which has no file to compare it with, names it as a removal that failed. In the third
/// row the directory's sync behind the unlink fails, which the merge names, and the file is let go all the same.
#[test]
fn a_merge_holds_its_unlinked_samples_file_open_over_no_later_write_of_its_record() {
    use super::binding::{RecordStep, eio_on};
    use std::os::unix::fs::MetadataExt;
    let identity = |meta: std::fs::Metadata| (meta.dev(), meta.ino());
    let open_here = |file: &std::fs::File| {
        let file = identity(file.metadata().unwrap());
        let entries = std::fs::read_dir("/proc/self/fd").unwrap();
        let files = entries.filter_map(|entry| std::fs::metadata(entry.ok()?.path()).ok());
        files.filter(|meta| identity(meta.clone()) == file).count()
    };
    let eio = std::io::Error::from_raw_os_error(libc::EIO).kind();
    for row in ["removed", "taken", "unsynced"] {
        let pair = Pair::golden();
        let (mut records, mut wrote, mut planted) = (0, None, None);
        let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
            if name == CELL_SAMPLES {
                let outcomes = vec![(RecordStep::DirectorySync, eio_on(dir))];
                let publish = || state::published(dir, name, bytes);
                let (published, _) =
                    super::owner_tests::scripted(outcomes, Box::new(|_| {}), publish);
                let file = published.0.as_ref().expect("the file handed back");
                let own = wrote.insert(file.try_clone().unwrap());
                assert_eq!(open_here(own), 2, "the look finds an open file");
                return Some(published);
            }
            records += 1;
            let own = wrote.as_ref().expect("the samples go ahead of the record");
            assert_eq!(open_here(own), 1, "{row}: at write {records} of the record");
            (row == "taken" && records == 1).then(|| {
                planted = Some(another_takes(&dir.join(CELL_SAMPLES)));
                (None, Err(std::io::ErrorKind::StorageFull.into()))
            })
        };
        let mut retire = |dir: &Path, name: &str, held: &[std::fs::File]| {
            let fails = row == "unsynced" && name == CELL_SAMPLES;
            let outcomes = (fails.then(|| (RecordStep::DirectorySync, eio_on(dir)))).into_iter();
            let retire = || super::merge::retired(dir, name, held);
            super::owner_tests::scripted(outcomes.collect(), Box::new(|_| {}), retire).0
        };
        let mut out = Vec::new();
        let (exit, notes) = retiring_to(&pair, &mut out, &mut scripted, &mut retire);
        let printed = String::from_utf8(out).unwrap();
        let printed = printed.trim().strip_prefix("RECORD ").unwrap();
        let printed: Value = serde_json::from_str(printed).unwrap();
        let first = format!("{CELL_SAMPLES}: {eio:?}");
        let staying = format!("{CELL_SAMPLES}: its removal failed: AlreadyExists");
        let unsynced = format!("{CELL_SAMPLES}: its removal failed: {eio:?}");
        let (writes, named, refusal) = match row {
            "removed" => (1, vec![], first),
            "taken" => {
                let refusal = format!("{first}; {RECORD}: StorageFull; {staying}");
                (3, vec![staying], refusal)
            }
            _ => {
                let refusal = format!("{first}; {unsynced}");
                (1, vec![unsynced], refusal)
            }
        };
        assert_eq!((exit, records), (1, writes), "{row}: {printed}");
        assert_eq!(notes, named, "{row}");
        assert_eq!(printed["refusal"], refusal.as_str());
        assert_eq!(stored(&pair), Some(printed));
        let stands = pair.run.path().join(CELL_SAMPLES);
        let stands = std::fs::symlink_metadata(stands).ok().map(identity);
        assert_eq!(stands, planted);
    }
}

/// The look ahead of the rewrite that a failed print asks for can fail by itself, and another writer's entry at the record's
/// staging name can refuse that rewrite. The merge then writes no record again and removes its record and its samples file,
/// and it names that failure beside the print's: with the print alone on standard error a reader finds no reason for the
/// absent record.
#[test]
fn a_merge_names_a_look_that_failed_ahead_of_its_rewrite_beside_the_failed_print() {
    use std::os::unix::fs::PermissionsExt;
    for (staged, writes, failed) in [(false, 1, "PermissionDenied"), (true, 2, "AlreadyExists")] {
        if !staged && !super::binding_tests::closed_directories_refuse_lookups() {
            eprintln!(
                "not run: this process searches a directory of mode 0o000, so no look fails there"
            );
            continue;
        }
        let pair = Pair::golden();
        let run = pair.run.path();
        let staging = run.join(format!("{RECORD}.tmp"));
        let _reopened = super::binding_tests::Reopened(run.to_path_buf());
        let mode = |mode| std::fs::set_permissions(run, PermissionsExt::from_mode(mode)).unwrap();
        let mut planted = None;
        let mut out = Refusing(|| match staged {
            true => {
                planted.get_or_insert_with(|| {
                    std::fs::write(&staging, "another writer's file\n").unwrap();
                    std::fs::File::open(&staging).unwrap()
                });
            }
            false => mode(0o000),
        });
        let mut records = 0;
        let mut counted = |_: &Path, name: &str, _: &[u8]| {
            records += usize::from(name == RECORD);
            None
        };
        let mut retire = |dir: &Path, name: &str, held: &[std::fs::File]| {
            mode(0o700);
            super::merge::retired(dir, name, held)
        };
        let (exit, notes) = retiring_to(&pair, &mut out, &mut counted, &mut retire);
        mode(0o700);
        assert_eq!((exit, records), (1, writes), "{notes:?}");
        let unwritten = format!("{RECORD}: its rewrite failed: {failed}");
        assert_eq!(notes, [UNPRINTED, unwritten.as_str()]);
        assert_eq!(read_file(&pair, RECORD), None);
        assert_eq!(read_file(&pair, CELL_SAMPLES), None);
        let read = read_file(&pair, &format!("{RECORD}.tmp"));
        assert_eq!(read.as_deref(), staged.then_some("another writer's file\n"));
        if let Some(file) = planted {
            let identity = super::measure_steps_tests::held_identity(&file);
            assert_eq!(super::measure_steps_tests::identity_of(&staging), identity);
        }
    }
}

/// A merge refuses its start beside an entry at a name aside of its own process, with every file as it stands, a
/// staging file among them, and the entry named, whatever its kind. A removal that did not return can have left
/// another writer's only link there. Once the entry has gone, the merge's own removal behind a failed print passes.
#[test]
fn a_merge_refuses_its_start_beside_an_entry_at_a_name_aside_and_removes_nothing() {
    for name in [RECORD, CELL_SAMPLES] {
        for directory in [false, true] {
            let pair = Pair::golden();
            assert_eq!(pair.merged(None).0, 0, "premise: an earlier merge's files");
            let run = pair.run.path();
            let aside = run.join(state::aside_name(name));
            match directory {
                true => std::fs::create_dir(&aside).unwrap(),
                false => std::fs::write(&aside, "another writer's file\n").unwrap(),
            }
            let staged = [RECORD, CELL_SAMPLES].map(|name| run.join(format!("{name}.tmp")));
            for staging in &staged {
                std::fs::write(staging, "an interrupted merge's\n").unwrap();
            }
            let [record, samples] = staged;
            let entries = [
                run.join(RECORD),
                run.join(CELL_SAMPLES),
                record,
                samples,
                aside.clone(),
            ];
            let identities = || {
                entries
                    .each_ref()
                    .map(|at| super::measure_steps_tests::identity_of(at))
            };
            let stood = identities();
            let deferred = super::said::Deferred::begin();
            let (exit, printed) = pair.merged(None);
            let said = super::said::waiting().concat();
            drop(deferred);
            assert_eq!((exit, printed), (2, Value::Null), "{name}, {directory}");
            let pid = std::process::id();
            let refusal = format!(
                "merge: {name}.{pid}.aside: an entry stands at this name, which a removal of this process would use; it is left as it is"
            );
            assert_eq!(said.lines().next(), Some(refusal.as_str()), "{directory}");
            assert_eq!(identities(), stood, "{name}, {directory}");
            match directory {
                true => std::fs::remove_dir(&aside).unwrap(),
                false => std::fs::remove_file(&aside).unwrap(),
            }
            // In the record's turn its rewrite fails, so the removal of the record goes by the name that was cleared.
            let mut records = 0;
            let mut scripted = |_: &Path, written: &str, _: &[u8]| {
                records += usize::from(written == RECORD);
                let lost = name == RECORD && written == RECORD && records == 2;
                lost.then(|| (None, Err(std::io::ErrorKind::StorageFull.into())))
            };
            let mut asked = Vec::new();
            let mut retire = |dir: &Path, name: &str, held: &[std::fs::File]| {
                let errors = super::merge::retired(dir, name, held);
                asked.push((name.to_owned(), errors.len()));
                errors
            };
            let (exit, notes) = retiring_to(&pair, &mut Broken, &mut scripted, &mut retire);
            assert_eq!((exit, notes), (1, vec![UNPRINTED.to_owned()]));
            let removed = [RECORD, CELL_SAMPLES].map(|name| (name.to_owned(), 0));
            assert_eq!(asked, removed[usize::from(name != RECORD)..]);
            assert_eq!(read_file(&pair, CELL_SAMPLES), None);
            let exit = stored(&pair).map(|record| record["exit"].clone());
            assert_eq!(exit, (name != RECORD).then(|| json!(1)));
            assert!(!aside.exists(), "{name}, {directory}");
        }
    }
}

/// A record or a samples file that stands at its name behind a write that handed no file back is an entry whose writer
/// the merge cannot tell. The merge leaves it and names it as a failed removal. Beside such a record, which can read
/// exit 0, the merge's samples file stays as well, and the merge says so.
#[test]
fn a_merge_leaves_and_names_an_entry_that_stands_behind_a_write_that_handed_no_file_back() {
    for unreturned in [RECORD, CELL_SAMPLES] {
        let pair = Pair::golden();
        let mut records = 0;
        let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
            records += usize::from(name == RECORD);
            if name == unreturned && (name != RECORD || records == 1) {
                let (_, published) = state::published(dir, name, bytes);
                published.unwrap();
                return Some((None, Err(std::io::ErrorKind::Other.into())));
            }
            let lost = unreturned == RECORD && name == RECORD;
            lost.then(|| (None, Err(std::io::ErrorKind::StorageFull.into())))
        };
        let (exit, printed, notes) = retiring(&pair, &mut scripted);
        assert_eq!(exit, 1, "{unreturned}: {printed}");
        let named = format!("{unreturned}: its removal failed: AlreadyExists");
        let mut expected = vec![named.as_str()];
        expected.extend((unreturned == RECORD).then_some(SAMPLES_NAMED));
        assert_eq!(notes, expected);
        let refusal = format!("{unreturned}: Other; {named}");
        assert_eq!(printed["refusal"], refusal.as_str());
        assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
        let stands = i32::from(unreturned == CELL_SAMPLES);
        let record = stored(&pair).unwrap();
        assert_eq!(record["exit"], json!(stands), "{unreturned}: {record}");
    }
}

/// A retirement removes the file it holds and no other entry. Where the name is vacant or holds another writer's
/// file it unlinks nothing and makes one further sync of the directory, with that sync's error handed on, and it
/// reads the other file as a replacement, ahead of that sync's error. So it does where the other file takes the name
/// between its look and its rename aside, and the sync behind that file's return fails. Where it holds no file it
/// takes no step, and it returns an error for an entry that stands at the name.
#[test]
fn a_retirement_of_the_merge_removes_the_file_it_holds_alone_and_syncs_where_it_removes_none() {
    use super::binding::{RecordStep, eio_on};
    let once = [RecordStep::DirectoryOpen, RecordStep::DirectorySync];
    let eio = (false, std::io::Error::from_raw_os_error(libc::EIO).kind());
    let other = (true, std::io::ErrorKind::Other);
    let rows = [
        ("held", vec![]),
        ("vacant", vec![]),
        ("vacant unsynced", vec![eio]),
        ("another", vec![other]),
        ("another unsynced", vec![other, eio]),
        ("taken unsynced", vec![other, eio]),
        ("none", vec![(false, std::io::ErrorKind::AlreadyExists)]),
        ("none vacant", vec![]),
    ];
    for (row, expected) in rows {
        let scratch = Scratch::new();
        let (dir, named) = (scratch.path(), scratch.path().join(RECORD));
        let (wrote, _) = state::published(dir, RECORD, b"wrote\n");
        let mut held = Vec::from([wrote.expect("the file handed back")]);
        let side = dir.join("side");
        std::fs::write(&side, b"wrote\n").unwrap();
        match row {
            "held" => {}
            "vacant" | "vacant unsynced" | "none vacant" => std::fs::remove_file(&named).unwrap(),
            "taken unsynced" => {
                let to = named.clone();
                let take = Box::new(move || std::fs::rename(side, to).unwrap());
                state::TAKING.set(Some(take));
            }
            _ => std::fs::rename(side, &named).unwrap(),
        }
        if row.starts_with("none") {
            held.clear();
        }
        let outcomes = match row.ends_with("unsynced") {
            true => vec![(RecordStep::DirectorySync, eio_on(dir))],
            false => Vec::new(),
        };
        let retire = || super::merge::retired(dir, RECORD, &held);
        let (retired, reached) = super::owner_tests::scripted(outcomes, Box::new(|_| {}), retire);
        let reached: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
        assert_eq!(errors_of(retired), expected, "{row}");
        match row {
            "held" => assert!(reached.contains(&RecordStep::Unlink), "{row}: {reached:?}"),
            "none" | "none vacant" => assert_eq!(reached, [], "{row}"),
            _ => assert_eq!(reached, once, "{row}"),
        }
        let stands = named.symlink_metadata().is_ok();
        let stays = ["another", "another unsynced", "taken unsynced", "none"].contains(&row);
        assert_eq!(stands, stays, "{row}");
    }
}

/// Each error of a retirement as whether it reads as another writer's entry, and its kind.
fn errors_of(retired: Vec<std::io::Error>) -> Vec<(bool, std::io::ErrorKind)> {
    let kind = |error: std::io::Error| (state::replaced(&error), error.kind());
    retired.into_iter().map(kind).collect()
}

/// A retirement that holds two files goes on to the older one behind the newer: an older file that stands at the
/// name, or returns to it while the newer one is removed, is removed as well, and another writer's file that
/// takes the name then stays and is reported. An older file that takes the name between the newer one's look and its
/// rename aside is removed as well where the sync behind its return fails.
#[test]
fn a_retirement_of_the_merge_goes_on_to_the_older_file_it_holds_behind_the_newer_one() {
    use super::binding::{RecordStep, eio_on};
    for row in ["stands", "returns", "another", "taken unsynced"] {
        let scratch = Scratch::new();
        let (dir, named) = (scratch.path(), scratch.path().join(RECORD));
        let side = dir.join("side");
        let publish = |line: &[u8]| state::published(dir, RECORD, line).0.unwrap();
        let older = publish(b"older\n");
        match row {
            "another" => std::fs::write(&side, b"older\n").unwrap(),
            _ => std::fs::hard_link(&named, &side).unwrap(),
        }
        let held = [older, publish(b"newer\n")];
        let mut renamed = Some((side, named.clone()));
        let mut rename: Box<dyn FnMut()> = Box::new(move || {
            if let Some((from, to)) = renamed.take() {
                std::fs::rename(from, to).unwrap();
            }
        });
        let mut outcomes = Vec::new();
        match row {
            "stands" => rename(),
            "taken unsynced" => {
                let take = std::mem::replace(&mut rename, Box::new(|| {}));
                state::TAKING.set(Some(Box::new(take)));
                outcomes.push((RecordStep::DirectorySync, eio_on(dir)));
            }
            _ => {}
        }
        let observe = Box::new(move |at: RecordStep| {
            if at == RecordStep::Unlink {
                rename();
            }
        });
        let retire = || super::merge::retired(dir, RECORD, &held);
        let (retired, _) = super::owner_tests::scripted(outcomes, observe, retire);
        let expected = match row {
            "another" => vec![(true, std::io::ErrorKind::Other)],
            _ => Vec::new(),
        };
        assert_eq!(errors_of(retired), expected, "{row}");
        let stands = named.symlink_metadata().is_ok();
        assert_eq!(stands, row == "another", "{row}");
    }
}

fn read_file(pair: &Pair, name: &str) -> Option<String> {
    read(pair.run.path(), name)
}

#[test]
fn a_record_whose_print_fails_and_that_can_be_neither_written_again_nor_removed_stands_with_its_samples()
 {
    let full = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    let pair = Pair::golden();
    let failed = failing(&pair, true, &[None, full], &[(RECORD, Removal::Refused)]);
    assert_eq!((failed.exit, failed.records), (1, 2));
    let record = stored(&pair).unwrap();
    let digest = sha256_of(MERGED.as_bytes());
    let read = (
        &record["exit"],
        &record["samples_sha256"],
        &record["refusal"],
    );
    assert_eq!(read, (&json!(0), &json!(digest), &Value::Null), "{record}");
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
    assert_eq!(failed.asked, [RECORD]);
}

/// A record publication that fails: `Lost` stores nothing, `Landed` stores the line, `Spaced` stores the line
/// with a space replacing its line feed, preserving the JSON value and byte length, and `Long` stores the line
/// padded with spaces to one byte above `state::TEXT_LIMIT`.
#[derive(Clone, Copy)]
enum Put {
    Lost(std::io::ErrorKind),
    Landed(std::io::ErrorKind),
    Spaced(std::io::ErrorKind),
    Long(std::io::ErrorKind),
    Trailed(std::io::ErrorKind),
    Fed(std::io::ErrorKind),
}

/// A removal that fails with `PermissionDenied`: `Refused` leaves its file, and `Unlinked` removes the file ahead
/// of the failure, as a removal whose directory sync fails does.
#[derive(Clone, Copy)]
enum Removal {
    Refused,
    Unlinked,
}

/// `asked` holds each removal the merge asks for behind its first publication, the samples file's included.
struct Failed {
    exit: i32,
    printed: Value,
    records: usize,
    asked: Vec<String>,
    notes: Vec<String>,
}

fn failing(pair: &Pair, mute: bool, puts: &[Option<Put>], removals: &[(&str, Removal)]) -> Failed {
    use std::io::{Error, ErrorKind};
    let (mut records, published) = (0, std::cell::Cell::new(false));
    let mut publish = |dir: &Path, name: &str, bytes: &[u8]| {
        published.set(true);
        if name != RECORD {
            return state::publish(dir, name, bytes);
        }
        records += 1;
        let value = |line: &[u8]| serde_json::from_slice::<Value>(line).unwrap();
        let stored = |other: Vec<u8>, kind| {
            assert_eq!(value(&other), value(bytes));
            state::publish(dir, name, &other).and_then(|()| Err(Error::from(kind)))
        };
        match puts.get(records - 1).copied().flatten() {
            None => state::publish(dir, name, bytes),
            Some(Put::Lost(kind)) => Err(Error::from(kind)),
            Some(Put::Landed(kind)) => {
                state::publish(dir, name, bytes).and_then(|()| Err(Error::from(kind)))
            }
            Some(Put::Spaced(kind)) => {
                let spaced = [bytes.strip_suffix(b"\n").unwrap(), b" "].concat();
                assert_eq!(spaced.len(), bytes.len());
                stored(spaced, kind)
            }
            Some(Put::Long(kind)) => {
                let mut long = bytes.strip_suffix(b"\n").unwrap().to_vec();
                long.resize(state::TEXT_LIMIT + 1, b' ');
                stored(long, kind)
            }
            Some(Put::Trailed(kind)) => stored([bytes, b" "].concat(), kind),
            Some(Put::Fed(kind)) => {
                let fed = [bytes.strip_suffix(b"\n").unwrap(), b" \n"].concat();
                stored(fed, kind)
            }
        }
    };
    let mut asked = Vec::new();
    let mut remove = |dir: &Path, name: &str| {
        if !published.get() {
            return state::remove(dir, name);
        }
        asked.push(name.to_owned());
        let denied = |()| Err(Error::from(ErrorKind::PermissionDenied));
        match removals.iter().find(|(of, _)| *of == name) {
            None => state::remove(dir, name),
            Some((_, Removal::Refused)) => denied(()),
            Some((_, Removal::Unlinked)) => state::remove(dir, name).and_then(denied),
        }
    };
    let mut notes = Vec::new();
    let mut told = |note: &str| notes.push(note.to_owned());
    let effects = Effects {
        built: &executable,
        placed: &super::merge::identity,
        lock: &mut OwnerLock::acquire,
        publish: &mut publish,
        remove: &mut remove,
        told: &mut told,
    };
    let (exit, printed) = match mute {
        true => (unprinted(pair, effects), Value::Null),
        false => {
            let units = [pair.units[0].path(), pair.units[1].path()];
            merging_with(pair.run.path(), &units, None, effects)
        }
    };
    Failed {
        exit,
        printed,
        records,
        asked,
        notes,
    }
}

fn record_length(pair: &Pair) -> usize {
    std::fs::read(pair.run.path().join(RECORD)).unwrap().len()
}

/// `sized` merges the pair once and appends to the two units' namespaces as many letters as the stored record is
/// short of `length` bytes.
fn sized(pair: &Pair, length: usize) {
    let _ = pair.merged(None);
    let more = length - record_length(pair);
    let names = [("vol0a", "nvme0n1", "n"), ("vol0b", "nvme2n1", "m")];
    for (at, (serial, name, letter)) in names.into_iter().enumerate() {
        let by = (more + at) / 2;
        identified_as(pair, at, serial, &format!("{name}{}", letter.repeat(by)));
    }
}

const UNPRINTED: &str = "standard output: BrokenPipe";
const SAMPLES_LEFT: &str = "cell-samples: its removal failed: PermissionDenied";
const RECORD_LEFT: &str = "cell-record: its removal failed: PermissionDenied";

#[test]
fn each_record_the_merge_writes_again_holds_at_most_the_reader_s_limit_and_the_next_merge_runs() {
    let limit = state::TEXT_LIMIT;
    let over = format!("the run's cell-record would hold more than {limit} bytes");
    let pair = Pair::golden();
    sized(&pair, limit);
    let failed = failing(&pair, true, &[], &[]);
    assert_eq!((failed.exit, failed.records), (1, 2));
    assert_eq!(record_length(&pair), limit - 37);
    let record = stored(&pair).unwrap();
    assert_eq!(record["units"].as_array().map(Vec::len), Some(2));
    assert_eq!(record["refusal"], UNPRINTED);
    drop(pair);

    let pair = Pair::golden();
    sized(&pair, limit);
    let failed = failing(&pair, true, &[], &[(CELL_SAMPLES, Removal::Refused)]);
    assert_eq!((failed.exit, failed.records), (1, 3));
    assert!(record_length(&pair) <= limit, "{}", record_length(&pair));
    let record = stored(&pair).unwrap();
    let named = format!("{UNPRINTED}; {over}; {SAMPLES_LEFT}");
    let read = (
        &record["exit"],
        &record["samples_sha256"],
        &record["refusal"],
    );
    assert_eq!(read, (&json!(1), &Value::Null, &json!(named)));
    assert_eq!(record["units"], json!([]));
    assert_eq!(failed.notes, [UNPRINTED, SAMPLES_LEFT]);
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record_length(&pair), limit);
    drop(pair);

    let mut pair = Pair::golden();
    let pages = json!({"share": 1, "arena": 1, "free": 2});
    set(&mut pair, 1, "hugepages", pages);
    sized(&pair, limit);
    let refusal = refused(&pair, None);
    let unset = "hugepages set in one unit and not another, or shares that differ";
    assert_eq!(refusal, unit_named(&pair, 1, unset));
    assert_eq!(record_length(&pair), limit);
    let full = Put::Lost(std::io::ErrorKind::StorageFull);
    let failed = failing(&pair, false, &[Some(full)], &[]);
    assert_eq!((failed.exit, failed.records), (1, 2));
    let named = format!("{refusal}; cell-record: StorageFull; {over}");
    assert_eq!(failed.printed["refusal"], named);
    assert_eq!(failed.printed["units"], json!([]));
    assert!(record_length(&pair) <= limit, "{}", record_length(&pair));
    assert_eq!(stored(&pair), Some(failed.printed));
    assert_eq!(refused(&pair, None), refusal);
}

#[test]
fn a_refusal_s_record_whose_print_fails_stands_as_written_or_as_a_failed_write_had_it_written_again()
 {
    let full = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    let pair = Pair::golden();
    std::fs::remove_file(pair.units[1].path().join(RECORD)).unwrap();
    let refused = unit_named(&pair, 1, "no cell-record");
    let failed = failing(&pair, true, &[None, full], &[]);
    assert_eq!((failed.exit, failed.records), (1, 1));
    assert_eq!(failed.asked, Vec::<String>::new());
    assert_eq!(failed.notes, [UNPRINTED]);
    let record = stored(&pair).unwrap();
    let read = (&record["exit"], &record["refusal"]);
    assert_eq!(read, (&json!(1), &json!(refused)), "{record}");

    let failed = failing(&pair, true, &[full, None, full], &[]);
    assert_eq!((failed.exit, failed.records), (1, 2));
    assert_eq!(failed.asked, [CELL_SAMPLES]);
    assert_eq!(failed.notes, [UNPRINTED]);
    let record = stored(&pair).unwrap();
    let again = format!("{refused}; cell-record: StorageFull");
    let read = (&record["exit"], &record["refusal"]);
    assert_eq!(read, (&json!(1), &json!(again)), "{record}");
}

/// The merge's record of exit 0 stands and its print fails. The record of exit 1 takes the name, and the sync of the
/// directory behind that rename fails, so a crash can bring the record of exit 0 back. The removal of the record is
/// asked with the files of both writes and is refused. The samples file, which the first record names, stays.
#[test]
fn a_record_written_again_whose_directory_sync_failed_and_that_can_not_be_removed_keeps_the_samples_file()
 {
    use super::binding::{RecordStep, eio_on};
    use super::measure_steps_tests::{held_identity, identity_of};
    let pair = Pair::golden();
    let (mut wrote, mut asked) = (Vec::new(), Vec::new());
    let mut scripted = |dir: &Path, name: &str, bytes: &[u8]| {
        if name != RECORD {
            return None;
        }
        let publish = || state::published(dir, name, bytes);
        let (file, published) = match wrote.len() {
            0 => publish(),
            _ => {
                let unsynced = (RecordStep::DirectorySync, eio_on(dir));
                let quiet = Box::new(|_| {});
                let (published, reached) =
                    super::owner_tests::scripted(vec![unsynced], quiet, publish);
                assert_eq!(reached.last(), Some(&(unsynced.0, Some(unsynced.1))));
                published
            }
        };
        wrote.push(file.as_ref().map(held_identity));
        Some((file, published))
    };
    let mut retire = |dir: &Path, name: &str, held: &[std::fs::File]| {
        let held: Vec<_> = held.iter().map(|file| Some(held_identity(file))).collect();
        let stands = Some(identity_of(&dir.join(name)));
        assert_eq!(held.last(), Some(&stands), "the newest file stands there");
        asked.push((name.to_owned(), held));
        vec![std::io::ErrorKind::PermissionDenied.into()]
    };
    let (exit, notes) = retiring_to(&pair, &mut Broken, &mut scripted, &mut retire);
    assert_eq!((exit, wrote.len()), (1, 2));
    assert_ne!(wrote[0], wrote[1], "each write has a file of its own");
    assert_eq!(asked, [(RECORD.to_owned(), wrote)]);
    assert_eq!(notes, [UNPRINTED, RECORD_LEFT, SAMPLES_NAMED]);
    let record = stored(&pair).unwrap();
    let read = (
        &record["exit"],
        &record["samples_sha256"],
        &record["refusal"],
    );
    let named = json!(UNPRINTED);
    assert_eq!(read, (&json!(1), &Value::Null, &named), "{record}");
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
}

#[test]
fn a_samples_removal_that_fails_behind_a_failed_first_write_and_behind_a_failed_print_is_noted_twice()
 {
    let pair = Pair::golden();
    let lost = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    let failed = failing(
        &pair,
        true,
        &[lost, lost],
        &[(CELL_SAMPLES, Removal::Refused)],
    );
    assert_eq!((failed.exit, failed.records), (1, 4));
    assert_eq!(failed.asked, [RECORD, CELL_SAMPLES, CELL_SAMPLES]);
    let named = format!("cell-record: StorageFull; {UNPRINTED}; {SAMPLES_LEFT}; {SAMPLES_LEFT}");
    let record = stored(&pair).unwrap();
    let read = (
        &record["exit"],
        &record["samples_sha256"],
        &record["refusal"],
    );
    assert_eq!(read, (&json!(1), &Value::Null, &json!(named)), "{record}");
    assert_eq!(failed.notes, [UNPRINTED, SAMPLES_LEFT, SAMPLES_LEFT]);
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
}

#[test]
fn a_refusal_that_stands_behind_a_failed_first_write_is_left_as_written_at_a_failed_print() {
    let lost = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    for puts in [&[lost][..], &[lost, None, lost][..]] {
        let pair = Pair::golden();
        let failed = failing(&pair, true, puts, &[]);
        assert_eq!((failed.exit, failed.records), (1, 2), "{}", puts.len());
        assert_eq!(failed.asked, [CELL_SAMPLES], "{}", puts.len());
        assert_eq!(failed.notes, [UNPRINTED], "{}", puts.len());
        let record = stored(&pair).unwrap();
        let read = (
            &record["exit"],
            &record["samples_sha256"],
            &record["refusal"],
        );
        let named = json!("cell-record: StorageFull");
        assert_eq!(read, (&json!(1), &Value::Null, &named), "{record}");
        assert_eq!(record["units"].as_array().map(Vec::len), Some(2));
        assert_eq!(read_file(&pair, CELL_SAMPLES), None);
    }
}

#[test]
fn a_refusal_that_stands_as_sent_beside_a_failed_removal_s_note_is_left_as_sent_at_a_failed_print()
{
    let lost = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    let landed = Some(Put::Landed(std::io::ErrorKind::Other));
    let kept = [(RECORD, Removal::Refused)];
    let sent = json!("cell-record: StorageFull");
    let pair = Pair::golden();
    let failed = failing(&pair, true, &[lost, landed], &kept);
    assert_eq!((failed.exit, failed.records), (1, 2));
    assert_eq!(failed.asked, [RECORD]);
    assert_eq!(failed.notes, [UNPRINTED, RECORD_LEFT, SAMPLES_NAMED]);
    let record = stored(&pair).unwrap();
    let read = (
        &record["exit"],
        &record["samples_sha256"],
        &record["refusal"],
    );
    assert_eq!(read, (&json!(1), &Value::Null, &sent), "{record}");
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
    drop(pair);

    let pair = Pair::golden();
    let failed = failing(&pair, false, &[lost, landed], &kept);
    assert_eq!((failed.exit, failed.records), (1, 2));
    assert_eq!(failed.notes, [RECORD_LEFT, SAMPLES_NAMED]);
    let noted = format!("cell-record: StorageFull; {RECORD_LEFT}");
    assert_eq!(failed.printed["refusal"], noted);
    assert_eq!(stored(&pair).unwrap()["refusal"], sent);
}

#[test]
fn a_refusal_s_record_that_stands_and_is_not_the_one_last_sent_is_written_again_at_a_failed_print()
{
    let lost = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    let landed = Some(Put::Landed(std::io::ErrorKind::Other));
    let kept = [(RECORD, Removal::Refused)];
    let unit_less = |pair: &Pair| {
        std::fs::remove_file(pair.units[1].path().join(RECORD)).unwrap();
        unit_named(pair, 1, "no cell-record")
    };
    let pair = Pair::golden();
    let refused = unit_less(&pair);
    let failed = failing(&pair, true, &[landed, lost, None], &kept);
    assert_eq!((failed.exit, failed.records), (1, 3));
    assert_eq!(failed.asked, [RECORD, CELL_SAMPLES]);
    assert_eq!(failed.notes, [UNPRINTED, RECORD_LEFT]);
    let record = stored(&pair).unwrap();
    let again = format!("{refused}; cell-record: Other; {UNPRINTED}; {RECORD_LEFT}");
    let read = (&record["exit"], &record["refusal"]);
    assert_eq!(read, (&json!(1), &json!(again)), "{record}");
    drop(pair);

    let pair = Pair::golden();
    let refused = unit_less(&pair);
    let failed = failing(&pair, true, &[landed, lost, lost], &kept);
    assert_eq!((failed.exit, failed.records), (1, 3));
    assert_eq!(failed.asked, [RECORD, RECORD]);
    assert_eq!(failed.notes, [UNPRINTED, RECORD_LEFT, RECORD_LEFT]);
    let record = stored(&pair).unwrap();
    let read = (&record["exit"], &record["refusal"]);
    assert_eq!(read, (&json!(1), &json!(refused)), "{record}");
}

#[test]
fn a_removal_that_fails_behind_its_unlink_is_named_and_a_record_gone_that_way_keeps_its_samples_file()
 {
    let lost = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    let landed = Some(Put::Landed(std::io::ErrorKind::Other));
    for (rewrite, name) in [(lost, "lost"), (landed, "landed")] {
        let pair = Pair::golden();
        let failed = failing(
            &pair,
            true,
            &[None, rewrite],
            &[(RECORD, Removal::Unlinked)],
        );
        assert_eq!((failed.exit, failed.records), (1, 2), "{name}");
        assert_eq!(failed.asked, [RECORD], "{name}");
        assert_eq!(
            failed.notes,
            [UNPRINTED, RECORD_LEFT, SAMPLES_NAMED],
            "{name}"
        );
        assert_eq!(stored(&pair), None, "{name}");
        assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
        // The next merge clears the samples file ahead of its own publication.
        let mut cleared = None;
        let mut watching = |dir: &Path, name: &str, bytes: &[u8]| {
            if name == CELL_SAMPLES {
                cleared = Some(read(dir, CELL_SAMPLES).is_none());
            }
            state::publish(dir, name, bytes)
        };
        let units = [pair.units[0].path(), pair.units[1].path()];
        let (exit, record) = merging_through(pair.run.path(), &units, None, &mut watching);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
        assert_eq!(cleared, Some(true), "{name}");
    }

    let pair = Pair::golden();
    let failed = failing(&pair, true, &[], &[(CELL_SAMPLES, Removal::Unlinked)]);
    assert_eq!((failed.exit, failed.records), (1, 3));
    assert_eq!(failed.asked, [CELL_SAMPLES]);
    assert_eq!(failed.notes, [UNPRINTED, SAMPLES_LEFT]);
    let record = stored(&pair).unwrap();
    let named = format!("{UNPRINTED}; {SAMPLES_LEFT}");
    let read = (&record["exit"], &record["refusal"]);
    assert_eq!(read, (&json!(1), &json!(named)), "{record}");
    assert_eq!(read_file(&pair, CELL_SAMPLES), None);
}

#[test]
fn a_second_rewrite_that_fails_behind_a_failed_samples_removal_is_named_and_the_first_rewrite_stands()
 {
    let lost = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    let kept = [(CELL_SAMPLES, Removal::Refused)];
    let rewrite = "cell-record: its rewrite failed: StorageFull";
    let pair = Pair::golden();
    let failed = failing(&pair, true, &[None, None, lost], &kept);
    assert_eq!((failed.exit, failed.records), (1, 3));
    assert_eq!(failed.asked, [CELL_SAMPLES]);
    assert_eq!(failed.notes, [UNPRINTED, SAMPLES_LEFT, rewrite]);
    let record = stored(&pair).unwrap();
    let read = (
        &record["exit"],
        &record["samples_sha256"],
        &record["refusal"],
    );
    assert_eq!(
        read,
        (&json!(1), &Value::Null, &json!(UNPRINTED)),
        "{record}"
    );
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
    drop(pair);

    let pair = Pair::golden();
    let failed = failing(&pair, false, &[lost, None, lost], &kept);
    assert_eq!((failed.exit, failed.records), (1, 3));
    assert_eq!(failed.notes, [SAMPLES_LEFT, rewrite]);
    let printed = format!("cell-record: StorageFull; {SAMPLES_LEFT}; {rewrite}");
    assert_eq!(failed.printed["refusal"], printed);
    assert_eq!(
        stored(&pair).unwrap()["refusal"],
        "cell-record: StorageFull"
    );
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
}

#[test]
fn at_a_failed_print_a_second_rewrite_that_landed_is_left_and_one_that_was_lost_is_retracted_again()
{
    let lost = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    let kept = [(CELL_SAMPLES, Removal::Refused)];
    let rewrite = "cell-record: its rewrite failed: StorageFull";
    // A second rewrite that lands is the line last sent, so the failed print leaves it.
    let landed = Some(Put::Landed(std::io::ErrorKind::Other));
    let pair = Pair::golden();
    let failed = failing(&pair, true, &[lost, None, landed], &kept);
    assert_eq!((failed.exit, failed.records), (1, 3));
    assert_eq!(failed.asked, [CELL_SAMPLES]);
    let unsynced = "cell-record: its rewrite failed: Other";
    assert_eq!(failed.notes, [UNPRINTED, SAMPLES_LEFT, unsynced]);
    let noted = format!("cell-record: StorageFull; {SAMPLES_LEFT}");
    assert_eq!(stored(&pair).unwrap()["refusal"], noted);
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
    drop(pair);

    // Behind a second rewrite that is lost the first rewrite stands, so the failed print retracts again.
    let pair = Pair::golden();
    let failed = failing(&pair, true, &[lost, None, lost], &kept);
    assert_eq!((failed.exit, failed.records), (1, 5));
    assert_eq!(failed.asked, [CELL_SAMPLES, CELL_SAMPLES]);
    assert_eq!(
        failed.notes,
        [UNPRINTED, SAMPLES_LEFT, rewrite, SAMPLES_LEFT]
    );
    let again =
        format!("cell-record: StorageFull; {UNPRINTED}; {SAMPLES_LEFT}; {rewrite}; {SAMPLES_LEFT}");
    assert_eq!(stored(&pair).unwrap()["refusal"], again);
    assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
}

#[test]
fn a_stored_refusal_of_the_sent_line_s_value_in_other_bytes_is_read_as_another_record() {
    let lost = Some(Put::Lost(std::io::ErrorKind::StorageFull));
    let kept = [(RECORD, Removal::Refused)];
    let limit = state::TEXT_LIMIT;
    let others = [
        (Put::Spaced(std::io::ErrorKind::Other), "} ", None),
        (Put::Long(std::io::ErrorKind::Other), "  ", Some(limit + 1)),
        (Put::Trailed(std::io::ErrorKind::Other), "}\n ", None),
        (Put::Fed(std::io::ErrorKind::Other), "} \n", None),
    ];
    for (other, tail, length) in others {
        let pair = Pair::golden();
        let failed = failing(&pair, false, &[lost, Some(other)], &kept);
        assert_eq!((failed.exit, failed.records), (1, 2));
        assert_eq!(failed.asked, [RECORD]);
        assert_eq!(failed.notes, [RECORD_LEFT, SAMPLES_NAMED]);
        let line = read_file(&pair, RECORD).unwrap();
        let ends = &line[line.len() - 8..];
        let long = length.is_none_or(|length| line.len() == length);
        let fed = line.matches('\n').count() == tail.matches('\n').count();
        assert!(line.ends_with(tail) && long && fed, "{tail:?}: {ends:?}");
        let read = state::read(pair.run.path(), RECORD).map_err(|error| error.kind());
        assert_eq!(read.is_err(), length.is_some(), "{read:?}");
        assert_eq!(
            stored(&pair).unwrap()["refusal"],
            "cell-record: StorageFull"
        );
        assert_eq!(read_file(&pair, CELL_SAMPLES).as_deref(), Some(MERGED));
        drop(pair);

        let pair = Pair::golden();
        let failed = failing(&pair, true, &[lost, Some(other)], &kept);
        assert_eq!((failed.exit, failed.records), (1, 3));
        assert_eq!(failed.asked, [RECORD, CELL_SAMPLES]);
        assert_eq!(failed.notes, [UNPRINTED, RECORD_LEFT]);
        let again = format!("cell-record: StorageFull; {UNPRINTED}; {RECORD_LEFT}");
        let line = read_file(&pair, RECORD).unwrap();
        assert!(line.ends_with("}\n"), "{}", &line[line.len() - 8..]);
        assert_eq!(stored(&pair).unwrap()["refusal"], again);
        assert_eq!(read_file(&pair, CELL_SAMPLES), None);
    }
}

#[test]
fn a_record_of_one_byte_above_the_reader_s_limit_is_refused_and_its_samples_file_s_removal_is_asked()
 {
    let limit = state::TEXT_LIMIT;
    let over = format!("the run's cell-record would hold more than {limit} bytes");
    let noted = format!("{over}; {SAMPLES_LEFT}");
    for kept in [false, true] {
        let removals: &[(&str, Removal)] = match kept {
            true => &[(CELL_SAMPLES, Removal::Refused)],
            false => &[],
        };
        let (named, notes): (&str, &[&str]) = match kept {
            true => (&noted, &[SAMPLES_LEFT]),
            false => (&over, &[]),
        };
        let pair = Pair::golden();
        sized(&pair, limit + 1);
        let failed = failing(&pair, false, &[], removals);
        assert_eq!((failed.exit, failed.records), (1, 1), "{kept}");
        assert_eq!(failed.asked, [CELL_SAMPLES], "{kept}");
        assert_eq!(failed.notes, notes, "{kept}");
        assert_eq!(failed.printed["refusal"], named, "{kept}");
        assert_eq!(failed.printed["units"], json!([]), "{kept}");
        assert_eq!(stored(&pair), Some(failed.printed), "{kept}");
        assert_eq!(read_file(&pair, CELL_SAMPLES).is_some(), kept);
    }
    // The stored refusal is the line last sent, the one that states no unit, so a failed print leaves it.
    let pair = Pair::golden();
    sized(&pair, limit + 1);
    let failed = failing(&pair, true, &[], &[]);
    assert_eq!((failed.exit, failed.records), (1, 1));
    assert_eq!(failed.asked, [CELL_SAMPLES]);
    assert_eq!(failed.notes, [UNPRINTED]);
    let record = stored(&pair).unwrap();
    let read = (&record["refusal"], &record["units"]);
    assert_eq!(read, (&json!(over), &json!([])), "{record}");
    assert_eq!(read_file(&pair, CELL_SAMPLES), None);
}

fn limit_stated() -> String {
    let limit = state::TEXT_LIMIT;
    format!(
        "the run's cell-record would hold more than {limit} bytes with the causes of its refusal, which are left out"
    )
}

#[test]
fn a_refusal_whose_causes_would_pass_the_reader_s_limit_states_the_limit_in_their_place() {
    use std::io::{Error, ErrorKind};
    let limit = state::TEXT_LIMIT;
    let unstated = limit_stated();
    for (length, kept) in [(limit - 1000, true), (limit, false)] {
        let pair = Pair::golden();
        let run = pair.run.path();
        let unit = std::path::PathBuf::from(format!("/{}", "u".repeat(length)));
        let placed = |dir: &Path| match dir == unit {
            true => Err(Error::from(ErrorKind::NotFound)),
            false => super::merge::identity(dir),
        };
        let effects = Effects {
            built: &executable,
            placed: &placed,
            lock: &mut OwnerLock::acquire,
            publish: &mut state::publish,
            remove: &mut state::remove,
            told: &mut super::merge::told,
        };
        let (exit, printed) = merging_with(run, &[&unit], None, effects);
        assert_eq!(exit, 1, "{length}");
        assert!(record_length(&pair) <= limit, "{}", record_length(&pair));
        assert_eq!(stored(&pair).as_ref(), Some(&printed), "{length}");
        assert_eq!(printed["units"], json!([]), "{length}");
        let refusal = printed["refusal"].as_str().unwrap();
        let named = format!("unit 1 {}: ", unit.display());
        match kept {
            true => assert!(refusal.starts_with(&named), "{length}"),
            false => assert_eq!(refusal, unstated, "{length}"),
        }
    }
}

#[test]
fn a_refusal_that_states_the_limit_is_printed_as_it_is_stored_where_its_first_publication_is_lost()
{
    use std::io::{Error, ErrorKind};
    let limit = state::TEXT_LIMIT;
    let pair = Pair::golden();
    let run = pair.run.path();
    let unit = std::path::PathBuf::from(format!("/{}", "u".repeat(limit)));
    let placed = |dir: &Path| match dir == unit {
        true => Err(Error::from(ErrorKind::NotFound)),
        false => super::merge::identity(dir),
    };
    let mut records = 0;
    let mut publish = |dir: &Path, name: &str, bytes: &[u8]| {
        records += usize::from(name == RECORD);
        match name == RECORD && records == 1 {
            true => Err(Error::from(ErrorKind::StorageFull)),
            false => state::publish(dir, name, bytes),
        }
    };
    let effects = Effects {
        built: &executable,
        placed: &placed,
        lock: &mut OwnerLock::acquire,
        publish: &mut publish,
        remove: &mut state::remove,
        told: &mut super::merge::told,
    };
    let variables = HashMap::from([
        ("KESTRIKE_CELL_STATE", run.to_str().unwrap().to_owned()),
        ("KESTRIKE_CELL_UNITS", unit.to_str().unwrap().to_owned()),
    ]);
    let var = |name: &str| variables.get(name).cloned().map(Into::into);
    let mut out = Vec::new();
    let exit = commanded(&var, &mut out, effects);
    assert_eq!((exit, records), (1, 2));
    let stored = std::fs::read(run.join(RECORD)).unwrap();
    assert!(stored.len() <= limit, "{}", stored.len());
    let record: Value = serde_json::from_slice(&stored).unwrap();
    assert_eq!(record["refusal"], limit_stated());
    let printed = [b"\nRECORD ".as_slice(), &stored].concat();
    assert_eq!(out.len(), printed.len());
    assert!(out == printed);
}

#[test]
fn units_whose_loads_differ_in_rows_or_in_filled_bytes_are_refused_and_equal_loads_merge() {
    let mib = 1u64 << 20;
    let shorter = without(SAMPLES, "load", "fill", "acked");
    let mut pair = Pair::golden();
    let (dir, record) = pair.unit(1);
    resampled(dir, record, &shorter);
    let why = format!(
        "its load holds 7 fills of {} bytes, and unit 1's 8 fills of {} bytes",
        7 * mib,
        8 * mib
    );
    assert_eq!(refused(&pair, None), unit_named(&pair, 1, &why));
    let fewer = with_change(
        &shorter,
        "load",
        "\"fill\",2,1048576,",
        "\"fill\",2,2097152,",
    );
    let (dir, record) = pair.unit(1);
    resampled(dir, record, &fewer);
    let why = format!(
        "its load holds 7 fills of {} bytes, and unit 1's 8 fills of {} bytes",
        8 * mib,
        8 * mib
    );
    assert_eq!(refused(&pair, None), unit_named(&pair, 1, &why));
    let lighter = with_change(SAMPLES, "load", "\"fill\",2,1048576,", "\"fill\",2,524288,");
    let (dir, record) = pair.unit(1);
    resampled(dir, record, &lighter);
    let why = format!(
        "its load holds 8 fills of {} bytes, and unit 1's 8 fills of {} bytes",
        8 * mib - mib / 2,
        8 * mib
    );
    assert_eq!(refused(&pair, None), unit_named(&pair, 1, &why));
    let (dir, record) = pair.unit(0);
    resampled(dir, record, &lighter);
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let load = &record["phases"][0];
    let read = [&load["rows"], &load["fill_bytes"]];
    assert_eq!(read, [&json!(16), &json!(16 * mib - mib)]);
}

#[test]
fn a_unit_whose_load_holds_no_fill_is_refused_and_one_unit_alone_merges_as_its_own_file() {
    let mut in_load = false;
    let kept = SAMPLES.lines().filter(|line| {
        if line.starts_with('{') {
            in_load = line.starts_with("{\"phase\":\"load\",\"begin_us\":");
        }
        !(in_load && line.starts_with('['))
    });
    let empty: String = kept.map(|line| format!("{line}\n")).collect();
    assert_eq!(empty.lines().count(), SAMPLES.lines().count() - 8);
    let mut pair = Pair::golden();
    for at in 0..2 {
        let (dir, record) = pair.unit(at);
        resampled(dir, record, &empty);
    }
    let why = "the samples file's load holds no fill";
    assert_eq!(refused(&pair, None), unit_named(&pair, 0, why));
    drop(pair);

    let pair = Pair::golden();
    let run = pair.run.path();
    let (exit, record) = merging(run, &[pair.units[0].path()], None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(read(run, CELL_SAMPLES).as_deref(), Some(SAMPLES));
    stated(&record, &[SAMPLES]);
    assert_eq!(record["units"].as_array().map(Vec::len), Some(1));
}

#[test]
fn units_that_differ_in_one_member_of_their_shape_are_refused_for_each_of_its_six_members() {
    let members = [
        ("read_ops", 3),
        ("read_commands", 5),
        ("read_ahead", 1),
        ("buffer_bytes", 32_768),
        ("table_depth", 17),
        ("metadata_commands", 2),
    ];
    let roomy = || {
        let mut shape = shape("a", 0);
        shape["table_depth"] = 16.into();
        shape
    };
    assert_eq!(input_refusal(&roomy()), None);
    for (member, value) in members {
        let mut other = roomy();
        assert_ne!(other[member], value, "{member}");
        other[member] = value.into();
        assert_eq!(input_refusal(&other), None, "{member}");
        let mut pair = Pair::golden();
        set(&mut pair, 0, "shape", roomy());
        set(&mut pair, 1, "shape", other.clone());
        let refusal = refused(&pair, None);
        let why = "differs from unit 1 in shape";
        assert_eq!(refusal, unit_named(&pair, 1, why), "{member}");
        set(&mut pair, 0, "shape", other.clone());
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["shape"]), (0, &other), "{member}: {record}");
    }
}

#[test]
fn the_rows_stand_in_the_order_given_against_the_owner_cpus_and_each_span_opens_at_the_first_unit_s_earlier_reading()
 {
    let second = second_unit();
    let mut pair = Pair::golden();
    let (dir, record) = pair.unit(1);
    record["generator"] = share(2000);
    resampled(dir, record, &second);
    let run = pair.run.path();
    let units = [pair.units[1].path(), pair.units[0].path()];
    let (exit, record) = merging(run, &units, None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let texts = [second.as_str(), SAMPLES];
    assert_eq!(read(run, CELL_SAMPLES).unwrap(), expected(&texts));
    stated(&record, &texts);
    let owners = [0, 1].map(|unit| record["units"][unit]["cpus"]["owner"].as_u64());
    assert_eq!(owners, [Some(2), Some(0)]);
    let load = &record["phases"][0];
    let begun = [&load["begin_us"], &load["units"][0]["begin_us"]];
    assert_eq!(begun, [&json!(4_999_993), &json!(4_999_993)]);
    assert_eq!(load["units"][1]["begin_us"], 5_000_000);
    let restart = &record["phases"][3];
    let commanded = [&restart["begin_us"], &restart["command_us"]];
    assert_eq!(commanded, [&json!(9_199_993), &json!(9_200_030)]);
}

#[test]
fn a_serial_outside_the_volume_id_form_merges_or_is_refused_as_the_build_s_serial_rule_rules() {
    let serial = "SN-1234";
    assert_eq!(super::binding::serial_normal(serial), serial);
    let pair = Pair::golden();
    identified_as(&pair, 1, serial, "nvme2n1");
    match include_str!("binding.rs") != include_str!("binding_start.rs") {
        true => {
            let (exit, record) = pair.merged(None);
            assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
            assert_eq!(record["units"][1]["serial"], serial);
        }
        false => {
            let why = "cell-identity or cell-record names no device or owner CPU";
            assert_eq!(refused(&pair, None), unit_named(&pair, 1, why));
        }
    }
}

#[test]
fn the_earlier_files_are_removed_record_first_and_a_removal_that_fails_leaves_the_rest_in_place() {
    let staged = [format!("{RECORD}.tmp"), format!("{CELL_SAMPLES}.tmp")];
    let names = [staged[0].as_str(), RECORD, staged[1].as_str(), CELL_SAMPLES];
    for failing in 0..=names.len() {
        let pair = Pair::golden();
        let run = pair.run.path();
        state::publish(&pair.run.anchored(), RECORD, earlier_record().as_bytes()).unwrap();
        state::publish(&pair.run.anchored(), CELL_SAMPLES, b"earlier samples\n").unwrap();
        for name in &staged {
            std::fs::write(run.join(name), b"staged").unwrap();
        }
        let mut removed: Vec<String> = Vec::new();
        let mut recording = |dir: &Path, name: &str| {
            removed.push(name.to_owned());
            match removed.len() == failing + 1 {
                true => Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
                false => state::remove(dir, name),
            }
        };
        let effects = Effects {
            built: &executable,
            placed: &super::merge::identity,
            lock: &mut OwnerLock::acquire,
            publish: &mut state::publish,
            remove: &mut recording,
            told: &mut super::merge::told,
        };
        let units = [pair.units[0].path(), pair.units[1].path()];
        let (exit, printed) = merging_with(run, &units, None, effects);
        let asked = names.len().min(failing + 1);
        assert_eq!(removed, names[..asked], "{failing}");
        let stands = names.map(|name| read(run, name).is_some());
        match failing < names.len() {
            true => {
                assert_eq!((exit, printed), (2, Value::Null), "{failing}");
                let left = [0, 1, 2, 3].map(|at| at >= failing);
                assert_eq!(stands, left, "{failing}");
            }
            false => {
                assert_eq!((exit, &printed["refusal"]), (0, &Value::Null));
                assert_eq!(stands, [false, true, false, true]);
            }
        }
    }
}

#[test]
fn a_phase_that_closes_before_it_opens_or_its_command_is_refused_ahead_of_the_saturation_s_span() {
    let golden = tallied(SAMPLES);
    let mut texts = Vec::new();
    for (phase, tally) in PHASES.iter().zip(&golden) {
        let at = tally.command_us.unwrap_or(tally.begin_us);
        texts.push((*phase, retimed(SAMPLES, phase, "end_us", at - 1)));
        if tally.command_us.is_some() {
            let early = retimed(SAMPLES, phase, "command_us", tally.begin_us - 1);
            texts.push((*phase, early));
        }
    }
    assert_eq!(texts.len(), 7);
    for (phase, text) in texts {
        let mut pair = Pair::golden();
        let (dir, record) = pair.unit(1);
        resampled(dir, record, &text);
        let refusal = refused(&pair, None);
        let why = format!("the samples file's {phase} closes before it opens");
        assert_eq!(refusal, unit_named(&pair, 1, &why), "{phase}");
    }
}

#[test]
fn shares_whose_sum_passes_the_largest_64_bit_count_are_refused_as_past_the_free_pages() {
    let share = u64::MAX / 2 + 1;
    let pages = json!({"share": share, "arena": 1, "free": u64::MAX});
    let mut pair = Pair::golden();
    set(&mut pair, 0, "hugepages", pages.clone());
    set(&mut pair, 1, "hugepages", pages);
    let named = format!(
        "the 2 shares of {share} pages pass the most free pages a unit read, {}",
        u64::MAX
    );
    assert_eq!(refused(&pair, None), named);
}

#[test]
fn the_merge_reads_a_shape_and_hugepages_as_the_measure_command_s_writers_write_them() {
    let file = br#"{"read_ops":2,"read_commands":4,"read_ahead":1,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let read = super::shape::Record::parse(file).unwrap();
    let shaped = read.json();
    assert_eq!(input_refusal(&shaped), None);
    let share = 1u64 << 20;
    let measured = Shape {
        record: Some(read),
        ..plan().shape
    };
    let pages = hugepaged(Some(share), (measured.cell_pools(), (0, 0)), |_| {
        Some(4 * share)
    });
    let pages = pages.unwrap().unwrap();
    let mut pair = Pair::golden();
    reshaped(&mut pair, &shaped);
    for at in 0..2 {
        set(&mut pair, at, "hugepages", pages.clone());
    }
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["shape"]), (0, &shaped), "{record}");
    for unit in 0..2 {
        let entry = &record["units"][unit];
        assert_eq!(entry["shape_sha256"], sha256_of(file).as_str());
        assert_eq!(entry["hugepages"], pages);
    }
    assert_eq!(pages["share"], share);
}

/// For a shaped unit, the merge requires `hugepages.arena` to match the page count the measure command derives from
/// the shape.
#[test]
fn hugepages_beside_a_stated_shape_merge_at_the_shape_s_arena_alone() {
    let file = br#"{"read_ops":2,"read_commands":4,"read_ahead":1,"buffer_bytes":2097152,"table_depth":8,"metadata_commands":1}"#;
    let read = super::shape::Record::parse(file).unwrap();
    let shaped = read.json();
    assert_eq!(input_refusal(&shaped), None);
    let measured = Shape {
        record: Some(read),
        ..plan().shape
    };
    let pages = hugepaged(Some(64), (measured.cell_pools(), (0, 0)), |_| Some(128));
    let pages = pages.unwrap().unwrap();
    let arena = pages["arena"].as_u64().unwrap();
    assert_eq!(
        arena, 33,
        "32 buffers of 2 MiB and the reservation pool's two of 4 KiB: {pages}"
    );
    let with = |arena: u64| json!({"share": 64, "arena": arena, "free": 128});
    assert_eq!(with(arena), pages);
    let mut pair = Pair::golden();
    reshaped(&mut pair, &shaped);
    for at in 0..2 {
        set(&mut pair, at, "hugepages", pages.clone());
    }
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    for other in [arena - 1, arena + 1] {
        for at in 0..2 {
            set(&mut pair, at, "hugepages", with(other));
        }
        let why = format!(
            "cell-record holds hugepages of an arena of {other} pages, and its shape's pools take {arena}"
        );
        assert_eq!(refused(&pair, None), unit_named(&pair, 0, &why));
    }
    drop(pair);
    let mut unshaped = Pair::golden();
    for at in 0..2 {
        set(&mut unshaped, at, "hugepages", with(arena + 1));
    }
    let (exit, record) = unshaped.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    drop(unshaped);

    use super::shape::Arena;
    let stand = hugepaged(Some(64), (measured.pools(), (0, 0)), |_| Some(128));
    let stand = stand.unwrap().unwrap()["arena"].as_u64().unwrap();
    assert!(
        stand < arena,
        "the stand's arena, {stand}, and the cell's, {arena}"
    );
    let parsed: super::merge::Shaped = serde_json::from_value(shaped.clone()).unwrap();
    let charges = [Arena::Cell, Arena::Stand].map(|arena| parsed.charged(arena));
    assert_eq!(charges, [Ok(arena), Ok(stand)]);
    let ran_over = ["io2", "ebs", "nvme", "hdd", "made"].map(Arena::of);
    let cell = Arena::Cell;
    assert_eq!(ran_over, [Arena::Stand, cell, cell, cell, cell]);
    let mut pair = Pair::golden();
    reshaped(&mut pair, &shaped);
    for at in 0..2 {
        recast(&mut pair, at, "kind", "io2".into());
        set(&mut pair, at, "hugepages", with(stand));
    }
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    for at in 0..2 {
        set(&mut pair, at, "hugepages", with(arena));
    }
    let why = format!(
        "cell-record holds hugepages of an arena of {arena} pages, and its shape's pools take {stand}"
    );
    assert_eq!(refused(&pair, None), unit_named(&pair, 0, &why));
}

#[test]
fn each_unit_s_hugepages_stand_in_the_run_s_record_and_the_most_free_pages_may_be_a_later_unit_s() {
    let pages = |arena: u64, free: u64| json!({"share": 4, "arena": arena, "free": free});
    let mut pair = Pair::golden();
    set(&mut pair, 0, "hugepages", pages(1, 7));
    set(&mut pair, 1, "hugepages", pages(2, 8));
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let read = [0, 1].map(|unit| record["units"][unit]["hugepages"].clone());
    assert_eq!(read, [pages(1, 7), pages(2, 8)]);
    set(&mut pair, 1, "hugepages", pages(2, 7));
    let named = "the 2 shares of 4 pages pass the most free pages a unit read, 7";
    assert_eq!(refused(&pair, None), named);
}

#[test]
fn a_unit_whose_root_names_another_directory_takes_its_rewritten_record_in_the_directory_it_holds()
{
    let mut pair = Pair::rows();
    let root = pair.units[1].path().to_owned();
    for name in [RECORD, CELL_SAMPLES] {
        std::fs::remove_file(pair.units[1].anchored().join(name)).unwrap();
    }
    let held = super::device_tests::beside_a_substitute(&root, Path::new(""), || {
        let (dir, record) = pair.unit(1);
        resampled(dir, record, SAMPLES);
    });
    for name in [RECORD, CELL_SAMPLES] {
        assert!(held.contains(&name.into()), "{name}: {held:?}");
    }
}

#[test]
fn a_unit_of_another_clock_compare_journal_or_phases_than_the_measure_command_states_is_refused() {
    let other = "cell-record is not of the form the measure command writes";
    for (key, value) in [
        ("clock", json!("shipped")),
        ("clock", json!("")),
        ("compare", json!("sampled")),
        ("journal", json!("none")),
    ] {
        let refusal = form_refused(key, value.clone());
        assert!(refusal.ends_with(other), "{key} {value}: {refusal}");
    }
    for (key, value) in [
        ("clock", json!(null)),
        ("compare", json!(1)),
        ("journal", json!(["none"])),
        ("phases", json!("load")),
        ("phases", json!([1])),
    ] {
        let refusal = form_refused(key, value.clone());
        assert!(refusal.ends_with(other), "{key} {value}: {refusal}");
    }
    let five =
        "cell-record names other phases than the five, and the merge takes units of five phases";
    for phases in [
        json!(["load", "steady", "saturation"]),
        json!([]),
        json!(["load", "steady", "saturation", "refill", "restart"]),
        json!([
            "load",
            "steady",
            "saturation",
            "restart",
            "refill",
            "refill"
        ]),
    ] {
        let refusal = form_refused("phases", phases.clone());
        assert!(refusal.ends_with(five), "{phases}: {refusal}");
    }
    let three = |counts: Value| json!({"load": counts.clone(), "steady": counts.clone(), "saturation": counts});
    let keyed = [
        ("gets_reported_from_draining", json!({"hit": 0, "other": 0})),
        ("payload_writes", json!({"commands": 0, "members": 0})),
    ];
    for (key, counts) in &keyed {
        let refusal = form_refused(key, three(counts.clone()));
        assert!(
            refusal.ends_with(other),
            "five phases beside three keys of {key}: {refusal}"
        );
    }
    let mut short = Pair::golden();
    for at in 0..2 {
        set(
            &mut short,
            at,
            "phases",
            json!(["load", "steady", "saturation"]),
        );
        for (key, counts) in &keyed {
            set(&mut short, at, key, three(counts.clone()));
        }
    }
    let refusal = refused(&short, None);
    assert!(refusal.ends_with(five), "a short run's record: {refusal}");
    drop(short);
    {
        let (key, value) = ("compare", json!("edges"));
        let mut pair = Pair::golden();
        let pooled = |pair: &mut Pair, at: usize| {
            if key == "compare" {
                set(pair, at, "pool_bytes", json!(1_u64 << 31));
            }
        };
        for at in 0..2 {
            set(&mut pair, at, "class", json!("characterization"));
        }
        set(&mut pair, 1, key, value.clone());
        pooled(&mut pair, 1);
        let refusal = refused(&pair, None);
        let unlike = format!("differs from unit 1 in {key}");
        assert!(refusal.contains(&unlike), "{key}: {refusal}");
        set(&mut pair, 0, key, value.clone());
        pooled(&mut pair, 0);
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
        assert_eq!(record[key], value, "the run's record states {key}");
    }
    let refusal = form_refused("clock_cause", json!("Missing"));
    assert!(
        refusal.ends_with(other),
        "a cause beside the scripted clock: {refusal}"
    );
    let refusal = form_refused("clock", json!("segment-untrusted"));
    assert!(
        refusal.ends_with(other),
        "an untrusted clock with no cause: {refusal}"
    );
    let mut untrusted = Pair::golden();
    for at in 0..2 {
        set(&mut untrusted, at, "class", json!("characterization"));
        set(&mut untrusted, at, "clock", json!("segment-untrusted"));
        set(&mut untrusted, at, "clock_cause", json!("Missing"));
        set(&mut untrusted, at, "shape_selected", json!(at == 0));
    }
    let (exit, record) = untrusted.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["clock"], "segment-untrusted");
    for at in 0..2 {
        let unit = &record["units"][at];
        assert_eq!(unit["clock_cause"], "Missing", "unit {at}");
        assert_eq!(unit["shape_selected"], (at == 0), "unit {at}");
    }
    drop(untrusted);
    let mut mixed = Pair::golden();
    for at in 0..2 {
        set(&mut mixed, at, "class", json!("characterization"));
    }
    set(&mut mixed, 1, "clock", json!("segment-untrusted"));
    set(&mut mixed, 1, "clock_cause", json!("Missing"));
    let refusal = refused(&mixed, None);
    assert!(
        refusal.contains("differs from unit 1 in clock"),
        "{refusal}"
    );
    set(&mut mixed, 0, "clock", json!("segment-untrusted"));
    set(&mut mixed, 0, "clock_cause", json!("Missing"));
    let (exit, record) = mixed.merged(None);
    assert_eq!(
        (exit, &record["refusal"]),
        (0, &Value::Null),
        "the refusal of two clocks is replaced: {record}"
    );
    drop(mixed);
    for class in ["baseline", "noise"] {
        let mut sealed = Pair::golden();
        for at in 0..2 {
            set(&mut sealed, at, "class", json!(class));
            set(&mut sealed, at, "clock", json!("segment-untrusted"));
            set(&mut sealed, at, "clock_cause", json!("Missing"));
        }
        let refusal = refused(&sealed, None);
        assert!(refusal.ends_with(other), "{class}: {refusal}");
    }
    let pair = Pair::golden();
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    let stated = (&record["clock"], &record["compare"], &record["journal"]);
    assert_eq!(
        stated,
        (&json!("scripted"), &json!("whole"), &json!("closed"))
    );
    assert_eq!(record["phases"].as_array().unwrap().len(), 5);
}

fn journal_opening(region_blocks: u64) -> Value {
    json!({"region_blocks": region_blocks, "share_bytes": 67_108_864, "share_interval_us": 1_000_000,
        "pass_unit_ns": 61_036, "pass_run_units": 32})
}

fn journal_phases(phases: &[&str]) -> Value {
    let refusals =
        json!({"queue": 0, "certificate": 1, "capacity": 0, "full": 0, "closed": 0, "unread": 0});
    let phase = json!({
        "blocks": 3,
        "records": 5,
        "fill_bytes_staged": 640,
        "fill_bytes_acknowledged": 640,
        "publications": 0,
        "passes": 0,
        "quarantined": 0,
        "store_steps": 2,
        "page_commits": 0,
        "pass_ns": 0,
        "pass_bytes_written": 0,
        "pass_bytes_read": 0,
        "store_step_ns": null,
        "refusals": refusals,
        "drain": "whole",
        "drain_us": 40,
        "drain_blocks": 1,
        "drain_store_steps": 1,
        "drain_store_step_ns": null,
        "drain_publications": 0,
        "drain_passes": 0,
        "drain_quarantined": 0,
        "drain_pass_ns": 0,
        "drain_pass_bytes_written": 0,
        "drain_pass_bytes_read": 0,
    });
    let phases = phases
        .iter()
        .map(|name| ((*name).to_owned(), phase.clone()));
    Value::Object(phases.collect())
}

const OTHER: &str = "cell-record is not of the form the measure command writes";

#[test]
fn a_closed_unit_s_record_holds_no_member_of_an_open_journal_and_an_open_one_holds_all_three() {
    for (key, value) in [
        ("store", json!("memory")),
        ("journal_opening", json!(null)),
        ("journal_opening", journal_opening(259)),
        ("journal_phases", journal_phases(&PHASES)),
    ] {
        let refusal = form_refused(key, value.clone());
        assert!(
            refusal.ends_with(OTHER),
            "closed beside {key} {value}: {refusal}"
        );
    }
    let mut pair = Pair::golden();
    set(&mut pair, 1, "journal", json!("open"));
    let refusal = refused(&pair, None);
    assert!(
        refusal.ends_with(OTHER),
        "open beside none of its members: {refusal}"
    );
}

fn planted_run(
    unit: &Scratch,
    (ran, share): (&Ran, Option<crate::storage::HostShare>),
    serial: &str,
    owner: u32,
) -> Value {
    let tape = Tape::parse(super::phases_tests::WARM_TAPE).unwrap();
    let (header, text) = (tape.header(), ran.samples.text());
    let mut inputs = inputs(unit.path());
    inputs.seed = header.seed;
    let line = identity(&inputs.base(), serial, &format!("nvme{owner}n1"));
    state::publish(&unit.anchored(), IDENTITY, line.as_bytes()).unwrap();
    state::publish(&unit.anchored(), CELL_SAMPLES, text.as_bytes()).unwrap();
    let cpus = CpuSet::from_cpus(&[owner as usize, owner as usize + 1]).unwrap();
    let saturation = &parts(text, &header_line(header, &inputs.run)).unwrap()[2];
    let spanned = (
        saturation.hit_bytes,
        saturation.end_us - saturation.begin_us,
    );
    let provenance = super::record::Provenance {
        samples_sha256: Some(sha256_of(text.as_bytes())),
        workload_sha256: header.workload_sha256.clone(),
        cpus: cpus_of(Ok(cpus), Ok(owner)).unwrap(),
        generator: share_of(spanned, 1000),
        ..provenance()
    };
    let attached = super::record::Attached {
        clock: "segment",
        journal: super::journal::Word::Plan,
        recovery_share: share,
        ..super::record::Attached::scripted()
    };
    let (sets, run) = (
        super::binding::patch_sets(),
        (&inputs, header.kind.as_str()),
    );
    let released = Ok("ok".to_owned());
    let end = super::record::ended_attached(sets, run, ran, released, (provenance, attached));
    assert_eq!(end.exit, 0, "{}", end.record);
    inputs.state = unit.anchored();
    sealed(&inputs, end, true).record
}

fn opened_share(ran: &Ran) -> Option<crate::storage::HostShare> {
    let opening = ran.journal.opening?;
    Some(crate::storage::HostShare {
        bytes: opening.share_bytes,
        interval: opening.share_interval,
        owners: 1,
    })
}

fn open_pair(ran: &Ran) -> Pair {
    open_pair_stating(ran, opened_share(ran))
}

fn open_pair_stating(ran: &Ran, share: Option<crate::storage::HostShare>) -> Pair {
    let quiet = super::binding::spawn_quiet();
    let units = [Scratch::new(), Scratch::new()];
    let records = [
        planted_run(&units[0], (ran, share), "vol0a", 0),
        planted_run(&units[1], (ran, share), "vol0b", 2),
    ];
    Pair {
        run: private_scratch(),
        held: [units[0].anchored(), units[1].anchored()],
        units,
        records,
        quiet: Some(quiet),
    }
}

fn changed(ran: &Ran, change: &dyn Fn(&mut Value)) -> Pair {
    let mut pair = open_pair(ran);
    for at in 0..2 {
        let (dir, record) = pair.unit(at);
        change(record);
        rewritten(dir, record);
    }
    pair
}

super::binding::head_form! {
    fn produced() -> Ran {
        let plan = super::journal_tests::journaled_plan();
        let (ran, _) = super::journal_tests::run_of(&plan, super::phases_tests::WARM_TAPE);
        assert_eq!(ran.cut, None);
        ran
    }

    /// For a named shape on `ebs`, the journal plan supplies 67,108,864 bytes per 1,000,000 ticks for one owner. The merge requires each unit's `recovery_share` to match the share in its journal opening.
    #[test]
    fn a_named_shape_under_an_open_journal_states_its_opening_s_share_and_the_merge_holds_the_two_to_one() {
        use super::inputs_tests::{admitted, given};
        use super::measure_tests::{cell_checked, on_low_cpus};
        let scratch = Scratch::new();
        let whole = admitted(&scratch);
        let workload = whole.get("KESTRIKE_CELL_WORKLOAD").unwrap().clone();
        let mut text = WORKLOAD.to_owned();
        for (from, to) in [
            ("\"kind\":\"made\"", "\"kind\":\"ebs\""),
            ("\"object_bytes\":[4096,1048576]", "\"object_bytes\":[4096,200000]"),
            ("\"large_object_bytes\":1048576", "\"large_object_bytes\":200000"),
        ] {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text = text.replace(from, to);
        }
        std::fs::write(&workload, text).unwrap();
        let named = json!(super::shape::Values::absent(2)).to_string();
        let file = scratch.path().join("shape.json");
        std::fs::write(&file, named).unwrap();
        let words = [
            ("SHAPE", file.to_str().unwrap()),
            ("CLOCK", "segment"),
            ("JOURNAL", "plan"),
            ("CLASS", "characterization"),
        ];
        let asked = given(&whole, &words);
        let read = on_low_cpus(|| cell_checked(&|name| asked.get(name).cloned().map(Into::into)));
        let checked = read.unwrap_or_else(|why| panic!("{why}")).plan.shape;
        let record = checked.record.clone().expect("the named record");
        assert_eq!(record.share(), None, "a named record carries no share of its own");
        assert!(record.journal().is_some(), "the plan's journal is laid into the named record");
        let planned = crate::storage::HostShare {
            bytes: 64 << 20,
            interval: 1_000_000,
            owners: 1,
        };
        assert_eq!(checked.recovery_share(), Ok(planned), "the share of the checked plan");

        let mut plan = super::journal_tests::journaled_plan();
        plan.shape.record = Some(record);
        let (ran, _) = super::journal_tests::run_of(&plan, super::phases_tests::WARM_TAPE);
        assert_eq!(ran.cut, None);
        let stated = plan.shape.recovery_share();
        assert_eq!(stated, Ok(planned), "the share of the plan that the run's attaches took");
        let pair = open_pair_stating(&ran, stated.ok());
        let share = json!({"bytes": 67_108_864, "interval": 1_000_000, "owners": 1});
        for unit in &pair.records {
            let opening = &unit["journal_opening"];
            let opened = (&opening["share_bytes"], &opening["share_interval_us"]);
            assert_eq!(opened, (&share["bytes"], &share["interval"]), "{opening}");
            assert_eq!(unit["recovery_share"], share);
        }
        let (exit, merged) = pair.merged(None);
        assert_eq!((exit, &merged["refusal"]), (0, &Value::Null), "{merged}");
        assert_eq!(merged["recovery_share"], share);
        drop(pair);

        type Change = fn(&mut Value);
        let differing: [(&str, Change); 4] = [
            ("the fixture's share", |record| {
                record["recovery_share"] = json!({"bytes": 1_u64 << 40, "interval": 1, "owners": 1});
            }),
            ("other bytes", |record| record["recovery_share"]["bytes"] = json!(67_108_865)),
            ("another interval", |record| record["recovery_share"]["interval"] = json!(999_999)),
            ("no share", |record| {
                drop(record.as_object_mut().unwrap().remove("recovery_share"));
            }),
        ];
        for (name, change) in differing {
            let pair = changed(&ran, &change);
            let refusal = refused(&pair, None);
            assert!(refusal.ends_with(OTHER), "an opening beside {name}: {refusal}");
        }
    }

    #[test]
    fn a_unit_s_journal_members_are_held_to_its_journal_word_and_the_units_to_one_opening() {
        let other = OTHER;
        let ran = produced();
        let pair = open_pair(&ran);
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
        assert_eq!(
            (&record["journal"], &record["clock"]),
            (&json!("open"), &json!("segment"))
        );
        let opens = json!({"load": "cold", "restart": "warm", "refill": "cold"});
        for at in 0..2 {
            assert_eq!(record["units"][at]["opens"], opens, "unit {at}");
        }
        drop(pair);

        type Change = fn(&mut Value);
        let changes: [(&str, Change); 12] = [
            ("a store of file", |record| record["store"] = json!("file")),
            ("a store of null", |record| record["store"] = json!(null)),
            ("an opening of no share_bytes", |record| {
                let opening = record["journal_opening"].as_object_mut().unwrap();
                opening.remove("share_bytes");
            }),
            ("an opening of null", |record| {
                record["journal_opening"] = json!(null)
            }),
            ("phases of null", |record| {
                record["journal_phases"] = json!(null)
            }),
            ("phases of no refill", |record| {
                let phases = record["journal_phases"].as_object_mut().unwrap();
                phases.remove("refill");
            }),
            ("a sixth phase", |record| {
                record["journal_phases"]["open"] = record["journal_phases"]["load"].clone();
            }),
            ("records of a string", |record| {
                record["journal_phases"]["load"]["records"] = json!("5");
            }),
            ("refusals of an array", |record| {
                record["journal_phases"]["load"]["refusals"] = json!([0, 1, 0, 0, 0, 0]);
            }),
            ("no store", |record| {
                drop(record.as_object_mut().unwrap().remove("store"))
            }),
            ("no journal_opening", |record| {
                drop(record.as_object_mut().unwrap().remove("journal_opening"));
            }),
            ("no journal_phases", |record| {
                drop(record.as_object_mut().unwrap().remove("journal_phases"));
            }),
        ];
        for (name, change) in changes {
            let pair = changed(&ran, &change);
            let refusal = refused(&pair, None);
            assert!(refusal.ends_with(other), "open beside {name}: {refusal}");
        }

        let mut pair = open_pair(&ran);
        let mut opening = pair.records[1]["journal_opening"].clone();
        opening["region_blocks"] = (opening["region_blocks"].as_u64().unwrap() + 4).into();
        set(&mut pair, 1, "journal_opening", opening);
        let refusal = refused(&pair, None);
        assert!(
            refusal.contains("differs from unit 1 in journal_opening"),
            "{refusal}"
        );
    }

    #[test]
    fn an_open_unit_s_record_is_held_to_the_measure_command_s_bounds_and_to_its_samples() {
        let ran = produced();
        let tape = Tape::parse(super::phases_tests::WARM_TAPE).unwrap();
        let sampled = parts(
            ran.samples.text(),
            &header_line(tape.header(), "made-run-1"),
        )
        .unwrap();
        let load = (sampled[0].fills, sampled[0].fill_bytes);
        assert_eq!(
            load,
            (8, 3 * 4096 + 5 * 200_000),
            "the tape's load: three fills of 4096 body bytes and five of 200000"
        );

        // Rounding adds three blocks to the planned journal size, so valid `region_blocks` values run from 259 through 65,539 in steps of four.
        for region in [259u64, 263, 65_539] {
            let pair = changed(&ran, &|record| {
                record["journal_opening"]["region_blocks"] = region.into()
            });
            let (exit, record) = pair.merged(None);
            assert_eq!(
                (exit, &record["refusal"]),
                (0, &Value::Null),
                "a region of {region}"
            );
        }
        type Change = fn(&mut Value);
        let formed: [(&str, Change); 14] = [
            ("the scripted clock", |record| {
                record["clock"] = json!("scripted")
            }),
            ("the blocks a plan asks at least, ahead of the rounding", |record| {
                record["journal_opening"]["region_blocks"] = json!(256);
            }),
            ("a region below the plan's", |record| {
                record["journal_opening"]["region_blocks"] = json!(258);
            }),
            ("a region between two that a layout holds", |record| {
                record["journal_opening"]["region_blocks"] = json!(260);
            }),
            ("a region above the plan's", |record| {
                record["journal_opening"]["region_blocks"] = json!(65_540);
            }),
            ("a region a root's unit above the plan's", |record| {
                record["journal_opening"]["region_blocks"] = json!(65_543);
            }),
            ("a share of no bytes", |record| {
                record["journal_opening"]["share_bytes"] = json!(0)
            }),
            ("a share of no interval", |record| {
                record["journal_opening"]["share_interval_us"] = json!(0);
            }),
            ("a pass of no pace", |record| {
                record["journal_opening"]["pass_unit_ns"] = json!(0);
            }),
            ("a pass of no run", |record| {
                record["journal_opening"]["pass_run_units"] = json!(0);
            }),
            ("a partial drain", |record| {
                record["journal_phases"]["load"]["drain"] = json!("partial");
            }),
            ("no drain", |record| {
                record["journal_phases"]["steady"]["drain"] = json!("none")
            }),
            ("a drain of no span", |record| {
                record["journal_phases"]["refill"]["drain_us"] = json!(null);
            }),
            ("staged bytes below the acknowledged ones", |record| {
                let load = &mut record["journal_phases"]["load"];
                load["fill_bytes_staged"] =
                    (load["fill_bytes_acknowledged"].as_u64().unwrap() - 1).into();
            }),
        ];
        for (name, change) in formed {
            let pair = changed(&ran, &change);
            let refusal = refused(&pair, None);
            assert!(refusal.ends_with(OTHER), "open beside {name}: {refusal}");
        }
        let counted: [(&str, Change, &str); 3] = [
            (
                "a record more than the load's fills",
                |record| record["journal_phases"]["load"]["records"] = json!(9),
                "a journal of 9 records and 1013760 acknowledged bytes under load, and its samples' load holds 8 acknowledged fills of 1012288 body bytes",
            ),
            (
                "no record beside the restart's fill",
                |record| record["journal_phases"]["restart"]["records"] = json!(0),
                "a journal of 0 records and 4160 acknowledged bytes under restart, and its samples' restart holds 1 acknowledged fills of 4096 body bytes",
            ),
            (
                "acknowledged bytes below the fills' bodies",
                |record| {
                    record["journal_phases"]["load"]["fill_bytes_acknowledged"] = json!(1_012_287);
                },
                "a journal of 8 records and 1012287 acknowledged bytes under load, and its samples' load holds 8 acknowledged fills of 1012288 body bytes",
            ),
        ];
        for (name, change, why) in counted {
            let pair = changed(&ran, &change);
            let refusal = refused(&pair, None);
            assert!(refusal.ends_with(why), "open beside {name}: {refusal}");
        }
    }

    #[test]
    fn a_restart_that_opened_cold_under_an_open_journal_merges_for_characterization_alone() {
        let ran = produced();
        let cold = |record: &mut Value| record["opens"][1]["open"] = json!("cold");
        let mut pair = open_pair(&ran);
        let (dir, record) = pair.unit(1);
        cold(record);
        rewritten(dir, record);
        let refusal = refused(&pair, None);
        let why = "cell-record reads a restart that opened cold under an open journal, which the class characterization alone takes";
        assert!(
            refusal.starts_with("unit 2 ") && refusal.ends_with(why),
            "{refusal}"
        );
        for at in 0..2 {
            set(&mut pair, at, "class", json!("characterization"));
        }
        let (exit, record) = pair.merged(None);
        assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
        let restarts = [0, 1].map(|unit| record["units"][unit]["opens"]["restart"].clone());
        assert_eq!(restarts, [json!("warm"), json!("cold")]);
        drop(pair);

        type Change = fn(&mut Value);
        let opens: [(&str, Change); 3] = [
            ("two opens", |record| {
                drop(record["opens"].as_array_mut().unwrap().pop())
            }),
            ("a refused open", |record| {
                record["opens"][0]["open"] = json!("refused")
            }),
            ("an open of no word", |record| {
                record["opens"][2]["open"] = json!(null)
            }),
        ];
        for (name, change) in opens {
            let pair = changed(&ran, &change);
            let refusal = refused(&pair, None);
            assert!(refusal.ends_with(OTHER), "{name}: {refusal}");
        }
    }
}

#[test]
fn compared_bytes_below_the_hit_bytes_merge_under_the_edges_compare_alone() {
    let (hit_bytes, span_us) = saturation();
    let read = hit_bytes / 2;
    assert!(read > 0);
    let below = json!({
        "pattern_bytes": PATTERN_BYTES,
        "pattern_us": 1,
        "hit_bytes": hit_bytes,
        "compared_bytes": read,
        "span_us": span_us,
        "share_ppm": share_ppm(read, 1, span_us).unwrap(),
    });
    let whole = form_refused("generator", below.clone());
    let unstated = "cell-record holds a generator whose share_ppm its members do not state";
    assert!(whole.ends_with(unstated), "{whole}");
    let mut pair = Pair::golden();
    for at in 0..2 {
        set(&mut pair, at, "class", json!("characterization"));
        set(&mut pair, at, "compare", json!("edges"));
        set(&mut pair, at, "pool_bytes", json!(1_u64 << 31));
        set(&mut pair, at, "generator", below.clone());
    }
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["compare"], "edges");
    assert_eq!(record["units"][1]["generator"]["compared_bytes"], read);
    let stored: Value = serde_json::from_str(&read_record(&pair)).unwrap();
    assert_eq!(stored, record);
    let mut other = stored.clone();
    other["compare"] = json!("whole");
    state::publish(
        &pair.run.anchored(),
        RECORD,
        format!("{other}\n").as_bytes(),
    )
    .unwrap();
    let (exit, _) = pair.merged(None);
    assert_eq!(
        exit, 2,
        "a run's record of a whole compare below its hit bytes is no merge's"
    );
}

fn saturated(rows: &[&str]) -> String {
    let mut lines: Vec<&str> = SAMPLES.lines().collect();
    let at = |opening: &str| lines.iter().position(|line| line.starts_with(opening));
    let open = at("{\"phase\":\"saturation\",\"begin_us\"").unwrap();
    let close = at("{\"phase\":\"saturation\",\"end_us\"").unwrap();
    lines.splice(open + 1..close, rows.iter().copied());
    lines.join("\n") + "\n"
}

fn edged(text: &str, compared_bytes: u64) -> Pair {
    let (hit_bytes, span_us) = saturation_of(text);
    let generator = json!({
        "pattern_bytes": PATTERN_BYTES,
        "pattern_us": 1,
        "hit_bytes": hit_bytes,
        "compared_bytes": compared_bytes,
        "span_us": span_us,
        "share_ppm": share_ppm(compared_bytes, 1, span_us).unwrap(),
    });
    let mut pair = Pair::golden();
    for at in 0..2 {
        let (dir, record) = pair.unit(at);
        record["class"] = json!("characterization");
        record["compare"] = json!("edges");
        record["pool_bytes"] = json!(1_u64 << 31);
        record["generator"] = generator.clone();
        resampled(dir, record, text);
    }
    pair
}

fn error_get() -> String {
    let hit = SAMPLES.lines().find(|line| line.ends_with(",\"hit\"]"));
    hit.unwrap().replace(",\"hit\"]", ",\"error\"]")
}

#[test]
fn compared_bytes_under_the_edges_compare_are_held_to_the_gets_of_the_saturation() {
    use super::merge::{EDGES_BYTES, edges_read};
    let record = super::inputs::MAX_RECORD;
    assert_eq!(EDGES_BYTES, 128);
    let bounds = [
        (0, 0, 0, true),
        (128, 0, 0, false),
        (128, 0, 1, true),
        (127, 1, 1, false),
        (128, 1, 1, true),
        (record, 1, 1, true),
        (record + 1, 1, 1, false),
        (record + 1, 1, 2, true),
        (u64::MAX, u64::MAX, u64::MAX, false),
    ];
    for (compared_bytes, hits, gets, held) in bounds {
        let read = edges_read(compared_bytes, hits, gets);
        assert_eq!(
            read, held,
            "{compared_bytes} bytes, {hits} hits of {gets} gets"
        );
    }

    let unread = "cell-record holds a generator of compared_bytes that the gets of its samples' saturation cannot have read";
    let fill = SAMPLES.lines().find(|line| line.ends_with(",\"acked\"]"));
    let erred = error_get();
    for (rows, name) in [(vec![], "no row"), (vec![fill.unwrap()], "a fill alone")] {
        let pair = edged(&saturated(&rows), 128);
        let refusal = refused(&pair, None);
        assert!(refusal.ends_with(unread), "{name}: {refusal}");
    }
    let hits = SAMPLES
        .lines()
        .filter(|line| line.contains(",\"get\",") && line.ends_with(",\"hit\"]"));
    let hits = hits
        .filter(|line| saturated(&[]).lines().all(|kept| kept != *line))
        .count() as u64;
    assert!(hits > 0, "premise: the golden saturation holds hits");
    let pair = edged(SAMPLES, hits * 128 - 1);
    let refusal = refused(&pair, None);
    assert!(
        refusal.ends_with(unread),
        "an edge short of each hit's two: {refusal}"
    );
    drop(pair);
    let pair = edged(SAMPLES, hits * 128);
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    drop(pair);

    let pair = edged(&saturated(&[&erred]), 128);
    let first = pair.merged(None);
    assert_eq!(
        (first.0, &first.1["refusal"]),
        (0, &Value::Null),
        "{}",
        first.1
    );
    let stored: Value = serde_json::from_str(&read_record(&pair)).unwrap();
    assert_eq!(
        stored["phases"][2]["rows"], 2,
        "one get that ended error in each unit"
    );
    assert_eq!(pair.merged(None), first, "the earlier record is a merge's");
    let mut rowless = stored.clone();
    rowless["phases"][2]["rows"] = 0.into();
    for at in 0..2 {
        rowless["phases"][2]["units"][at]["rows"] = 0.into();
    }
    let name = "compared bytes beside a saturation entry of no row";
    refused_keeping(&pair, &format!("{rowless}\n"), b"earlier samples\n", name);
    for at in 0..2 {
        rowless["units"][at]["generator"]["compared_bytes"] = 0.into();
    }
    let text = format!("{rowless}\n");
    state::publish(&pair.run.anchored(), RECORD, text.as_bytes()).unwrap();
    assert_eq!(
        pair.merged(None),
        first,
        "no compared byte beside no row is a merge's record"
    );
}

#[test]
fn a_whole_compare_record_under_a_failure_note_is_held_to_the_whole_compare_s_bytes() {
    let pair = edged(&saturated(&[&error_get()]), 128);
    let first = pair.merged(None);
    assert_eq!(
        (first.0, &first.1["refusal"]),
        (0, &Value::Null),
        "{}",
        first.1
    );
    let mut noted: Value = serde_json::from_str(&read_record(&pair)).unwrap();
    assert_eq!(noted["units"][0]["generator"]["hit_bytes"], 0);
    assert_eq!(noted["phases"].as_array().map(Vec::len), Some(5));
    noted["refusal"] = json!("standard output: BrokenPipe");
    noted["exit"] = 1.into();
    noted["samples_sha256"] = Value::Null;
    let publish = |record: &Value| {
        let text = format!("{record}\n");
        state::publish(&pair.run.anchored(), RECORD, text.as_bytes()).unwrap();
    };
    publish(&noted);
    assert_eq!(
        pair.merged(None),
        first,
        "the edges compare takes compared bytes beside no hit"
    );

    let mut whole = noted.clone();
    whole["compare"] = json!("whole");
    whole["pool_bytes"] = Value::Null;
    let name = "a whole compare beside compared bytes of no hit, under a failure note";
    refused_keeping(&pair, &format!("{whole}\n"), b"earlier samples\n", name);
    for at in 0..2 {
        whole["units"][at]["generator"]["compared_bytes"] = 0.into();
    }
    publish(&whole);
    assert_eq!(
        pair.merged(None),
        first,
        "a whole compare of no hit and no compared byte"
    );
}

#[test]
fn a_generator_of_no_hit_beside_compared_bytes_is_the_edges_compare_s_alone() {
    let generated = |hit_bytes: u64, compared_bytes: u64| {
        let span_us = 1_000_000;
        let stated = json!({
            "pattern_bytes": PATTERN_BYTES,
            "pattern_us": 1,
            "hit_bytes": hit_bytes,
            "compared_bytes": compared_bytes,
            "span_us": span_us,
            "share_ppm": share_ppm(compared_bytes, 1, span_us).unwrap(),
        });
        serde_json::from_value::<super::merge::Generated>(stated).unwrap()
    };
    let never = "holds a generator of hit_bytes or compared_bytes the measure command never states";
    let refused = |hit_bytes, compared_bytes, whole| {
        let refusal = generated(hit_bytes, compared_bytes).admitted(250_000, whole);
        refusal.err().is_some_and(|why| why.ends_with(never))
    };
    assert_eq!(generated(0, 128).admitted(250_000, false), Ok(()));
    assert!(refused(0, 128, true), "a whole compare reads hits alone");
    assert!(refused(4_096, 0, false) && refused(4_096, 0, true));
    for whole in [false, true] {
        assert_eq!(generated(0, 0).admitted(250_000, whole), Ok(()));
        assert_eq!(generated(4_096, 4_160).admitted(250_000, whole), Ok(()));
    }
}

/// Two units whose runs state other rates of their volumes are refused by the member's name, one rated and one not as well as two of other rates, and two units of one pair of rates merge into a record that holds the pair. Units that state no rate hold neither `volume_rates` nor `shape_scope`, and their merge writes no `volume_rates`. A rate of 0, a member of another form, a null, beside `shape_scope` and alone, and one of the two members without the other are no record of the measure command. A record that holds a null `volume_rates` beside the merge's keys is no merge's: it stays, and the merge ends with exit 2. A merge that left the member out of its compared keys would join a rated unit with an unrated one, and one that read a null as no member would take both records.
#[test]
fn units_that_state_other_rates_of_their_volumes_are_refused_by_volume_rates_and_merge_where_both_state_one()
 {
    let rates =
        |operations: u64, bytes: u64| json!({"operations": operations, "bytes_per_s": bytes});
    let rate = |pair: &mut Pair, at: usize, stated: Value| {
        set(pair, at, "shape_scope", "the attach alone".into());
        set(pair, at, "volume_rates", stated);
    };
    let named = "differs from unit 1 in volume_rates";
    let mut pair = Pair::golden();
    for record in &pair.records {
        let members = record.as_object().unwrap();
        let written = ["volume_rates", "shape_scope"].map(|member| members.contains_key(member));
        assert_eq!(written, [false, false], "the golden units state no rate");
    }
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert!(
        !record.as_object().unwrap().contains_key("volume_rates"),
        "{record}"
    );
    rate(&mut pair, 1, rates(256_000, 4_194_304_000));
    let refusal = refused(&pair, None);
    let by_name = |refusal: &str| refusal.starts_with("unit 2 ") && refusal.ends_with(named);
    assert!(
        by_name(&refusal),
        "a rated unit beside one of no rate: {refusal}"
    );
    rate(&mut pair, 0, rates(16_000, 4_194_304_000));
    let refusal = refused(&pair, None);
    assert!(by_name(&refusal), "two kinds of volume: {refusal}");
    rate(&mut pair, 0, rates(256_000, 4_194_304_000));
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["volume_rates"], rates(256_000, 4_194_304_000));
    assert_eq!(keys_of(&record).len(), 27, "the merge's keys and the rates");
    let again = pair.merged(None);
    assert_eq!(again, (exit, record), "the rated record is a merge's");
    drop(pair);
    let other = "cell-record is not of the form the measure command writes";
    let malformed = [
        rates(0, 4_194_304_000),
        rates(256_000, 0),
        json!({"operations": 256_000}),
        json!({"operations": 256_000, "bytes_per_s": 4_194_304_000_u64, "iops": 1}),
        json!([256_000, 4_194_304_000_u64]),
        json!("256000"),
        Value::Null,
    ];
    for value in malformed {
        let mut pair = Pair::golden();
        for at in [0, 1] {
            rate(&mut pair, at, value.clone());
        }
        let refusal = refused(&pair, None);
        assert!(
            refusal.starts_with("unit 1 ") && refusal.ends_with(other),
            "{value}: {refusal}"
        );
    }
    let lone = [
        ("volume_rates", rates(256_000, 4_194_304_000)),
        ("volume_rates", Value::Null),
        ("shape_scope", "the attach alone".into()),
        ("shape_scope", Value::Null),
    ];
    for (member, value) in lone {
        let refusal = form_refused(member, value.clone());
        assert!(
            refusal.ends_with(other),
            "{member} alone, {value}: {refusal}"
        );
    }
    let pair = Pair::golden();
    let first = pair.merged(None);
    assert_eq!(pair.merged(None), first, "premise: the record is a merge's");
    let mut nulled: Value = serde_json::from_str(&read_record(&pair)).unwrap();
    nulled["volume_rates"] = Value::Null;
    let name = "a null volume_rates in the record of a merge of units that state no rate";
    refused_keeping(&pair, &format!("{nulled}\n"), b"earlier samples\n", name);
}

#[test]
fn a_refusal_of_units_of_two_compares_is_replaced_by_the_next_merge() {
    let (hit_bytes, span_us) = saturation();
    let read = hit_bytes / 2;
    let below = json!({
        "pattern_bytes": PATTERN_BYTES,
        "pattern_us": 1,
        "hit_bytes": hit_bytes,
        "compared_bytes": read,
        "span_us": span_us,
        "share_ppm": share_ppm(read, 1, span_us).unwrap(),
    });
    let mut pair = Pair::golden();
    for at in 0..2 {
        set(&mut pair, at, "class", json!("characterization"));
    }
    set(&mut pair, 1, "compare", json!("edges"));
    set(&mut pair, 1, "pool_bytes", json!(1_u64 << 31));
    set(&mut pair, 1, "generator", below.clone());
    let refusal = refused(&pair, None);
    assert!(
        refusal.contains("differs from unit 1 in compare"),
        "{refusal}"
    );
    set(&mut pair, 0, "compare", json!("edges"));
    set(&mut pair, 0, "pool_bytes", json!(1_u64 << 26));
    set(&mut pair, 0, "generator", below);
    let refusal = refused(&pair, None);
    assert!(
        refusal.contains("differs from unit 1 in pool_bytes"),
        "two lengths of the pool's run: {refusal}"
    );
    set(&mut pair, 0, "pool_bytes", json!(1_u64 << 31));
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["compare"], "edges");
    assert_eq!(record["pool_bytes"], 1_u64 << 31);
    drop(pair);
    let other = "cell-record is not of the form the measure command writes";
    let mut counted = Pair::golden();
    set(&mut counted, 1, "concurrency", json!(72));
    let refusal = refused(&counted, None);
    assert!(
        refusal.contains("differs from unit 1 in concurrency"),
        "two counts of requests in flight: {refusal}"
    );
    drop(counted);
    let refusal = form_refused("concurrency", json!(0));
    assert!(refusal.ends_with(other), "no request in flight: {refusal}");
    let refusal = form_refused("concurrency", Value::Null);
    assert!(
        refusal.ends_with(other),
        "no count beside exit 0: {refusal}"
    );
    let mut filling = Pair::golden();
    set(&mut filling, 1, "fills_in_flight", json!(32));
    let refusal = refused(&filling, None);
    assert!(
        refusal.contains("differs from unit 1 in fills_in_flight"),
        "two counts of fills in flight: {refusal}"
    );
    for at in 0..2 {
        set(&mut filling, at, "fills_in_flight", json!(32));
    }
    let (exit, record) = filling.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(
        (&record["fills_in_flight"], &record["concurrency"]),
        (&json!(32), &json!(2))
    );
    drop(filling);
    let plan = json!({"bytes": 67_108_864, "interval": 1_000_000, "owners": 1});
    let fixture = json!({"bytes": 1_u64 << 40, "interval": 1, "owners": 1});
    let unstated = Pair::golden();
    assert_eq!(unstated.records[0].get("recovery_share"), None);
    let (exit, record) = unstated.merged(None);
    assert_eq!(
        (exit, &record["recovery_share"]),
        (0, &Value::Null),
        "{record}"
    );
    drop(unstated);
    let mut shared = Pair::golden();
    set(&mut shared, 1, "recovery_share", plan.clone());
    let refusal = refused(&shared, None);
    assert!(
        refusal.contains("differs from unit 1 in recovery_share"),
        "a share beside a record that states none: {refusal}"
    );
    set(&mut shared, 0, "recovery_share", fixture);
    let refusal = refused(&shared, None);
    assert!(
        refusal.contains("differs from unit 1 in recovery_share"),
        "two shares: {refusal}"
    );
    set(&mut shared, 0, "recovery_share", plan.clone());
    let (exit, record) = shared.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["recovery_share"], plan);
    drop(shared);
    for share in [
        Value::Null,
        json!(1),
        json!({"bytes": 0, "interval": 1, "owners": 1}),
        json!({"bytes": 1, "interval": 0, "owners": 1}),
        json!({"bytes": 1, "interval": 1, "owners": 0}),
        json!({"bytes": 1, "interval": 1, "owners": 129}),
        json!({"bytes": 1, "interval": 1}),
        json!({"bytes": 1, "interval": 1, "owners": 1, "other": 1}),
    ] {
        let refusal = form_refused("recovery_share", share.clone());
        assert!(refusal.ends_with(other), "{share}: {refusal}");
    }
    let refusal = form_refused("fills_in_flight", json!(0));
    assert!(refusal.ends_with(other), "no fill in flight: {refusal}");
    let refusal = form_refused("fills_in_flight", Value::Null);
    assert!(
        refusal.ends_with(other),
        "no count of fills beside exit 0: {refusal}"
    );
    let refusal = form_refused("pool_bytes", json!(1_u64 << 31));
    assert!(
        refusal.ends_with(other),
        "a pool beside the whole compare: {refusal}"
    );
    let mut bare = Pair::golden();
    for at in 0..2 {
        set(&mut bare, at, "class", json!("characterization"));
        set(&mut bare, at, "compare", json!("edges"));
    }
    let refusal = refused(&bare, None);
    assert!(
        refusal.ends_with(other),
        "the edges compare with no pool: {refusal}"
    );
    drop(bare);
    for class in ["baseline", "noise", "candidate"] {
        let mut sealed = Pair::golden();
        for at in 0..2 {
            set(&mut sealed, at, "class", json!(class));
            set(&mut sealed, at, "compare", json!("edges"));
        }
        let refusal = refused(&sealed, None);
        assert!(refusal.ends_with(other), "{class}: {refusal}");
    }
}

fn read_record(pair: &Pair) -> String {
    read(pair.run.path(), RECORD).unwrap()
}

fn merged_over_a_directory_at_the_record_s_staging_name(root: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let noted = |path: &Path, bytes: &[u8]| {
        let mut file = std::fs::File::create_new(path).unwrap();
        file.write_all(bytes).unwrap();
    };
    let pair = Pair::golden();
    let run = pair.run.path();
    std::fs::create_dir(run.join(format!("{RECORD}.tmp"))).unwrap();
    noted(&root.join("state"), run.as_os_str().as_bytes());
    let mut locking = |state: &Path| {
        let lock = OwnerLock::acquire(state)?;
        noted(&root.join("held"), b"");
        Ok(lock)
    };
    let effects = Effects {
        built: &executable,
        placed: &super::merge::identity,
        lock: &mut locking,
        publish: &mut state::publish,
        remove: &mut state::remove,
        told: &mut super::merge::told,
    };
    let units = [pair.units[0].path(), pair.units[1].path()];
    let (exit, _) = merging_with(run, &units, None, effects);
    noted(&root.join("ended"), exit.to_string().as_bytes());
}

#[test]
fn a_merge_frees_the_owner_lock_ahead_of_the_stalled_line_of_its_refusal() {
    use std::os::unix::ffi::OsStringExt;
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_MERGE";
    if let Some(root) = stalled_child_root(ROOT) {
        merged_over_a_directory_at_the_record_s_staging_name(&root);
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::merge_tests::",
        "a_merge_frees_the_owner_lock_ahead_of_the_stalled_line_of_its_refusal",
    );
    let scratch = Scratch::new();
    let root = scratch.path();
    let state = || {
        let path = std::fs::read(root.join("state"))?;
        Ok::<_, std::io::Error>(std::path::PathBuf::from(std::ffi::OsString::from_vec(path)))
    };
    let (text, ended) = stalled(case, (ROOT, root), || OwnerLock::acquire(&state()?));
    let usage = super::merge::USAGE;
    assert_eq!(
        text,
        format!("merge: {RECORD}.tmp: no regular file\n{usage}\n")
    );
    let exit = std::fs::read_to_string(root.join("ended"));
    assert_eq!(exit.as_deref().ok(), Some("2"), "the child's end: {ended}");
    assert!(ended.success(), "{ended}");
}

/// The `bodies` and `fragments` members of a run whose fills took their bodies in fragments, each ready at its offer.
fn fragments() -> (Value, Value) {
    let bodies = json!({
        "word": "fragments",
        "begins": "at the offer, every fragment ready",
        "arrival": "in the turn",
        "pace_us": 0,
        "gap_ns": 0,
        "buffer_bytes": 16_384,
        "arena_bytes": 4_429_676_544_u64,
        "lies": "the volume's arena, pool packet-receive",
        "fragment_at": 4096,
        "check": "tag and crc32c",
        "edged": [false, true],
        "checker_cpu": 7,
        "turn_fragments": 32,
        "turn_copy_bytes": 270_336,
    });
    let counts = json!({
        "bodies": 3, "checked": 90, "mismatched": 0, "ahead": 0, "checks_us": 12, "checks_us_max": 7,
        "lists": 6, "copied": 0, "unlisted": 0, "by_checker": 90, "by_owner": 0, "waited": 0,
        "first_lent": 0, "first_copied": 3, "last_lent": 0, "last_copied": 3,
        "turns": 40, "checker_turns": 12,
    });
    (bodies, json!({"load": counts}))
}

/// The same run at a pace of 100 us over thirty fragments, 3,333 ns apart.
fn paced() -> (Value, Value) {
    let (mut bodies, counts) = fragments();
    bodies["begins"] = json!("when the last fragment landed");
    bodies["arrival"] = json!("paced, a diagnostic");
    (bodies["pace_us"], bodies["gap_ns"]) = (json!(100), json!(3_333));
    (bodies, counts)
}

/// Sets unit `at` to the edges compare of a characterization run with `bodies`, and with `counts` where they are not null.
fn bodied(pair: &mut Pair, at: usize, (bodies, counts): (Value, Value)) {
    set(pair, at, "class", json!("characterization"));
    set(pair, at, "compare", json!("edges"));
    set(pair, at, "pool_bytes", json!(1_u64 << 31));
    set(pair, at, "bodies", bodies);
    let (dir, record) = pair.unit(at);
    match counts.is_null() {
        true => drop(record.as_object_mut().unwrap().remove("fragments")),
        false => record["fragments"] = counts,
    }
    rewritten(dir, record);
}

/// A merge that reads the word alone, or that takes a unit's record by its word with no look at the compare beside it, joins a counted unit with a paced one and takes a unit whose fragments no pool could lay.
#[test]
fn units_of_two_forms_of_bodies_are_refused_and_a_unit_s_bodies_are_held_to_the_form_the_measure_command_writes()
 {
    let other = "cell-record is not of the form the measure command writes";
    let unlike = "differs from unit 1 in bodies";
    let mut pair = Pair::golden();
    bodied(&mut pair, 0, (json!({"word": "whole"}), Value::Null));
    bodied(&mut pair, 1, fragments());
    let refusal = refused(&pair, None);
    assert!(refusal.contains(unlike), "two words: {refusal}");
    bodied(&mut pair, 0, paced());
    let refusal = refused(&pair, None);
    assert!(refusal.contains(unlike), "a pace beside none: {refusal}");
    let (bodies, _) = fragments();
    bodied(&mut pair, 0, (bodies.clone(), json!({})));
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["bodies"], bodies, "the run's record states them");
    for at in 0..2 {
        bodied(&mut pair, at, paced());
    }
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["bodies"], paced().0, "a diagnostic run's record");
    drop(pair);
    let pair = Pair::golden();
    let (_, record) = pair.merged(None);
    assert_eq!(record["bodies"], json!({"word": "whole"}));
    drop(pair);

    let refused_as = |name: &str, change: &dyn Fn(&mut Value, &mut Value)| {
        let mut pair = Pair::golden();
        for at in 0..2 {
            let (mut bodies, mut counts) = fragments();
            change(&mut bodies, &mut counts);
            bodied(&mut pair, at, (bodies, counts));
        }
        let refusal = refused(&pair, None);
        assert!(refusal.ends_with(other), "{name}: {refusal}");
    };
    type Change = fn(&mut Value, &mut Value);
    let changes: [(&str, Change); 23] = [
        ("another word", |bodies, _| bodies["word"] = json!("pieces")),
        ("the whole word beside a turn", |bodies, _| {
            bodies["word"] = json!("whole");
        }),
        ("a word of a number", |bodies, _| bodies["word"] = json!(1)),
        ("no beginning", |bodies, _| {
            bodies.as_object_mut().unwrap().remove("begins");
        }),
        ("a beginning of null", |bodies, _| {
            bodies["begins"] = Value::Null;
        }),
        ("the paced beginning with no pace", |bodies, _| {
            bodies["begins"] = json!("when the last fragment landed");
        }),
        ("the paced arrival with no pace", |bodies, _| {
            bodies["arrival"] = json!("paced, a diagnostic");
        }),
        ("the counted words beside a pace", |bodies, _| {
            (bodies["pace_us"], bodies["gap_ns"]) = (json!(100), json!(3_333));
        }),
        ("a gap with no pace", |bodies, _| {
            bodies["gap_ns"] = json!(1)
        }),
        ("a pace above a second", |bodies, _| {
            *bodies = paced().0;
            bodies["pace_us"] = json!(1_000_001);
        }),
        ("a pace with no gap", |bodies, _| {
            *bodies = paced().0;
            bodies["gap_ns"] = json!(0);
        }),
        ("a gap above the pace", |bodies, _| {
            *bodies = paced().0;
            bodies["gap_ns"] = json!(100_001);
        }),
        ("a buffer below a fragment at its byte", |bodies, _| {
            bodies["buffer_bytes"] = json!(12_287);
        }),
        ("an arena in another place", |bodies, _| {
            bodies["lies"] = json!("the heap");
        }),
        ("a fragment at another byte", |bodies, _| {
            bodies["fragment_at"] = json!(192);
        }),
        ("a phase's counts with no lists", |_, counts| {
            counts["load"].as_object_mut().unwrap().remove("lists");
        }),
        ("a check of another name", |bodies, _| {
            bodies["check"] = json!("none");
        }),
        ("three holds for two edges", |bodies, _| {
            bodies["edged"] = json!([true, true, true]);
        }),
        ("a phase's counts with no checker's share", |_, counts| {
            counts["load"].as_object_mut().unwrap().remove("by_checker");
        }),
        ("an arena below a buffer", |bodies, _| {
            bodies["arena_bytes"] = json!(16_383);
        }),
        ("a turn of no fragment", |bodies, _| {
            bodies["turn_fragments"] = json!(0);
        }),
        ("a turn that copies no whole fragment", |bodies, _| {
            bodies["turn_copy_bytes"] = json!(8_191);
        }),
        ("a phase's counts of another member", |_, counts| {
            counts["load"]["late"] = json!(0);
        }),
    ];
    for (name, change) in changes {
        refused_as(name, &change);
    }
    refused_as("no counts beside fragments", &|_, counts| {
        *counts = Value::Null
    });
    let mut unpooled = Pair::golden();
    for at in 0..2 {
        bodied(&mut unpooled, at, fragments());
        set(&mut unpooled, at, "compare", json!("whole"));
        set(&mut unpooled, at, "pool_bytes", Value::Null);
    }
    let refusal = refused(&unpooled, None);
    assert!(refusal.ends_with(other), "the whole compare: {refusal}");
    drop(unpooled);
    let mut counted = Pair::golden();
    for at in 0..2 {
        set(&mut counted, at, "fragments", fragments().1);
    }
    let refusal = refused(&counted, None);
    assert!(refusal.ends_with(other), "counts beside whole: {refusal}");
}

/// A reader that counts a restart row by its place alone, or that takes its words from load's, reads other sums here.
#[test]
fn a_restart_holds_a_row_of_each_word_and_sums_the_hit_and_the_acknowledged_fill_alone() {
    let first = "[9200050,9950000,9950280,\"get\",4,1048576,\"hit\"]\n";
    let last = "[11866716,11866720,11867000,\"get\",1,1048576,\"hit\"]\n";
    let (from, to) = (SAMPLES.find(first).unwrap(), SAMPLES.find(last).unwrap());
    let words = [
        ("get", "hit", 10),
        ("get", "miss", 20),
        ("get", "refused", 30),
        ("get", "error", 40),
        ("get", "mismatched", 50),
        ("fill", "acked", 60),
        ("fill", "refused", 70),
        ("fill", "error", 80),
    ];
    let rows: String = (words.iter())
        .map(|(op, word, bytes)| {
            format!("[9200050,9950000,9950280,\"{op}\",4,{bytes},\"{word}\"]\n")
        })
        .collect();
    let text = [&SAMPLES[..from], &rows, &SAMPLES[to + last.len()..]].concat();
    let figures = |text: &str| -> Vec<(u64, u64, u64)> {
        let parts = parts(text, &header()).unwrap();
        let figures = parts.iter();
        figures
            .map(|part| (part.rows, part.hit_bytes, part.fill_bytes))
            .collect()
    };
    let mut expected = figures(SAMPLES);
    expected[3] = (8, 10, 60);
    assert_eq!(figures(&text), expected);
    let unread = "the samples file holds no whole restart in its place".to_owned();
    for (op, word) in [
        ("fill", "hit"),
        ("fill", "miss"),
        ("fill", "mismatched"),
        ("get", "acked"),
    ] {
        let row = format!("[9200050,9950000,9950280,\"{op}\",4,10,\"{word}\"]\n");
        let text = [&SAMPLES[..from], &row, &SAMPLES[to + last.len()..]].concat();
        assert_eq!(
            parts(&text, &header()).map(drop),
            Err(unread.clone()),
            "{op} {word}"
        );
    }
}

fn bounded(pair: &mut Pair, at: usize, (gets, fills): (u64, u64)) {
    set(pair, at, "class", json!("characterization"));
    set(pair, at, "fills_in_flight", json!(fills));
    let (dir, record) = pair.unit(at);
    record["bounds"] = json!({"gets": gets, "fills": fills});
    let waited = json!({"most": gets, "waited": 3, "wait_p99_us": 271});
    let idle = json!({"most": 1, "waited": 0, "wait_p99_us": null});
    record["in_flight"] = json!({"steady": {"gets": waited, "fills": idle}});
    rewritten(dir, record);
}

/// The merge requires `bounds` and `in_flight` to follow the measure command's record format. All units must agree on the presence and value of `bounds`. When all units omit `bounds`, the merge emits `"one count"`.
#[test]
fn units_that_differ_in_their_bounds_are_refused_and_a_unit_with_none_reads_as_one_count() {
    let other = "cell-record is not of the form the measure command writes";
    let unlike = "differs from unit 1 in bounds";
    let pair = Pair::golden();
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["bounds"], json!("one count"), "units with no member");
    drop(pair);

    let mut pair = Pair::golden();
    bounded(&mut pair, 1, (8, 32));
    set(&mut pair, 0, "class", json!("characterization"));
    set(&mut pair, 0, "fills_in_flight", json!(32));
    let refusal = refused(&pair, None);
    assert!(refusal.contains(unlike), "one count beside two: {refusal}");
    bounded(&mut pair, 0, (9, 32));
    let refusal = refused(&pair, None);
    assert!(refusal.contains(unlike), "two counts of gets: {refusal}");
    bounded(&mut pair, 0, (8, 32));
    let (exit, record) = pair.merged(None);
    assert_eq!((exit, &record["refusal"]), (0, &Value::Null), "{record}");
    assert_eq!(record["bounds"], json!({"gets": 8, "fills": 32}));
    assert_eq!(record["fills_in_flight"], json!(32));
    drop(pair);

    type Change = fn(&mut Value);
    let changes: [(&str, Change); 9] = [
        ("no gets", |record| record["bounds"]["gets"] = json!(0)),
        ("fills other than the record's", |record| {
            record["bounds"]["fills"] = json!(31);
        }),
        ("a member more", |record| {
            record["bounds"]["sum"] = json!(40)
        }),
        ("bounds of the merge's words", |record| {
            record["bounds"] = json!("one count");
        }),
        ("bounds of null", |record| record["bounds"] = Value::Null),
        ("a sealed class", |record| record["class"] = json!("noise")),
        ("no places beside the bounds", |record| {
            record.as_object_mut().unwrap().remove("in_flight");
        }),
        ("places beside no bounds", |record| {
            record.as_object_mut().unwrap().remove("bounds");
        }),
        ("a kind's places of another member", |record| {
            record["in_flight"]["steady"]["gets"]["least"] = json!(0);
        }),
    ];
    for (name, change) in changes {
        let mut pair = Pair::golden();
        for at in 0..2 {
            bounded(&mut pair, at, (8, 32));
            let (dir, record) = pair.unit(at);
            change(record);
            rewritten(dir, record);
        }
        let refusal = refused(&pair, None);
        assert!(refusal.ends_with(other), "{name}: {refusal}");
    }
}
