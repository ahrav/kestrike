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

const OWN: &str = "crates/kestrike-tools/src/tools/measure_composed/fixtures";

fn fixture(name: &str) -> String {
    text(&top().join(OWN).join(name))
}

const STEADY_US: u64 = 5_023_500;
const RESTART_US: u64 = 7_871_250;
const LOAD_ROOM_US: u64 = 120_004_512;
const READS_ROOM_US: u64 = 120_001_250;

fn later(at: u64) -> u64 {
    match at {
        RESTART_US.. => at + LOAD_ROOM_US + READS_ROOM_US,
        STEADY_US.. => at + LOAD_ROOM_US,
        _ => at,
    }
}

fn spaced(text: &str) -> String {
    let moved = |line: &str| -> String {
        if let Some(row) = line.strip_prefix('[') {
            let mut fields = row.splitn(4, ',');
            let times: Vec<String> = (fields.by_ref().take(3))
                .map(|time| later(time.parse().expect("a time")).to_string())
                .collect();
            return format!("[{},{}", times.join(","), fields.next().expect("a row"));
        }
        let mut line = line.to_owned();
        if !line.starts_with("{\"phase\":") {
            return line;
        }
        for key in ["\"begin_us\":", "\"command_us\":", "\"end_us\":"] {
            if let Some(at) = line.find(key) {
                let from = at + key.len();
                let digits = line[from..].bytes().take_while(u8::is_ascii_digit).count();
                let time: u64 = line[from..from + digits].parse().expect("a time");
                line.replace_range(from..from + digits, &later(time).to_string());
            }
        }
        line
    };
    text.split_inclusive('\n').map(moved).collect()
}

fn spaced_samples(scratch: &Path) -> PathBuf {
    let path = scratch.join("spaced-samples.jsonl");
    let samples = spaced(&text(&golden("samples.jsonl")));
    fs::write(&path, samples).expect("the samples file is written");
    path
}

fn evicting(scratch: &Path, name: &str, fills: bool) -> PathBuf {
    let (golden, samples) = (
        text(&golden("composed.jsonl")),
        text(&golden("samples.jsonl")),
    );
    let (golden, samples) = match fills {
        true => (spaced(&golden), spaced(&samples)),
        false => (golden, samples),
    };
    let mut body = String::new();
    for (at, line) in golden.split_inclusive('\n').enumerate() {
        match at + 1 {
            2 => {
                assert_eq!(line.matches("\"evicted\":0").count(), 1);
                body.push_str(&line.replace("\"evicted\":0", "\"evicted\":3"));
            }
            _ => body.push_str(line),
        }
        match at + 1 {
            2 if fills => body.push_str(&fixture("fills-load.jsonl")),
            11 if fills => body.push_str(&fixture("fills-reads.jsonl")),
            _ => {}
        }
    }
    let sealed = format!(
        "{body}{{\"composed_sha256\":\"{}\",\"samples_sha256\":\"{}\"}}\n",
        hexdigest(body.as_bytes()),
        hexdigest(samples.as_bytes())
    );
    let path = scratch.join(name);
    fs::write(&path, sealed).expect("the composed file is written");
    path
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
    let unevicting = golden("composed-sealed.jsonl");
    let scratch = Scratch::within(scratch_root(), "measure-composed");
    let composed = evicting(&scratch.0, "evicting.jsonl", false);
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
    assert_eq!(judge(&composed), (Some(0), lines.clone(), renamed.clone()));
    assert_eq!(lines, fixture("measures.txt"));
    let with_fills = evicting(&scratch.0, "filled.jsonl", true);
    let roomy = spaced_samples(&scratch.0);
    let words = [
        "judge",
        "--workload",
        named(&workload),
        "--samples",
        named(&roomy),
        "--composed",
        named(&with_fills),
    ];
    assert_eq!(ran("measure-composed", &words), (Some(0), lines, renamed));
    let void = "measure-composed: the run is void and gives no figure: load, steady and saturation evicted nothing\n";
    assert_eq!(
        judge(&unevicting),
        (Some(1), String::new(), void.to_owned()),
        "the golden run evicts nothing"
    );

    let other = scratch.0.join("composed.jsonl");
    let sealed = text(&unevicting);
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
    let scratch = Scratch::within(scratch_root(), "measure-composed");
    let composed = evicting(&scratch.0, "evicting.jsonl", false);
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
    let filled = evicting(&scratch.0, "filled.jsonl", true);
    let roomy = spaced_samples(&scratch.0);
    let record = top().join(OWN).join("record.json");
    let record = [
        "record",
        "--workload",
        named(&workload),
        "--samples",
        named(&roomy),
        "--composed",
        named(&filled),
        "--record",
        named(&record),
    ];
    let said = format!("measure-composed: the text is not written whole: {unwritten}\n");
    assert_eq!(unwritable(&record), (Some(3), said));
}

#[test]
fn record_prints_the_run_s_line_and_prints_nothing_for_a_void_run_or_a_record_it_refuses() {
    let (workload, samples) = (golden("workload.json"), golden("samples.jsonl"));
    let scratch = Scratch::within(scratch_root(), "measure-composed");
    let filled = evicting(&scratch.0, "filled.jsonl", true);
    let roomy = spaced_samples(&scratch.0);
    let held = top().join(OWN).join("record.json");
    let recorded = |samples: &Path, composed: &Path, record: &Path| {
        let words = [
            "record",
            "--workload",
            named(&workload),
            "--samples",
            named(samples),
            "--composed",
            named(composed),
            "--record",
            named(record),
        ];
        ran("measure-composed", &words)
    };
    assert_eq!(
        recorded(&roomy, &filled, &held),
        (Some(0), fixture("recorded.json"), String::new())
    );
    let record = |composed: &Path, record: &Path| recorded(&samples, composed, record);
    let void = "measure-composed: the run is void and gives no figure: load, steady and saturation evicted nothing\n";
    let unevicting = golden("composed-sealed.jsonl");
    let sampled = scratch.0.join("sampled.json");
    let mut commands = fixture("record.json");
    for fills in [
        "\"fills-load\":{\"reads\":0,\"writes\":1806},",
        "\"fills-reads\":{\"reads\":0,\"writes\":500},",
    ] {
        assert_eq!(commands.matches(fills).count(), 1, "{fills}");
        commands = commands.replace(fills, "");
    }
    let asked =
        "\"fills\":[\"load\",\"reads\"],\"fills_s\":120,\"spare_slots\":152,\"min_free_slots\":153";
    assert_eq!(commands.matches(asked).count(), 1);
    let none = "\"fills\":[],\"fills_s\":null,\"spare_slots\":0,\"min_free_slots\":1";
    commands = commands.replace(asked, none);
    let stated = hexdigest(spaced(&text(&samples)).as_bytes());
    assert_eq!(commands.matches(&stated).count(), 1);
    commands = commands.replace(&stated, &hexdigest(text(&samples).as_bytes()));
    fs::write(&sampled, &commands).expect("the record is written");
    assert_eq!(
        record(&unevicting, &sampled),
        (Some(1), String::new(), void.to_owned())
    );
    let cut = scratch.0.join("cut.json");
    assert_eq!(commands.matches("\"cut\":null").count(), 1);
    let stated = commands.replace("\"cut\":null", "\"cut\":\"generator\"");
    fs::write(&cut, stated).expect("the record is written");
    let evicting = evicting(&scratch.0, "evicting.jsonl", false);
    let refused = "measure-composed: the record states the cut \"generator\"\n".to_owned();
    assert_eq!(record(&evicting, &cut), (Some(1), String::new(), refused));
    let absent = scratch.0.join("absent.json");
    let (code, lines, said) = record(&evicting, &absent);
    assert_eq!((code, lines.as_str()), (Some(1), ""));
    assert!(
        said.starts_with(&format!("measure-composed: {absent:?}: ")),
        "{said}"
    );
    let unnamed = [
        "record",
        "--workload",
        "w",
        "--samples",
        "s",
        "--composed",
        "c",
    ];
    let said = format!("measure-composed: --record is missing\n{USAGE}\n");
    assert_eq!(
        ran("measure-composed", &unnamed),
        (Some(2), String::new(), said)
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
    let scratch = Scratch::within(scratch_root(), "measure-composed");
    let composed = evicting(&scratch.0, "evicting.jsonl", false);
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
