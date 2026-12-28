#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::measure::judge;
use kestrike_tools::measure::samples::Samples;
use kestrike_tools::measure::workload::Workload;
use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::measure_composed::USAGE;
use kestrike_tools::tools::measure_composed::member::split;

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const FIXTURES: &str =
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures";

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn golden(name: &str) -> PathBuf {
    top().join(FIXTURES).join(name)
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn ran(tool: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let output = Command::new("timeout")
        .args(["-k", "5", "300", BINARY])
        .arg(top())
        .arg(tool)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("the tools binary starts");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn named(path: &Path) -> &str {
    path.to_str().expect("a path of UTF-8")
}

#[test]
fn tape_prints_the_cell_s_fixture_tape_and_prints_nothing_for_a_seed_or_a_file_it_refuses() {
    let workload = golden("workload.json");
    let tape = ran(
        "measure-composed",
        &["tape", "--workload", named(&workload), "--seed", "34"],
    );
    assert_eq!(tape, (Some(0), text(&golden("tape.jsonl")), String::new()));

    let other = ran(
        "measure-composed",
        &["tape", "--workload", named(&workload), "--seed", "35"],
    );
    let refused = "measure-composed: the seed is none of the workload file's seeds\n".to_owned();
    assert_eq!(other, (Some(1), String::new(), refused));

    let scratch = Scratch::within(scratch_root(), "measure-composed");
    let plain = scratch.0.join("plain.json");
    let cut = split(text(&workload).as_bytes())
        .expect("the fixture splits")
        .plain;
    fs::write(&plain, cut).expect("the plain file is written");
    let unsplit = ran(
        "measure-composed",
        &["tape", "--workload", named(&plain), "--seed", "34"],
    );
    let refused = format!("measure-composed: {plain:?}: composition: the key is missing\n");
    assert_eq!(unsplit, (Some(1), String::new(), refused));
}

#[test]
fn judge_prints_the_lines_measure_judge_prints_for_the_run_s_samples_under_the_file_without_its_member()
 {
    let (workload, samples) = (golden("workload.json"), golden("samples.jsonl"));
    let composed = golden("composed-sealed.jsonl");
    let scratch = Scratch::within(scratch_root(), "measure-composed");
    let plain = scratch.0.join("plain.json");
    let cut = split(text(&workload).as_bytes())
        .expect("the fixture splits")
        .plain;
    fs::write(&plain, &cut).expect("the plain file is written");
    let (own, inner) = (
        hexdigest(text(&workload).as_bytes()),
        hexdigest(cut.as_bytes()),
    );
    let restated = scratch.0.join("samples.jsonl");
    let golden_samples = text(&samples);
    assert_eq!(golden_samples.matches(&own).count(), 1);
    fs::write(&restated, golden_samples.replace(&own, &inner)).expect("the samples are written");

    let present = [
        "samples",
        "--workload",
        named(&plain),
        "--samples",
        named(&restated),
    ];
    let untaped = format!(
        "measure-judge: {restated:?}: phase steady: row 0 of the tape's open section, of key 0, \
         is missing\n"
    );
    assert_eq!(
        ran("measure-judge", &present),
        (Some(1), String::new(), untaped)
    );
    let inner_workload = Workload::read(cut.as_bytes()).expect("the plain file reads");
    let restated_samples = Samples::read(text(&restated).as_bytes()).expect("the samples read");
    let verdict = judge::judge(&inner_workload, &restated_samples).expect("the rows are judged");
    let lines = verdict.text();
    let noted = |note: &String| format!("measure-judge: {note}\n");
    let notes: String = verdict.notes().iter().map(noted).collect();
    assert!(
        lines.contains("\"target\": \"made-composed.first-recovered-hit\""),
        "{lines}"
    );

    let files = |composed: &Path| -> Vec<String> {
        let pairs = [
            ("--workload", &*workload),
            ("--samples", &*samples),
            ("--composed", composed),
        ];
        let flags = pairs
            .iter()
            .flat_map(|(flag, path)| [(*flag).to_owned(), named(path).to_owned()]);
        std::iter::once("judge".to_owned()).chain(flags).collect()
    };
    let judge = |composed: &Path| {
        let files = files(composed);
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        ran("measure-composed", &files)
    };
    let renamed = notes.replace("measure-judge: ", "measure-composed: ");
    let not_full = "measure-composed: the run is no run of a full volume and enters no row: load, steady and saturation evicted nothing\n";
    let noted = format!("{not_full}{renamed}");
    assert_eq!(judge(&composed), (Some(0), lines, noted));

    let other = scratch.0.join("composed.jsonl");
    let sealed = text(&composed);
    let body = &sealed[..sealed.trim_end().rfind('\n').expect("a last line") + 1];
    let body = body.replace(&own, &"0".repeat(64));
    let changed = format!(
        "{body}{{\"composed_sha256\":\"{}\",\"samples_sha256\":\"{}\"}}\n",
        hexdigest(body.as_bytes()),
        hexdigest(golden_samples.as_bytes())
    );
    fs::write(&other, changed).expect("the composed file is written");
    let refused =
        "measure-composed: the composed file names another workload file's digest\n".to_owned();
    assert_eq!(judge(&other), (Some(1), String::new(), refused));

    let absent = scratch.0.join("absent.jsonl");
    let (code, lines, said) = judge(&absent);
    assert_eq!((code, lines.as_str()), (Some(1), ""));
    assert!(
        said.starts_with(&format!("measure-composed: {absent:?}: ")),
        "{said}"
    );
}

#[test]
fn both_words_exit_3_with_one_line_where_standard_output_takes_no_byte() {
    let (workload, samples) = (golden("workload.json"), golden("samples.jsonl"));
    let composed = golden("composed-sealed.jsonl");
    let unwritable = |args: &[&str]| {
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("/dev/full opens");
        let output = Command::new("timeout")
            .args(["-k", "5", "300", BINARY])
            .arg(top())
            .arg("measure-composed")
            .args(args)
            .stdin(Stdio::null())
            .stdout(full)
            .output()
            .expect("the tools binary starts");
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let unwritten = "No space left on device (os error 28)";
    let tape = unwritable(&["tape", "--workload", named(&workload), "--seed", "34"]);
    let said = format!("measure-composed: the tape is not written whole: {unwritten}\n");
    assert_eq!(tape, (Some(3), said));
    let judge = [
        "judge",
        "--workload",
        named(&workload),
        "--samples",
        named(&samples),
        "--composed",
        named(&composed),
    ];
    let (code, notes) = match ran("measure-composed", &judge) {
        (code, lines, notes) if !lines.is_empty() => (code, notes),
        written => panic!("the judgment prints no line: {written:?}"),
    };
    assert_eq!(code, Some(0), "{notes}");
    let said = format!("{notes}measure-composed: the text is not written whole: {unwritten}\n");
    assert_eq!(
        unwritable(&judge),
        (Some(3), said),
        "the judgment's notes stand ahead of the line on the write"
    );
}

#[test]
fn a_missing_or_unknown_word_exits_2_with_its_reason_and_the_usage() {
    for (args, reason) in [
        (&[][..], "the word is missing"),
        (&["samples"][..], "unknown word \"samples\""),
        (&["tape", "--workload", "w"][..], "--seed is missing"),
    ] {
        let said = format!("measure-composed: {reason}\n{USAGE}\n");
        assert_eq!(
            ran("measure-composed", args),
            (Some(2), String::new(), said)
        );
    }
}

#[test]
fn both_words_read_a_workload_file_named_by_a_descriptor_of_the_process_that_starts_them() {
    use std::os::fd::AsRawFd;
    let (workload, samples) = (golden("workload.json"), golden("samples.jsonl"));
    let composed = golden("composed-sealed.jsonl");
    let held = fs::File::open(&workload).expect("the fixture opens");
    let by_descriptor = format!("/proc/{}/fd/{}", std::process::id(), held.as_raw_fd());
    let tape = ran(
        "measure-composed",
        &["tape", "--workload", &by_descriptor, "--seed", "34"],
    );
    assert_eq!(tape, (Some(0), text(&golden("tape.jsonl")), String::new()));
    let judge = |workload: &str| {
        let files = ["--samples", named(&samples), "--composed", named(&composed)];
        let words: Vec<&str> = (["judge", "--workload", workload].into_iter())
            .chain(files)
            .collect();
        ran("measure-composed", &words)
    };
    let by_path = judge(named(&workload));
    assert_eq!(by_path.0, Some(0), "{}", by_path.2);
    assert_eq!(judge(&by_descriptor), by_path);
    drop(held);
}

const GOLDEN_LINE: &str = "INVALIDATIONS {\"phase\": \"steady\", \"issued\": 3, \"acked\": 3, \"refused\": 0, \"error\": 0, \"held\": 3, \"absent\": 0, \"acked_a_second\": 1.633319, \"p50_ms\": 2.417, \"p90_ms\": 2.750, \"p99_ms\": 2.750, \"longest_ms\": 2.750, \"refusals\": {}, \"history\": 0, \"evicted\": 0}\n";

fn resealed(composed: &str, samples: &str) -> String {
    let body = &composed[..composed.trim_end().rfind('\n').expect("a last line") + 1];
    format!(
        "{body}{{\"composed_sha256\":\"{}\",\"samples_sha256\":\"{}\"}}\n",
        hexdigest(body.as_bytes()),
        hexdigest(samples.as_bytes())
    )
}

#[test]
fn invalidations_prints_steady_s_line_and_exits_1_with_it_where_the_phase_is_short() {
    let (workload, samples) = (golden("workload.json"), golden("samples.jsonl"));
    let composed = golden("composed-sealed.jsonl");
    let line = |composed: &Path, more: &[&str]| {
        let files = ["--workload", named(&workload), "--samples", named(&samples)];
        let words: Vec<&str> = (["invalidations"].into_iter())
            .chain(files)
            .chain(["--composed", named(composed)])
            .chain(more.iter().copied())
            .collect();
        ran("measure-composed", &words)
    };
    let short = "measure-composed: steady evicted nothing\n".to_owned();
    assert_eq!(
        line(&composed, &[]),
        (Some(1), GOLDEN_LINE.to_owned(), short.clone())
    );

    let scratch = Scratch::within(scratch_root(), "measure-composed");
    let evicting = scratch.0.join("evicting.jsonl");
    let sealed = text(&composed);
    let steady = "\"evicted\":0,\"held\":3";
    assert_eq!(sealed.matches(steady).count(), 1);
    let changed = sealed.replace(steady, "\"evicted\":5,\"held\":3");
    fs::write(&evicting, resealed(&changed, &text(&samples))).expect("the file is written");
    let whole = GOLDEN_LINE.replace("\"evicted\": 0", "\"evicted\": 5");
    assert_eq!(
        line(&evicting, &[]),
        (Some(0), whole.clone(), String::new())
    );

    let own = hexdigest(text(&workload).as_bytes());
    let share = "\"invalidate_share\": 0.25";
    assert_eq!(text(&workload).matches(share).count(), 1);
    let unshared = text(&workload).replace(share, "\"invalidate_share\": 0.0");
    let beside = scratch.0.join("beside.jsonl");
    let other = text(&samples)
        .replace(&own, &hexdigest(unshared.as_bytes()))
        .replace("\"run\":\"made-run-1\"", "\"run\":\"made-run-2\"");
    fs::write(&beside, other).expect("the file is written");
    let ratio = "BESIDE {\"phase\": \"steady\", \"run\": \"made-run-1\", \"beside_run\": \"made-run-2\", \"hit_bytes_a_second\": 111118, \"beside_hit_bytes_a_second\": 111118, \"hit_ratio\": 1.000000, \"fill_bytes_a_second\": 113348, \"beside_fill_bytes_a_second\": 113348, \"fill_ratio\": 1.000000}\n";
    assert_eq!(
        line(&evicting, &["--beside", named(&beside)]),
        (Some(0), format!("{whole}{ratio}"), String::new())
    );
    assert_eq!(
        line(&composed, &["--beside", named(&beside)]),
        (Some(1), format!("{GOLDEN_LINE}{ratio}"), short)
    );
    let refused = "measure-composed: the samples file beside: its workload_sha256 is not the SHA-256 of this workload file with invalidate_share at 0: it is a run of another shape, or of another share than 0\n";
    assert_eq!(
        line(&evicting, &["--beside", named(&samples)]),
        (Some(1), String::new(), refused.to_owned()),
        "a refused file leaves standard output empty"
    );

    let unsealed = scratch.0.join("unsealed.jsonl");
    fs::write(&unsealed, &changed).expect("the file is written");
    let other = "measure-composed: the composed file's last line states another digest than its bytes hold\n";
    assert_eq!(
        line(&unsealed, &[]),
        (Some(1), String::new(), other.to_owned()),
        "the refusal is the judge's"
    );
    let said = format!("measure-composed: --composed is missing\n{USAGE}\n");
    let unnamed = ["invalidations", "--workload", "w", "--samples", "s"];
    assert_eq!(
        ran("measure-composed", &unnamed),
        (Some(2), String::new(), said)
    );
}

#[test]
fn invalidations_exits_3_where_standard_output_takes_no_byte_also_for_a_short_phase() {
    let (workload, samples) = (golden("workload.json"), golden("samples.jsonl"));
    let composed = golden("composed-sealed.jsonl");
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    let files = ["--workload", named(&workload), "--samples", named(&samples)];
    let output = Command::new("timeout")
        .args(["-k", "5", "300", BINARY])
        .arg(top())
        .args(["measure-composed", "invalidations"])
        .args(files)
        .args(["--composed", named(&composed)])
        .stdin(Stdio::null())
        .stdout(full)
        .output()
        .expect("the tools binary starts");
    let said = "measure-composed: steady evicted nothing\nmeasure-composed: the text is not written whole: No space left on device (os error 28)\n";
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned()
        ),
        (Some(3), said.to_owned())
    );
}
