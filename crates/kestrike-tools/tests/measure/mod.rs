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
            assert_eq!(key, draw(16, 2, i) % population, "open row {i}");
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
    for (i, row) in lines[saturation_at + 1..].iter().enumerate() {
        let Value::Array(row) = row else {
            panic!("saturation row {i} is no array");
        };
        assert_eq!(integer(&row[2]), draw(16, 3, i as u64) % population);
    }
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
        (
            tape_of(&workload, "7"),
            "none of the workload file's seeds".to_owned(),
        ),
        (
            tape_of(&workload, "99999999999999999999"),
            "none of the workload file's seeds".to_owned(),
        ),
        (
            tape_of(&golden("tape.jsonl"), SEED),
            "bytes behind the value".to_owned(),
        ),
        (
            tape_of(&golden("absent.json"), SEED),
            "absent.json".to_owned(),
        ),
        (
            tape_of(Path::new("/dev/null"), SEED),
            "the input ends inside a value".to_owned(),
        ),
        (
            tape_of(Path::new("/dev/zero"), SEED),
            "longer than 1048576 bytes".to_owned(),
        ),
    ];
    for (at, (run, reason)) in cases.iter().enumerate() {
        assert_eq!(run.status.code(), Some(1), "case {at}");
        assert!(run.stdout.is_empty(), "case {at} prints no tape");
        let text = String::from_utf8_lossy(&run.stderr);
        assert!(text.contains(reason.as_str()), "case {at}: {text}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_read_limit_admits_a_file_at_one_mebibyte_and_refuses_one_byte_more() {
    let parent = std::env::temp_dir()
        .canonicalize()
        .expect("the temporary directory resolves");
    let scratch = kestrike_tools::temp_dir::make_temp_dir("kestrike-tools-measure-", &parent)
        .expect("the scratch directory is made");
    let made = read(&golden("workload.json"));
    let mut runs = Vec::new();
    for (name, length, status) in [("edge.json", 1 << 20, 0), ("past.json", (1 << 20) + 1, 1)] {
        let path = scratch.join(name);
        let mut bytes = made.clone();
        bytes.resize(length, b' ');
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
            .expect("the padded file is written");
        let run = tape_of(&path, SEED);
        fs::remove_file(&path).expect("the padded file is removed");
        runs.push((name, status, run));
    }
    fs::remove_dir(&scratch).expect("the scratch directory is removed");
    for (name, status, run) in runs {
        assert_eq!(run.status.code(), Some(status), "{name}");
        let text = String::from_utf8_lossy(&run.stderr);
        let refused = text.contains("longer than 1048576 bytes");
        assert_eq!(refused, status == 1, "{name}: {text}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_failed_write_to_standard_output_exits_3() {
    let top = package().join("../..");
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    let workload = golden("workload.json");
    let run = Command::new(BINARY)
        .arg(top)
        .arg("measure-tape")
        .args([
            "tape",
            "--workload",
            workload.to_str().expect("UTF-8"),
            "--seed",
            SEED,
        ])
        .stdout(full)
        .output()
        .expect("the binary starts");
    assert_eq!(run.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&run.stderr).contains("not written whole"));
}

#[test]
fn a_usage_fault_exits_2_with_no_output() {
    let workload = golden("workload.json");
    let workload = workload.to_str().expect("UTF-8");
    let cases: [&[&str]; 13] = [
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
        &["tape", "--seed", SEED, "--workload", "--seed"],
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
    let run = tool(&["tape", "--seed", SEED, "--workload", "--seed"]);
    let text = String::from_utf8_lossy(&run.stderr);
    assert!(text.contains("\"--workload\" takes a value"), "{text}");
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

fn dependencies() -> Vec<String> {
    let manifest = String::from_utf8(read(&package().join("Cargo.toml"))).expect("UTF-8");
    let mut names = vec!["kestrike_tools".to_owned()];
    let mut listing = false;
    for line in manifest.lines() {
        if line.starts_with('[') {
            listing = line == "[dependencies]" || line == "[dev-dependencies]";
        } else if let Some((name, _)) = line.split_once(" = ").filter(|_| listing) {
            names.push(name.trim().replace('-', "_"));
        }
    }
    names
}

fn identifier(text: &str) -> String {
    text.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

fn scan(text: &str, file: &str, modules: &[String], outside: &[String]) -> Result<(), String> {
    let stem = file.strip_suffix(".rs").expect("a Rust file");
    let submodule = file != "mod.rs" && file != "measure_tape.rs";
    let mut words = vec![
        "extern crate",
        "super::super",
        "#[path",
        "include!",
        "include_str!",
        "include_bytes!",
    ];
    if !submodule {
        words.push("super::");
    }
    let own_tests = format!("#[path = \"{stem}_tests.rs\"]");
    for (at, line) in text.lines().enumerate() {
        let number = at + 1;
        for (offset, _) in line.match_indices("crate::") {
            let name = identifier(&line[offset + "crate::".len()..]);
            if name != "measure" {
                return Err(format!("line {number} names crate::{name}"));
            }
        }
        for (offset, _) in line.match_indices("::") {
            let before = &line[..offset];
            let start = before
                .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .map_or(0, |at| at + 1);
            let name = &before[start..];
            let first = !before[..start].ends_with("::");
            if name.is_empty() && !before.ends_with('>') {
                return Err(format!(
                    "line {number} names a path from the root of the crates"
                ));
            }
            if first && outside.iter().any(|crate_name| crate_name == name) {
                return Err(format!("line {number} names the crate {name}"));
            }
        }
        let code = line.trim_start();
        let targets = ["target_os", "target_family", "target_vendor", "target_env"];
        let os = ["unix", "windows"];
        let cfg = targets.iter().any(|word| code.contains(word))
            || (code.contains("cfg") && os.iter().any(|word| code.contains(word)));
        let visible = match code.strip_prefix("pub(") {
            Some(rest) => rest.split_once(") ").map_or(rest, |(_, item)| item),
            None => code.strip_prefix("pub ").unwrap_or(code),
        };
        let used = identifier(visible.strip_prefix("use ").unwrap_or(""));
        if outside.contains(&used) {
            return Err(format!("line {number} uses the crate {used}"));
        }
        let declared = visible.strip_prefix("mod ");
        let module = declared
            .and_then(|rest| rest.strip_suffix(';'))
            .is_some_and(|name| {
                !(file == "mod.rs" && modules.iter().any(|module| module == name)
                    || submodule && name == "tests")
            });
        let refused = words.iter().any(|word| code.contains(word)) && code != own_tests;
        if cfg || refused || module {
            return Err(format!("line {number}: {code}"));
        }
    }
    Ok(())
}

#[test]
fn the_sealed_files_name_nothing_outside_the_module_and_std() {
    let top = package().join("../..");
    let outside = dependencies();
    assert!(outside.iter().any(|name| name == "sha2"), "{outside:?}");
    let paths = sealed();
    let file = |path: &str| path.rsplit('/').next().expect("a file name").to_owned();
    let modules: Vec<String> = paths
        .iter()
        .filter(|path| path.contains("/src/measure/"))
        .map(|path| file(path).trim_end_matches(".rs").to_owned())
        .collect();
    let scanned = |text: &str, name: &str| scan(text, name, &modules, &outside);
    for path in &paths {
        let text = String::from_utf8(read(&top.join(path))).expect("UTF-8");
        assert_eq!(scanned(&text, &file(path)), Ok(()), "{path}");
        let planted = format!("use crate::json;\n{text}");
        let refusal = Err("line 1 names crate::json".to_owned());
        assert_eq!(scanned(&planted, &file(path)), refusal, "{path}");
    }
    for planted in [
        "    use regex::Regex;",
        "pub use sha2::Sha256;",
        "let d = sha2::Sha256::digest(bytes);",
        "use {regex::Regex};",
        "let x = ::std::io::stdout();",
        "use super::super::json;",
        "#[path = \"../json.rs\"]",
        "#[path = \"workload_tests.rs\"]",
        "include!(\"../json.rs\");",
        "#[cfg(target_os = \"linux\")]",
        "extern crate libc;",
        "let x = crate::args::Reader::new();",
        "mod json;",
        "pub(crate) mod helper;",
        "use regex as re;",
        "use sha2 as digest;",
        "    target_os = \"linux\",",
        "use libc;",
        "pub(crate) use sha2;",
        "include_str!(\"../../Cargo.toml\");",
    ] {
        assert!(scanned(planted, "tape.rs").is_err(), "{planted}");
    }
    for root in ["mod.rs", "measure_tape.rs"] {
        assert!(scanned("use super::args;", root).is_err(), "{root}");
        assert!(scanned("mod tests;", root).is_err(), "{root}");
    }
    assert!(scanned("pub mod json;", "mod.rs").is_err());
    assert_eq!(scanned("pub mod tape;", "mod.rs"), Ok(()));
    let clean = "use super::reader;\nuse std::io;\nuse crate::measure::tape;\nlet n = u64::MAX;\n";
    let tests = "#[path = \"tape_tests.rs\"]\nmod tests;";
    assert_eq!(scanned(&format!("{clean}{tests}"), "tape.rs"), Ok(()));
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
    let Value::Object(header) = &lines[0] else {
        panic!("the header is no object");
    };
    let keys: Vec<&str> = header.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["form", "kind", "seed", "workload_sha256", "run"]);
    assert_eq!(member(&lines[0], "form"), &Value::Integer(1));
    assert_eq!(member(&lines[0], "kind"), &Value::Text("made".into()));
    assert_eq!(member(&lines[0], "seed"), &Value::Integer(16));
    assert_eq!(member(&lines[0], "workload_sha256"), &Value::Text(digest));
    assert!(matches!(member(&lines[0], "run"), Value::Text(_)));
    let names = ["load", "steady", "saturation", "restart", "refill"];
    let mut phases: Vec<(String, Vec<Vec<Value>>)> = Vec::new();
    let mut open: Option<(String, u64)> = None;
    for (at, line) in lines.iter().enumerate().skip(1) {
        let number = at + 1;
        match (line, open.take()) {
            (Value::Object(members), None) => {
                let Value::Text(name) = member(line, "phase") else {
                    panic!("line {number} names no phase");
                };
                assert_eq!(
                    name,
                    names[phases.len()],
                    "line {number} opens the next phase"
                );
                let commanded = name == "restart" || name == "refill";
                assert_eq!(members.len(), 2 + usize::from(commanded), "line {number}");
                if commanded {
                    integer(member(line, "command_us"));
                }
                open = Some((name.clone(), integer(member(line, "begin_us"))));
                phases.push((name.clone(), Vec::new()));
            }
            (Value::Object(members), Some((name, begin))) => {
                assert_eq!(members.len(), 2, "line {number}");
                assert_eq!(member(line, "phase"), &Value::Text(name), "line {number}");
                let end = integer(member(line, "end_us"));
                assert!(begin <= end, "line {number}");
                let rows = &phases.last().expect("an open phase").1;
                assert!(
                    rows.iter().all(|row| integer(&row[2]) <= end),
                    "line {number}"
                );
            }
            (Value::Array(row), Some(phase)) => {
                assert_eq!(row.len(), 7, "line {number}");
                let [intended, start, end] = [0, 1, 2].map(|column| integer(&row[column]));
                assert!(intended <= start && start <= end, "line {number}");
                integer(&row[4]);
                integer(&row[5]);
                let words = [&row[3], &row[6]].map(|word| match word {
                    Value::Text(word) => word.clone(),
                    other => panic!("line {number}: {other:?} is no word"),
                });
                let outcomes: &[&str] = match words[0].as_str() {
                    "get" => &["hit", "miss", "refused", "error"],
                    "fill" => &["acked", "refused", "error"],
                    other => panic!("line {number}: {other} is no op"),
                };
                assert!(outcomes.contains(&words[1].as_str()), "line {number}");
                phases
                    .last_mut()
                    .expect("an open phase")
                    .1
                    .push(row.clone());
                open = Some(phase);
            }
            (other, _) => panic!("line {number}: {other:?} stands outside a phase"),
        }
    }
    assert!(open.is_none(), "the last phase is closed");
    let got: Vec<&str> = phases.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(got, names);
    let tape = String::from_utf8(read(&golden("tape.jsonl"))).expect("UTF-8");
    let section = |name: &str| -> Vec<u64> {
        let opener = format!("{{\"section\":\"{name}\"");
        let rows = tape
            .lines()
            .skip_while(|line| !line.starts_with(&opener))
            .skip(1);
        rows.take_while(|line| line.starts_with('['))
            .map(|line| match parse(line.as_bytes()).expect("JSON") {
                Value::Array(row) => integer(&row[2]),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    let gets = |phase: usize| -> Vec<u64> {
        let rows = phases[phase].1.iter();
        let gets = rows.filter(|row| row[3] == Value::Text("get".into()));
        gets.map(|row| integer(&row[4])).collect()
    };
    let open_keys = section("open");
    assert_eq!(
        gets(1),
        open_keys[..6],
        "steady replays the open rows of steady_s"
    );
    assert_eq!(
        gets(2),
        section("saturation"),
        "saturation replays its section once"
    );
    assert_eq!(
        gets(3),
        open_keys,
        "restart replays the open rows of restart_span_s"
    );
}
