use std::ffi::OsString;
use std::path::Path;

use super::super::member::split;
use super::{Word, arguments, judged};
use crate::measure::judge;
use crate::measure::samples::Samples;
use crate::measure::sha256;
use crate::measure::workload::Workload;

const FIXTURES: &str =
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures";

fn golden(name: &str) -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = top.join(FIXTURES).join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}"))
}

struct Files {
    workload: String,
    samples: String,
    composed: String,
}

fn files() -> Files {
    Files {
        workload: golden("workload.json"),
        samples: golden("samples.jsonl"),
        composed: golden("composed.jsonl"),
    }
}

impl Files {
    fn judged(&self, targets: Option<&str>) -> Result<super::Judged, String> {
        let targets = targets.map(str::as_bytes);
        let (samples, composed) = (self.samples.as_bytes(), self.composed.as_bytes());
        judged(self.workload.as_bytes(), samples, composed, targets)
    }

    fn refusal(&self) -> String {
        match self.judged(None) {
            Ok(judged) => panic!("the files are judged: {judged:?}"),
            Err(refused) => refused,
        }
    }
}

fn changed(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

const RECOVERED: &str = "\"target\": \"made-composed.first-recovered-hit\"";
const RESTART_REPLACES: &str = "\"replace\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":5}},\"evicted\":0,\"history\":9";

#[test]
fn the_golden_run_s_files_judge_to_the_lines_of_the_present_judge_for_its_samples() {
    let files = files();
    let judged = files.judged(None).unwrap();
    let plain = split(files.workload.as_bytes()).unwrap().plain;
    let workload = Workload::read(plain.as_bytes()).unwrap();
    let own = sha256::hex(files.workload.as_bytes());
    let samples = changed(&files.samples, &own, workload.sha256());
    let samples = Samples::read(samples.as_bytes()).unwrap();
    let present = judge::judge(&workload, &samples).unwrap();
    assert_eq!(judged.lines, present.text());
    assert_eq!(judged.notes, present.notes());
    assert!(judged.lines.lines().count() >= 4, "{}", judged.lines);
    assert!(judged.lines.contains(RECOVERED));
    let unsplit = Workload::read(files.workload.as_bytes()).unwrap_err();
    assert_eq!(unsplit.to_string(), "composition: the key is unknown");
}

#[test]
fn an_acknowledged_replace_inside_the_restart_s_span_leaves_the_recovered_hit_out_with_a_note() {
    let mut files = files();
    let row = "[7871750,7875250,7877500,\"replace\",0,4096,\"refused\"]";
    let acked = RESTART_REPLACES.replace("\"acked\":0", "\"acked\":1");
    let acked = acked.replace("\"refused\":5", "\"refused\":4");
    files.composed = changed(&files.composed, RESTART_REPLACES, &acked);
    let inside = changed(&files.composed, row, &row.replace("refused", "acked"));
    let whole = files.judged(None).unwrap().lines;
    let left = Files {
        composed: inside,
        ..files
    };
    let judged = left.judged(None).unwrap();
    assert_eq!(judged.lines.lines().count() + 1, whole.lines().count());
    assert!(whole.contains(RECOVERED) && !judged.lines.contains(RECOVERED));
    let kept: String = (whole.split_inclusive('\n'))
        .filter(|line| !line.contains(RECOVERED))
        .collect();
    assert_eq!(judged.lines, kept);
    let note = judged.notes.last().unwrap();
    assert_eq!(
        note,
        "\"made-composed.first-recovered-hit\": left out; the restart acknowledged 1 replaces inside its span, so a hit of it may read a replaced object"
    );
    let late = "[7871750,7875250,10871751,\"replace\",0,4096,\"acked\"]";
    let behind = Files {
        composed: changed(&left.composed, &row.replace("refused", "acked"), late),
        ..left
    };
    let judged = behind.judged(None).unwrap();
    assert!(
        judged.lines.contains(RECOVERED),
        "the span ends at 10871750"
    );
}

#[test]
fn files_of_another_digest_run_seed_or_member_and_a_run_short_of_five_phases_are_refused() {
    let whole = files();
    let own = sha256::hex(whole.workload.as_bytes());
    let other = "0".repeat(64);
    let composed = |composed: String| Files {
        composed,
        ..files()
    };
    let samples = |samples: String| Files { samples, ..files() };
    assert_eq!(
        composed(changed(&whole.composed, &own, &other)).refusal(),
        "the composed file names another workload file's digest"
    );
    assert_eq!(
        samples(changed(&whole.samples, &own, &other)).refusal(),
        "the samples file names another workload file's digest"
    );
    let renamed = changed(
        &whole.samples,
        "\"run\":\"made-run-1\"",
        "\"run\":\"made-run-2\"",
    );
    assert_eq!(
        samples(renamed).refusal(),
        "the samples file and the composed file name two runs, kinds or seeds"
    );
    let seeded = changed(&whole.composed, "\"seed\":34", "\"seed\":35");
    assert_eq!(
        composed(seeded).refusal(),
        "the composed file names another kind, or a seed that is none of the workload's"
    );
    let retired = changed(
        &whole.composed,
        "\"retired_units\":150",
        "\"retired_units\":151",
    );
    assert_eq!(
        composed(retired).refusal(),
        "the composed file states another retired_units or attach_budget_bytes than the workload's"
    );
    let cut = whole.composed.lines().count() - 1;
    let short: String = (whole.composed.split_inclusive('\n').take(cut)).collect();
    assert_eq!(
        composed(short).refusal(),
        "the composed file holds fewer than five closed phases"
    );
    let open = changed(
        &whole.composed,
        "\"elapsed_us\":2838500",
        "\"elapsed_us\":null",
    );
    assert_eq!(
        composed(open).refusal(),
        "the composed file holds fewer than five closed phases"
    );
    let counted = changed(&whole.composed, "\"hit\":211", "\"hit\":210");
    assert_eq!(
        composed(counted).refusal(),
        "the composed file counts the rows of phase saturation otherwise than the files hold them"
    );
    let rows = changed(
        &whole.composed,
        RESTART_REPLACES,
        &RESTART_REPLACES.replace("\"refused\":5", "\"refused\":6"),
    );
    assert_eq!(
        composed(rows).refusal(),
        "the composed file counts the rows of phase restart otherwise than the files hold them"
    );
    let unread = changed(&whole.composed, "\"rows\":8", "\"rows\":7");
    assert_eq!(composed(unread).refusal(), "the composed file: line 20");
    let plain = Files {
        workload: split(whole.workload.as_bytes()).unwrap().plain,
        ..files()
    };
    assert_eq!(
        plain.refusal(),
        "the workload: composition: the key is missing"
    );
}

#[test]
fn a_targets_file_keeps_the_lines_it_names_and_notes_the_others() {
    let files = files();
    let targets = "{\"kind\": \"made-composed\", \"targets\": [{\"id\": \"made-composed.fill-throughput\", \"description\": \"d\", \"unit\": \"bytes/s\", \"direction\": \"higher\", \"value\": 1, \"noise_floor\": 0, \"rule\": \"median\", \"runs\": 5, \"phase\": \"load\"}]}";
    let judged = files.judged(Some(targets));
    let judged = judged.unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(judged.lines.lines().count(), 1);
    assert!(judged.lines.contains("made-composed.fill-throughput"));
    let left = |note: &&String| note.contains("left out; the targets file holds no such target");
    assert_eq!(judged.notes.iter().filter(left).count(), 9);
    let other = targets.replace("\"kind\": \"made-composed\"", "\"kind\": \"ebs\"");
    let refused = files.judged(Some(&other)).unwrap_err();
    assert!(refused.starts_with("the targets file: "), "{refused}");
}

#[test]
fn the_words_take_their_flags_and_refuse_a_missing_or_unknown_one() {
    let words = |words: &[&str]| -> Vec<OsString> { words.iter().map(OsString::from).collect() };
    let tape = arguments(&words(&["tape", "--workload", "w.json", "--seed", "7"]));
    assert_eq!(
        tape,
        Ok(Word::Tape {
            workload: "w.json".into(),
            seed: Some(7)
        })
    );
    let judge = [
        "judge",
        "--workload",
        "w",
        "--samples",
        "s",
        "--composed",
        "c",
    ];
    let judge = arguments(&words(&judge));
    assert_eq!(
        judge,
        Ok(Word::Judge {
            workload: "w".into(),
            samples: "s".into(),
            composed: "c".into(),
            targets: None
        })
    );
    let refused = |given: &[&str]| arguments(&words(given)).unwrap_err();
    assert_eq!(refused(&[]), "the word is missing");
    assert_eq!(refused(&["samples"]), "unknown word \"samples\"");
    assert_eq!(refused(&["tape", "--workload", "w"]), "--seed is missing");
    assert_eq!(refused(&["tape", "--seed", "1"]), "--workload is missing");
    assert_eq!(
        refused(&["tape", "--workload", "w", "--seed", "x"]),
        "the seed \"x\" is no integer"
    );
    assert_eq!(
        refused(&["judge", "--workload", "w", "--samples", "s"]),
        "--composed is missing"
    );
    assert_eq!(refused(&["judge", "--gets"]), "unknown argument \"--gets\"");
}
