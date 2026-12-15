//! The command's cases: the two words' arguments, what a run writes for the fixture files, and each exit status
//! with its sentence.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::{USAGE, Word, arguments, decided, judged, recorded};
use crate::measure::bounds::COUNT_MAX;
use crate::paths::tests::Scratch;
use crate::tools::measure_raw_pair::derive::tests::printed;
use crate::tools::measure_raw_pair::raw::tests::{COMMIT, WORKLOAD, samples, workload};
use crate::tools::measure_raw_pair::raw::{LINE_MAX_BYTES, Which};

fn words(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// A scratch directory with the fixture workload and both fixture files of seed 3.
fn planted(label: &str) -> (Scratch, [PathBuf; 3]) {
    let scratch = Scratch::new(label);
    let paths =
        ["workload.json", "volume.samples", "wire.samples"].map(|name| scratch.0.join(name));
    fs::write(&paths[0], WORKLOAD).unwrap();
    fs::write(&paths[1], samples(Which::Volume, 3)).unwrap();
    fs::write(&paths[2], samples(Which::Wire, 3)).unwrap();
    (scratch, paths)
}

fn lines(paths: &[PathBuf; 3], record: Option<&Path>) -> Vec<OsString> {
    let mut args = words(&["lines", "--workload"]);
    args.push(paths[0].clone().into());
    args.push("--volume".into());
    args.push(paths[1].clone().into());
    args.push("--wire".into());
    args.push(paths[2].clone().into());
    if let Some(record) = record {
        args.push("--record".into());
        args.push(record.into());
    }
    args
}

/// Each word takes its flags once, in any order, and a missing word or flag, another word and another flag are
/// usage faults.
#[test]
fn each_word_takes_its_flags_and_another_form_is_a_usage_fault() {
    let plan = arguments(&words(&["plan", "--workload", "w.json"]));
    assert_eq!(plan, Ok((Word::Plan, PathBuf::from("w.json"))));
    let given = ["lines", "--wire", "b", "--volume", "a", "--workload", "w"];
    let word = Word::Lines {
        volume: PathBuf::from("a"),
        wire: PathBuf::from("b"),
        record: None,
    };
    assert_eq!(arguments(&words(&given)), Ok((word, PathBuf::from("w"))));
    let recorded = [&given[..], &["--record", "r.json"]].concat();
    let Ok((Word::Lines { record, .. }, _)) = arguments(&words(&recorded)) else {
        panic!("the record's flag is taken");
    };
    assert_eq!(record, Some(PathBuf::from("r.json")));
    let faults: [(&[&str], &str); 7] = [
        (&[], "the word is missing"),
        (&["tape", "--workload", "w"], "unknown word \"tape\""),
        (&["plan"], "--workload is missing"),
        (
            &["lines", "--workload", "w", "--wire", "b"],
            "--volume is missing",
        ),
        (
            &["lines", "--workload", "w", "--volume", "a"],
            "--wire is missing",
        ),
        (
            &["lines", "--volume", "a", "--wire", "b"],
            "--workload is missing",
        ),
        (&["plan", "--workload", "w", "--seed", "3"], ""),
    ];
    for (args, reason) in faults {
        let fault = arguments(&words(args)).expect_err("a usage fault");
        assert!(fault.contains(reason), "{args:?}: {fault}");
        assert_eq!(
            decided("linux", "aarch64", &words(args)).unwrap_err().0,
            2,
            "{args:?}"
        );
    }
    let bounds = format!("at most {LINE_MAX_BYTES} bytes and a part at\nmost {COUNT_MAX} rows");
    assert!(
        USAGE.contains(&bounds),
        "the usage states the reader's two bounds"
    );
    let other = decided("macos", "aarch64", &words(&["plan", "--workload", "w"]));
    assert_eq!(
        other.unwrap_err(),
        (
            2,
            "the tool runs on 64-bit Linux for x86-64 and aarch64 alone".to_owned()
        ),
        "ahead of the arguments"
    );
}

/// `plan` writes the workload's plan, and `lines` the seven lines of the fixture files with one note for each
/// file's rows that count for no measure, one for the volume's rows that count for no latency line and, with
/// `--record`, the record for the path it names.
#[test]
fn a_run_writes_the_plan_or_the_seven_lines_with_their_notes_and_the_record() {
    let (scratch, paths) = planted("raw-pair-written");
    let mut plan = words(&["plan", "--workload"]);
    plan.push(paths[0].clone().into());
    let (text, notes, record) = decided("linux", "x86_64", &plan).unwrap();
    assert!(
        text.starts_with("object_bytes 8192 15743 241011 8076\n")
            && text.ends_with("raw_flush false\n")
    );
    assert_eq!((text.lines().count(), notes.len(), record), (8, 0, None));
    let (text, notes, record) = decided("linux", "aarch64", &lines(&paths, None)).unwrap();
    assert_eq!(
        text,
        printed(),
        "the seven lines the derivation's case computes by hand"
    );
    assert_eq!((notes.len(), record), (3, None));
    assert!(notes[0].starts_with("volume: ") && notes[1].starts_with("wire: "));
    assert!(notes[2].ends_with("count for no latency line: read 0, write 0"));
    let output = judged(&workload(), &paths[1], &paths[2]).unwrap();
    assert_eq!((&output.lines, &output.notes), (&text, &notes));
    let path = scratch.0.join("record.json");
    let (_, _, record) = decided("linux", "aarch64", &lines(&paths, Some(&path))).unwrap();
    assert_eq!(record, Some((path.clone(), output.record.clone())));
    let headers = r#"{"kind":"io2","volume":{"header":{"raw":"volume","#;
    assert!(
        output.record.starts_with(headers),
        "the volume's file under the volume's name"
    );
    for (which, name) in [
        (Which::Volume, "volume-5.samples"),
        (Which::Wire, "wire-5.samples"),
    ] {
        fs::write(scratch.0.join(name), samples(which, 5)).unwrap();
    }
    let other = judged(
        &workload(),
        &scratch.0.join("volume-5.samples"),
        &scratch.0.join("wire-5.samples"),
    );
    assert_eq!(
        other.unwrap().lines.lines().count(),
        7,
        "the workload's second seed"
    );
    assert_eq!(recorded(&path, &output.record), Ok(()));
    assert_eq!(fs::read_to_string(&path).unwrap(), output.record);
    let (status, reason) = recorded(&path, "{}\n").unwrap_err();
    assert!(
        status == 1 && reason.contains("the record is not created"),
        "{reason}"
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        output.record,
        "the record keeps its bytes"
    );
}

/// An input that is unread or refused ends the run at status 1 with a sentence that names its path: a workload
/// file that is missing or reads as no workload, a samples file that is missing, that stands at the other
/// file's flag or that differs from the tape, and two files of two seeds.
#[test]
fn an_input_unread_or_refused_exits_1_with_a_sentence_that_names_its_path() {
    let (scratch, paths) = planted("raw-pair-refused");
    let refusal = |paths: &[PathBuf; 3]| {
        let (status, reason) = decided("linux", "aarch64", &lines(paths, None)).unwrap_err();
        assert_eq!(status, 1, "{reason}");
        reason
    };
    let with = |at: usize, name: &str, text: Option<&str>| {
        let mut changed = paths.clone();
        changed[at] = scratch.0.join(name);
        if let Some(text) = text {
            fs::write(&changed[at], text).unwrap();
        }
        changed
    };
    let named = |path: &Path, rest: &str| format!("{path:?}: {rest}");
    let missing = with(0, "no-workload.json", None);
    assert!(refusal(&missing).starts_with(&named(&missing[0], "")));
    let empty = with(0, "empty.json", Some("{}"));
    assert!(refusal(&empty).starts_with(&named(&empty[0], "")));
    let unread = with(2, "no-wire.samples", None);
    assert!(refusal(&unread).starts_with(&named(&unread[2], "")));
    let swapped = [paths[0].clone(), paths[2].clone(), paths[1].clone()];
    assert_eq!(
        refusal(&swapped),
        named(&swapped[1], "line 1: is no header of the volume's samples")
    );
    let moved = samples(Which::Wire, 3).replacen("[1000,1002,", "[1001,1002,", 1);
    let differs = with(2, "moved.samples", Some(&moved));
    assert_eq!(
        refusal(&differs),
        named(
            &differs[2],
            "line 3: is intended at 1001, and the tape gives 1000"
        )
    );
    let moved = samples(Which::Volume, 3).replacen("[1000,1002,", "[1001,1002,", 1);
    let differs = with(1, "moved-volume.samples", Some(&moved));
    assert_eq!(
        refusal(&differs),
        named(
            &differs[1],
            "line 3: is intended at 1001, and the tape gives 1000"
        ),
        "a volume file refused in its rows is named by its own path"
    );
    let other = with(2, "seed-5.samples", Some(&samples(Which::Wire, 5)));
    assert_eq!(
        refusal(&other),
        format!(
            "{:?} names the seed 3 and {:?} the seed 5",
            other[1], other[2]
        )
    );
    let built = samples(Which::Wire, 3).replacen(COMMIT, &COMMIT.replace('0', "f"), 1);
    let mixed = with(2, "other-commit.samples", Some(&built));
    assert_eq!(
        refusal(&mixed),
        format!(
            "{:?} names the commit {COMMIT} and {:?} the commit {}",
            mixed[1],
            mixed[2],
            COMMIT.replace('0', "f")
        )
    );
    let mut plan = words(&["plan", "--workload"]);
    plan.push(missing[0].clone().into());
    assert_eq!(decided("linux", "aarch64", &plan).unwrap_err().0, 1);
}

/// A workload whose open part holds a row more than a part of a raw samples file may ends the run at status 1
/// for both words, with a sentence that names the workload file, where one of exactly that count is planned.
/// `lines` ends there ahead of the tape and of the samples files: its two files are absent, and the sentence
/// names neither.
#[test]
fn a_workload_whose_open_part_passes_a_part_s_rows_exits_1_for_both_words() {
    let scratch = Scratch::new("raw-pair-rows");
    let paced = |name: &str, rate: u64, steady_s: u64| {
        let text = WORKLOAD
            .replace(
                "\"requests_per_second\":500",
                &format!("\"requests_per_second\":{rate}"),
            )
            .replace("\"steady_s\":6", &format!("\"steady_s\":{steady_s}"));
        let path = scratch.0.join(name);
        fs::write(&path, text).unwrap();
        path
    };
    let plan = |path: &Path| {
        let mut args = words(&["plan", "--workload"]);
        args.push(path.into());
        decided("linux", "x86_64", &args)
    };
    let (most, ..) =
        plan(&paced("most.json", 524_288, 64)).expect("an open part of 33,554,432 rows is planned");
    assert!(most.contains("\nsteady_s 64\n") && most.lines().count() == 8);
    let over = paced("over.json", 133_683, 251);
    let sentence = "the open part holds 33554433 rows, requests_per_second times steady_s, and a part of a raw \
                    samples file holds at most 33554432";
    let refused = Err((1, format!("{over:?}: {sentence}")));
    assert_eq!(plan(&over), refused);
    let absent = [
        over,
        scratch.0.join("no-volume.samples"),
        scratch.0.join("no-wire.samples"),
    ];
    assert_eq!(decided("linux", "aarch64", &lines(&absent, None)), refused);
}
