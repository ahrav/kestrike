//! The command's cases: the word's arguments, what a run writes for the fixture workload, and each exit status
//! with its sentence.

use std::ffi::OsString;
use std::path::PathBuf;

use super::{Word, arguments, decided};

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

/// `plan` writes the workload's plan, and a workload file that is missing or reads as no workload ends the run
/// at status 1 with a sentence that names its path. So does a workload whose open part holds a row more than a
/// part of a raw samples file may, where one of exactly that count is planned. The case reads files, which the
/// tool reads on its supported targets alone.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_run_writes_the_plan_and_an_unread_or_refused_workload_exits_1() {
    use std::fs;

    use crate::paths::tests::Scratch;
    use crate::tools::measure_raw_pair::raw::tests::WORKLOAD;

    let scratch = Scratch::new("raw-pair-plan");
    let plan = |name: &str, text: Option<&str>| {
        let path = scratch.0.join(name);
        if let Some(text) = text {
            fs::write(&path, text).unwrap();
        }
        let mut args = words(&["plan", "--workload"]);
        args.push(path.clone().into());
        (
            path,
            decided(std::env::consts::OS, std::env::consts::ARCH, &args),
        )
    };
    let (_, written) = plan("workload.json", Some(WORKLOAD));
    let text = written.unwrap();
    assert!(text.starts_with("object_bytes 8192 15743 241011 8076\n"));
    assert!(text.ends_with("saturation_s 1\nraw_flush false\n"));
    assert_eq!(text.lines().count(), 8);
    for (name, text) in [("absent.json", None), ("empty.json", Some("{}"))] {
        let (path, refused) = plan(name, text);
        let (status, reason) = refused.unwrap_err();
        assert_eq!(status, 1, "{reason}");
        assert!(reason.starts_with(&format!("{path:?}: ")), "{reason}");
    }
    let paced = |rate: u64, steady_s: u64| {
        WORKLOAD
            .replace(
                "\"requests_per_second\":500",
                &format!("\"requests_per_second\":{rate}"),
            )
            .replace("\"steady_s\":6", &format!("\"steady_s\":{steady_s}"))
    };
    let (_, most) = plan("most.json", Some(&paced(524_288, 64)));
    let most = most.expect("an open part of 33,554,432 rows is planned");
    assert!(most.contains("\nsteady_s 64\n") && most.lines().count() == 8);
    let (path, over) = plan("over.json", Some(&paced(133_683, 251)));
    let sentence = "the open part holds 33554433 rows, requests_per_second times steady_s, and a part of a raw \
                    samples file holds at most 33554432";
    assert_eq!(over, Err((1, format!("{path:?}: {sentence}"))));
}
