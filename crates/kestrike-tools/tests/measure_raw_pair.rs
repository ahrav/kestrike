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

/// A reference in the file's form: a commit of 40 digits, one space, a patch set's digest of 64 and a
/// line feed. No case here reads a samples file as far as its comparison with the reference.
const REFERENCE: &str = "0123456789abcdef0123456789abcdef01234567 \
                         0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n";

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

/// The four values an order passes `lines` for the kind's value rules.
const GIVEN: [&str; 8] = [
    "--sustained-bits-per-s",
    "3750000000",
    "--peak-bits-per-s",
    "15000000000",
    "--share",
    "1/20",
    "--rule",
    "regime-by-counter-and-tenths",
];

/// A command line of another form exits 2 with the usage on standard error and standard output empty: among
/// them a call of `lines` that names its three files and the four values and lacks the reference, and one
/// that names the three files and the reference and lacks the four values.
#[test]
fn a_command_line_of_another_form_exits_2_with_the_usage() {
    let path = workload();
    let path = path.to_str().unwrap();
    let files = [
        "lines",
        "--workload",
        path,
        "--volume",
        path,
        "--wire",
        path,
    ];
    let unreferenced = [&files[..], &GIVEN].concat();
    for words in [
        &[][..],
        &["plan"],
        &["tape", "--workload", path],
        &["lines", "--workload", path],
        &["lines", "--workload", path, "--volume", path],
        &["lines", "--volume", path, "--wire", path],
        &unreferenced,
        &[
            "lines",
            "--workload",
            path,
            "--volume",
            path,
            "--wire",
            path,
            "--reference",
            path,
        ],
        &["plan", "--workload", path, "--seed", "6"],
        &["plan", "--workload", path, "--workload", path],
    ] {
        let (status, out, err) = ran(words);
        assert_eq!((status, out.as_str()), (Some(2), ""), "{words:?}");
        assert!(
            err.starts_with("measure-raw-pair: ") && err.ends_with(&format!("{USAGE}\n")),
            "{words:?}: {err}"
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
/// sentence that names the file, standard output empty and no record created, under a reference in the file's
/// form: the scratch directory holds the case's reference alone behind the two runs, and is removed as an
/// empty directory once the case has removed that file.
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
    let reference = scratch.join("reference");
    fs::write(&reference, REFERENCE).expect("the reference is written");
    for samples in [absent.to_str().unwrap(), path] {
        let files = [
            "lines",
            "--workload",
            path,
            "--volume",
            samples,
            "--wire",
            samples,
            "--reference",
            reference.to_str().unwrap(),
            "--record",
            record.to_str().unwrap(),
        ];
        let words = [&files[..], &GIVEN].concat();
        let (status, out, err) = ran(&words);
        assert_eq!((status, out.as_str()), (Some(1), ""), "{samples}");
        let named = format!("measure-raw-pair: {samples:?}: ");
        assert!(err.starts_with(&named) && err.lines().count() == 1, "{err}");
        assert!(!record.exists(), "no record for a refused input");
    }
    fs::remove_file(&reference).expect("the reference is removed");
    fs::remove_dir(&scratch).expect("the scratch directory holds no entry and is removed");
}

/// `lines` with a reference that is absent, or that is of another form than the file's, exits 1 with one
/// sentence that names the reference's path, standard output empty and no record created. The reference is
/// read ahead of the samples files, which here are no samples files: the sentence names neither. The scratch
/// directory holds the reference of another form alone behind the two runs.
#[test]
fn a_reference_unread_or_of_another_form_exits_1_with_no_output_and_no_record() {
    let path = workload();
    let path = path.to_str().unwrap();
    let scratch = crate::pre_push_checks::push::fresh(
        crate::scratch_support::scratch_root(),
        "measure-raw-pair-",
    );
    let record = scratch.join("record.json");
    let absent = scratch.join("absent.reference");
    // The form's line without its line feed.
    let other = scratch.join("reference");
    fs::write(&other, REFERENCE.trim_end()).expect("the reference is written");
    for reference in [&absent, &other] {
        let reference = reference.to_str().unwrap();
        let files = [
            "lines",
            "--workload",
            path,
            "--volume",
            path,
            "--wire",
            path,
            "--reference",
            reference,
            "--record",
            record.to_str().unwrap(),
        ];
        let words = [&files[..], &GIVEN].concat();
        let (status, out, err) = ran(&words);
        assert_eq!((status, out.as_str()), (Some(1), ""), "{reference}");
        let named = format!("measure-raw-pair: {reference:?}: ");
        assert!(err.starts_with(&named) && err.lines().count() == 1, "{err}");
        assert!(!record.exists(), "no record for a refused reference");
    }
    fs::remove_file(&other).expect("the reference is removed");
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
