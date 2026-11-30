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

#[cfg(target_os = "linux")]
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
