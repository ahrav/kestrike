use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use kestrike_tools::measure::samples::{Op, Outcome, Phase, PhaseName, Row, Samples};
use kestrike_tools::measure::workload::Workload;
use kestrike_tools::tools::measure_judge::{Link, Publication};

use super::{BINARY, Bench, golden, hexdigest, package, read, tool};

fn read_samples() -> Samples {
    Samples::read(&read(&golden("samples.jsonl"))).expect("the golden samples file reads")
}

fn golden_workload() -> Workload {
    Workload::read(&read(&golden("workload.json"))).expect("the made workload reads")
}

fn flushed_mixed_text() -> String {
    let mut text = String::from_utf8(read(&golden("workload.json"))).expect("UTF-8");
    for (from, to) in [
        (
            "\"large_object_bytes\": 1048576",
            "\"large_object_bytes\": 12288",
        ),
        ("[4096, 1048576]", "[8192, 12288]"),
        ("[0, 1]", "[1, 1]"),
        ("\"raw_flush\": false", "\"raw_flush\": true"),
    ] {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text = text.replacen(from, to, 1);
    }
    text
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
    crate::restart::bounded(judge_command(args), std::time::Duration::from_secs(120))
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

fn manual() -> String {
    let run = judge(&["--help"]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(stderr(&run), "");
    String::from_utf8(run.stdout).expect("UTF-8")
}

const USAGE_LINES: &str = "\
usage: measure-judge samples --workload FILE --samples FILE [--targets FILE] [--gets]
       measure-judge samples --workload FILE --samples FILE --roles ROLES --shift N [--gets]
       measure-judge fio --workload FILE --output FILE [--receipt FILE] [--targets FILE]
       measure-judge fio-run --workload FILE --device PATH --fio PATH --job FILE --output FILE
                             --receipt FILE
       measure-judge fio-run --workload FILE --shape FILE --devices FILE --fio PATH --job FILE
                             --output FILE --receipt FILE
       measure-judge fio-shape --workload FILE --shape FILE --devices FILE --output FILE
                               [--receipt FILE]
       measure-judge --help
";

/// The `GETS` lines of the golden samples file: its saturation holds one refused get and its
/// restart one get that ended in error.
const GOLDEN_GETS: &str = r#"GETS {"phase": "load", "gets": 0, "refused": 0, "error": 0}
GETS {"phase": "steady", "gets": 6, "refused": 0, "error": 0}
GETS {"phase": "saturation", "gets": 10, "refused": 1, "error": 0}
GETS {"phase": "restart", "gets": 9, "refused": 0, "error": 1}
GETS {"phase": "refill", "gets": 0, "refused": 0, "error": 0}
"#;

/// The lines of `run`'s standard output that open with `word`, each with its line feed.
fn opening_with(run: &Output, word: &str) -> String {
    let text = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    let lines = text.lines().filter(|line| line.starts_with(word));
    lines.map(|line| format!("{line}\n")).collect()
}

/// The `GETS` lines that the rows of `samples` give: for each phase the rows whose op is `get`,
/// and those of them that ended `refused` and `error`.
fn counted_gets(samples: &Samples) -> String {
    let lines = samples.phases().iter().map(|phase| {
        let gets = phase
            .rows()
            .iter()
            .filter(|row| row.op() == Op::Get)
            .count();
        format!(
            "GETS {{\"phase\": \"{}\", \"gets\": {gets}, \"refused\": {}, \"error\": {}}}\n",
            phase.name().word(),
            counted(phase, Op::Get, Outcome::Refused),
            counted(phase, Op::Get, Outcome::Error)
        )
    });
    lines.collect()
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
    let scratch = Bench::new();
    let golden_samples = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let first = "[9200050,9950000,9950280,\"get\",4,1048576,\"hit\"]\n";
    assert_eq!(golden_samples.matches(first).count(), 1);
    let miss = "[9200050,9200060,9200100,\"get\",4,1048576,\"miss\"]\n";
    let fill = "[9200050,9200110,9200900,\"fill\",4,1048576,\"acked\"]\n";
    let filled = golden_samples.replacen(first, &format!("{miss}{fill}"), 1);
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
fn the_gets_flag_adds_the_five_gets_lines_wherever_it_stands_once_in_a_flags_place() {
    let measures = String::from_utf8(read(&golden("measures.txt"))).expect("UTF-8");
    let (workload, golden) = (path("workload.json"), path("samples.jsonl"));
    let (workload, golden) = (workload.as_str(), golden.as_str());
    let pairs = ["--workload", workload, "--samples", golden];
    for at in [0, 2, 4] {
        let mut args = vec!["samples"];
        args.extend(&pairs[..at]);
        args.push("--gets");
        args.extend(&pairs[at..]);
        let run = judge(&args);
        assert_eq!(run.status.code(), Some(0), "{args:?}: {}", stderr(&run));
        let printed = String::from_utf8(run.stdout.clone()).expect("UTF-8");
        assert_eq!(printed, format!("{measures}{GOLDEN_GETS}"), "{args:?}");
    }
    assert_eq!(counted_gets(&read_samples()), GOLDEN_GETS);
    let fio = path("fio.json");
    let refused = [
        (
            vec![
                "samples", "--gets", pairs[0], pairs[1], pairs[2], pairs[3], "--gets",
            ],
            "\"--gets\" repeats",
        ),
        (
            vec!["samples", pairs[0], "--gets", pairs[1], pairs[2], pairs[3]],
            "\"--workload\" takes a value",
        ),
        (
            vec![
                "samples", pairs[0], pairs[1], pairs[2], pairs[3], "--gets", "1",
            ],
            "unknown argument \"1\"",
        ),
        (
            vec!["fio", "--workload", workload, "--output", &fio, "--gets"],
            "unknown argument \"--gets\"",
        ),
    ];
    for (args, reason) in &refused {
        let run = judge(args);
        assert_eq!(run.status.code(), Some(2), "{args:?}");
        assert!(run.stdout.is_empty(), "{args:?}");
        assert!(stderr(&run).contains(reason), "{args:?}: {}", stderr(&run));
    }
}

/// The golden samples file with the rows of the phases `emptied` taken out, each by its word, and
/// with `shift` added to each key at or above the population, which is 8: one file of a run that
/// writes a file a span.
fn golden_of_roles(emptied: &[&str], shift: u64) -> String {
    let text = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let mut inside: Option<&str> = None;
    let mut kept = String::new();
    for line in text.lines() {
        if !line.starts_with('[') {
            let opened = emptied
                .iter()
                .find(|phase| line.starts_with(&format!("{{\"phase\":\"{phase}\",\"begin_us\":")));
            inside = opened.copied();
            kept.push_str(&format!("{line}\n"));
            continue;
        }
        if inside.is_some() {
            continue;
        }
        let mut fields: Vec<String> = line.split(',').map(str::to_owned).collect();
        let key: u64 = fields[4].parse().expect("a row's key");
        if key >= 8 {
            fields[4] = (key + shift).to_string();
        }
        kept.push_str(&format!("{}\n", fields.join(",")));
    }
    kept
}

/// With `--roles` and `--shift` the judge takes one file of a run that writes a file a span, and
/// prints the lines of the named phases alone. The golden file with its saturation, restart and
/// refill emptied is judged as `load,steady` with no shift and gives the golden fill-throughput
/// line and no other; with its load emptied as well and its two miss keys raised by two it is
/// judged as `steady` under a shift of 2 and gives no line, since four hits give no percentile.
/// The form without `--roles` refuses both files with exit 1, as it did. Under the roles the
/// judge exits 1 with no line for the second file under another shift, for a file read with a
/// role that it does not hold, and for the whole golden file, whose saturation holds rows. A
/// usage fault exits 2: either flag without the other, `--roles` beside `--targets`, a value of
/// `--roles` that is no list of its two words in their order, a shift that is no whole number in
/// digits alone, and a shift above 0 with no role `steady`. Under the roles the judge also
/// refuses, with exit 1 and no line, a file whose first fill states the other class's size, and
/// the second file under a shift that raises the tape's highest miss key past the largest key.
/// The form without `--roles` holds a row's key and not its size, as it did: it judges the whole
/// golden file with that fill resized and prints another rate than the golden one. A judge that
/// read the flags and held the file to no tape would exit 0 for each refused file.
#[test]
fn the_roles_form_takes_one_file_of_a_span_and_the_plain_form_refuses_it_as_before() {
    let scratch = Bench::new();
    let workload = path("workload.json");
    let first = scratch.file(
        "first",
        golden_of_roles(&["saturation", "restart", "refill"], 0).as_bytes(),
    );
    let emptied = ["load", "saturation", "restart", "refill"];
    let second = scratch.file("second", golden_of_roles(&emptied, 2).as_bytes());
    let whole = path("samples.jsonl");
    let over = |samples: &str, extra: &[&str]| {
        let mut args = vec!["samples", "--workload", &workload, "--samples", samples];
        args.extend(extra);
        let run = judge(&args);
        let printed = String::from_utf8(run.stdout.clone()).expect("UTF-8");
        (run.status.code(), printed, stderr(&run))
    };
    let measures = String::from_utf8(read(&golden("measures.txt"))).expect("UTF-8");
    let rate = measures
        .lines()
        .find(|line| line.contains("fill-throughput"));
    let rate = format!("{}\n", rate.expect("the golden rate line"));
    let (code, printed, said) = over(&first, &["--roles", "load,steady", "--shift", "0"]);
    assert_eq!((code, printed), (Some(0), rate.clone()), "{said}");
    for unheld in [
        "restart",
        "refill",
        "saturation",
        "first-recovered-hit",
        "hit-throughput",
    ] {
        assert!(!said.contains(unheld), "{unheld}: {said}");
    }
    assert!(
        said.contains("phase steady: 1 refused and 0 error rows"),
        "{said}"
    );
    let (code, printed, said) = over(&second, &["--roles", "steady", "--shift", "2"]);
    assert_eq!((code, printed), (Some(0), String::new()), "{said}");
    let (code, printed, _) = over(&second, &["--gets", "--roles", "steady", "--shift", "2"]);
    assert_eq!(code, Some(0));
    assert!(printed.contains(r#"GETS {"phase": "steady", "gets": 6, "refused": 0, "error": 0}"#));

    let smaller = |text: String| text.replacen(",1048576,", ",4096,", 1);
    let resized = smaller(golden_of_roles(&["saturation", "restart", "refill"], 0));
    let resized = scratch.file("resized", resized.as_bytes());
    let refused: [(&str, &[&str], &str); 9] = [
        (
            &resized,
            &["--roles", "load,steady", "--shift", "0"],
            "line 3: states another body size than the class of its tape's key holds",
        ),
        (
            &second,
            &["--roles", "steady", "--shift", "18446744073709551615"],
            "the shift raises key 9 of the tape's steady misses past the largest key",
        ),
        (
            &first,
            &[],
            "phase restart: row 0 of the tape's open section, of key 4, is missing",
        ),
        (
            &second,
            &[],
            "phase load: row 0 of the tape's load section, of key 0, is missing",
        ),
        (
            &second,
            &["--roles", "steady", "--shift", "0"],
            "line 6: is no row that its phase takes of the tape",
        ),
        (
            &second,
            &["--roles", "steady", "--shift", "3"],
            "line 6: is no row that its phase takes of the tape",
        ),
        (
            &second,
            &["--roles", "load,steady", "--shift", "2"],
            "phase load: row 0 of the tape's load section, of key 0, is missing",
        ),
        (
            &first,
            &["--roles", "steady", "--shift", "0"],
            "line 3: is a row of a phase that the file's roles do not name",
        ),
        (
            &whole,
            &["--roles", "load,steady", "--shift", "0"],
            "is a row of a phase that the file's roles do not name",
        ),
    ];
    for (samples, extra, reason) in refused {
        let (code, printed, said) = over(samples, extra);
        assert_eq!(
            (code, printed),
            (Some(1), String::new()),
            "{extra:?}: {said}"
        );
        assert!(said.contains(reason), "{extra:?}: {said}");
    }
    // The form without roles holds a row's key and not its size, as it did: the whole golden file
    // with its first fill resized is judged, and its rate is another than the golden one.
    let golden_text = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let unheld = scratch.file("unheld", smaller(golden_text).as_bytes());
    let (code, printed, said) = over(&unheld, &[]);
    assert_eq!(code, Some(0), "{said}");
    assert!(
        printed.contains("fill-throughput") && !printed.contains(rate.trim_end()),
        "{printed}"
    );
    let targets = whole.clone();
    let faults: [(&[&str], &str); 8] = [
        (&["--shift", "0"], "--shift stands beside --roles alone"),
        (&["--roles", "load,steady"], "--shift is missing"),
        (
            &[
                "--roles",
                "load,steady",
                "--shift",
                "0",
                "--targets",
                &targets,
            ],
            "--roles stands with no --targets",
        ),
        (
            &["--roles", "steady,load", "--shift", "0"],
            "--roles takes load, steady or load,steady, and reads \"steady,load\"",
        ),
        (
            &["--roles", "restart", "--shift", "0"],
            "--roles takes load, steady or load,steady, and reads \"restart\"",
        ),
        (
            &["--roles", "steady", "--shift", "02"],
            "--shift takes a whole number",
        ),
        (
            &["--roles", "steady", "--shift", "+2"],
            "--shift takes a whole number",
        ),
        (
            &["--roles", "load", "--shift", "1"],
            "--shift above 0 stands beside the role steady alone",
        ),
    ];
    for (extra, reason) in faults {
        let (code, printed, said) = over(&first, extra);
        assert_eq!(
            (code, printed),
            (Some(2), String::new()),
            "{extra:?}: {said}"
        );
        assert!(said.contains(reason), "{extra:?}: {said}");
        let usage =
            "measure-judge samples --workload FILE --samples FILE --roles ROLES --shift N [--gets]";
        assert!(said.contains(usage), "{extra:?}: {said}");
    }
}

/// One get of the golden file's steady that ended `mismatched` refuses the file: exit 1, no line
/// on standard output, and a refusal that names the phase and the count. The same get written
/// `error` is judged and counted.
#[test]
fn a_samples_file_with_a_mismatched_get_in_steady_is_refused_for_the_mismatch_with_no_line() {
    let scratch = Bench::new();
    let golden_samples = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let hit = "[7000000,7000004,7000284,\"get\",0,1048576,\"hit\"]\n";
    assert_eq!(golden_samples.matches(hit).count(), 1);
    let workload = path("workload.json");
    let written = |name: &str, word: &str| {
        let row = hit.replace("\"hit\"", &format!("\"{word}\""));
        scratch.file(name, golden_samples.replacen(hit, &row, 1).as_bytes())
    };
    let file = written("mismatched.jsonl", "mismatched");
    for flag in [&[][..], &["--gets"]] {
        let mut args = vec!["samples", "--workload", &workload, "--samples", &file];
        args.extend(flag);
        let run = judge(&args);
        assert_eq!(run.status.code(), Some(1), "{flag:?}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{flag:?}");
        let text = stderr(&run);
        assert!(
            text.contains("1 of the gets of phase steady ended mismatched: "),
            "{flag:?}: {text}"
        );
    }
    let file = written("error.jsonl", "error");
    let args = [
        "samples",
        "--workload",
        &workload,
        "--samples",
        &file,
        "--gets",
    ];
    let run = judge(&args);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let steady = "GETS {\"phase\": \"steady\", \"gets\": 6, \"refused\": 0, \"error\": 1}\n";
    assert!(opening_with(&run, "GETS ").contains(steady));
}

#[test]
fn refused_and_error_gets_print_the_golden_measure_lines_alone_and_their_counts_under_the_flag() {
    let scratch = Bench::new();
    let golden_samples = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let saturation_end = "{\"phase\":\"saturation\",\"end_us\":9100000}\n";
    let missed = "[7666666,7666670,7666950,\"get\",9,1048576,\"miss\"]\n\
                  [7666666,7666960,7667010,\"fill\",9,1048576,\"refused\"]\n";
    let steady = "[7666666,7666670,7666950,\"get\",9,1048576,\"refused\"]\n";
    let saturation: String = [(7, "refused"), (2, "refused"), (5, "error")]
        .iter()
        .map(|(key, word)| format!("[9000000,9000000,9000010,\"get\",{key},1048576,\"{word}\"]\n"))
        .collect();
    let late = [
        (
            "[11533383,11533387,11533667,\"get\",5,1048576,\"hit\"]\n",
            "refused",
        ),
        (
            "[11866716,11866720,11867000,\"get\",1,1048576,\"hit\"]\n",
            "error",
        ),
    ];
    let mut failed = golden_samples.clone();
    assert_eq!(failed.matches(saturation_end).count(), 1);
    failed = failed.replacen(saturation_end, &format!("{saturation}{saturation_end}"), 1);
    assert_eq!(failed.matches(missed).count(), 1);
    failed = failed.replacen(missed, steady, 1);
    for (row, word) in late {
        assert_eq!(failed.matches(row).count(), 1, "{row}");
        failed = failed.replacen(row, &row.replace("hit", word), 1);
    }
    let read_back = Samples::read(failed.as_bytes()).expect("the file with failed gets reads");
    let file = scratch.file("failed.jsonl", failed.as_bytes());
    let workload = path("workload.json");
    let plain = judge(&["samples", "--workload", &workload, "--samples", &file]);
    assert_eq!(plain.status.code(), Some(0), "{}", stderr(&plain));
    assert_eq!(plain.stdout, read(&golden("measures.txt")));
    let run = judge(&[
        "samples",
        "--workload",
        &workload,
        "--samples",
        &file,
        "--gets",
    ]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let measures = String::from_utf8(read(&golden("measures.txt"))).expect("UTF-8");
    assert_eq!(opening_with(&run, "MEASURE "), measures);
    let gets = GOLDEN_GETS
        .replace(
            r#""steady", "gets": 6, "refused": 0, "error": 0}"#,
            r#""steady", "gets": 6, "refused": 1, "error": 0}"#,
        )
        .replace(
            r#""saturation", "gets": 10, "refused": 1, "error": 0}"#,
            r#""saturation", "gets": 13, "refused": 3, "error": 1}"#,
        )
        .replace(
            r#""restart", "gets": 9, "refused": 0, "error": 1}"#,
            r#""restart", "gets": 9, "refused": 1, "error": 2}"#,
        );
    assert_eq!(gets.matches(", \"refused\": 1, ").count(), 2, "{gets}");
    assert_ne!(gets, GOLDEN_GETS);
    assert_eq!(opening_with(&run, "GETS "), gets);
    assert_eq!(counted_gets(&read_back), gets);
    let printed = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    assert_eq!(printed, format!("{measures}{gets}"));
}

/// A file whose gets all ended `hit` or `miss` prints 0 for `refused` and `error` in each of its
/// five lines, behind the `MEASURE` lines of the golden file with its two failed gets written as
/// misses. Both rows still count toward `gets`; the `refused` and `error` counts each drop by one.
#[test]
fn a_samples_file_with_no_refused_or_error_get_prints_counts_of_0() {
    let scratch = Bench::new();
    let golden_samples = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let refused = "[8350000,8350000,8500000,\"get\",2,1048576,\"refused\"]\n";
    let error = "[11200050,11200054,11200334,\"get\",4,1048576,\"error\"]\n";
    let mut clean = golden_samples.clone();
    for (row, word) in [(refused, "refused"), (error, "error")] {
        assert_eq!(clean.matches(row).count(), 1, "{row}");
        clean = clean.replacen(row, &row.replace(word, "miss"), 1);
    }
    let file = scratch.file("clean.jsonl", clean.as_bytes());
    let run = judge(&[
        "samples",
        "--workload",
        &path("workload.json"),
        "--samples",
        &file,
        "--gets",
    ]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let gets = opening_with(&run, "GETS ");
    assert_eq!(gets.lines().count(), 5);
    for line in gets.lines() {
        assert!(line.ends_with(", \"refused\": 0, \"error\": 0}"), "{line}");
    }
    let expected = GOLDEN_GETS
        .replace(
            "\"gets\": 10, \"refused\": 1",
            "\"gets\": 10, \"refused\": 0",
        )
        .replace(
            "\"gets\": 9, \"refused\": 0, \"error\": 1",
            "\"gets\": 9, \"refused\": 0, \"error\": 0",
        );
    assert_eq!(gets, expected);
    let measures = String::from_utf8(read(&golden("measures.txt"))).expect("UTF-8");
    assert_eq!(opening_with(&run, "MEASURE "), measures);
}

/// The usage text names the `GETS` line, its three counts and the refusal of a mismatched get.
#[test]
fn the_usage_text_states_the_gets_line_and_the_refusal_of_a_mismatched_get() {
    let text = manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    for stated in [
        "usage: measure-judge samples --workload FILE --samples FILE [--targets FILE] [--gets]",
        "measure-judge samples --workload FILE --samples FILE --roles ROLES --shift N [--gets]",
        "With --roles and --shift it takes one file of a run that writes a file a span",
        "Each phase that ROLES names is held to the tape by the rule of the form without --roles, with N added to the key of each steady miss, and each other phase to no row",
        "--roles stands with --shift and with no --targets; the form without it refuses every file that it refused before.",
        "With --gets, measure-judge samples prints, behind its MEASURE lines, one line for each of the five phases",
        r#"GETS {"phase": "PHASE", "gets": N, "refused": N, "error": N}"#,
        "The five lines are printed with or without --targets",
        "Without --gets the standard output holds MEASURE lines alone",
        "A samples file in which a GET ended mismatched is refused with exit 1 and no line, with or without --gets",
        "there an error GET may be a completed read of other bytes",
        "makes origin-load a line: it reads 0 where the span holds no fill",
    ] {
        assert!(flat.contains(stated), "{stated}: {text}");
    }
}

#[test]
fn the_made_fio_output_gives_the_seven_golden_raw_lines() {
    let (workload, output) = (path("workload.json"), path("fio.json"));
    let run = judge(&["fio", "--workload", &workload, "--output", &output]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("raw-measures.txt")));
    let lines = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    assert_eq!(lines.lines().count(), 7);
    assert!(
        lines
            .lines()
            .all(|line| line.starts_with("MEASURE {\"target\": \"made.raw-"))
    );
}

#[test]
fn a_flushed_fio_run_of_a_mixed_split_gives_its_seven_raw_lines() {
    let scratch = Bench::new();
    let workload = scratch.file("flush-mixed.json", flushed_mixed_text().as_bytes());
    let output = path("fio-flush-mixed.out");
    let run = judge(&["fio", "--workload", &workload, "--output", &output]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("raw-measures-flush-mixed.txt")));
    let job = tool(&["fio-job", "--workload", &workload]);
    assert_eq!(job.status.code(), Some(0), "{}", stderr(&job));
    assert_eq!(job.stdout, read(&golden("job-flush-mixed.fio")));
    let job = String::from_utf8(job.stdout).expect("UTF-8");
    assert_eq!(job.matches("bs_unaligned=1\n").count(), 2);
    assert_eq!(job.matches("\nsync=dsync\n").count(), 2);
    assert_eq!(job.matches("\nfsync=1\nend_fsync=1\n").count(), 1);
    assert_eq!(job.matches("group_reporting=1\n").count(), 4);
    assert_eq!(job.matches("\n\n[").count(), 7);
}

#[test]
fn fio_job_prints_the_golden_job_file_of_the_made_workload() {
    let workload = path("workload.json");
    let run = tool(&["fio-job", "--workload", &workload]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("job.fio")));
    let text = String::from_utf8(run.stdout).expect("UTF-8");
    assert!(!text.contains("filename") && !text.contains("size="));
}

#[test]
fn fio_job_prints_the_golden_job_file_of_the_ebs_workload() {
    sealed_job_is_the_ebs_golden("ebs");
}

#[test]
fn fio_job_prints_the_ebs_workload_s_golden_job_file_for_the_nvme_workload() {
    sealed_job_is_the_ebs_golden("nvme");
}

fn sealed_job_is_the_ebs_golden(kind: &str) {
    let name = format!("../../verification/measurement/targets/workload-{kind}.json");
    let sealed = package().join(name);
    let read_kind = Workload::read(&read(&sealed)).expect("the sealed workload reads");
    assert_eq!(read_kind.kind(), kind);
    let workload = sealed.to_str().expect("UTF-8");
    let run = tool(&["fio-job", "--workload", workload]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let held = String::from_utf8(read(&golden("job-ebs.fio"))).expect("UTF-8");
    let stamp = "description=workload_sha256=";
    let named = held.lines().find_map(|line| line.strip_prefix(stamp));
    let named = named.expect("a job of the golden file names a digest");
    let expected = held.replace(named, &hexdigest(&read(&sealed)));
    assert_eq!(String::from_utf8(run.stdout).expect("UTF-8"), expected);
}

#[test]
fn the_hdd_workload_file_holds_the_figures_its_rules_file_states() {
    let targets = package().join("../../verification/measurement/targets");
    let workload = |kind: &str| {
        let bytes = read(&targets.join(format!("workload-{kind}.json")));
        Workload::read(&bytes).unwrap_or_else(|refusal| panic!("{kind}: {refusal}"))
    };
    let (hdd, ebs) = (workload("hdd"), workload("ebs"));
    let rules = String::from_utf8(read(&targets.join("value-rules-raw.md"))).expect("UTF-8");
    let figure = |ahead: &str| -> u64 {
        let behind = rules.split_once(ahead).map(|(_, behind)| behind);
        let behind = behind.unwrap_or_else(|| panic!("the rules file holds no: {ahead}"));
        let written = |c: &char| c.is_ascii_digit() || *c == ',';
        let digits: String = (behind.chars().take_while(written))
            .filter(char::is_ascii_digit)
            .collect();
        digits
            .parse()
            .unwrap_or_else(|_| panic!("no figure behind: {ahead}"))
    };

    let population =
        figure("The `hdd` workload file holds the figure the rule gives at the measured W, ");
    assert_eq!(hdd.population_objects(), population);
    let writes = figure("so W is ");
    assert!(rules.contains("so W is 31,501 writes over 60.015 s"));
    let objects = 3_600 * writes * 2_000 / (60_015 * 9);
    assert_eq!(
        (objects, objects / 10_000 * 10_000),
        (419_908, population),
        "the objects that 3,600 s hold at 4.5 writes an object and {writes} writes in 60.015 s, and the largest multiple of 10,000 at or below them"
    );
    assert!(population <= ebs.population_objects());

    let cap =
        figure("- `durations.refill_cap_s`: `nvme` takes the `ebs` figure, 1,800. On `hdd` it is ");
    assert_eq!((hdd.refill_cap_s(), cap), (cap, 3_600 * 3 / 2));
    let rate =
        figure("The `hdd` workload file holds the figure the rule gives at the measured rates, ");
    assert_eq!(hdd.requests_per_second(), rate);
    assert!(rules.contains("The slower cell decides: half of 145.888 is 72.944"));
    assert_eq!(rate, 72 / 10 * 10, "72.944 rounded down to a ten");
    let span = figure("- `volume_gib`: both kinds take the `ebs` figure, ");
    assert_eq!((hdd.volume_gib(), ebs.volume_gib()), (span, span));

    let own = "the `hdd` workload file differs from the `ebs` file in `population_objects` and `durations.refill_cap_s` as well as in `kind`, `inputs`, `requests_per_second` and `raw_flush`, and holds the `ebs` file's sizes, weights, `volume_gib`, `concurrency`, `miss_share`, other durations and seeds.";
    assert!(rules.contains(own), "the rules file states: {own}");
    assert_eq!(hdd.kind(), "hdd");
    assert_eq!((hdd.raw_flush(), ebs.raw_flush()), (true, false));
    assert_eq!(hdd.object_bytes(), ebs.object_bytes());
    assert_eq!(hdd.metadata_bytes(), ebs.metadata_bytes());
    assert_eq!(hdd.weights(), ebs.weights());
    assert_eq!(hdd.large_object_bytes(), ebs.large_object_bytes());
    assert_eq!(hdd.concurrency(), ebs.concurrency());
    assert_eq!(hdd.miss_share(), ebs.miss_share());
    assert_eq!(
        (hdd.steady_s(), hdd.saturation_s(), hdd.restart_span_s()),
        (ebs.steady_s(), ebs.saturation_s(), ebs.restart_span_s())
    );
    assert_eq!(hdd.seeds(), ebs.seeds());
}

#[test]
fn fio_job_prints_the_golden_flushed_job_file_where_raw_flush_is_true() {
    let scratch = Bench::new();
    let made = String::from_utf8(read(&golden("workload.json"))).expect("UTF-8");
    let flushed = made.replacen("\"raw_flush\": false", "\"raw_flush\": true", 1);
    assert_ne!(made, flushed);
    let workload = scratch.file("flush.json", flushed.as_bytes());
    let run = tool(&["fio-job", "--workload", &workload]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("job-flush.fio")));
    let plain = String::from_utf8(read(&golden("job.fio"))).expect("UTF-8");
    let with = String::from_utf8(run.stdout).expect("UTF-8");
    let syncs: Vec<&str> = with.lines().filter(|line| line.contains("sync=")).collect();
    assert_eq!(syncs, ["sync=dsync", "fsync=1", "end_fsync=1"]);
    assert_eq!(with.matches("iodepth=1\n").count(), 2);
    let digest = |text: &str| {
        let workload = Workload::read(text.as_bytes()).expect("the workload reads");
        workload.sha256().to_owned()
    };
    let stamp = format!("description=workload_sha256={}\n", digest(&flushed));
    assert_eq!(with.matches(&stamp).count(), 6);
    let unflushed = with
        .replace("\nfsync=1\nend_fsync=1\n", "\n")
        .replace("\nsync=dsync\n", "\n")
        .replacen("iodepth=1\n", "iodepth=2\n", 2)
        .replace(&digest(&flushed), &digest(&made));
    assert_eq!(unflushed, plain);
}

const RATE_KEYS: [&str; 5] = ["rate", "rate_iops", "rate_min", "ratemin", "rate_iops_min"];
const SYNC_KEYS: [&str; 5] = [
    "fsync",
    "fdatasync",
    "sync_file_range",
    "end_fsync",
    "fsync_on_close",
];

type Section<'a> = (&'a str, Vec<(&'a str, &'a str)>);

fn sections(job_file: &str) -> Vec<Section<'_>> {
    let mut sections = Vec::new();
    for section in job_file.split("\n\n") {
        let mut lines = section.lines();
        let job = lines.next().expect("a section opens with its job's name");
        let options = lines.map(|line| {
            let (key, value) = line.split_once('=').expect("an option is key=value");
            (key.trim_ascii(), value.trim_ascii())
        });
        sections.push((job, options.collect()));
    }
    sections
}

fn holding<'a>(sections: &[Section<'a>], keys: &[&str]) -> Vec<&'a str> {
    let mut jobs = Vec::new();
    for (job, options) in sections {
        if options.iter().any(|(key, _)| keys.contains(key)) {
            jobs.push(*job);
        }
    }
    jobs
}

fn rated_and_syncing<'a>(sections: &[Section<'a>]) -> Vec<&'a str> {
    let syncing = holding(sections, &SYNC_KEYS);
    let mut both = holding(sections, &RATE_KEYS);
    both.retain(|job| syncing.contains(job));
    both
}

#[test]
fn no_job_of_a_flushed_job_file_holds_a_rate_together_with_an_option_that_issues_a_sync_request() {
    let scratch = Bench::new();
    let made = String::from_utf8(read(&golden("workload.json"))).expect("UTF-8");
    let flushed = made.replacen("\"raw_flush\": false", "\"raw_flush\": true", 1);
    assert_ne!(made, flushed);
    let one: (&[&str], &[&str]) = (&["[read]", "[read-large]", "[write]"], &["[write]"]);
    let several: (&[&str], &[&str]) = (
        &[
            "[read]",
            "[read-12288]",
            "[read-large]",
            "[write]",
            "[write-12288]",
        ],
        &["[write]", "[write-12288]"],
    );
    for (name, text, (paced, written)) in [
        ("one-size.json", flushed, one),
        ("mixed.json", flushed_mixed_text(), several),
    ] {
        let workload = scratch.file(name, text.as_bytes());
        let run = tool(&["fio-job", "--workload", &workload]);
        assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
        let job_file = String::from_utf8(run.stdout).expect("UTF-8");
        let listed = sections(&job_file);
        let both = rated_and_syncing(&listed);
        assert!(
            both.is_empty(),
            "{name}: {both:?} hold a rate together with a sync option"
        );
        let rated = holding(&listed, &RATE_KEYS);
        assert_eq!(rated, paced, "{name}");
        assert_eq!(holding(&listed, &SYNC_KEYS), ["[write-rate]"], "{name}");
        let mut opened_dsync = Vec::new();
        for (job, options) in &listed {
            if options.contains(&("sync", "dsync")) {
                assert!(options.contains(&("direct", "1")), "{name}: {job}");
                assert!(options.contains(&("iodepth", "1")), "{name}: {job}");
                opened_dsync.push(*job);
            }
        }
        assert_eq!(opened_dsync, written, "{name}");
    }
}

#[test]
fn a_section_that_holds_a_rate_key_and_a_sync_key_is_read_as_rated_and_syncing_by_each_key() {
    let job_file = String::from_utf8(read(&golden("job-flush.fio"))).expect("UTF-8");
    assert!(rated_and_syncing(&sections(&job_file)).is_empty());
    let (dsync, fsync) = ("\nsync=dsync\n", "\nfsync=1\n");
    // These lists stand apart from `RATE_KEYS` and `SYNC_KEYS`, so a key dropped from a
    // constant fails here.
    let rates = ["rate", "rate_iops", "rate_min", "ratemin", "rate_iops_min"];
    let syncs = [
        "fsync",
        "fdatasync",
        "sync_file_range",
        "end_fsync",
        "fsync_on_close",
    ];
    for (at, keys, job) in [(fsync, rates, "[write-rate]"), (dsync, syncs, "[write]")] {
        assert_eq!(job_file.matches(at).count(), 1, "{at:?}");
        for key in keys {
            for value in ["0", "1", "1k", ",500k"] {
                let added = job_file.replacen(at, &format!("\n{key}={value}{at}"), 1);
                assert_eq!(rated_and_syncing(&sections(&added)), [job], "{key}={value}");
            }
        }
    }
    let padded = job_file.replacen(dsync, "\n  fsync = 1\nsync=dsync\n", 1);
    assert_eq!(
        rated_and_syncing(&sections(&padded)),
        ["[write]"],
        "a sync key with blanks around it, which fio strips"
    );
}

#[test]
fn an_fio_output_of_another_workload_files_job_file_is_refused_with_no_line() {
    let scratch = Bench::new();
    let made = String::from_utf8(read(&golden("workload.json"))).expect("UTF-8");
    let other = made.replacen("\"kind\": \"made\"", "\"kind\": \"other\"", 1);
    assert_ne!(made, other);
    let workload = scratch.file("other.json", other.as_bytes());
    let run = judge(&[
        "fio",
        "--workload",
        &workload,
        "--output",
        &path("fio.json"),
    ]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    let other_sha256 = Workload::read(other.as_bytes()).expect("the workload reads");
    let reason = format!(
        "job prefill: its options are not the job file's: at the first that differs the job file \
         gives description=workload_sha256={} and the output gives \
         description=workload_sha256={}\n",
        other_sha256.sha256(),
        golden_workload().sha256(),
    );
    assert!(stderr(&run).ends_with(&reason), "{}", stderr(&run));
    let own = String::from_utf8(read(&golden("fio.json"))).expect("UTF-8");
    let own = own.replace(
        golden_workload().sha256(),
        Workload::read(other.as_bytes())
            .expect("the workload reads")
            .sha256(),
    );
    let output = scratch.file("other-fio.json", own.as_bytes());
    let run = judge(&["fio", "--workload", &workload, "--output", &output]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let lines = String::from_utf8(run.stdout).expect("UTF-8");
    assert_eq!(
        lines.matches("MEASURE {\"target\": \"other.raw-").count(),
        7
    );
}

#[test]
fn a_targets_file_with_two_rows_gives_two_lines_and_one_with_none_gives_none() {
    let scratch = Bench::new();
    let two = r#"{"kind": "made", "targets": [
        {"id": "made.origin-load"}, {"id": "made.hit-throughput"}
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
    let flagged = samples(&["--targets", &two, "--gets"]);
    assert_eq!(flagged.status.code(), Some(0), "{}", stderr(&flagged));
    let printed = String::from_utf8(flagged.stdout.clone()).expect("UTF-8");
    assert_eq!(printed, format!("{lines}{GOLDEN_GETS}"));
    let empty = scratch.file("empty.json", br#"{"kind": "made", "targets": []}"#);
    let run = samples(&["--targets", &empty]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    let flagged = samples(&["--gets", "--targets", &empty]);
    assert_eq!(flagged.status.code(), Some(0), "{}", stderr(&flagged));
    assert_eq!(flagged.stdout, GOLDEN_GETS.as_bytes());
}

#[test]
fn a_row_under_id_with_ten_members_is_judged_and_the_same_row_holding_target_is_refused() {
    let scratch = Bench::new();
    let keyed = r#"{"kind": "made", "targets": [{
        "id": "made.origin-load", "measure": "origin-load", "unit": "requests",
        "direction": "below", "value": 2, "noise_floor": 0.5, "runs": 5,
        "rule": "median", "controlled_by": "cache",
        "evidence": [{"record": "runs.jsonl", "id": "r001"}]
    }]}"#;
    let file = scratch.file("keyed.json", keyed.as_bytes());
    let run = samples(&["--targets", &file]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let golden_lines = String::from_utf8(read(&golden("measures.txt"))).expect("UTF-8");
    let origin_load = golden_lines
        .lines()
        .find(|line| line.starts_with("MEASURE {\"target\": \"made.origin-load\""))
        .expect("the golden lines hold origin-load");
    let lines = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    assert_eq!(lines, format!("{origin_load}\n"));
    assert!(stderr(&run).contains("\"made.refill-time\": left out"));
    let renamed = keyed.replacen("\"id\":", "\"target\":", 1);
    assert_ne!(renamed, keyed);
    let both = keyed.replacen("\"id\":", "\"target\": \"made.refill-time\", \"id\":", 1);
    assert_ne!(both, keyed);
    for (name, text) in [("renamed.json", renamed), ("both.json", both)] {
        let file = scratch.file(name, text.as_bytes());
        let run = samples(&["--targets", &file]);
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{name}");
        let text = stderr(&run);
        assert!(
            text.contains("targets[0].target: the key is retired; a row names itself under id"),
            "{name}: {text}"
        );
    }
}

#[test]
fn a_target_the_word_does_not_compute_is_passed_over() {
    let scratch = Bench::new();
    let mixed = r#"{"kind": "made", "targets": [
        {"id": "made.origin-load"}, {"id": "made.raw-read-p50"}
    ]}"#;
    let mixed = scratch.file("mixed.json", mixed.as_bytes());
    let run = samples(&["--targets", &mixed]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let lines = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    assert_eq!(lines.lines().count(), 1);
    assert!(lines.starts_with("MEASURE {\"target\": \"made.origin-load\""));
    assert!(!stderr(&run).contains("made.raw-"), "{}", stderr(&run));
    let workload = path("workload.json");
    let bytes = named_output(HELD);
    let output = scratch.file("fio.json", bytes.as_bytes());
    let receipt = made_receipt(&read(&golden("job.fio")), HELD, bytes.as_bytes());
    let receipt = scratch.file("fio.receipt", receipt.as_bytes());
    let args = [
        "fio",
        "--workload",
        &workload,
        "--output",
        &output,
        "--receipt",
        &receipt,
        "--targets",
        &mixed,
    ];
    let run = judge(&args);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let lines = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    assert_eq!(lines.lines().count(), 1);
    assert!(lines.starts_with("MEASURE {\"target\": \"made.raw-read-p50\""));
    let text = stderr(&run);
    assert!(text.contains("\"made.raw-read-p90\": left out"), "{text}");
    assert!(!text.contains("made.refill-time"), "{text}");
}

#[test]
fn fio_job_to_a_pipe_with_no_reader_exits_3() {
    let writer = super::unread_pipe();
    let workload = path("workload.json");
    let run = super::command(&["fio-job", "--workload", &workload])
        .stdout(std::process::Stdio::from(writer))
        .output()
        .expect("the binary starts");
    assert_eq!(run.status.code(), Some(3));
    assert!(stderr(&run).contains("not written whole"));
}

#[test]
fn a_refused_input_exits_1_with_no_line() {
    let scratch = Bench::new();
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
        br#"{"kind": "made", "targets": [{"id": "made.x"}]}"#,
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
            judge(&[
                "fio",
                "--workload",
                &workload,
                "--output",
                &path("samples.jsonl"),
            ]),
            "bytes behind",
        ),
        (
            judge(&["fio", "--workload", &workload, "--output", "/dev/null"]),
            "no regular file",
        ),
        (
            judge(&["samples", "--workload", &workload, "--samples", "/dev/null"]),
            "no regular file",
        ),
        (
            judge(&[
                "samples",
                "--workload",
                &workload,
                "--samples",
                "/proc/self/status",
            ]),
            "\"/proc/self/status\": the file yields more bytes than the length it reported",
        ),
    ];
    for (at, (run, reason)) in cases.iter().enumerate() {
        assert_eq!(run.status.code(), Some(1), "case {at}: {}", stderr(run));
        assert!(run.stdout.is_empty(), "case {at}");
        assert!(stderr(run).contains(reason), "case {at}: {}", stderr(run));
    }
}

#[test]
fn the_samples_word_refuses_a_file_whose_rows_differ_from_its_tape_and_names_the_first() {
    let scratch = Bench::new();
    let golden_samples = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let lines: Vec<&str> = golden_samples.lines().collect();
    let row = |number: usize, text: &str| {
        assert_eq!(lines[number - 1], text, "line {number} of the golden file");
        number
    };
    let steady_get = row(16, "[6666666,6666670,6666950,\"get\",0,1048576,\"hit\"]");
    let first_get = row(13, "[6000000,6000004,6000284,\"get\",4,1048576,\"hit\"]");
    let steady_fill = row(15, "[6333333,6333627,6334517,\"fill\",8,1048576,\"acked\"]");
    let load_fill = row(5, "[5000890,5000890,5001780,\"fill\",2,1048576,\"acked\"]");
    let cycle_get = row(24, "[8100000,8100000,8350000,\"get\",1,1048576,\"hit\"]");
    let last_get = row(44, "[11866716,11866720,11867000,\"get\",1,1048576,\"hit\"]");
    let refill_refused = row(
        50,
        "[12400910,12400910,12400960,\"fill\",3,1048576,\"refused\"]",
    );
    let refill_acked = row(
        51,
        "[12400960,12400960,12401760,\"fill\",3,1048576,\"acked\"]",
    );
    let without = |numbers: &[usize]| -> Vec<String> {
        let kept = lines.iter().enumerate();
        kept.filter(|(at, _)| !numbers.contains(&(at + 1)))
            .map(|(_, line)| (*line).to_owned())
            .collect()
    };
    let replaced = |number: usize, text: &str| -> Vec<String> {
        let mut all = without(&[]);
        all[number - 1] = text.to_owned();
        all
    };
    let twice = {
        let mut all = without(&[]);
        all.insert(steady_get, lines[steady_get - 1].to_owned());
        all
    };
    let late = "[6000000,6400000,6400280,\"get\",4,1048576,\"hit\"]";
    let other_key = "[6666666,6666670,6666950,\"get\",1,1048576,\"hit\"]";
    let cases: Vec<(&str, Vec<String>, String)> = vec![
        (
            "missing",
            without(&[steady_get]),
            "phase steady: row 2 of the tape's open section, of key 0, is missing".to_owned(),
        ),
        (
            "twice",
            twice,
            "line 17: gives a row of the tape a second time; line 16 gives it first".to_owned(),
        ),
        (
            "order",
            replaced(first_get, late),
            "line 14: is out of the tape's order: it starts ahead of line 13, whose row stands \
             ahead of it on the tape"
                .to_owned(),
        ),
        (
            "untaped",
            replaced(steady_get, other_key),
            "line 16: is no row that its phase takes of the tape".to_owned(),
        ),
        (
            "unfilled",
            without(&[steady_fill]),
            "line 14: is a miss of steady with no fill, and a whole run fills each miss of steady"
                .to_owned(),
        ),
        (
            "load",
            without(&[load_fill]),
            "phase load: row 2 of the tape's load section, of key 2, is missing".to_owned(),
        ),
        (
            "cycle",
            without(&[cycle_get]),
            "line 24: holds key 7 where the tape's saturation section gives key 1: a row ahead \
             of it is missing, given twice or out of the tape's order"
                .to_owned(),
        ),
        (
            "restart",
            without(&[last_get]),
            "phase restart: row 8 of the tape's open section, of key 1, is missing".to_owned(),
        ),
        (
            "refill",
            without(&[refill_refused, refill_acked]),
            "phase refill: row 3 of the tape's load section, of key 3, is missing".to_owned(),
        ),
    ];
    let workload = path("workload.json");
    for (name, rows, reason) in cases {
        let text: String = rows.iter().map(|line| format!("{line}\n")).collect();
        Samples::read(text.as_bytes()).unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        let file = scratch.file(&format!("{name}.jsonl"), text.as_bytes());
        let run = judge(&["samples", "--workload", &workload, "--samples", &file]);
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{name}");
        let said = format!("measure-judge: {file:?}: {reason}\n");
        assert_eq!(stderr(&run), said, "{name}");
    }
    let whole = scratch.file("whole.jsonl", golden_samples.as_bytes());
    let run = judge(&["samples", "--workload", &workload, "--samples", &whole]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("measures.txt")));
}

#[test]
fn a_usage_fault_exits_2_and_states_the_limit_of_the_raw_figures() {
    let (workload, file) = (path("workload.json"), path("samples.jsonl"));
    let cases: [&[&str]; 10] = [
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
        &["fio", "--workload", &workload, "--output"],
        &["fio", "--workload", &workload, "--output", "--fio.json"],
        &["samples", "--workload", &workload, "--samples"],
    ];
    for args in cases {
        let run = judge(args);
        assert_eq!(run.status.code(), Some(2), "{args:?}");
        assert!(run.stdout.is_empty(), "{args:?}");
        let said = stderr(&run);
        let own = |at: &[usize]| {
            let stated: Vec<&str> = (at.iter())
                .filter_map(|at| USAGE_LINES.lines().nth(*at))
                .map(|line| &line[7..])
                .collect();
            Some(format!("usage: {}\n", stated.join("\n       ")))
        };
        let lines = match args.first() {
            Some(&"samples") => own(&[0, 1]),
            Some(&"fio") => own(&[2]),
            _ => Some(USAGE_LINES.to_owned()),
        };
        let (cause, usage) = said.split_once('\n').unwrap_or_default();
        assert!(cause.starts_with("measure-judge: "), "{args:?}: {said}");
        assert_eq!(Some(usage), lines.as_deref(), "{args:?}");
        let text = manual();
        assert!(text.starts_with(USAGE_LINES), "{text}");
        let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
        for sentence in [
            "intended issue of an operation that starts late",
            "holds no wait for a free slot of the queue depth",
            "fio reports it among a job's options and as its desc. measure-judge fio refuses an \
             output that reports another digest or none in either place",
            "write at requests_per_second times rates.miss_share",
            "its rate plus 1 percent and its slack",
            "The slack is two blocks of each size for a section of one job a size",
            "under raw_flush, a write-rate job that reports a count of syncs outside its count of \
             writes less one up to that count",
            "writes + floor(bytes / P) syncs",
            "the span's whole least blocks where every size is a multiple of the least size",
            "a section runs below its cap where the device is slower",
            "counted up to its seconds plus 1 ms",
            "a timed section of K jobs, K being 1 for a section of one job, whose job_runtime is \
             below K * (seconds * 1000 - 1) ms",
            "a timed side whose bytes do not fit its",
            "truncates the file it is given under --output. Each job of JOBFILE holds",
            "read-rate and write-rate hold bs_unaligned=1, and fio writes the line \
             'fio: bs_unaligned may not work with raw io' into that file once for each of them, \
             ahead of the JSON",
            "measure-judge fio reads past exactly those two lines, or past none, and refuses any \
             other text ahead of the JSON",
            "DEVICE and every directory of its path exist before fio starts: fio makes the missing \
             directories of the path, with mode 0700 less the bits that the process's umask \
             clears, before it fails on an absent file, and no option of the job file prevents \
             that.",
            "holds randseed=137, so a pass that begins again continues the draw",
            "a rate job whose side holds no bandwidth sample",
            "less than its rate less 1 percent and its slack",
            "the file that fio writes under --output in fio --filename='DEVICE' --size=BYTES \
             --output-format=json --output='FILE' 'JOBFILE' where BYTES is sizes.volume_gib * \
             2^30 in decimal digits and JOBFILE is the path of the file that holds the fio-job \
             text. That path stands with ./ ahead of it, or as an absolute path, \
             so that fio reads no option and no standard input in it. FILE stands with ./ ahead \
             of it, or as an absolute path, as JOBFILE does: measure-judge fio refuses a value of \
             its own --output that begins with two dashes.",
            "DEVICE is the word fio takes as its file name, and it names one path: each colon \
             of the path takes one added backslash right before it, also where the path already \
             holds a backslash there, and fio takes out the added one alone. The word \
             holds no colon without that backslash, no ';', '#' or control byte, no white space \
             at either end, and is not '-'. A '$' of DEVICE reaches fio as written: fio replaces \
             ${NAME} and the keywords $pagesize, $mb_memory and $ncpus in the values of a job \
             file, and DEVICE is a word of its command line. DEVICE is UTF-8: fio writes each byte of the word \
             into its JSON as it is, with one backslash added ahead of a backslash and a double \
             quote, and measure-judge fio refuses an output that is not UTF-8. \
             measure-judge fio refuses an output whose file name breaks these rules of form. It \
             checks that one name alone and no identity of the device behind it.",
            "The quotes are the single quotes of a POSIX shell (sh, bash, dash, zsh), in which \
             fio receives each quoted word byte for byte, a backslash of DEVICE included. In such \
             a shell a single quote inside a word is written as '\\'' (the quote closed, an \
             escaped quote, the quote opened again).",
            "no identity of the device behind it",
            "the job file makes no file at an absent path",
            "which can stand outside the same object's lat_ns.min and lat_ns.max by a histogram bucket",
            "which hold only windows in which a byte completed",
            "Under raw_flush every write job runs at depth 1.",
            "Each job of write, the rated section, holds sync=dsync: fio opens DEVICE with \
             O_DSYNC, and raw-write-p99 holds the write from before its submission until fio \
             reaps its O_DSYNC completion.",
            "durable only where three parties honor O_DSYNC: the file system, where DEVICE is a \
             regular file, the kernel's view of the device's write cache, and the storage \
             behind the device; measure-judge checks none of them",
            "What O_DSYNC asks of a block device follows what the kernel reads of the device's \
             queue, its write cache and whether it takes forced unit access: a write marked \
             forced unit access on a device with a volatile cache that takes the mark, a cache \
             flush behind the write on one that takes no such mark, or the write alone on a \
             device with no volatile cache.",
            "For write, measure-judge fio requires sync=dsync in the reported job options, \
             sync.total_ios=0 and sync.lat_ns.N=0. These count explicit fio sync requests and \
             their latency samples; the judge reads no other member of that side, and fio's \
             output holds no count of device flushes.",
            "write-rate, which holds no rate, holds fsync=1 and end_fsync=1: fio issues a sync \
             behind each write and reports each periodic one on the job's sync side. With fio \
             3.32 and libaio at depth 1 such a sync's lat_ns counts from the issue stamp taken \
             after the most recent write's io_submit returns until fio records the completion \
             after fsync returns. An end_fsync behind a last write that the deadline left \
             unsynced is neither counted nor timed there; its time stands in the write side's \
             runtime, and raw-write-rate holds the write and its sync.",
            "fio 3.32 times a read or a write from before it submits the request until it reaps \
             the completion.",
            "offsets past that take a smaller size of the split",
            "A timed write job of one size starts each block inside the span and begins its pass \
             again at the span's end, but fio holds a block's end to the length of DEVICE alone. \
             A size that divides the span ends each pass at the span's end; a size that leaves a \
             remainder can end the block behind a pass's whole blocks past the span on a longer \
             DEVICE. So fio-job and measure-judge fio refuse a split of several sizes in which \
             the write job of a size that leaves a remainder of the span could move the block \
             behind a pass's whole blocks in seconds * 1000 + 1 ms, the time in which fio issues \
             the job's requests, at its rate plus 1 percent and two blocks. The job moves whole \
             blocks, so a bound in bytes that ends inside that block is taken. The bound is an \
             estimate from the job's pacing: no write of a taken job ends past the span while \
             fio paces the job.",
            "fio 3.32 handles SIGUSR1, its status signal, and runs on: the signal ends the sleep \
             that paces a job, and fio issues the job's next request ahead of its due time, so \
             SIGUSR1 sent again and again lets such a job write the block that ends past the span \
             of a longer DEVICE. measure-judge fio-run starts fio with SIGUSR1 blocked; fio \
             changes no signal mask and its jobs inherit it, so the signal stays pending. A run \
             by hand starts fio with SIGUSR1 blocked as well, as in env --block-signal=USR1 fio \
             ... with the env of GNU coreutils 8.31 or later, or receives no SIGUSR1. SIGINT, \
             SIGTERM and SIGQUIT stay open: each ends the run, and a job that ends issues no \
             request. The C library's own signals are outside the mask: glibc unblocks its \
             signals 32 and 33 where fio starts its first thread and handles 33, and a signal 33 \
             from another process ends a pacing sleep as SIGUSR1 does. No status request sends \
             it; during a run no process sends fio or its jobs a signal other than one that ends \
             the run.",
            "One job's limit is seconds * 1000 + 1 ms with its driven side's longest request \
             (lat_ns.max), for write-rate under raw_flush the sync's longest latency as well, and \
             1 percent of its seconds.",
            "fio runs a final sync of end_fsync=1 where its last request was no sync",
            "behind a pass begun again whose first request the deadline cut off",
            "in no total_ios and no lat_ns, so the output holds no time of its own for it",
            "leaves room for such a sync and does not show one",
            "takes a further 1 percent of its seconds (seconds * 10 ms) as that sync's allowance",
            "The allowance is a cutoff of the judge and no measure of a flush",
            "a refused run prints no line",
            "a split block above 1/1024 of the span",
            "could hold more than 1 in 100 of a size the span's end forced",
            "a span above 2^63 - 1 bytes, the largest size fio reads, and a block above 2,147,418,112 bytes",
            "one block for a byte rate over one size, and one request for a rate in requests",
            "The under-rate bound refuses nothing where rate times seconds is below its slack",
            "or above K * (one job's limit - 1 ms); one whose side's runtime is 0, above its run \
             time plus 1 ms, or above one job's limit;",
            "a timed job whose driven side, or the sync side of write-rate under raw_flush, \
             reports a lat_ns whose min is above its max",
            "a side that reports a short or dropped transfer, or whose undriven side reports a request",
            "a prefill whose requests do not give the span in 1 MiB blocks",
            "a timed job whose driven side moved no request",
            "a count of latency samples other than its requests",
            "a job whose driven side lacks one of the three percentiles or holds them out of \
             order; a driven side of one latency sample holds one value in its three \
             percentiles; a sync side's percentiles are not judged;",
            "for a split a total other than a sum of exactly as many of the split's sizes as the \
             side has requests",
            "a split of three or more sizes whose table for the check of a byte total would hold \
             more than 4,194,304 entries",
            "The table holds (D - 1) * E + 1 entries",
            "That rule takes every split of two sizes.",
            "reports a lat_ns whose min is above its max, whose mean is more than 1 ns below its min \
             or more than 1 ns above its max",
            "or whose max is above N times the mean less N - 1 times the min",
            "a mean in another form than digits, a point and six digits is refused",
            "A latency maximum the judge uses as a grace is held to N times the mean less the \
             minimum above the minimum, so on a side of many samples a runtime can be stretched \
             inside that bound with three members of the summary changed; the check does not \
             authenticate an output",
            "its fio version reads exactly fio-3.32",
            "plus 1 ns a sample for the rounding of the mean, or whose min, mean or max is above 0 \
             where N is 0",
            "lat_ns.mean is read in the six decimals that fio prints",
            "whose undriven side reports a request or a latency sample",
            "a completion of 0 bytes is not told from fio's totals",
            "were measured on fio 3.32, and an output of another release is refused",
            "a sync or a sync latency sample where it holds no fsync",
            "a count of sync latency samples other than its syncs",
            "The job file writes the whole span of DEVICE, the prefill first; its data is lost.",
        ] {
            assert!(flat.contains(sentence), "{sentence}: {text}");
        }
        let command = "fio --filename='DEVICE' --size=BYTES --output-format=json --output='FILE' \
                       'JOBFILE'";
        let whole = |line: &str| line.strip_prefix("  ") == Some(command);
        assert!(
            text.split('\n').any(whole),
            "one line holds {command}: {text}"
        );
    }
    let run = tool(&["fio-job", "--workload", &workload, "--seed", "6"]);
    assert!(run.stdout.is_empty());
    assert_eq!(run.status.code(), Some(2));
    assert!(stderr(&run).contains("measure-tape fio-job --workload FILE"));
    let reserved = "The reservation of each input file's buffer is the one allocation whose \
                    refusal the tool detects, as exit 1.";
    let text = super::manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    assert!(flat.contains(reserved), "{text}");
    let text = manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    for sentence in [
        "Exit 0 once the lines are written whole.",
        "So is a file that yields more bytes than the length it reported, whether it grew or its \
         file system reports no length, and a file that yields fewer, as one cut between its status \
         and its read.",
        "Exit 3 where a write of the lines or the duplication of standard output returns an error",
        "These statuses hold for the faults the tool detects.",
        "an allocation the allocator refuses ends the process by a signal",
        "The reservations of an input file's buffer and of the table for a split's byte total are \
         the allocations whose refusal the tool detects, as exit 1.",
        "first-recovered-hit reads restart_span_s on its line",
    ] {
        assert!(flat.contains(sentence), "{sentence}: {text}");
    }
}

#[test]
fn the_usage_text_states_each_byte_limit() {
    let text = manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    for limit in [
        "A samples file is read up to 8 GiB, each of its lines up to 4,096 bytes",
        "a workload or targets file up to 1 MiB; a larger file or line is refused with exit 1",
        "an fio output up to 16 MiB",
    ] {
        assert!(flat.contains(limit), "{limit}: {text}");
    }
}

#[test]
fn the_usage_text_states_one_job_a_size_for_every_rated_section_of_several_sizes() {
    let text = manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    for rule in [
        "A rated section, read or write, of a split of several sizes is one job for each size",
        "fio paces a job of one size at rate / bs requests a second",
        "so a section of K sizes can hold K times that depth in flight, and under raw_flush K \
         writes at once",
        "fio reports such a section as one entry",
        "the description of the first job as desc, and the options of the last job",
        "A rated section of a split of one size is one job",
        "job_runtime - (K - 1) * (seconds * 1000 - 1) ms",
        "over its window, and one that moved less than its rate less 1 percent and its slack \
         over its seconds",
        "That slack is two requests for each size of a section of one job a size and one \
         request for one size",
        "one whose job_runtime is above K times the sum of that runtime and 1 percent of its \
         seconds",
        "whose requests (total_ios) are above its request cap plus 1 percent and its slack \
         over its window, or below its request cap less 1 percent and its slack over its seconds",
        "The rule holds a section's total: no single second's requests and no single size's",
        "a job_runtime that is the sum of their run times, a side's runtime that is the longest \
         of theirs",
        "the options of the section's other jobs are not in the output",
        "read-rate and write-rate run with no cap, one job each, which draws its sizes by the \
         split",
    ] {
        assert_eq!(flat.matches(rule).count(), 1, "{rule}: {text}");
    }
}

const FIO_RUN_USAGE: &str = "measure-judge fio-run collects an output that a targets file can take. In order, it reads \
    and fits the workload file as measure-judge fio does; takes the fio-job text and its \
    SHA-256; reads the process's mount list, /proc/self/mountinfo, twice, each read whole and up \
    to 1 MiB, and refuses the run where a read fails, the two reads differ, or the list is read \
    from a file off the procfs at /proc, longer than that, malformed, holds a mount id or a \
    parent id that is no canonical decimal number from 0 to 2147483647, holds one mount id in \
    two rows, or holds no mount of type \
    proc on the device of /proc; reads the running kernel's release, \
    /proc/sys/kernel/osrelease, up to 65 bytes, and refuses the run where the release is before \
    5.8, or where that name is unread, is read from a file off the procfs at /proc, is longer \
    than that or holds no \
    one line that opens with a decimal major and minor number; reads the status text of the \
    process, /proc/self/status, and refuses the run by the rules stated for it below; refuses a \
    --device, --fio, --job, --output \
    or --receipt whose resolution \
    passes through a mount of type proc in that list, where a --fio such as /proc/self/exe names \
    one executable in fio-run and another when /usr/bin/env resolves it for exec and a name \
    through /proc/PID/cwd or /proc/self/fd can \
    name one file at one step of fio-run and another at a later step, and one whose resolution \
    meets an existing directory or \
    file on a device that no row of that list names; opens --device once with no create, a block \
    device with \
    O_EXCL so that one mounted or held open exclusively is refused from that open to the last \
    read of its identity below, requires a block device or a regular file, and reads its device number, inode, \
    device type and file type through that descriptor; refuses a block device that holds fewer \
    bytes than the span, read by a seek to its end through that descriptor; refuses a path that \
    gives no DEVICE by the colon rule and the rules of form above; opens its own descriptor \
    directory, /proc/self/fd; opens the directory of --job, of --output and of --receipt once \
    each, as a path-only descriptor that it holds to its exit, and refuses one of the three that \
    ends in no file name, as a name with a slash at its end does; refuses where two \
    of --job, --output, --receipt and the name of --receipt with .part behind it name one file \
    of one directory, compared by the held directories' device and inode and the last name, or where one \
    of them exists, syncs the directory of --output and the directory of --receipt and refuses \
    the run where one of them is not synced, and makes --job with the fio-job text, --output \
    empty and the .part name, each by an exclusive create at mode 0644, which the kernel reduces \
    by the process's umask or, in a directory with a default ACL, sets from 0644 and that ACL in \
    the umask's place; reads the identity of --device by its name again directly ahead of fio's \
    start and refuses the run there, ahead of any write of fio's, where the name names another file than \
    the one it holds; starts /usr/bin/env --block-signal=USR1 with --fio, an absolute path \
    that holds no '=', and behind it exactly the arguments of the command above, in which \
    DEVICE, FILE and JOBFILE each read /proc/self/fd/0/N, N the number of the descriptor that \
    fio-run holds of --device, of the output and of the job file, so that fio \
    starts with SIGUSR1 blocked, standard input fio-run's descriptor directory and its standard output on the tool's \
    standard error, and waits for its exit with no timeout and no retry, so a caller bounds the \
    run; /usr/bin/env is the env of GNU coreutils 8.31 or later: it exits 125 where it fails \
    itself, as an env that does not take the option does, and fio-run reports that as fio's \
    status; reads the identity of \
    --device by its name once more and requires the first, holding the first descriptor open from the first read \
    to the last; requires that --output still names the file it made, which fio truncates and \
    writes, refuses it empty, syncs it and its directory and reads it under its 16 MiB bound \
    through the descriptor of its create; reads the identity of each of the three directories by \
    its path, its device and inode, and requires the held one's; and writes the receipt whole, syncs it and its \
    directory and exits 0. Behind its opens of the three directories fio-run makes, checks, \
    links and removes --job, --output, --receipt and the .part name as the last name in \
    the directory it holds, /proc/self/fd/D/NAME with D the number of that directory's \
    descriptor, and syncs that directory by /proc/self/fd/D. So a directory put at the path \
    behind that open gains no entry, loses none and \
    has no file written. Two looks read the name that the caller gave and decide no write: the \
    one that refuses a name that exists, and one more at --receipt ahead of fio's start. The \
    absence a run rests on is that of the exclusive creates and of the link, in the held \
    directories. A device's name or a directory's path that names another file or directory at \
    one of the reads above ends the run with both identities, no receipt and the .part name \
    removed. One that is unread there, and a device's name that names neither a block device nor a \
    regular file, ends it with that error in the identities' place. The removal is the one \
    stated below. The three directories are read last ahead of the receipt's write and link: a \
    directory replaced behind that read leaves the receipt in the directory that fio-run holds, \
    and fio-run puts none in the one at the path. A message names each name as the caller gave it. \
    --job and --output stand with ./ ahead of them or as absolute paths, \
    and --device, --fio, --job and --output are UTF-8. env starts --fio through execvp, which \
    hands a file that the kernel refuses with ENOEXEC to /bin/sh, so ahead of its creates \
    fio-run refuses a --fio that is absent or no regular file, reads up to the first 256 bytes \
    of the file and refuses one whose first line is neither the ELF magic nor a #! line with an \
    interpreter's name. The name starts at the first byte behind #! that is no space or tab \
    and stands ahead of a line feed or a NUL, and a file of 256 bytes or more with neither in \
    its first 256, the kernel's bound, holds a space or a tab behind the name's start. A --fio \
    whose open for reading fails with EACCES is started unread: /bin/sh runs with fio-run's \
    rights and cannot read that file either. The check reads those bytes alone and takes a file \
    that the kernel refuses \
    with ENOEXEC for a cause outside them, such as a script whose #! line names an interpreter \
    that is itself a text file with no #! line, or a text file that opens with the ELF magic, \
    which some shells run. The mount list is read twice, ahead of \
    the creates: a procfs mounted behind those reads is not seen, nor a --fio that resolves to \
    another executable at exec through a file system of another type. On kernels before 5.8 a \
    mount removed \
    during one read can hide the next row, and two equal reads narrow that and do not close it, \
    so fio-run refuses those kernels. fio-run refuses a name where a component of its \
    resolution, the working directory of a relative name among them, reports a device number \
    that no row of the list names: the list then does not show the type of that component's \
    mount. Some file systems give their directories or files such a device number, and fio-run \
    refuses a name through them. \
    fio-run trusts the mount list of the mount namespace it runs in, and a process with the \
    right to mount there can put another list over the name; the release name above, the status \
    name read below, fio-run's descriptor directory and \
    the descriptor texts stand under the same trust. A relative name is walked from the \
    working directory: fio-run refuses it where that directory stands on a mount of type proc in \
    the list, and where the path the directory reports names another directory than the one \
    fio-run holds, by device and inode, or another mount, by the mnt_id lines of the two held \
    directories under /proc/self/fdinfo, as it does behind a mount put over that path, and \
    refuses it as well where either descriptor text opens as no regular file on the device of \
    /proc, is unread, or holds no one mnt_id line of a decimal number. Beside \
    the mount list, fio-run reads the SigIgn line of \
    /proc/self/status, the mask of the signals the process ignores, which a parent passes on \
    through exec, and refuses the run ahead of the creates where SIGCHLD is in that mask, since \
    the kernel then reaps fio and fio's exit could not be read; it refuses the run as well where \
    that name opens as no regular file on the device of /proc, where its text ends in no line \
    feed, and where the text does not hold exactly one SigIgn line of one tab and exactly \
    sixteen hexadecimal digits. It refuses the run too where the text does not hold exactly one \
    Tgid line of one tab and a decimal number, or where that number is not fio-run's own process \
    id, as where another process's status stands at that name or the procfs at /proc gives \
    fio-run another id than its own. A failed start, a status \
    other than 0, an end by a signal or a step refused ahead of the link publishes no receipt \
    and exits 1, and fio-run writes nothing to standard output. A refusal behind the creates \
    leaves the job file and the output and removes the .part name where it still names the file \
    fio-run staged; where the check before the link or the check ahead of the removal finds that \
    the name names another file, is absent or is unread, the name stays as it is and standard \
    error says which; where the unlink reports an error, fio-run reads the name once more, \
    unlinks nothing further, and standard error says whether the name then holds the staged \
    file, is absent, names another file or is unread; so a run after it names new paths. The \
    same check stands ahead of each other removal of the .part name: behind a failed collection, \
    a failed write, sync or link of the receipt, a refusal behind the link, and a link that \
    published the receipt; a .part name that names another file than the one fio-run staged \
    stays, and standard error names it. Each check and its removal are two steps: fio-run \
    unlinks the .part name where the check finds the staged file there, and that unlink can \
    remove an entry put at the .part name between the two steps. A run ended by a signal to \
    fio-run can leave \
    the job file, the output, the .part name and, where the signal arrives behind the link, the \
    receipt. The syncs ahead of the creates show that both directories take a sync; a file \
    system that refuses a hard link is still met only behind fio's run. Where the publication \
    is refused ahead of its link, by a failed write or sync of the staged receipt or by a .part \
    name that names another file, is absent or is unread, fio-run looks --receipt up at most \
    once: standard error says that the name is absent, names another file, is unread, or holds \
    the staged file, complete, not written whole or written and not synced, or, where the staged \
    file's handle gives no attributes, that what the name holds is unknown, with no lookup of \
    the name. fio \
    starts in fio-run's process group, and fio-run sends it no signal; fio's job processes can \
    run in sessions of their own. A caller that ends a run starts fio-run in a process group of \
    its own, ends that group and waits until no process of the run, fio's jobs included, uses \
    DEVICE before DEVICE is used again. The operator verifies that DEVICE is disposable and that \
    nothing else uses it until fio exits. fio writes the device and the output that fio-run \
    holds, whatever their names name behind fio-run's opens, and the operator's rule covers what \
    fio-run takes by name. For the whole run it covers --fio, which fio-run reads once and \
    starts later by name through /usr/bin/env: every directory that its resolution passes \
    through, and the file it resolves to. Up to fio-run's opens it covers --workload, --shape, \
    --devices, --device, --job, --output and --receipt: every directory traversed in resolving \
    those paths or any device path read from --devices, the workload, shape and devices files, \
    which fio-run reads once by name \
    ahead of those opens, and --device itself or each name of the devices file, which names a \
    disposable device at its open. In those spans each directory, one reached through a \
    symbolic link included, those three files and the file that --fio resolves to are writable by \
    no account other than the operator's and root's: another account that can rename or replace \
    a directory ahead of an open can make fio-run hold and write another device or another \
    directory, one that can write the devices file decides which devices those are, and one that \
    can write the file that --fio resolves to \
    decides which program fio-run starts. The directory in which each of --job, --output and \
    --receipt stands stays so until fio-run exits: fio-run holds that directory and not the \
    entries in it, and its look at an entry and its unlink of that entry are two steps. \
    A process running as the \
    operator can write, replace or remove the job file, the output, the .part name and the \
    receipt at any time, and neither their mode nor a comparison of fio-run stops it: until \
    fio-run exits, the operator's other processes leave these files, their contents and their \
    names alone. The receipt is one JSON object of form 1 with the members form (1), \
    workload_sha256 (the workload file's SHA-256), job_sha256 (the fio-job text's), arguments \
    (the argument vector, --fio first, in which DEVICE is word and FILE and JOBFILE are --output \
    and --job as the caller gave them, where fio is handed the descriptors that hold those two \
    files), device, output_sha256 (the output's SHA-256) and status \
    (fio's exit status, 0). device holds path (the path given), word (/proc/self/fd/0/N, the \
    name of the descriptor of the device that fio was handed), dev and ino (the \
    st_dev and st_ino of the file the path names), rdev (its st_rdev: a block device's number, \
    and 0 for a regular file), type (block or regular) and length (the byte length read behind \
    fio's exit). fio-run writes the members in this order, and measure-judge fio takes them in \
    any order. The receipt is written to the .part name, synced, linked to --receipt, which the \
    link makes only where no file stands there, and the .part name is removed; standard error \
    names a .part name that stays behind the link. Behind the link, fio-run reads --receipt with \
    no link followed and compares its device and inode with those of the staged file, which it \
    holds open from its create; where --receipt names another file, is absent or is unread, \
    fio-run exits 1, says which and leaves the name as it is. This check detects a foreign file \
    at the receipt's name and cannot prevent one from becoming visible there. Where the \
    directory of --receipt is not synced behind the link, fio-run removes the receipt again and \
    exits 1; where the unlink of that removal reports an error, fio-run reads --receipt once \
    more, and standard error says that the receipt stands and binds the output where the name \
    still holds the staged file, and otherwise that the name is absent, names another file or is \
    unread; where the name is absent behind that unlink, fio-run syncs the directory as it does \
    behind an unlink that reports no error; where --receipt names another file, is absent or \
    is unread ahead of the unlink, \
    standard error says that instead and fio-run unlinks nothing; and where the sync of the \
    directory behind the unlink fails, standard error says that the removal is not synced. That \
    removal first compares --receipt with the staged file, held open until then, and leaves an \
    entry that names another file; the comparison and its unlink are the two steps stated above \
    for the .part name, with --receipt in its place. Where the link reports an error and \
    --receipt holds \
    the staged file, as where another process of the operator linked the staged file at the \
    receipt's name ahead of fio-run's link, fio-run removes the receipt again in the same way \
    and exits 1. A .part name found absent is reported as absent. A read of the identity shows \
    what the name names at that read: a name that names another device for a time between two \
    reads is not seen, and fio's writes stay on the device that fio-run holds. The look at a \
    device's type and the open behind it are two steps there: a special file put at the name \
    between them can be opened, with the effects of that open, before fio-run refuses the run. \
    The length, \
    which the prefill extends for a short regular file, is no part of the identity compared. A \
    receipt is the runner's record of one fio process and no proof against a forged receipt or \
    output. measure-judge fio takes --receipt FILE, read up to 1 MiB. With --targets and no \
    receipt it refuses the output as unbound, ahead of a read of the targets file. With a \
    receipt it refuses, each by its own reason and in this order, a receipt that is malformed, \
    as one whose device word is no /proc/self/fd/0/N is, or \
    of another form than 1, one of another workload file, one of another fio-job text than the \
    workload file derives, one whose argument vector is not the command above for its device word and \
    the span, all four ahead of a read of the output, one of another output than the bytes read \
    under --output, and an output whose global file name is not the receipt's device word; then it \
    judges the output as above. With no --targets and no receipt it prints the seven lines, and \
    standard error calls them diagnostic: the judge then checks the one name above and nothing \
    of the run that wrote it.";

#[test]
fn the_usage_text_states_fio_run_the_receipt_and_its_admission() {
    let text = manual();
    let opening = "FILE and JOBFILE each read /proc/self/fd/0/N";
    assert!(
        text.lines().any(|line| line.starts_with(opening)),
        "the operator's text of the raw ceiling run asks the operator to find the line of this help \
         that opens with {opening:?}: {text}"
    );
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    assert_eq!(
        flat.matches(FIO_RUN_USAGE).count(),
        1,
        "the text on fio-run and on the receipt's admission stands word for word: {text}"
    );
    for sentence in [
        "measure-judge fio --workload FILE --output FILE [--receipt FILE] [--targets FILE] \
         measure-judge fio-run --workload FILE --device PATH --fio PATH --job FILE --output FILE \
         --receipt FILE measure-judge fio-run --workload FILE --shape FILE --devices FILE --fio \
         PATH --job FILE --output FILE --receipt FILE measure-judge fio-shape",
        "In order, it reads and fits the workload file as measure-judge fio does; takes the \
         fio-job text and its SHA-256;",
        "opens --device once with no create,",
        "requires a block device or a regular file, and reads its device number, inode, device \
         type and file type through that descriptor; refuses a block device that holds fewer \
         bytes than the span, read by a seek to its end through that descriptor; refuses a path \
         that gives no DEVICE by the colon rule and the rules of form above;",
        "starts /usr/bin/env --block-signal=USR1 with --fio, an absolute path that holds no '=', \
         and behind it exactly the arguments of the command above, in which DEVICE, FILE and \
         JOBFILE each read /proc/self/fd/0/N, N the number of the descriptor that fio-run holds \
         of --device, of the output and of the job file, so that fio starts with \
         SIGUSR1 blocked, standard input fio-run's descriptor directory and its standard output \
         on the tool's standard \
         error, and waits for its exit with no timeout and no retry, so a caller bounds the run;",
        "and fio-run reports that as fio's status; reads the \
         identity of --device by its name once more and requires the first,",
        "and writes the receipt whole, syncs it and its directory and exits 0.",
        "The length, which the prefill extends for a short regular file, is no part of the \
         identity compared.",
        "The receipt is one JSON object of form 1 with the members form (1), workload_sha256 \
         (the workload file's SHA-256), job_sha256 (the fio-job text's), arguments (the argument \
         vector, --fio first, in which DEVICE is word and FILE and JOBFILE are --output and --job \
         as the caller gave them, where fio is handed the descriptors that hold those two files), \
         device, output_sha256 (the output's SHA-256) and status (fio's \
         exit status, 0). device holds path (the path given), word (/proc/self/fd/0/N, the name of \
         the descriptor of the device that fio was handed), dev and ino (the \
         st_dev and st_ino of the file the path names), rdev (its st_rdev: a block device's \
         number, and 0 for a regular file), type (block or regular) and length (the byte length \
         read behind fio's exit).",
        "measure-judge fio takes --receipt FILE, read up to 1 MiB.",
        "With a receipt it refuses, each by its own reason and in this order, a receipt that is \
         malformed, as one whose device word is no /proc/self/fd/0/N is, or of another form than \
         1, one of another workload file, one of another \
         fio-job text than the workload file derives, one whose argument vector is not the \
         command above for its device word and the span, all four ahead of a read of the output, one \
         of another output than the bytes read under --output, and an output whose global file \
         name is not the receipt's device word; then it judges the output as above.",
    ] {
        assert_eq!(flat.matches(sentence).count(), 1, "{sentence}: {text}");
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
    let scratch = Bench::new();
    let fifo = super::fifo(scratch.path(), "samples.fifo");
    let case = "a_fifo_at_the_samples_path_is_refused_with_no_open_of_it";
    let named = fifo.to_str().expect("UTF-8").to_owned();
    let workload = path("workload.json");
    let command = judge_command(&["samples", "--workload", &workload, "--samples", &named]);
    let opens = super::held(case, super::Opens::watch(&fifo));
    super::refused_unopened(opens, &fifo, command);
}

#[test]
fn the_workload_and_targets_limits_admit_one_mebibyte_and_refuse_one_byte_more() {
    let scratch = Bench::new();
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
    let targets = br#"{"kind": "made", "targets": [{"id": "made.origin-load"}]}"#;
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
    let scratch = Bench::new();
    let workload = path("workload.json");
    let limit: u64 = 1 << 33;
    let refusal = |samples: &str| {
        let mut command =
            judge_command(&["samples", "--workload", &workload, "--samples", samples]);
        super::address_space_limited(&mut command, 1 << 32);
        let run = crate::restart::bounded(command, std::time::Duration::from_secs(60));
        assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
        assert!(run.stdout.is_empty());
        let named = format!("measure-judge: {:?}: ", Path::new(samples));
        assert!(stderr(&run).contains(&named), "{}", stderr(&run));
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
fn a_file_size_limit_below_a_fixture_fails_its_case_by_name() {
    let cases = [
        (
            "the_samples_limit_refuses_a_byte_past_8_gib_and_leaves_8_gib_to_the_reservation",
            1 << 20,
            "the soft file size limit of 1048576 bytes is below the 8589934593 bytes of past.jsonl",
        ),
        (
            "the_workload_and_targets_limits_admit_one_mebibyte_and_refuse_one_byte_more",
            1 << 19,
            "the soft file size limit of 524288 bytes is below the 1048576 bytes of workload-edge.json",
        ),
    ];
    for (case, soft, named) in cases {
        let mut child = Command::new(std::env::current_exe().expect("the test executable"));
        let case = format!("measure::judge::{case}");
        child.args(["--exact", &case, "--nocapture", "--test-threads", "1"]);
        super::file_size::started(&mut child, libc::SIG_DFL, Some(soft));
        let run = crate::restart::bounded(child, std::time::Duration::from_secs(60));
        let shown = format!("{}{}", String::from_utf8_lossy(&run.stdout), stderr(&run));
        assert_eq!(run.status.code(), Some(101), "{shown}");
        assert!(shown.contains(named), "{shown}");
    }
}

#[test]
fn a_write_past_a_file_size_limit_ends_the_run_by_the_signal_and_exits_3_where_it_is_ignored() {
    let scratch = Bench::new();
    let (workload, samples) = (path("workload.json"), path("samples.jsonl"));
    let tool = ["measure-judge", "samples", "--workload", &workload];
    let tool = [&tool[..], &["--samples", &samples]].concat();
    super::ends_by_the_signal_and_exits_3_where_it_is_ignored(
        scratch.path(),
        &tool,
        "not written whole",
    );
}

#[test]
fn a_fifo_at_the_fio_job_workload_path_is_refused_with_no_open_of_it() {
    let scratch = Bench::new();
    let fifo = super::fifo(scratch.path(), "workload.fifo");
    let case = "a_fifo_at_the_fio_job_workload_path_is_refused_with_no_open_of_it";
    let Some(mut opens) = super::held(case, super::Opens::watch(&fifo)) else {
        return;
    };
    let named = fifo.to_str().expect("UTF-8").to_owned();
    let command = super::command(&["fio-job", "--workload", &named]);
    let run = crate::restart::bounded(command, std::time::Duration::from_secs(30));
    let opened = opens.taken();
    opens.control(&fifo);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    assert!(
        stderr(&run).contains("the path names no regular file"),
        "{}",
        stderr(&run)
    );
    assert_eq!(opened, 0, "the run opened the fifo");
}

#[test]
fn both_words_refuse_a_workload_whose_class_takes_no_whole_percent() {
    let scratch = Bench::new();
    let made = String::from_utf8(read(&golden("workload.json"))).expect("UTF-8");
    let skewed = made.replacen("\"weights\": [0, 1]", "\"weights\": [1, 200]", 1);
    assert_ne!(made, skewed);
    let workload = scratch.file("skewed.json", skewed.as_bytes());
    let reason = "class 0 of weight 1 and 4096 bytes take no whole percent of the split";
    let runs = [
        tool(&["fio-job", "--workload", &workload]),
        judge(&[
            "fio",
            "--workload",
            &workload,
            "--output",
            &path("fio.json"),
        ]),
    ];
    for run in runs {
        assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
        assert!(run.stdout.is_empty());
        assert!(stderr(&run).contains(reason), "{}", stderr(&run));
    }
}

#[test]
fn a_late_fio_refusal_leaves_standard_output_empty_with_or_without_a_target_filter() {
    let scratch = Bench::new();
    let made = named_output(HELD);
    let reversed = made.replacen("\"bw_min\" : 633553", "\"bw_min\" : 655361", 1);
    assert_ne!(made, reversed);
    let output = scratch.file("reversed.json", reversed.as_bytes());
    let one = scratch.file(
        "one.json",
        br#"{"kind": "made", "targets": [{"id": "made.raw-read-p50"}]}"#,
    );
    let workload = path("workload.json");
    let receipt = made_receipt(&read(&golden("job.fio")), HELD, reversed.as_bytes());
    let receipt = scratch.file("reversed.receipt", receipt.as_bytes());
    let plain = ["fio", "--workload", &workload, "--output", &output];
    let filtered = [&plain[..], &["--receipt", &receipt, "--targets", &one]].concat();
    for args in [&plain[..], &filtered[..]] {
        let run = judge(args);
        assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
        assert!(run.stdout.is_empty());
        let reason = "job write-rate: bw_min is above bw_max";
        assert!(stderr(&run).contains(reason), "{}", stderr(&run));
    }
}

#[test]
fn a_sparse_file_past_its_limit_is_refused_by_its_length_with_no_read_of_it() {
    use std::io::Read;
    let case = "a_sparse_file_past_its_limit_is_refused_by_its_length_with_no_read_of_it";
    let scratch = Bench::new();
    let (made, golden_samples) = (path("workload.json"), path("samples.jsonl"));
    let args = |word: &str, file: &str| -> Vec<String> {
        let args: [&str; 5] = match word {
            "samples" => ["samples", "--workload", &made, "--samples", file],
            "workload" => ["samples", "--workload", file, "--samples", &golden_samples],
            _ => ["fio", "--workload", &made, "--output", file],
        };
        args.map(str::to_owned).into()
    };
    let judged = |word: &str, file: &str| {
        let args = args(word, file);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        judge(&args)
    };
    for (word, limit) in [
        ("samples", 1u64 << 33),
        ("workload", 1 << 20),
        ("fio", 1 << 24),
    ] {
        let past = scratch.sparse(&format!("past-{word}"), limit + 1);
        let watch = super::Opens::of(Path::new(&past), libc::IN_ACCESS);
        let Some(mut reads) = super::held(case, watch) else {
            return;
        };
        let run = judged(word, &past);
        assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
        assert!(run.stdout.is_empty());
        let reason = format!("the file is longer than {limit} bytes");
        assert!(stderr(&run).contains(&reason), "{}", stderr(&run));
        assert_eq!(reads.taken(), 0, "{word}: the run read the file");
        let mut byte = [0_u8; 1];
        let control = std::fs::File::open(&past).and_then(|mut file| file.read(&mut byte));
        assert_eq!(control.expect("the control reads the file"), 1);
        assert_eq!(
            reads.taken(),
            1,
            "{word}: the watch counts the control's read"
        );
    }
    for (word, limit) in [("workload", 1u64 << 20), ("fio", 1 << 24)] {
        let edge = scratch.sparse(&format!("edge-{word}"), limit);
        let watch = super::Opens::of(Path::new(&edge), libc::IN_ACCESS);
        let Some(mut reads) = super::held(case, watch) else {
            return;
        };
        let run = judged(word, &edge);
        assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
        assert!(!stderr(&run).contains("longer than"), "{}", stderr(&run));
        assert!(reads.taken() >= 1, "{word}: a file at its limit is read");
    }
}

fn shape_job(workload: &str, shape: &str, devices: &str) -> Output {
    tool(&[
        "fio-shape-job",
        "--workload",
        workload,
        "--shape",
        shape,
        "--devices",
        devices,
    ])
}

fn shape_lines(workload: &str, shape: &str, devices: &str, output: &str) -> Output {
    judge(&[
        "fio-shape",
        "--workload",
        workload,
        "--shape",
        shape,
        "--devices",
        devices,
        "--output",
        output,
    ])
}

#[test]
fn fio_shape_job_prints_the_golden_job_file_for_two_names() {
    let (workload, shape, devices) = (
        path("workload.json"),
        path("shape.json"),
        path("devices.txt"),
    );
    let run = shape_job(&workload, &shape, &devices);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(run.stderr.is_empty(), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("job-shape.fio")));
    let text = String::from_utf8(run.stdout).expect("UTF-8");
    assert_eq!(text.matches("\n[").count() + 1, 6);
    assert_eq!(text.matches("stonewall=1\n").count(), 3);
    assert_eq!(text.matches("filename=stand-in-0\n").count(), 3);
    assert_eq!(text.matches("filename=stand-in\\:1\n").count(), 3);
}

#[test]
fn each_job_of_fio_shape_job_holds_one_description_of_the_two_files_digests() {
    let run = shape_job(
        &path("workload.json"),
        &path("shape.json"),
        &path("devices.txt"),
    );
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let text = String::from_utf8(run.stdout).expect("UTF-8");
    let digests = ["workload.json", "shape.json"].map(|name| hexdigest(&read(&golden(name))));
    for digest in &digests {
        let lower = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        assert!(digest.len() == 64 && digest.bytes().all(lower), "{digest}");
    }
    assert_ne!(digests[0], digests[1]);
    let stamp = format!(
        "description=workload_sha256={} shape_sha256={}",
        digests[0], digests[1]
    );
    let mut jobs: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in text.lines() {
        let section = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'));
        if let Some(name) = section {
            jobs.push((name, Vec::new()));
        } else if line.starts_with("description=") {
            let (_, stamps) = jobs
                .last_mut()
                .expect("a section stands ahead of an option");
            stamps.push(line);
        }
    }
    assert_eq!(jobs.len(), 6, "{text}");
    for (name, stamps) in jobs {
        assert_eq!(stamps, [stamp.as_str()], "{name}");
    }
}

#[test]
fn fio_shape_gives_the_golden_lines_and_notes_of_the_recorded_output() {
    let run = shape_lines(
        &path("workload.json"),
        &path("shape.json"),
        &path("devices.txt"),
        &path("fio-shape.json"),
    );
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("raw-shape-measures.txt")));
    let diagnostic = format!(
        "measure-judge: {:?}: the output has no receipt, so its lines are diagnostic\n",
        path("fio-shape.json")
    );
    let golden_notes = String::from_utf8(read(&golden("raw-shape-notes.txt"))).expect("UTF-8");
    assert_eq!(stderr(&run), format!("{diagnostic}{golden_notes}"));
    let notes = stderr(&run);
    for (job, device) in [
        ("read-rate-0", "\"stand-in-0\""),
        ("read-rate-1", "\"stand-in\\\\:1\""),
        ("write-rate-0", "\"stand-in-0\""),
        ("write-rate-1", "\"stand-in\\\\:1\""),
    ] {
        let note = format!("measure-judge: job {job} on {device}: ");
        assert_eq!(notes.matches(&note).count(), 1, "{note}: {notes}");
    }
    let lines = String::from_utf8(run.stdout).expect("UTF-8");
    let targets = ["made.raw-shape-read-rate", "made.raw-shape-write-rate"];
    for (line, target) in lines.lines().zip(targets) {
        assert!(
            line.starts_with(&format!("MEASURE {{\"target\": \"{target}\"")),
            "{line}"
        );
    }
    assert_eq!(lines.lines().count(), 2);
}

#[test]
fn fio_shape_refuses_an_output_the_judge_refuses_or_one_past_16_mib_with_exit_1() {
    let scratch = Bench::new();
    let recorded = String::from_utf8(read(&golden("fio-shape.json"))).expect("UTF-8");
    let (head, tail) = recorded
        .rsplit_once("\"groupid\" : 2")
        .expect("the last job's group");
    let regrouped = format!("{head}\"groupid\" : 3{tail}");
    let regrouped = scratch.file("regrouped.json", regrouped.as_bytes());
    let high = format!("{head}\"groupid\" : 4294967298{tail}");
    let high = scratch.file("high.json", high.as_bytes());
    let edge = scratch.sparse("edge.json", 1 << 24);
    let past = scratch.sparse("past.json", (1 << 24) + 1);
    for (output, reason) in [
        (
            &regrouped,
            "job write-rate-1: groupid is 3 and its section's index is 2",
        ),
        (
            &high,
            "job write-rate-1: groupid is 4294967298 and its section's index is 2",
        ),
        (&past, "the file is longer than 16777216 bytes"),
    ] {
        let run = shape_lines(
            &path("workload.json"),
            &path("shape.json"),
            &path("devices.txt"),
            output,
        );
        assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
        assert!(run.stdout.is_empty(), "{reason}");
        let text = stderr(&run);
        assert_eq!(text, format!("measure-judge: {output:?}: {reason}\n"));
    }
    let run = shape_lines(
        &path("workload.json"),
        &path("shape.json"),
        &path("devices.txt"),
        &edge,
    );
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(!stderr(&run).contains("longer than"), "{}", stderr(&run));
}

#[test]
fn both_shape_words_refuse_each_malformed_shape_and_devices_file_and_each_unfit_pair_with_exit_1() {
    let scratch = Bench::new();
    let made = String::from_utf8(read(&golden("workload.json"))).expect("UTF-8");
    let shape = String::from_utf8(read(&golden("shape.json"))).expect("UTF-8");
    let flushed = made.replacen("\"raw_flush\": false", "\"raw_flush\": true", 1);
    assert_ne!(flushed, made);
    let flushed = scratch.file("flushed.json", flushed.as_bytes());
    let (workload, devices, output) = (
        path("workload.json"),
        path("devices.txt"),
        path("fio-shape.json"),
    );
    let shape_with = |from: &str, to: &str| {
        assert_eq!(shape.matches(from).count(), 1, "{from}");
        shape.replacen(from, to, 1)
    };
    let shapes = [
        (
            "not-json",
            "{\"read_ops\": 8".to_owned(),
            "the input ends before a whole value",
        ),
        ("array", "[]".to_owned(), "is not an object"),
        (
            "unknown",
            shape_with("1}", "1, \"queue\": 2}"),
            "queue: the key is unknown",
        ),
        (
            "missing",
            shape_with(", \"metadata_commands\": 1", ""),
            "metadata_commands: the key is missing",
        ),
        (
            "repeated",
            shape_with("1}", "1, \"read_ops\": 8}"),
            "the key \"read_ops\" repeats",
        ),
        (
            "decimal",
            shape_with("8192", "8192.0"),
            "buffer_bytes: is not an integer from 0 to 4294967295",
        ),
        (
            "over",
            shape_with("\"read_ahead\": 0", "\"read_ahead\": 256"),
            "read_ahead: is not an integer from 0 to 255",
        ),
        (
            "buffer",
            shape_with("8192", "6000"),
            "buffer_bytes of 6000 is no positive multiple of 4096",
        ),
        (
            "depth",
            shape_with("\"table_depth\": 5", "\"table_depth\": 3"),
            "leaves a write depth below 1",
        ),
    ];
    let mut cases: Vec<(String, String, String, &str, String)> = Vec::new();
    for (name, text, reason) in shapes {
        let file = scratch.file(&format!("{name}.json"), text.as_bytes());
        let named = match name {
            "buffer" | "depth" => format!("{workload:?} with {file:?}: shape: "),
            _ => format!("{file:?}: "),
        };
        cases.push((workload.clone(), file, devices.clone(), reason, named));
    }
    let many: String = (0..65).map(|at| format!("/dev/d{at}\n")).collect();
    let listed: [(&str, &[u8], &str); 7] = [
        ("empty", b"", "holds no name"),
        (
            "marked",
            b"\xef\xbb\xbfstand-in-0\nstand-in\\:1\n",
            "begins with a byte order mark",
        ),
        (
            "inner",
            b"stand-in-0\nstand-in\xef\xbb\xbf\\:1\n",
            "line 2: holds a byte order mark",
        ),
        (
            "colon",
            b"stand-in-0\na:b\n",
            "line 2: \"a:b\" names no one device",
        ),
        (
            "twice",
            b"stand-in-0\nstand-in-0\n",
            "line 2: \"stand-in-0\" repeats a name",
        ),
        (
            "open",
            b"stand-in-0\nstand-in\\:1",
            "its last line ends with no line feed",
        ),
        ("many", many.as_bytes(), "holds more than 64 names"),
    ];
    for (name, bytes, reason) in listed {
        let file = scratch.file(&format!("{name}.txt"), bytes);
        let named = format!("{file:?}: ");
        cases.push((workload.clone(), path("shape.json"), file, reason, named));
    }
    let named = format!("{flushed:?} with {:?}: rates: ", path("shape.json"));
    cases.push((
        flushed,
        path("shape.json"),
        devices.clone(),
        "raw_flush is true",
        named,
    ));
    for (workload, shape, devices, reason, named) in &cases {
        let printed = shape_job(workload, shape, devices);
        let judged = shape_lines(workload, shape, devices, &output);
        for (tool, word, run) in [
            ("measure-tape", "fio-shape-job", printed),
            ("measure-judge", "fio-shape", judged),
        ] {
            assert_eq!(
                run.status.code(),
                Some(1),
                "{word} {reason}: {}",
                stderr(&run)
            );
            assert!(run.stdout.is_empty(), "{word} {reason}");
            let text = stderr(&run);
            assert!(text.contains(reason), "{word} {reason}: {text}");
            let refused = format!("{tool}: {named}");
            assert!(text.starts_with(&refused), "{word} {refused}: {text}");
            assert_eq!(text.lines().count(), 1, "{word} {reason}: {text}");
        }
    }
}

#[test]
fn a_word_that_only_begins_as_a_shape_word_is_a_usage_fault() {
    let (workload, shape, devices) = (
        path("workload.json"),
        path("shape.json"),
        path("devices.txt"),
    );
    let output = path("fio-shape.json");
    let files = [
        "--workload",
        &workload,
        "--shape",
        &shape,
        "--devices",
        &devices,
    ];
    for word in ["fio-shape", "fio-shape-jobs", "fio-shape-job "] {
        let run = tool(&[&[word], &files[..]].concat());
        assert_eq!(run.status.code(), Some(2), "{word}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{word}");
        let text = stderr(&run);
        let first = text.lines().next().unwrap_or_default();
        let fault = format!("measure-tape: unknown word {word:?}");
        assert_eq!(first, fault, "{text}");
    }
    for word in ["fio-shape-job", "fio-shapes", "fio-shap"] {
        let run = judge(&[&[word], &files[..], &["--output", &output]].concat());
        assert_eq!(run.status.code(), Some(2), "{word}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{word}");
        let text = stderr(&run);
        let first = text.lines().next().unwrap_or_default();
        let fault = format!("measure-judge: unknown word {word:?}");
        assert_eq!(first, fault, "{text}");
    }
}

#[test]
fn each_shape_word_exits_3_where_its_standard_output_takes_no_write() {
    let kept = golden("devices.txt");
    let before = read(&kept);
    let unwritable = || {
        let file = std::fs::File::open(&kept).expect("the file opens for reading");
        std::process::Stdio::from(file)
    };
    let (workload, shape, devices) = (
        path("workload.json"),
        path("shape.json"),
        path("devices.txt"),
    );
    let files = [
        "--workload",
        &workload,
        "--shape",
        &shape,
        "--devices",
        &devices,
    ];
    let printed = super::command(&[&["fio-shape-job"], &files[..]].concat())
        .stdout(unwritable())
        .output()
        .expect("the binary starts");
    assert_eq!(printed.status.code(), Some(3), "{}", stderr(&printed));
    let text = stderr(&printed);
    let failure = "measure-tape: the job file is not written whole: ";
    assert!(text.starts_with(failure), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");
    let output = path("fio-shape.json");
    let judged = judge_command(&[&["fio-shape"], &files[..], &["--output", &output]].concat())
        .stdout(unwritable())
        .output()
        .expect("the binary starts");
    assert_eq!(judged.status.code(), Some(3), "{}", stderr(&judged));
    let text = stderr(&judged);
    let notes = String::from_utf8(read(&golden("raw-shape-notes.txt"))).expect("UTF-8");
    let notes = format!(
        "measure-judge: {output:?}: the output has no receipt, so its lines are diagnostic\n{notes}"
    );
    let failure = text.strip_prefix(notes.as_str()).unwrap_or_default();
    let expected = "measure-judge: the lines are not written whole: ";
    assert!(failure.starts_with(expected), "{text}");
    assert_eq!(failure.lines().count(), 1, "{text}");
    assert_eq!(read(&kept), before);
}

const TAPE_SHAPE: [&str; 2] = [
    "fio-shape-job prints the job file of the raw mode at a shape, and exits as fio-job does.",
    "These statuses hold for the faults the tool detects.",
];
const SHAPE_ROAD: &str =
    "measure-judge fio-run with --shape and --devices in the place of --device";
const JUDGE_SHAPE: [&str; 2] = [
    "measure-judge fio-shape judges the output of the job file of measure-tape fio-shape-job",
    "A samples file is read up to 8 GiB,",
];

/// Each bound must occur exactly once in `usage`, with `opening` before `closing`.
fn shape_section<'a>(usage: &'a str, [opening, closing]: [&str; 2]) -> &'a str {
    let place = |bound: &str| match usage.match_indices(bound).collect::<Vec<_>>()[..] {
        [(place, _)] => place,
        ref places => panic!("{bound:?} stands {} times in {usage}", places.len()),
    };
    &usage[place(opening)..place(closing)]
}

#[test]
fn each_shape_word_s_usage_fault_exits_2_with_its_flags_and_fio_s_command() {
    let (workload, shape, devices) = (
        path("workload.json"),
        path("shape.json"),
        path("devices.txt"),
    );
    let output = path("fio-shape.json");
    let printed: [&[&str]; 6] = [
        &["fio-shape-job", "--workload", &workload, "--shape", &shape],
        &[
            "fio-shape-job",
            "--workload",
            &workload,
            "--devices",
            &devices,
        ],
        &["fio-shape-job", "--shape", &shape, "--devices", &devices],
        &[
            "fio-shape-job",
            "--workload",
            &workload,
            "--shape",
            &shape,
            "--devices",
        ],
        &[
            "fio-shape-job",
            "--workload",
            &workload,
            "--shape",
            &shape,
            "--devices",
            &devices,
            "--seed",
            "6",
        ],
        &[
            "fio-shape-job",
            "--workload",
            &workload,
            "--shape",
            &shape,
            "--shape",
            &shape,
            "--devices",
            &devices,
        ],
    ];
    let judged: [&[&str]; 6] = [
        &[
            "fio-shape",
            "--workload",
            &workload,
            "--shape",
            &shape,
            "--devices",
            &devices,
        ],
        &[
            "fio-shape",
            "--workload",
            &workload,
            "--shape",
            &shape,
            "--output",
            &output,
        ],
        &[
            "fio-shape",
            "--workload",
            &workload,
            "--devices",
            &devices,
            "--output",
            &output,
        ],
        &[
            "fio-shape",
            "--shape",
            &shape,
            "--devices",
            &devices,
            "--output",
            &output,
        ],
        &[
            "fio-shape",
            "--workload",
            &workload,
            "--shape",
            &shape,
            "--devices",
            &devices,
            "--output",
            &output,
            "--targets",
            &workload,
        ],
        &[
            "fio-shape",
            "--workload",
            &workload,
            "--shape",
            &shape,
            "--devices",
            &devices,
            "--output",
            "--x",
        ],
    ];
    let faults: [&str; 12] = [
        "--devices is missing",
        "--shape is missing",
        "--workload is missing",
        "\"--devices\" takes a value",
        "unknown argument \"--seed\"",
        "\"--shape\" repeats",
        "--output is missing",
        "--devices is missing",
        "--shape is missing",
        "--workload is missing",
        "unknown argument \"--targets\"",
        "\"--output\" takes a value",
    ];
    assert_eq!(printed.len() + judged.len(), faults.len());
    let runs = printed.iter().map(|args| (*args, tool(args)));
    let runs = runs.chain(judged.iter().map(|args| (*args, judge(args))));
    for ((args, run), fault) in runs.zip(faults) {
        assert_eq!(run.status.code(), Some(2), "{args:?}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{args:?}");
        let text = stderr(&run);
        let first = text.lines().next().unwrap_or_default();
        assert!(first.ends_with(&format!(": {fault}")), "{args:?}: {first}");
        let usage = match args[0] {
            "fio-shape-job" => {
                "measure-tape fio-shape-job --workload FILE --shape FILE --devices FILE"
            }
            _ => {
                "measure-judge fio-shape --workload FILE --shape FILE --devices FILE --output FILE"
            }
        };
        assert!(
            text.contains(&format!("\nusage: {usage}")),
            "{args:?}: {text}"
        );
        let judged = args[0] == "fio-shape";
        assert_eq!(text.lines().count(), 2 + usize::from(judged), "{text}");
        let text = if judged { manual() } else { super::manual() };
        let bounds = if judged { JUDGE_SHAPE } else { TAPE_SHAPE };
        let command = "fio --size=BYTES --output-format=json --output='FILE' 'JOBFILE'";
        let whole = |line: &str| line.strip_prefix("  ") == Some(command);
        assert_eq!(
            text.split('\n').filter(|line| whole(line)).count(),
            usize::from(judged),
            "{args:?}: the judge's text alone holds {command} as one line"
        );
        let flattened = text.split_whitespace().collect::<Vec<&str>>().join(" ");
        let flat = shape_section(&flattened, bounds);
        for (sentence, both) in [
            (command, false),
            (SHAPE_ROAD, true),
            ("the first job of a section alone holds stonewall=1", false),
            (
                "a table_depth - read_commands below 1, and a workload whose raw_flush is true",
                true,
            ),
        ] {
            let held = flat.contains(sentence);
            let stated = both || judged != sentence.contains("stonewall");
            assert_eq!(held, stated, "{sentence}: {text}");
        }
        if args[0] == "fio-shape" {
            for sentence in [
                "no measured bound of the sum",
                "It takes no --targets",
                "device. Of an output, fio-shape alone refuses a filename among the global options \
                 and a job whose groupid is not its section's. It reads past no notice line ahead \
                 of the JSON, where measure-judge fio reads past those of an unaligned split, \
                 since no shape job holds bs_unaligned, and it shares its other refusals of an \
                 output with measure-judge fio, these among them: another release than fio-3.32, \
                 a global option other than size and filename, a size other than the span, jobs \
                 other than the job file's in count, order or name, a job whose error is not 0 or \
                 whose options differ from the job file's in count, order, key or value, a short \
                 or dropped transfer, an undriven side that moved, a driven side whose lat_ns.N \
                 is not its total_ios, a prefill whose bytes are not the span and a timed job \
                 outside the run-time bounds of measure-judge fio.",
            ] {
                assert!(flat.contains(sentence), "{sentence}: {text}");
            }
        } else {
            for sentence in [
                "both in requests of buffer_bytes for durations.saturation_s uncapped. It exits \
                 1 for a shape or devices file refused or unread, a span above 2^63 - 1 bytes, \
                 the largest size fio reads, a buffer_bytes that is 0, no multiple of 4,096, \
                 above 2,147,418,112 bytes or no divisor of the span, a read_commands of 0, a \
                 table_depth - read_commands below 1, and a workload whose raw_flush is true. \
                 fio-shape-job prints that job file with each device's name as its filename",
                "The devices file begins with no byte order mark and holds 1 to 64 names",
                "of at most 4,095 bytes",
                "admit with no '$' and no byte order mark: in an option's value of a job file \
                 fio replaces ${NAME} with the \
                 environment's value of NAME, the empty string where NAME is unset, and the \
                 keywords $pagesize, $mb_memory and $ncpus with the system's values. The job file",
                "each job holds filename=DEVICE and description=workload_sha256=DIGEST \
                 shape_sha256=DIGEST, the SHA-256 of the workload file and of the shape file.",
            ] {
                assert!(flat.contains(sentence), "{sentence}: {text}");
            }
        }
    }
}

#[test]
fn each_shape_usage_names_the_run_that_starts_the_job_and_no_start_by_hand() {
    let overwrite = "run overwrites every device the devices file names: the prefill writes each \
        device's whole span and the write rate writes over it. Each name is a disposable device \
        with nothing else using it";
    let held = "reads each name's identity again directly ahead of fio's start and refuses the \
        run there, ahead of any write of fio's, where a read fails or an identity differs: a \
        failed read reports its error, and a difference reports both identities; and starts fio \
        --size=BYTES --output-format=json --output='FILE' \
        'JOBFILE' with that directory as fio's standard input, and FILE and JOBFILE the names of \
        fio-run's descriptors of --output and --job. With --device as with --shape, \
        /proc/self/fd/0/N names, in \
        fio and in each of its jobs, the file that fio-run's descriptor N holds. That the kernel \
        resolves the name of a descriptor to the file it holds is an assumption that fio-run does \
        not check. The kernel binds \
        an open descriptor directory to its process and not to that process's number, so the \
        name opens the held file while fio-run keeps descriptor N open, which it does through \
        fio's exit, and opens no file once fio-run has \
        exited. Two facts of fio carry that, and both were read with fio 3.32: it keeps standard \
        input as inherited, by processes and by threads, and it opens a filename with \
        open(2), and the job file and its output by calls that follow a name's last link as \
        open(2) does. A name that is pointed at another file behind fio-run's open so leaves fio's \
        writes on the device fio-run admitted.";
    let texts = [
        (super::manual(), TAPE_SHAPE, false),
        (manual(), JUDGE_SHAPE, true),
    ];
    for (text, bounds, judged) in texts {
        let flattened = text.split_whitespace().collect::<Vec<&str>>().join(" ");
        let flat = shape_section(&flattened, bounds);
        for sentence in [overwrite, SHAPE_ROAD] {
            assert_eq!(flat.matches(sentence).count(), 1, "{sentence}: {text}");
            assert_eq!(flattened.matches(sentence).count(), 1, "{sentence}: {text}");
        }
        assert!(
            flat.find(SHAPE_ROAD) < flat.find(overwrite),
            "the run stands ahead of the warning: {text}"
        );
        assert_eq!(flat.matches(held).count(), usize::from(judged), "{text}");
        for by_hand in [
            "the operator verifies on its host",
            "and then runs",
            "Each name stays bound to the same verified disposable device",
        ] {
            assert!(!flattened.contains(by_hand), "{by_hand}: {text}");
        }
    }
}

#[test]
fn both_shape_words_refuse_a_shape_or_devices_file_past_1_mib_or_absent_with_exit_1() {
    let scratch = Bench::new();
    let large = scratch.sparse("large", (1 << 20) + 1);
    let absent = format!("{}/absent", scratch.path().display());
    let (workload, shape, devices) = (
        path("workload.json"),
        path("shape.json"),
        path("devices.txt"),
    );
    let output = path("fio-shape.json");
    let cases = [
        (
            shape.clone(),
            large.clone(),
            "the file is longer than 1048576 bytes",
        ),
        (
            large.clone(),
            devices.clone(),
            "the file is longer than 1048576 bytes",
        ),
        (absent.clone(), devices.clone(), "No such file or directory"),
        (shape.clone(), absent.clone(), "No such file or directory"),
    ];
    for (shape, devices, reason) in &cases {
        let printed = shape_job(&workload, shape, devices);
        let judged = shape_lines(&workload, shape, devices, &output);
        for (word, run) in [("fio-shape-job", printed), ("fio-shape", judged)] {
            assert_eq!(
                run.status.code(),
                Some(1),
                "{word} {reason}: {}",
                stderr(&run)
            );
            assert!(run.stdout.is_empty(), "{word} {reason}");
            let text = stderr(&run);
            assert!(text.contains(reason), "{word} {reason}: {text}");
            let named = if text.contains(&format!("{large:?}")) {
                &large
            } else {
                &absent
            };
            assert!(text.contains(&format!("{named:?}")), "{word}: {text}");
        }
    }
}

const SPAN: u64 = 1 << 30;

/// The `--output` file name keys each call's fixtures and records in the stand-in's directory. The
/// stand-in opens the device, the job file and the output by the words it was handed, as fio does.
/// `named` gives the path of the file behind a descriptor's name, which the stand-in reads for that
/// key and for each name it moves or removes. The report's global file name is the device word the
/// stand-in was handed, whatever name the fixture holds there, as fio states the word it was handed.
/// The fixture `renames` holds pairs of names, one pair a line: the stand-in renames each first name
/// to its second ahead of every open of a word, then appends one line to the device through its word.
const STAND_IN: &str = r#"#!/bin/sh
dir=${0%/*}
named() {
  case $1 in
    /proc/self/fd/*) readlink "$1" ;;
    *) printf '%s\n' "$1" ;;
  esac
}
out= job= device=
for arg in "$@"; do
  case $arg in
    --output=*) out=${arg#--output=} ;;
    --filename=*) device=${arg#--filename=} ;;
  esac
  job=$arg
done
made=$(named "$out")
name=${made##*/}
echo start >> "$dir/$name.starts"
printf '%s\0' "$@" > "$dir/$name.args"
if [ -f "$dir/$name.renames" ]; then
  while read -r from to; do mv -T "$from" "$to" || exit 1; done < "$dir/$name.renames"
  printf 'written by the stand-in\n' >> "$device" || exit 1
fi
cat "$job" > "$dir/$name.job"
[ -f "$dir/$name.modes" ] &&
  stat -L -c %a "$job" "$out" "$dir/${name%.json}.receipt.part" > "$dir/$name.seen"
if [ -f "$dir/$name.stdin" ]; then
  cat > "$dir/$name.read"
  echo "stand-in on standard output"
fi
[ -f "$dir/$name.fds" ] &&
  for fd in /proc/$PPID/fd/*; do readlink "$fd" 2>/dev/null; done > "$dir/$name.fds.seen"
if [ -f "$dir/$name.hold" ]; then
  : > "$dir/$name.held"
  i=0
  while [ ! -f "$dir/$name.go" ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i + 1)); done
fi
[ -f "$dir/$name.swap" ] && mv "$dir/$name.swap" "$(named "$device")"
if [ -f "$dir/$name.template" ]; then
  set -- $(sed -n 's/^filename=//p' "$job" | awk '!seen[$0]++')
  sed -e "s|@0@|$1|g" -e "s|@1@|$2|g" "$dir/$name.template" > "$out" || exit 1
  exit 0
fi
if [ -f "$dir/$name.repoint" ]; then
  while read -r link target; do ln -sfn "$target" "$link"; done < "$dir/$name.repoint"
  for file in $(sed -n 's/^filename=//p' "$job" | awk '!seen[$0]++'); do
    stat -L -c %i "$file" >> "$dir/$name.inodes" || exit 1
    printf 'written by the stand-in\n' >> "$file" || exit 1
  done
fi
[ -f "$dir/$name.gone" ] && rm "$(named "$device")"
[ -f "$dir/$name.foreign" ] && {
  mv "$dir/${name%.json}.receipt.part" "$dir/${name%.json}.receipt.aside" &&
  cat "$dir/$name.foreign" > "$dir/${name%.json}.receipt.part"
}
[ -f "$dir/$name.linked" ] && {
  ln "$dir/${name%.json}.receipt.part" "$dir/${name%.json}.receipt" &&
  stat -c %h "$dir/${name%.json}.receipt" > "$dir/$name.links"
}
[ -f "$dir/$name.moved" ] &&
  mv "$dir/${name%.json}.receipt.part" "$dir/${name%.json}.receipt"
[ -f "$dir/$name.taken" ] && {
  mv "$dir/${name%.json}.receipt.part" "$dir/${name%.json}.receipt" &&
  cat "$dir/$name.taken" > "$dir/${name%.json}.receipt.part"
}
[ -f "$dir/$name.grow" ] && truncate -s "$(cat "$dir/$name.grow")" "$device"
[ -f "$dir/$name.plant" ] && cat "$dir/$name.plant" > "$dir/${name%.json}.receipt"
[ -f "$dir/$name.fifo" ] && { rm "$made"; mkfifo "$made"; exit 0; }
[ -f "$dir/$name.empty" ] && exit 0
sed "s|^\( *\"filename\" : \)\".*\"|\1\"$device\"|" "$dir/$name.report" > "$out" || exit 1
[ -f "$dir/$name.seal" ] && chmod 300 "${made%/*}"
[ -f "$dir/$name.status" ] && exit "$(cat "$dir/$name.status")"
[ -f "$dir/$name.kill" ] && kill -KILL $$
exit 0
"#;

fn stand_in(dir: &Path) -> String {
    let path = dir.join("fio");
    crate::stand_in::executable(&path, STAND_IN);
    path.to_str().expect("UTF-8").to_owned()
}

fn json_text(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn invoked(fio: &str, word: &str, output: &str, job: &str) -> Vec<String> {
    vec![
        fio.to_owned(),
        format!("--filename={word}"),
        format!("--size={SPAN}"),
        "--output-format=json".to_owned(),
        format!("--output={output}"),
        job.to_owned(),
    ]
}

/// `descriptor` returns N of a word `/proc/self/fd/0/N`, the name of a descriptor above the three
/// standard ones.
fn descriptor(word: &str) -> u32 {
    let number = word.strip_prefix("/proc/self/fd/0/");
    let number = number.and_then(|number| number.parse().ok());
    let number = number.unwrap_or_else(|| panic!("{word:?} is no descriptor's name"));
    assert!(number > 2, "{word}");
    number
}

/// `handed` returns the words of the device, the output and the job file that the stand-in recorded
/// in a run with `--device`, the names of three descriptors.
fn handed(dir: &Path, name: &str) -> [String; 3] {
    let args = String::from_utf8(read(&dir.join(format!("{name}.json.args")))).expect("UTF-8");
    let words: Vec<&str> = args.split_terminator('\0').collect();
    let [device, _, _, output, job] = words[..] else {
        panic!("{name}: {words:?}");
    };
    let device = device.strip_prefix("--filename=").expect("the device");
    let output = output.strip_prefix("--output=").expect("the output");
    let words = [device, output, job];
    let numbers = std::collections::BTreeSet::from(words.map(descriptor));
    assert_eq!(numbers.len(), 3, "{name}: {words:?}");
    words.map(str::to_owned)
}

fn receipt_text(
    job: &[u8],
    arguments: &[String],
    [path, word]: [&str; 2],
    output: &[u8],
    stat: (u64, u64, u64),
) -> String {
    let arguments: Vec<String> = arguments.iter().map(|word| json_text(word)).collect();
    let (dev, ino, length) = stat;
    format!(
        "{{\"form\": 1, \"workload_sha256\": \"{}\", \"job_sha256\": \"{}\", \"arguments\": [{}], \
         \"device\": {{\"path\": {}, \"word\": {}, \"dev\": {dev}, \"ino\": {ino}, \
         \"rdev\": 0, \"type\": \"regular\", \"length\": {length}}}, \"output_sha256\": \"{}\", \
         \"status\": 0}}\n",
        hexdigest(&read(&golden("workload.json"))),
        hexdigest(job),
        arguments.join(", "),
        json_text(path),
        json_text(word),
        hexdigest(output),
    )
}

/// `HELD` is the device word of the made receipts and the global file name of the outputs they bind.
const HELD: &str = "/proc/self/fd/0/9";

fn made_receipt(job: &[u8], word: &str, output: &[u8]) -> String {
    let arguments = invoked("/usr/bin/fio", word, "/run/fio.json", "./job.fio");
    receipt_text(
        job,
        &arguments,
        ["/dev/made", word],
        output,
        (2049, 12, SPAN),
    )
}

fn named_output(word: &str) -> String {
    let golden_output = String::from_utf8(read(&golden("fio.json"))).expect("UTF-8");
    let named = "\"filename\" : \"/dev/made\"";
    assert_eq!(golden_output.matches(named).count(), 1);
    golden_output.replacen(named, &format!("\"filename\" : {}", json_text(word)), 1)
}

fn raw_targets(scratch: &Bench) -> String {
    let lines = String::from_utf8(read(&golden("raw-measures.txt"))).expect("UTF-8");
    let rows: Vec<String> = lines
        .lines()
        .map(|line| {
            format!(
                "{{\"id\": \"{}\"}}",
                line.split('"').nth(3).expect("a target")
            )
        })
        .collect();
    let text = format!("{{\"kind\": \"made\", \"targets\": [{}]}}", rows.join(", "));
    scratch.file("raw-targets.json", text.as_bytes())
}

fn collected(dir: &Path, fio: &str, device: &str, name: &str) -> Output {
    let at = |suffix: &str| {
        dir.join(format!("{name}.{suffix}"))
            .to_str()
            .expect("UTF-8")
            .to_owned()
    };
    let (job, output, receipt) = (at("fio"), at("json"), at("receipt"));
    let workload = path("workload.json");
    let run = RunArgs {
        workload: &workload,
        device,
        fio,
        job: &job,
        output: &output,
        receipt: &receipt,
    };
    judge(&run.args())
}

fn shape_run(dir: &Path, fio: &str, devices: &str, name: &str) -> Output {
    let at = |end: &str| scratch_path(dir, &format!("{name}.{end}"));
    judge(&[
        "fio-run",
        "--workload",
        &path("workload.json"),
        "--shape",
        &path("shape.json"),
        "--devices",
        devices,
        "--fio",
        fio,
        "--job",
        &at("fio"),
        "--output",
        &at("json"),
        "--receipt",
        &at("receipt"),
    ])
}

fn regular_identity(file: &str) -> String {
    use std::os::unix::fs::MetadataExt;
    let stat = fs::metadata(file).expect("the file's metadata reads");
    format!(
        "DeviceIdentity {{ dev: {}, ino: {}, rdev: 0, kind: Regular }}",
        stat.dev(),
        stat.ino()
    )
}

fn job_filenames(job: &str) -> Vec<String> {
    let text = String::from_utf8(read(Path::new(job))).expect("UTF-8");
    let names = text
        .lines()
        .filter_map(|line| line.strip_prefix("filename="));
    names.map(str::to_owned).collect()
}

const WRITTEN: &[u8] = b"written by the stand-in\n";
const OTHER: &[u8] = b"the file that nobody admitted\n";

#[test]
fn a_shape_run_s_fio_writes_the_devices_fio_run_holds_and_no_byte_of_a_file_a_name_moves_to() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let (first, second) = (scratch.file("a.img", b""), scratch.file("b.img", b""));
    let other = scratch.file("other.img", OTHER);
    let link = scratch_path(&dir, "link");
    std::os::unix::fs::symlink(&first, &link).expect("the link is made");
    let devices = scratch.file("devices.txt", format!("{link}\n{second}\n").as_bytes());
    let at = |name: &str, end: &str| scratch_path(&dir, &format!("{name}.{end}"));

    scratch.file("moved.json.report", b"{}\n");
    scratch.file("moved.json.repoint", format!("{link} {other}\n").as_bytes());
    let admitted = regular_identity(&first);
    let run = shape_run(&dir, &fio, &devices, "moved");
    let refusal = format!(
        "measure-judge: fio-run: {link:?} names another file behind fio's exit: {admitted} ahead \
         of it, {} behind it\n",
        regular_identity(&other)
    );
    assert_eq!(stderr(&run), refusal);
    assert_eq!(run.status.code(), Some(1));
    assert_eq!(read(Path::new(&at("moved", "json.starts"))), b"start\n");
    assert_eq!(
        read(Path::new(&first)),
        WRITTEN,
        "fio wrote the held device"
    );
    assert_eq!(
        read(Path::new(&second)),
        WRITTEN,
        "fio wrote the held device"
    );
    assert_eq!(
        read(Path::new(&other)),
        OTHER,
        "no byte reached the other file"
    );
    assert_eq!(
        read(Path::new(&link)),
        OTHER,
        "the name names the other file"
    );
    for end in ["receipt", "receipt.part"] {
        let gone = lookup_error(Path::new(&at("moved", end)));
        assert_eq!(gone, Some(std::io::ErrorKind::NotFound), "moved.{end}");
    }

    std::os::unix::fs::symlink(&first, at("held", "link")).expect("the link is made");
    let named = at("held", "link");
    let devices = scratch.file("held.txt", format!("{named}\n{second}\n").as_bytes());
    scratch.file("held.json.report", b"{}\n");
    scratch.file("held.json.repoint", b"");
    let run = shape_run(&dir, &fio, &devices, "held");
    assert_eq!(stderr(&run), "");
    assert_eq!(run.status.code(), Some(0));
    let words = job_filenames(&at("held", "fio"));
    assert_eq!(words.len(), 6, "{words:?}");
    let (one, two) = (&words[0], &words[1]);
    assert_ne!(one, two);
    for (at, word) in words.iter().enumerate() {
        assert_eq!(
            word,
            &words[at % 2],
            "each section names the two devices in order"
        );
        descriptor(word);
    }
    let doubled = [WRITTEN, WRITTEN].concat();
    assert_eq!(read(Path::new(&first)), doubled);
    assert_eq!(read(Path::new(&second)), doubled);
    let inodes = [&first, &second].map(|file| {
        let stat = fs::metadata(file).expect("the file's metadata reads");
        format!("{}\n", stat.ino())
    });
    assert_eq!(
        text_at(at("held", "json.inodes")),
        inodes.concat(),
        "the job names the devices in the order of the devices file"
    );
    let device = |name: &str, word: &str, file: &str| {
        let stat = fs::metadata(file).expect("the file's metadata reads");
        format!(
            "{{\"name\": {}, \"word\": {}, \"dev\": {}, \"ino\": {}, \"rdev\": 0, \"type\": \
             \"regular\", \"length\": {}}}",
            json_text(name),
            json_text(word),
            stat.dev(),
            stat.ino(),
            doubled.len()
        )
    };
    let receipt = format!(
        "{{\"form\": 2, \"job_sha256\": \"{}\", \"devices\": [{}, {}], \"output_sha256\": \
         \"{}\"}}\n",
        hexdigest(&read(Path::new(&at("held", "fio")))),
        device(&named, one, &first),
        device(&second, two, &second),
        hexdigest(b"{}\n"),
    );
    assert_eq!(read(Path::new(&at("held", "receipt"))), receipt.as_bytes());
    let args = String::from_utf8(read(Path::new(&at("held", "json.args")))).expect("UTF-8");
    let vector: Vec<&str> = args.split_terminator('\0').collect();
    let [span, "--output-format=json", output, job] = vector[..] else {
        panic!("{vector:?}");
    };
    assert_eq!(span, format!("--size={SPAN}"));
    let output = output.strip_prefix("--output=").expect("the output");
    let numbers = [one, two, output, job].map(descriptor);
    let apart = std::collections::BTreeSet::from(numbers);
    assert_eq!(
        apart.len(),
        4,
        "the two devices and the two files: {vector:?}"
    );

    let twice = scratch.file("twice.txt", format!("{first}\n{named}\n").as_bytes());
    let run = shape_run(&dir, &fio, &twice, "twice");
    assert_eq!(run.status.code(), Some(1));
    let one_device = format!("measure-judge: fio-run: {first:?} and {named:?} name one device\n");
    assert_eq!(stderr(&run), one_device);
    unmade(&dir, "twice");
}

#[test]
fn a_shape_run_whose_last_device_s_name_names_another_file_behind_fio_s_exit_is_refused() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let (first, second) = (scratch.file("a.img", b""), scratch.file("b.img", b""));
    let other = scratch.file("other.img", OTHER);
    let link = scratch_path(&dir, "link");
    std::os::unix::fs::symlink(&second, &link).expect("the link is made");
    let devices = scratch.file("devices.txt", format!("{first}\n{link}\n").as_bytes());
    scratch.file("last.json.report", b"{}\n");
    scratch.file("last.json.repoint", format!("{link} {other}\n").as_bytes());
    let admitted = regular_identity(&second);
    let run = shape_run(&dir, &fio, &devices, "last");
    let refusal = format!(
        "measure-judge: fio-run: {link:?} names another file behind fio's exit: {admitted} ahead \
         of it, {} behind it\n",
        regular_identity(&other)
    );
    assert_eq!((run.status.code(), stderr(&run)), (Some(1), refusal));
    for held in [&first, &second] {
        assert_eq!(read(Path::new(held)), WRITTEN, "fio wrote the held device");
    }
    assert_eq!(
        read(Path::new(&other)),
        OTHER,
        "no byte reached the other file"
    );
    for end in ["receipt", "receipt.part"] {
        let gone = lookup_error(&dir.join(format!("last.{end}")));
        assert_eq!(gone, Some(std::io::ErrorKind::NotFound), "last.{end}");
    }
}

#[test]
fn a_held_device_whose_name_names_another_file_is_refused_with_both_identities() {
    use kestrike_tools::tools::measure_judge::admitted;
    let scratch = Bench::new();
    let (first, other) = (
        scratch.file("a.img", b"first"),
        scratch.file("b.img", b"another"),
    );
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&first, &link).expect("the link is made");
    let (held, length) = admitted(&link).expect("the device is admitted");
    assert_eq!(length, 5);
    let words = ["at its first read", "at this one"];
    assert_eq!(held.read_again("ahead of fio's start", words), Ok(5));
    fs::remove_file(&link).expect("the link is removed");
    std::os::unix::fs::symlink(&other, &link).expect("the link is made again");
    let refusal = format!(
        "{link:?} names another file ahead of fio's start: {} at its first read, {} at this one",
        regular_identity(&first),
        regular_identity(&other)
    );
    assert_eq!(held.read_again("ahead of fio's start", words), Err(refusal));
}

/// `text_at` reads the file at `path` as text, so a failed comparison prints words.
fn text_at(path: impl AsRef<Path>) -> String {
    String::from_utf8(read(path.as_ref())).expect("UTF-8")
}

#[test]
fn a_file_moved_onto_the_device_s_name_behind_the_check_takes_no_byte_of_fio_s() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let (device, other) = (scratch.file("a.img", b""), scratch.file("b.img", OTHER));
    let aside = scratch_path(&dir, "aside.img");
    let identities = [&device, &other].map(|file| regular_identity(file));
    scratch.file("moved.json.report", named_output(&device).as_bytes());
    let renames = format!("{device} {aside}\n{other} {device}\n");
    scratch.file("moved.json.renames", renames.as_bytes());
    let run = collected(&dir, &fio, &device, "moved");
    assert_eq!(
        text_at(&device),
        String::from_utf8_lossy(OTHER),
        "no byte reached the file that took the device's name"
    );
    assert_eq!(
        text_at(&aside),
        String::from_utf8_lossy(WRITTEN),
        "fio wrote the held device"
    );
    let refusal = format!(
        "measure-judge: fio-run: {device:?} names another file behind fio's exit: {} ahead of it, \
         {} behind it\n",
        identities[0], identities[1]
    );
    assert_eq!((run.status.code(), stderr(&run)), (Some(1), refusal));
    assert!(run.stdout.is_empty());
    handed(&dir, "moved");
    for end in ["receipt", "receipt.part"] {
        let gone = lookup_error(&dir.join(format!("moved.{end}")));
        assert_eq!(gone, Some(std::io::ErrorKind::NotFound), "moved.{end}");
    }
}

const PLANTED: &str = "a file of the directory that took the name\n";

/// `Taker` is what takes a directory's name behind its open: nothing, or another directory, which is
/// empty or holds a file of the name given.
enum Taker<'n> {
    Nothing,
    Empty,
    With(&'n str),
}

/// `replaced` runs `fio-run` with the job file, the output and the receipt in the directories `job`,
/// `output` and `receipt` of `scratch`: at `r.fio`, `r.json` and `r.receipt`, and each at the one name
/// `r.json` where `taker` is nothing. Ahead of its first open the stand-in moves the directory `name`
/// to `held` and puts `taker` at its name. `replaced` returns the run and the refusal that names
/// `name`.
fn replaced(scratch: &Bench, name: &str, taker: &Taker<'_>) -> (Output, String) {
    use std::os::unix::fs::MetadataExt;
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    for made in ["job", "output", "receipt", "other"] {
        fs::create_dir(dir.join(made)).expect("the directory is made");
    }
    if let Taker::With(planted) = taker {
        scratch.file(&format!("other/{planted}"), PLANTED.as_bytes());
    }
    let [named, other, held] = [name, "other", "held"].map(|name| scratch_path(&dir, name));
    let identities = [&named, &other].map(|directory| {
        let stat = fs::metadata(directory).expect("the directory's metadata reads");
        let (dev, ino) = (stat.dev(), stat.ino());
        format!("DirectoryIdentity {{ dev: {dev}, ino: {ino} }}")
    });
    let moved = format!("{named} {held}\n");
    let (refusal, renames) = match taker {
        Taker::Nothing => (
            format!("{named:?}: No such file or directory (os error 2)"),
            moved,
        ),
        Taker::Empty | Taker::With(_) => (
            format!(
                "{named:?} names another directory behind fio's exit: {} ahead of it, {} behind it",
                identities[0], identities[1]
            ),
            format!("{moved}{other} {named}\n"),
        ),
    };
    let device = scratch.file("a.img", b"");
    scratch.file("r.json.report", named_output(&device).as_bytes());
    scratch.file("r.json.renames", renames.as_bytes());
    scratch.file("r.json.fds", b"");
    let [job, receipt] = match taker {
        Taker::Nothing => ["job/r.json", "receipt/r.json"],
        Taker::Empty | Taker::With(_) => ["job/r.fio", "receipt/r.receipt"],
    };
    let run = judge(
        &RunArgs {
            workload: &path("workload.json"),
            device: &device,
            fio: &fio,
            job: &scratch_path(&dir, job),
            output: &scratch_path(&dir, "output/r.json"),
            receipt: &scratch_path(&dir, receipt),
        }
        .args(),
    );
    (run, format!("measure-judge: fio-run: {refusal}\n"))
}

/// `entries` returns the names in the directory `name` of `dir`, in order.
fn entries(dir: &Path, name: &str) -> Vec<String> {
    let listed = fs::read_dir(dir.join(name)).expect("the directory lists");
    let mut names: Vec<String> = listed
        .map(|entry| entry.expect("the entry reads").file_name())
        .map(|name| name.into_string().expect("UTF-8"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_job_directory_replaced_behind_its_open_gives_fio_no_other_job_text() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let (run, refusal) = replaced(&scratch, "job", &Taker::With("r.fio"));
    assert_eq!(
        text_at(dir.join("r.json.job")),
        text_at(golden("job.fio")),
        "fio read the job text that fio-run wrote"
    );
    assert_eq!((run.status.code(), stderr(&run)), (Some(1), refusal));
    assert_eq!(text_at(dir.join("job/r.fio")), PLANTED);
    assert_eq!(entries(&dir, "receipt"), Vec::<String>::new());
}

#[test]
fn an_output_directory_replaced_behind_its_open_has_no_file_written_or_truncated() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let (run, refusal) = replaced(&scratch, "output", &Taker::With("r.json"));
    assert_eq!(
        text_at(dir.join("output/r.json")),
        PLANTED,
        "the file at the output's name keeps its bytes"
    );
    assert_eq!((run.status.code(), stderr(&run)), (Some(1), refusal));
    let [word, ..] = handed(&dir, "r");
    assert_eq!(
        text_at(dir.join("held/r.json")),
        named_output(&word),
        "fio wrote the held output"
    );
    assert_eq!(entries(&dir, "receipt"), Vec::<String>::new());
}

#[test]
fn a_receipt_directory_replaced_behind_its_open_gains_no_entry_and_the_held_one_keeps_no_stage() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let (run, refusal) = replaced(&scratch, "receipt", &Taker::Empty);
    assert_eq!(
        entries(&dir, "held"),
        Vec::<String>::new(),
        "the held directory keeps no .part name and no receipt"
    );
    assert_eq!(entries(&dir, "receipt"), Vec::<String>::new());
    assert_eq!((run.status.code(), stderr(&run)), (Some(1), refusal));
    let held = text_at(dir.join("r.json.fds.seen"));
    let stage = scratch_path(&dir, "held/r.receipt.part");
    assert_eq!(
        held.lines().filter(|open| *open == stage).count(),
        1,
        "while fio runs the .part file stands in the directory held for the receipt: {held}"
    );
}

#[test]
fn a_receipt_directory_moved_away_behind_its_open_refuses_the_run_and_keeps_no_stage() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let (run, refusal) = replaced(&scratch, "receipt", &Taker::Nothing);
    assert_eq!((run.status.code(), stderr(&run)), (Some(1), refusal));
    assert_eq!(
        entries(&dir, "held"),
        Vec::<String>::new(),
        "the held directory keeps no .part name and no receipt"
    );
    let gone = lookup_error(&dir.join("receipt"));
    assert_eq!(gone, Some(std::io::ErrorKind::NotFound));
}

/// `descriptor_limited` bounds the descriptors that `command` holds open at one time to `count`.
fn descriptor_limited(command: &mut Command, count: u64) {
    use std::os::unix::process::CommandExt;
    let bound = libc::rlimit {
        rlim_cur: count,
        rlim_max: count,
    };
    // SAFETY: the closure runs in the child between fork and exec. It calls `setrlimit`, a
    // system call that takes no lock and allocates nothing, and reads `errno`.
    unsafe {
        command.pre_exec(move || match libc::setrlimit(libc::RLIMIT_NOFILE, &bound) {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        });
    }
}

/// The case raises the bound of open descriptors one at a time, from 3, until a run's refusal names
/// the descriptor directory: that run held every descriptor of the steps ahead of that open and had
/// none left for it. It runs with two devices, since the reads ahead of the devices' opens hold
/// two descriptors at one time and one device leaves the descriptor directory the second. Each run
/// takes names of its own, so a file that a run under another bound made stands apart.
#[test]
fn a_descriptor_directory_that_does_not_open_refuses_the_run_ahead_of_every_create() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let (first, second) = (scratch.file("a.img", b""), scratch.file("b.img", b""));
    let devices = scratch.file("devices.txt", format!("{first}\n{second}\n").as_bytes());
    let (workload, shape) = (path("workload.json"), path("shape.json"));
    let unopened = "measure-judge: fio-run: /proc/self/fd: Too many open files (os error 24)\n";
    let refused = (3..32).find_map(|count| {
        let name = format!("bound-{count}");
        let at = |end: &str| scratch_path(&dir, &format!("{name}.{end}"));
        let (job, output, receipt) = (at("fio"), at("json"), at("receipt"));
        let mut command = judge_command(&[
            "fio-run",
            "--workload",
            &workload,
            "--shape",
            &shape,
            "--devices",
            &devices,
            "--fio",
            &fio,
            "--job",
            &job,
            "--output",
            &output,
            "--receipt",
            &receipt,
        ]);
        descriptor_limited(&mut command, count);
        let run = crate::restart::bounded(command, std::time::Duration::from_secs(120));
        (stderr(&run) == unopened).then_some((name, run))
    });
    let (name, run) = refused.expect("one bound leaves the descriptor directory no descriptor");
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    unmade(&dir, &name);
}

#[test]
fn fio_run_takes_one_device_or_a_shape_with_its_devices() {
    let (workload, file) = (path("workload.json"), path("shape.json"));
    let rest = [
        "--fio",
        "/f",
        "--job",
        "./j",
        "--output",
        "./o",
        "--receipt",
        "r",
    ];
    let cases: [(&[&str], &str); 4] = [
        (
            &["--device", "d", "--shape", &file],
            "--device stands with neither --shape nor --devices",
        ),
        (
            &["--device", "d", "--devices", &file],
            "--device stands with neither --shape nor --devices",
        ),
        (&["--shape", &file], "--devices is missing"),
        (&["--devices", &file], "--shape is missing"),
    ];
    for (target, fault) in cases {
        let args: Vec<&str> = ["fio-run", "--workload", &workload]
            .into_iter()
            .chain(target.iter().copied())
            .chain(rest)
            .collect();
        let run = judge(&args);
        assert_eq!(run.status.code(), Some(2), "{args:?}");
        assert!(run.stdout.is_empty(), "{args:?}");
        let text = stderr(&run);
        let first = text.lines().next().unwrap_or_default();
        assert_eq!(first, format!("measure-judge: {fault}"), "{args:?}");
    }
}

fn shape_template(stamp: u64) -> String {
    let recorded = String::from_utf8(read(&golden("fio-shape.json"))).expect("UTF-8");
    let names = [
        "\"filename\" : \"stand-in-0\"",
        "\"filename\" : \"stand-in\\\\:1\"",
    ];
    let stamped = "\"timestamp\" : 1796297792,";
    assert_eq!(recorded.matches(stamped).count(), 1);
    let mut template = recorded.replacen(stamped, &format!("\"timestamp\" : {stamp},"), 1);
    for (at, name) in names.iter().enumerate() {
        assert_eq!(template.matches(name).count(), 3, "{name}");
        template = template.replace(name, &format!("\"filename\" : \"@{at}@\""));
    }
    template
}

fn shape_judged(devices: &str, output: &str, receipt: Option<&str>, shape: &str) -> Output {
    let workload = path("workload.json");
    let mut args = vec![
        "fio-shape",
        "--workload",
        &workload,
        "--shape",
        shape,
        "--devices",
        devices,
        "--output",
        output,
    ];
    args.extend(receipt.iter().flat_map(|receipt| ["--receipt", *receipt]));
    judge(&args)
}

#[test]
fn fio_shape_judges_an_output_under_the_receipt_of_its_run_and_refuses_each_other_pair() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let at = |name: &str, end: &str| scratch_path(&dir, &format!("{name}.{end}"));
    let shape = path("shape.json");
    let ran = |name: &str, stamp: u64| -> String {
        let files = [0, 1].map(|at| scratch.file(&format!("{name}-{at}.img"), b""));
        let devices = scratch.file(&format!("{name}.txt"), files.join("\n").as_bytes());
        let devices = {
            fs::write(&devices, format!("{}\n{}\n", files[0], files[1])).expect("the names");
            devices
        };
        scratch.file(
            &format!("{name}.json.template"),
            shape_template(stamp).as_bytes(),
        );
        let run = shape_run(&dir, &fio, &devices, name);
        assert_eq!(stderr(&run), "", "{name}");
        assert_eq!(run.status.code(), Some(0), "{name}");
        devices
    };
    let (devices, other_devices) = (ran("one", 1_796_297_792), ran("two", 1_796_297_793));
    let (output, receipt) = (at("one", "json"), at("one", "receipt"));
    assert_ne!(
        read(Path::new(&output)),
        read(Path::new(&at("two", "json")))
    );

    let run = shape_judged(&devices, &output, Some(&receipt), &shape);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("raw-shape-measures.txt")));
    let golden_notes = String::from_utf8(read(&golden("raw-shape-notes.txt"))).expect("UTF-8");
    let files = String::from_utf8(read(Path::new(&devices))).expect("UTF-8");
    let files: Vec<&str> = files.lines().collect();
    let notes = golden_notes
        .replace("\"stand-in-0\"", &format!("{:?}", files[0]))
        .replace("\"stand-in\\\\:1\"", &format!("{:?}", files[1]));
    assert_ne!(notes, golden_notes);
    assert_eq!(stderr(&run), notes);

    let bare = shape_judged(&devices, &output, None, &shape);
    assert_eq!(bare.status.code(), Some(1), "{}", stderr(&bare));
    let unnamed = format!(
        "measure-judge: {output:?}: job prefill-0: its options are not the job file's: at the \
         first that differs the job file gives filename={} and the output gives \
         filename=/proc/self/fd/0/",
        files[0].replace(':', "\\:"),
    );
    let said = stderr(&bare);
    let held = said
        .strip_prefix(&unnamed)
        .and_then(|rest| rest.strip_suffix('\n'));
    assert!(
        held.is_some_and(|held| held.parse::<u32>().is_ok()),
        "{said}"
    );

    let text = String::from_utf8(read(Path::new(&receipt))).expect("UTF-8");
    let changed = {
        let recorded = String::from_utf8(read(Path::new(&output))).expect("UTF-8");
        let changed = recorded.replacen("1796297792638", "1796297792639", 1);
        assert_ne!(changed, recorded);
        scratch.file("changed.json", changed.as_bytes())
    };
    let form_1 = scratch.file(
        "form-1.receipt",
        text.replacen("\"form\": 2", "\"form\": 1", 1).as_bytes(),
    );
    let by_name = {
        let word = text.split("\"word\": \"").nth(1).expect("a word");
        let word = word.split('"').next().expect("the word's end");
        assert!(word.starts_with("/proc/self/fd/0/"), "{word}");
        scratch.file("named.receipt", text.replacen(word, files[0], 1).as_bytes())
    };
    let (padded, padded_word) = {
        let word = text.split("\"word\": \"").nth(1).expect("a word");
        let word = word.split('"').next().expect("the word's end");
        let number = word.strip_prefix("/proc/self/fd/0/").expect("a descriptor");
        let padded = format!("/proc/self/fd/0/0{number}");
        let receipt = text.replacen(&format!("\"{word}\""), &format!("\"{padded}\""), 1);
        (scratch.file("padded.receipt", receipt.as_bytes()), padded)
    };
    let deeper = scratch.file(
        "deeper.json",
        &read(&golden("shape.json"))
            .iter()
            .map(|byte| if *byte == b'3' { b'2' } else { *byte })
            .collect::<Vec<u8>>(),
    );
    assert_ne!(read(Path::new(&deeper)), read(&golden("shape.json")));
    let other_receipt = at("two", "receipt");
    let cases = [
        (
            shape_judged(&devices, &changed, Some(&receipt), &shape),
            &receipt,
            "the receipt is of another output".to_owned(),
        ),
        (
            shape_judged(&other_devices, &output, Some(&other_receipt), &shape),
            &other_receipt,
            "the receipt is of another output".to_owned(),
        ),
        (
            shape_judged(&devices, &output, Some(&other_receipt), &shape),
            &other_receipt,
            format!(
                "the receipt is of other devices: its devices[0] is {:?}, and line 1 of the \
                 devices file names {:?}",
                at("two-0", "img"),
                files[0]
            ),
        ),
        (
            shape_judged(&devices, &output, Some(&receipt), &deeper),
            &receipt,
            "the receipt is of another fio-shape-job text".to_owned(),
        ),
        (
            shape_judged(&devices, &output, Some(&form_1), &shape),
            &form_1,
            "the receipt is of form 1, not 2".to_owned(),
        ),
        (
            shape_judged(&devices, &output, Some(&by_name), &shape),
            &by_name,
            format!(
                "the receipt's devices[0].word {:?} is no /proc/self/fd/0/N of a descriptor \
                 number N",
                files[0]
            ),
        ),
        (
            shape_judged(&devices, &output, Some(&padded), &shape),
            &padded,
            format!(
                "the receipt's devices[0].word {padded_word:?} is no /proc/self/fd/0/N of a \
                 descriptor number N"
            ),
        ),
    ];
    for (at, (run, file, reason)) in cases.iter().enumerate() {
        assert_eq!(run.status.code(), Some(1), "case {at}: {}", stderr(run));
        assert!(run.stdout.is_empty(), "case {at}");
        let said = format!("measure-judge: {file:?}: {reason}\n");
        assert_eq!(stderr(run), said, "case {at}");
    }
    let raw = judge(&[
        "fio",
        "--workload",
        &path("workload.json"),
        "--output",
        &output,
        "--receipt",
        &receipt,
    ]);
    let form_2 = format!("measure-judge: {receipt:?}: the receipt is of form 2, not 1\n");
    assert_eq!((raw.status.code(), stderr(&raw)), (Some(1), form_2));
}

#[test]
fn an_output_whose_earlier_section_inherited_another_file_meets_no_targets_file() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let at = |name: &str| dir.join(name).to_str().expect("UTF-8").to_owned();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let other = at("b.img");
    let first = named_output(&device);
    let stamp = "\"timestamp\" : 1796000000,";
    assert_eq!(first.matches(stamp).count(), 1);
    let second = first.replacen(stamp, "\"timestamp\" : 1796000001,", 1);
    scratch.file("first.json.report", first.as_bytes());
    scratch.file("second.json.report", second.as_bytes());
    let job = read(&golden("job.fio"));
    let text = String::from_utf8(job.clone()).expect("UTF-8");
    assert_eq!(text.matches("\n[read]\n").count(), 1);
    let inherited = format!(
        "[global]\nfilename={other}\n\n{}",
        text.replacen(
            "\n[read]\n",
            &format!("\n[global]\nfilename={device}\n\n[read]\n"),
            1
        )
    );
    let inherited_job = scratch.file("second.fio", inherited.as_bytes());
    let second_output = at("second.json");
    let by_hand = Command::new(&fio)
        .args(&invoked(&fio, &device, &second_output, &inherited_job)[1..])
        .stdin(Stdio::null())
        .status()
        .expect("the stand-in starts");
    assert!(by_hand.success(), "{by_hand}");
    assert_eq!(read(Path::new(&second_output)), second.as_bytes());
    let (workload, targets) = (path("workload.json"), raw_targets(&scratch));
    let judged = |output: &str, receipt: Option<&str>| {
        let mut args = vec!["fio", "--workload", &workload, "--output", output];
        args.extend(["--targets", &targets]);
        if let Some(receipt) = receipt {
            args.extend(["--receipt", receipt]);
        }
        judge(&args)
    };
    let refused = |run: &Output, reason: &str| {
        assert_eq!(run.status.code(), Some(1), "{reason}: {}", stderr(run));
        assert!(run.stdout.is_empty(), "{reason}");
        assert!(stderr(run).contains(reason), "{reason}: {}", stderr(run));
    };
    let unbound = "the output has no receipt, so it meets no targets file: unbound";
    refused(&judged(&second_output, None), unbound);
    let run = collected(&dir, &fio, &device, "first");
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    let (first_output, first_job) = (at("first.json"), at("first.fio"));
    let [word, opened_output, opened_job] = handed(&dir, "first");
    let vector = invoked(&fio, &word, &opened_output, &opened_job);
    let recorded: Vec<u8> = vector[1..]
        .iter()
        .flat_map(|word| [word.as_bytes(), b"\0"].concat())
        .collect();
    assert_eq!(read(&dir.join("first.json.args")), recorded);
    assert_eq!(read(&dir.join("first.json.job")), job);
    let first = named_output(&word);
    assert_eq!(read(Path::new(&first_output)), first.as_bytes());
    let stat = fs::metadata(&device).expect("the device's metadata reads");
    let identity = (
        std::os::unix::fs::MetadataExt::dev(&stat),
        std::os::unix::fs::MetadataExt::ino(&stat),
        SPAN,
    );
    let vector = invoked(&fio, &word, &first_output, &first_job);
    let named = [device.as_str(), &word];
    let receipt = receipt_text(&job, &vector, named, first.as_bytes(), identity);
    assert_eq!(read(&dir.join("first.receipt")), receipt.as_bytes());
    assert!(!dir.join("first.receipt.part").exists());
    let first_receipt = at("first.receipt");
    let run = judged(&first_output, Some(&first_receipt));
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("raw-measures.txt")));
    refused(
        &judged(&second_output, Some(&first_receipt)),
        "the receipt is of another output",
    );
    let arguments = invoked(&fio, &word, &second_output, &inherited_job);
    let changed = receipt_text(
        inherited.as_bytes(),
        &arguments,
        named,
        second.as_bytes(),
        identity,
    );
    let changed = scratch.file("changed.receipt", changed.as_bytes());
    refused(
        &judged(&second_output, Some(&changed)),
        "the receipt is of another fio-job text",
    );
    let of_other = receipt_text(&job, &arguments, named, second.as_bytes(), identity);
    let of_other = scratch.file("other.receipt", of_other.as_bytes());
    let named = format!(
        "the output's global file name {device:?} is not the receipt's device word {word:?}"
    );
    refused(&judged(&second_output, Some(&of_other)), &named);
}

#[test]
fn fio_run_refuses_an_executable_text_file_with_no_interpreter_line_and_writes_no_receipt() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let device = scratch.sparse("a.img", SPAN);
    let body = STAND_IN
        .strip_prefix("#!/bin/sh\n")
        .expect("the stand-in opens with its interpreter line");
    let script = stand_in(&dir);
    let neither = "the file opens with neither the ELF magic nor \"#!\"";
    let unnamed = "the file's \"#!\" line names no interpreter whole in its first 256 bytes";
    let blanks = format!("#!{}\0\n", " ".repeat(253));
    for (name, first, reason) in [
        ("text", "", neither),
        ("bare", "#!\n", unnamed),
        ("blanks", &blanks, unnamed),
    ] {
        let fio = dir.join(format!("{name}-fio"));
        crate::stand_in::executable(&fio, &format!("{first}{body}"));
        let fio = fio.to_str().expect("UTF-8");
        let report = named_output(&device);
        scratch.file(&format!("{name}.json.report"), report.as_bytes());
        let run = collected(&dir, fio, &device, name);
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{name}");
        let refusal = format!("--fio {fio:?}: {reason}");
        assert!(stderr(&run).contains(&refusal), "{name}: {}", stderr(&run));
        unmade(&dir, name);
    }
    let report = named_output(&device);
    scratch.file("script.json.report", report.as_bytes());
    let run = collected(&dir, &script, &device, "script");
    let shown = stderr(&run);
    assert_eq!(run.status.code(), Some(0), "the same body: {shown}");
    bound(&dir, &script, &device, "script");
}

#[test]
fn a_fio_is_taken_where_it_opens_with_the_elf_magic_or_a_line_that_names_an_interpreter() {
    use kestrike_tools::tools::measure_judge::kernel_form;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let neither = "the file opens with neither the ELF magic nor \"#!\"";
    let unnamed = "the file's \"#!\" line names no interpreter whole in its first 256 bytes";
    let long = |name: usize, behind: &str| format!("#!/{}{behind}", "a".repeat(name));
    let blanks = format!("#!{}/bin/sh\n", " ".repeat(254));
    let blanks_to_a_nul = format!("#!{}\0", " ".repeat(253));
    let heads: [(&str, Vec<u8>, Option<&str>); 31] = [
        ("elf", b"\x7fELF".to_vec(), None),
        ("elf-longer", b"\x7fELF\x02\x01\x01".to_vec(), None),
        ("script", b"#!/bin/sh\n".to_vec(), None),
        ("script-unended", b"#!/bin/sh".to_vec(), None),
        ("script-blanks", b"#! \t /bin/sh -e\n".to_vec(), None),
        ("script-one-byte", b"#!a".to_vec(), None),
        ("line-of-256", long(252, "\n").into_bytes(), None),
        (
            "cut-behind-a-blank",
            long(100, " -e ").repeat(4).into_bytes(),
            None,
        ),
        ("unended-of-255", long(252, "").into_bytes(), None),
        ("name-to-a-nul", b"#!/bin/sh\0\n".to_vec(), None),
        (
            "name-to-a-nul-in-byte-256",
            long(252, "\0").into_bytes(),
            None,
        ),
        ("bare", b"#!".to_vec(), Some(unnamed)),
        ("bare-line", b"#!\n/bin/sh\n".to_vec(), Some(unnamed)),
        ("blank-line", b"#! \t \n/bin/sh\n".to_vec(), Some(unnamed)),
        ("blanks-alone", b"#! \t ".to_vec(), Some(unnamed)),
        ("blanks-to-the-bound", blanks.into_bytes(), Some(unnamed)),
        (
            "blanks-to-a-nul-in-byte-256",
            blanks_to_a_nul.into_bytes(),
            Some(unnamed),
        ),
        ("nul-first", b"#!\0/bin/sh\n".to_vec(), Some(unnamed)),
        (
            "blanks-to-a-nul",
            b"#! \t \0/bin/sh\n".to_vec(),
            Some(unnamed),
        ),
        ("nul-alone", b"#!\0".to_vec(), Some(unnamed)),
        ("unended-of-256", long(253, "").into_bytes(), Some(unnamed)),
        ("cut-name", long(254, "").into_bytes(), Some(unnamed)),
        ("cut-long-name", long(400, "\n").into_bytes(), Some(unnamed)),
        ("empty", Vec::new(), Some(neither)),
        ("hash", b"#".to_vec(), Some(neither)),
        ("elf-short", b"\x7fEL".to_vec(), Some(neither)),
        ("elf-case", b"\x7fELf".to_vec(), Some(neither)),
        ("elf-behind", b"ELF\x7f".to_vec(), Some(neither)),
        ("blank-first", b" #!/bin/sh\n".to_vec(), Some(neither)),
        ("line-first", b"\n#!/bin/sh\n".to_vec(), Some(neither)),
        ("words", b"echo ran\nexit 0\n".to_vec(), Some(neither)),
    ];
    for (name, head, refusal) in heads {
        let file = scratch.file(&format!("{name}.head"), &head);
        let expected = match refusal {
            None => Ok(()),
            Some(reason) => Err(format!("--fio {file:?}: {reason}")),
        };
        assert_eq!(kernel_form(Path::new(&file)), expected, "{name}");
    }
    let absent = dir.join("no-fio");
    let refusal = kernel_form(&absent).expect_err("an absent file is refused");
    assert!(refusal.contains("No such file or directory"), "{refusal}");
    assert_eq!(
        kernel_form(&dir),
        Err(format!("--fio {dir:?}: the name is of no regular file")),
        "a directory"
    );
    let pipe = super::fifo(&dir, "pipe-fio");
    let (sent, taken) = std::sync::mpsc::channel();
    let named = pipe.clone();
    std::thread::spawn(move || sent.send(kernel_form(&named)));
    let refusal = taken
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("a FIFO with no writer is refused within five seconds");
    assert_eq!(
        refusal,
        Err(format!("--fio {pipe:?}: the name is of no regular file"))
    );
}

#[test]
fn fio_run_starts_a_fio_that_it_cannot_read_and_no_shell_runs_a_text_file_that_it_cannot_read() {
    use kestrike_tools::tools::measure_judge::kernel_form;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let device = scratch.sparse("a.img", SPAN);
    let body = STAND_IN
        .strip_prefix("#!/bin/sh\n")
        .expect("the stand-in opens with its interpreter line");
    let closed = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        crate::stand_in::executable_mode(&path, bytes, 0o111);
        let unread = fs::File::open(&path).map_err(|error| error.kind()).err();
        (path.to_str().expect("UTF-8").to_owned(), unread)
    };
    let absent = Some(std::io::ErrorKind::NotFound);
    let (elf, elf_unread) = closed("true", &read(Path::new("/usr/bin/true")));
    let run = collected(&dir, &elf, &device, "elf");
    let shown = stderr(&run);
    assert_eq!(run.status.code(), Some(1), "a copy of true: {shown}");
    assert!(run.stdout.is_empty(), "a copy of true");
    assert!(
        shown.contains("the output is empty"),
        "a copy of true starts, exits 0 and leaves the output empty: {shown}"
    );
    assert_eq!(read(&dir.join("elf.fio")), read(&golden("job.fio")));
    assert!(read(&dir.join("elf.json")).is_empty());
    for end in ["receipt", "receipt.part"] {
        let gone = lookup_error(&dir.join(format!("elf.{end}")));
        assert_eq!(gone, absent, "elf.{end}");
    }
    assert_eq!(kernel_form(Path::new(&elf)), Ok(()), "a copy of true");
    let (text, text_unread) = closed("text-fio", body.as_bytes());
    let denied = Some(std::io::ErrorKind::PermissionDenied);
    if elf_unread != denied || text_unread != denied {
        println!("skip: this process opens a file of mode 0111 for reading");
        return;
    }
    assert_eq!(kernel_form(Path::new(&text)), Ok(()), "a text file");
    let report = named_output(&device);
    scratch.file("text.json.report", report.as_bytes());
    let run = collected(&dir, &text, &device, "text");
    let shown = stderr(&run);
    assert_eq!(run.status.code(), Some(1), "a text file: {shown}");
    assert!(run.stdout.is_empty(), "a text file");
    assert!(
        shown.contains("fio ended with exit status: "),
        "a text file is started and no shell reads it: {shown}"
    );
    for end in ["json.starts", "json.args", "receipt", "receipt.part"] {
        let gone = lookup_error(&dir.join(format!("text.{end}")));
        assert_eq!(gone, absent, "text.{end}");
    }
}

#[test]
fn fio_run_leaves_no_receipt_where_fio_fails_or_a_step_is_refused() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    for name in ["failed", "swapped", "relative"] {
        scratch.file(
            &format!("{name}.json.report"),
            named_output(&device).as_bytes(),
        );
    }
    scratch.file("failed.json.status", b"3");
    scratch.sparse("swapped.json.swap", SPAN);
    scratch.file("taken.json", b"");
    let no_receipt = |name: &str, run: &Output, reason: &str| {
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(run));
        assert!(run.stdout.is_empty(), "{name}");
        assert!(
            stderr(run).contains(reason),
            "{name} {reason}: {}",
            stderr(run)
        );
        let receipt = dir.join(format!("{name}.receipt"));
        assert!(fs::symlink_metadata(&receipt).is_err(), "{name}");
    };
    let unstarted = dir.join("no-fio").to_str().expect("UTF-8").to_owned();
    no_receipt(
        "unstarted",
        &collected(&dir, &unstarted, &device, "unstarted"),
        "No such file or directory",
    );
    unmade(&dir, "unstarted");
    let assigned = dir.join("a=b").to_str().expect("UTF-8").to_owned();
    no_receipt(
        "assigned",
        &collected(&dir, &assigned, &device, "assigned"),
        "is no absolute path with no '=', which /usr/bin/env takes as the program",
    );
    for made in ["assigned.fio", "assigned.json", "assigned.receipt.part"] {
        let gone = lookup_error(&dir.join(made));
        assert_eq!(gone, Some(std::io::ErrorKind::NotFound), "{made}");
    }
    let run = collected(&dir, &fio, &device, "failed");
    no_receipt("failed", &run, "fio ended with exit status: 3");
    let report = named_output(&handed(&dir, "failed")[0]);
    assert_eq!(read(&dir.join("failed.json")), report.as_bytes());
    let lost = scratch.sparse("lost.img", SPAN);
    scratch.file("lost.json.report", named_output(&lost).as_bytes());
    scratch.file("lost.json.status", b"3");
    scratch.file("lost.json.gone", b"");
    let run = collected(&dir, &fio, &lost, "lost");
    assert_eq!(
        lookup_error(Path::new(&lost)),
        Some(std::io::ErrorKind::NotFound),
        "the stand-in removes the device's name ahead of its exit"
    );
    no_receipt("lost", &run, "fio ended with exit status: 3");
    assert!(
        !stderr(&run).contains("No such file or directory"),
        "fio's status is refused ahead of the second read of the device: {}",
        stderr(&run)
    );
    scratch.file("empty.json.empty", b"");
    let run = collected(&dir, &fio, &device, "empty");
    no_receipt("empty", &run, "the output is empty");
    assert!(!dir.join("empty.receipt.part").exists());
    let mut wired = judge_command(
        &RunArgs {
            workload: &path("workload.json"),
            device: "/dev/stdout",
            fio: &fio,
            job: dir.join("stdout.fio").to_str().expect("UTF-8"),
            output: dir.join("stdout.json").to_str().expect("UTF-8"),
            receipt: dir.join("stdout.receipt").to_str().expect("UTF-8"),
        }
        .args(),
    );
    let (out, err) = (dir.join("wired.out"), dir.join("wired.err"));
    let file = |path: &Path| fs::File::create_new(path).expect("the stream file is made");
    let status = wired
        .stdout(file(&out))
        .stderr(file(&err))
        .status()
        .expect("the binary starts");
    assert_eq!(status.code(), Some(1));
    let text = String::from_utf8(read(&err)).expect("UTF-8");
    assert_eq!(
        text,
        "measure-judge: fio-run: \"/dev/stdout\" resolves through /proc or another procfs mount, \
         where a name can name another file at a later step of fio-run\n"
    );
    assert!(read(&out).is_empty());
    assert!(!dir.join("stdout.fio").exists());
    assert!(!dir.join("stdout.json.args").exists());
    let run = collected(&dir, &fio, &device, "swapped");
    no_receipt("swapped", &run, "names another file behind fio's exit");
    assert!(dir.join("swapped.json").exists());
    let missing = dir.join("missing.img").to_str().expect("UTF-8").to_owned();
    let run = collected(&dir, &fio, &missing, "missing");
    no_receipt("missing", &run, "No such file or directory");
    let run = collected(&dir, &fio, dir.to_str().expect("UTF-8"), "directory");
    no_receipt(
        "directory",
        &run,
        "names neither a block device nor a regular file",
    );
    no_receipt(
        "taken",
        &collected(&dir, &fio, &device, "taken"),
        "exists, and fio-run takes a new name",
    );
    for name in ["missing", "directory", "taken"] {
        assert!(!dir.join(format!("{name}.fio")).exists(), "{name}");
        assert!(!dir.join(format!("{name}.json.args")).exists(), "{name}");
    }
    let workload = path("workload.json");
    let run = judge(
        &RunArgs {
            workload: &workload,
            device: &device,
            fio: &fio,
            job: "relative.fio",
            output: "./relative.json",
            receipt: "relative.receipt",
        }
        .args(),
    );
    no_receipt(
        "relative",
        &run,
        "--job \"relative.fio\" stands with no ./ ahead of it and as no absolute path",
    );
    let closed = dir.join("closed");
    fs::create_dir(&closed).expect("the directory is made");
    let close = |mode: u32| {
        let permissions = std::os::unix::fs::PermissionsExt::from_mode(mode);
        fs::set_permissions(&closed, permissions).expect("the mode is set");
    };
    close(0o500);
    let unmade_job = scratch_path(&closed, "c.fio");
    let names = ["c.json", "c.receipt"].map(|name| scratch_path(&dir, name));
    scratch.file("c.json.report", named_output(&device).as_bytes());
    let run = judge(
        &RunArgs {
            workload: &workload,
            device: &device,
            fio: &fio,
            job: &unmade_job,
            output: &names[0],
            receipt: &names[1],
        }
        .args(),
    );
    close(0o700);
    let made = match lookup_error(Path::new(&unmade_job)) {
        None => true,
        Some(std::io::ErrorKind::NotFound) => false,
        Some(other) => panic!("the job's name is unread: {other:?}"),
    };
    if made {
        fs::remove_file(&unmade_job).expect("the job file is removed");
    }
    fs::remove_dir(&closed).expect("the directory is removed");
    let others = ["c.json", "c.receipt", "c.receipt.part", "c.json.starts"]
        .map(|name| lookup_error(&dir.join(name)));
    if made {
        assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
        assert_eq!(
            others,
            [None, None, Some(std::io::ErrorKind::NotFound), None],
            "the job file is made, and the run publishes its receipt"
        );
        println!("skip: this account makes a name in a directory of mode 0500");
    } else {
        assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
        assert_eq!(
            stderr(&run),
            format!(
                "measure-judge: fio-run: {:?}: Permission denied (os error 13)\n",
                Path::new(&unmade_job)
            )
        );
        assert_eq!(
            others,
            [Some(std::io::ErrorKind::NotFound); 4],
            "the job file is the first create, so a job file that is not made leaves no output, \
             no receipt, no .part name and no start of fio"
        );
    }
    let run = judge(&["fio-run", "--workload", &workload, "--device", &device]);
    assert_eq!(run.status.code(), Some(2), "{}", stderr(&run));
    assert!(
        stderr(&run).contains("--fio is missing"),
        "{}",
        stderr(&run)
    );
    let text = manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    for sentence in [
        "refuses where two of --job, --output, --receipt and the name of --receipt with .part \
         behind it name one file of one directory, compared by the held directories' device and \
         inode and the last name, or where one of them exists,",
        "makes --job with the fio-job text, --output empty and the .part name, each by an \
         exclusive create at mode 0644, which the kernel reduces by the process's umask or, in a \
         directory with a default ACL, sets from 0644 and that ACL in the umask's place;",
        "requires that --output still names the file it made, which fio truncates and writes, \
         refuses it empty, syncs it and its directory and reads it under its 16 MiB bound \
         through the descriptor of its create;",
        "A failed start, a status other than 0, an end by a signal or a step refused ahead of the \
         link publishes no receipt and exits 1, and fio-run writes nothing to standard output. A \
         refusal behind the creates leaves the job file and the output and removes the .part \
         name where it still names the file fio-run staged; where the check before the link or \
         the check ahead of the removal finds that the name names another file, is absent or is \
         unread, the name stays as it is and standard error says which; where the unlink reports \
         an error, fio-run reads the name once more, unlinks nothing further, and standard error \
         says whether the name then holds the staged file, is absent, names another file or is \
         unread; so a run after it names new paths.",
        "Where the directory of --receipt is not synced behind the link, fio-run removes the \
         receipt again and exits 1; where the unlink of that removal reports an error, fio-run \
         reads --receipt once more, and standard error says that the receipt stands and binds \
         the output where the name still holds the staged file, and otherwise that the name is \
         absent, names another file or is unread; where the name is absent behind that unlink, \
         fio-run syncs the directory as it does behind an unlink that reports no error; where \
         --receipt names another file, is absent \
         or is unread ahead of the unlink, standard error says that instead and fio-run unlinks \
         nothing; and where the sync of the directory behind the unlink fails, standard error \
         says that the removal is not synced.",
        "where --receipt names another file, is absent or is unread, fio-run exits 1, says which \
         and leaves the name as it is.",
        "A run ended by a signal to fio-run can leave the job file, the output, the .part name \
         and, where the signal arrives behind the link, the receipt.",
        "fio starts in fio-run's process group, and fio-run sends it no signal; fio's job \
         processes can run in sessions of their own. A caller that ends a run starts fio-run in \
         a process group of its own, ends that group and waits until no process of the run, \
         fio's jobs included, uses DEVICE before DEVICE is used again.",
        "A receipt is the runner's record of one fio process and no proof against a forged \
         receipt or output.",
        "With --targets and no receipt it refuses the output as unbound, ahead of a read of the \
         targets file.",
        "With no --targets and no receipt it prints the seven lines, and standard error calls \
         them diagnostic",
    ] {
        assert_eq!(flat.matches(sentence).count(), 1, "{sentence}: {text}");
    }
    let short = scratch.sparse("short.img", 4096);
    scratch.file("short.json.report", named_output(&short).as_bytes());
    scratch.file("short.json.fds", b"");
    let run = collected(&dir, &fio, &short, "short");
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let held = String::from_utf8(read(&dir.join("short.json.fds.seen"))).expect("UTF-8");
    assert_eq!(
        held.lines().filter(|open| *open == short).count(),
        1,
        "fio-run holds one descriptor of the device open while fio runs: {held}"
    );
    let receipt = String::from_utf8(read(&dir.join("short.receipt"))).expect("UTF-8");
    assert!(
        receipt.contains("\"type\": \"regular\", \"length\": 4096}"),
        "{receipt}"
    );
    let grown = scratch.sparse("grown.img", 4096);
    scratch.file("grown.json.report", named_output(&grown).as_bytes());
    scratch.file("grown.json.grow", SPAN.to_string().as_bytes());
    let run = collected(&dir, &fio, &grown, "grown");
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let receipt = String::from_utf8(read(&dir.join("grown.receipt"))).expect("UTF-8");
    let length = format!("\"type\": \"regular\", \"length\": {SPAN}}}");
    assert!(receipt.contains(&length), "{receipt}");
    scratch.file("killed.json.report", named_output(&device).as_bytes());
    scratch.file("killed.json.kill", b"");
    let run = collected(&dir, &fio, &device, "killed");
    no_receipt("killed", &run, "fio ended with signal: 9");
    assert_eq!(
        read(&dir.join("killed.json")),
        named_output(&handed(&dir, "killed")[0]).as_bytes()
    );
    let planted = b"a receipt that another writer placed";
    scratch.file("planted.json.report", named_output(&device).as_bytes());
    scratch.file("planted.json.plant", planted);
    let run = collected(&dir, &fio, &device, "planted");
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(
        stderr(&run).contains("the receipt is not written"),
        "{}",
        stderr(&run)
    );
    assert_eq!(read(&dir.join("planted.receipt")), planted);
    assert!(!dir.join("planted.receipt.part").exists());
    scratch.file("stale.receipt.part", b"");
    scratch.file("taken-receipt.receipt", planted);
    for (name, reason) in [
        (
            "stale",
            "stale.receipt.part\" exists, and fio-run takes a new name",
        ),
        (
            "taken-receipt",
            "taken-receipt.receipt\" exists, and fio-run takes a new name",
        ),
    ] {
        let run = collected(&dir, &fio, &device, name);
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
        assert!(stderr(&run).contains(reason), "{name}: {}", stderr(&run));
        assert!(!dir.join(format!("{name}.fio")).exists(), "{name}");
    }
    assert_eq!(read(&dir.join("taken-receipt.receipt")), planted);
    scratch.file("taken-job.fio", planted);
    let run = collected(&dir, &fio, &device, "taken-job");
    no_receipt(
        "taken-job",
        &run,
        "taken-job.fio\" exists, and fio-run takes a new name",
    );
    assert_eq!(read(&dir.join("taken-job.fio")), planted);
    for made in [
        "taken-job.json",
        "taken-job.json.args",
        "taken-job.receipt.part",
    ] {
        assert!(!dir.join(made).exists(), "{made}");
    }
    let one = dir.join("one.json").to_str().expect("UTF-8").to_owned();
    let receipt = dir.join("one.receipt").to_str().expect("UTF-8").to_owned();
    let relative_fio = ["./fio", &fio];
    let reasons = [
        "measure-judge: fio-run: --fio \"./fio\" stands as no absolute path\n",
        "the receipt's .part name are one file",
    ];
    for (fio, reason) in relative_fio.into_iter().zip(reasons) {
        let run = judge(
            &RunArgs {
                workload: &workload,
                device: &device,
                fio,
                job: &one,
                output: &one,
                receipt: &receipt,
            }
            .args(),
        );
        assert_eq!(run.status.code(), Some(1), "{fio}: {}", stderr(&run));
        assert!(stderr(&run).contains(reason), "{reason}: {}", stderr(&run));
        assert!(!dir.join("one.json").exists(), "{fio}");
    }
    std::os::unix::fs::symlink(&dir, dir.join("link")).expect("the link is made");
    let linked = dir
        .join("link/one.json")
        .to_str()
        .expect("UTF-8")
        .to_owned();
    let part = dir
        .join("link/one.receipt.part")
        .to_str()
        .expect("UTF-8")
        .to_owned();
    for (job, output) in [
        (one.as_str(), linked.as_str()),
        (linked.as_str(), part.as_str()),
    ] {
        let run = judge(
            &RunArgs {
                workload: &workload,
                device: &device,
                fio: &fio,
                job,
                output,
                receipt: &receipt,
            }
            .args(),
        );
        assert_eq!(
            run.status.code(),
            Some(1),
            "{job} {output}: {}",
            stderr(&run)
        );
        let reason = "the receipt's .part name are one file";
        assert!(
            stderr(&run).contains(reason),
            "{job} {output}: {}",
            stderr(&run)
        );
        assert!(!dir.join("one.json").exists(), "{job} {output}");
    }
    for (at, tail) in [(0, "/"), (1, "/."), (2, "/")] {
        let mut names =
            ["fio", "json", "receipt"].map(|end| scratch_path(&dir, &format!("ended.{end}")));
        names[at].push_str(tail);
        let run = judge(
            &RunArgs {
                workload: &workload,
                device: &device,
                fio: &fio,
                job: &names[0],
                output: &names[1],
                receipt: &names[2],
            }
            .args(),
        );
        let refusal = format!(
            "measure-judge: fio-run: {:?} ends in no file name\n",
            names[at]
        );
        assert_eq!((run.status.code(), stderr(&run)), (Some(1), refusal));
        unmade(&dir, "ended");
    }
    scratch.file("fifo.json.fifo", b"");
    let run = collected(&dir, &fio, &device, "fifo");
    no_receipt(
        "fifo",
        &run,
        "the path names another file than the one fio-run made",
    );
    let colon = scratch.sparse(r"c\:d:e.img", SPAN);
    for name in ["semi;colon.img", "hash#.img", "trail.img "] {
        let bad = scratch.sparse(name, SPAN);
        let run = collected(&dir, &fio, &bad, "bad-word");
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
        let reason = "gives fio no word that names one device";
        assert!(stderr(&run).contains(reason), "{name}: {}", stderr(&run));
        assert!(!dir.join("bad-word.fio").exists(), "{name}");
        assert!(!dir.join("bad-word.json.args").exists(), "{name}");
    }
    scratch.file("colon.json.report", named_output(&colon).as_bytes());
    let run = collected(&dir, &fio, &colon, "colon");
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let [word, ..] = handed(&dir, "colon");
    let receipt = String::from_utf8(read(&dir.join("colon.receipt"))).expect("UTF-8");
    let named = format!(
        "\"path\": {}, \"word\": {}",
        json_text(&colon),
        json_text(&word)
    );
    assert!(receipt.contains(&named), "{receipt}");
    let targets = raw_targets(&scratch);
    let (output, receipt) = (dir.join("colon.json"), dir.join("colon.receipt"));
    let run = judge(&[
        "fio",
        "--workload",
        &workload,
        "--output",
        output.to_str().expect("UTF-8"),
        "--receipt",
        receipt.to_str().expect("UTF-8"),
        "--targets",
        &targets,
    ]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("raw-measures.txt")));
}

/// The three readers of a receipt take a device's word by `held_number`.
#[test]
fn a_device_s_word_is_a_descriptor_s_name_in_its_one_spelling() {
    use kestrike_tools::tools::measure_judge::held_number;
    for (word, number) in [
        ("/proc/self/fd/0/0", Some(0)),
        ("/proc/self/fd/0/9", Some(9)),
        ("/proc/self/fd/0/10", Some(10)),
        ("/proc/self/fd/0/", None),
        ("/proc/self/fd/0/09", None),
        ("/proc/self/fd/0/+9", None),
        ("/proc/self/fd/0/9/a", None),
        ("/proc/self/fd/0/9 ", None),
        ("/proc/self/fd/0/4294967296", None),
        ("/proc/self/fd/1/9", None),
        ("/proc/self/fd/9", None),
        (" /proc/self/fd/0/9", None),
    ] {
        assert_eq!(held_number(word), number, "{word:?}");
    }
}

#[test]
fn each_receipt_that_does_not_bind_the_output_is_refused_with_or_without_targets() {
    let scratch = Bench::new();
    let workload = path("workload.json");
    let bytes = named_output(HELD).into_bytes();
    let output = scratch.file("held.json", &bytes);
    let bound = made_receipt(&read(&golden("job.fio")), HELD, &bytes);
    let another = "/proc/self/fd/0/8";
    let handed = format!("\"--filename={HELD}\"");
    let workload_digest = hexdigest(&read(&golden("workload.json")));
    let other = "0".repeat(64);
    let closed = ", \"status\": 0}";
    let edited = |from: &str, to: &str| {
        assert_eq!(bound.matches(from).count(), 1, "{from}");
        bound.replacen(from, to, 1)
    };
    let cases: Vec<(String, Option<&str>)> = vec![
        (bound.clone(), None),
        (
            edited("{\"form\": 1,", "{\"form\": 2,"),
            Some("the receipt is of form 2, not 1"),
        ),
        (
            "{\"form\": 1}".to_owned(),
            Some("the receipt holds the members [\"form\"]"),
        ),
        (
            edited(closed, ", \"status\": 0, \"more\": 1}"),
            Some("the receipt holds the members"),
        ),
        (
            bound[..bound.len() - 2].to_owned(),
            Some("the receipt is unreadable"),
        ),
        (
            edited(closed, ", \"status\": 1}"),
            Some("the receipt's status is not fio's exit status 0"),
        ),
        (
            edited(&workload_digest, &other),
            Some("the receipt is of another workload file"),
        ),
        (
            edited("--size=1073741824", "--size=1073741823"),
            Some("arguments are not fio's command"),
        ),
        (
            edited("\"./job.fio\"", "\"job.fio\""),
            Some("arguments are not fio's command"),
        ),
        (
            edited(&hexdigest(&bytes), &other),
            Some("the receipt is of another output"),
        ),
        (
            edited(&format!("\"word\": \"{HELD}\""), "\"word\": \"/dev/made\""),
            Some(
                "the receipt's device.word \"/dev/made\" is no /proc/self/fd/0/N of a descriptor \
                 number N",
            ),
        ),
        (
            made_receipt(&read(&golden("job.fio")), "/proc/self/fd/0/09", &bytes),
            Some(
                "the receipt's device.word \"/proc/self/fd/0/09\" is no /proc/self/fd/0/N of a \
                 descriptor number N",
            ),
        ),
        (
            edited(&hexdigest(&read(&golden("job.fio"))), &other),
            Some("the receipt is of another fio-job text"),
        ),
        (
            made_receipt(&read(&golden("job.fio")), another, &bytes),
            Some(
                "the output's global file name \"/proc/self/fd/0/9\" is not the receipt's device \
                 word \"/proc/self/fd/0/8\"",
            ),
        ),
        ("[]".to_owned(), Some("the receipt is no JSON object")),
        (
            edited("{\"form\": 1, ", "{"),
            Some("the receipt holds no integer form"),
        ),
        (
            edited("\"type\": \"regular\"", "\"type\": \"fifo\""),
            Some("device.type is neither block nor regular"),
        ),
        (
            edited(&hexdigest(&read(&golden("job.fio"))), "zz"),
            Some("job_sha256 is no SHA-256 in hexadecimal"),
        ),
        (
            edited(", \"rdev\": 0", ""),
            Some("the receipt's device holds the members"),
        ),
        (
            edited("\"--output-format=json\"", "7"),
            Some("an argument is no string"),
        ),
        (
            edited(&handed, &format!("\"--filename={another}\"")),
            Some("arguments are not fio's command"),
        ),
        (
            edited("\"./job.fio\"]", "\"./job.fio\", \"--extra\"]"),
            Some("arguments are not fio's command"),
        ),
        (
            edited("\"--output-format=json\"", "\"--output-format=normal\""),
            Some("arguments are not fio's command"),
        ),
        (
            edited("\"--output=/run/fio.json\"", "\"--output=fio.json\""),
            Some("arguments are not fio's command"),
        ),
        (
            edited("\"/usr/bin/fio\"", "\"usr/bin/fio\""),
            Some("arguments are not fio's command"),
        ),
        (
            edited(
                "\"rdev\": 0, \"type\": \"regular\"",
                "\"rdev\": 66305, \"type\": \"block\"",
            ),
            None,
        ),
        (
            edited(
                &format!("{{\"path\": \"/dev/made\", \"word\": \"{HELD}\","),
                &format!("{{\"word\": \"{HELD}\", \"path\": \"/dev/made\","),
            ),
            None,
        ),
        (
            edited("{\"form\": 1, ", "{").replacen(closed, ", \"status\": 0, \"form\": 1}", 1),
            None,
        ),
        (
            edited(&workload_digest, &other).replacen(
                &hexdigest(&read(&golden("job.fio"))),
                &other,
                1,
            ),
            Some("the receipt is of another workload file"),
        ),
        (
            edited(&hexdigest(&read(&golden("job.fio"))), &other).replacen(
                "--size=1073741824",
                "--size=1",
                1,
            ),
            Some("the receipt is of another fio-job text"),
        ),
        (
            edited("--size=1073741824", "--size=1").replacen(&hexdigest(&bytes), &other, 1),
            Some("arguments are not fio's command"),
        ),
        (
            made_receipt(&read(&golden("job.fio")), another, &bytes).replacen(
                &hexdigest(&bytes),
                &other,
                1,
            ),
            Some("the receipt is of another output"),
        ),
        (
            "{\"form\": 2, \"run\": 7}".to_owned(),
            Some("the receipt is of form 2, not 1"),
        ),
    ];
    let targets = raw_targets(&scratch);
    for (at, (text, reason)) in cases.iter().enumerate() {
        let receipt = scratch.file(&format!("receipt-{at}.json"), text.as_bytes());
        let plain = [
            "fio",
            "--workload",
            &workload,
            "--output",
            &output,
            "--receipt",
            &receipt,
        ];
        let filtered = [&plain[..], &["--targets", &targets]].concat();
        for args in [&plain[..], &filtered[..]] {
            let run = judge(args);
            match reason {
                None => {
                    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
                    assert_eq!(run.stdout, read(&golden("raw-measures.txt")));
                    assert!(!stderr(&run).contains("diagnostic"), "{}", stderr(&run));
                }
                Some(reason) => {
                    assert_eq!(run.status.code(), Some(1), "{reason}: {}", stderr(&run));
                    assert!(run.stdout.is_empty(), "{reason}");
                    assert!(stderr(&run).contains(reason), "{reason}: {}", stderr(&run));
                }
            }
        }
    }
    let run = judge(&["fio", "--workload", &workload, "--output", &output]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("raw-measures.txt")));
    let diagnostic = format!(
        "measure-judge: {output:?}: the output has no receipt, so its lines are diagnostic\n"
    );
    assert_eq!(stderr(&run), diagnostic);
    let absent = scratch.path().join("absent-targets.json");
    let absent = absent.to_str().expect("UTF-8");
    let run = judge(&[
        "fio",
        "--workload",
        &workload,
        "--output",
        &output,
        "--targets",
        absent,
    ]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    assert!(stderr(&run).contains("unbound"), "{}", stderr(&run));
    let missing = scratch.path().join("missing.json");
    let unopened = scratch.file("unopened.json", &bytes);
    let case = "each_receipt_that_does_not_bind_the_output_is_refused_with_or_without_targets";
    let mut opens = super::held(case, super::Opens::watch(Path::new(&unopened)));
    let job_digest = hexdigest(&read(&golden("job.fio")));
    for (name, text, reason) in [
        (
            "form-two",
            edited("{\"form\": 1,", "{\"form\": 2,"),
            "of form 2, not 1",
        ),
        (
            "other-workload",
            edited(&workload_digest, &other),
            "the receipt is of another workload file",
        ),
        (
            "other-job",
            edited(&job_digest, &other),
            "the receipt is of another fio-job text",
        ),
        (
            "other-vector",
            edited("--size=1073741824", "--size=1"),
            "arguments are not fio's command",
        ),
    ] {
        let receipt = scratch.file(&format!("{name}.receipt"), text.as_bytes());
        let run = judge(&[
            "fio",
            "--workload",
            &workload,
            "--output",
            missing.to_str().expect("UTF-8"),
            "--receipt",
            &receipt,
        ]);
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{name}");
        assert!(stderr(&run).contains(reason), "{name}: {}", stderr(&run));
        let run = judge(&[
            "fio",
            "--workload",
            &workload,
            "--output",
            &unopened,
            "--receipt",
            &receipt,
        ]);
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
        assert!(stderr(&run).contains(reason), "{name}: {}", stderr(&run));
        if let Some(opens) = opens.as_mut() {
            assert_eq!(opens.taken(), 0, "{name}: the output is not opened");
        }
    }
    let receipt = scratch.file("unopened.receipt", bound.as_bytes());
    let run = judge(&[
        "fio",
        "--workload",
        &workload,
        "--output",
        &unopened,
        "--receipt",
        &receipt,
    ]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    if let Some(opens) = opens.as_mut() {
        assert!(
            opens.taken() >= 1,
            "the watch counts the open of a bound output"
        );
    }
    let made = String::from_utf8(bytes.clone()).expect("UTF-8");
    let named = format!("\"filename\" : \"{HELD}\",\n    ");
    assert_eq!(made.matches(&named).count(), 1);
    let unnamed = made.replacen(&named, "", 1);
    let unnamed_output = scratch.file("unnamed.json", unnamed.as_bytes());
    let receipt = made_receipt(&read(&golden("job.fio")), HELD, unnamed.as_bytes());
    let receipt = scratch.file("unnamed.receipt", receipt.as_bytes());
    let run = judge(&[
        "fio",
        "--workload",
        &workload,
        "--output",
        &unnamed_output,
        "--receipt",
        &receipt,
        "--targets",
        &targets,
    ]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    let refusal = format!("{unnamed_output:?}: global options: filename names no one device");
    assert!(stderr(&run).contains(&refusal), "{}", stderr(&run));
}

fn scratch_path(dir: &Path, name: &str) -> String {
    dir.join(name).to_str().expect("UTF-8").to_owned()
}

struct RunArgs<'a> {
    workload: &'a str,
    device: &'a str,
    fio: &'a str,
    job: &'a str,
    output: &'a str,
    receipt: &'a str,
}

impl<'a> RunArgs<'a> {
    fn args(&self) -> Vec<&'a str> {
        vec![
            "fio-run",
            "--workload",
            self.workload,
            "--device",
            self.device,
            "--fio",
            self.fio,
            "--job",
            self.job,
            "--output",
            self.output,
            "--receipt",
            self.receipt,
        ]
    }
}

#[test]
fn fio_run_names_the_one_flag_whose_path_is_of_the_wrong_form() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let (workload, device) = (path("workload.json"), scratch.file("a.img", b""));
    let at = |name: &str| scratch_path(&dir, name);
    let (job, output, receipt) = (at("one.fio"), at("one.json"), at("one.receipt"));
    let unanchored = |flag: &str, path: &str| {
        format!(
            "measure-judge: fio-run: {flag} {path:?} stands with no ./ ahead of it and as no \
             absolute path\n"
        )
    };
    let cases = [
        (
            ["fio", &job, &output],
            "measure-judge: fio-run: --fio \"fio\" stands as no absolute path\n".to_owned(),
        ),
        (["/fio", "one.fio", &output], unanchored("--job", "one.fio")),
        (
            ["/fio", &job, "one.json"],
            unanchored("--output", "one.json"),
        ),
        (["/fio", "j", "o"], unanchored("--job", "j")),
    ];
    for ([fio, job, output], said) in cases {
        let run = judge(
            &RunArgs {
                workload: &workload,
                device: &device,
                fio,
                job,
                output,
                receipt: &receipt,
            }
            .args(),
        );
        assert_eq!((run.status.code(), stderr(&run)), (Some(1), said));
        assert!(run.stdout.is_empty());
    }
    unmade(&dir, "one");
}

#[test]
fn the_fio_word_says_that_an_output_ended_early_and_at_which_byte() {
    let scratch = Bench::new();
    let golden_output = read(&golden("fio.json"));
    let notice = b"\nfio: terminating on signal 2\n";
    let ended = scratch.file("ended.json", &[&notice[..], &golden_output[..]].concat());
    let cut = scratch.file("cut.json", &golden_output[..golden_output.len() / 2]);
    let workload = path("workload.json");
    let judged = |output: &str| judge(&["fio", "--workload", &workload, "--output", output]);
    let run = judged(&ended);
    let early = format!(
        "measure-judge: {ended:?}: byte 1: the output ended early: fio wrote there that a signal \
         ended its run\n"
    );
    assert_eq!((run.status.code(), stderr(&run)), (Some(1), early));
    assert!(run.stdout.is_empty());
    let run = judged(&cut);
    let short = "the input ends before a whole value\n";
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(stderr(&run).ends_with(short), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
}

#[test]
fn two_collectors_of_one_output_start_one_child() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    scratch.file("shared.json.report", named_output(&device).as_bytes());
    scratch.file("shared.json.hold", b"");
    let workload = path("workload.json");
    let shared = scratch_path(&dir, "shared.json");
    let (first_job, first_receipt) = (scratch_path(&dir, "a.fio"), scratch_path(&dir, "a.receipt"));
    let (second_job, second_receipt) =
        (scratch_path(&dir, "b.fio"), scratch_path(&dir, "b.receipt"));
    let mut first = judge_command(
        &RunArgs {
            workload: &workload,
            device: &device,
            fio: &fio,
            job: &first_job,
            output: &shared,
            receipt: &first_receipt,
        }
        .args(),
    )
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("the first collector starts");
    let held = dir.join("shared.json.held");
    let mut waited = 0;
    while !held.exists() && waited < 3000 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        waited += 1;
    }
    assert!(
        held.exists(),
        "the first collector's child reaches its hold"
    );
    let second = judge(
        &RunArgs {
            workload: &workload,
            device: &device,
            fio: &fio,
            job: &second_job,
            output: &shared,
            receipt: &second_receipt,
        }
        .args(),
    );
    let running = first.try_wait().expect("the first collector's state reads");
    let length = fs::metadata(&shared)
        .expect("the reserved output stands")
        .len();
    assert!(
        running.is_none(),
        "the first collector runs while the second is refused"
    );
    assert_eq!(
        length, 0,
        "the first child is held ahead of its write of the output"
    );
    scratch.file("shared.json.go", b"");
    let first = first
        .wait_with_output()
        .expect("the first collector is reaped");
    let starts = String::from_utf8(read(&dir.join("shared.json.starts"))).expect("UTF-8");
    assert_eq!(starts, "start\n", "one child starts for one output");
    assert_eq!(second.status.code(), Some(1), "{}", stderr(&second));
    assert!(
        stderr(&second).contains("exists, and fio-run takes a new name"),
        "{}",
        stderr(&second)
    );
    assert!(!dir.join("b.receipt").exists());
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    let receipt = String::from_utf8(read(&dir.join("a.receipt"))).expect("UTF-8");
    let [word, ..] = handed(&dir, "shared");
    let digest = hexdigest(named_output(&word).as_bytes());
    let bound = format!("\"output_sha256\": \"{digest}\"");
    assert!(receipt.contains(&bound), "{receipt}");
}

#[test]
fn the_system_directory_sync_opens_a_directory_and_passes_its_sync_s_refusal_on() {
    let proc = Path::new("/proc");
    let native = fs::File::open(proc)
        .expect("the procfs directory opens")
        .sync_all()
        .expect_err("procfs refuses a sync of its root directory");
    let system = (Publication::SYSTEM.directory_sync)(proc)
        .expect_err("the system directory sync refuses the procfs directory");
    assert_eq!(
        system.raw_os_error(),
        native.raw_os_error(),
        "the system directory sync opens the directory, syncs it and returns the sync's error"
    );
    let scratch = Bench::new();
    let plain = scratch.file("plain", b"");
    let refused = (Publication::SYSTEM.directory_sync)(Path::new(&plain));
    assert_eq!(
        refused.map_err(|error| error.to_string()),
        Err("the path names no directory".to_owned()),
        "a regular file"
    );
    let synced = (Publication::SYSTEM.directory_sync)(scratch.path());
    assert_eq!(synced.map_err(|error| error.to_string()), Ok(()));
}

#[test]
fn an_output_directory_that_takes_no_sync_behind_fio_s_exit_refuses_the_receipt() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let out = dir.join("out");
    fs::create_dir(&out).expect("the directory is made");
    scratch.file("s.json.report", named_output(&device).as_bytes());
    scratch.file("s.json.seal", b"");
    let workload = path("workload.json");
    let (job, output, receipt) = (
        scratch_path(&dir, "s.fio"),
        scratch_path(&out, "s.json"),
        scratch_path(&dir, "s.receipt"),
    );
    let run = judge(
        &RunArgs {
            workload: &workload,
            device: &device,
            fio: &fio,
            job: &job,
            output: &output,
            receipt: &receipt,
        }
        .args(),
    );
    let sealed = fs::metadata(&out)
        .expect("the directory reads")
        .permissions();
    let listed = fs::read_dir(&out).is_ok();
    fs::set_permissions(&out, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    assert_eq!(
        sealed.mode() & 0o777,
        0o300,
        "the stand-in takes the read right of the output's directory behind its write"
    );
    let [word, ..] = handed(&dir, "s");
    assert_eq!(read(Path::new(&output)), named_output(&word).as_bytes());
    fs::remove_file(&output).expect("the output is removed");
    fs::remove_dir(&out).expect("the directory is removed");
    if listed {
        assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
        assert!(Path::new(&receipt).exists(), "the receipt is published");
        println!("skip: this account opens a directory of mode 0300 for reading");
        return;
    }
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    let unsynced = format!(
        "measure-judge: fio-run: {:?}: its directory is not synced: Permission denied (os \
         error 13)\n",
        Path::new(&output)
    );
    assert_eq!(stderr(&run), unsynced);
    for name in ["s.receipt", "s.receipt.part"] {
        let gone = lookup_error(&dir.join(name));
        assert_eq!(gone, Some(std::io::ErrorKind::NotFound), "{name}");
    }
}

thread_local! {
    static OUTPUT_SYNCS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn counted_output_sync(made: &fs::File) -> std::io::Result<()> {
    OUTPUT_SYNCS.with(|calls| calls.set(calls.get() + 1));
    made.sync_all()
}

fn growing_output_sync(made: &fs::File) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    let length = made.metadata()?.len();
    made.write_all_at(b"x", length)
}

fn refused_output_sync(made: &fs::File) -> std::io::Result<()> {
    assert_eq!(
        made.metadata()?.len(),
        WROTE.len() as u64,
        "the output holds its bytes at its sync"
    );
    Err(std::io::Error::other("a refused output sync"))
}

fn output_synced_ahead(_: &fs::File) -> std::io::Result<()> {
    panic!("an output refused ahead of its sync takes no sync")
}

#[test]
fn the_settle_syncs_the_output_and_refuses_a_byte_past_the_length_it_read() {
    use kestrike_tools::tools::measure_judge::{fresh, settled};
    let scratch = Bench::new();
    let made = |name: &str, bytes: &[u8]| {
        let path = scratch.path().join(name);
        let held = fresh(&path, true).expect("the output is made");
        fs::write(&path, bytes).expect("the output takes its bytes by name");
        (path, held)
    };
    let (path, held) = made("whole.json", WROTE);
    OUTPUT_SYNCS.with(|calls| calls.set(0));
    assert_eq!(
        settled(&path, held, counted_output_sync),
        Ok(WROTE.to_vec()),
        "an output of the length it reported reads whole"
    );
    assert_eq!(
        OUTPUT_SYNCS.with(|calls| calls.get()),
        1,
        "the settle syncs the output once"
    );
    let (path, held) = made("grown.json", WROTE);
    assert_eq!(
        settled(&path, held, growing_output_sync),
        Err("the file yields more bytes than the length it reported".to_owned()),
        "an output that grows by one byte behind the read of its length is refused"
    );
    assert_eq!(
        read(&path).len(),
        WROTE.len() + 1,
        "the output holds the byte written at its sync"
    );
    let (path, held) = made("unsynced.json", WROTE);
    assert_eq!(
        settled(&path, held, refused_output_sync),
        Err("a refused output sync".to_owned()),
        "an output that takes no sync is refused with the sync's error"
    );
    let (path, held) = made("empty.json", b"");
    assert_eq!(
        settled(&path, held, output_synced_ahead),
        Err("the output is empty".to_owned())
    );
    let (path, held) = made("replaced.json", WROTE);
    fs::remove_file(&path).expect("the output's name is removed");
    scratch.file("replaced.json", WROTE);
    assert_eq!(
        settled(&path, held, output_synced_ahead),
        Err("the path names another file than the one fio-run made".to_owned()),
        "a file of the output's bytes under another inode is another file"
    );
}

#[test]
fn an_exclusive_create_refuses_a_name_taken_behind_both_absence_checks() {
    use kestrike_tools::tools::measure_judge::fresh;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let scratch = Bench::new();
    for read_right in [false, true] {
        let name = scratch.path().join(format!("taken-{read_right}"));
        let absent = Some(std::io::ErrorKind::NotFound);
        assert_eq!(lookup_error(&name), absent, "the first collector's check");
        assert_eq!(lookup_error(&name), absent, "the second collector's check");
        let mut winner = fresh(&name, read_right).expect("the first create makes the name");
        winner
            .write_all(b"the first collector's bytes\n")
            .expect("the first collector writes");
        let mode = fs::metadata(&name).expect("the name reads").permissions();
        assert_eq!(
            mode.mode() & !0o100644,
            0,
            "{read_right}: no right beyond 0644"
        );
        let loser = fresh(&name, read_right)
            .map(drop)
            .map_err(|error| error.kind());
        assert_eq!(
            loser,
            Err(std::io::ErrorKind::AlreadyExists),
            "{read_right}: the second create finds the name taken"
        );
        assert_eq!(read(&name), b"the first collector's bytes\n");
    }
}

#[test]
fn a_directory_that_takes_no_sync_refuses_the_run_ahead_of_every_create() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let locked = dir.join("locked");
    fs::create_dir(&locked).expect("the directory is made");
    let workload = path("workload.json");
    let mode = |mode: u32| {
        let permissions = std::os::unix::fs::PermissionsExt::from_mode(mode);
        fs::set_permissions(&locked, permissions).expect("the mode is set");
    };
    mode(0o300);
    let listed = fs::read_dir(&locked).is_ok();
    let mut runs = Vec::new();
    let in_locked = |name: &str| locked.join(name).to_str().expect("UTF-8").to_owned();
    for (name, output, receipt) in [
        (
            "receipt",
            scratch_path(&dir, "receipt.json"),
            in_locked("r.receipt"),
        ),
        (
            "output",
            in_locked("output.json"),
            scratch_path(&dir, "o.receipt"),
        ),
    ] {
        scratch.file(
            &format!("{name}.json.report"),
            named_output(&device).as_bytes(),
        );
        let job = scratch_path(&dir, &format!("{name}.fio"));
        let run = judge(
            &RunArgs {
                workload: &workload,
                device: &device,
                fio: &fio,
                job: &job,
                output: &output,
                receipt: &receipt,
            }
            .args(),
        );
        let made = [
            job,
            output.clone(),
            scratch_path(&dir, &format!("{name}.json.starts")),
            receipt.clone(),
            format!("{receipt}.part"),
        ]
        .map(|made| lookup_error(Path::new(&made)));
        runs.push((name, run, made));
    }
    let taken_job = scratch.file("taken.fio", b"a file that stands at the job's name\n");
    let (taken_output, taken_receipt) = (scratch_path(&dir, "taken.json"), in_locked("t.receipt"));
    let taken = judge(
        &RunArgs {
            workload: &workload,
            device: &device,
            fio: &fio,
            job: &taken_job,
            output: &taken_output,
            receipt: &taken_receipt,
        }
        .args(),
    );
    mode(0o700);
    let mut held = 0;
    for entry in fs::read_dir(&locked).expect("the directory lists") {
        fs::remove_file(entry.expect("the entry reads").path()).expect("the file is removed");
        held += 1;
    }
    fs::remove_dir(&locked).expect("the directory is removed");
    if listed {
        for (name, run, made) in runs {
            assert_eq!(run.status.code(), Some(0), "{name}: {}", stderr(&run));
            assert_eq!(
                made,
                [None, None, None, None, Some(std::io::ErrorKind::NotFound)],
                "{name}: the sync passes, and the run makes its files and publishes its receipt"
            );
        }
        assert_eq!(
            held, 2,
            "the receipt and the output stand under the directory"
        );
        println!("skip: this account lists a directory of mode 0300, so its sync is not refused");
    } else {
        let refusal = format!(
            "measure-judge: fio-run: {locked:?} is not synced ahead of the creates: Permission \
             denied (os error 13)\n"
        );
        for (name, run, made) in runs {
            assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
            assert_eq!(stderr(&run), refusal, "{name}");
            assert_eq!(
                made,
                [Some(std::io::ErrorKind::NotFound); 5],
                "{name}: no job file, output, start of fio, receipt or .part name"
            );
        }
        assert_eq!(held, 0, "no file is made under the directory");
    }
    assert_eq!(taken.status.code(), Some(1), "{}", stderr(&taken));
    assert_eq!(
        stderr(&taken),
        format!(
            "measure-judge: fio-run: {:?} exists, and fio-run takes a new name\n",
            Path::new(&taken_job)
        ),
        "a name that exists is refused ahead of the sync of a directory, whether or not that \
         directory takes a sync"
    );
    for made in ["taken.json", "taken.json.starts"] {
        let gone = lookup_error(&dir.join(made));
        assert_eq!(gone, Some(std::io::ErrorKind::NotFound), "{made}");
    }
    let text = manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    for sentence in [
        "syncs the directory of --output and the directory of --receipt and refuses the run where \
         one of them is not synced,",
        "The syncs ahead of the creates show that both directories take a sync; a file system \
         that refuses a hard link is still met only behind fio's run.",
    ] {
        assert_eq!(flat.matches(sentence).count(), 1, "{sentence}: {text}");
    }
}

#[test]
fn a_receipt_binds_an_output_behind_the_notice_lines_of_an_unaligned_split() {
    let scratch = Bench::new();
    let made = String::from_utf8(read(&golden("workload.json"))).expect("UTF-8");
    let flushed = flushed_mixed_text();
    let workload = scratch.file("flush-mixed.json", flushed.as_bytes());
    let job = tool(&["fio-job", "--workload", &workload]);
    assert_eq!(job.status.code(), Some(0), "{}", stderr(&job));
    let recorded = String::from_utf8(read(&golden("fio-flush-mixed.out"))).expect("UTF-8");
    assert_eq!(recorded.matches("\"device.img\"").count(), 1);
    let bytes = recorded.replacen("device.img", HELD, 1).into_bytes();
    let output = scratch.file("fio-flush-mixed.out", &bytes);
    assert!(bytes.starts_with(b"fio: bs_unaligned may not work with raw io\n"));
    let digests = (hexdigest(made.as_bytes()), hexdigest(flushed.as_bytes()));
    let targets = raw_targets(&scratch);
    let other = "the output's global file name \"/proc/self/fd/0/9\" is not the receipt's device \
                 word \"/proc/self/fd/0/8\"";
    for (word, reason) in [(HELD, None), ("/proc/self/fd/0/8", Some(other))] {
        let receipt = made_receipt(&job.stdout, word, &bytes).replace(&digests.0, &digests.1);
        let name = format!("{}.receipt", word.replace('/', "-"));
        let receipt = scratch.file(&name, receipt.as_bytes());
        let run = judge(&[
            "fio",
            "--workload",
            &workload,
            "--output",
            &output,
            "--receipt",
            &receipt,
            "--targets",
            &targets,
        ]);
        match reason {
            None => {
                assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
                assert_eq!(run.stdout, read(&golden("raw-measures-flush-mixed.txt")));
            }
            Some(reason) => {
                assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
                assert!(run.stdout.is_empty());
                assert!(stderr(&run).contains(reason), "{}", stderr(&run));
            }
        }
    }
}

#[test]
fn the_receipt_and_output_bounds_take_their_limit_and_refuse_one_byte_more() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let workload = path("workload.json");
    let job = read(&golden("job.fio"));
    let bytes = named_output(HELD);
    let output = scratch.file("held.json", bytes.as_bytes());
    let bound = made_receipt(&job, HELD, bytes.as_bytes());
    let targets = raw_targets(&scratch);
    let mebibyte: usize = 1 << 20;
    for (length, code) in [(mebibyte, Some(0)), (mebibyte + 1, Some(1))] {
        let padded = format!("{bound}{}", " ".repeat(length - bound.len()));
        let receipt = scratch.file(&format!("padded-{length}.receipt"), padded.as_bytes());
        let run = judge(&[
            "fio",
            "--workload",
            &workload,
            "--output",
            &output,
            "--receipt",
            &receipt,
            "--targets",
            &targets,
        ]);
        assert_eq!(run.status.code(), code, "{length}: {}", stderr(&run));
        if code == Some(1) {
            let text = stderr(&run);
            assert!(text.contains("longer than 1048576 bytes"), "{text}");
        }
    }
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    // A report with no file name keeps its length through the stand-in.
    let report = "{}";
    let limit = 16 * mebibyte;
    for (name, length, code) in [("at", limit, Some(0)), ("past", limit + 1, Some(1))] {
        let padded = format!("{report}{}", " ".repeat(length - report.len()));
        scratch.file(&format!("{name}.json.report"), padded.as_bytes());
        let run = collected(&dir, &fio, &device, name);
        assert_eq!(run.status.code(), code, "{name}: {}", stderr(&run));
        let stands = dir.join(format!("{name}.receipt")).exists();
        assert_eq!(stands, code == Some(0), "{name}");
        if code == Some(1) {
            let text = stderr(&run);
            assert!(text.contains("longer than 16777216 bytes"), "{text}");
        }
    }
    let golden_workload = read(&golden("workload.json"));
    let (close, body) = golden_workload
        .trim_ascii_end()
        .split_last()
        .expect("a document");
    assert_eq!(*close, b'}', "the workload ends with its closing brace");
    for (name, length, code) in [("edge", mebibyte, Some(0)), ("over", mebibyte + 1, Some(1))] {
        let mut bytes = body.to_vec();
        bytes.resize(length - 1, b' ');
        bytes.push(b'}');
        let workload = scratch.file(&format!("workload-{name}.json"), &bytes);
        scratch.file(&format!("{name}.json.report"), report.as_bytes());
        let names =
            ["fio", "json", "receipt"].map(|end| scratch_path(&dir, &format!("{name}.{end}")));
        let run = judge(
            &RunArgs {
                workload: &workload,
                device: &device,
                fio: &fio,
                job: &names[0],
                output: &names[1],
                receipt: &names[2],
            }
            .args(),
        );
        assert_eq!(run.status.code(), code, "{name}: {}", stderr(&run));
        let made = names.each_ref().map(|made| lookup_error(Path::new(made)));
        if code == Some(0) {
            assert_eq!(
                made, [None; 3],
                "{name}: fio-run reads a workload file of 1 MiB and publishes its receipt"
            );
        } else {
            assert_eq!(
                stderr(&run),
                format!(
                    "measure-judge: fio-run: {:?}: the file is longer than 1048576 bytes\n",
                    Path::new(&workload)
                ),
                "{name}: fio-run refuses a workload file one byte past 1 MiB"
            );
            assert_eq!(
                made,
                [Some(std::io::ErrorKind::NotFound); 3],
                "{name}: the refusal stands ahead of the creates"
            );
        }
    }
}

#[test]
fn fio_reads_no_standard_input_and_writes_its_standard_output_to_the_tool_s_error() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    scratch.file("piped.json.report", named_output(&device).as_bytes());
    scratch.file("piped.json.stdin", b"");
    let input = scratch.file("piped.input", b"bytes the collector's caller holds\n");
    let workload = path("workload.json");
    let names =
        ["fio", "json", "receipt"].map(|suffix| scratch_path(&dir, &format!("piped.{suffix}")));
    let args = RunArgs {
        workload: &workload,
        device: &device,
        fio: &fio,
        job: &names[0],
        output: &names[1],
        receipt: &names[2],
    }
    .args();
    let run = judge_command(&args)
        .stdin(fs::File::open(&input).expect("the input opens"))
        .output()
        .expect("the collector runs");
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    let text = stderr(&run);
    assert!(text.contains("stand-in on standard output"), "{text}");
    assert!(read(&dir.join("piped.json.read")).is_empty());
}

#[test]
fn relative_names_resolve_from_the_collector_s_working_directory() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    scratch.file("rel.json.report", named_output(&device).as_bytes());
    let workload = path("workload.json");
    for (names, flag, bare) in [
        (
            ["bare.fio", "./bare.json", "bare.receipt"],
            "--job",
            "bare.fio",
        ),
        (
            ["./bare.fio", "bare.json", "bare.receipt"],
            "--output",
            "bare.json",
        ),
    ] {
        let unanchored = format!(
            "measure-judge: fio-run: {flag} {bare:?} stands with no ./ ahead of it and as no \
             absolute path\n"
        );
        let [job, output, receipt] = names;
        let bare = RunArgs {
            workload: &workload,
            device: &device,
            fio: &fio,
            job,
            output,
            receipt,
        }
        .args();
        let refused = judge_command(&bare)
            .current_dir(&dir)
            .output()
            .expect("the binary starts");
        assert_eq!(refused.status.code(), Some(1), "{}", stderr(&refused));
        assert_eq!(stderr(&refused), unanchored, "{names:?}");
        for made in ["bare.fio", "bare.json", "bare.json.args", "bare.receipt"] {
            assert!(!dir.join(made).exists(), "{names:?}: {made}");
        }
    }
    let anchored = RunArgs {
        workload: &workload,
        device: &device,
        fio: &fio,
        job: "./rel.fio",
        output: "./rel.json",
        receipt: "rel.receipt",
    }
    .args();
    let run = judge_command(&anchored)
        .current_dir(&dir)
        .output()
        .expect("the binary starts");
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let [word, ..] = handed(&dir, "rel");
    let report = named_output(&word);
    assert_eq!(read(&dir.join("rel.json")), report.as_bytes());
    assert_eq!(read(&dir.join("rel.fio")), read(&golden("job.fio")));
    let receipt = String::from_utf8(read(&dir.join("rel.receipt"))).expect("UTF-8");
    let named = "\"--output=./rel.json\", \"./rel.fio\"], ";
    assert!(receipt.contains(named), "{receipt}");
    let twice = RunArgs {
        workload: &workload,
        device: &device,
        fio: &fio,
        job: "./one.fio",
        output: "./one.json",
        receipt: "one.fio",
    }
    .args();
    let run = judge_command(&twice)
        .current_dir(&dir)
        .output()
        .expect("the binary starts");
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        "measure-judge: fio-run: two of --job, --output, --receipt and the receipt's .part name \
         are one file\n",
        "a bare --receipt names a file of the working directory, as ./ ahead of --job does"
    );
    for made in ["one.fio", "one.json", "one.fio.part", "one.json.args"] {
        let gone = lookup_error(&dir.join(made));
        assert_eq!(gone, Some(std::io::ErrorKind::NotFound), "{made}");
    }
}

#[test]
fn the_earlier_step_s_refusal_names_a_run_of_two_faults() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let absent_workload = scratch_path(&dir, "no-workload.json");
    let same = scratch_path(&dir, "same.json");
    let receipt = scratch_path(&dir, "same.receipt");
    let run = judge(
        &RunArgs {
            workload: &absent_workload,
            device: &device,
            fio: &fio,
            job: &same,
            output: &same,
            receipt: &receipt,
        }
        .args(),
    );
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    let text = stderr(&run);
    assert!(text.contains(&format!("{absent_workload:?}: ")), "{text}");
    assert!(!text.contains("are one file"), "{text}");
    let names = ["v.fio", "v.json", "v.receipt"].map(|name| scratch_path(&dir, name));
    let run = judge(
        &RunArgs {
            workload: &absent_workload,
            device: "/dev/stdout",
            fio: &fio,
            job: &names[0],
            output: &names[1],
            receipt: &names[2],
        }
        .args(),
    );
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    let text = stderr(&run);
    assert!(
        text.contains(&format!("{absent_workload:?}: ")),
        "the workload's refusal stands ahead of the proc guard's: {text}"
    );
    assert!(!text.contains("resolves through /proc"), "{text}");
    let workload = path("workload.json");
    let worded = scratch_path(&dir, "absent;device.img");
    let names = ["w.fio", "w.json", "w.receipt"].map(|name| scratch_path(&dir, name));
    let run = judge(
        &RunArgs {
            workload: &workload,
            device: &worded,
            fio: &fio,
            job: &names[0],
            output: &names[1],
            receipt: &names[2],
        }
        .args(),
    );
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    let text = stderr(&run);
    assert!(text.contains("No such file or directory"), "{text}");
    assert!(!text.contains("gives fio no word"), "{text}");
    assert!(!dir.join("w.fio").exists());
}

/// `mount_number` writes a device number as the major:minor pair of a mount list, the inverse of
/// the encoding that `MetadataExt::dev` returns.
fn mount_number(dev: u64) -> String {
    let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff);
    let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0xff);
    format!("{major}:{minor}")
}

fn mount_line(id: u32, dev: u64, point: &str, kind: &str) -> String {
    let number = mount_number(dev);
    format!("{id} 1 {number} / {point} rw,nosuid shared:{id} - {kind} none rw\n")
}

fn lineage(path: &Path) -> Vec<u64> {
    use std::os::unix::fs::MetadataExt;
    let devices: std::collections::BTreeSet<u64> = path
        .ancestors()
        .map(|at| {
            fs::metadata(at)
                .expect("a directory of the path reads")
                .dev()
        })
        .collect();
    devices.into_iter().collect()
}

fn listing(procfs: &[u64], others: &[u64]) -> String {
    let others = others.iter().filter(|device| !procfs.contains(device));
    let rows = procfs
        .iter()
        .map(|device| (*device, "proc"))
        .chain(others.map(|device| (*device, "ext4")));
    rows.zip(20..)
        .map(|((device, kind), id)| mount_line(id, device, &format!("/m{id}"), kind))
        .collect()
}

fn listed(procfs: &[u64], others: &[u64]) -> kestrike_tools::tools::measure_judge::MountDevices {
    let list = listing(procfs, others);
    kestrike_tools::tools::measure_judge::mount_devices(list.as_bytes(), procfs[0], procfs[0])
        .expect("the stand-in mount list reads")
}

fn through_proc(
    path: &Path,
    mounts: &kestrike_tools::tools::measure_judge::MountDevices,
    proc: u64,
) -> Result<bool, String> {
    use kestrike_tools::tools::measure_judge::{descriptor_text, through_texts, working_directory};
    through_texts(path, mounts, working_directory, |directory| {
        descriptor_text(path, directory, proc)
    })
}

fn collect<L: std::io::Read, K: std::io::Read>(
    run: &kestrike_tools::tools::measure_judge::FioRun,
    mounts: impl FnMut() -> std::io::Result<(L, u64)>,
    release: impl FnOnce() -> std::io::Result<(K, u64)>,
) -> Result<Option<String>, String> {
    use kestrike_tools::tools::measure_judge::{collected, descriptor_text, working_directory};
    collected(run, mounts, release, working_directory, descriptor_text)
}

struct Endless(u64);

impl std::io::Read for Endless {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        bytes.fill(b'x');
        self.0 += bytes.len() as u64;
        Ok(bytes.len())
    }
}

struct Broken<'a>(&'a [u8]);

impl std::io::Read for Broken<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        if self.0.is_empty() {
            return Err(std::io::Error::other("a read that fails behind its bytes"));
        }
        let taken = self.0.len().min(bytes.len());
        bytes[..taken].copy_from_slice(&self.0[..taken]);
        self.0 = &self.0[taken..];
        Ok(taken)
    }
}

struct Unreadable;

impl std::io::Read for Unreadable {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("a failed read"))
    }
}

struct Counted<'a>(&'a [u8], &'a std::cell::Cell<usize>);

impl std::io::Read for Counted<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        self.1.set(self.1.get() + 1);
        self.0.read(bytes)
    }
}

/// `through_proc` flags the scratch path where a stand-in mount list names its device as a second
/// mount of type proc, and admits the same path where the list holds the procfs at /proc alone.
#[test]
fn the_proc_guard_refuses_a_path_on_any_procfs_mount_of_the_mount_list() {
    use kestrike_tools::tools::measure_judge::{MOUNTS_MAX_BYTES, mount_devices, read_twice};
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let file = scratch.file("ordinary.img", b"");
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let here = fs::metadata(scratch.path())
        .expect("the scratch reads")
        .dev();
    assert_ne!(proc, here, "the scratch directory stands off /proc");
    let alone = format!(
        "{}{}",
        mount_line(20, here + 1, "/", "ext4"),
        mount_line(21, proc, "/proc", "proc")
    );
    let devices = mount_devices(alone.as_bytes(), proc, proc).expect("the list reads");
    assert_eq!(devices.procfs(), [proc]);
    assert!(
        devices.names(here + 1) && devices.names(proc) && !devices.names(here),
        "the list names the device of each of its rows and no other: {devices:?}"
    );
    let around = lineage(scratch.path());
    let ground = listed(&[proc], &around);
    assert_eq!(through_proc(Path::new(&file), &ground, proc), Ok(false));
    let second = format!("{alone}{}", mount_line(22, here, "/host/proc", "proc"));
    let devices = mount_devices(second.as_bytes(), proc, proc).expect("the list reads");
    assert_eq!(devices.procfs(), [proc, here]);
    let doubled = listed(&[proc, here], &around);
    assert_eq!(through_proc(Path::new(&file), &doubled, proc), Ok(true));
    let wide = 0x0000_1000_1110_0170_u64;
    assert_eq!(mount_number(wide), "4097:70000");
    let fields = format!(
        "{alone}30 1 {} / /a rw - proc none rw\n31 1 {} / /b rw shared:7 master:3 - proc none rw\n\
         32 1 {} / /c rw shared:8 - ext4 proc rw\n33 1 4097:70000 / /d rw - proc none rw\n",
        mount_number(here),
        mount_number(here + 2),
        mount_number(here + 3),
    );
    let devices = mount_devices(fields.as_bytes(), proc, proc).expect("the list reads");
    assert_eq!(devices.procfs(), [proc, here, here + 2, wide]);
    assert!(
        devices.names(here + 3) && devices.names(wide) && !devices.names(here + 4),
        "a row of another type names its device: {devices:?}"
    );
    let typed = format!(
        "{alone}34 1 {} / /e rw - procfs none rw\n35 1 {} / /f rw - sproc none rw\n\
         36 1 {} / /g - - proc none rw\n",
        mount_number(here + 5),
        mount_number(here + 6),
        mount_number(here + 7),
    );
    let devices = mount_devices(typed.as_bytes(), proc, proc).expect("the list reads");
    assert_eq!(
        devices.procfs(),
        [proc, here + 7],
        "a type that holds proc beside other bytes is no proc mount, and a - in the sixth \
         field, the mount options, is no separator: the next - is"
    );
    assert!(
        devices.names(here + 5) && devices.names(here + 6) && devices.names(here + 7),
        "each of the three rows names its device: {devices:?}"
    );
    let procfs_devices = |list: &[u8], from: u64| {
        mount_devices(list, from, proc).map(|devices| devices.procfs().to_vec())
    };
    let refused = |list: &[u8], reason: &str| {
        let refusal = procfs_devices(list, proc).expect_err(reason);
        assert!(refusal.contains(reason), "{reason}: {refusal}");
    };
    refused(
        mount_line(23, here, "/proc", "ext4").as_bytes(),
        "/proc is no procfs mount",
    );
    refused(alone.trim_end().as_bytes(), "ends with no newline");
    refused(
        format!("{alone}7 1 8:x / /m rw - ext4 x rw\n").as_bytes(),
        "line 3 is no mount",
    );
    refused(
        format!("{alone}7 1 8:1 / /m rw ext4 x rw\n").as_bytes(),
        "line 3 is no mount",
    );
    let unread = mount_devices(Unreadable, proc, proc).expect_err("an unread list is refused");
    assert!(unread.contains("is unread: a failed read"), "{unread}");
    let filler = |length: u64| {
        let bare = mount_line(24, here + 1, "/m", "ext4").len() as u64;
        let root = "r".repeat((length - alone.len() as u64 - bare) as usize);
        format!(
            "{alone}24 1 {} /{root} /m rw,nosuid shared:24 - ext4 ext4 rw\n",
            mount_number(here + 1)
        )
    };
    let full = filler(MOUNTS_MAX_BYTES);
    assert_eq!(full.len() as u64, MOUNTS_MAX_BYTES);
    assert_eq!(procfs_devices(full.as_bytes(), proc), Ok(vec![proc]));
    let over = filler(MOUNTS_MAX_BYTES + 1);
    assert_eq!(over.len() as u64, MOUNTS_MAX_BYTES + 1);
    refused(over.as_bytes(), "is longer than 1048576 bytes");
    let mut endless = Endless(0);
    let unbounded = mount_devices(&mut endless, proc, proc).expect_err("an endless list");
    assert!(
        unbounded.contains("is longer than 1048576 bytes"),
        "{unbounded}"
    );
    assert_eq!(
        endless.0,
        MOUNTS_MAX_BYTES + 1,
        "the read takes one byte beyond the bound and no more"
    );
    let twice = |first: &[u8], second: &[u8]| read_twice(first, second);
    assert_eq!(
        twice(alone.as_bytes(), alone.as_bytes()),
        Ok(alone.clone().into_bytes())
    );
    let changed = Err("/proc/self/mountinfo: the mount list changed between two reads".to_owned());
    assert_eq!(twice(alone.as_bytes(), second.as_bytes()), changed);
    assert_eq!(twice(second.as_bytes(), alone.as_bytes()), changed);
    let other = alone.replacen("nosuid", "nodevs", 1);
    assert_eq!(other.len(), alone.len());
    assert_eq!(
        twice(alone.as_bytes(), other.as_bytes()),
        changed,
        "two lists of one length and other bytes"
    );
    let longer = Err("/proc/self/mountinfo is longer than 1048576 bytes".to_owned());
    assert_eq!(
        twice(alone.as_bytes(), over.as_bytes()),
        longer,
        "a second list past the bound"
    );
    let cut = Err("/proc/self/mountinfo is unread: a read that fails behind its bytes".to_owned());
    assert_eq!(
        read_twice(Broken(alone.as_bytes()), alone.as_bytes()),
        cut,
        "a first read that fails behind its bytes"
    );
    assert_eq!(
        read_twice(alone.as_bytes(), Broken(alone.as_bytes())),
        cut,
        "a second read that fails behind its bytes"
    );
    assert_eq!(
        mount_devices(Broken(alone.as_bytes()), proc, proc),
        Err("/proc/self/mountinfo is unread: a read that fails behind its bytes".to_owned())
    );
    assert_eq!(
        twice(over.as_bytes(), over.as_bytes()),
        Err("/proc/self/mountinfo is longer than 1048576 bytes".to_owned())
    );
    assert_eq!(
        read_twice(alone.as_bytes(), Unreadable),
        Err("/proc/self/mountinfo is unread: a failed read".to_owned()),
        "a second read that fails"
    );
    let elsewhere = format!(
        "{}{}",
        mount_line(20, here + 1, "/", "ext4"),
        mount_line(23, here, "/x", "proc")
    );
    refused(elsewhere.as_bytes(), "/proc is no procfs mount");
    let off = procfs_devices(alone.as_bytes(), here).expect_err("a list off procfs");
    assert!(
        off.contains("is read from a file off the procfs at /proc"),
        "{off}"
    );
    refused(
        format!("{alone}x 1 8:1 / /m rw - ext4 x rw\n").as_bytes(),
        "line 3 is no mount",
    );
    let rows: [(&[u8], &str); 23] = [
        (
            b"7 1 8:1 / /m - ext4 x rw\n",
            "a - in the sixth field, the mount options, and no separator behind it",
        ),
        (
            b"7 1 8:1 / /m rw - ext4 x \n",
            "empty options behind the source",
        ),
        (
            b"021 1 8:1 / /m rw - ext4 x rw\n",
            "a mount id with a leading zero",
        ),
        (
            b"7 01 8:1 / /m rw - ext4 x rw\n",
            "a parent id with a leading zero",
        ),
        (b"+7 1 8:1 / /m rw - ext4 x rw\n", "a mount id with a sign"),
        (
            b"2147483648 1 8:1 / /m rw - ext4 x rw\n",
            "a mount id past the kernel's int",
        ),
        (
            b"7 2147483648 8:1 / /m rw - ext4 x rw\n",
            "a parent id past the kernel's int",
        ),
        (b"7 1 8:1 / /m rw - ext4\n", "a separator and a type alone"),
        (
            b"7 1 8:1 / /m rw - ext4 x\n",
            "a type and one further field",
        ),
        (b" 1 8:1 / /m rw - ext4 x rw\n", "an empty mount id"),
        (
            b"7 1 8:1a / /m rw - ext4 x rw\n",
            "a minor with a non-digit",
        ),
        (b"7 1 +8:1 / /m rw - ext4 x rw\n", "a major with a sign"),
        (b"7 1 8:1 / /m rw -  x rw\n", "an empty type"),
        (b"7 1 8:1 /  rw - ext4 x rw\n", "an empty mount point"),
        (b"7 1 8:1  /m rw - ext4 x rw\n", "an empty root"),
        (b"7 1 8:1 / /m  - ext4 x rw\n", "empty options"),
        (
            b"7 x 8:1 / /m rw - ext4 x rw\n",
            "a parent id that is no decimal number",
        ),
        (
            b"7 1 8:\xff / /m rw - ext4 x rw\n",
            "a line that is no UTF-8 in its device field",
        ),
        (
            b"7 1 81 / /m rw - ext4 x rw\n",
            "a device field with no colon",
        ),
        (b"7 1 :1 / /m rw - ext4 x rw\n", "an empty major"),
        (b"7 1 8: / /m rw - ext4 x rw\n", "an empty minor"),
        (
            b"7 1 4294967296:1 / /m rw - ext4 x rw\n",
            "a major past u32",
        ),
        (
            b"7 1 8:4294967296 / /m rw - ext4 x rw\n",
            "a minor past u32",
        ),
    ];
    for (line, row) in rows {
        let list = [alone.as_bytes(), line].concat();
        let refusal = procfs_devices(&list[..], proc).expect_err(row);
        assert_eq!(refusal, "/proc/self/mountinfo: line 3 is no mount", "{row}");
    }
    let widest = [alone.as_bytes(), b"2147483647 0 8:1 / /m rw - ext4 x rw\n"].concat();
    assert_eq!(
        procfs_devices(&widest[..], proc),
        Ok(vec![proc]),
        "the kernel's largest int as a mount id, and 0 as a parent id"
    );
    let unsourced = [alone.as_bytes(), b"7 1 8:1 / /m rw - ext4  rw\n"].concat();
    assert_eq!(
        procfs_devices(&unsourced[..], proc),
        Ok(vec![proc]),
        "a row with an empty source is read"
    );
    let repeated = [alone.as_bytes(), b"21 1 8:1 / /m rw - ext4 x rw\n"].concat();
    assert_eq!(
        procfs_devices(&repeated[..], proc),
        Err("/proc/self/mountinfo: line 3 repeats the mount id of an earlier line".to_owned())
    );
    let repeated_malformed = [alone.as_bytes(), b"21 1 8:1 / /m rw - ext4 x\n"].concat();
    assert_eq!(
        procfs_devices(&repeated_malformed[..], proc),
        Err("/proc/self/mountinfo: line 3 repeats the mount id of an earlier line".to_owned()),
        "the repeat check reads a row's two ids ahead of the rest of the row, so a row that \
         repeats a mount id and is malformed past its ids is refused as a repeat"
    );
    let unparented = [alone.as_bytes(), b"21 01 8:1 / /m rw - ext4 x rw\n"].concat();
    assert_eq!(
        procfs_devices(&unparented[..], proc),
        Err("/proc/self/mountinfo: line 3 is no mount".to_owned()),
        "a row whose parent id is no canonical number is refused as malformed, though its mount \
         id repeats"
    );
    let bytes = [alone.as_bytes(), b"7 1 8:1 / /m\xff rw - ext4 x rw\n"].concat();
    let named = procfs_devices(&bytes[..], proc);
    assert_eq!(
        named,
        Ok(vec![proc]),
        "a mount point that is no UTF-8 is read"
    );
    let largest = [
        alone.as_bytes(),
        b"7 1 4294967295:4294967295 / /m rw - ext4 x rw\n",
    ]
    .concat();
    let largest = procfs_devices(&largest[..], proc);
    assert_eq!(
        largest,
        Ok(vec![proc]),
        "a major and a minor of u32::MAX are read"
    );
    let spaced = "2619 80 0:302 / /Docker/host rw,noatime - 9p drvfs \
                  rw,dirsync,aname=drvfs;path=C:\\Program Files\\Docker\n";
    let admitted = |line: &str| procfs_devices(format!("{alone}{line}").as_bytes(), proc);
    assert_eq!(
        admitted(spaced),
        Ok(vec![proc]),
        "a row whose text behind the separator holds further spaces"
    );
    assert_eq!(mount_number(0x0010_002e), "0:302");
    assert_eq!(
        admitted(&spaced.replacen(" - 9p ", " - proc ", 1)),
        Ok(vec![proc, 0x0010_002e]),
        "the same row with the type proc"
    );
}

#[test]
fn the_host_s_own_mount_list_reads_twice_and_holds_the_procfs_at_proc() {
    use kestrike_tools::tools::measure_judge::{mount_devices, mounted_procfs, read_twice};
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let file = scratch.file("ordinary.img", b"");
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let opened = || fs::File::open("/proc/self/mountinfo").expect("the list opens");
    let from = opened().metadata().expect("the list's file reads").dev();
    let changed = "/proc/self/mountinfo: the mount list changed between two reads";
    let mut reads = (0..3).filter_map(|_| match read_twice(opened(), opened()) {
        Ok(bytes) => Some(bytes),
        Err(reason) if reason == changed => None,
        Err(reason) => panic!("the host's list is unread: {reason}"),
    });
    let bytes = reads.next().expect(
        "the host's mount list differed between two reads three times in a row: the host's \
         mounts change faster than the case reads them, where the tool refuses a run as well",
    );
    let hosted = mount_devices(&bytes[..], from, proc).expect("the host's list parses");
    assert!(hosted.procfs().contains(&proc), "{hosted:?}");
    assert_eq!(
        through_proc(Path::new("/proc/self/status"), &hosted, proc),
        Ok(true)
    );
    assert_eq!(through_proc(Path::new(&file), &hosted, proc), Ok(false));
    let here = fs::metadata(scratch.path())
        .expect("the scratch reads")
        .dev();
    let alone = mount_line(21, proc, "/proc", "proc");
    let grown = format!("{alone}{}", mount_line(22, here, "/host/proc", "proc"));
    type Devices = Result<(Vec<u64>, u64), String>;
    fn opened_in_turn(lists: [(&str, u64); 2]) -> (Devices, [usize; 2]) {
        let reads = [std::cell::Cell::new(0), std::cell::Cell::new(0)];
        let mut turn = lists.into_iter().zip(&reads);
        let devices = mounted_procfs(|| {
            let ((list, from), count) = turn.next().expect("the list is opened twice");
            Ok((Counted(list.as_bytes(), count), from))
        })
        .map(|(devices, proc)| (devices.procfs().to_vec(), proc));
        (devices, [reads[0].get(), reads[1].get()])
    }
    let (alone, grown) = (alone.as_str(), grown.as_str());
    let (one, reads) = opened_in_turn([(alone, proc), (alone, proc)]);
    assert_eq!(one, Ok((vec![proc], proc)), "two opens that give one list");
    assert!(
        reads[0] > 0 && reads[1] > 0,
        "each of two descriptors on the device of /proc is read: {reads:?}"
    );
    assert_eq!(
        opened_in_turn([(alone, proc), (grown, proc)]).0,
        Err("/proc/self/mountinfo: the mount list changed between two reads".to_owned()),
        "a second open whose list differs"
    );
    let off = Err("/proc/self/mountinfo is read from a file off the procfs at /proc".to_owned());
    assert_eq!(
        opened_in_turn([(alone, proc), (alone, here)]),
        (off.clone(), [0, 0]),
        "a second open on another device is refused with no read of either descriptor"
    );
    assert_eq!(
        mounted_procfs(|| Ok((Unreadable, here))).map(|_| ()),
        Err("/proc/self/mountinfo is read from a file off the procfs at /proc".to_owned()),
        "a list off the device of /proc is refused ahead of its read"
    );
    assert_eq!(
        opened_in_turn([(alone, here), (alone, proc)]),
        (off, [0, 0]),
        "a first open on another device is refused with no read of either descriptor"
    );
    let unopened = mounted_procfs(|| -> std::io::Result<(&[u8], u64)> {
        Err(std::io::Error::other("a failed open"))
    })
    .map(|_| ());
    assert_eq!(
        unopened,
        Err("/proc/self/mountinfo: a failed open".to_owned())
    );
}

fn host_list() -> std::io::Result<(fs::File, u64)> {
    use std::os::unix::fs::MetadataExt;
    let list = fs::File::open("/proc/self/mountinfo")?;
    let from = list.metadata()?.dev();
    Ok((list, from))
}

fn fio_run(
    dir: &Path,
    fio: &str,
    device: &str,
    name: &str,
) -> kestrike_tools::tools::measure_judge::FioRun {
    let at = |end: &str| dir.join(format!("{name}.{end}"));
    kestrike_tools::tools::measure_judge::FioRun {
        workload: path("workload.json").into(),
        target: kestrike_tools::tools::measure_judge::Target::Device(device.into()),
        fio: fio.into(),
        job: at("fio"),
        output: at("json"),
        receipt: at("receipt"),
    }
}

/// A refused run leaves the job, output, receipt, partial receipt, and stand-in markers absent.
fn unmade(dir: &Path, name: &str) {
    for end in [
        "fio",
        "json",
        "receipt",
        "receipt.part",
        "json.starts",
        "json.args",
    ] {
        let gone = lookup_error(&dir.join(format!("{name}.{end}")));
        let absent = Some(std::io::ErrorKind::NotFound);
        assert_eq!(gone, absent, "{name}.{end} is absent behind the refusal");
    }
}

fn bound(dir: &Path, fio: &str, device: &str, name: &str) {
    use std::os::unix::fs::MetadataExt;
    let at = |end: &str| scratch_path(dir, &format!("{name}.{end}"));
    let [word, ..] = handed(dir, name);
    let vector = invoked(fio, &word, &at("json"), &at("fio"));
    let stat = fs::metadata(device).expect("the device's metadata reads");
    let receipt = receipt_text(
        &read(&golden("job.fio")),
        &vector,
        [device, &word],
        named_output(&word).as_bytes(),
        (stat.dev(), stat.ino(), SPAN),
    );
    assert_eq!(
        read(Path::new(&at("receipt"))),
        receipt.as_bytes(),
        "{name}: the receipt binds the run's job file, argument vector, device and output"
    );
    assert_eq!(
        read(Path::new(&at("json.starts"))),
        b"start\n",
        "{name}: the stand-in starts once"
    );
    let part = lookup_error(Path::new(&at("receipt.part")));
    assert_eq!(part, Some(std::io::ErrorKind::NotFound), "{name}");
}

#[test]
fn a_kernel_release_before_5_8_or_unread_is_refused_ahead_of_every_create() {
    use kestrike_tools::tools::measure_judge::{FioRun, RELEASE_MAX_BYTES, released};
    use std::os::unix::fs::MetadataExt;
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let unknown = |reason: &str| -> Result<(), String> {
        Err(format!(
            "/proc/sys/kernel/osrelease {reason}, so whether one read of /proc/self/mountinfo \
             holds every mount is unknown"
        ))
    };
    let before = |release: &str| -> Result<(), String> {
        Err(format!(
            "the running kernel's release {release} is before 5.8, where a mount removed during \
             one read of /proc/self/mountinfo can hide the next row"
        ))
    };
    let of = |text: &[u8]| released(|| Ok((text, proc)), proc);
    for (text, release) in [
        ("5.7.19\n", "5.7"),
        ("5.7\n", "5.7"),
        ("5.0.21\n", "5.0"),
        ("4.19.0-25-amd64\n", "4.19"),
        ("3.10.0-1160.el7.x86_64\n", "3.10"),
        ("0.0.0\n", "0.0"),
    ] {
        assert_eq!(of(text.as_bytes()), before(release), "{text:?}");
    }
    for text in [
        "5.8.0\n",
        "5.8\n",
        "5.8-rc1\n",
        "5.8.18-300.fc33.x86_64\n",
        "5.10.0\n",
        "5.4294967295\n",
        "6.0.0\n",
        "6.12.115-140.213.amzn2023.aarch64\n",
    ] {
        assert_eq!(of(text.as_bytes()), Ok(()), "{text:?}");
    }
    let no_release = unknown("holds no one line that opens with a decimal major and minor number");
    let rows: [&[u8]; 19] = [
        b"",
        b"\n",
        b"5.8.0",
        b"5\n",
        b"5.\n",
        b".8\n",
        b"05.8.0\n",
        b"5.08.0\n",
        b"+5.8.0\n",
        b" 5.8.0\n",
        b"5 .8.0\n",
        b"5,8\n",
        b"release\n",
        b"5.8.0\n6.1.0\n",
        b"5.7.19\n6.1.0\n",
        b"5.8.0\n\n",
        b"4294967296.0\n",
        b"5.4294967296\n",
        b"5.\xff\n",
    ];
    for text in rows {
        let shown = String::from_utf8_lossy(text);
        assert_eq!(of(text), no_release, "{shown:?}");
    }
    let filled = |length: u64| format!("6.1.0-{}\n", "x".repeat(length as usize - 7));
    let full = filled(RELEASE_MAX_BYTES);
    assert_eq!(full.len() as u64, RELEASE_MAX_BYTES);
    assert_eq!(of(full.as_bytes()), Ok(()), "a text of the bound's length");
    let longer = unknown("is longer than 65 bytes");
    assert_eq!(of(filled(RELEASE_MAX_BYTES + 1).as_bytes()), longer);
    let mut endless = Endless(0);
    assert_eq!(released(|| Ok((&mut endless, proc)), proc), longer);
    assert_eq!(
        endless.0,
        RELEASE_MAX_BYTES + 1,
        "the read takes one byte beyond the bound and no more"
    );
    assert_eq!(
        released(|| Ok((Unreadable, proc)), proc),
        unknown("is unread: a failed read")
    );
    assert_eq!(
        released(|| Ok((Broken(b"6.1"), proc)), proc),
        unknown("is unread: a read that fails behind its bytes")
    );
    let off = unknown("is read from a file off the procfs at /proc");
    assert_eq!(
        released(|| Ok((Unreadable, proc + 1)), proc),
        off,
        "a text off the device of /proc is refused ahead of its read"
    );
    let failed = || Err::<(&[u8], u64), _>(std::io::Error::other("a failed open"));
    let unopened = unknown("is unread: a failed open");
    assert_eq!(released(failed, proc), unopened);

    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let own = own_sigchld();
    let fio = match &own {
        Ok(()) => stand_in(&dir),
        // Installing the stand-in requires a waitable child.
        Err(_) => scratch_path(&dir, "fio"),
    };
    let device = scratch.sparse("a.img", SPAN);
    let run = |name: &str| -> FioRun { fio_run(&dir, &fio, &device, name) };
    let text = |text: &'static str| move || Ok((text.as_bytes(), proc));
    let refusals = [
        (
            "below",
            collect(&run("below"), host_list, text("5.7.19\n")),
            before("5.7"),
        ),
        (
            "unparsed",
            collect(&run("unparsed"), host_list, text("release\n")),
            no_release,
        ),
        (
            "unread",
            collect(&run("unread"), host_list, || Ok((Unreadable, proc))),
            unknown("is unread: a failed read"),
        ),
        (
            "unopened",
            collect(&run("unopened"), host_list, failed),
            unopened,
        ),
        (
            "off",
            collect(&run("off"), host_list, || Ok((&b"6.1.0\n"[..], proc + 1))),
            off,
        ),
    ];
    for (name, result, refusal) in refusals {
        assert_eq!(result.map(|_| ()), refusal, "{name}");
        unmade(&dir, name);
    }
    let (_, relative) = from_the_working_directory(&device);
    let lookups = std::cell::Cell::new(0);
    let near = kestrike_tools::tools::measure_judge::collected(
        &fio_run(&dir, &fio, &relative, "below-near"),
        host_list,
        text("5.7.19\n"),
        || {
            lookups.set(lookups.get() + 1);
            kestrike_tools::tools::measure_judge::working_directory()
        },
        kestrike_tools::tools::measure_judge::descriptor_text,
    );
    assert_eq!(
        near.map(|_| ()),
        before("5.7"),
        "a release below the floor refuses a run with a relative name"
    );
    assert_eq!(
        lookups.get(),
        0,
        "the release is read ahead of the walk of a relative name"
    );
    unmade(&dir, "below-near");
    for (name, release) in [
        ("at", "5.8.0\n"),
        ("above", "6.12.115-140.213.amzn2023.aarch64\n"),
    ] {
        scratch.file(
            &format!("{name}.json.report"),
            named_output(&device).as_bytes(),
        );
        let result = collect(&run(name), host_list, text(release));
        match &own {
            Ok(()) => {
                assert_eq!(result, Ok(None), "{name}: a release at or above the floor");
                bound(&dir, &fio, &device, name);
            }
            Err(ignored) => {
                assert_eq!(
                    result,
                    Err(ignored.clone()),
                    "{name}: a release at or above the floor is admitted, and the SIGCHLD check \
                     behind it refuses a test process that ignores the signal"
                );
                unmade(&dir, name);
            }
        }
    }
}

#[test]
fn a_component_on_a_device_the_mount_list_does_not_name_is_refused_ahead_of_every_create() {
    use kestrike_tools::tools::measure_judge::{mount_devices, read_twice};
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let here = fs::metadata(&dir).expect("the scratch reads").dev();
    let around = lineage(&dir);
    let rest: Vec<u64> = around.iter().copied().filter(|at| *at != here).collect();
    let (lacking, whole) = (listing(&[proc], &rest), listing(&[proc], &around));
    let parsed = mount_devices(lacking.as_bytes(), proc, proc).expect("the list is valid");
    assert!(!parsed.names(here) && rest.iter().all(|at| parsed.names(*at)));
    assert_eq!(
        read_twice(lacking.as_bytes(), lacking.as_bytes()),
        Ok(lacking.clone().into_bytes()),
        "the two reads of the list are equal"
    );
    let opens = std::cell::Cell::new(0);
    let fed = |name: &str, list: &str| {
        opens.set(0);
        let opened = || {
            opens.set(opens.get() + 1);
            Ok((list.as_bytes(), proc))
        };
        let release = || Ok((&b"5.8.0\n"[..], proc));
        collect(&fio_run(&dir, &fio, &device, name), opened, release)
    };
    let mut above: Vec<&Path> = Path::new(&device).ancestors().collect();
    above.reverse();
    let first = above
        .into_iter()
        .find(|at| fs::metadata(at).expect("the directory reads").dev() == here)
        .expect("a directory of the path stands on the scratch directory's device");
    assert_eq!(
        fed("lacking", &lacking),
        Err(format!(
            "{device:?}: {first:?} stands on a device that no row of /proc/self/mountinfo names"
        )),
        "two equal lists that lack the row of a walked component's device"
    );
    assert_eq!(opens.get(), 2, "the list is opened twice and no third time");
    unmade(&dir, "lacking");
    scratch.file("whole.json.report", named_output(&device).as_bytes());
    assert_eq!(
        fed("whole", &whole),
        Ok(None),
        "the same lists with that device's row"
    );
    assert_eq!(opens.get(), 2, "the list is opened twice and no third time");
    bound(&dir, &fio, &device, "whole");
}

fn descriptor_info(id: &str) -> String {
    format!("pos:\t0\nflags:\t0100000\nmnt_id:\t{id}\nino:\t77\n")
}

/// The test uses each captured `Witness` to check that receipt publication precedes callback
/// destruction.
struct Witness {
    receipt: std::path::PathBuf,
    seen: std::rc::Rc<std::cell::Cell<Option<bool>>>,
}

impl Drop for Witness {
    fn drop(&mut self) {
        self.seen.set(Some(self.receipt.exists()));
    }
}

#[test]
fn the_collector_keeps_the_captures_of_its_lookup_callbacks_until_the_receipt_stands() {
    use kestrike_tools::tools::measure_judge::{collected, descriptor_text, working_directory};
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    scratch.file("kept.json.report", named_output(&device).as_bytes());
    let witness = || {
        let seen = std::rc::Rc::new(std::cell::Cell::new(None));
        let receipt = dir.join("kept.receipt");
        let held = Witness {
            receipt,
            seen: seen.clone(),
        };
        (held, seen)
    };
    let ((looked, lookup_seen), (described, descriptor_seen)) = (witness(), witness());
    let result = collected(
        &fio_run(&dir, &fio, &device, "kept"),
        host_list,
        || Ok((&b"5.8.0\n"[..], proc)),
        move || {
            let _held = &looked;
            working_directory()
        },
        move |path: &Path, held: &fs::File, proc| {
            let _held = &described;
            descriptor_text(path, held, proc)
        },
    );
    assert_eq!(result, Ok(None));
    assert_eq!(
        (lookup_seen.get(), descriptor_seen.get()),
        (Some(true), Some(true)),
        "each callback's capture drops behind the publication of the receipt"
    );
    bound(&dir, &fio, &device, "kept");
}

fn from_the_working_directory(absolute: &str) -> (std::path::PathBuf, String) {
    let from = fs::canonicalize(".").expect("the working directory resolves");
    let up = "../".repeat(from.components().count() - 1);
    let relative = format!("{up}{}", absolute.trim_start_matches('/'));
    assert_eq!(
        fs::canonicalize(&relative).expect("the relative name resolves"),
        Path::new(absolute),
        "{relative} names {absolute} from the working directory"
    );
    (from, relative)
}

#[test]
fn two_descriptor_texts_of_other_mount_ids_refuse_a_relative_name_ahead_of_every_create() {
    use kestrike_tools::tools::measure_judge::{collected, working_directory};
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let (from, relative) = from_the_working_directory(&device);
    let fed = |name: &str, ids: [&str; 2]| {
        let mut texts = ids.map(descriptor_info).into_iter();
        collected(
            &fio_run(&dir, &fio, &relative, name),
            host_list,
            || Ok((&b"5.8.0\n"[..], proc)),
            working_directory,
            move |_, _, _| {
                let text = texts
                    .next()
                    .expect("a text for each of the two directories");
                Ok(std::io::Cursor::new(text.into_bytes()))
            },
        )
    };
    assert_eq!(
        fed("apart", ["29", "31"]),
        Err(format!(
            "{relative:?}: the working directory stands on another mount than the one its path \
             {from:?} names"
        )),
        "two texts whose mount ids differ refuse the run by its relative name"
    );
    unmade(&dir, "apart");
    scratch.file("one.json.report", named_output(&relative).as_bytes());
    assert_eq!(
        fed("one", ["29", "29"]),
        Ok(None),
        "two texts of one mount id"
    );
    bound(&dir, &fio, &relative, "one");
}

#[test]
fn a_held_directory_other_than_the_one_its_path_names_refuses_a_relative_name() {
    use kestrike_tools::tools::measure_judge::collected;
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let (from, relative) = from_the_working_directory(&device);
    let other = dir.join("other");
    fs::create_dir(&other).expect("the directory is made");
    let fed = |name: &str, held: &Path, named: &Path| {
        let opened = |path: &Path| fs::File::open(path).expect("the directory opens");
        let looked = (opened(held), named.to_owned(), opened(named));
        let mut looked = Some(looked);
        collected(
            &fio_run(&dir, &fio, &relative, name),
            host_list,
            || Ok((&b"5.8.0\n"[..], proc)),
            || Ok(looked.take().expect("one lookup for the one relative name")),
            |_, _, _| Ok(std::io::Cursor::new(descriptor_info("29").into_bytes())),
        )
    };
    let apart = fed("apart", &dir, &other);
    fs::remove_dir(&other).expect("the directory is removed");
    assert_eq!(
        apart,
        Err(format!(
            "{relative:?}: the working directory is another directory than the one its path \
             {other:?} names"
        )),
        "the held directory and the directory its path names are two directories of one file \
         system, with equal mount ids in their texts"
    );
    unmade(&dir, "apart");
    scratch.file("one.json.report", named_output(&relative).as_bytes());
    assert_eq!(
        fed("one", &from, &from),
        Ok(None),
        "one directory, the working directory, held and named"
    );
    bound(&dir, &fio, &relative, "one");
}

#[test]
fn a_run_of_absolute_names_alone_takes_no_lookup_of_the_working_directory() {
    use kestrike_tools::tools::measure_judge::{collected, descriptor_text, working_directory};
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let (_, relative) = from_the_working_directory(&device);
    let lookups = std::cell::Cell::new(0);
    let counted = |name: &str, device: &str| {
        lookups.set(0);
        scratch.file(
            &format!("{name}.json.report"),
            named_output(device).as_bytes(),
        );
        let result = collected(
            &fio_run(&dir, &fio, device, name),
            host_list,
            || Ok((&b"5.8.0\n"[..], proc)),
            || {
                lookups.set(lookups.get() + 1);
                working_directory()
            },
            descriptor_text,
        );
        assert_eq!(result, Ok(None), "{name}");
        bound(&dir, &fio, device, name);
        lookups.get()
    };
    assert_eq!(
        counted("rooted", &device),
        0,
        "a run whose names are all absolute looks the working directory up at no time"
    );
    assert_eq!(
        counted("near", &relative),
        1,
        "a run with one relative name looks the working directory up once"
    );
}

#[test]
fn the_working_directory_is_held_by_two_path_only_directory_descriptors() {
    use kestrike_tools::tools::measure_judge::{directory_flag, working_directory};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    let flag = |architecture: &str| directory_flag(architecture).map_err(|error| error.to_string());
    assert_eq!(flag("aarch64"), Ok(0o40000));
    assert_eq!(flag("x86_64"), Ok(0o200000));
    assert_eq!(
        flag(std::env::consts::ARCH),
        Ok(libc::O_DIRECTORY),
        "the flag of the architecture this case runs on is the kernel's"
    );
    for other in ["riscv64", "arm", "x86", "AARCH64", ""] {
        assert_eq!(
            flag(other),
            Err(format!(
                "the value of O_DIRECTORY is not known for the architecture {other:?}"
            )),
            "an architecture other than aarch64 and x86_64 is refused by its name"
        );
    }
    let (here, from, there) = working_directory().expect("the working directory is looked up");
    let resolved = fs::canonicalize(".").expect("the working directory resolves");
    assert_eq!(from, resolved);
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let mounts = listed(&[proc], &lineage(&resolved));
    let through = |path: &Path| {
        kestrike_tools::tools::measure_judge::through_texts(
            path,
            &mounts,
            || Err(directory_flag("riscv64").expect_err("the architecture is refused")),
            |_| Ok::<std::io::Empty, String>(std::io::empty()),
        )
    };
    let relative = Path::new("no-such-name.img");
    assert_eq!(
        through(relative),
        Err(format!(
            "{relative:?}: the value of O_DIRECTORY is not known for the architecture \"riscv64\""
        )),
        "a relative name is refused where the flag's value is not known"
    );
    assert_eq!(
        through(&resolved.join(relative)),
        Ok(false),
        "an absolute name takes no lookup and runs there"
    );
    let stat = fs::metadata(&resolved).expect("the working directory reads");
    for (row, held) in [("the open of .", &here), ("the open of its path", &there)] {
        let name = format!("/proc/self/fdinfo/{}", held.as_raw_fd());
        let info = fs::read_to_string(&name).expect("the descriptor's text reads");
        let flags = info
            .lines()
            .find_map(|line| line.strip_prefix("flags:\t"))
            .and_then(|octal| i32::from_str_radix(octal, 8).ok())
            .expect("the descriptor's text holds its flags in octal");
        let both = libc::O_PATH | libc::O_DIRECTORY;
        assert_eq!(
            flags & (both | libc::O_ACCMODE),
            both,
            "{row}: flags {flags:o} hold O_PATH and O_DIRECTORY and the access mode 0"
        );
        let meta = held.metadata().expect("the descriptor's metadata reads");
        assert_eq!(
            (meta.dev(), meta.ino()),
            (stat.dev(), stat.ino()),
            "{row}: the descriptor holds the working directory"
        );
    }
}

#[test]
fn a_working_directory_the_process_searches_and_cannot_read_runs_a_relative_name() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let workload = path("workload.json");
    let closed = dir.join("closed");
    fs::create_dir(&closed).expect("the directory is made");
    let device = closed.join("a.img");
    Bench::admitted("closed/a.img", SPAN);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&device)
        .and_then(|file| file.set_len(SPAN))
        .expect("the device's file is made");
    let stat = fs::metadata(&device).expect("the device's metadata reads");
    let mode = |mode: u32| {
        fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    mode(0o111);
    let readable = fs::File::open(&closed).is_ok();
    let device = device.to_str().expect("UTF-8");
    let ran = |name: &str, device: &str| {
        let names =
            ["fio", "json", "receipt"].map(|end| scratch_path(&dir, &format!("{name}.{end}")));
        scratch.file(
            &format!("{name}.json.report"),
            named_output(device).as_bytes(),
        );
        let args = RunArgs {
            workload: &workload,
            device,
            fio: &fio,
            job: &names[0],
            output: &names[1],
            receipt: &names[2],
        }
        .args();
        let run = judge_command(&args)
            .current_dir(&closed)
            .output()
            .expect("the binary starts");
        let published = fs::read(&names[2]);
        (run, names, published)
    };
    let runs = [("near", "a.img"), ("rooted", device)];
    let runs = runs.map(|(name, device)| (name, device, ran(name, device)));
    mode(0o700);
    fs::remove_file(device).expect("the device's file is removed");
    fs::remove_dir(&closed).expect("the directory is removed");
    for (name, device, (run, [job, output, _], published)) in runs {
        assert_eq!(run.status.code(), Some(0), "{name}: {}", stderr(&run));
        let [word, ..] = handed(&dir, name);
        let receipt = receipt_text(
            &read(&golden("job.fio")),
            &invoked(&fio, &word, &output, &job),
            [device, &word],
            named_output(&word).as_bytes(),
            (stat.dev(), stat.ino(), SPAN),
        );
        assert_eq!(
            published.ok(),
            Some(receipt.into_bytes()),
            "{name}: the receipt is published"
        );
    }
    if readable {
        println!("skip: this process opens a directory of mode 0111 for reading");
    }
}

const FOREIGN: &[u8] = b"a file that another writer put at the staging name\n";

/// `swapped_link` simulates another writer replacing the staging entry after the identity check but
/// before `fs::hard_link`.
fn swapped_link(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, from.with_extension("aside"))?;
    fs::write(from, FOREIGN)?;
    fs::hard_link(from, to)
}

/// If the link captures a replacement file, `published` returns an error and leaves the replacement
/// at both the receipt and staging paths.
#[test]
fn a_receipt_name_that_holds_another_file_behind_the_link_is_refused_and_left() {
    use kestrike_tools::tools::measure_judge::published;
    let scratch = Bench::new();
    let bytes = b"the receipt fio-run wrote\n";
    let stage = |name: &str| {
        let (path, part) = (
            scratch.path().join(name),
            scratch.path().join(format!("{name}.part")),
        );
        let staged = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&part)
            .expect("the staging file is made");
        (path, part, staged)
    };
    let (path, part, staged) = stage("swapped.receipt");
    let refusal = published(&path, &part, staged, bytes, calls(swapped_link)).expect_err("refused");
    let receipt =
        format!("{path:?} names another file than the receipt fio-run wrote, which stays");
    let kept = format!("{part:?} names another file than the one fio-run staged, which stays");
    assert!(refusal.contains(&receipt), "{refusal}");
    assert!(refusal.contains(&kept), "{refusal}");
    assert_eq!(read(&path), FOREIGN);
    assert_eq!(read(&part), FOREIGN);
    assert_eq!(read(&scratch.path().join("swapped.receipt.aside")), bytes);
    let (path, part, staged) = stage("linked.receipt");
    let linked = published(&path, &part, staged, bytes, Publication::SYSTEM);
    assert_eq!(linked, Ok(None), "a publication with no kept staging name");
    assert_eq!(read(&path), bytes);
    assert_eq!(
        lookup_error(&part),
        Some(std::io::ErrorKind::NotFound),
        "the staging name is removed"
    );
    let (path, part, staged) = stage("errored.receipt");
    let refusal = published(&path, &part, staged, bytes, calls(errored_link))
        .expect_err("a link error is refused");
    let stands = format!(
        "{path:?}: the link reports an error, and the receipt's name holds the staged file"
    );
    assert!(refusal.contains(&stands), "{refusal}");
    assert!(refusal.contains("; the receipt is removed"), "{refusal}");
    assert_eq!(
        lookup_error(&path),
        Some(std::io::ErrorKind::NotFound),
        "the linked receipt is removed"
    );
    assert_eq!(
        lookup_error(&part),
        Some(std::io::ErrorKind::NotFound),
        "the staging name is removed"
    );
    let (path, part, staged) = stage("synced.receipt");
    let refusal = published(
        &path,
        &part,
        staged,
        bytes,
        Publication {
            directory_sync: replacing_sync,
            ..Publication::SYSTEM
        },
    )
    .expect_err("a refused sync is refused");
    let other = format!("{path:?} names another file than the one fio-run staged, which stays");
    assert!(
        refusal.contains("is not synced: a refused sync"),
        "{refusal}"
    );
    assert!(refusal.contains(&other), "{refusal}");
    assert_eq!(read(&path), FOREIGN);
    assert_eq!(read(&scratch.path().join("synced.receipt.aside")), bytes);
    let (path, part, staged) = stage("vanished.receipt");
    let refusal = published(&path, &part, staged, bytes, calls(vanishing_link))
        .expect_err("a failed link is refused");
    let absent = format!("{part:?} is absent, and fio-run removes nothing there");
    assert!(
        refusal.contains("the receipt is not written: a link of a removed name"),
        "{refusal}"
    );
    assert!(refusal.contains(&absent), "{refusal}");
    let (path, part, staged) = stage("replaced.receipt");
    let linked = published(&path, &part, staged, bytes, calls(replacing_link));
    let note = format!("{part:?} names another file than the one fio-run staged, which stays");
    assert_eq!(
        linked,
        Ok(Some(note)),
        "the publication returns the note of the staging name that stays"
    );
    assert_eq!(read(&path), bytes);
    assert_eq!(
        read(&part),
        FOREIGN,
        "the replacement at the staging name stands"
    );
    let (path, part, staged) = stage("unwritable.receipt");
    drop(staged);
    let unwritable = fs::File::open(&part).expect("the staging file opens for reads");
    fs::rename(&part, part.with_extension("aside")).expect("the staging entry moves aside");
    fs::write(&part, FOREIGN).expect("the replacement is written");
    let refusal = published(&path, &part, unwritable, bytes, before_link())
        .expect_err("a failed write is refused");
    let kept = format!("{part:?} names another file than the one fio-run staged, which stays");
    assert!(
        refusal.contains("the receipt is not written: "),
        "{refusal}"
    );
    assert!(refusal.contains(&kept), "{refusal}");
    assert_eq!(read(&part), FOREIGN);
    let unlinked = lookup_error(&path);
    assert_eq!(
        unlinked,
        Some(std::io::ErrorKind::NotFound),
        "no receipt is linked"
    );
    let (path, part, staged) = stage("displaced.receipt");
    let refusal = published(&path, &part, staged, bytes, calls(displacing_link))
        .expect_err("a failed link is refused");
    let kept = format!("{part:?} names another file than the one fio-run staged, which stays");
    assert!(
        refusal.contains("the receipt is not written: a link that fails"),
        "{refusal}"
    );
    assert!(refusal.contains(&kept), "{refusal}");
    assert_eq!(read(&part), FOREIGN);
    assert_eq!(read(&scratch.path().join("displaced.receipt.aside")), bytes);
    let unlinked = lookup_error(&path);
    assert_eq!(
        unlinked,
        Some(std::io::ErrorKind::NotFound),
        "no receipt is linked"
    );
}

fn displacing_link(from: &Path, _: &Path) -> std::io::Result<()> {
    fs::rename(from, from.with_extension("aside"))?;
    fs::write(from, FOREIGN)?;
    Err(std::io::Error::other("a link that fails"))
}

#[test]
fn a_staged_file_linked_at_the_receipt_s_name_ahead_of_the_publication_is_withdrawn() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let report = named_output(&device);
    scratch.file("early.json.report", report.as_bytes());
    scratch.file("early.json.linked", b"");
    let run = collected(&dir, &fio, &device, "early");
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    assert_eq!(read(&dir.join("early.json.links")), b"2\n");
    let receipt = dir.join("early.receipt");
    let withdrawn = format!(
        "measure-judge: fio-run: {receipt:?}: the link reports an error, and the receipt's name holds the staged file: \
         File exists (os error 17); the receipt is removed\n"
    );
    assert_eq!(stderr(&run), withdrawn);
    let mut left: Vec<String> = fs::read_dir(&dir)
        .expect("the directory lists")
        .map(|entry| entry.expect("the entry reads").file_name())
        .map(|name| name.into_string().expect("UTF-8"))
        .filter(|name| name.starts_with("early."))
        .collect();
    left.sort();
    let stands = [
        "early.fio",
        "early.json",
        "early.json.args",
        "early.json.job",
        "early.json.linked",
        "early.json.links",
        "early.json.report",
        "early.json.starts",
    ];
    assert_eq!(left, stands);
    let [word, ..] = handed(&dir, "early");
    assert_eq!(
        read(&dir.join("early.json")),
        named_output(&word).as_bytes()
    );
    assert_eq!(read(&dir.join("early.fio")), read(&golden("job.fio")));
}

#[test]
fn a_staged_file_moved_onto_the_receipt_s_name_during_the_run_is_named_as_the_staged_file() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let report = named_output(&device);
    for (name, hook, cause) in [
        ("moved", "moved", "is absent"),
        ("taken", "taken", "names another file, which stays"),
    ] {
        scratch.file(&format!("{name}.json.report"), report.as_bytes());
        scratch.file(&format!("{name}.json.{hook}"), FOREIGN);
        let run = collected(&dir, &fio, &device, name);
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{name}");
        let (receipt, part) = (
            dir.join(format!("{name}.receipt")),
            dir.join(format!("{name}.receipt.part")),
        );
        let stated = format!(
            "measure-judge: fio-run: {receipt:?} holds the staged file, complete, ahead of \
             fio-run's link: {part:?} {cause}\n"
        );
        assert_eq!(stderr(&run), stated, "{name}");
        let text = String::from_utf8(read(&receipt)).expect("UTF-8");
        assert!(
            text.starts_with("{\"form\": 1, ") && text.ends_with(", \"status\": 0}\n"),
            "{name}: the staged file stands whole at the receipt's name: {text}"
        );
        match name {
            "moved" => assert_eq!(
                lookup_error(&part),
                Some(std::io::ErrorKind::NotFound),
                "the staging name is absent"
            ),
            _ => assert_eq!(read(&part), FOREIGN, "the foreign staging entry stays"),
        }
    }
    let text = manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    let sentence = "Where the publication is refused ahead of its link, by a failed write or sync \
                    of the staged receipt or by a .part name that names another file, is absent or \
                    is unread, fio-run looks --receipt up at most once: standard error says that \
                    the name is absent, names another file, is unread, or holds the staged file, \
                    complete, not written whole or written and not synced, or, where the staged \
                    file's handle gives no attributes, that what the name holds is unknown, with \
                    no lookup of the name.";
    assert_eq!(flat.matches(sentence).count(), 1, "{sentence}: {text}");
}

/// `replacing_link` simulates another writer replacing the staging entry after publication.
fn replacing_link(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from)?;
    fs::write(from, FOREIGN)
}

fn calls(link: Link) -> Publication {
    Publication {
        link,
        ..Publication::SYSTEM
    }
}

const WROTE: &[u8] = b"the receipt fio-run wrote\n";

fn linked_ahead(_: &Path, _: &Path) -> std::io::Result<()> {
    panic!("a publication refused ahead of its link calls no link")
}

fn synced_ahead(_: &Path) -> std::io::Result<()> {
    panic!("a publication refused ahead of its link calls no directory sync")
}

/// For pre-link refusals, `before_link` makes any `link` or `directory_sync` call panic.
fn before_link() -> Publication {
    Publication {
        link: linked_ahead,
        directory_sync: synced_ahead,
        ..Publication::SYSTEM
    }
}

/// `refused_staged_sync` verifies that the complete receipt reached the staged file before it
/// injects a sync failure.
fn refused_staged_sync(staged: &fs::File) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    assert_eq!(
        staged.metadata()?.len(),
        WROTE.len() as u64,
        "the staged file holds the receipt's length at its sync"
    );
    let mut held = vec![0; WROTE.len()];
    staged.read_exact_at(&mut held, 0)?;
    assert_eq!(held, WROTE, "the staged file holds the receipt at its sync");
    Err(std::io::Error::other("a refused staged sync"))
}

fn errored_link(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    Err(std::io::Error::other("a link that reports an error"))
}

fn vanishing_link(from: &Path, _: &Path) -> std::io::Result<()> {
    fs::remove_file(from)?;
    Err(std::io::Error::other("a link of a removed name"))
}

/// `replacing_sync` simulates another writer replacing the receipt's name ahead of a directory
/// sync that fails.
fn replacing_sync(dir: &Path) -> std::io::Result<()> {
    let path = dir.join("synced.receipt");
    fs::rename(&path, dir.join("synced.receipt.aside"))?;
    fs::write(&path, FOREIGN)?;
    Err(std::io::Error::other("a refused sync"))
}

/// The fio stand-in replaces the staging entry during the run. The replacement survives both fio
/// failure and refusal at the pre-link check.
#[test]
fn a_foreign_staging_entry_stands_behind_a_failed_and_a_refused_run() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    for name in ["failed", "kept"] {
        scratch.file(
            &format!("{name}.json.report"),
            named_output(&device).as_bytes(),
        );
        scratch.file(&format!("{name}.json.foreign"), FOREIGN);
    }
    scratch.file("failed.json.status", b"3");
    for (name, reason) in [
        (
            "failed",
            "names another file than the one fio-run staged, which stays",
        ),
        ("kept", "the receipt is not written"),
    ] {
        let run = collected(&dir, &fio, &device, name);
        assert_eq!(run.status.code(), Some(1), "{name}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{name}");
        let part = dir.join(format!("{name}.receipt.part"));
        let named = format!("{part:?} names another file");
        assert!(stderr(&run).contains(reason), "{name}: {}", stderr(&run));
        assert!(stderr(&run).contains(&named), "{name}: {}", stderr(&run));
        assert_eq!(
            lookup_error(&dir.join(format!("{name}.receipt"))),
            Some(std::io::ErrorKind::NotFound),
            "{name}"
        );
        assert_eq!(read(&part), FOREIGN, "{name}");
        assert!(dir.join(format!("{name}.receipt.aside")).exists(), "{name}");
    }
}

#[test]
fn the_artifacts_hold_mode_0644_less_the_bits_the_umask_clears() {
    let scratch = Bench::new();
    let fio = stand_in(scratch.path());
    let device = scratch.sparse("a.img", SPAN);
    let unset = default_acl(scratch.path(), None);
    assert!(
        unset.is_ok(),
        "the scratch directory holds no default ACL: {unset:?}"
    );
    for (umask, name, recorded, made) in [
        ("077", "tight", 0o600, 0o600),
        ("000", "open", 0o666, 0o644),
        ("022", "usual", 0o644, 0o644),
    ] {
        let modes = modes_under(&scratch, &fio, &device, umask, name);
        assert_eq!(modes, (recorded, [made; 6]), "{umask}");
    }
}

/// `OPEN_ACL` is the value of the extended attribute `system.posix_acl_default` for an ACL that
/// grants read, write and search to the owner, the owning group and others: version 2, then one
/// entry of tag, permissions and an undefined id for each of the three.
const OPEN_ACL: [u8; 28] = [
    2, 0, 0, 0, 1, 0, 7, 0, 0xff, 0xff, 0xff, 0xff, 4, 0, 7, 0, 0xff, 0xff, 0xff, 0xff, 0x20, 0, 7,
    0, 0xff, 0xff, 0xff, 0xff,
];

fn default_acl(dir: &Path, acl: Option<&[u8]>) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).expect("no NUL byte");
    let name = c"system.posix_acl_default";
    let done = match acl {
        // SAFETY: `path` and `name` are NUL-terminated strings and `acl` is a readable slice of
        // `acl.len()` bytes; the three outlive the call.
        Some(acl) => unsafe {
            libc::setxattr(
                path.as_ptr(),
                name.as_ptr(),
                acl.as_ptr().cast(),
                acl.len(),
                0,
            )
        },
        // SAFETY: `path` and `name` are NUL-terminated strings that outlive the call.
        None => unsafe { libc::removexattr(path.as_ptr(), name.as_ptr()) },
    };
    let error = std::io::Error::last_os_error();
    let none = [libc::ENODATA, libc::ENOTSUP];
    match done {
        0 => Ok(()),
        _ if acl.is_none()
            && error
                .raw_os_error()
                .is_some_and(|code| none.contains(&code)) =>
        {
            Ok(())
        }
        _ => Err(error),
    }
}

fn modes_under(
    scratch: &Bench,
    fio: &str,
    device: &str,
    umask: &str,
    name: &str,
) -> (u32, [u32; 6]) {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch.path().to_path_buf();
    let workload = path("workload.json");
    let mode = |name: &str| {
        let meta = fs::metadata(dir.join(name)).expect("the artifact reads");
        meta.permissions().mode() & 0o7777
    };
    scratch.file(
        &format!("{name}.json.report"),
        named_output(device).as_bytes(),
    );
    scratch.file(&format!("{name}.json.modes"), b"");
    let names = ["fio", "json", "receipt"].map(|end| scratch_path(&dir, &format!("{name}.{end}")));
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            r#"umask "$1" && shift && exec "$@""#,
            "sh",
            umask,
            BINARY,
        ])
        .arg(package().join("../.."))
        .arg("measure-judge")
        .args(
            RunArgs {
                workload: &workload,
                device,
                fio,
                job: &names[0],
                output: &names[1],
                receipt: &names[2],
            }
            .args(),
        );
    let run = crate::restart::bounded(command, std::time::Duration::from_secs(120));
    assert_eq!(run.status.code(), Some(0), "{umask}: {}", stderr(&run));
    let seen = String::from_utf8(read(&dir.join(format!("{name}.json.seen")))).expect("UTF-8");
    let seen: Vec<u32> = seen
        .lines()
        .map(|mode| u32::from_str_radix(mode, 8).expect("an octal mode"))
        .collect();
    assert_eq!(seen.len(), 3, "{umask}: the modes while the child runs");
    let made = ["fio", "json", "receipt"].map(|end| mode(&format!("{name}.{end}")));
    (
        mode(&format!("{name}.json.args")),
        [seen[0], seen[1], seen[2], made[0], made[1], made[2]],
    )
}

#[test]
fn a_default_acl_of_the_directory_sets_the_artifacts_mode_in_the_umask_s_place() {
    let scratch = Bench::new();
    let fio = stand_in(scratch.path());
    let device = scratch.sparse("a.img", SPAN);
    match default_acl(scratch.path(), Some(&OPEN_ACL)) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(libc::ENOTSUP) => {
            println!("skip: this file system takes no default ACL: {error}");
            return;
        }
        Err(error) => panic!("the default ACL of the scratch directory is not set: {error}"),
    }
    let modes = modes_under(&scratch, &fio, &device, "077", "inherited");
    let unset = default_acl(scratch.path(), None);
    assert_eq!(
        modes,
        (0o666, [0o644; 6]),
        "under umask 077 the stand-in's file reads 0666 and each artifact 0644"
    );
    assert!(unset.is_ok(), "{unset:?}");
    let text = manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    let sentence = "each by an exclusive create at mode 0644, which the kernel reduces by the \
                    process's umask or, in a directory with a default ACL, sets from 0644 and that \
                    ACL in the umask's place;";
    assert_eq!(flat.matches(sentence).count(), 1, "{sentence}: {text}");
}

#[test]
fn a_job_an_output_or_an_fio_path_through_proc_is_refused_with_no_file_made() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let workload = path("workload.json");
    scratch.file("plain.json.report", named_output(&device).as_bytes());
    let plain = ["plain.fio", "plain.json", "plain.receipt"].map(|name| scratch_path(&dir, name));
    let through = |name: &str| format!("/proc/self/cwd/{name}");
    let rooted = format!("/proc/self/root{fio}");
    let [at_a_later_step, in_fio] = ["at a later step of fio-run", "in fio"].map(|place| {
        format!(
            " resolves through /proc or another procfs mount, where a name can name another file \
             {place}\n"
        )
    });
    for (program, job, output, reason) in [
        (&fio, &through("p.fio"), &plain[1], &at_a_later_step),
        (&fio, &plain[0], &through("p.json"), &at_a_later_step),
        (&rooted, &plain[0], &plain[1], &in_fio),
    ] {
        let args = RunArgs {
            workload: &workload,
            device: &device,
            fio: program,
            job,
            output,
            receipt: &plain[2],
        }
        .args();
        let run = judge_command(&args)
            .current_dir(&dir)
            .output()
            .expect("the binary starts");
        let named = format!("{program} {job} {output}");
        assert_eq!(run.status.code(), Some(1), "{named}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{named}");
        assert!(stderr(&run).ends_with(reason), "{named}: {}", stderr(&run));
        for made in [
            "p.fio",
            "p.json",
            "p.json.args",
            "plain.fio",
            "plain.json",
            "plain.json.args",
            "plain.receipt",
            "plain.receipt.part",
        ] {
            assert!(!dir.join(made).exists(), "{named}: {made}");
        }
    }
    let args = RunArgs {
        workload: &workload,
        device: &device,
        fio: &fio,
        job: &plain[0],
        output: &plain[1],
        receipt: &plain[2],
    }
    .args();
    let run = judge_command(&args)
        .current_dir(&dir)
        .output()
        .expect("the binary starts");
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(dir.join("plain.receipt").exists());
}

#[test]
fn a_receipt_path_through_proc_is_refused_with_no_file_made() {
    use std::os::unix::fs::symlink;
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let workload = path("workload.json");
    scratch.file("plain.json.report", named_output(&device).as_bytes());
    let plain = ["plain.fio", "plain.json", "plain.receipt"].map(|name| scratch_path(&dir, name));
    symlink("/proc/self/cwd", dir.join("linked")).expect("the link is made");
    let rooted = format!("/proc/self/root{}", plain[2]);
    let collect = |receipt: &str| {
        let args = RunArgs {
            workload: &workload,
            device: &device,
            fio: &fio,
            job: &plain[0],
            output: &plain[1],
            receipt,
        }
        .args();
        judge_command(&args)
            .current_dir(&dir)
            .output()
            .expect("the binary starts")
    };
    for receipt in [
        "/proc/self/cwd/p.receipt",
        "linked/p.receipt",
        rooted.as_str(),
    ] {
        let run = collect(receipt);
        assert_eq!(run.status.code(), Some(1), "{receipt}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{receipt}");
        let reason = format!(
            "{receipt:?} resolves through /proc or another procfs mount, where a name can name \
             another file at a later step of fio-run"
        );
        assert!(
            stderr(&run).contains(&reason),
            "{receipt}: {}",
            stderr(&run)
        );
        for made in [
            "p.receipt",
            "p.receipt.part",
            "plain.fio",
            "plain.json",
            "plain.json.args",
            "plain.receipt",
            "plain.receipt.part",
        ] {
            assert!(!dir.join(made).exists(), "{receipt}: {made}");
        }
    }
    let run = collect(&plain[2]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(dir.join("plain.receipt").exists());
}

#[test]
fn the_proc_guard_follows_forty_symbolic_links_and_refuses_one_more() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    scratch.file("ordinary.img", b"");
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let mounts = listed(&[proc], &lineage(&dir));
    let chain = |name: &str, links: usize, end: &str| {
        for at in 1..=links {
            let next = format!("{name}-{}", at + 1);
            let target = if at == links { end } else { next.as_str() };
            symlink(target, dir.join(format!("{name}-{at}"))).expect("the link is made");
        }
        dir.join(format!("{name}-1"))
    };
    let forty = chain("forty", 40, "ordinary.img");
    assert_eq!(through_proc(&forty, &mounts, proc), Ok(false));
    let into_proc = chain("proc", 40, "/proc/self/status");
    assert_eq!(through_proc(&into_proc, &mounts, proc), Ok(true));
    let refused = |path: &Path| {
        assert!(fs::metadata(path).is_err(), "the kernel refuses {path:?}");
        let refusal = through_proc(path, &mounts, proc).expect_err("the path is refused");
        let reason = "passes more than 40 symbolic links";
        assert!(refusal.contains(reason), "{path:?}: {refusal}");
    };
    refused(&chain("one-more", 41, "ordinary.img"));
    symlink("looped", dir.join("looped")).expect("the link is made");
    refused(&dir.join("looped"));
}

fn lookup_error(path: &Path) -> Option<std::io::ErrorKind> {
    fs::symlink_metadata(path).err().map(|error| error.kind())
}

/// Bit 16 of `SigIgn:` represents SIGCHLD (signal 17).
fn ignores_sigchld(status: &str) -> bool {
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .expect("a SigIgn line");
    mask & (1 << 16) != 0
}

/// `own_sigchld` derives the expected result of `sigchld_delivered` and `exit_readable` from the
/// test process's SIGCHLD disposition.
fn own_sigchld() -> Result<(), String> {
    let status = fs::read("/proc/self/status").expect("the test process's status reads");
    match ignores_sigchld(&String::from_utf8_lossy(&status)) {
        true => Err(
            "SIGCHLD is ignored, and the kernel reaps fio at its exit, so fio's exit could not be \
             read"
                .to_owned(),
        ),
        false => Ok(()),
    }
}

#[test]
fn a_collector_that_ignores_sigchld_is_refused_ahead_of_every_create() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let workload = path("workload.json");
    let ignored = "SIGCHLD is ignored, and the kernel reaps fio at its exit, so fio's exit could not \
                   be read";
    for (name, disposition) in [
        ("ignored", "--ignore-signal=CHLD"),
        ("default", "--default-signal=CHLD"),
    ] {
        let status = Command::new("env")
            .args([disposition, "cat", "/proc/self/status"])
            .output()
            .expect("the window starts");
        let status = String::from_utf8_lossy(&status.stdout).into_owned();
        assert_eq!(
            ignores_sigchld(&status),
            name == "ignored",
            "{disposition} starts a process with SIGCHLD in that state: {status}"
        );
        scratch.file(
            &format!("{name}.json.report"),
            named_output(&device).as_bytes(),
        );
        let names =
            ["fio", "json", "receipt"].map(|end| scratch_path(&dir, &format!("{name}.{end}")));
        let run = Command::new("env")
            .args([disposition, BINARY])
            .arg(package().join("../.."))
            .arg("measure-judge")
            .args(
                RunArgs {
                    workload: &workload,
                    device: &device,
                    fio: &fio,
                    job: &names[0],
                    output: &names[1],
                    receipt: &names[2],
                }
                .args(),
            )
            .output()
            .expect("the window starts");
        let made = [
            "fio",
            "json",
            "receipt",
            "receipt.part",
            "json.starts",
            "json.args",
        ]
        .map(|end| lookup_error(&dir.join(format!("{name}.{end}"))));
        if name == "ignored" {
            assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
            assert!(run.stdout.is_empty(), "{name}");
            let refusal = format!("measure-judge: fio-run: {ignored}\n");
            assert_eq!(stderr(&run), refusal);
            let gone = Some(std::io::ErrorKind::NotFound);
            assert_eq!(made, [gone; 6], "no file is made and no child starts");
        } else {
            assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
            assert_eq!(
                made[..3],
                [None; 3],
                "the job file, output and receipt stand"
            );
        }
    }
    let text = manual();
    let flat = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    let sentence = "Beside the mount list, fio-run reads the SigIgn line of /proc/self/status, the \
                    mask of the signals the process ignores, which a parent passes on through exec, \
                    and refuses the run ahead of the creates where SIGCHLD is in that mask, since \
                    the kernel then reaps fio and fio's exit could not be read; it refuses the run \
                    as well where that name opens as no regular file on the device of /proc, where \
                    its text ends in no line feed, and where the text does not hold exactly one \
                    SigIgn line of one tab and exactly sixteen hexadecimal digits. It refuses the \
                    run too where the text does not hold exactly one Tgid line of one tab and a \
                    decimal number, or where that number is not fio-run's own process id, as where \
                    another process's status stands at that name or the procfs at /proc gives \
                    fio-run another id than its own.";
    assert_eq!(flat.matches(sentence).count(), 1, "{sentence}: {text}");
}

#[test]
fn the_sigchld_check_admits_one_clear_mask_line_of_a_status_text_read_whole_from_procfs() {
    use kestrike_tools::tools::measure_judge::sigchld_delivered;
    use std::os::unix::fs::MetadataExt;
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let id = std::process::id();
    let owned = |owner: &str, mask: &str| {
        format!("Name:\tx\nTgid:\t{owner}\nSigIgn:\t{mask}\nSigCgt:\t0000000000010000\n")
    };
    let text = |mask: &str| owned(&id.to_string(), mask);
    let named = Path::new("/proc/self/status");
    let checked = |text: &[u8]| sigchld_delivered(named, text, proc, proc, id);
    let unread = |reason: &str| Err(format!("{reason}, so fio's exit could not be read"));
    for clear in ["0000000000000000", "fffffffffffeffff", "FFFFFFFFFFFEFFFF"] {
        assert_eq!(checked(text(clear).as_bytes()), Ok(()), "{clear}");
    }
    let ignored = unread("SIGCHLD is ignored, and the kernel reaps fio at its exit");
    for set in ["0000000000010000", "ffffffffffffffff"] {
        assert_eq!(checked(text(set).as_bytes()), ignored, "{set}");
    }
    let no_mask = unread("/proc/self/status holds no one SigIgn line of a hexadecimal mask");
    let two = format!("{}SigIgn:\t0000000000000000\n", text("0000000000000000"));
    let rows: [(&str, String); 12] = [
        ("a mask of fifteen digits", text("000000000000000")),
        ("a mask of seventeen digits", text("00000000000000000")),
        ("a mask of one digit", text("0")),
        ("a set mask of five digits", text("10000")),
        ("a mask behind two tabs", text("\t0000000000000000")),
        (
            "no line",
            format!("Name:\tx\nTgid:\t{id}\nSigCgt:\t0000000000000000\n"),
        ),
        ("two lines", two),
        ("a mask that is no hexadecimal", text("000000000000000g")),
        ("a mask with a sign", text("+0")),
        ("an empty mask", text("")),
        ("a mask wider than 64 bits", text("10000000000000000")),
        ("a mask behind a space", text(" 0")),
    ];
    for (row, status) in rows {
        assert_eq!(checked(status.as_bytes()), no_mask, "{row}");
    }
    let clear = "0000000000000000";
    assert_eq!(
        checked(owned(&(id + 1).to_string(), clear).as_bytes()),
        unread("/proc/self/status is the status of another process"),
        "the status of another process id"
    );
    let no_owner = unread("/proc/self/status holds no one Tgid line of a decimal number");
    let owners: [(&str, String); 5] = [
        (
            "no Tgid line",
            "Name:\tx\nSigIgn:\t0000000000000000\n".to_owned(),
        ),
        ("two Tgid lines", format!("Tgid:\t{id}\n{}", text(clear))),
        (
            "a Tgid that is no decimal number",
            owned(&format!("{id}x"), clear),
        ),
        ("a Tgid with a sign", owned(&format!("+{id}"), clear)),
        ("an empty Tgid", owned("", clear)),
    ];
    for (row, status) in owners {
        assert_eq!(checked(status.as_bytes()), no_owner, "{row}");
    }
    let cut = unread("/proc/self/status ends with no newline");
    assert_eq!(
        checked(b"Name:\tx\nSigIgn:\t00000000"),
        cut,
        "a mask cut short of its line feed"
    );
    assert_eq!(checked(b""), cut, "an empty text");
    let filled = |length: usize| {
        let lines = text("0000000000000000");
        format!("{}\n{lines}", "x".repeat(length - lines.len() - 1))
    };
    let (full, over) = (filled(1 << 20), filled((1 << 20) + 1));
    assert_eq!(full.len(), 1 << 20);
    assert_eq!(checked(full.as_bytes()), Ok(()), "a text of 1 MiB");
    assert_eq!(
        checked(over.as_bytes()),
        unread("/proc/self/status is longer than 1048576 bytes"),
        "one byte more"
    );
    let mut endless = Endless(0);
    assert_eq!(
        sigchld_delivered(named, &mut endless, proc, proc, id),
        unread("/proc/self/status is longer than 1048576 bytes"),
        "a reader that yields more than the bound"
    );
    assert_eq!(
        endless.0,
        (1 << 20) + 1,
        "the read takes one byte beyond the bound and no more"
    );
    assert_eq!(
        sigchld_delivered(named, Unreadable, proc, proc, id),
        unread("/proc/self/status is unread: a failed read")
    );
    assert_eq!(
        sigchld_delivered(named, Broken(text(clear).as_bytes()), proc, proc, id),
        unread("/proc/self/status is unread: a read that fails behind its bytes"),
        "a reader that fails behind a whole text with a clear mask and the own id"
    );
    assert_eq!(
        sigchld_delivered(
            named,
            text("0000000000000000").as_bytes(),
            proc + 1,
            proc,
            id
        ),
        unread("/proc/self/status is read from a file off the procfs at /proc"),
        "a status file on another device than /proc"
    );
    let own = fs::File::open("/proc/self/status").expect("the status opens");
    let from = own.metadata().expect("the status file reads");
    assert!(from.is_file(), "the host's status is a regular file");
    let expected = own_sigchld();
    assert_eq!(
        sigchld_delivered(named, own, from.dev(), proc, id),
        expected,
        "the test process's own status is admitted where it takes SIGCHLD and refused where it \
         ignores the signal"
    );
    let first = fs::File::open("/proc/1/status").expect("the status of process 1 opens");
    let from = first.metadata().expect("the status file reads");
    if std::process::id() != 1 {
        assert_eq!(
            sigchld_delivered(Path::new("/proc/1/status"), first, from.dev(), proc, id),
            unread("/proc/1/status is the status of another process"),
            "the status file of process 1, a regular file on the device of /proc"
        );
    }
}

#[test]
fn the_status_name_is_opened_with_no_wait_and_read_as_a_regular_file_alone() {
    use kestrike_tools::tools::measure_judge::exit_readable;
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let unread = |name: &Path, reason: &str| {
        let name = name.display();
        Err(format!("{name} {reason}, so fio's exit could not be read"))
    };
    let fifo = super::fifo(scratch.path(), "status.fifo");
    let (sent, taken) = std::sync::mpsc::channel();
    let named = fifo.clone();
    std::thread::spawn(move || sent.send(exit_readable(&named, proc)));
    let opened = taken
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the open of a FIFO with no writer returns inside five seconds");
    assert_eq!(opened, unread(&fifo, "is no regular file"), "a FIFO");
    assert_eq!(
        exit_readable(scratch.path(), proc),
        unread(scratch.path(), "is no regular file"),
        "a directory"
    );
    let absent = scratch.path().join("absent");
    assert_eq!(
        exit_readable(&absent, proc),
        unread(&absent, "is unread: No such file or directory (os error 2)")
    );
    let text = scratch.file("status", b"SigIgn:\t0000000000000000\n");
    assert_eq!(
        exit_readable(Path::new(&text), proc),
        unread(
            Path::new(&text),
            "is read from a file off the procfs at /proc"
        ),
        "a regular file on another device than /proc"
    );
    let expected = own_sigchld();
    assert_eq!(
        exit_readable(Path::new("/proc/self/status"), proc),
        expected,
        "the test process's own status is admitted where it takes SIGCHLD and refused where it \
         ignores the signal"
    );
    if std::process::id() != 1 {
        assert_eq!(
            exit_readable(Path::new("/proc/1/status"), proc),
            unread(
                Path::new("/proc/1/status"),
                "is the status of another process"
            ),
            "the status file of process 1 at the status name"
        );
    }
}

#[test]
fn a_block_device_shorter_than_the_span_is_refused_and_a_regular_file_is_not() {
    use kestrike_tools::tools::measure_judge::spanned;
    let span = u128::from(SPAN);
    let shorter = format!(
        "the block device holds {} bytes, fewer than the {span} bytes the job writes",
        SPAN - 1
    );
    assert_eq!(spanned(true, SPAN - 1, span), Err(shorter));
    assert_eq!(spanned(true, SPAN, span), Ok(()));
    assert_eq!(spanned(true, SPAN + 1, span), Ok(()));
    assert_eq!(
        spanned(false, SPAN - 1, span),
        Ok(()),
        "the prefill extends a regular file"
    );
    assert_eq!(spanned(true, 0, 0), Ok(()));
}

#[test]
fn the_working_directory_and_its_path_are_held_to_one_mount_by_their_mnt_id_lines() {
    use kestrike_tools::tools::measure_judge::same_mount;
    use std::os::fd::AsRawFd;
    let info = |id: &str| format!("pos:\t0\nflags:\t0100000\nmnt_id:\t{id}\nino:\t77\n");
    let compared = |held: &str, named: &str| same_mount(held.as_bytes(), named.as_bytes());
    assert_eq!(compared(&info("29"), &info("29")), Ok(true));
    assert_eq!(compared(&info("29"), &info("31")), Ok(false));
    let unread = |reason: &str| Err(format!("the mount of a directory is unread: {reason}"));
    let one = info("29");
    assert_eq!(
        same_mount(Unreadable, one.as_bytes()),
        unread("a failed read")
    );
    assert_eq!(
        same_mount(one.as_bytes(), Unreadable),
        unread("a failed read")
    );
    let no_line = unread("its text holds no one mnt_id line of a decimal number");
    for (row, text) in [
        ("no line", "pos:\t0\n".to_owned()),
        ("two lines", format!("{one}mnt_id:\t29\n")),
        ("no decimal number", info("2x")),
        ("an empty value", info("")),
        ("a sign", info("+29")),
    ] {
        assert_eq!(compared(&text, &one), no_line, "{row}: the held directory");
        assert_eq!(compared(&one, &text), no_line, "{row}: the named directory");
    }
    let filled = |length: usize| format!("{one}{}\n", "x".repeat(length - one.len() - 1));
    let (full, over) = (filled(1 << 20), filled((1 << 20) + 1));
    assert_eq!(full.len(), 1 << 20);
    assert_eq!(compared(&full, &full), Ok(true), "two texts of 1 MiB");
    let longer = unread("its text is longer than 1048576 bytes");
    assert_eq!(
        compared(&over, &one),
        longer,
        "one byte more: the held directory"
    );
    assert_eq!(
        compared(&one, &over),
        longer,
        "one byte more: the named directory"
    );
    let mut endless = Endless(0);
    assert_eq!(
        same_mount(&mut endless, one.as_bytes()),
        longer,
        "a reader that yields more than the bound"
    );
    assert_eq!(
        endless.0,
        (1 << 20) + 1,
        "the read takes one byte beyond the bound and no more"
    );
    let held = fs::File::open(".").expect("the working directory opens");
    let opened = || {
        let name = format!("/proc/self/fdinfo/{}", held.as_raw_fd());
        fs::File::open(name).expect("the descriptor's text opens")
    };
    assert_eq!(
        same_mount(opened(), opened()),
        Ok(true),
        "the host's text of one descriptor"
    );
    use std::os::unix::fs::MetadataExt;
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let relative = Path::new("no-such-name.img");
    let from = fs::canonicalize(".").expect("the working directory resolves");
    let mounts = listed(&[proc], &lineage(&from));
    assert_eq!(
        through_proc(relative, &mounts, proc),
        Ok(false),
        "a relative name with the texts of both directories on the device of /proc"
    );
    use kestrike_tools::tools::measure_judge::{through_texts, working_directory};
    let in_turn = |ids: [&str; 2]| {
        let mut texts = ids.map(info).into_iter();
        through_texts(relative, &mounts, working_directory, move |_| {
            let text = texts
                .next()
                .expect("a text for each of the two directories");
            Ok(std::io::Cursor::new(text.into_bytes()))
        })
    };
    assert_eq!(
        in_turn(["29", "29"]),
        Ok(false),
        "two texts of one mount id"
    );
    assert_eq!(
        in_turn(["29", "31"]),
        Err(format!(
            "{relative:?}: the working directory stands on another mount than the one its path \
             {from:?} names"
        )),
        "two texts whose mount ids differ refuse a relative name"
    );
    let refusal = through_proc(relative, &mounts, proc + 1)
        .expect_err("the texts of the two directories stand off the device given for /proc");
    assert!(
        refusal.starts_with("\"no-such-name.img\": /proc/self/fdinfo/")
            && refusal.ends_with(" is no regular file on the device of /proc"),
        "{refusal}"
    );
}

#[test]
fn an_absolute_name_takes_no_lookup_of_the_working_directory() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let workload = path("workload.json");
    let gone = |left: &str, [job, output, receipt]: [&str; 3]| {
        let left = dir.join(left);
        fs::create_dir(&left).expect("the directory is made");
        let mut command = Command::new("sh");
        command
            .args(["-c", r#"cd "$1" && rmdir "$1" && shift && exec "$@""#, "sh"])
            .arg(&left)
            .arg(BINARY)
            .arg(package().join("../.."))
            .arg("measure-judge")
            .args(
                RunArgs {
                    workload: &workload,
                    device: &device,
                    fio: &fio,
                    job,
                    output,
                    receipt,
                }
                .args(),
            );
        crate::restart::bounded(command, std::time::Duration::from_secs(120))
    };
    scratch.file("gone.json.report", named_output(&device).as_bytes());
    let names = ["fio", "json", "receipt"].map(|end| scratch_path(&dir, &format!("gone.{end}")));
    let run = gone("left", [&names[0], &names[1], &names[2]]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(
        lookup_error(&dir.join("gone.receipt")),
        None,
        "the run with absolute names publishes its receipt"
    );
    let names = ["json", "receipt"].map(|end| scratch_path(&dir, &format!("near.{end}")));
    let run = gone("left-again", ["./near.fio", &names[0], &names[1]]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        "measure-judge: fio-run: \"./near.fio\": No such file or directory (os error 2)\n",
        "a relative name in a working directory that is gone"
    );
    for made in [
        "near.json",
        "near.receipt",
        "near.receipt.part",
        "near.json.starts",
    ] {
        let gone = lookup_error(&dir.join(made));
        assert_eq!(gone, Some(std::io::ErrorKind::NotFound), "{made}");
    }
}

#[test]
fn a_relative_path_is_walked_from_the_directory_the_process_holds() {
    use kestrike_tools::tools::measure_judge::walked;
    use std::os::unix::fs::MetadataExt;
    let scratch = Bench::new();
    let dir = fs::canonicalize(scratch.path()).expect("the scratch resolves");
    let device = fs::metadata("/proc").expect("/proc reads").dev();
    let around = lineage(&dir);
    let proc = listed(&[device], &around);
    let other = dir.join("other");
    fs::create_dir(&other).expect("the directory is made");
    scratch.file("a.img", b"");
    let identity = |path: &Path| {
        let meta = fs::metadata(path).expect("the directory reads");
        (meta.dev(), meta.ino())
    };
    let (held, covered) = (identity(&dir), identity(&other));
    let relative = Path::new("a.img");
    assert_eq!(walked(relative, &proc, &dir, held), Ok(false));
    let refusal = format!(
        "{relative:?}: the working directory is another directory than the one its path {dir:?} \
         names"
    );
    assert_eq!(
        walked(relative, &proc, &dir, covered),
        Err(refusal),
        "the path of the working directory names another directory than the one held"
    );
    assert_eq!(
        walked(relative, &proc, &dir, (device, held.1)),
        Ok(true),
        "a working directory on a procfs device"
    );
    let absolute = dir.join("a.img");
    assert_eq!(
        walked(&absolute, &proc, &dir, covered),
        Ok(false),
        "an absolute path starts at the root"
    );
    let under_file = dir.join("a.img/../a.img");
    let left = dir.join("a.img");
    assert_eq!(
        walked(&under_file, &proc, &dir, held),
        Err(format!(
            "{under_file:?}: a .. step leaves {left:?}, which is no directory"
        )),
        "the kernel refuses a .. step from a file"
    );
    assert!(fs::metadata(&under_file).is_err(), "the kernel refuses it");
    let unlisted = |path: &Path, at: &Path| {
        Err(format!(
            "{path:?}: {at:?} stands on a device that no row of /proc/self/mountinfo names"
        ))
    };
    let bare = listed(&[device], &[]);
    assert_eq!(
        walked(relative, &bare, &dir, held),
        unlisted(relative, &dir),
        "the held directory of a relative name stands on a device the list does not name"
    );
    assert_eq!(
        walked(Path::new("absent.img"), &bare, &dir, held),
        unlisted(Path::new("absent.img"), &dir),
        "the held directory is refused ahead of an absent name under it"
    );
    assert_eq!(
        walked(relative, &bare, &dir, (device, held.1)),
        Ok(true),
        "a working directory on a procfs device is named as one"
    );
    assert_eq!(
        walked(&absolute, &bare, &dir, held),
        unlisted(&absolute, Path::new("/")),
        "the root of an absolute name stands on a device the list does not name"
    );
    let rest: Vec<u64> = around.iter().copied().filter(|at| *at != held.0).collect();
    let lower = listed(&[device], &rest);
    let mut above: Vec<&Path> = absolute.ancestors().collect();
    above.reverse();
    let first = above
        .into_iter()
        .find(|at| fs::metadata(at).expect("the directory reads").dev() == held.0)
        .expect("a directory of the path stands on the scratch directory's device");
    assert_eq!(
        walked(&absolute, &lower, &dir, held),
        unlisted(&absolute, first),
        "the first component on the device whose row the list lacks"
    );
    assert!(!around.contains(&(device + 1)), "{around:?}");
    let elsewhere = listed(&[device + 1], &around);
    let onto = dir.join("onto");
    std::os::unix::fs::symlink("/proc/self/status", &onto).expect("the link is made");
    assert_eq!(
        walked(&onto, &elsewhere, &dir, held),
        unlisted(&onto, Path::new("/proc")),
        "a symbolic link's target on a device the list does not name"
    );
    assert_eq!(
        walked(&onto, &proc, &dir, held),
        Ok(true),
        "the same link where the list names that device as a mount of type proc"
    );
    fs::remove_file(&onto).expect("the link is removed");
    fs::remove_dir(&other).expect("the directory is removed");
}

#[test]
fn the_proc_guard_resolves_each_dot_dot_step_and_reads_absence_apart_from_a_failed_lookup() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let proc = fs::metadata("/proc").expect("/proc reads").dev();
    let mounts = listed(&[proc], &lineage(&dir));
    let sub = dir.join("sub");
    fs::create_dir(&sub).expect("the directory is made");
    scratch.file("plain", b"");
    scratch.file("status", b"");
    fs::write(sub.join("linked"), b"").expect("the file is written");
    symlink("/proc/self/status", sub.join("plain")).expect("the link is made");
    symlink("/proc/self/status", dir.join("linked")).expect("the link is made");
    symlink("/proc/self/fd", dir.join("fd")).expect("the link is made");
    let walked = |name: &str| through_proc(&dir.join(name), &mounts, proc);
    let leaves = walked("sub/../plain");
    let lands = walked("sub/../linked");
    let inside = walked("fd/../status");
    let deep = dir.join("deep");
    fs::create_dir_all(deep.join("inner")).expect("the directories are made");
    symlink(deep.join("inner"), dir.join("via")).expect("the link is made");
    symlink("/proc/self/status", deep.join("plain")).expect("the link is made");
    fs::write(deep.join("linked"), b"").expect("the file is written");
    let behind = [walked("via/../plain"), walked("via/../linked")];
    symlink("../plain", sub.join("up-plain")).expect("the link is made");
    symlink("../linked", sub.join("up-linked")).expect("the link is made");
    let up = [walked("sub/up-plain"), walked("sub/up-linked")];
    fs::remove_file(sub.join("up-plain")).expect("the link is removed");
    fs::remove_file(sub.join("up-linked")).expect("the link is removed");
    let under = fs::metadata(&sub).expect("the directory reads");
    let from_sub = |name: &str| {
        let held = (under.dev(), under.ino());
        kestrike_tools::tools::measure_judge::walked(Path::new(name), &mounts, &sub, held)
    };
    let risen = [from_sub("../plain"), from_sub("../linked")];
    fs::remove_file(deep.join("plain")).expect("the link is removed");
    fs::remove_file(deep.join("linked")).expect("the file is removed");
    fs::remove_dir(deep.join("inner")).expect("the directory is removed");
    fs::remove_dir(&deep).expect("the directory is removed");
    assert_eq!(
        behind,
        [Ok(true), Ok(false)],
        "a .. step behind a link is taken from the link's target, whose plain leads onto procfs \
         and whose linked is ordinary"
    );
    let missing = walked("absent/m.fio");
    let locked = dir.join("locked");
    fs::create_dir(&locked).expect("the directory is made");
    let mode = |mode: u32| {
        fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    mode(0o600);
    let unsearched = locked.join("m.fio");
    let denied = lookup_error(&unsearched) == Some(std::io::ErrorKind::PermissionDenied);
    let failed = through_proc(&unsearched, &mounts, proc);
    let left = [walked("locked/../plain"), walked("locked/../linked")];
    let ended = walked("locked/..");
    symlink(&locked, dir.join("into")).expect("the link is made");
    let behind_link = [walked("into/../plain"), walked("into/../linked")];
    let entered = walked("locked");
    let kernel = lookup_error(&dir.join("locked/../plain"));
    let kernel_ended = lookup_error(&dir.join("locked/.."));
    let kernel_behind_link = lookup_error(&dir.join("into/../plain"));
    mode(0o700);
    fs::remove_dir(&locked).expect("the directory is removed");
    let searched = dir.join("searchonly");
    fs::create_dir(&searched).expect("the directory is made");
    fs::set_permissions(&searched, fs::Permissions::from_mode(0o100)).expect("the mode is set");
    let searchable = [
        walked("searchonly/../plain"),
        walked("searchonly/../linked"),
    ];
    fs::set_permissions(&searched, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    fs::remove_dir(&searched).expect("the directory is removed");
    let from_root = |name: &str| {
        let below = dir.join(name);
        let below = below
            .strip_prefix("/")
            .expect("the scratch path is absolute");
        through_proc(&Path::new("/..").join(below), &mounts, proc)
    };
    let at_root = [
        through_proc(Path::new("/../proc/self/status"), &mounts, proc),
        from_root("plain"),
        from_root("linked"),
    ];
    fs::remove_file(sub.join("linked")).expect("the file is removed");
    fs::remove_file(sub.join("plain")).expect("the link is removed");
    fs::remove_dir(&sub).expect("the directory is removed");
    assert_eq!(
        leaves,
        Ok(false),
        "the step leaves sub, whose plain leads onto procfs"
    );
    assert_eq!(
        lands,
        Ok(true),
        "the step lands where linked leads onto procfs"
    );
    assert_eq!(inside, Ok(true), "the step is taken inside procfs");
    assert_eq!(
        up,
        [Ok(false), Ok(true)],
        "a .. step at the start of a link's target is taken from the link's directory, sub, \
         and reaches the ordinary plain and the linked that leads onto procfs"
    );
    assert_eq!(
        risen,
        [Ok(false), Ok(true)],
        "a .. step at the start of a relative path is taken from the directory held, sub, and \
         reaches the ordinary plain and the linked that leads onto procfs"
    );
    assert_eq!(missing, Ok(false), "an absent middle component");
    assert_eq!(
        at_root,
        [Ok(true), Ok(false), Ok(true)],
        "a .. step at the root stays at the root and reaches procfs at /proc, the ordinary plain \
         and the linked that leads onto procfs"
    );
    assert_eq!(
        searchable,
        [Ok(false), Ok(true)],
        "a .. step out of a directory the process searches and cannot read is taken"
    );
    assert_eq!(
        entered,
        Ok(false),
        "a name that ends at a directory of mode 0600 takes no search of that directory"
    );
    let fio = stand_in(&dir);
    let device = scratch.sparse("a.img", SPAN);
    let workload = path("workload.json");
    let job = scratch_path(&dir, "absent/m.fio");
    let (output, receipt) = (
        scratch_path(&dir, "m.json"),
        scratch_path(&dir, "m.receipt"),
    );
    let run = judge(
        &RunArgs {
            workload: &workload,
            device: &device,
            fio: &fio,
            job: &job,
            output: &output,
            receipt: &receipt,
        }
        .args(),
    );
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    let later =
        format!("measure-judge: fio-run: {job:?}: No such file or directory (os error 2)\n");
    assert_eq!(
        stderr(&run),
        later,
        "the run goes on to its own later refusal"
    );
    for made in [
        "absent",
        "m.json",
        "m.receipt",
        "m.receipt.part",
        "m.json.args",
    ] {
        let gone = lookup_error(&dir.join(made));
        assert_eq!(gone, Some(std::io::ErrorKind::NotFound), "{made}");
    }
    if !denied {
        assert_eq!(
            failed,
            Ok(false),
            "this account's lookup under a directory of mode 0600 is admitted and finds no name"
        );
        assert_eq!(
            left,
            [Ok(false), Ok(true)],
            "this account's .. step out of a directory of mode 0600 is admitted and reaches the \
             ordinary plain and the linked that leads onto procfs"
        );
        assert_eq!(
            ended,
            Ok(false),
            "this account's .. step that ends the name is admitted"
        );
        assert_eq!(
            behind_link,
            [Ok(false), Ok(true)],
            "this account's .. step out of a directory of mode 0600 that a link led into is \
             admitted"
        );
        println!("skip: this account looks up a name under a directory of mode 0600");
        return;
    }
    let refusal = format!("{unsearched:?}: Permission denied (os error 13)");
    assert_eq!(
        failed,
        Err(refusal.clone()),
        "a lookup that fails for another reason"
    );
    let stepped = ["plain", "linked"].map(|name| {
        let stepped = dir.join("locked/..").join(name);
        Err::<bool, String>(format!("{stepped:?}: Permission denied (os error 13)"))
    });
    assert_eq!(
        kernel,
        Some(std::io::ErrorKind::PermissionDenied),
        "the kernel refuses a .. step out of a directory the process cannot search"
    );
    assert_eq!(
        left, stepped,
        "a .. step out of a directory the process cannot search is refused as the kernel refuses it"
    );
    let denied_kind = Some(std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        (kernel_ended, kernel_behind_link),
        (denied_kind, denied_kind),
        "the kernel refuses a .. step that ends the name, and one out of a directory that a \
         link led into"
    );
    assert_eq!(
        ended,
        Err(format!(
            "{:?}: Permission denied (os error 13)",
            dir.join("locked/..")
        )),
        "a .. step that ends the name is refused as one in its middle is"
    );
    let behind = ["plain", "linked"].map(|name| {
        let stepped = dir.join("into/..").join(name);
        Err::<bool, String>(format!("{stepped:?}: Permission denied (os error 13)"))
    });
    assert_eq!(
        behind_link, behind,
        "a .. step out of a directory that a symbolic link led into is refused as the kernel \
         refuses it"
    );
    fs::create_dir(&locked).expect("the directory is made");
    mode(0o600);
    let unsearched = unsearched.to_str().expect("UTF-8");
    let names = ["p.fio", "p.json", "p.receipt"].map(|name| scratch_path(&dir, name));
    let run = judge(
        &RunArgs {
            workload: &workload,
            device: &device,
            fio: unsearched,
            job: &names[0],
            output: &names[1],
            receipt: &names[2],
        }
        .args(),
    );
    mode(0o700);
    let listed = fs::read_dir(&locked).expect("the directory lists").count();
    fs::remove_dir(&locked).expect("the directory is removed");
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(stderr(&run), format!("measure-judge: fio-run: {refusal}\n"));
    assert_eq!(listed, 0, "no file is made under the directory");
    for made in ["p.fio", "p.json", "p.receipt", "p.receipt.part"] {
        let gone = lookup_error(&dir.join(made));
        assert_eq!(
            gone,
            Some(std::io::ErrorKind::NotFound),
            "{made}: the refusal stands ahead of the creates"
        );
    }
    let name = Path::new(&fio).file_name().expect("the stand-in's name");
    let left = dir.join("locked/..").join(name);
    let stepped = left.to_str().expect("UTF-8");
    let names = ["q.fio", "q.json", "q.receipt"].map(|name| scratch_path(&dir, name));
    fs::create_dir(&locked).expect("the directory is made");
    mode(0o600);
    let kernel = lookup_error(&left);
    let run = judge(
        &RunArgs {
            workload: &workload,
            device: &device,
            fio: stepped,
            job: &names[0],
            output: &names[1],
            receipt: &names[2],
        }
        .args(),
    );
    mode(0o700);
    fs::remove_dir(&locked).expect("the directory is removed");
    assert_eq!(
        kernel,
        Some(std::io::ErrorKind::PermissionDenied),
        "the kernel refuses the stand-in's name through the .. step"
    );
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(run.stdout.is_empty(), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        format!("measure-judge: fio-run: {left:?}: Permission denied (os error 13)\n"),
        "a --fio whose .. step leaves a directory the process cannot search is refused by the \
         proc guard"
    );
    for made in [
        "q.fio",
        "q.json",
        "q.receipt",
        "q.receipt.part",
        "q.json.starts",
        "q.json.args",
    ] {
        let gone = lookup_error(&dir.join(made));
        assert_eq!(
            gone,
            Some(std::io::ErrorKind::NotFound),
            "{made}: the refusal stands ahead of the creates and of fio's start"
        );
    }
}

fn unlookable_link(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    let dir = to.parent().expect("a directory");
    fs::rename(dir, dir.with_extension("aside"))?;
    fs::write(dir, FOREIGN)?;
    Err(std::io::Error::other("a link that reports an error"))
}

fn unlinked_link(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(to)
}

fn foreign_errored_link(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from)?;
    fs::write(from, FOREIGN)?;
    Err(std::io::Error::other("a link that reports an error"))
}

fn symbolic_link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

fn copied_link(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::copy(from, to).map(drop)
}

fn noted(dir: &Path) -> std::io::Result<bool> {
    use std::io::Write;
    let first = lookup_error(&dir.join("sync.saw")) == Some(std::io::ErrorKind::NotFound);
    let line: &[u8] = match lookup_error(&dir.join("r.receipt")) {
        None => b"stands\n",
        Some(std::io::ErrorKind::NotFound) => b"absent\n",
        Some(_) => b"unread\n",
    };
    let mut saw = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join("sync.saw"))?;
    saw.write_all(line)?;
    Ok(first)
}

fn refused_once_sync(dir: &Path) -> std::io::Result<()> {
    match noted(dir)? {
        true => Err(std::io::Error::other("a refused sync")),
        false => (Publication::SYSTEM.directory_sync)(dir),
    }
}

fn refused_sync(dir: &Path) -> std::io::Result<()> {
    noted(dir)?;
    Err(std::io::Error::other("a refused sync"))
}

fn noting_sync(dir: &Path) -> std::io::Result<()> {
    noted(dir)?;
    (Publication::SYSTEM.directory_sync)(dir)
}

/// `installed_apart` publishes `WROTE` through `installed` under names that act in the directory
/// `held` of `dir` and show the directory `shown`, which is empty. With `linked`, the staged file
/// stands at the receipt's name in `held` ahead of the publication.
fn installed_apart(dir: &Path, linked: bool, calls: Publication) -> Result<Option<String>, String> {
    use kestrike_tools::tools::measure_judge::{Named, fresh, installed};
    let [held, shown] = ["held", "shown"].map(|name| dir.join(name));
    for made in [&held, &shown] {
        fs::create_dir_all(made).expect("the directory is made");
    }
    let [path_at, path_shown] = [&held, &shown].map(|made| made.join("r.receipt"));
    let [part_at, part_shown] = [&held, &shown].map(|made| made.join("r.receipt.part"));
    let staged = fresh(&part_at, linked).expect("the stage is made");
    if linked {
        fs::hard_link(&part_at, &path_at).expect("the stage is linked");
    }
    let path = Named {
        at: &path_at,
        shown: &path_shown,
    };
    let part = Named {
        at: &part_at,
        shown: &part_shown,
    };
    installed(path, part, staged, WROTE, calls)
}

#[test]
fn a_receipt_is_published_in_the_directory_acted_on_and_the_shown_one_gains_no_entry() {
    let scratch = Bench::new();
    let dir = scratch.path().to_path_buf();
    let calls = Publication {
        directory_sync: noting_sync,
        ..Publication::SYSTEM
    };
    assert_eq!(installed_apart(&dir, false, calls), Ok(None));
    assert_eq!(entries(&dir, "held"), ["r.receipt", "sync.saw"]);
    assert_eq!(read(&dir.join("held/r.receipt")), WROTE);
    assert_eq!(
        text_at(dir.join("held/sync.saw")),
        "stands\n",
        "one sync, behind the link"
    );
    assert_eq!(entries(&dir, "shown"), Vec::<String>::new());
}

/// Each row refuses the publication at one step. The receipt is looked up, removed and its removal
/// synced in the directory acted on, and each message gives the shown name. The row of the erring
/// unlink puts a foreign file at both shown names, so a look by a shown name finds another file.
#[test]
fn a_receipt_is_withdrawn_in_the_directory_acted_on_and_the_shown_one_gains_no_entry() {
    let scratch = Bench::new();
    let noting = Publication {
        directory_sync: noting_sync,
        ..calls(errored_link)
    };
    let rows = [
        (
            "the link reports an error",
            false,
            noting,
            "; the receipt is removed",
            vec!["sync.saw"],
            "absent\n",
        ),
        (
            "the directory is not synced",
            false,
            Publication {
                directory_sync: refused_once_sync,
                ..Publication::SYSTEM
            },
            "; the receipt is removed",
            vec!["sync.saw"],
            "stands\nabsent\n",
        ),
        (
            "the unlink reports an error behind the removal",
            false,
            Publication {
                unlink: lost_unlink,
                ..noting
            },
            "the unlink reports an error, and the name is absent behind it",
            vec!["sync.saw", "unlink.calls"],
            "absent\n",
        ),
        (
            "the staged file is not synced",
            true,
            Publication {
                staged_sync: refused_staged_sync,
                ..noting
            },
            "holds the staged file, which is written and not synced",
            vec!["r.receipt"],
            "",
        ),
    ];
    for (at, (row, linked, calls, said, left, saw)) in rows.into_iter().enumerate() {
        let dir = scratch.path().join(at.to_string());
        let foreign = row == "the unlink reports an error behind the removal";
        let shown = ["r.receipt", "r.receipt.part"].map(|name| dir.join("shown").join(name));
        if foreign {
            fs::create_dir_all(dir.join("shown")).expect("the directory is made");
            for name in &shown {
                fs::write(name, FOREIGN).expect("the foreign file is written");
            }
        }
        let refusal = installed_apart(&dir, linked, calls).expect_err(row);
        assert!(refusal.contains(said), "{row}: {refusal}");
        assert!(!refusal.contains("/held"), "{row}: {refusal}");
        assert_eq!(entries(&dir, "held"), left, "{row}: {refusal}");
        let synced = fs::read_to_string(dir.join("held/sync.saw")).unwrap_or_default();
        assert_eq!(synced, saw, "{row}");
        if !foreign {
            assert_eq!(entries(&dir, "shown"), Vec::<String>::new(), "{row}");
            continue;
        }
        assert_eq!(entries(&dir, "shown"), ["r.receipt", "r.receipt.part"]);
        for name in &shown {
            assert_eq!(read(name), FOREIGN, "{row}: {name:?} keeps its bytes");
            let absent = format!(
                "{name:?}: the unlink reports an error, and the name is absent behind it: \
                 {UNLINK_ERROR}"
            );
            assert!(refusal.contains(&absent), "{row}: {refusal}");
        }
    }
}

fn removing_sync(dir: &Path) -> std::io::Result<()> {
    fs::remove_file(dir.join("r.receipt"))?;
    Err(std::io::Error::other("a refused sync"))
}

fn unlooking_sync(dir: &Path) -> std::io::Result<()> {
    fs::rename(dir, dir.with_extension("aside"))?;
    fs::write(dir, FOREIGN)?;
    Err(std::io::Error::other("a refused sync"))
}

fn sealing_sync(dir: &Path) -> std::io::Result<()> {
    let sealed = std::os::unix::fs::PermissionsExt::from_mode(0o500);
    fs::set_permissions(dir, sealed)?;
    Err(std::io::Error::other("a refused sync"))
}

const UNLINK_ERROR: &str = "an unlink that reports an error";

type UnlinkRow<'a> = (
    &'a str,
    fn(&Path) -> std::io::Result<()>,
    &'a str,
    [Option<&'a [u8]>; 2],
);

fn called(name: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let dir = name.parent().expect("a directory");
    let mut calls = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join("unlink.calls"))?;
    let entry = name.file_name().expect("a file name");
    writeln!(calls, "{}", entry.to_string_lossy())
}

fn lost_unlink(name: &Path) -> std::io::Result<()> {
    called(name)?;
    fs::remove_file(name)?;
    Err(std::io::Error::other(UNLINK_ERROR))
}

fn replacing_unlink(name: &Path) -> std::io::Result<()> {
    called(name)?;
    fs::remove_file(name)?;
    fs::write(name, FOREIGN)?;
    Err(std::io::Error::other(UNLINK_ERROR))
}

fn refused_unlink(name: &Path) -> std::io::Result<()> {
    called(name)?;
    Err(std::io::Error::other(UNLINK_ERROR))
}

fn unlooking_unlink(name: &Path) -> std::io::Result<()> {
    called(name)?;
    if name.extension().is_some_and(|end| end == "part") {
        return fs::remove_file(name);
    }
    let dir = name.parent().expect("a directory");
    fs::rename(dir, dir.with_extension("aside"))?;
    fs::write(dir, FOREIGN)?;
    Err(std::io::Error::other(UNLINK_ERROR))
}

fn foreign_link(_: &Path, to: &Path) -> std::io::Result<()> {
    fs::write(to, FOREIGN)?;
    Err(std::io::Error::other("a link that reports an error"))
}

fn absent_link(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("a link that reports an error"))
}

fn hiding_link(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    let dir = to.parent().expect("a directory");
    fs::rename(dir, dir.with_extension("aside"))?;
    fs::write(dir, FOREIGN)
}

fn emptying_link(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from)
}

fn unlinked_ahead(_: &Path) -> std::io::Result<()> {
    panic!("a publication refused at its entry calls no unlink")
}

fn staged_ahead(_: &fs::File) -> std::io::Result<()> {
    panic!("a publication refused at its entry calls no staged sync")
}

#[test]
fn a_stage_that_holds_bytes_or_stands_past_offset_0_is_refused_with_both_names_left() {
    use kestrike_tools::tools::measure_judge::published;
    use std::io::{Seek, SeekFrom, Write};
    let scratch = Bench::new();
    let gone = Some(std::io::ErrorKind::NotFound);
    let untouched = Publication {
        link: linked_ahead,
        directory_sync: synced_ahead,
        unlink: unlinked_ahead,
        staged_sync: staged_ahead,
    };
    const HELD: &[u8] = b"a file that stands at the receipt's name ahead of the run\n";
    for (name, length, offset, present) in [
        ("prefilled", FOREIGN.len(), 0, false),
        ("advanced", 0, 5, false),
        ("prefilled-present", FOREIGN.len(), 0, true),
        ("advanced-present", 0, 5, true),
    ] {
        let dir = scratch.path().join(name);
        fs::create_dir(&dir).expect("the directory is made");
        let (path, part) = (dir.join("r.receipt"), dir.join("r.receipt.part"));
        if present {
            super::planted(&path, HELD);
        }
        let mut made = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .expect("the staging file is made");
        made.write_all(&FOREIGN[..length])
            .expect("the staging file takes its bytes");
        drop(made);
        let mut staged = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&part)
            .expect("the staging file opens at offset 0");
        let at = staged
            .seek(SeekFrom::Start(offset))
            .expect("the handle moves to its offset");
        assert_eq!(at, offset, "{name}");
        let refusal = published(&path, &part, staged, WROTE, untouched);
        let stated = format!(
            "{path:?}: the receipt is not written: the staged file holds {length} bytes at offset \
             {offset}, and the receipt is written only to an empty staged file at offset 0; \
             {part:?} is left as it is"
        );
        assert_eq!(refusal, Err(stated), "{name}");
        assert_eq!(
            read(&part),
            &FOREIGN[..length],
            "{name}: the stage keeps its bytes and its length"
        );
        if present {
            let kept = "the receipt's name keeps the file it held";
            assert_eq!(read(&path), HELD, "{name}: {kept}");
            fs::remove_file(&path).expect("the held file is removed");
        } else {
            assert_eq!(lookup_error(&path), gone, "{name}: no receipt is linked");
        }
        fs::remove_file(&part).expect("the staging file is removed");
        fs::remove_dir(&dir).expect("the directory is removed");
    }
}

#[test]
fn a_regular_stage_that_takes_no_seek_reaches_its_write_and_another_unread_offset_is_refused() {
    use kestrike_tools::tools::measure_judge::published;
    use std::io::{Seek, Write};
    use std::os::unix::fs::OpenOptionsExt;
    const O_PATH: i32 = 0o10000000;
    let scratch = Bench::new();
    let gone = Some(std::io::ErrorKind::NotFound);
    let (path, part) = (
        scratch.path().join("r.receipt"),
        scratch.path().join("r.receipt.part"),
    );
    let empty_regular = |staged: &fs::File| {
        let made = staged.metadata().expect("the handle's attributes read");
        assert!(made.is_file() && made.len() == 0, "{made:?}");
    };
    let staged = fs::File::open("/proc/self/ns/mnt").expect("the namespace file opens");
    empty_regular(&staged);
    let unsought = (&staged)
        .stream_position()
        .expect_err("the namespace file's handle takes no seek");
    let no_seek = std::io::ErrorKind::NotSeekable;
    assert_eq!(unsought.kind(), no_seek, "{unsought}");
    let unwritten = (&staged)
        .write_all(WROTE)
        .expect_err("the namespace file's handle takes no write");
    let refusal = published(&path, &part, staged, WROTE, before_link());
    let stated = format!(
        "{path:?}: the receipt is not written: {unwritten}; {path:?} is absent; {part:?} is \
         absent, and fio-run removes nothing there"
    );
    assert_eq!(
        refusal,
        Err(stated),
        "a regular stage that takes no seek is refused by its write, behind the entry check"
    );
    assert_eq!(lookup_error(&path), gone, "no receipt is linked");
    assert_eq!(lookup_error(&part), gone, "no staging name is made");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)
        .expect("the staging file is made");
    let staged = fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH)
        .open(&part)
        .expect("the staging file opens path-only");
    empty_regular(&staged);
    let unread = (&staged)
        .stream_position()
        .expect_err("a path-only handle reads no offset");
    assert_ne!(unread.kind(), no_seek, "{unread}");
    let untouched = Publication {
        link: linked_ahead,
        directory_sync: synced_ahead,
        unlink: unlinked_ahead,
        staged_sync: staged_ahead,
    };
    let refusal = published(&path, &part, staged, WROTE, untouched);
    let stated = format!(
        "{path:?}: the receipt is not written: the staged file's offset is unread: {unread}; \
         {part:?} is left as it is"
    );
    assert_eq!(
        refusal,
        Err(stated),
        "an offset unread for another reason than a handle that takes no seek is refused"
    );
    assert_eq!(read(&part), b"", "the stage stays empty");
    assert_eq!(lookup_error(&path), gone, "no receipt is linked");
}

#[test]
fn each_arm_of_the_publication_states_both_names_as_it_leaves_them() {
    use kestrike_tools::tools::measure_judge::published;
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    let scratch = Bench::new();
    let bytes = WROTE;
    let gone = Some(std::io::ErrorKind::NotFound);
    let room = |name: &str| {
        let dir = scratch.path().join(name);
        fs::create_dir(&dir).expect("the directory is made");
        let (path, part) = (dir.join("r.receipt"), dir.join("r.receipt.part"));
        let staged = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&part)
            .expect("the staging file is made");
        (dir, path, part, staged)
    };
    let (dir, path, part, staged) = room("unknown");
    let refusal = published(&path, &part, staged, bytes, calls(unlookable_link))
        .expect_err("a link error with an unread receipt name is refused");
    let notdir = "Not a directory (os error 20)";
    let unknown = format!(
        "{path:?}: the link reports an error, and whether the receipt stands is unknown: a link \
         that reports an error; {notdir}; {part:?} is unread, and what it names stays: {notdir}"
    );
    assert_eq!(refusal, unknown);
    assert_eq!(
        read(&dir),
        FOREIGN,
        "the closure's file stands in place of the directory"
    );
    let aside = dir.with_extension("aside");
    assert_eq!(
        read(&aside.join("r.receipt")),
        bytes,
        "the receipt stands where it was linked"
    );
    assert_eq!(
        read(&aside.join("r.receipt.part")),
        bytes,
        "the staging name stands"
    );
    let (_, path, part, staged) = room("unlinked");
    let refusal = published(&path, &part, staged, bytes, calls(unlinked_link))
        .expect_err("a receipt name absent behind the link is refused");
    let absent = format!("{path:?} is absent behind the link, and no receipt stands there");
    assert_eq!(refusal, absent);
    assert_eq!(lookup_error(&path), gone, "the receipt's name stays absent");
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    let (_, path, part, staged) = room("foreign");
    let refusal = published(&path, &part, staged, bytes, calls(foreign_errored_link))
        .expect_err("a link error is refused");
    let foreign = format!(
        "{path:?}: the link reports an error, and the receipt's name holds the staged file: a link that reports an \
         error; the receipt is removed; {part:?} names another file than the one fio-run staged, \
         which stays"
    );
    assert_eq!(refusal, foreign);
    assert_eq!(lookup_error(&path), gone, "the receipt is withdrawn");
    assert_eq!(
        read(&part),
        FOREIGN,
        "the foreign staging entry keeps its bytes"
    );
    let (_, path, part, staged) = room("symbolic");
    let refusal = published(&path, &part, staged, bytes, calls(symbolic_link))
        .expect_err("a symbolic link at the receipt's name is refused");
    let other = format!("{path:?} names another file than the receipt fio-run wrote, which stays");
    assert_eq!(refusal, other);
    let at = fs::symlink_metadata(&path).expect("the symbolic link stands");
    assert!(at.file_type().is_symlink(), "{at:?}");
    assert_eq!(fs::read_link(&path).expect("the link reads"), part);
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    let (_, path, part, staged) = room("copied");
    let refusal = published(&path, &part, staged, bytes, calls(copied_link))
        .expect_err("a copy of the staged file at the receipt's name is refused");
    let other = format!("{path:?} names another file than the receipt fio-run wrote, which stays");
    assert_eq!(
        refusal, other,
        "a file of the staged file's bytes, length and device under another inode is another file"
    );
    assert_eq!(read(&path), bytes, "the copy stays at the receipt's name");
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    for (name, sync, end) in [
        (
            "synced",
            refused_once_sync as fn(&Path) -> _,
            "the receipt is removed",
        ),
        (
            "unsynced",
            refused_sync,
            "the receipt is removed, and the removal is not synced: a refused sync",
        ),
    ] {
        let (dir, path, part, staged) = room(name);
        let refusal = published(
            &path,
            &part,
            staged,
            bytes,
            Publication {
                directory_sync: sync,
                ..Publication::SYSTEM
            },
        )
        .expect_err("a refused directory sync is refused");
        let withdrawn = format!("{dir:?} is not synced: a refused sync; {end}");
        assert_eq!(refusal, withdrawn, "{name}");
        assert_eq!(
            read(&dir.join("sync.saw")),
            b"stands\nabsent\n",
            "{name}: the publication's sync sees the receipt, and the withdrawal's sync runs \
             behind the unlink"
        );
        assert_eq!(lookup_error(&path), gone, "{name}: the receipt is removed");
        assert_eq!(
            lookup_error(&part),
            gone,
            "{name}: the staging name is removed"
        );
    }
    let unwritten = |path: &Path| {
        format!("{path:?}: the receipt is not written: a link that reports an error; {path:?}")
    };
    let (_, path, part, staged) = room("taken");
    let refusal = published(&path, &part, staged, bytes, calls(foreign_link));
    let taken = format!("{} names another file, which stays", unwritten(&path));
    assert_eq!(refusal, Err(taken));
    assert_eq!(read(&path), FOREIGN, "the foreign receipt entry stays");
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    let (_, path, part, staged) = room("unmade");
    let refusal = published(&path, &part, staged, bytes, calls(absent_link));
    assert_eq!(refusal, Err(format!("{} is absent", unwritten(&path))));
    assert_eq!(lookup_error(&path), gone, "no receipt is linked");
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    let (_, path, part, staged) = room("noted");
    let refusal = published(
        &path,
        &part,
        staged,
        bytes,
        Publication {
            unlink: lost_unlink,
            ..calls(symbolic_link)
        },
    );
    let noted = format!(
        "{path:?} names another file than the receipt fio-run wrote, which stays; {part:?}: the \
         unlink reports an error, and the name is absent behind it: {UNLINK_ERROR}"
    );
    assert_eq!(refusal, Err(noted));
    assert_eq!(lookup_error(&part), gone, "the unlink removed the name");
    let at = fs::symlink_metadata(&path).expect("the symbolic link stands behind the lost unlink");
    assert!(at.file_type().is_symlink(), "{at:?}");
    assert_eq!(fs::read_link(&path).expect("the link reads"), part);
    let unlinks: [UnlinkRow; 4] = [
        (
            "lost",
            lost_unlink,
            ": the unlink reports an error, and the name is absent behind it: ",
            [None, None],
        ),
        (
            "retaken",
            replacing_unlink,
            ": the unlink reports an error, and the name names another file behind it, which \
             stays: ",
            [Some(FOREIGN), Some(FOREIGN)],
        ),
        (
            "kept",
            refused_unlink,
            "the receipt stands and binds the output: ",
            [Some(bytes), Some(bytes)],
        ),
        (
            "unlooked",
            unlooking_unlink,
            ": the unlink reports an error, and what the name names behind it is unknown: ",
            [None, None],
        ),
    ];
    for (name, unlink, words, [receipt, staging]) in unlinks {
        let (dir, path, part, staged) = room(name);
        let refusal = published(
            &path,
            &part,
            staged,
            bytes,
            Publication {
                directory_sync: refused_sync,
                unlink,
                ..Publication::SYSTEM
            },
        );
        let named = match name {
            "kept" => String::new(),
            _ => format!("{path:?}"),
        };
        let unsynced = match name {
            "lost" => ", and the removal is not synced: a refused sync",
            _ => "",
        };
        let end = match name {
            "unlooked" => "; Not a directory (os error 20)".to_owned(),
            "kept" => format!("; {part:?} is not removed: {UNLINK_ERROR}"),
            _ => format!("{unsynced}; {part:?}{words}{UNLINK_ERROR}"),
        };
        let stated =
            format!("{dir:?} is not synced: a refused sync; {named}{words}{UNLINK_ERROR}{end}");
        assert_eq!(refusal, Err(stated), "{name}");
        let counted = match name {
            "unlooked" => dir.with_extension("aside"),
            _ => dir.clone(),
        };
        let syncs: &[u8] = match name {
            "lost" => b"stands\nabsent\n",
            _ => b"stands\n",
        };
        assert_eq!(
            read(&counted.join("sync.saw")),
            syncs,
            "{name}: the withdrawal syncs the directory behind an unlink that reports an error \
             only where the receipt's name is then absent"
        );
        assert_eq!(
            read(&counted.join("unlink.calls")),
            b"r.receipt.part\nr.receipt\n",
            "{name}: one unlink call for each of the two names"
        );
        if name == "unlooked" {
            assert_eq!(
                read(&dir),
                FOREIGN,
                "the unlink's file stands for the directory"
            );
            let aside = dir.with_extension("aside");
            assert_eq!(read(&aside.join("r.receipt")), bytes, "the receipt stands");
            continue;
        }
        for (entry, held) in [(&path, receipt), (&part, staging)] {
            match held {
                Some(held) => assert_eq!(read(entry), held, "{name}: {entry:?}"),
                None => assert_eq!(lookup_error(entry), gone, "{name}: {entry:?}"),
            }
        }
    }
    let (dir, path, part, staged) = room("lost-synced");
    let refusal = published(
        &path,
        &part,
        staged,
        bytes,
        Publication {
            directory_sync: refused_once_sync,
            unlink: lost_unlink,
            ..Publication::SYSTEM
        },
    );
    let absent = ": the unlink reports an error, and the name is absent behind it: ";
    let lost = format!(
        "{dir:?} is not synced: a refused sync; {path:?}{absent}{UNLINK_ERROR}; \
         {part:?}{absent}{UNLINK_ERROR}"
    );
    assert_eq!(refusal, Err(lost));
    assert_eq!(
        read(&dir.join("sync.saw")),
        b"stands\nabsent\n",
        "the withdrawal's sync runs behind the unlink that reported an error and left the \
         receipt's name absent"
    );
    assert_eq!(lookup_error(&path), gone, "the unlink removed the receipt");
    let ahead =
        |path: &Path| format!("{path:?} holds the staged file, complete, ahead of fio-run's link");
    let (_, path, part, staged) = room("moved");
    fs::rename(&part, &path).expect("the staged file moves onto the receipt's name");
    let refusal = published(&path, &part, staged, bytes, Publication::SYSTEM);
    let moved = format!("{}: {part:?} is absent", ahead(&path));
    assert_eq!(refusal, Err(moved));
    assert_eq!(read(&path), bytes, "the staged file stands whole");
    let (_, path, part, staged) = room("supplanted");
    fs::rename(&part, &path).expect("the staged file moves onto the receipt's name");
    fs::write(&part, FOREIGN).expect("the replacement is written");
    let refusal = published(&path, &part, staged, bytes, Publication::SYSTEM);
    let supplanted = format!("{}: {part:?} names another file, which stays", ahead(&path));
    assert_eq!(refusal, Err(supplanted));
    assert_eq!(read(&path), bytes, "the staged file stands whole");
    assert_eq!(read(&part), FOREIGN, "the foreign staging entry stays");
    let (_, path, part, staged) = room("vacated");
    fs::remove_file(&part).expect("the staging name is removed");
    let refusal = published(&path, &part, staged, bytes, Publication::SYSTEM);
    let vacated =
        format!("{path:?}: the receipt is not written: {part:?} is absent; {path:?} is absent");
    assert_eq!(refusal, Err(vacated));
    assert_eq!(lookup_error(&path), gone, "no receipt is linked");
    let (_, path, part, staged) = room("crowded");
    fs::rename(&part, part.with_extension("aside")).expect("the staging entry moves aside");
    fs::write(&part, FOREIGN).expect("the replacement is written");
    fs::write(&path, FOREIGN).expect("the foreign receipt entry is written");
    let refusal = published(&path, &part, staged, bytes, Publication::SYSTEM);
    let crowded = format!(
        "{path:?}: the receipt is not written: {part:?} names another file, which stays; \
         {path:?} names another file, which stays"
    );
    assert_eq!(refusal, Err(crowded));
    assert_eq!(read(&path), FOREIGN, "the foreign receipt entry stays");
    assert_eq!(
        read(&part),
        FOREIGN,
        "the foreign staging entry stays beside the foreign receipt entry"
    );
    let badf = "Bad file descriptor (os error 9)";
    let (_, path, part, staged) = room("unwritten");
    drop(staged);
    let unwritable = fs::File::open(&part).expect("the staging file opens for reads");
    let refusal = published(&path, &part, unwritable, bytes, before_link());
    let unwritten = format!("{path:?}: the receipt is not written: {badf}; {path:?} is absent");
    assert_eq!(refusal, Err(unwritten));
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    let (_, path, part, staged) = room("partial");
    drop(staged);
    let unwritable = fs::File::open(&part).expect("the staging file opens for reads");
    fs::hard_link(&part, &path).expect("the staged file is linked at the receipt's name");
    let refusal = published(&path, &part, unwritable, bytes, before_link());
    let partial = format!("{path:?} holds the staged file, which is not written whole: {badf}");
    assert_eq!(refusal, Err(partial));
    assert_eq!(
        read(&path),
        b"",
        "the staged file stands with no byte written"
    );
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    let unsynced = Publication {
        staged_sync: refused_staged_sync,
        ..before_link()
    };
    let (_, path, part, staged) = room("unsettled");
    let refusal = published(&path, &part, staged, bytes, unsynced);
    let unsettled =
        format!("{path:?}: the receipt is not written: a refused staged sync; {path:?} is absent");
    assert_eq!(
        refusal,
        Err(unsettled),
        "a failed sync of the staged receipt refuses the publication ahead of the link"
    );
    assert_eq!(lookup_error(&path), gone, "no receipt is linked");
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    let (_, path, part, staged) = room("unsettled-linked");
    fs::hard_link(&part, &path).expect("the staged file is linked at the receipt's name");
    let refusal = published(&path, &part, staged, bytes, unsynced);
    let held = format!(
        "{path:?} holds the staged file, which is written and not synced: a refused staged sync"
    );
    assert_eq!(refusal, Err(held));
    assert_eq!(read(&path), bytes, "the staged file stands written whole");
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    let (_, path, part, _) = room("unsyncable");
    let (mut reader, writer) = std::io::pipe().expect("a pipe is made");
    crate::restart::nonblocking(&reader).expect("the reader takes the flag");
    let pipe = fs::File::from(std::os::fd::OwnedFd::from(writer));
    let system = Publication {
        staged_sync: Publication::SYSTEM.staged_sync,
        ..before_link()
    };
    let refusal = published(&path, &part, pipe, bytes, system);
    let invalid = format!(
        "{path:?}: the receipt is not written: Invalid argument (os error 22); {path:?} is \
         absent; {part:?} names another file than the one fio-run staged, which stays"
    );
    assert_eq!(
        refusal,
        Err(invalid),
        "fio-run's own staged sync syncs the staged handle, here the writer of a pipe, which \
         takes the bytes and refuses the sync, and its refusal stands ahead of the link"
    );
    let mut arrived = Vec::new();
    let patience = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let ended = loop {
        match reader.read_to_end(&mut arrived) {
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    && std::time::Instant::now() < patience =>
            {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            ended => break ended.map(drop).map_err(|error| error.kind()),
        }
    };
    assert_eq!(
        (arrived.as_slice(), ended),
        (bytes, Ok(())),
        "the pipe holds the receipt's bytes once, and every copy of its writer closes behind the \
         refusal: a child that another case forks holds one until it starts its program"
    );
    assert_eq!(
        read(&part),
        b"",
        "the staging entry of another file stays, with no byte written"
    );
    assert_eq!(lookup_error(&path), gone, "no receipt is linked");
    let (dir, path, part, staged) = room("unsearched");
    fs::rename(&dir, dir.with_extension("aside")).expect("the directory moves aside");
    fs::write(&dir, FOREIGN).expect("a file stands for the directory");
    let refusal = published(&path, &part, staged, bytes, Publication::SYSTEM);
    let unsearched = format!(
        "{path:?}: what the receipt's name holds is unknown: {part:?} is unread, and what it \
         names stays: {notdir}; {notdir}"
    );
    assert_eq!(refusal, Err(unsearched));
    for (name, sync, end) in [
        (
            "rolled",
            noting_sync as fn(&Path) -> _,
            "the receipt is removed",
        ),
        (
            "unrolled",
            refused_sync,
            "the receipt is removed, and the removal is not synced: a refused sync",
        ),
    ] {
        let (dir, path, part, staged) = room(name);
        let refusal = published(
            &path,
            &part,
            staged,
            bytes,
            Publication {
                directory_sync: sync,
                ..calls(errored_link)
            },
        );
        let stated = format!(
            "{path:?}: the link reports an error, and the receipt's name holds the staged file: \
             a link that reports an error; {end}"
        );
        assert_eq!(refusal, Err(stated), "{name}");
        assert_eq!(
            read(&dir.join("sync.saw")),
            b"absent\n",
            "{name}: the withdrawal behind a link error syncs the directory behind its unlink"
        );
        assert_eq!(lookup_error(&path), gone, "{name}: the receipt is removed");
        assert_eq!(
            lookup_error(&part),
            gone,
            "{name}: the staging name is removed"
        );
    }
    let (dir, path, part, staged) = room("removed");
    let refusal = published(
        &path,
        &part,
        staged,
        bytes,
        Publication {
            directory_sync: removing_sync,
            ..Publication::SYSTEM
        },
    );
    let removed = format!(
        "{dir:?} is not synced: a refused sync; {path:?} is absent, and fio-run removes nothing \
         there"
    );
    assert_eq!(
        refusal,
        Err(removed),
        "a receipt name absent at the withdrawal"
    );
    let (dir, path, part, staged) = room("hidden");
    let refusal = published(
        &path,
        &part,
        staged,
        bytes,
        Publication {
            directory_sync: unlooking_sync,
            ..Publication::SYSTEM
        },
    );
    let hidden = format!(
        "{dir:?} is not synced: a refused sync; {path:?} is unread, and what it names stays: \
         {notdir}"
    );
    assert_eq!(
        refusal,
        Err(hidden),
        "a receipt name unread at the withdrawal"
    );
    let (_, path, part, staged) = room("veiled");
    let refusal = published(&path, &part, staged, bytes, calls(hiding_link));
    let veiled = format!(
        "{path:?} is unread behind the link, and what it names stays: {notdir}; {part:?} is \
         unread, and what it names stays: {notdir}"
    );
    assert_eq!(refusal, Err(veiled), "both names unread behind the link");
    let (_, path, part, staged) = room("emptied");
    let linked = published(&path, &part, staged, bytes, calls(emptying_link));
    let emptied = format!("{part:?} is absent, and fio-run removes nothing there");
    assert_eq!(
        linked,
        Ok(Some(emptied)),
        "a staging name absent behind the link is noted beside the publication"
    );
    assert_eq!(read(&path), bytes, "the receipt stands");
    let (probe, _, part, staged) = room("probe");
    drop(staged);
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o500)).expect("the mode is set");
    let unlinked = fs::remove_file(&part).is_ok();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    let mut made = vec![
        "unknown",
        "unknown.aside",
        "unlinked",
        "foreign",
        "symbolic",
        "copied",
    ];
    made.extend(["synced", "unsynced", "probe"]);
    made.extend(["taken", "unmade", "noted", "lost", "retaken", "kept"]);
    made.push("lost-synced");
    made.extend(["unlooked", "unlooked.aside"]);
    made.extend([
        "moved",
        "supplanted",
        "vacated",
        "crowded",
        "unwritten",
        "partial",
        "unsettled",
        "unsettled-linked",
        "unsyncable",
    ]);
    made.extend([
        "unsearched",
        "unsearched.aside",
        "rolled",
        "unrolled",
        "removed",
    ]);
    made.extend([
        "hidden",
        "hidden.aside",
        "veiled",
        "veiled.aside",
        "emptied",
    ]);
    let (dir, path, part, staged) = room("sealed");
    let refusal = published(
        &path,
        &part,
        staged,
        bytes,
        Publication {
            directory_sync: sealing_sync,
            ..Publication::SYSTEM
        },
    );
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    made.push("sealed");
    assert_eq!(lookup_error(&part), gone, "the staging name is removed");
    if unlinked {
        let removed = format!(
            "{dir:?} is not synced: a refused sync; the receipt is removed, and the removal is not \
             synced: a refused sync"
        );
        assert_eq!(
            refusal,
            Err(removed),
            "an account that removes a name from a directory of mode 0500 removes the receipt"
        );
        assert_eq!(lookup_error(&path), gone, "the receipt is removed");
        println!("skip: this account removes a name from a directory of mode 0500");
    } else {
        let stands = format!(
            "{dir:?} is not synced: a refused sync; the receipt stands and binds the output: \
             Permission denied (os error 13)"
        );
        assert_eq!(refusal, Err(stands));
        assert_eq!(read(&path), bytes, "the receipt stands");
    }
    for name in made {
        let made = scratch.path().join(name);
        match fs::symlink_metadata(&made)
            .expect("the entry reads")
            .is_dir()
        {
            true => fs::remove_dir_all(&made).expect("the directory is removed"),
            false => fs::remove_file(&made).expect("the file is removed"),
        }
    }
}
