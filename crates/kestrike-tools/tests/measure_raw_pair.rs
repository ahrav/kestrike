#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

//! The built tool `measure-raw-pair`: each exit status of a run with what the run writes.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use kestrike_tools::tools::measure_raw_pair::USAGE;

use crate::pre_push_checks::push::top;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The made workload of the measure cases.
fn workload() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/measure/workload.json")
}

fn tool(words: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(top()).arg("measure-raw-pair").args(words);
    command
}

/// The exit status, standard output and standard error of the tool started with `words`.
fn ran(words: &[&str]) -> (Option<i32>, String, String) {
    let output = tool(words).output().expect("the binary starts");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

/// `plan` exits 0 with the workload's eight figures on standard output and nothing on standard error.
#[test]
fn plan_prints_the_workload_s_eight_figures_and_exits_0() {
    let path = workload();
    let (status, out, err) = ran(&["plan", "--workload", path.to_str().unwrap()]);
    let plan = "object_bytes 4096 1048576
metadata_bytes 64 256
population_objects 8
volume_gib 1
concurrency 2
steady_s 2
saturation_s 1
raw_flush false
";
    assert_eq!((status, out.as_str(), err.as_str()), (Some(0), plan, ""));
}

/// The usage lines of the tool, which its text holds above a blank line.
const USAGE_LINES: &str = "\
usage: measure-raw-pair plan --workload FILE
       measure-raw-pair lines --workload FILE --volume FILE --wire FILE [--record FILE]
       measure-raw-pair -h | --help
";

/// A command line of another form exits 2 with standard output empty. Standard error holds the usage lines and
/// then the fault as its last line, and none of the text's rules.
#[test]
fn a_command_line_of_another_form_exits_2_with_the_usage() {
    let path = workload();
    let path = path.to_str().unwrap();
    for words in [
        &[][..],
        &["plan"],
        &["tape", "--workload", path],
        &["lines", "--workload", path],
        &["lines", "--workload", path, "--volume", path],
        &["lines", "--volume", path, "--wire", path],
        &["plan", "--workload", path, "--seed", "6"],
        &["plan", "--workload", path, "--workload", path],
    ] {
        let (status, out, err) = ran(words);
        assert_eq!((status, out.as_str()), (Some(2), ""), "{words:?}");
        let fault = err.strip_prefix(USAGE_LINES);
        let fault = fault.unwrap_or_else(|| panic!("{words:?}: {err}"));
        assert!(
            fault.starts_with("measure-raw-pair: ") && fault.ends_with('\n'),
            "{words:?}: {err}"
        );
        assert_eq!(fault.lines().count(), 1, "{words:?}: {err}");
    }
}

/// `-h` and `--help`, each as the one word, exit 0 with the whole usage text on standard output and nothing on
/// standard error.
#[test]
fn help_as_the_one_word_exits_0_with_the_text_on_standard_output() {
    for word in ["-h", "--help"] {
        let (status, out, err) = ran(&[word]);
        assert_eq!((status, err.as_str()), (Some(0), ""), "{word}");
        assert_eq!(out, format!("{USAGE}\n"), "{word}");
        assert!(
            out.starts_with(&format!("{USAGE_LINES}\nplan prints")),
            "{word}"
        );
    }
}

/// A workload file that is absent or reads as no workload exits 1 with one sentence that names its path and
/// standard output empty.
#[test]
fn a_workload_file_unread_or_refused_exits_1_with_no_output() {
    let absent = top().join("crates/kestrike-tools/tests/measure/absent.json");
    let refused = top().join("crates/kestrike-tools/tests/measure/samples.jsonl");
    for path in [absent, refused] {
        let (status, out, err) = ran(&["plan", "--workload", path.to_str().unwrap()]);
        assert_eq!((status, out.as_str()), (Some(1), ""), "{path:?}");
        let named = format!("measure-raw-pair: {path:?}: ");
        assert!(err.starts_with(&named) && err.lines().count() == 1, "{err}");
    }
}

/// `lines` with a samples file that is absent, or that is no raw samples file of the workload, exits 1 with one
/// sentence that names the file, standard output empty and no record created: the scratch directory holds no
/// entry behind the two runs, and is removed as an empty directory.
#[test]
fn a_samples_file_unread_or_refused_exits_1_with_no_output_and_no_record() {
    let path = workload();
    let path = path.to_str().unwrap();
    let scratch = crate::pre_push_checks::push::fresh(
        crate::scratch_support::scratch_root(),
        "measure-raw-pair-",
    );
    let record = scratch.join("record.json");
    let absent = scratch.join("absent.samples");
    for samples in [absent.to_str().unwrap(), path] {
        let words = [
            "lines",
            "--workload",
            path,
            "--volume",
            samples,
            "--wire",
            samples,
            "--record",
            record.to_str().unwrap(),
        ];
        let (status, out, err) = ran(&words);
        assert_eq!((status, out.as_str()), (Some(1), ""), "{samples}");
        let named = format!("measure-raw-pair: {samples:?}: ");
        assert!(err.starts_with(&named) && err.lines().count() == 1, "{err}");
        assert!(!record.exists(), "no record for a refused input");
    }
    fs::remove_dir(&scratch).expect("the scratch directory holds no entry and is removed");
}

/// A standard output that takes no write exits 3 with a sentence, and the file it was opened on keeps its
/// bytes.
#[test]
fn a_standard_output_open_for_reading_alone_exits_3() {
    let path = workload();
    let before = fs::read(&path).expect("the workload file reads");
    let unwritable = fs::File::open(&path).expect("the workload file opens");
    let mut command = tool(&["plan", "--workload", path.to_str().unwrap()]);
    command.stdout(Stdio::from(unwritable));
    let output = command.output().expect("the binary starts");
    assert_eq!(output.status.code(), Some(3));
    let err = String::from_utf8(output.stderr).expect("the tool writes UTF-8");
    assert!(err.contains("the output is not written whole"), "{err}");
    assert_eq!(fs::read(&path).expect("the workload file reads"), before);
}
