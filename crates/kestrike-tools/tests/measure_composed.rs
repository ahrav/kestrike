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

const GOLDEN_LINE: &str = "INVALIDATIONS {\"phase\": \"steady\", \"issued\": 3, \"acked\": 3, \"refused\": 0, \"error\": 0, \"held\": 3, \"absent\": 0, \"acked_a_second\": 1.633319, \"p50_ms\": 2.417, \"p90_ms\": 2.750, \"p99_ms\": 2.750, \"longest_ms\": 2.750, \"refusals\": {}, \"history\": 0, \"evicted\": 0, \"journal\": \"open\", \"covered\": 106, \"served\": 0, \"unjudged\": 106, \"unjudged_share\": 1.000000}\n";
const UNEVICTED: &str = "measure-composed: steady evicted nothing\n";
const UNJUDGED: &str = "measure-composed: 106 of the 106 covered gets are unjudged: an acknowledged fill or replace of the key started from the invalidation's start to the get's end, or the get started in the acknowledgment's microsecond, and the files do not state which publication the hit returned; the first is line 26 of the samples file\n";
const SECOND: &str = "crates/kestrike-tools/src/tools/measure_composed/fixtures";
const STEADY: &str = "\"evicted\":0,\"held\":3";
const SHARE: &str = "\"invalidate_share\": 0.25";

fn resealed(composed: &str, samples: &str) -> String {
    let body = &composed[..composed.trim_end().rfind('\n').expect("a last line") + 1];
    format!(
        "{body}{{\"composed_sha256\":\"{}\",\"samples_sha256\":\"{}\"}}\n",
        hexdigest(body.as_bytes()),
        hexdigest(samples.as_bytes())
    )
}

fn sealed(composed: &str, samples: &str) -> String {
    resealed(&format!("{composed}{{}}\n"), samples)
}

fn recorded(run: &str, [samples, workload]: [&str; 2], journal: &str) -> String {
    format!(
        "{{\"clock\":\"shipped\",\"commit\":\"0123456789abcdef0123456789abcdef01234567\",\"compare\":\"whole\",\"cut\":null,\"executable_sha256\":\"5e1f00000000000000000000000000000000000000000000000000000000beef\",\"exit\":0,\"form\":1,{journal}\"kind\":\"made-composed\",\"phases\":[\"load\",\"steady\",\"saturation\",\"restart\",\"refill\"],\"run\":\"{run}\",\"samples_sha256\":\"{}\",\"seed\":34,\"shape\":null,\"shape_product\":null,\"shape_run\":null,\"shape_selected\":null,\"workload_sha256\":\"{}\"}}\n",
        hexdigest(samples.as_bytes()),
        hexdigest(workload.as_bytes())
    )
}

fn once(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

struct Run {
    scratch: Scratch,
    workload: PathBuf,
    samples: PathBuf,
}

impl Run {
    fn golden() -> Run {
        Run {
            scratch: Scratch::within(scratch_root(), "measure-composed"),
            workload: golden("workload.json"),
            samples: golden("samples.jsonl"),
        }
    }

    fn written(&self, name: &str, text: &str) -> PathBuf {
        let path = self.scratch.0.join(name);
        fs::write(&path, text).expect("the file is written");
        path
    }

    fn record(&self, name: &str, journal: &str) -> PathBuf {
        let files = [text(&self.samples), text(&self.workload)];
        let record = recorded("made-run-1", [&files[0], &files[1]], journal);
        self.written(name, &record)
    }

    fn evicting(&self) -> PathBuf {
        let changed = once(
            &text(&golden("composed-sealed.jsonl")),
            STEADY,
            "\"evicted\":5,\"held\":3",
        );
        self.written("evicting.jsonl", &resealed(&changed, &text(&self.samples)))
    }

    fn line(&self, [composed, record]: [&Path; 2], more: &[&str]) -> (Option<i32>, String, String) {
        let files = [
            "--workload",
            named(&self.workload),
            "--samples",
            named(&self.samples),
        ];
        let words: Vec<&str> = (["invalidations"].into_iter())
            .chain(files)
            .chain(["--composed", named(composed), "--record", named(record)])
            .chain(more.iter().copied())
            .collect();
        ran("measure-composed", &words)
    }
}

#[test]
fn invalidations_prints_steady_s_line_and_exits_1_with_it_where_the_run_is_short() {
    let run = Run::golden();
    let composed = golden("composed-sealed.jsonl");
    let open = run.record("open.json", "\"journal\":\"open\",");
    assert_eq!(
        run.line([&composed, &open], &[]),
        (
            Some(1),
            GOLDEN_LINE.to_owned(),
            format!("{UNEVICTED}{UNJUDGED}")
        )
    );
    let evicting = run.evicting();
    let whole = GOLDEN_LINE.replace("\"evicted\": 0", "\"evicted\": 5");
    assert_eq!(
        run.line([&evicting, &open], &[]),
        (Some(0), whole.clone(), UNJUDGED.to_owned()),
        "the unjudged gets are named and change no exit status"
    );

    let closed = run.record("closed.json", "\"journal\":\"closed\",");
    let unopened = "measure-composed: the run's record states the journal \"closed\", and the line counts for a run whose journal stood open alone\n";
    assert_eq!(
        run.line([&evicting, &closed], &[]),
        (
            Some(1),
            whole.replace("\"journal\": \"open\"", "\"journal\": \"closed\""),
            format!("{unopened}{UNJUDGED}")
        )
    );

    let unsealed = once(&text(&composed), STEADY, "\"evicted\":5,\"held\":3");
    let unsealed = run.written("unsealed.jsonl", &unsealed);
    let other = "measure-composed: the composed file's last line states another digest than its bytes hold\n";
    assert_eq!(
        run.line([&unsealed, &open], &[]),
        (Some(1), String::new(), other.to_owned()),
        "the refusal is the judge's"
    );
    let fewer = once(&text(&composed), STEADY, "\"evicted\":0,\"held\":2");
    let fewer = run.written("fewer.jsonl", &resealed(&fewer, &text(&run.samples)));
    let counted = "measure-composed: the composed file counts 2 held and 0 absent keys in phase steady beside 3 acknowledged invalidations, and a phase line states no count of an acknowledged invalidation whose lookup gave neither\n";
    assert_eq!(
        run.line([&fewer, &open], &[]),
        (Some(1), String::new(), counted.to_owned())
    );
    let said = format!("measure-composed: --composed is missing\n{USAGE}\n");
    let unnamed = ["invalidations", "--workload", "w", "--samples", "s"];
    assert_eq!(
        ran("measure-composed", &unnamed),
        (Some(2), String::new(), said)
    );
    let said = format!("measure-composed: --record is missing\n{USAGE}\n");
    let unrecorded = [&unnamed[..], &["--composed", "c"]].concat();
    assert_eq!(
        ran("measure-composed", &unrecorded),
        (Some(2), String::new(), said)
    );
}

#[test]
fn invalidations_refuses_a_run_whose_record_states_no_journal_where_a_get_behind_an_invalidation_ended_error()
 {
    let mut run = Run::golden();
    let hit = "[6861250,6861250,6876250,\"get\",5,200000,\"hit\"]";
    let samples = once(&text(&run.samples), hit, &hit.replace("hit", "error"));
    run.samples = run.written("samples.jsonl", &samples);
    let composed = once(
        &text(&golden("composed-sealed.jsonl")),
        STEADY,
        "\"evicted\":5,\"held\":3",
    );
    let composed = once(
        &composed,
        "\"get\":{\"acked\":0,\"error\":0,\"hit\":211,",
        "\"get\":{\"acked\":0,\"error\":1,\"hit\":210,",
    );
    let composed = run.written("composed.jsonl", &resealed(&composed, &samples));
    let older = run.record("older.json", "");
    let refused = "measure-composed: the record states no journal: it is of a writer older than the member, and the samples of a writer older than the outcome mismatched can hold error for a completed read of other bytes\n";
    assert_eq!(
        run.line([&composed, &older], &[]),
        (Some(1), String::new(), refused.to_owned()),
        "the get of key 5 behind the key's invalidation ended error, which such a writer also wrote for a completed read of other bytes"
    );
    let open = run.record("open.json", "\"journal\":\"open\",");
    let (exit, lines, said) = run.line([&composed, &open], &[]);
    let counted =
        "\"covered\": 105, \"served\": 0, \"unjudged\": 105, \"unjudged_share\": 1.000000}\n";
    let unjudged = UNJUDGED.replace("106", "105").replace("line 26", "line 30");
    assert!(
        exit == Some(0) && lines.ends_with(counted) && said == unjudged,
        "a record that states the journal is of a writer whose error is a read that did not complete: {exit:?} {lines} {said}"
    );
}

struct Second {
    samples: String,
    composed: String,
    workload: String,
}

impl Second {
    fn fixture(run: &Run) -> Second {
        let read = |name: &str| text(&top().join(SECOND).join(name));
        Second {
            samples: read("beside-samples.jsonl"),
            composed: read("beside-composed.jsonl"),
            workload: once(&text(&run.workload), SHARE, "\"invalidate_share\": 0.00"),
        }
    }

    fn flags(&self, run: &Run, name: &str, record: &str) -> [String; 6] {
        let written = |kind: &str, text: &str| {
            let path = run.written(&format!("{name}-{kind}"), text);
            named(&path).to_owned()
        };
        [
            "--beside".to_owned(),
            written("samples.jsonl", &self.samples),
            "--beside-composed".to_owned(),
            written("composed.jsonl", &sealed(&self.composed, &self.samples)),
            "--beside-record".to_owned(),
            written("record.json", record),
        ]
    }

    fn record(&self, run: &str) -> String {
        let files = [self.samples.as_str(), self.workload.as_str()];
        recorded(run, files, "\"journal\":\"open\",")
    }
}

const BESIDE_LINE: &str = "BESIDE {\"phase\": \"steady\", \"run\": \"made-run-1\", \"beside_run\": \"made-run-2\", \"hit_bytes_a_second\": 111118, \"beside_hit_bytes_a_second\": 331123, \"hit_ratio\": 0.335578, \"fill_bytes_a_second\": 113348, \"beside_fill_bytes_a_second\": 4460, \"fill_ratio\": 25.414062}\n";

#[test]
fn invalidations_prints_the_pair_s_line_and_keeps_its_own_line_and_shortfalls_where_the_run_beside_is_refused()
 {
    let run = Run::golden();
    let composed = golden("composed-sealed.jsonl");
    let open = run.record("open.json", "\"journal\":\"open\",");
    let evicting = run.evicting();
    let whole = GOLDEN_LINE.replace("\"evicted\": 0", "\"evicted\": 5");
    let second = Second::fixture(&run);
    let line = |composed: &Path, flags: &[String; 6]| {
        let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
        run.line([composed, &open], &flags)
    };
    let pair = second.flags(&run, "pair", &second.record("made-run-2"));
    assert_eq!(
        line(&evicting, &pair),
        (
            Some(0),
            format!("{whole}{BESIDE_LINE}"),
            UNJUDGED.to_owned()
        )
    );
    assert_eq!(
        line(&composed, &pair),
        (
            Some(1),
            format!("{GOLDEN_LINE}{BESIDE_LINE}"),
            format!("{UNEVICTED}{UNJUDGED}")
        )
    );

    let built = once(&second.record("made-run-2"), "5e1f0000", "5e1f0001");
    let built = second.flags(&run, "built", &built);
    let another = "measure-composed: the run beside: its record states another executable_sha256 than this run's record\n";
    assert_eq!(
        line(&composed, &built),
        (
            Some(1),
            GOLDEN_LINE.to_owned(),
            format!("{UNEVICTED}{UNJUDGED}{another}")
        ),
        "this run's line and its shortfalls stand ahead of the refusal of the run beside"
    );
    assert_eq!(
        line(&evicting, &built),
        (Some(1), whole.clone(), format!("{UNJUDGED}{another}"))
    );

    let (own, zero) = (
        hexdigest(text(&run.workload).as_bytes()),
        hexdigest(second.workload.as_bytes()),
    );
    let renamed = |text: String| {
        let text = once(&text, &own, &zero);
        once(&text, "\"run\":\"made-run-1\"", "\"run\":\"made-run-3\"")
    };
    let copy = Second {
        samples: renamed(text(&run.samples)),
        composed: renamed(text(&golden("composed.jsonl"))),
        workload: second.workload.clone(),
    };
    let copied = copy.flags(&run, "copy", &copy.record("made-run-3"));
    let (exit, lines, said) = line(&evicting, &copied);
    let untaped = format!(
        "{UNJUDGED}measure-composed: the run beside: the files depart from the tape, where a line past "
    );
    assert!(
        exit == Some(1) && lines == whole && said.starts_with(&untaped),
        "this run's rows under another run name and the digest of the share at 0.00 are no run of that workload's tape: {exit:?} {lines} {said}"
    );

    let mut absent = pair.clone();
    absent[3] = named(&run.scratch.0.join("absent.jsonl")).to_owned();
    let (exit, lines, said) = line(&evicting, &absent);
    let unread = format!("{UNJUDGED}measure-composed: {:?}: ", absent[3]);
    assert!(
        exit == Some(1) && lines == whole && said.starts_with(&unread),
        "{exit:?} {lines} {said}"
    );
    let flags: Vec<&str> = pair[..4].iter().map(String::as_str).collect();
    let (exit, lines, said) = run.line([&evicting, &open], &flags);
    let apart = "measure-composed: --beside, --beside-composed and --beside-record name the three files of one run and are given together\n";
    assert!(
        exit == Some(2) && lines.is_empty() && said.starts_with(apart),
        "{exit:?} {lines} {said}"
    );
}

#[test]
fn invalidations_exits_3_where_standard_output_takes_no_byte_also_for_a_short_phase() {
    let run = Run::golden();
    let composed = golden("composed-sealed.jsonl");
    let open = run.record("open.json", "\"journal\":\"open\",");
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    let files = [
        "--workload",
        named(&run.workload),
        "--samples",
        named(&run.samples),
    ];
    let output = Command::new("timeout")
        .args(["-k", "5", "300", BINARY])
        .arg(top())
        .args(["measure-composed", "invalidations"])
        .args(files)
        .args(["--composed", named(&composed), "--record", named(&open)])
        .stdin(Stdio::null())
        .stdout(full)
        .output()
        .expect("the tools binary starts");
    let said = format!(
        "{UNEVICTED}{UNJUDGED}measure-composed: the text is not written whole: No space left on device (os error 28)\n"
    );
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned()
        ),
        (Some(3), said)
    );
}

#[test]
fn the_page_and_the_usage_text_name_the_write_beside_a_served_get_as_an_acknowledged_one() {
    let words = |text: &str| text.split_whitespace().collect::<Vec<&str>>().join(" ");
    let page = words(&text(&top().join("docs/agents/tools.md")));
    let rule = "A covered get is `served` where it started behind the acknowledgment and no acknowledged fill or replace of the key started from the invalidation's start to the get's end.";
    assert!(page.contains(rule), "the page states the rule otherwise");
    let stated = "no acknowledged fill or replace of the key started from that invalidation's start_us to the get's end_us, both included";
    assert!(words(USAGE).contains(stated), "{USAGE}");
}
