//! The `measure-tape tape` command must reproduce `tape.jsonl` byte for byte for `workload.json` at
//! seed 16.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::workload::Workload;
use sha2::{Digest, Sha256};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const SEED: &str = "16";

fn package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn golden(name: &str) -> PathBuf {
    package().join("tests/measure").join(name)
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn tool(args: &[&str]) -> Output {
    let top = package().join("../..");
    Command::new(BINARY)
        .arg(top)
        .arg("measure-tape")
        .args(args)
        .output()
        .expect("the binary starts")
}

fn tape_of(workload: &Path, seed: &str) -> Output {
    let workload = workload.to_str().expect("the path is UTF-8");
    tool(&["tape", "--workload", workload, "--seed", seed])
}

/// A second copy of the SplitMix64 draw, so the golden tape is checked against code apart from the
/// module that wrote it.
fn draw(seed: u64, c: u64, i: u64) -> u64 {
    let mut z = seed
        .wrapping_add(c << 40)
        .wrapping_add(i)
        .wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn integer(value: &Value) -> u64 {
    match value {
        Value::Integer(value) => *value,
        other => panic!("{other:?} is no integer"),
    }
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    let Value::Object(members) = value else {
        panic!("{value:?} is no object");
    };
    let found = members.iter().find(|(name, _)| name == key);
    &found.unwrap_or_else(|| panic!("{value:?} has no {key}")).1
}

#[test]
fn two_runs_on_the_made_workload_print_the_golden_tape_byte_for_byte() {
    let first = tape_of(&golden("workload.json"), SEED);
    let second = tape_of(&golden("workload.json"), SEED);
    for run in [&first, &second] {
        assert_eq!(
            run.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(run.stderr.is_empty());
    }
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(first.stdout, read(&golden("tape.jsonl")));
}

#[test]
fn the_golden_tape_follows_the_schedule_and_misses_exactly_where_the_draw_says() {
    let workload = Workload::read(&read(&golden("workload.json"))).expect("the made file reads");
    let tape = String::from_utf8(read(&golden("tape.jsonl"))).expect("UTF-8");
    let lines: Vec<Value> = tape
        .lines()
        .map(|line| parse(line.as_bytes()).expect("each line is JSON"))
        .collect();
    let digest = hex(&Sha256::digest(read(&golden("workload.json"))));
    assert_eq!(member(&lines[0], "workload_sha256"), &Value::Text(digest));
    assert_eq!(integer(member(&lines[0], "seed")), 16);
    let (population, rate) = (
        workload.population_objects(),
        workload.requests_per_second(),
    );
    let rows = rate * workload.steady_s().max(workload.restart_span_s());
    assert!(workload.restart_span_s() > workload.steady_s());
    let open_at = 2 + population as usize;
    assert_eq!(
        member(&lines[open_at], "section"),
        &Value::Text("open".into())
    );
    assert_eq!(integer(member(&lines[open_at], "rows")), rows);
    assert_eq!(integer(member(&lines[open_at], "rate")), rate);
    let open = &lines[open_at + 1..open_at + 1 + rows as usize];
    let share = workload.miss_share();
    assert_eq!((share.numerator(), share.denominator()), (25, 100));
    let mut miss_keys = Vec::new();
    let mut expected_misses = 0;
    for (i, row) in open.iter().enumerate() {
        let Value::Array(row) = row else {
            panic!("open row {i} is no array");
        };
        let i = i as u64;
        assert_eq!(integer(&row[0]), i * 1_000_000 / rate, "open row {i}");
        let key = integer(&row[2]);
        if draw(16, 1, i) % 100 < 25 {
            expected_misses += 1;
            miss_keys.push(key);
        } else {
            assert!(key < population, "open row {i} hits a loaded key");
        }
    }
    let offset = |row: &Value| match row {
        Value::Array(row) => integer(&row[0]),
        other => panic!("{other:?} is no row"),
    };
    let last = rows as usize - 1;
    assert_eq!(
        [0, 1, last].map(|i| offset(&open[i])),
        [0, 333_333, 2_666_666]
    );
    assert!(
        expected_misses >= 2,
        "the golden seed draws two misses or more"
    );
    let fresh: Vec<u64> = (population..population + expected_misses).collect();
    assert_eq!(
        miss_keys, fresh,
        "each miss takes the next key at or above the population"
    );
    let saturation_at = open_at + 1 + rows as usize;
    assert_eq!(
        member(&lines[saturation_at], "section"),
        &Value::Text("saturation".into())
    );
    assert_eq!(lines.len(), saturation_at + 1 + population as usize);
    for line in &lines[1..] {
        if let Value::Array(row) = line {
            assert_eq!(integer(&row[3]), 1, "no row takes the class of weight 0");
        }
    }
}

#[test]
fn a_refused_workload_or_a_seed_outside_its_seeds_exits_1_with_no_output() {
    let workload = golden("workload.json");
    let cases = [
        tape_of(&workload, "7"),
        tape_of(&workload, "99999999999999999999"),
        tape_of(&golden("tape.jsonl"), SEED),
        tape_of(&golden("absent.json"), SEED),
        tape_of(Path::new("/dev/null"), SEED),
        tape_of(Path::new("/dev/zero"), SEED),
    ];
    for (at, run) in cases.iter().enumerate() {
        assert_eq!(run.status.code(), Some(1), "case {at}");
        assert!(run.stdout.is_empty(), "case {at} prints no tape");
        assert!(!run.stderr.is_empty(), "case {at} says why");
    }
}

#[test]
fn a_usage_fault_exits_2_with_no_output() {
    let workload = golden("workload.json");
    let workload = workload.to_str().expect("UTF-8");
    let cases: [&[&str]; 12] = [
        &[],
        &["fio-job", "--workload", workload, "--seed", SEED],
        &["tape", "--workload", workload],
        &["tape", "--seed", SEED],
        &[
            "tape",
            "--workload",
            workload,
            "--workload",
            workload,
            "--seed",
            SEED,
        ],
        &[
            "tape",
            "--workload",
            workload,
            "--seed",
            SEED,
            "--seed",
            SEED,
        ],
        &[
            "tape",
            "--workload",
            workload,
            "--seed",
            SEED,
            "--rate",
            "3",
        ],
        &["tape", "--workload", workload, "--seed"],
        &["tape", "--workload", workload, "--seed", "x"],
        &["tape", "--workload", workload, "--seed", "-1"],
        &["tape", "--workload", workload, "--seed", ""],
        &["tape", &format!("--workload={workload}"), "--seed", SEED],
    ];
    for args in cases {
        let run = tool(args);
        assert_eq!(run.status.code(), Some(2), "{args:?}");
        assert!(run.stdout.is_empty(), "{args:?} prints no tape");
        let text = String::from_utf8_lossy(&run.stderr);
        assert!(
            text.contains("usage: measure-tape tape"),
            "{args:?}: {text}"
        );
    }
}

fn sealed() -> Vec<String> {
    let mut paths: Vec<String> = fs::read_dir(package().join("src/measure"))
        .expect("src/measure lists")
        .map(|entry| entry.expect("src/measure lists").file_name())
        .map(|name| name.into_string().expect("UTF-8 names"))
        .filter(|name| name.ends_with(".rs") && !name.ends_with("_tests.rs"))
        .map(|name| format!("crates/kestrike-tools/src/measure/{name}"))
        .collect();
    paths.push("crates/kestrike-tools/src/tools/measure_tape.rs".to_owned());
    paths.sort();
    paths
}

fn scan(text: &str) -> Result<(), String> {
    for (at, line) in text.lines().enumerate() {
        let number = at + 1;
        for (offset, _) in line.match_indices("crate::") {
            let rest = &line[offset + "crate::".len()..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if name != "measure" {
                return Err(format!("line {number} names crate::{name}"));
            }
        }
        let code = line.trim_start();
        let path = ["use ", "pub use ", "pub(crate) use ", "pub(super) use "]
            .iter()
            .find_map(|prefix| code.strip_prefix(prefix));
        if let Some(path) = path {
            let first: String = path
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !["std", "core", "alloc", "crate", "self", "super"].contains(&first.as_str()) {
                return Err(format!("line {number} uses an outside crate: {code}"));
            }
        }
        let os = ["target_os", "target_family", "unix", "windows"];
        if code.starts_with("extern crate")
            || (code.contains("cfg") && os.iter().any(|w| code.contains(w)))
        {
            return Err(format!("line {number}: {code}"));
        }
    }
    Ok(())
}

#[test]
fn the_sealed_files_name_nothing_outside_the_module_and_std() {
    let top = package().join("../..");
    for path in sealed() {
        let text = String::from_utf8(read(&top.join(&path))).expect("UTF-8");
        assert_eq!(scan(&text), Ok(()), "{path}");
        let planted = format!("use crate::json;\n{text}");
        assert_eq!(
            scan(&planted),
            Err("line 1 names crate::json".to_owned()),
            "{path}"
        );
    }
    for planted in [
        "    use regex::Regex;",
        "pub use sha2::Sha256;",
        "#[cfg(target_os = \"linux\")]",
        "extern crate libc;",
        "let x = crate::args::Reader::new();",
    ] {
        assert!(scan(planted).is_err(), "{planted}");
    }
    assert_eq!(
        scan("use super::reader;\nuse std::io;\nuse crate::measure::tape;"),
        Ok(())
    );
}

#[test]
fn the_made_workload_lists_every_sealed_file_by_path() {
    let workload = Workload::read(&read(&golden("workload.json"))).expect("the made file reads");
    let mut paths: Vec<String> = workload
        .inputs()
        .iter()
        .map(|input| input.path().to_owned())
        .collect();
    paths.sort();
    assert_eq!(paths, sealed());
}

#[test]
fn the_golden_samples_file_names_the_made_workload_and_holds_the_five_phases_in_order() {
    let bytes = read(&golden("samples.jsonl"));
    assert!(bytes.ends_with(b"\n"));
    let text = String::from_utf8(bytes).expect("UTF-8");
    let lines: Vec<Value> = text
        .lines()
        .map(|line| parse(line.as_bytes()).expect("each line is JSON"))
        .collect();
    let digest = hex(&Sha256::digest(read(&golden("workload.json"))));
    let header = &lines[0];
    assert_eq!(member(header, "form"), &Value::Integer(1));
    assert_eq!(member(header, "kind"), &Value::Text("made".into()));
    assert_eq!(member(header, "seed"), &Value::Integer(16));
    assert_eq!(member(header, "workload_sha256"), &Value::Text(digest));
    assert!(matches!(member(header, "run"), Value::Text(_)));
    let mut phases = Vec::new();
    for line in &lines[1..] {
        match line {
            Value::Object(_) => {
                let Value::Text(name) = member(line, "phase") else {
                    panic!("{line:?} names no phase");
                };
                phases.push(name.clone());
            }
            Value::Array(row) => assert_eq!(row.len(), 7),
            other => panic!("{other:?}"),
        }
    }
    let expected: Vec<String> = ["load", "steady", "saturation", "restart", "refill"]
        .iter()
        .flat_map(|name| [name.to_string(), name.to_string()])
        .collect();
    assert_eq!(
        phases, expected,
        "each phase opens and closes once, in order"
    );
}
