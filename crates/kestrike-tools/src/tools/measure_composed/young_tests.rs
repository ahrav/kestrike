use std::path::Path;

use super::member::split;
use super::tape::{Refusal, write};
use crate::measure::sha256;
use crate::measure::tape::{self, draw};
use crate::measure::workload::Workload;

const FIXTURE: &str = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures/workload.json";
const TARGETS: &str = "verification/measurement/targets";
const SEED: u64 = 34;
const POPULATION: u64 = 8;

fn read(path: &str) -> Vec<u8> {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read(top.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn fixture(young: Option<&str>) -> String {
    let text = String::from_utf8(read(FIXTURE)).unwrap();
    let rate = "\"requests_per_second\": 6";
    let last = "\"attach_budget_bytes\": 268435456";
    assert_eq!(
        (text.matches(rate).count(), text.matches(last).count()),
        (1, 1)
    );
    let text = text.replace(rate, "\"requests_per_second\": 200");
    match young {
        Some(young) => text.replace(last, &format!("{last},\n    \"young_keys\": {young}")),
        None => text,
    }
}

fn written(workload: &str) -> String {
    let mut tape = Vec::new();
    write(workload.as_bytes(), SEED, &mut tape).unwrap_or_else(|refused| panic!("{refused:?}"));
    String::from_utf8(tape).unwrap()
}

fn sections(tape: &str) -> [Vec<Vec<&str>>; 3] {
    let mut sections = [Vec::new(), Vec::new(), Vec::new()];
    let mut at = None;
    for line in tape.lines().skip(1) {
        if line.starts_with("{\"section\":") {
            at = Some(at.map_or(0, |at: usize| at + 1));
            continue;
        }
        let row = line.strip_prefix('[').and_then(|row| row.strip_suffix(']'));
        let row = row.unwrap_or_else(|| panic!("a row: {line}"));
        sections[at.expect("a section ahead of the rows")].push(row.split(',').collect());
    }
    sections
}

#[test]
fn a_file_that_states_young_keys_asks_the_load_s_last_keys_in_each_open_row_of_a_loaded_key_and_in_the_saturation()
 {
    let plain = written(&fixture(None));
    let [load, open, saturation] = sections(&plain);
    assert_eq!((load.len(), open.len(), saturation.len()), (8, 600, 8));
    let class = |key: u64| load[key as usize][3];
    for young in [1, 3, 8] {
        let tape = written(&fixture(Some(&young.to_string())));
        let [young_load, young_open, young_saturation] = sections(&tape);
        assert_eq!(young_load, load, "{young}");
        assert_eq!(young_open.len(), open.len());
        let mut moved = 0;
        for (i, (was, is)) in open.iter().zip(&young_open).enumerate() {
            if was[2].parse::<u64>().unwrap() >= POPULATION {
                assert_eq!(is, was, "a get of a new key, row {i}");
                continue;
            }
            let key = POPULATION - young + draw(SEED, 2, i as u64) % young;
            let asked = [was[0], was[1], &key.to_string(), class(key), was[4]];
            assert_eq!(is[..], asked[..], "row {i} at {young} young keys");
            moved += usize::from(is != was);
        }
        assert_eq!(young_saturation.len(), saturation.len());
        for (i, (was, is)) in saturation.iter().zip(&young_saturation).enumerate() {
            let key = POPULATION - young + draw(SEED, 3, i as u64) % young;
            let asked = ["null", "\"get\"", &key.to_string(), class(key), "1"];
            assert_eq!(
                is[..],
                asked[..],
                "saturation row {i} at {young} young keys"
            );
            moved += usize::from(is != was);
        }
        match young == POPULATION {
            true => assert_eq!(moved, 0, "the whole population is the plain draw"),
            false => assert!(moved > 300, "{moved} rows ask another key"),
        }
    }
    let body = |tape: &str| tape.split_once('\n').map(|(_, body)| body.to_owned());
    assert_eq!(body(&written(&fixture(Some("8")))), body(&plain));
}

#[test]
fn young_keys_is_a_count_from_one_to_the_population_and_each_other_value_is_refused_by_name() {
    let refused = |young: &str| {
        let mut tape = Vec::new();
        let refused = write(fixture(Some(young)).as_bytes(), SEED, &mut tape).unwrap_err();
        assert!(tape.is_empty(), "{young}");
        match refused {
            Refusal::File(why) => why,
            other => panic!("{young}: {other:?}"),
        }
    };
    let range = "composition.young_keys: is not an integer from 1 to 4294967296";
    for young in ["0", "4294967297", "0.5", "\"3\"", "null", "[3]"] {
        assert_eq!(refused(young), range, "{young}");
    }
    assert_eq!(
        refused("9"),
        "composition.young_keys: 9 keys are more than the 8 of sizes.population_objects"
    );
    for young in [1u64, 8] {
        let tape = written(&fixture(Some(&young.to_string())));
        let [_, open, saturation] = sections(&tape);
        let keys = open
            .iter()
            .chain(&saturation)
            .map(|row| row[2].parse::<u64>().unwrap());
        let loaded: Vec<u64> = keys.filter(|&key| key < POPULATION).collect();
        assert!(loaded.len() > 300, "{young}");
        assert!(
            loaded.iter().all(|&key| key >= POPULATION - young),
            "{young}"
        );
    }
    let split = split(fixture(Some("3")).as_bytes()).unwrap();
    assert_eq!(split.young_keys, Some(3));
    assert!(!split.plain.contains("young_keys"));
    assert_eq!(
        super::member::split(fixture(None).as_bytes())
            .unwrap()
            .young_keys,
        None
    );
}

#[test]
fn the_tape_of_each_committed_workload_file_keeps_its_rows() {
    let rows = |tape: &[u8]| {
        let header = tape
            .iter()
            .position(|byte| *byte == b'\n')
            .expect("a header");
        sha256::hex(&tape[header + 1..])
    };
    let plain = [
        (
            "ebs",
            "8a8db3ae6aa0bf6566a9f64e885a6936dde4609db0ce923e5da41d12d796ec26",
        ),
        (
            "hdd",
            "b1eb0a24673b91e4f502d2033f12b2d9f113203b8b1e1ab0c7c1402be3b11d67",
        ),
        (
            "io2",
            "e2e062e3320ef3ae5f11402a6521e8e7d96d7ce35db070660db7e0987f9a8a3d",
        ),
        (
            "io2-served",
            "3beb4a19cd9eb28fa111e96f20209397463ae10217ac1d5b8f017c5b2a763eac",
        ),
        (
            "nvme",
            "8a8db3ae6aa0bf6566a9f64e885a6936dde4609db0ce923e5da41d12d796ec26",
        ),
    ];
    for (kind, digest) in plain {
        let path = format!("{TARGETS}/workload-{kind}.json");
        let workload = Workload::read(&read(&path)).unwrap_or_else(|why| panic!("{path}: {why}"));
        let mut written = Vec::new();
        tape::write(&workload, 1, &mut written).unwrap_or_else(|why| panic!("{path}: {why:?}"));
        assert_eq!(rows(&written), digest, "{path}, seed 1");
    }
    let path = format!("{TARGETS}/workload-ebs-full.json");
    let mut written = Vec::new();
    write(&read(&path), 1, &mut written).unwrap_or_else(|why| panic!("{path}: {why:?}"));
    assert_eq!(
        rows(&written),
        "08415a0d9e9fd80598833b6d06b21d27c1249f6d75512711cce64fdbf282c5e3",
        "{path}, seed 1"
    );
}

#[test]
fn judge_and_record_refuse_a_workload_that_states_young_keys_and_name_the_measure_that_runs_it() {
    let workload = fixture(Some("3"));
    let refused = "the workload: composition.young_keys: 3: judge and record hold a run's rows to the tape whose gets ask the whole population; the cell's composed measure under KESTRIKE_CELL_ENDS=saturation reads a run of this file, and its cell-record states the count";
    let judged = super::judged(workload.as_bytes(), &mut [], &[], None).map(drop);
    assert_eq!(judged, Err(refused.to_owned()));
    let recorded = super::command::recorded(workload.as_bytes(), &mut [], &[], &[]).map(drop);
    assert_eq!(recorded, Err(refused.to_owned()));
    let plain = fixture(None);
    let other = super::judged(plain.as_bytes(), &mut [], &[], None).map(drop);
    let other = other.unwrap_err();
    assert!(other.starts_with("the composed file: "), "{other}");
}
