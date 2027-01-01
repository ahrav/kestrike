#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
//! The tools binary runs `measure-drive` in a child. The cases that run its two words to exit 0
//! and that fail a dry run's line stand with the pair program's, in `measure_pair.rs`, since
//! they hand the dry run's file on to it. The cases here hold the paths those leave out.
//!
//! A usage fault exits 2 with its reason and the usage text on standard error, an empty
//! standard output and no samples file. The tool's entry hands its words to the target gate
//! ahead of every read of them.
//!
//! A plan is printed through a duplicate of standard output and is printed whole or the run
//! exits 1: with standard output open for reading alone, where the file keeps its bytes, and
//! with standard output a pipe that no process reads.
//!
//! A dry run writes one line of the load's progress to standard error at each 65,536 fills of
//! the load that have ended, and no other line at exit 0. A dry run whose standard error is a
//! full pipe that nobody reads exits 0 inside its bound with the samples file of a run whose
//! reader drains.

use std::fs::{self, File};
use std::io::{self, PipeReader, Read};
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use rustix::fs::{fcntl_getfl, fcntl_setfl};

use crate::measure::unread_pipe;
use crate::paths::tests::Scratch;
use crate::pre_push_checks::file_size::soft_file_size_at_least;
use crate::pre_push_checks::push::filled;
use crate::restart::{bounded, bounded_started, nonblocking, waitable};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary.
const WITHIN: Duration = Duration::from_secs(120);

/// A workload file of the kind `io2-served`: one class of 64 bytes over 8 keys.
const WORKLOAD: &str = r#"{
 "kind": "io2-served",
 "inputs": [],
 "sizes": {"object_bytes": [64], "metadata_bytes": [48], "weights": [1],
  "large_object_bytes": 64, "volume_gib": 1, "population_objects": 8, "keys": "uniform"},
 "rates": {"concurrency": 2, "requests_per_second": 30, "miss_share": 0, "raw_flush": false},
 "durations": {"steady_s": 1, "saturation_s": 1, "restart_span_s": 1, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

/// The SHA-256 of the bytes of [`WORKLOAD`], as `sha256sum` of GNU coreutils prints it for a
/// file of those bytes.
const WORKLOAD_SHA256: &str = "2ae2aa6cf5d8dfb8d3b5b4fe70873bde2764c4063e7323a5c3a5de305aed6735";

/// The plan of [`WORKLOAD`] for the run `case-1`: the values of the workload file in the
/// plan's seven lines, with the file's digest last.
fn plan_text() -> String {
    format!(
        "run case-1\nobject_bytes 64\nmetadata_bytes 48\nconcurrency 2\nsteady_s 1\n\
         saturation_s 1\nworkload_sha256 {WORKLOAD_SHA256}\n"
    )
}

/// The command `kestrike-tools <checkout> measure-drive` with `words` behind it.
fn tool(words: &[&str]) -> Command {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = Command::new(BINARY);
    command.arg(top).arg("measure-drive").args(words);
    command
}

/// The path of the entry `name` of `scratch`, which is UTF-8.
fn at(scratch: &Path, name: &str) -> String {
    let path = scratch.join(name).into_os_string();
    path.into_string().expect("a UTF-8 path")
}

/// Writes `text` as the file `name` of `scratch` and returns its path. The case fails ahead of
/// the write where the test process's soft file size limit is below the text's length.
fn put(scratch: &Path, name: &str, text: &str) -> String {
    soft_file_size_at_least(u64::try_from(text.len()).expect("a length"));
    let path = at(scratch, name);
    fs::write(&path, text).expect("the file is written");
    path
}

/// Starts `command` with `stdout` as its standard output and `stderr` as its standard error,
/// and returns its output, with the bytes of each stream that is a pipe of this call;
/// [`bounded_started`] ends a run past [`WITHIN`].
fn ran_with(mut command: Command, stdout: Stdio, stderr: Stdio) -> Output {
    command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr);
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    bounded_started(command.spawn().expect("the run starts"), WITHIN)
}

/// [`ran_with`] with standard error on a pipe that the call reads.
fn ran_to(command: Command, stdout: Stdio) -> Output {
    ran_with(command, stdout, Stdio::piped())
}

/// The words of `plan` for the workload file at `workload` and the run `case-1`.
fn plan_words(workload: &str) -> [&str; 5] {
    ["plan", "--workload", workload, "--run", "case-1"]
}

/// A usage fault exits 2: standard error holds the tool's name with the fault's reason on its
/// first line and the usage text from the next line on, standard output holds no byte, and a
/// dry run creates no samples file. The faults are the missing word and an unknown one, each
/// flag of the two words left out, a flag given twice, a flag of the other word, a flag with
/// no value or with a value that begins with two hyphens, and a word that is no flag. The
/// paths the flags name are read by no run: the plan and the tape are no files.
#[test]
fn a_usage_fault_exits_2_with_its_reason_and_the_usage_no_output_and_no_samples_file() {
    let scratch = Scratch::within(scratch_root(), "measure-drive-usage");
    let workload = put(&scratch.0, "workload.json", WORKLOAD);
    let (plan, tape) = (at(&scratch.0, "plan.txt"), at(&scratch.0, "tape.jsonl"));
    let samples = at(&scratch.0, "samples.jsonl");
    let (w, p, t, s) = (
        workload.as_str(),
        plan.as_str(),
        tape.as_str(),
        samples.as_str(),
    );
    let faults: [(&[&str], &str); 16] = [
        (&[], "the word is missing"),
        (&["fio"], "unknown word \"fio\""),
        (&["--plan", p], "unknown word \"--plan\""),
        (&["plan"], "--workload is missing"),
        (&["plan", "--workload", w], "--run is missing"),
        (&["plan", "--run", "case-1"], "--workload is missing"),
        (
            &[
                "plan",
                "--workload",
                w,
                "--run",
                "case-1",
                "--run",
                "case-2",
            ],
            "\"--run\" repeats",
        ),
        (
            &["plan", "--workload", w, "--run", "case-1", "--tape", t],
            "unknown argument \"--tape\"",
        ),
        (
            &["plan", "--workload", w, "--run"],
            "\"--run\" takes a value",
        ),
        (
            &["plan", "--workload", w, "--run", "--x"],
            "\"--run\" takes a value",
        ),
        (
            &["plan", "extra", "--workload", w, "--run", "case-1"],
            "unknown argument \"extra\"",
        ),
        (&["dry"], "--plan is missing"),
        (&["dry", "--plan", p], "--tape is missing"),
        (&["dry", "--plan", p, "--tape", t], "--samples is missing"),
        (
            &["dry", "--samples", s, "--tape", t, "--run", p],
            "unknown argument \"--run\"",
        ),
        (
            &["dry", "--samples", s, "--plan", p, "--samples", s],
            "\"--samples\" repeats",
        ),
    ];
    let usage = "usage: measure-drive plan --workload FILE --run RUN\n       \
                 measure-drive dry --plan FILE --tape FILE --samples FILE\n";
    for (words, reason) in faults {
        let output = bounded(tool(words), WITHIN);
        let notes = String::from_utf8(output.stderr).expect("standard error is UTF-8");
        assert_eq!(output.status.code(), Some(2), "{words:?}: {notes}");
        assert_eq!(output.stdout, b"", "{words:?} prints nothing");
        let opening = format!("measure-drive: {reason}\n{usage}");
        assert!(notes.starts_with(&opening), "{words:?}: {notes}");
        assert!(!Path::new(s).exists(), "{words:?} creates no samples file");
    }
}

/// Whether the tool's entry in `text`, the text of its command file, hands its words to the
/// target gate first and reads them nowhere else: `told` opens with the gate's call on this
/// build's own target, with the reader of the words as the gate's to call; `run` names the
/// words in its call of `told` alone; and no other line calls the reader.
fn gated(text: &str) -> bool {
    let body = |opening: &str| {
        let (_, behind) = text.split_once(opening)?;
        behind.split_once("\n}\n").map(|(body, _)| body)
    };
    let once = |text: &str, word: &str| text.matches(word).count() == 1;
    let run = body("pub fn run(_top: &Path, args: &[OsString]) -> u8 {\n");
    let told = body(") -> Result<(), (u8, String)> {\n");
    let first = "    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);\n    \
                 let word = input::admit(os, arch, args, arguments);\n";
    run.is_some_and(|run| once(run, "args") && run.contains("match told(args, "))
        && told.is_some_and(|told| told.starts_with(first) && once(told, "args"))
        && once(text, "arguments(")
}

/// The tool refuses a target other than 64-bit Linux on x86-64 and aarch64 ahead of its
/// arguments: its entry hands the words to the gate of the measure module, which calls the
/// reader of the words on 64-bit Linux on x86-64 or aarch64 alone, and reads them at no other
/// line. The gate's own answers for each target stand in the tape tool's cases. Each planted
/// text reads the words ahead of the gate, behind it or in its place, or hands the gate a fixed
/// target in the place of the build's own, and is refused. On this target the gate admits the
/// words: a run with none names the missing word.
#[test]
fn the_entry_hands_its_words_to_the_target_gate_ahead_of_every_read_of_them() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools/measure_drive/command.rs");
    let text = fs::read_to_string(path).expect("the tool's command file reads");
    assert!(
        gated(&text),
        "the entry reads its words through the gate alone"
    );
    let gate = "let word = input::admit(os, arch, args, arguments);";
    let target = "(std::env::consts::OS, std::env::consts::ARCH)";
    let call = "match told(args, out, File::sync_data, close) {";
    let read = "let read = arguments(args);";
    for (from, to) in [
        (gate, "let word = arguments(args);".to_owned()),
        (gate, format!("{read}\n    {gate}")),
        (gate, format!("{gate}\n    {read}")),
        (target, "(\"linux\", \"x86_64\")".to_owned()),
        (call, format!("{read}\n    {call}")),
    ] {
        assert_eq!(text.matches(from).count(), 1, "{from} stands once");
        assert!(!gated(&text.replacen(from, &to, 1)), "{to}");
    }
    let output = bounded(tool(&[]), WITHIN);
    let notes = String::from_utf8_lossy(&output.stderr);
    let admitted = notes.starts_with("measure-drive: the word is missing\n");
    assert!(admitted && output.status.code() == Some(2), "{notes}");
}

/// A plan is printed whole or the run exits 1. The tool writes the plan through a duplicate of
/// standard output, so a write that the descriptor refuses is the run's error: with standard
/// output a file opened for reading alone the run exits 1 and names the plan and the refusal,
/// and the file keeps its bytes. The same words to a pipe exit 0 with the plan's seven lines,
/// the values of the workload file with the SHA-256 of its bytes last.
#[test]
fn a_plan_whose_standard_output_is_open_for_reading_alone_exits_1_and_the_file_keeps_its_bytes() {
    let scratch = Scratch::within(scratch_root(), "measure-drive-unwritable");
    let workload = put(&scratch.0, "workload.json", WORKLOAD);
    let piped = bounded(tool(&plan_words(&workload)), WITHIN);
    let notes = String::from_utf8_lossy(&piped.stderr).into_owned();
    assert_eq!((piped.status.code(), notes.as_str()), (Some(0), ""));
    assert_eq!(String::from_utf8_lossy(&piped.stdout), plan_text());
    let kept = put(&scratch.0, "kept.txt", "kept\n");
    let unwritable = fs::File::open(&kept).expect("the file opens for reading");
    let output = ran_to(tool(&plan_words(&workload)), Stdio::from(unwritable));
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    let refused =
        "measure-drive: the plan is not printed whole: Bad file descriptor (os error 9)\n";
    assert_eq!((output.status.code(), notes.as_str()), (Some(1), refused));
    assert_eq!(fs::read(&kept).expect("the file reads"), b"kept\n");
}

/// A plan written to a pipe whose reading end no process holds is not printed whole: the run
/// exits 1 and names the plan and the broken pipe.
#[test]
fn a_plan_written_to_a_pipe_that_no_process_reads_exits_1() {
    let scratch = Scratch::within(scratch_root(), "measure-drive-unread");
    let workload = put(&scratch.0, "workload.json", WORKLOAD);
    let output = ran_to(tool(&plan_words(&workload)), Stdio::from(unread_pipe()));
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    let refused = "measure-drive: the plan is not printed whole: Broken pipe (os error 32)\n";
    assert_eq!((output.status.code(), notes.as_str()), (Some(1), refused));
}

/// Writes into `scratch` the plan and the tape of a load of 140,000 fills of two sizes, the
/// workload of [`WORKLOAD`] with a second class and that population, and returns their paths,
/// the plan's first. The two fill counts that call for a line of progress, 65,536 and
/// 131,072, stand inside that load.
fn long_load(scratch: &Path) -> (String, String) {
    let long = [
        (
            "[64], \"metadata_bytes\": [48], \"weights\": [1],",
            "[64, 123], \"metadata_bytes\": [48, 48], \"weights\": [1, 1],",
        ),
        (
            "\"large_object_bytes\": 64,",
            "\"large_object_bytes\": 123,",
        ),
        (
            "\"population_objects\": 8,",
            "\"population_objects\": 140000,",
        ),
    ];
    let long = long.iter().fold(WORKLOAD.to_owned(), |text, (from, to)| {
        assert_eq!(text.matches(from).count(), 1, "{from} stands once");
        text.replacen(from, to, 1)
    });
    let workload = put(scratch, "workload.json", &long);
    let printed = |command: Command| {
        let output = bounded(command, WITHIN);
        let notes = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!((output.status.code(), notes.as_str()), (Some(0), ""));
        String::from_utf8(output.stdout).expect("standard output is UTF-8")
    };
    let words: [&str; 6] = [
        "measure-tape",
        "tape",
        "--workload",
        &workload,
        "--seed",
        "1",
    ];
    let mut taped = Command::new(BINARY);
    taped
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(words);
    let tape = put(scratch, "tape.jsonl", &printed(taped));
    let plan = printed(tool(&plan_words(&workload)));
    (put(scratch, "plan.txt", &plan), tape)
}

/// The words of `dry` for the plan at `plan`, the tape at `tape` and the samples file `samples`.
fn dry_words<'a>(plan: &'a str, tape: &'a str, samples: &'a str) -> [&'a str; 7] {
    ["dry", "--plan", plan, "--tape", tape, "--samples", samples]
}

/// The line a dry run prints for the samples file at `samples`: the SHA-256 of the file's bytes.
fn digest_line(samples: &str) -> String {
    let bytes = fs::read(samples).expect("the samples file reads");
    let digest = kestrike_tools::measure::sha256::hex(&bytes);
    format!("samples_sha256 {digest}\n")
}

/// The load of a dry run writes one line to standard error behind each 65,536 fills that have
/// ended, with the fills the tape plans over its sizes and the count that ended refused or
/// failed, which is 0 on the stand-in. A load of 140,000 fills of two sizes writes two lines,
/// and the run exits 0 with its one line on standard output and no other line on standard
/// error.
#[test]
fn a_dry_run_writes_one_line_of_the_load_s_progress_behind_each_65_536_fills_that_ended() {
    let scratch = Scratch::within(scratch_root(), "measure-drive-progress");
    let (plan, tape) = long_load(&scratch.0);
    let samples = at(&scratch.0, "samples.jsonl");
    let output = bounded(tool(&dry_words(&plan, &tape, &samples)), WITHIN);
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    let progress = "load: 65536 of 140000 fills ended, 0 refused or failed\n\
                    load: 131072 of 140000 fills ended, 0 refused or failed\n";
    assert_eq!((output.status.code(), notes.as_str()), (Some(0), progress));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        digest_line(&samples)
    );
}

/// The two ends of a pipe that is full to its last byte, whatever its size, with the count of
/// the zero bytes it holds. Both ends block, so a write of one byte to it waits for a read.
fn full_pipe() -> (PipeReader, File, usize) {
    let (unread, full) = io::pipe().expect("the pipe is made");
    let full = File::from(OwnedFd::from(full));
    let blocking = fcntl_getfl(&full).expect("the write end's flags read");
    nonblocking(&full).expect("the write end takes O_NONBLOCK");
    let held = filled(&full);
    fcntl_setfl(&full, blocking).expect("the write end blocks again");
    (unread, full, held)
}

/// A dry run whose standard error is a full pipe ends as one whose standard error is read.
/// The load of 140,000 fills calls for
/// two lines of progress, and the run's standard error is a pipe that the case filled to its
/// last byte and reads only behind the run's end, so neither line is ever taken. The run still
/// ends inside [`WITHIN`], at exit 0, with the line of its samples file on standard output,
/// and that file holds, byte for byte, the samples file of the same run with a standard error
/// that is read as the run writes it. Behind the run the pipe holds the case's own bytes and
/// none of the run's: the case shows that the pipe took nothing, and so that the run did not
/// end by a line that found room.
///
/// Of drivers that differ from the one under test in the one point named, the case rejects
/// one whose write of a line on the thread that runs the load blocks on this pipe, and one
/// that waits with no bound, on the way this run takes, for a writer that the pipe holds:
/// neither run ends, and [`bounded_started`] stops it at [`WITHIN`]. Of such drivers it
/// passes one that writes a line on that thread only where the sink is ready for it, and one
/// that writes no line, which the case of the two lines rejects.
#[test]
fn a_dry_run_whose_standard_error_takes_no_byte_ends_with_the_samples_file_of_a_read_run() {
    let scratch = Scratch::within(scratch_root(), "measure-drive-unread-progress");
    let (plan, tape) = long_load(&scratch.0);
    let read = at(&scratch.0, "read.jsonl");
    let output = bounded(tool(&dry_words(&plan, &tape, &read)), WITHIN);
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(0), "{notes}");
    let samples = at(&scratch.0, "unread.jsonl");
    let (mut unread, full, held) = full_pipe();
    let dry = tool(&dry_words(&plan, &tape, &samples));
    let output = ran_with(dry, Stdio::piped(), Stdio::from(full));
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        digest_line(&samples)
    );
    let wrote = |path: &str| fs::read(path).expect("the samples file reads");
    assert!(
        wrote(&samples) == wrote(&read),
        "the two runs wrote the same samples file"
    );
    // The run has ended and the case's copy of the write end went into its start, so the read
    // ends at the bytes the pipe holds.
    let mut taken = Vec::new();
    unread.read_to_end(&mut taken).expect("the pipe reads");
    assert_eq!(taken.len(), held, "the pipe took no byte of the run");
    assert!(taken.iter().all(|byte| *byte == 0), "the pipe's bytes");
}
