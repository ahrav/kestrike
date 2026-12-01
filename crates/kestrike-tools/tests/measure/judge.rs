use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Output};

use kestrike_tools::measure::samples::{Op, Outcome, Phase, PhaseName, Row, Samples};
use kestrike_tools::measure::workload::Workload;

use super::{BINARY, golden, package, read};

fn read_samples() -> Samples {
    Samples::read(&read(&golden("samples.jsonl"))).expect("the golden samples file reads")
}

fn golden_workload() -> Workload {
    Workload::read(&read(&golden("workload.json"))).expect("the made workload reads")
}

fn phase(samples: &Samples, name: PhaseName) -> &Phase {
    samples
        .phase(name)
        .expect("the golden file holds each phase")
}

fn counted(phase: &Phase, op: Op, outcome: Outcome) -> usize {
    let rows = phase.rows().iter();
    rows.filter(|row| row.op() == op && row.outcome() == outcome)
        .count()
}

fn path(name: &str) -> String {
    golden(name).to_str().expect("UTF-8").to_owned()
}

fn judge_command(args: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(package().join("../.."))
        .arg("measure-judge")
        .args(args);
    command
}

fn judge(args: &[&str]) -> Output {
    judge_command(args).output().expect("the binary starts")
}

fn samples(extra: &[&str]) -> Output {
    let (workload, samples) = (path("workload.json"), path("samples.jsonl"));
    let mut args = vec!["samples", "--workload", &workload, "--samples", &samples];
    args.extend(extra);
    judge(&args)
}

fn stderr(run: &Output) -> String {
    String::from_utf8_lossy(&run.stderr).into_owned()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        Scratch(super::scratch())
    }

    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.0.join(name);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, bytes))
            .expect("the scratch file is written");
        path.to_str().expect("UTF-8").to_owned()
    }

    fn sparse(&self, name: &str, length: u64) -> String {
        let (soft, _) = super::limits("Max file size");
        if let Some(soft) = soft.filter(|soft| *soft < length) {
            panic!(
                "the soft file size limit of {soft} bytes is below the {length} bytes of {name}"
            );
        }
        let path = self.0.join(name);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|file| file.set_len(length))
            .expect("the sparse scratch file is made");
        path.to_str().expect("UTF-8").to_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = fs::read_dir(&self.0).and_then(|entries| {
            for entry in entries {
                fs::remove_file(entry?.path())?;
            }
            fs::remove_dir(&self.0)
        });
        if !std::thread::panicking() {
            removed.expect("the scratch directory is removed");
        }
    }
}

/// `restart_oracle` returns the time from `command_us` to the end of the first hit inside the
/// restart span on a population key with no acknowledged fill that ended before it, and the
/// count of fill rows inside the span.
fn restart_oracle(samples: &Samples, workload: &Workload) -> (Option<u64>, usize) {
    let population = workload.population_objects();
    let restart = phase(samples, PhaseName::Restart);
    let command = restart.command_us().expect("restart holds command_us");
    let span_end = command + workload.restart_span_s() * 1_000_000;
    let inside = || restart.rows().iter().filter(|row| row.end_us() <= span_end);
    let origin_load = inside().filter(|row| row.op() == Op::Fill).count();
    let filled_before = |key: u64, end_us: u64| {
        let acked = |row: &&Row| row.op() == Op::Fill && row.outcome() == Outcome::Acked;
        inside()
            .filter(acked)
            .any(|fill| fill.key() == key && fill.end_us() < end_us)
    };
    let first_hit = inside()
        .filter(|row| row.op() == Op::Get && row.outcome() == Outcome::Hit)
        .filter(|row| row.key() < population && !filled_before(row.key(), row.end_us()))
        .map(|row| row.end_us() - command)
        .min();
    (first_hit, origin_load)
}

fn line_of(lines: &str, name: &str) -> String {
    let target = format!(r#""made.{name}""#);
    let line = lines.lines().find(|line| line.contains(&target));
    line.unwrap_or_default().to_owned()
}

fn recovered_value(first_hit: u64) -> String {
    format!(
        r#""value": {}.{:06}, "#,
        first_hit / 1_000_000,
        first_hit % 1_000_000
    )
}

#[test]
fn a_fill_of_a_key_ahead_of_its_hit_moves_first_recovered_hit_to_the_next_key() {
    let scratch = Scratch::new();
    let golden_samples = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let first = "[9200050,9950000,9950280,\"get\",4,1048576,\"hit\"]\n";
    assert_eq!(golden_samples.matches(first).count(), 1);
    let miss = "[9200050,9200060,9200100,\"get\",4,1048576,\"miss\"]\n";
    let fill = "[9200050,9200110,9200900,\"fill\",4,1048576,\"acked\"]\n";
    let filled = golden_samples.replacen(first, &format!("{miss}{fill}{first}"), 1);
    let workload = golden_workload();
    let (golden_hit, golden_load) = restart_oracle(&read_samples(), &workload);
    let parsed = Samples::read(filled.as_bytes()).expect("the filled samples file reads");
    let (first_hit, origin_load) = restart_oracle(&parsed, &workload);
    let first_hit = first_hit.expect("restart holds a recovered hit");
    assert_eq!((golden_hit, golden_load), (Some(750_230), 1));
    assert_eq!((first_hit, origin_load), (750_510, 2));
    let filled = scratch.file("filled.jsonl", filled.as_bytes());
    let run = judge(&[
        "samples",
        "--workload",
        &path("workload.json"),
        "--samples",
        &filled,
    ]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let lines = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    let recovered = recovered_value(first_hit);
    assert!(
        line_of(&lines, "first-recovered-hit").contains(&recovered),
        "{lines}"
    );
    let load = r#""value": 2, "low": 2, "high": 2}"#;
    assert!(line_of(&lines, "origin-load").ends_with(load), "{lines}");
}

#[test]
fn two_runs_on_the_golden_samples_file_print_the_golden_measure_lines() {
    let (first, second) = (samples(&[]), samples(&[]));
    for run in [&first, &second] {
        assert_eq!(run.status.code(), Some(0), "{}", stderr(run));
    }
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(first.stdout, read(&golden("measures.txt")));
    let (samples, workload) = (read_samples(), golden_workload());
    let population = workload.population_objects();
    let (first_hit, origin_load) = restart_oracle(&samples, &workload);
    let first_hit = first_hit.expect("restart holds a recovered hit");
    let lines = String::from_utf8(first.stdout.clone()).expect("UTF-8");
    let recovered = recovered_value(first_hit);
    let line = |name: &str| line_of(&lines, name);
    assert!(line("first-recovered-hit").contains(&recovered), "{lines}");
    let load = format!(r#""value": {origin_load}, "low": {origin_load}, "high": {origin_load}}}"#);
    assert!(line("origin-load").ends_with(&load), "{lines}");
    let text = stderr(&first);
    let steady_hits = counted(phase(&samples, PhaseName::Steady), Op::Get, Outcome::Hit);
    let ranked = format!("hit-latency-p50: {steady_hits} rows give no lower or upper order rank");
    assert!(text.contains(&ranked), "{text}");
    let refill = phase(&samples, PhaseName::Refill);
    let mut keys: Vec<u64> = refill
        .rows()
        .iter()
        .filter(|row| row.outcome() == Outcome::Acked && row.key() < population)
        .map(|row| row.key())
        .collect();
    keys.sort_unstable();
    keys.dedup();
    let held = format!(
        "refill-time: the acknowledged fills hold {} of {population} keys",
        keys.len()
    );
    assert!(text.contains(&held), "{text}");
    let (refused, error) = (
        counted(refill, Op::Fill, Outcome::Refused),
        counted(refill, Op::Fill, Outcome::Error),
    );
    let faults = format!("phase refill: {refused} refused and {error} error rows");
    assert!(text.contains(&faults), "{text}");
}

#[test]
fn a_targets_file_with_two_rows_gives_two_lines_and_one_with_none_gives_none() {
    let scratch = Scratch::new();
    let two = r#"{"kind": "made", "targets": [
        {"target": "made.origin-load"}, {"target": "made.raw-read-p50"}, {"target": "made.hit-throughput"}
    ]}"#;
    let two = scratch.file("two.json", two.as_bytes());
    let run = samples(&["--targets", &two]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let lines = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    let targets: Vec<&str> = lines
        .lines()
        .map(|line| line.split('"').nth(3).expect("a target"))
        .collect();
    assert_eq!(targets, ["made.hit-throughput", "made.origin-load"]);
    assert!(stderr(&run).contains("\"made.refill-time\": left out"));
    assert!(!stderr(&run).contains("raw-read-p50"));
    let empty = scratch.file("empty.json", br#"{"kind": "made", "targets": []}"#);
    let run = samples(&["--targets", &empty]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
}

#[test]
fn a_refused_input_exits_1_with_no_line() {
    let scratch = Scratch::new();
    let golden_samples = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let saturation_end = golden_samples
        .lines()
        .position(|line| line.starts_with(r#"{"phase":"saturation","end_us""#))
        .expect("the golden file closes saturation");
    let cut: String = golden_samples
        .lines()
        .take(saturation_end + 1)
        .map(|line| format!("{line}\n"))
        .collect();
    let cut = scratch.file("cut.jsonl", cut.as_bytes());
    let other = golden_samples.replacen("\"seed\":6", "\"seed\":7", 1);
    let other = scratch.file("seed.jsonl", other.as_bytes());
    let broken = scratch.file("broken.jsonl", &read(&golden("samples.jsonl"))[..200]);
    let broken_line = format!("line {}", golden_samples[..200].matches('\n').count() + 1);
    let steady_begin = phase(&read_samples(), PhaseName::Steady).begin_us();
    let first_steady = golden_samples
        .lines()
        .skip_while(|line| !line.starts_with(r#"{"phase":"steady""#))
        .nth(1)
        .expect("steady holds a row");
    let intended = first_steady[1..]
        .split(',')
        .next()
        .expect("a row opens with intended_us");
    let early_row = first_steady.replacen(intended, &(steady_begin - 1).to_string(), 1);
    let steady = golden_samples.replacen(first_steady, &early_row, 1);
    assert_ne!(steady, golden_samples);
    let early = scratch.file("early.jsonl", steady.as_bytes());
    let ebs = scratch.file("ebs.json", br#"{"kind": "ebs", "targets": []}"#);
    let unknown = scratch.file(
        "unknown.json",
        br#"{"kind": "made", "targets": [{"target": "made.x"}]}"#,
    );
    let lacks = scratch.file("lacks.json", br#"{"kind": "made"}"#);
    let workload = path("workload.json");
    let cases: Vec<(Output, &str)> = vec![
        (
            judge(&["samples", "--workload", &workload, "--samples", &early]),
            "is intended before its phase's command_us, or begin_us without one",
        ),
        (
            judge(&["samples", "--workload", &workload, "--samples", &cut]),
            "lacks the phase restart",
        ),
        (
            judge(&["samples", "--workload", &workload, "--samples", &other]),
            "seeds",
        ),
        (
            judge(&["samples", "--workload", &workload, "--samples", &broken]),
            broken_line.as_str(),
        ),
        (
            judge(&[
                "samples",
                "--workload",
                &path("tape.jsonl"),
                "--samples",
                &cut,
            ]),
            "bytes behind",
        ),
        (samples(&["--targets", &ebs]), "another kind"),
        (samples(&["--targets", &unknown]), "names no measure"),
        (
            samples(&["--targets", &lacks]),
            "targets: the key is missing",
        ),
        (
            judge(&["samples", "--workload", &workload, "--samples", "/dev/null"]),
            "no regular file",
        ),
    ];
    for (at, (run, reason)) in cases.iter().enumerate() {
        assert_eq!(run.status.code(), Some(1), "case {at}: {}", stderr(run));
        assert!(run.stdout.is_empty(), "case {at}");
        assert!(stderr(run).contains(reason), "case {at}: {}", stderr(run));
    }
}

#[test]
fn a_usage_fault_exits_2_with_no_output() {
    let (workload, file) = (path("workload.json"), path("samples.jsonl"));
    let cases: [&[&str]; 8] = [
        &[],
        &["judge", "--workload", &workload],
        &["samples", "--workload", &workload],
        &["samples", "--samples", &file],
        &[
            "samples",
            "--workload",
            &workload,
            "--samples",
            &file,
            "--samples",
            &file,
        ],
        &["samples", "--workload", &workload, "--output", &file],
        &["fio", "--workload", &workload, "--samples", &file],
        &["samples", "--workload", &workload, "--samples"],
    ];
    for args in cases {
        let run = judge(args);
        assert_eq!(run.status.code(), Some(2), "{args:?}");
        assert!(run.stdout.is_empty(), "{args:?}");
        let text = stderr(&run);
        assert!(
            text.contains("usage: measure-judge samples"),
            "{args:?}: {text}"
        );
    }
    let text = stderr(&judge(&[]));
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    for sentence in [
        "Exit 0 once the lines are written whole.",
        "and so is a file that grows past the length it reported.",
        "Exit 3 where a write of the lines or the duplication of standard output returns an error",
        "These statuses hold for the faults the tool detects.",
        "an allocation the allocator refuses ends the process by a signal",
        "first-recovered-hit reads restart_span_s on its line",
    ] {
        assert!(flat.contains(sentence), "{sentence}: {text}");
    }
}

#[test]
fn the_usage_text_states_each_byte_limit() {
    let run = judge(&[]);
    assert_eq!(run.status.code(), Some(2));
    let text = stderr(&run);
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    for limit in [
        "A samples file is read up to 8 GiB, each of its lines up to 4,096 bytes",
        "a workload or targets file up to 1 MiB; a larger file or line is refused with exit 1",
    ] {
        assert!(flat.contains(limit), "{limit}: {text}");
    }
}

#[test]
fn the_sealed_listing_holds_both_roots() {
    let roots: Vec<String> = super::sealed()
        .into_iter()
        .filter(|path| path.contains("/src/tools/"))
        .collect();
    let expected: Vec<&Path> = [
        "crates/kestrike-tools/src/tools/measure_judge.rs",
        "crates/kestrike-tools/src/tools/measure_tape.rs",
    ]
    .map(Path::new)
    .to_vec();
    let got: Vec<&Path> = roots.iter().map(Path::new).collect();
    assert_eq!(got, expected);
}

#[test]
fn samples_to_a_pipe_with_no_reader_exits_3() {
    let writer = super::unread_pipe();
    let (workload, samples) = (path("workload.json"), path("samples.jsonl"));
    let run = Command::new(BINARY)
        .arg(package().join("../.."))
        .arg("measure-judge")
        .args(["samples", "--workload", &workload, "--samples", &samples])
        .stdout(std::process::Stdio::from(writer))
        .output()
        .expect("the binary starts");
    assert_eq!(run.status.code(), Some(3));
    assert!(stderr(&run).contains("not written whole"));
}

#[test]
fn a_fifo_at_the_samples_path_is_refused_with_no_open_of_it() {
    let scratch = Scratch::new();
    let fifo = super::fifo(&scratch.0, "samples.fifo");
    let case = "a_fifo_at_the_samples_path_is_refused_with_no_open_of_it";
    let named = fifo.to_str().expect("UTF-8").to_owned();
    let workload = path("workload.json");
    let command = judge_command(&["samples", "--workload", &workload, "--samples", &named]);
    super::refused_unopened(case, &fifo, command);
}

#[test]
fn the_workload_and_targets_limits_admit_one_mebibyte_and_refuse_one_byte_more() {
    let scratch = Scratch::new();
    let padded = |name: &str, text: &[u8], length: usize| {
        let (close, body) = text.trim_ascii_end().split_last().expect("a document");
        assert_eq!(*close, b'}', "{name} ends with its closing brace");
        let mut bytes = body.to_vec();
        bytes.resize(length - 1, b' ');
        bytes.push(b'}');
        let digest = kestrike_tools::python::hexdigest(&bytes);
        (scratch.file(name, &bytes), digest)
    };
    let golden_samples = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let made = read(&golden("workload.json"));
    let made_digest = kestrike_tools::python::hexdigest(&made);
    assert_eq!(golden_samples.matches(&made_digest).count(), 1);
    let targets = br#"{"kind": "made", "targets": [{"target": "made.origin-load"}]}"#;
    let longer = "the file is longer than 1048576 bytes";
    for (name, length, status) in [("edge", 1 << 20, 0), ("past", (1 << 20) + 1, 1)] {
        let (workload, digest) = padded(&format!("workload-{name}.json"), &made, length);
        let rewritten = golden_samples.replacen(&made_digest, &digest, 1);
        let rewritten = scratch.file(&format!("samples-{name}.jsonl"), rewritten.as_bytes());
        let run = judge(&["samples", "--workload", &workload, "--samples", &rewritten]);
        assert_eq!(run.status.code(), Some(status), "{name}: {}", stderr(&run));
        assert_eq!(
            stderr(&run).contains(longer),
            status == 1,
            "workload {name}"
        );
        assert_eq!(run.stdout.is_empty(), status == 1, "workload {name}");
        let (targets, _) = padded(&format!("targets-{name}.json"), targets, length);
        let run = samples(&["--targets", &targets]);
        assert_eq!(run.status.code(), Some(status), "{name}: {}", stderr(&run));
        assert_eq!(stderr(&run).contains(longer), status == 1, "targets {name}");
        let lines = String::from_utf8_lossy(&run.stdout).lines().count();
        assert_eq!(lines, usize::from(status == 0), "targets {name}");
    }
}

#[test]
fn the_samples_limit_refuses_a_byte_past_8_gib_and_leaves_8_gib_to_the_reservation() {
    let scratch = Scratch::new();
    let workload = path("workload.json");
    let limit: u64 = 1 << 33;
    let refusal = |samples: &str| {
        let mut command =
            judge_command(&["samples", "--workload", &workload, "--samples", samples]);
        super::address_space_limited(&mut command, 1 << 32);
        let run = crate::restart::bounded(command, std::time::Duration::from_secs(60));
        assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
        assert!(run.stdout.is_empty());
        stderr(&run)
    };
    let past = refusal(&scratch.sparse("past.jsonl", limit + 1));
    let longer = "the file is longer than 8589934592 bytes";
    assert!(past.contains(longer), "{past}");
    assert!(!past.contains("out of memory"), "{past}");
    let edge = refusal(&scratch.sparse("edge.jsonl", limit));
    assert!(edge.contains("out of memory"), "{edge}");
    assert!(!edge.contains("longer than"), "{edge}");
}

#[test]
fn a_file_size_limit_below_a_sparse_fixture_fails_its_case_by_name() {
    let mut child = Command::new(std::env::current_exe().expect("the test executable"));
    let case = "measure::judge::the_samples_limit_refuses_a_byte_past_8_gib_and_leaves_8_gib_to_the_reservation";
    child.args(["--exact", case, "--nocapture", "--test-threads", "1"]);
    super::file_size::started(&mut child, libc::SIG_DFL, Some(1 << 20));
    let run = crate::restart::bounded(child, std::time::Duration::from_secs(60));
    let shown = format!("{}{}", String::from_utf8_lossy(&run.stdout), stderr(&run));
    assert_eq!(run.status.code(), Some(101), "{shown}");
    let named =
        "the soft file size limit of 1048576 bytes is below the 8589934593 bytes of past.jsonl";
    assert!(shown.contains(named), "{shown}");
}

#[test]
fn a_write_past_a_file_size_limit_ends_the_run_by_the_signal_and_exits_3_where_it_is_ignored() {
    let scratch = Scratch::new();
    let (workload, samples) = (path("workload.json"), path("samples.jsonl"));
    let tool = ["measure-judge", "samples", "--workload", &workload];
    let tool = [&tool[..], &["--samples", &samples]].concat();
    super::ends_by_the_signal_and_exits_3_where_it_is_ignored(
        &scratch.0,
        &tool,
        "not written whole",
    );
}
