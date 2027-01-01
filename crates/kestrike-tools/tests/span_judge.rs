#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
//! The built tool `span-judge` over the golden files of the measure suite, `measure/`: the
//! workload file and the samples file of a run that made all five phases. The case cuts that
//! samples file into the files of a run that writes a file a span, and holds the tool to the
//! lines that `measure-judge samples` prints for the same rows of the whole file, each file that
//! departs from its roles to exit 1 with no line, and each usage fault to exit 2 with its cause
//! and the usage line.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::paths::tests::Scratch;
use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const GOLDEN: &str = include_str!("measure/samples.jsonl");
const USAGE: &str = "usage: span-judge --workload FILE --samples FILE --roles ROLES --shift N\n";

/// A run's exit status, its standard output and its standard error.
type Ran = (Option<i32>, String, String);

fn package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The run of `tool` of the built binary with `args`, with `out` as its standard output where one
/// is given.
fn ran(tool: &str, args: &[&str], out: Option<fs::File>) -> Ran {
    let mut command = Command::new(BINARY);
    command.arg(package().join("../..")).arg(tool).args(args);
    let ran = match out {
        None => bounded(command, Duration::from_secs(120)),
        Some(out) => command
            .stdin(Stdio::null())
            .stdout(out)
            .output()
            .expect("the tool starts"),
    };
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    (ran.status.code(), text(ran.stdout), text(ran.stderr))
}

/// The golden samples file with the rows of the phases `emptied` taken out, each by its word, and
/// with `shift` added to each key at or above the population, which is 8: one file of a run that
/// writes a file a span.
fn golden_of_roles(emptied: &[&str], shift: u64) -> String {
    let mut inside = false;
    let mut kept = String::new();
    for line in GOLDEN.lines() {
        if !line.starts_with('[') {
            let opens = |phase: &&str| line.starts_with(&format!("{{\"phase\":\"{phase}\",\"b"));
            inside = emptied.iter().any(opens);
            kept.push_str(&format!("{line}\n"));
            continue;
        }
        if inside {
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

fn written(scratch: &Path, name: &str, text: &str) -> String {
    let path = scratch.join(name);
    fs::write(&path, text).expect("the scratch file is written");
    path.to_str().expect("UTF-8").to_owned()
}

/// The tool takes one file of a run that writes a file a span, and prints the lines of the named
/// phases alone. The golden file with its saturation, restart and refill emptied is judged as
/// `load,steady` with no shift and gives the fill-throughput line that `measure-judge samples`
/// prints for the whole golden file, and no other; with its load emptied as well and its two miss
/// keys raised by two it is judged as `steady` under a shift of 2 and gives no line, since four
/// hits give no percentile and the load that the tool makes gives no rate. `measure-judge
/// samples` refuses both files with exit 1. The tool exits 1 with no line for the second file
/// under a lower and a higher shift and the largest one, for the first file under a shift, for a
/// file read with a role that it does not hold, for the whole golden file, whose saturation holds
/// rows, for a file whose first fill states the other class's size, and for a file that lacks a
/// phase. A usage fault exits 2: a flag that is missing, a flag of `measure-judge`, a value of
/// `--roles` that is no list of its two words in their order, a shift that is no whole number in
/// digits alone, and a shift above 0 with no role `steady`. Lines that standard output refuses
/// give exit 3. A tool that read the words and held the file to no tape would exit 0 for each
/// refused file, and one that printed every line of the judge would print first-recovered-hit
/// for the first file.
#[test]
fn the_tool_takes_one_file_of_a_span_and_refuses_each_that_departs_from_its_roles() {
    let scratch = Scratch::within(scratch_root(), "span-judge");
    let golden = |name: &str| {
        let path = package().join("tests/measure").join(name);
        path.to_str().expect("UTF-8").to_owned()
    };
    let (workload, whole) = (golden("workload.json"), golden("samples.jsonl"));
    let last_three = ["saturation", "restart", "refill"];
    let first_text = golden_of_roles(&last_three, 0);
    let first = written(&scratch.0, "first", &first_text);
    let all_but_steady = ["load", "saturation", "restart", "refill"];
    let second = written(&scratch.0, "second", &golden_of_roles(&all_but_steady, 2));
    let judge = |samples: &str| {
        let args = ["samples", "--workload", &workload, "--samples", samples];
        ran("measure-judge", &args, None)
    };
    let over = |samples: &str, extra: &[&str]| {
        let mut args = vec!["--workload", workload.as_str(), "--samples", samples];
        args.extend(extra);
        ran("span-judge", &args, None)
    };

    let (code, judged, said) = judge(&whole);
    assert_eq!(code, Some(0), "premise: the whole file is judged: {said}");
    let rate = judged.lines().find(|line| line.contains("fill-throughput"));
    let rate = format!("{}\n", rate.expect("premise: the judge prints the rate"));
    assert!(judged.contains("first-recovered-hit"), "premise: {judged}");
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
    let counted = "span-judge: phase steady: 1 refused and 0 error rows";
    assert!(said.contains(counted), "{said}");
    let (code, printed, said) = over(&second, &["--roles", "steady", "--shift", "2"]);
    assert_eq!((code, printed), (Some(0), String::new()), "{said}");
    for file in [&first, &second] {
        let (code, printed, _) = judge(file);
        assert_eq!(
            (code, printed),
            (Some(1), String::new()),
            "the whole run's judge"
        );
    }

    let resized = first_text.replacen(",1048576,", ",4096,", 1);
    let resized = written(&scratch.0, "resized", &resized);
    let cut = first_text.lines().count() - 2;
    let four: String = (first_text.lines().take(cut))
        .map(|line| format!("{line}\n"))
        .collect();
    let four = written(&scratch.0, "four", &four);
    let unshifted = "states a key at or above population_objects and less than the shift above it";
    let refused: [(&str, [&str; 2], String); 10] = [
        (
            &resized,
            ["load,steady", "0"],
            "line 3: states another body size than the class of its tape's key holds".to_owned(),
        ),
        (
            &second,
            ["steady", "18446744073709551615"],
            format!("line 6: {unshifted}"),
        ),
        (&second, ["steady", "3"], format!("line 6: {unshifted}")),
        (
            &second,
            ["steady", "0"],
            "line 6: is no row that its phase takes of the tape".to_owned(),
        ),
        (
            &second,
            ["steady", "1"],
            "line 6: is no row that its phase takes of the tape".to_owned(),
        ),
        (
            &second,
            ["load,steady", "2"],
            "phase load: row 0 of the tape's load section, of key 0, is missing".to_owned(),
        ),
        (
            &first,
            ["load,steady", "2"],
            format!("line 14: {unshifted}"),
        ),
        (
            &first,
            ["steady", "0"],
            "line 3: is a row of a phase that the file's roles do not name".to_owned(),
        ),
        (
            &whole,
            ["load,steady", "0"],
            "line 23: is a row of a phase that the file's roles do not name".to_owned(),
        ),
        (
            &four,
            ["load,steady", "0"],
            "the samples file lacks the phase refill".to_owned(),
        ),
    ];
    for (samples, [roles, shift], reason) in refused {
        let extra = ["--roles", roles, "--shift", shift];
        let (code, printed, said) = over(samples, &extra);
        assert_eq!(
            (code, printed),
            (Some(1), String::new()),
            "{extra:?}: {said}"
        );
        assert!(said.contains(&reason), "{extra:?}: {said}");
        assert!(
            said.starts_with(&format!("span-judge: {samples:?}: ")),
            "{said}"
        );
    }

    let roles_of_both = ["--roles", "load,steady"];
    let faults: [(&[&str], &str); 10] = [
        (&["--shift", "0"], "--roles is missing"),
        (&roles_of_both, "--shift is missing"),
        (
            &[
                "--roles",
                "load,steady",
                "--shift",
                "0",
                "--targets",
                &whole,
            ],
            "unknown argument \"--targets\"",
        ),
        (
            &["--roles", "load,steady", "--shift", "0", "--gets"],
            "unknown argument \"--gets\"",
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
            "--shift takes a whole number up to 18446744073709551615 in digits alone, and reads \"02\"",
        ),
        (
            &["--roles", "steady", "--shift", "+2"],
            "--shift takes a whole number up to 18446744073709551615 in digits alone, and reads \"+2\"",
        ),
        (
            &["--roles", "steady", "--shift", "18446744073709551616"],
            "--shift takes a whole number up to 18446744073709551615 in digits alone, and reads \"18446744073709551616\"",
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
        assert_eq!(said, format!("span-judge: {reason}\n{USAGE}"), "{extra:?}");
    }
    let unnamed = [
        "--samples",
        first.as_str(),
        "--roles",
        "load",
        "--shift",
        "0",
    ];
    let (code, printed, said) = ran("span-judge", &unnamed, None);
    assert_eq!((code, printed), (Some(2), String::new()), "{said}");
    // The words open with no flag that a usage line opens with, so the fault prints both lines.
    let both_lines = format!("{USAGE}       span-judge --help\n");
    assert_eq!(
        said,
        format!("span-judge: --workload is missing\n{both_lines}")
    );

    let (code, manual, said) = ran("span-judge", &["--help"], None);
    assert_eq!((code, said.as_str()), (Some(0), ""), "the usage text");
    assert!(manual.starts_with(USAGE), "{manual}");
    let full = fs::OpenOptions::new().write(true).open("/dev/full");
    let full = full.expect("the device that refuses each write opens");
    let both = [
        "--workload",
        workload.as_str(),
        "--samples",
        first.as_str(),
        "--roles",
        "load,steady",
        "--shift",
        "0",
    ];
    let (code, _, said) = ran("span-judge", &both, Some(full));
    assert_eq!(code, Some(3), "{said}");
    assert!(
        said.contains("span-judge: the lines are not written whole: "),
        "{said}"
    );
}
