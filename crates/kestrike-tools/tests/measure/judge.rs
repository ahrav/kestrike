#[cfg(target_os = "linux")]
use std::fs;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Command, Output};

use super::{BINARY, golden, package, read};

fn path(name: &str) -> String {
    golden(name).to_str().expect("UTF-8").to_owned()
}

fn judge(args: &[&str]) -> Output {
    Command::new(BINARY)
        .arg(package().join("../.."))
        .arg("measure-judge")
        .args(args)
        .output()
        .expect("the binary starts")
}

fn tape(args: &[&str]) -> Output {
    Command::new(BINARY)
        .arg(package().join("../.."))
        .arg("measure-tape")
        .args(args)
        .output()
        .expect("the binary starts")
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

#[cfg(target_os = "linux")]
struct Scratch(PathBuf);

#[cfg(target_os = "linux")]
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
}

#[cfg(target_os = "linux")]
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

#[test]
fn two_runs_on_the_golden_samples_file_print_the_golden_measure_lines() {
    let (first, second) = (samples(&[]), samples(&[]));
    for run in [&first, &second] {
        assert_eq!(run.status.code(), Some(0), "{}", stderr(run));
    }
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(first.stdout, read(&golden("measures.txt")));
    let text = stderr(&first);
    assert!(
        text.contains("hit-latency-p50: 5 rows give no lower order rank"),
        "{text}"
    );
    assert!(
        text.contains("refill-time: the acknowledged fills hold 7 of 8 keys"),
        "{text}"
    );
    assert!(
        text.contains("phase refill: 1 refused and 1 error rows"),
        "{text}"
    );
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
fn fio_job_prints_the_golden_job_file_of_the_made_workload() {
    let workload = path("workload.json");
    let run = tape(&["fio-job", "--workload", &workload]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("job.fio")));
    let text = String::from_utf8(run.stdout).expect("UTF-8");
    assert!(!text.contains("filename") && !text.contains("size="));
}

#[cfg(target_os = "linux")]
#[test]
fn fio_job_prints_the_golden_flushed_job_file_where_raw_flush_is_true() {
    let scratch = Scratch::new();
    let made = String::from_utf8(read(&golden("workload.json"))).expect("UTF-8");
    let flushed = made.replacen("\"raw_flush\": false", "\"raw_flush\": true", 1);
    assert_ne!(made, flushed);
    let workload = scratch.file("flush.json", flushed.as_bytes());
    let run = tape(&["fio-job", "--workload", &workload]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, read(&golden("job-flush.fio")));
    let plain = String::from_utf8(read(&golden("job.fio"))).expect("UTF-8");
    let with = String::from_utf8(run.stdout).expect("UTF-8");
    assert_eq!(with.matches("fsync=1\nend_fsync=1\n").count(), 2);
    assert_eq!(with.matches("iodepth=1\n").count(), 2);
    let unflushed =
        with.replace("fsync=1\nend_fsync=1\n", "")
            .replacen("iodepth=1\n", "iodepth=2\n", 2);
    assert_eq!(unflushed, plain);
}

#[cfg(target_os = "linux")]
#[test]
fn a_targets_file_with_two_rows_gives_two_lines_and_one_with_none_gives_none() {
    let scratch = Scratch::new();
    let two = r#"{"kind": "made", "targets": [
        {"target": "made.origin-load"}, {"target": "made.hit-throughput"}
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
    let empty = scratch.file("empty.json", br#"{"kind": "made", "targets": []}"#);
    let run = samples(&["--targets", &empty]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn a_target_the_word_does_not_compute_is_passed_over() {
    let scratch = Scratch::new();
    let mixed = r#"{"kind": "made", "targets": [
        {"target": "made.origin-load"}, {"target": "made.raw-read-p50"}
    ]}"#;
    let mixed = scratch.file("mixed.json", mixed.as_bytes());
    let run = samples(&["--targets", &mixed]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let lines = String::from_utf8(run.stdout.clone()).expect("UTF-8");
    assert_eq!(lines.lines().count(), 1);
    assert!(lines.starts_with("MEASURE {\"target\": \"made.origin-load\""));
    assert!(!stderr(&run).contains("made.raw-"), "{}", stderr(&run));
    let (workload, output) = (path("workload.json"), path("fio.json"));
    let args = [
        "fio",
        "--workload",
        &workload,
        "--output",
        &output,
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
    let (reader, writer) = std::io::pipe().expect("the pipe is made");
    drop(reader);
    let workload = path("workload.json");
    let run = Command::new(BINARY)
        .arg(package().join("../.."))
        .arg("measure-tape")
        .args(["fio-job", "--workload", &workload])
        .stdout(std::process::Stdio::from(writer))
        .output()
        .expect("the binary starts");
    assert_eq!(run.status.code(), Some(3));
    assert!(stderr(&run).contains("not written whole"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_refused_input_exits_1_with_no_line() {
    let scratch = Scratch::new();
    let golden_samples = String::from_utf8(read(&golden("samples.jsonl"))).expect("UTF-8");
    let cut: String = golden_samples
        .lines()
        .take(32)
        .map(|line| format!("{line}\n"))
        .collect();
    let cut = scratch.file("cut.jsonl", cut.as_bytes());
    let other = golden_samples.replacen("\"seed\":6", "\"seed\":7", 1);
    let other = scratch.file("seed.jsonl", other.as_bytes());
    let broken = scratch.file("broken.jsonl", &read(&golden("samples.jsonl"))[..200]);
    let steady = golden_samples.replacen("[6000100,6000104,", "[5999999,6000104,", 1);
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
            "line 3",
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
    ];
    for (at, (run, reason)) in cases.iter().enumerate() {
        assert_eq!(run.status.code(), Some(1), "case {at}: {}", stderr(run));
        assert!(run.stdout.is_empty(), "case {at}");
        assert!(stderr(run).contains(reason), "case {at}: {}", stderr(run));
    }
}

#[test]
fn a_usage_fault_exits_2_and_states_the_limit_of_the_raw_figures() {
    let (workload, file) = (path("workload.json"), path("samples.jsonl"));
    let cases: [&[&str]; 9] = [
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
        assert!(
            text.contains("intended issue of an operation that starts late"),
            "{text}"
        );
    }
    let run = tape(&["fio-job", "--workload", &workload, "--seed", "6"]);
    assert_eq!(run.status.code(), Some(2));
    assert!(stderr(&run).contains("measure-tape fio-job --workload FILE"));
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
    let (reader, writer) = std::io::pipe().expect("the pipe is made");
    drop(reader);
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
