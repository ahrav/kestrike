//! The `measure-tape tape` command must reproduce `tape.jsonl` byte for byte for `workload.json` at
//! seed 6.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::workload::Workload;
use kestrike_tools::python::hexdigest;
use kestrike_tools::rust_tokens::{self, Bracket, Kind};

mod judge;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const ROOTS: [&str; 2] = ["measure_judge.rs", "measure_tape.rs"];
const SEED: &str = "6";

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
    let splitmix = |state: u64| {
        let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    splitmix(splitmix(seed).wrapping_add(c << 40).wrapping_add(i))
}

/// A scratch directory made by exclusive create under the build tree's own temporary directory.
fn scratch() -> PathBuf {
    let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
    kestrike_tools::temp_dir::make_temp_dir("kestrike-tools-measure-", parent)
        .expect("the scratch directory is made")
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
    let made = read(&golden("workload.json"));
    let workload = Workload::read(&made).expect("the made file reads");
    let tape = String::from_utf8(read(&golden("tape.jsonl"))).expect("UTF-8");
    let lines: Vec<Value> = tape
        .lines()
        .map(|line| parse(line.as_bytes()).expect("each line is JSON"))
        .collect();
    let digest = hexdigest(&made);
    assert_eq!(member(&lines[0], "workload_sha256"), &Value::Text(digest));
    assert_eq!(integer(member(&lines[0], "seed")), 6);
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
        if draw(6, 1, i) % 100 < 25 {
            expected_misses += 1;
            miss_keys.push(key);
        } else {
            assert_eq!(key, draw(6, 2, i) % population, "open row {i}");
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
        assert_eq!(integer(&row[2]), draw(6, 3, i as u64) % population);
    }
    for line in &lines[1..] {
        if let Value::Array(row) = line {
            assert_eq!(row.len(), 5, "a row holds five columns: {row:?}");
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
            "the path names no regular file".to_owned(),
        ),
        (
            tape_of(Path::new("/dev/zero"), SEED),
            "the path names no regular file".to_owned(),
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
    let scratch = scratch();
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

fn tape_to(stdout: Stdio) -> Output {
    let workload = golden("workload.json");
    let workload = workload.to_str().expect("UTF-8");
    Command::new(BINARY)
        .arg(package().join("../.."))
        .arg("measure-tape")
        .args(["tape", "--workload", workload, "--seed", SEED])
        .stdout(stdout)
        .output()
        .expect("the binary starts")
}

#[test]
fn a_write_to_a_pipe_with_no_reader_exits_3() {
    let (reader, writer) = std::io::pipe().expect("the pipe is made");
    drop(reader);
    let run = tape_to(Stdio::from(writer));
    assert_eq!(run.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&run.stderr).contains("not written whole"));
}

#[test]
fn a_standard_output_open_for_reading_alone_exits_3_and_keeps_its_file() {
    let path = golden("workload.json");
    let before = read(&path);
    let run = tape_to(Stdio::from(fs::File::open(&path).expect("the file opens")));
    assert_eq!(run.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&run.stderr).contains("not written whole"));
    assert_eq!(read(&path), before);
}

#[cfg(target_os = "linux")]
#[test]
fn a_workload_path_that_names_a_fifo_with_no_writer_exits_1_at_once() {
    let scratch = scratch();
    let fifo = scratch.join("workload.fifo");
    let name = std::ffi::CString::new(fifo.to_str().expect("UTF-8")).expect("no NUL byte");
    assert_eq!(
        unsafe { libc::mkfifo(name.as_ptr(), 0o600) },
        0,
        "{}",
        std::io::Error::last_os_error()
    );
    let mut child = Command::new(BINARY)
        .arg(package().join("../.."))
        .arg("measure-tape")
        .args([
            "tape",
            "--workload",
            fifo.to_str().expect("UTF-8"),
            "--seed",
            SEED,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts");
    let deadline = Instant::now() + Duration::from_secs(30);
    while child.try_wait().expect("the child is polled").is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the run blocks on the fifo");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let run = child.wait_with_output().expect("the output is read");
    fs::remove_file(&fifo).expect("the fifo is removed");
    fs::remove_dir(&scratch).expect("the scratch directory is removed");
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    let text = String::from_utf8_lossy(&run.stderr);
    assert!(text.contains("the path names no regular file"), "{text}");
}

#[test]
fn a_usage_fault_exits_2_with_no_output() {
    let workload = golden("workload.json");
    let workload = workload.to_str().expect("UTF-8");
    let cases: [&[&str]; 14] = [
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
        &["tape", "--workload", workload, "--seed", "+6"],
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

fn sealed_in(dir: &Path) -> Result<Vec<String>, String> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|name| format!("{name:?}"))?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if !kind.is_file() || !name.ends_with(".rs") {
            return Err(format!("{name} is no regular Rust file"));
        }
        if !name.ends_with("_tests.rs") {
            paths.push(format!("crates/kestrike-tools/src/measure/{name}"));
        }
    }
    for root in ROOTS {
        paths.push(format!("crates/kestrike-tools/src/tools/{root}"));
    }
    paths.sort();
    Ok(paths)
}

fn sealed() -> Vec<String> {
    sealed_in(&package().join("src/measure")).expect("src/measure lists")
}

fn dependencies(manifest: &str) -> Result<Vec<String>, String> {
    let mut names = vec!["kestrike_tools".to_owned()];
    let mut listing = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            listing = matches!(
                line,
                "[dependencies]" | "[dev-dependencies]" | "[build-dependencies]"
            );
            if !listing && line.contains("dependencies") {
                return Err(format!("the table {line} is unread"));
            }
        } else if listing && !line.is_empty() && !line.starts_with('#') {
            let name = line.split_once(" = ").map(|(name, _)| name).filter(|name| {
                let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
                let opened = line.matches(['{', '[']).count();
                let closed = line.matches(['}', ']']).count();
                !name.is_empty() && name.bytes().all(plain) && opened == closed
            });
            names.push(
                name.ok_or(format!("{line:?} names no crate"))?
                    .replace('-', "_"),
            );
        }
    }
    Ok(names)
}

const KEYWORDS: [&str; 21] = [
    "as", "break", "const", "continue", "dyn", "else", "for", "if", "impl", "in", "let", "loop",
    "match", "move", "mut", "pub", "ref", "return", "static", "use", "while",
];

fn scan(text: &str, file: &str, modules: &[String], outside: &[String]) -> Result<(), String> {
    let stem = file.strip_suffix(".rs").expect("a Rust file");
    let submodule = file != "mod.rs" && !ROOTS.contains(&file);
    let tokens = rust_tokens::read(text)
        .map_err(|refusal| format!("line {}: {}", refusal.line(), refusal.reason()))?;
    let entries = tokens.entries();
    let places: HashMap<(Option<usize>, usize), usize> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| ((entry.group(), entry.place()), index))
        .collect();
    let step = |index: Option<usize>, by: isize| -> Option<usize> {
        let entry = &entries[index?];
        let place = entry.place().checked_add_signed(by)?;
        places.get(&(entry.group(), place)).copied()
    };
    let word = |index: Option<usize>| -> &str {
        let Some(entry) = index.map(|index| &entries[index]) else {
            return "";
        };
        match entry.kind() {
            Kind::Ident { .. } | Kind::Punct => text[entry.range()].trim_start_matches("r#"),
            Kind::Group { .. } => &text[entry.range()],
            _ => "",
        }
    };
    let own_path = format!("[path = \"{stem}_tests.rs\"]");
    let gated_tests = |path: usize| {
        let at = Some(path);
        submodule
            && word(at) == own_path
            && word(step(at, -1)) == "#"
            && word(step(at, -2)) == "[cfg(test)]"
            && word(step(at, -3)) == "#"
            && [1, 2, 3].map(|by| word(step(at, by))) == ["mod", "tests", ";"]
    };
    let os_inside = |group: usize| {
        let end = entries[group].range().end;
        entries[group + 1..]
            .iter()
            .take_while(|entry| entry.range().start < end)
            .any(|entry| {
                matches!(entry.kind(), Kind::Ident { .. })
                    && matches!(&text[entry.range()], "unix" | "windows")
            })
    };
    for (index, entry) in entries.iter().enumerate() {
        let line = entry.line();
        let at = Some(index);
        let (before, after) = (step(at, -1), step(at, 1));
        let refused = match entry.kind() {
            Kind::Ident { .. } => match word(at) {
                "crate" if word(after) != "::" || word(step(after, 1)) != "measure" => {
                    let named = match word(after) {
                        "::" => format!("::{}", word(step(after, 1))),
                        _ => String::new(),
                    };
                    return Err(format!("line {line} names crate{named}"));
                }
                "super" => {
                    !submodule
                        || word(before) == "::"
                        || entry.place() == 0 && word(step(entry.group(), -1)) == "::"
                }
                "include" | "include_str" | "include_bytes" | "cfg_attr" | "target_os"
                | "target_family" | "target_vendor" | "target_env" => true,
                "cfg" => {
                    let group = if word(after) == "!" {
                        step(after, 1)
                    } else {
                        after
                    };
                    group.is_some_and(|group| {
                        matches!(entries[group].kind(), Kind::Group { .. }) && os_inside(group)
                    })
                }
                "mod" if word(step(after, 1)) == ";" => {
                    let name = word(after);
                    let listed = file == "mod.rs" && modules.iter().any(|module| module == name);
                    let tests = name == "tests" && before.is_some_and(gated_tests);
                    !(listed || tests)
                }
                name => outside.iter().any(|crate_name| crate_name == name),
            },
            Kind::Punct if word(at) == "::" => {
                let root = before.is_none_or(|before| match entries[before].kind() {
                    Kind::Ident { .. } => KEYWORDS.contains(&word(Some(before))),
                    Kind::Punct => word(Some(before)) != ">",
                    _ => true,
                });
                if root {
                    return Err(format!(
                        "line {line} names a path from the root of the crates"
                    ));
                }
                false
            }
            Kind::Group {
                bracket: Bracket::Square,
                ..
            } => {
                let first = entries.get(index + 1).filter(|next| next.group() == at);
                let attribute =
                    word(before) == "#" || word(before) == "!" && word(step(before, -1)) == "#";
                attribute
                    && first.is_some_and(|first| &text[first.range()] == "path")
                    && !gated_tests(index)
            }
            _ => false,
        };
        if refused {
            let code = text.lines().nth(line - 1).unwrap_or_default().trim();
            return Err(format!("line {line}: {code}"));
        }
    }
    Ok(())
}

#[test]
fn the_sealed_files_name_nothing_outside_the_module_and_std() {
    let top = package().join("../..");
    let manifest = String::from_utf8(read(&package().join("Cargo.toml"))).expect("UTF-8");
    let outside = dependencies(&manifest).expect("the manifest reads");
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
        "use super::{super::json};",
        "#[path = \"../json.rs\"]",
        "#[path = \"workload_tests.rs\"]",
        "include!(\"../json.rs\");",
        "#[cfg(target_os = \"linux\")]",
        "extern crate libc;",
        "let x = crate::args::Reader::new();",
        "mod json;",
        "mod helper; // note",
        "pub(crate) mod helper;",
        "use regex as re;",
        "use sha2 as digest;",
        "use {sha2 as digest, std::io};",
        "use {\n    std::io,\n    sha2 as digest,\n};",
        "use crate as k;",
        "use crate::{measure, args};",
        "    target_os = \"linux\",",
        "use libc;",
        "pub(crate) use sha2;",
        "include_str!(\"../../Cargo.toml\");",
        "#[cfg_attr(test, path = \"x.rs\")]\nmod x;",
        "#[cfg(unix)]",
        "let w = cfg!(windows);",
        "#[cfg(any(\n    test,\n    all(\n        unix\n    )\n))]",
    ] {
        assert!(scanned(planted, "tape.rs").is_err(), "{planted}");
    }
    for root in ["mod.rs", ROOTS[0], ROOTS[1]] {
        assert!(scanned("use super::args;", root).is_err(), "{root}");
        assert!(scanned("mod tests;", root).is_err(), "{root}");
        assert!(scanned("use crate as k;", root).is_err(), "{root}");
        let stem = root.trim_end_matches(".rs");
        let gated = format!("#[cfg(test)]\n#[path = \"{stem}_tests.rs\"]\nmod tests;");
        assert!(scanned(&gated, root).is_err(), "{root}");
    }
    assert!(scanned("pub mod json;", "mod.rs").is_err());
    assert!(scanned("pub mod foo; // note", "mod.rs").is_err());
    assert_eq!(scanned("pub mod tape;", "mod.rs"), Ok(()));
    let clean = concat!(
        "use super::reader;\nuse std::io;\nuse crate::measure::tape;\nlet n = u64::MAX;\n",
        "let w = v.windows(2);\nlet t = Vec::<u8>::new();\nlet c = Caf\u{e9}::Item;\n",
        "/// The bound is \u{2264}u64::MAX.\n// Uses \u{201c}std::io::Write\u{201d}.\n",
        "let s = \"sha2::Sha256 and crate::json\";\n",
    );
    let gated = "#[cfg(test)]\n#[path = \"tape_tests.rs\"]\nmod tests;";
    assert_eq!(scanned(&format!("{clean}{gated}"), "tape.rs"), Ok(()));
    for ungated in [
        "#[path = \"tape_tests.rs\"]\nmod tests;",
        "#[cfg(test)]\nmod tests;",
        "mod tests;",
    ] {
        let text = format!("{clean}{ungated}");
        assert!(scanned(&text, "tape.rs").is_err(), "{ungated}");
    }
}

#[test]
fn the_dependency_reading_refuses_each_manifest_form_it_leaves_unread() {
    for manifest in [
        "[target.'cfg(unix)'.dependencies]\nlibc = \"1\"\n",
        "[dependencies.foo]\nversion = \"1\"\n",
        "[dependencies]\nfoo.workspace = true\n",
        "[dependencies]\nfoo=\"1\"\n",
        "[dependencies]\nfoo = { version = \"1\",\n  features = [\"a\"] }\n",
    ] {
        assert!(dependencies(manifest).is_err(), "{manifest}");
    }
    let manifest = "[package]\nname = \"x\"\n[dependencies]\nfoo-bar = \"1\"\n# a note\n\n[dev-dependencies]\nbaz = { version = \"1\" }\n";
    let names = dependencies(manifest).expect("the manifest reads");
    assert_eq!(names, ["kestrike_tools", "foo_bar", "baz"]);
}

#[test]
fn a_directory_beside_the_sealed_files_fails_their_listing() {
    let dir = scratch();
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("tape.rs"))
        .expect("the file is made");
    fs::create_dir(dir.join("helper")).expect("the directory is made");
    let listed = sealed_in(&dir);
    fs::remove_dir(dir.join("helper")).expect("the directory is removed");
    let flat = sealed_in(&dir);
    fs::remove_file(dir.join("tape.rs")).expect("the file is removed");
    fs::remove_dir(&dir).expect("the scratch directory is removed");
    assert_eq!(listed, Err("helper is no regular Rust file".to_owned()));
    assert_eq!(flat.map(|paths| paths.len()), Ok(1 + ROOTS.len()));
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
    let made = read(&golden("workload.json"));
    let digest = hexdigest(&made);
    let workload = Workload::read(&made).expect("the made file reads");
    let Value::Object(header) = &lines[0] else {
        panic!("the header is no object");
    };
    let keys: Vec<&str> = header.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["form", "kind", "seed", "workload_sha256", "run"]);
    assert_eq!(member(&lines[0], "form"), &Value::Integer(1));
    assert_eq!(member(&lines[0], "kind"), &Value::Text("made".into()));
    assert_eq!(member(&lines[0], "seed"), &Value::Integer(6));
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
    let section = |name: &str, column: usize| -> Vec<Option<u64>> {
        let opener = format!("{{\"section\":\"{name}\"");
        let rows = tape
            .lines()
            .skip_while(|line| !line.starts_with(&opener))
            .skip(1);
        rows.take_while(|line| line.starts_with('['))
            .map(|line| match parse(line.as_bytes()).expect("JSON") {
                Value::Array(row) if row[column] == Value::Null => None,
                Value::Array(row) => Some(integer(&row[column])),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    let keys = |name: &str| -> Vec<u64> { section(name, 2).into_iter().flatten().collect() };
    let class_of: HashMap<u64, u64> = ["load", "open", "saturation"]
        .into_iter()
        .flat_map(|name| {
            keys(name)
                .into_iter()
                .zip(section(name, 3).into_iter().flatten())
        })
        .collect();
    let word = |row: &[Value], column: usize| match &row[column] {
        Value::Text(word) => word.clone(),
        other => panic!("{other:?} is no word"),
    };
    for (name, rows) in &phases {
        let closed = ["load", "saturation", "refill"].contains(&name.as_str());
        let mut misses: Vec<(u64, u64)> = Vec::new();
        for row in rows {
            let (intended, start, key) = (integer(&row[0]), integer(&row[1]), integer(&row[4]));
            let class = class_of[&key] as usize;
            assert_eq!(
                integer(&row[5]),
                workload.object_bytes()[class],
                "{name} key {key}"
            );
            if closed {
                assert_eq!(
                    intended, start,
                    "{name}: a closed loop issues when it intends"
                );
            }
            match (word(row, 3).as_str(), word(row, 6).as_str()) {
                ("get", "miss") => misses.push((key, intended)),
                ("fill", _) if !closed => {
                    let answered = misses.iter().position(|miss| *miss == (key, intended));
                    let answered =
                        answered.unwrap_or_else(|| panic!("{name}: fill {key} answers no miss"));
                    misses.remove(answered);
                }
                _ => {}
            }
        }
    }
    let gets = |phase: usize| -> Vec<&Vec<Value>> {
        let rows = phases[phase].1.iter();
        rows.filter(|row| row[3] == Value::Text("get".into()))
            .collect()
    };
    let open_keys = keys("open");
    let offsets: Vec<u64> = section("open", 0).into_iter().flatten().collect();
    for (phase, rows) in [(1, 6), (3, open_keys.len())] {
        let gets = gets(phase);
        let got: Vec<u64> = gets.iter().map(|row| integer(&row[4])).collect();
        assert_eq!(
            got,
            open_keys[..rows],
            "{} replays the open rows",
            phases[phase].0
        );
        let origin = integer(&gets[0][0]);
        let intended: Vec<u64> = gets.iter().map(|row| integer(&row[0]) - origin).collect();
        assert_eq!(
            intended,
            offsets[..rows],
            "{} keeps the schedule",
            phases[phase].0
        );
    }
    let cycle = keys("saturation");
    let got: Vec<u64> = gets(2).iter().map(|row| integer(&row[4])).collect();
    assert!(
        got.len() > cycle.len(),
        "saturation passes the end of its section"
    );
    let expected: Vec<u64> = cycle.iter().cycle().take(got.len()).copied().collect();
    assert_eq!(got, expected, "saturation reads its section in a cycle");
}
