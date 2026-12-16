//! The command's cases: the word's arguments, what a run writes for the fixture workload, and each exit status
//! with its sentence.

use std::ffi::OsString;
use std::path::PathBuf;

use super::{Word, admitted, arguments, decided};
use crate::tools::measure_raw_pair::plan;
use crate::tools::measure_raw_pair::raw::tests::{WORKLOAD, paced};

fn words(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// The word takes its flag once, and a missing word or flag, another word and another flag are usage faults, as
/// is another target, ahead of the arguments.
#[test]
fn the_word_takes_its_flag_and_another_form_is_a_usage_fault() {
    let plan = arguments(&words(&["plan", "--workload", "w.json"]));
    assert_eq!(plan, Ok((Word::Plan, PathBuf::from("w.json"))));
    let faults: [(&[&str], &str); 4] = [
        (&[], "the word is missing"),
        (&["tape", "--workload", "w"], "unknown word \"tape\""),
        (&["plan"], "--workload is missing"),
        (
            &["plan", "--workload", "w", "--seed", "3"],
            "unknown argument \"--seed\"",
        ),
    ];
    for (args, reason) in faults {
        let fault = arguments(&words(args)).expect_err("a usage fault");
        assert!(fault.contains(reason), "{args:?}: {fault}");
        let status = decided("linux", "aarch64", &words(args)).unwrap_err().0;
        assert_eq!(status, 2, "{args:?}");
    }
    let other = decided("macos", "aarch64", &words(&["plan", "--workload", "w"]));
    let alone = "the tool runs on 64-bit Linux for x86-64 and aarch64 alone";
    assert_eq!(other.unwrap_err(), (2, alone.to_owned()));
}

/// `plan` writes the plan of a workload file, and a workload file that is missing or reads as no workload ends
/// the run at status 1 with a sentence that names its path and says why. The case writes no file: it reads the
/// made workload and the made samples file of the measure cases, which the checkout tracks, and a path that
/// holds no entry. The case reads files, which the tool reads on its supported targets alone.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_run_writes_the_plan_and_an_unread_or_refused_workload_exits_1() {
    let plan = |name: &str| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/measure");
        let path = path.join(name);
        let mut args = words(&["plan", "--workload"]);
        args.push(path.clone().into());
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        (path, decided(os, arch, &args))
    };
    let (_, written) = plan("workload.json");
    let made = "object_bytes 4096 1048576
metadata_bytes 64 256
population_objects 8
volume_gib 1
concurrency 2
steady_s 2
saturation_s 1
raw_flush false
";
    assert_eq!(written.as_deref(), Ok(made));
    for (name, reason) in [
        ("absent.json", "No such file or directory (os error 2)"),
        ("samples.jsonl", "byte 138: bytes behind the value"),
    ] {
        let (path, refused) = plan(name);
        assert_eq!(refused, Err((1, format!("{path:?}: {reason}"))), "{name}");
    }
}

/// A workload is admitted where the workload reader takes its bytes and its open part holds no more rows than a
/// part of a raw samples file may: the fixture workload is admitted and planned, one of exactly 33,554,432 open
/// rows is admitted, and one of a row more is refused with the sentence the run prints behind the file's path.
/// Bytes that are no workload are refused with the workload reader's sentence, and a flag given twice is a usage
/// fault with its sentence.
#[test]
fn a_workload_is_admitted_up_to_the_rows_of_a_part() {
    let fixture = admitted(WORKLOAD.as_bytes()).expect("the fixture workload is admitted");
    let text = plan::text(&fixture);
    assert!(text.starts_with("object_bytes 8192 15743 241011 8076\n"));
    assert!(text.ends_with("saturation_s 1\nraw_flush false\n"));
    assert_eq!(text.lines().count(), 8);
    let most = admitted(paced(524_288, 64).as_bytes());
    let most = most.expect("an open part of 33,554,432 rows is admitted");
    assert_eq!((most.requests_per_second(), most.steady_s()), (524_288, 64));
    assert!(plan::text(&most).contains("\nsteady_s 64\n"));
    let over = admitted(paced(133_683, 251).as_bytes()).map(|_| ());
    let sentence = "the open part holds 33554433 rows, requests_per_second times steady_s, and a part of a raw \
                    samples file holds at most 33554432";
    assert_eq!(over, Err(sentence.to_owned()));
    let empty = admitted(b"{}").map(|_| ());
    assert_eq!(empty, Err("kind: the key is missing".to_owned()));
    let twice = words(&["plan", "--workload", "w", "--workload", "w"]);
    assert_eq!(arguments(&twice), Err("\"--workload\" repeats".to_owned()));
    assert_eq!(decided("linux", "aarch64", &twice).unwrap_err().0, 2);
}
