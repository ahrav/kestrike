//! The merge requires the state directories of the cell run's measure units and the `KESTRIKE_CELL_*` variables listed in the merge usage text.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use super::binding::OwnerLock;
use super::measure::{PATTERN_BYTES, generator, published, sealed};
use super::measure_tests::{inputs, provenance};
use super::merge::{BOUND_PPM, Given, Part, command, merged, parts, prepared, read_units};
use super::owner::{Shape, cpus, cpus_of};
use super::owner_tests::Scratch;
use super::phases::{Plan, Ran, Step, WORDS, gated};
use super::phases_tests::{SAMPLES, TAPE, gate, plan};
use super::record::{IDENTITY, RECORD, ended, identity};
use super::samples::{FILE_LIMIT, Samples, header_line};
use super::sim::Sim;
use super::state;
use super::tape::Tape;
use super::tools::sha256_of;
use crate::storage::CpuSet;
use crate::storage::owner_fixture::TestPlatform;

const MERGED: &str = include_str!("fixtures/merged.jsonl");
const CELL_SAMPLES: &str = super::record::SAMPLES;

fn header() -> String {
    header_line(Tape::parse(TAPE).unwrap().header(), "made-run-1")
}

fn share(share_ppm: u64) -> Value {
    json!({
        "pattern_bytes": PATTERN_BYTES,
        "pattern_us": 1000,
        "hit_bytes": 1,
        "compared_bytes": 1,
        "span_us": 1,
        "share_ppm": share_ppm,
    })
}

fn planted(dir: &Path, text: &str, serial: &str, owner: u32) -> Value {
    let inputs = inputs(dir);
    let line = identity(&inputs.base(), serial, &format!("nvme{owner}n1"));
    state::publish(dir, IDENTITY, line.as_bytes()).unwrap();
    state::publish(dir, CELL_SAMPLES, text.as_bytes()).unwrap();
    let cpus = CpuSet::from_cpus(&[owner as usize, owner as usize + 1]).unwrap();
    let provenance = super::record::Provenance {
        samples_sha256: Some(sha256_of(text.as_bytes())),
        cpus: cpus_of(Ok(cpus), Ok(owner)).unwrap(),
        generator: share(1000),
        ..provenance()
    };
    let ran = Ran {
        samples: Samples::bounded(0),
        opens: Vec::new(),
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

fn merging_through(
    run: &Path,
    units: &[&Path],
    bound: Option<&str>,
    publish: &mut Publish<'_>,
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
    let exit = command(
        &|name| variables.get(name).cloned().map(Into::into),
        &mut out,
        publish,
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
    records: [Value; 2],
}

impl Pair {
    fn golden() -> Self {
        let units = [Scratch::new(), Scratch::new()];
        let records = [
            planted(units[0].path(), SAMPLES, "vol0a", 0),
            planted(units[1].path(), SAMPLES, "vol0b", 2),
        ];
        Self {
            run: Scratch::new(),
            units,
            records,
        }
    }

    fn merged(&self, bound: Option<&str>) -> (i32, Value) {
        let units = [self.units[0].path(), self.units[1].path()];
        merging(self.run.path(), &units, bound)
    }

    fn unit(&mut self, at: usize) -> (&Path, &mut Value) {
        (self.units[at].path(), &mut self.records[at])
    }
}

fn read(dir: &Path, name: &str) -> Option<String> {
    state::read_bounded(dir, name, 1 << 20)
        .unwrap()
        .map(|bytes| String::from_utf8(bytes).unwrap())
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
    for (k, phase) in WORDS.iter().enumerate() {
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
    state::publish(pair.run.path(), CELL_SAMPLES, b"stale\n").unwrap();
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
        ("cell-record is of another form", |pair| {
            set(pair, 0, "form", 2.into())
        }),
        (
            "cell-record is not of the form the measure command writes",
            |pair| {
                let line = format!("{} \n", pair.records[0]);
                state::publish(pair.units[0].path(), RECORD, line.as_bytes()).unwrap();
            },
        ),
        (
            "cell-record is not of the form the measure command writes",
            |pair| {
                let line = format!("{}\n", pair.records[0]).replacen("{", "{\"exit\":0,", 1);
                state::publish(pair.units[0].path(), RECORD, line.as_bytes()).unwrap();
            },
        ),
        ("cell-identity is of another run or cycle", |pair| {
            let mut inputs = inputs(pair.units[1].path()).base();
            inputs.cycle = 1;
            let line = identity(&inputs, "vol0b", "nvme2n1");
            state::publish(pair.units[1].path(), IDENTITY, line.as_bytes()).unwrap();
        }),
        (
            "is not the file its record's samples_sha256 names",
            |pair| {
                let text = SAMPLES.replacen("5000890", "5000891", 1);
                state::publish(pair.units[1].path(), CELL_SAMPLES, text.as_bytes()).unwrap();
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
            set(pair, 1, "shape", json!({"sha256": "0"}))
        }),
        ("differs from unit 1 in tools_sha256", |pair| {
            set(pair, 1, "tools_sha256", Value::Null)
        }),
        ("units 1 and 2 hold one device", |pair| {
            let inputs = inputs(pair.units[1].path()).base();
            let line = identity(&inputs, "vol0a", "nvme2n1");
            state::publish(pair.units[1].path(), IDENTITY, line.as_bytes()).unwrap();
        }),
        ("units 1 and 2 hold one device", |pair| {
            let inputs = inputs(pair.units[1].path()).base();
            let line = identity(&inputs, "vol0b", "nvme0n1");
            state::publish(pair.units[1].path(), IDENTITY, line.as_bytes()).unwrap();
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
            set(pair, 0, "hugepages", json!({"share": 4}))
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
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.sized(vec![200, 200]);
    samples.header(&header, "made-run-1").unwrap();
    samples.begin("saturation", 10, None).unwrap();
    for key in 0..2 {
        let row = super::timed::Sample {
            intended_us: 10,
            start_us: 10,
            end_us: 10,
            op: super::ops::Op::Get,
            key,
            bytes: 100,
            outcome: super::ops::Outcome::Hit,
        };
        samples.take(row).unwrap();
    }
    samples.end(11).unwrap();
    let mut readings = [Some(0), Some(200)].into_iter();
    let figures = generator(&samples, 16_384, 6, &mut || readings.next().flatten());
    let member = |name: &str| figures[name].as_u64().unwrap();
    let by_body = member("hit_bytes") * member("pattern_us") * 1_000_000 / 67_108_864;
    let stated = (member("hit_bytes"), member("compared_bytes"), by_body);
    assert_eq!(stated, (200, 400, 596));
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
        let exit = command(
            &|name| variables.get(name).cloned().map(Into::into),
            &mut out,
            &mut state::publish,
        );
        (exit, out.is_empty())
    };
    for unit in units {
        variables.insert("KESTRIKE_CELL_UNITS", unit.clone());
        assert_eq!(exit(&variables), (2, true), "{unit}");
    }
    variables.insert("KESTRIKE_CELL_UNITS", format!("{one}:{two}"));
    for bound in ["0", "1000001", "x", ""] {
        variables.insert("KESTRIKE_CELL_GENERATOR_PPM", bound.to_owned());
        assert_eq!(exit(&variables), (2, true), "{bound}");
    }
    variables.remove("KESTRIKE_CELL_GENERATOR_PPM");
    for state in [
        "relative".to_owned(),
        one.to_owned(),
        format!("{one}/../run"),
    ] {
        variables.insert("KESTRIKE_CELL_STATE", state.clone());
        assert_eq!(exit(&variables), (2, true), "{state}");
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
    let (_, units) = read_units(&given, whole).unwrap();
    assert_eq!(merged(&units, whole).unwrap(), MERGED);
    let past = format!("the merged file would pass {} bytes", whole - 1);
    assert_eq!(merged(&units, whole - 1), Err(past));
    let early = read_units(&given, 2 * SAMPLES.len() as u64 / 3).err();
    assert!(early.is_some_and(|why| why.starts_with("the merged file would pass")));
    assert_eq!(FILE_LIMIT, 8 * 1024 * 1024 * 1024);
}

fn unit_run(
    dir: &Path,
    serial: &str,
    mask: &[usize],
    clock: &AtomicU64,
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
        ..base
    };
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.serial = serial.to_owned();
    let mut tick = || Some(clock.fetch_add(250, Ordering::SeqCst) + 250);
    let mut step = step;
    let ran = gated(&mut rig, dir, &plan, &tape, &mut tick, step.as_mut());
    let buffer = plan.shape.values().buffer_bytes;
    let generated = generator(&ran.samples, buffer, tape.header().seed, &mut tick);
    drop(step);
    let inputs = inputs(dir);
    let namespace = format!("nvme{}n1", pair.owner());
    let line = identity(&inputs.base(), serial, &namespace);
    state::publish(dir, IDENTITY, line.as_bytes()).unwrap();
    let (lock, digest) = published(dir, ran.samples.text(), None);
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
            let clock = &clock;
            let serial = format!("vol0unit{k}");
            units.push(scope.spawn(move || unit_run(dir, &serial, mask, clock, Some(step))));
        }
        for word in WORDS {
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
    let permitted: Vec<usize> = CpuSet::current().unwrap().cpus().collect();
    let count = permitted.len();
    assert!(
        count >= 4,
        "two units of two CPUs each need four permitted CPUs, and the thread may use {count}"
    );
    permitted
}

fn unit_parts(dir: &Path) -> Vec<Part> {
    parts(&read(dir, CELL_SAMPLES).unwrap(), &header()).unwrap()
}

#[test]
fn two_gated_units_over_the_simulated_rig_merge_into_one_run_of_their_sums() {
    let permitted = four_cpus();
    let (run, units) = (Scratch::new(), [Scratch::new(), Scratch::new()]);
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
    }
    assert_ne!(records[0]["cpus"]["owner"], records[1]["cpus"]["owner"]);
    assert_ne!(dirs[0], dirs[1]);
    let each = dirs.map(unit_parts);
    for (k, pair) in WORDS.windows(2).enumerate() {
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
    for (k, phase) in WORDS.iter().enumerate() {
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
}

#[test]
fn a_unit_whose_go_closes_at_saturation_is_cut_with_step_and_the_merge_writes_no_samples_file() {
    let permitted = four_cpus();
    let (run, units) = (Scratch::new(), [Scratch::new(), Scratch::new()]);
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
fn two_ungated_units_run_one_behind_the_other_are_refused_as_not_in_step() {
    let permitted = four_cpus();
    let (run, units) = (Scratch::new(), [Scratch::new(), Scratch::new()]);
    let dirs = [units[0].path(), units[1].path()];
    let clock = AtomicU64::new(5_000_000);
    for (k, mask) in [&permitted[..2], &permitted[2..4]].into_iter().enumerate() {
        let (dir, clock) = (dirs[k], &clock);
        let serial = format!("vol0unit{k}");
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
fn a_run_directory_that_holds_an_identity_is_a_usage_refusal_and_keeps_its_files() {
    let pair = Pair::golden();
    let third = Scratch::new();
    let record = planted(third.path(), SAMPLES, "vol0c", 4);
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
        state::publish(run, RECORD, b"earlier\n").unwrap();
        std::fs::create_dir(run.join(&entry)).unwrap();
        let (exit, printed) = pair.merged(None);
        assert_eq!((exit, printed), (2, Value::Null), "{entry}");
        assert_eq!(read(run, RECORD).as_deref(), Some("earlier\n"), "{entry}");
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
    state::publish(dir, IDENTITY, format!("{identity}\n").as_bytes()).unwrap();
    let refusal = refused(&pair, None);
    let named = "cell-identity is not of the form the measure command writes";
    assert!(
        refusal.starts_with("unit 2 ") && refusal.contains(named),
        "{refusal}"
    );
}

#[test]
fn units_compare_by_the_six_members_of_their_shape_and_each_keeps_its_file_s_digest() {
    let shape = |digest: &str, read_ahead: u64| {
        json!({
            "read_ops": 2,
            "read_commands": 4,
            "read_ahead": read_ahead,
            "buffer_bytes": 16_384,
            "table_depth": 8,
            "metadata_commands": 1,
            "sha256": digest.repeat(64),
        })
    };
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
    let entry = "fn merge() {\n    if let Err(why) = super::tools::limits_as_errors() {\n        \
                 std::process::exit(usage(&why));\n    }\n    std::process::exit(command(";
    assert_eq!(include_str!("merge.rs").matches(entry).count(), 1);
}

#[test]
fn a_unit_s_directory_given_through_a_link_is_refused_by_its_unit() {
    let (pair, side) = (Pair::golden(), Scratch::new());
    let link = side.path().join("unit");
    std::os::unix::fs::symlink(pair.units[1].path(), &link).unwrap();
    let (exit, record) = merging(pair.run.path(), &[pair.units[0].path(), &link], None);
    let refusal = record["refusal"].as_str().unwrap();
    let named = refusal.starts_with("unit 2 ") && refusal.contains("a directory of mode 0700");
    assert!(exit == 1 && named, "{record}");
    assert_eq!(read(pair.run.path(), CELL_SAMPLES), None);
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
    assert_eq!(prepared(&given, user, &super::merge::identity), Ok(()));
    let paths = [&given.state, &given.units[0]].map(|dir| std::fs::canonicalize(dir).unwrap());
    assert_ne!(paths[0], paths[1]);
    let aliased = prepared(&given, user, &|_| Ok((7, 9)));
    let refused = "KESTRIKE_CELL_STATE: the directory of a unit".to_owned();
    assert_eq!(aliased, Err(refused));
}

#[test]
fn a_record_whose_publication_fails_reads_exit_1_or_stands_no_longer() {
    for again in [true, false] {
        let pair = Pair::golden();
        let (run, units) = (
            pair.run.path(),
            [pair.units[0].path(), pair.units[1].path()],
        );
        let mut records = 0;
        let mut failing = |dir: &Path, name: &str, bytes: &[u8]| {
            if name != RECORD {
                return state::publish(dir, name, bytes);
            }
            records += 1;
            match (records, again) {
                (1, _) => state::publish(dir, name, bytes)
                    .and_then(|()| Err(std::io::Error::other("behind the rename"))),
                (_, true) => state::publish(dir, name, bytes),
                (_, false) => Err(std::io::Error::other("again")),
            }
        };
        let (exit, printed) = merging_through(run, &units, None, &mut failing);
        assert_eq!((exit, records), (1, 2), "{printed}");
        assert_eq!(printed["exit"], 1);
        assert!(printed["samples_sha256"].is_null());
        let refusal = printed["refusal"].as_str().unwrap();
        assert!(refusal.starts_with("cell-record: "), "{refusal}");
        assert_eq!(read(run, CELL_SAMPLES), None);
        let stored = read(run, RECORD).map(|line| serde_json::from_str::<Value>(&line).unwrap());
        assert_eq!(stored, again.then_some(printed));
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
    let read = read_units(&given, FILE_LIMIT).map(|(_, units)| units.len());
    assert_eq!(read, Err("KESTRIKE_CELL_UNITS names no unit".to_owned()));
}
