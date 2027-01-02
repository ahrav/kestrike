#![cfg(target_os = "linux")]
//! The tools binary runs `measure-pair lines` with `--record FILE` on a samples file in the hit
//! gate's form, in a child with SIGXFSZ unblocked at its default action and both streams on
//! pipes. The limited arm sets the child's soft file size limit to `LIMIT` bytes, fewer than the
//! record holds: the tool's entry has caught SIGXFSZ, so the record's write returns `EFBIG`, and
//! the command, which makes no entry ahead of a record written whole, exits 1 with no line and
//! the record's diagnostic. The control arm keeps the test process's soft file size limit: the
//! command exits 0 with its four lines, and the record stands with more than `LIMIT` bytes.
//!
//! A second case gives the child standard output opened for append on a file already at the
//! child's soft file size limit, which the record stays under: the record is written whole, the
//! write of the lines returns `EFBIG`, and the command exits 3 with the record standing.
//!
//! A third case runs the two commands that create a file of a run, `measure-drive dry` and
//! `measure-pair lines --record`, each in a child whose file mode mask is 000: the samples file
//! and the record hold no permission bit outside 0644. The dry run's standard output is the one
//! line of the digest of the file it closed, which `measure-pair lines` takes as the file's
//! stated digest, and a dry run whose standard output takes no byte, the full device, a
//! descriptor open for reading alone or a file at the child's soft file size limit, exits 1,
//! as does one whose samples file that limit stops.
//!
//! A fourth case starts the command in a scratch working directory with a record of one name:
//! the record stands in that directory.
//!
//! A fifth case starts the command on a driver's file with standard output and standard error
//! on one file, in four forms of the two opens: each line stands whole in the file, with the
//! observation behind them.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use kestrike_tools::hit_gate::draw;

use crate::hit_gate::{LIMIT as OUTPUT_BYTES, sized};
use crate::limit_support::free_descriptors;
use crate::paths::tests::Scratch;
use crate::pre_push_checks::file_size::{soft_file_size_at_least, started};
use crate::restart::{bounded, bounded_started, waitable};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary.
const WITHIN: Duration = Duration::from_secs(120);
/// `LIMIT` is the limited arm's soft file size limit, in bytes.
const LIMIT: u64 = 64;

const WEIGHTS: [u64; 4] = [1, 1, 1, 1];
const RATE: u64 = 400;
const STEADY_S: u64 = 8;
const SEED: u64 = 1;

/// A workload file of the kind `io2-served`: `RATE` requests a second for `STEADY_S` seconds over four
/// classes of the weights `WEIGHTS`.
const WORKLOAD: &str = r#"{
 "kind": "io2-served",
 "inputs": [],
 "sizes": {"object_bytes": [8192, 15743, 241011, 8076], "metadata_bytes": [48, 48, 48, 0],
  "weights": [1, 1, 1, 1], "large_object_bytes": 241011, "volume_gib": 1,
  "population_objects": 64, "keys": "uniform"},
 "rates": {"concurrency": 4, "requests_per_second": 400, "miss_share": 0.25, "raw_flush": false},
 "durations": {"steady_s": 8, "saturation_s": 1, "restart_span_s": 8, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

/// The text of a samples file in the hit gate's form for [`WORKLOAD`] and [`SEED`]: the header,
/// then one hit a request on the fixed-interval schedule of `RATE`, each admitted as it is
/// intended and ended 300 to 2,300 microseconds later, so one GET is in flight at a time under
/// the header's two slots, and each of the record the judge's seeded draw gives its line.
fn samples() -> String {
    let requests = RATE * STEADY_S;
    let mut text = format!(
        "{{\"previous\":\"none\",\"rate\":{RATE},\
         \"records\":[[8192,48],[15743,48],[241011,48],[8076,0]],\"requests\":{requests},\
         \"seed\":{SEED},\"slots\":2,\"source\":0,\"started_unix_ms\":1700000000000,\
         \"weights\":[1,1,1,1],\"workload\":\"request-weighted\"}}\n"
    );
    for i in 0..requests {
        let sent = 5_000_000 + i * 1_000_000 / RATE;
        let end = sent + 300 + i * 7919 % 2001;
        let record = draw(SEED, i, &WEIGHTS).expect("the weights sum above 0");
        text.push_str(&format!(
            "[{sent},{sent},{sent},{end},{record},\"hit\",0]\n"
        ));
    }
    text
}

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `ran` starts `kestrike-tools <checkout> measure-pair lines` on the two files of `scratch` with
/// `--record record`, and in the child SIGXFSZ unblocked at its default action, a core limit of 0
/// and, where `limit` is given, the soft file size limit `limit` under the inherited hard limit.
/// It returns the child's output and the record's path; [`bounded`] ends a run past [`WITHIN`].
fn ran(scratch: &Path, record: &str, limit: Option<u64>) -> (Output, PathBuf) {
    let record = scratch.join(record);
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["measure-pair", "lines", "--workload"])
        .arg(scratch.join("workload.json"))
        .arg("--samples")
        .arg(scratch.join("samples.jsonl"))
        .arg("--record")
        .arg(&record);
    started(&mut command, libc::SIG_DFL, limit);
    let output = bounded(command, WITHIN);
    let status = output.status;
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    (output, record)
}

/// Under a soft file size limit of `LIMIT` bytes in the child the record's write stops at the
/// limit: the binary exits 1, standard output is empty, standard error is the one line that the
/// record is not written with the system's text for `EFBIG`, and no entry stays at the record's
/// path. Under the test process's soft file size limit the same words exit 0 with the four
/// `MEASURE` lines and, on standard error, the one note that no sample is left uncounted, and
/// the record stands with more than `LIMIT` bytes, one JSON object on one line. `ran` fails the
/// case and names the signal where a signal ends either arm, as SIGXFSZ does where the tool's
/// entry leaves it at its default action. The case writes no file larger than its samples file,
/// and it fails ahead of its first file where the test process's soft file size limit is below
/// that file's length.
#[test]
fn a_record_past_the_file_size_limit_exits_1_with_no_line_and_without_a_limit_is_written() {
    let samples = samples();
    soft_file_size_at_least(u64::try_from(samples.len()).expect("a length"));
    let scratch = Scratch::within(scratch_root(), "measure-pair");
    fs::write(scratch.0.join("workload.json"), WORKLOAD).expect("the workload file is written");
    fs::write(scratch.0.join("samples.jsonl"), samples).expect("the samples file is written");

    let (output, record) = ran(&scratch.0, "limited.json", Some(LIMIT));
    let unwritten = format!(
        "measure-pair: {record:?}: the record is not written: File too large (os error 27)\n"
    );
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ),
        (Some(1), String::new(), unwritten)
    );
    let entry = fs::symlink_metadata(&record).expect_err("the entry of a record not written");
    assert_eq!(
        entry.kind(),
        std::io::ErrorKind::NotFound,
        "a record not written leaves no entry: {entry}"
    );

    let (output, record) = ran(&scratch.0, "control.json", None);
    let lines = String::from_utf8(output.stdout).expect("the lines are UTF-8");
    let note = "measure-pair: 0 samples are neither a hit nor an acknowledged fill and count for \
                no measure: 0 planned misses, 0 refused, 0 failed\n";
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ),
        (Some(0), note.to_owned()),
        "{lines}"
    );
    let measured = lines.lines().filter(|line| line.starts_with("MEASURE {"));
    assert_eq!((measured.count(), lines.lines().count()), (4, 4), "{lines}");
    let written = fs::read_to_string(&record).expect("the control arm's record reads");
    let longer = u64::try_from(written.len()).expect("a length") > LIMIT;
    assert!(longer, "the record holds more bytes than the limit");
    assert!(written.starts_with("{\"form\": \"hit-gate\""), "{written}");
    assert!(written.ends_with("}\n"), "{written}");
    assert_eq!(written.lines().count(), 1, "{written}");
}

/// A record named by one name lies in the command's working directory: started in the scratch
/// directory with `--record bare.json`, the command exits 0 and the record stands there, one
/// JSON object on one line.
///
/// The case rejects a command that opens the directory of a path of one name as the empty
/// path. It writes no file larger than its samples file, and it fails ahead of its first
/// file where the test process's soft file size limit is below that file's length.
#[test]
fn a_record_of_one_name_stands_in_the_working_directory() {
    let samples = samples();
    soft_file_size_at_least(u64::try_from(samples.len()).expect("a length"));
    let scratch = Scratch::within(scratch_root(), "measure-pair");
    fs::write(scratch.0.join("workload.json"), WORKLOAD).expect("the workload file is written");
    fs::write(scratch.0.join("samples.jsonl"), samples).expect("the samples file is written");
    let mut command = Command::new(BINARY);
    command
        .current_dir(&scratch.0)
        .arg(tree())
        .args(["measure-pair", "lines", "--workload", "workload.json"])
        .args(["--samples", "samples.jsonl", "--record", "bare.json"]);
    started(&mut command, libc::SIG_DFL, None);
    let output = bounded(command, WITHIN);
    let status = output.status;
    assert_eq!(
        (status.signal(), status.code()),
        (None, Some(0)),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let written = fs::read_to_string(scratch.0.join("bare.json")).expect("the record reads");
    assert!(written.starts_with("{\"form\": \"hit-gate\""), "{written}");
    assert!(written.ends_with("}\n"), "{written}");
    assert_eq!(written.lines().count(), 1, "{written}");
}

/// With standard output opened for append on a file of `OUTPUT_BYTES` bytes and that count as
/// the child's soft file size limit, the record, which is shorter, is written whole and the
/// write of the lines stops at the limit: the binary exits 3, standard error holds the run's
/// note and then the line that the lines are not written whole with the system's text for
/// `EFBIG`, the output file keeps its length, and the record stands, one JSON object on one
/// line. The child runs with SIGXFSZ unblocked at its default action, and the case fails and
/// names the signal where one ends the run; [`bounded_started`] ends a run past [`WITHIN`].
///
/// With a limit of 16 bytes more than the output file holds, the first write of the lines is
/// short and succeeds, and the write behind it stops at the limit: the binary exits 3 with the
/// same two lines on standard error, the output file holds those 16 bytes more, the opening
/// of the first line, `MEASURE {"target`, and no whole line, and the record stands. The
/// second run rejects a command that takes a write of part of the lines for the lines
/// written, which exits 0 there.
///
/// Each run's record equals, byte for byte, the record of a control run that exits 0.
#[test]
fn lines_past_the_file_size_limit_exit_3_with_the_record_standing() {
    lines_past_the_limit(0);
    lines_past_the_limit(16);
}

/// One run of the case of lines past the file size limit, with room for `room` bytes of the
/// lines behind the output file's length.
fn lines_past_the_limit(room: u64) {
    soft_file_size_at_least(OUTPUT_BYTES + room);
    let scratch = Scratch::within(scratch_root(), "measure-pair");
    fs::write(scratch.0.join("workload.json"), WORKLOAD).expect("the workload file is written");
    fs::write(scratch.0.join("samples.jsonl"), samples()).expect("the samples file is written");
    let (lines, record) = (scratch.0.join("lines"), scratch.0.join("record.json"));
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["measure-pair", "lines", "--workload"])
        .arg(scratch.0.join("workload.json"))
        .arg("--samples")
        .arg(scratch.0.join("samples.jsonl"))
        .arg("--record")
        .arg(&record)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(sized(&lines))
        .stderr(Stdio::piped());
    started(&mut command, libc::SIG_DFL, Some(OUTPUT_BYTES + room));
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let output = bounded_started(command.spawn().expect("the run starts"), WITHIN);
    let status = output.status;
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    let unwritten = "measure-pair: 0 samples are neither a hit nor an acknowledged fill and count \
                     for no measure: 0 planned misses, 0 refused, 0 failed\nmeasure-pair: the \
                     lines are not written whole: File too large (os error 27)\n";
    assert_eq!(
        (
            status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ),
        (Some(3), unwritten.to_owned())
    );
    let held = fs::read(&lines).expect("the output file reads");
    let more = held.get(usize::try_from(OUTPUT_BYTES).expect("a length")..);
    let opening = &b"MEASURE {\"target"[..usize::try_from(room).expect("a count of bytes")];
    assert_eq!(more, Some(opening), "the lines' opening and no whole line");
    let written = fs::read_to_string(&record).expect("the record reads");
    assert!(written.starts_with("{\"form\": \"hit-gate\""), "{written}");
    assert!(written.ends_with("}\n"), "{written}");
    assert_eq!(written.lines().count(), 1, "{written}");
    let (control, whole) = ran(&scratch.0, "control.json", None);
    let notes = String::from_utf8_lossy(&control.stderr).into_owned();
    assert_eq!(control.status.code(), Some(0), "{notes}");
    let whole = fs::read_to_string(&whole).expect("the control arm's record reads");
    assert_eq!(written, whole, "the record of a run that wrote its lines");
}

/// A workload file of the kind `io2` with small objects: 30 requests a second for 2 seconds
/// over 64 keys, 4 in flight in a closed loop and one second of saturation.
const SMALL: &str = r#"{
 "kind": "io2",
 "inputs": [],
 "sizes": {"object_bytes": [64, 123, 1883, 63], "metadata_bytes": [48, 48, 48, 0],
  "weights": [1, 1, 1, 1], "large_object_bytes": 1883, "volume_gib": 1,
  "population_objects": 64, "keys": "uniform"},
 "rates": {"concurrency": 4, "requests_per_second": 30, "miss_share": 0.1, "raw_flush": false},
 "durations": {"steady_s": 2, "saturation_s": 1, "restart_span_s": 2, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

/// `masked` runs `kestrike-tools <checkout>` with `words` in a child whose file mode mask is
/// `mask` and returns its standard output. A shell sets the mask, creates `witness` by a
/// redirection of its own and then replaces itself with the binary, so the binary creates its
/// files under that mask. The run exits 0, and `witness`, a path of this child's alone that
/// holds no entry ahead of it, holds the mode 0666 less the mask, which shows that the mask
/// stood in this child; [`bounded`] ends a run past [`WITHIN`].
fn masked(mask: u32, witness: &Path, words: &[&OsStr]) -> String {
    assert!(!witness.exists(), "{witness:?} is another child's witness");
    let masking = format!("umask {mask:03o}; : > \"$0\"; exec \"$@\"");
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", masking.as_str()])
        .arg(witness)
        .arg(BINARY)
        .arg(tree())
        .args(words);
    let output = bounded(command, WITHIN);
    let status = output.status;
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(status.code(), Some(0), "{words:?}: {status}: {notes}");
    let shown = mode(witness);
    assert_eq!(
        shown,
        0o666 & !mask,
        "the shell's own file under {mask:03o}"
    );
    String::from_utf8(output.stdout).expect("standard output is UTF-8")
}

/// The permission bits of the file at `path`.
fn mode(path: &Path) -> u32 {
    let entry = fs::metadata(path).expect("the file's entry");
    entry.permissions().mode() & 0o7777
}

/// Each word of `words` with its path of `paths` behind it. The two hold one count: a word
/// with no path, or a path with no word, is refused and not left out of the child's words.
fn words<'a>(words: &[&'a str], paths: &[&'a Path]) -> Vec<&'a OsStr> {
    assert_eq!(words.len(), paths.len(), "{words:?} and {paths:?}");
    let pairs = words.iter().zip(paths);
    pairs
        .flat_map(|(word, path)| [OsStr::new(*word), path.as_os_str()])
        .collect()
}

/// The full device, opened for writing with no entry created, no byte cut and no link
/// followed, and held on the opened descriptor to the character device 1:7, so the child
/// that takes the descriptor writes to that device and to no entry a path names by then.
fn full_device() -> fs::File {
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let mut options = fs::OpenOptions::new();
    let full = options.write(true).custom_flags(flags).open("/dev/full");
    let full = full.expect("the full device opens for writing");
    let status = full.metadata().expect("the descriptor's status reads");
    assert!(
        status.file_type().is_char_device() && status.rdev() == libc::makedev(1, 7),
        "/dev/full is the character device 1:7"
    );
    full
}

/// `measure-drive dry` creates its samples file and `measure-pair lines --record` its record
/// with the mode 0644 at most: each open asks for that mode, so the file holds no write bit of
/// the group or of others whatever the mask. Each command runs in a child under a mask of 000,
/// under which a file opened with the default mode holds 0666, and each file holds 0644 itself:
/// an open that asked for fewer bits would hold the bound and not the mode. Each runs once more
/// under a mask of 077, on paths of its own, and each file holds 0600: a writer that set the
/// mode behind its open would widen that caller's mask and hold 0644 there. Each child has a
/// witness of its own, so each child's mask is shown. The tape and the plan of the
/// dry run come from the binary's own `measure-tape tape` and `measure-drive plan`, and the
/// record is the one `measure-pair` writes for the dry run's samples file. The case writes the
/// workload file, the tape and the plan itself, and fails ahead of each where the test
/// process's soft file size limit is below that file's length. The mask alone decides the
/// modes: the case clears the default access list of its scratch directory, which a new file
/// would take its bits from in the mask's place.
#[test]
fn a_samples_file_and_a_record_created_under_a_mask_of_000_hold_no_bit_outside_0644() {
    let scratch = Scratch::within(scratch_root(), "measure-pair");
    crate::pre_push_checks::row_place::clear_default_list(&scratch.0);
    let at = |name: &str| scratch.0.join(name);
    let (workload, plan, tape) = (at("workload.json"), at("plan.txt"), at("tape.jsonl"));
    let (samples, record) = (at("samples.jsonl"), at("record.json"));
    let put = |path: &Path, text: &str, what: &str| {
        soft_file_size_at_least(u64::try_from(text.len()).expect("a length"));
        fs::write(path, text).expect(what);
    };
    put(&workload, SMALL, "the workload file is written");

    let mut taped = vec![OsStr::new("measure-tape"), OsStr::new("tape")];
    taped.extend(words(&["--workload"], &[&workload]));
    taped.extend([OsStr::new("--seed"), OsStr::new("1")]);
    let taped = masked(0o000, &at("witness-tape"), &taped);
    put(&tape, &taped, "the tape is written");
    let mut planned = vec![OsStr::new("measure-drive"), OsStr::new("plan")];
    planned.extend(words(&["--workload"], &[&workload]));
    planned.extend([OsStr::new("--run"), OsStr::new("mode-1")]);
    let planned = masked(0o000, &at("witness-plan"), &planned);
    put(&plan, &planned, "the plan is written");

    let mut dry = vec![OsStr::new("measure-drive"), OsStr::new("dry")];
    dry.extend(words(
        &["--plan", "--tape", "--samples"],
        &[&plan, &tape, &samples],
    ));
    let printed = masked(0o000, &at("witness-dry"), &dry);
    let held = mode(&samples);
    assert_eq!(held, 0o644, "the samples file's mode {held:o}");
    // The dry run prints one line and nothing else: the SHA-256 of the bytes it wrote, here by
    // the tools crate's own SHA-256, another implementation than the library the dry run
    // hashes its bytes with.
    let bytes = fs::read(&samples).expect("the samples file reads");
    let digest = kestrike_tools::measure::sha256::hex(&bytes);
    assert_eq!(printed, format!("samples_sha256 {digest}\n"));

    let mut lines = vec![OsStr::new("measure-pair"), OsStr::new("lines")];
    lines.extend(words(
        &["--workload", "--samples", "--record"],
        &[&workload, &samples, &record],
    ));
    lines.extend([OsStr::new("--samples-sha256"), OsStr::new(&digest)]);
    // A driver's file is read beside the client class's sustained rate.
    let sustained = ["--sustained-bits-per-second", "3750000000"];
    lines.extend(sustained.map(OsStr::new));
    masked(0o000, &at("witness-lines"), &lines);
    let held = mode(&record);
    assert_eq!(held, 0o644, "the record's mode {held:o}");

    // Under a mask of 077 each open's 0644 loses the group's and the others' bits: the files
    // hold 0600. The dry run writes the same bytes, so the same digest names its file.
    let (narrow_samples, narrow_record) = (at("narrow.jsonl"), at("narrow.json"));
    let mut dry = vec![OsStr::new("measure-drive"), OsStr::new("dry")];
    dry.extend(words(
        &["--plan", "--tape", "--samples"],
        &[&plan, &tape, &narrow_samples],
    ));
    let narrow = masked(0o077, &at("witness-narrow-dry"), &dry);
    assert_eq!(narrow, printed, "the dry run's line under a mask of 077");
    let held = mode(&narrow_samples);
    assert_eq!(held, 0o600, "the samples file's mode {held:o} under 077");
    let mut lines = vec![OsStr::new("measure-pair"), OsStr::new("lines")];
    lines.extend(words(
        &["--workload", "--samples", "--record"],
        &[&workload, &narrow_samples, &narrow_record],
    ));
    lines.extend([OsStr::new("--samples-sha256"), OsStr::new(&digest)]);
    lines.extend(sustained.map(OsStr::new));
    masked(0o077, &at("witness-narrow-lines"), &lines);
    let held = mode(&narrow_record);
    assert_eq!(held, 0o600, "the record's mode {held:o} under 077");

    // A dry run whose line is not printed whole exits 1: its standard output is the full
    // device, which takes no byte, handed to the child as the descriptor the case opened and
    // checked. The samples file it closed stands.
    let unprinted = at("unprinted.jsonl");
    let mut full = Command::new(BINARY);
    full.arg(tree())
        .args(["measure-drive", "dry"])
        .args(words(
            &["--plan", "--tape", "--samples"],
            &[&plan, &tape, &unprinted],
        ))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::from(full_device()))
        .stderr(Stdio::piped());
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let output = bounded_started(full.spawn().expect("the run starts"), WITHIN);
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(1), "{notes}");
    let unwritten = "measure-drive: the line samples_sha256 is not printed whole: ";
    assert!(notes.starts_with(unwritten), "{notes}");
    assert_eq!(fs::read(&unprinted).expect("the file stands"), bytes);

    // So does a dry run whose standard output is open for reading alone, whose refusal of a
    // write the standard library's own handle takes as done. The shell opens the null device
    // for reading as the child's standard output: a descriptor opened so takes no write,
    // whatever entry the path names. The samples file the run closed stands.
    let unwritable = at("unwritable.jsonl");
    let mut refused = Command::new("/bin/sh");
    refused
        .args(["-c", "exec \"$@\" 1< /dev/null", "sh", BINARY])
        .arg(tree())
        .args(["measure-drive", "dry"])
        .args(words(
            &["--plan", "--tape", "--samples"],
            &[&plan, &tape, &unwritable],
        ));
    let output = bounded(refused, WITHIN);
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(1), "{notes}");
    assert!(notes.starts_with(unwritten), "{notes}");
    assert_eq!(fs::read(&unwritable).expect("the file stands"), bytes);

    // The digest is read through the handle the run created the file with, so a mask that
    // leaves the file no permission bit takes nothing from the line: the run writes the same
    // bytes and prints their digest.
    let unread = at("unread.jsonl");
    let mut masked = Command::new("/bin/sh");
    masked
        .args(["-c", "umask 777; exec \"$@\"", "sh", BINARY])
        .arg(tree())
        .args(["measure-drive", "dry"])
        .args(words(
            &["--plan", "--tape", "--samples"],
            &[&plan, &tape, &unread],
        ));
    let output = bounded(masked, WITHIN);
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(0), "{notes}");
    assert_eq!(mode(&unread), 0, "the mask leaves the file no bit");
    let line = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(line, format!("samples_sha256 {digest}\n"));

    // A line that a soft file size limit stops exits 1 as well. Standard output is opened for
    // append on a file already at the child's limit, which the samples file stays under, and
    // the child starts with SIGXFSZ unblocked at its default action, under which the signal
    // ends a run that has not caught it. The samples file it closed stands.
    soft_file_size_at_least(OUTPUT_BYTES);
    let under = u64::try_from(bytes.len()).expect("a length") < OUTPUT_BYTES;
    assert!(under, "the samples file stays under the limit");
    let (limited, printed) = (at("limited.jsonl"), at("printed"));
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["measure-drive", "dry"])
        .args(words(
            &["--plan", "--tape", "--samples"],
            &[&plan, &tape, &limited],
        ))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(sized(&printed))
        .stderr(Stdio::piped());
    started(&mut command, libc::SIG_DFL, Some(OUTPUT_BYTES));
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let output = bounded_started(command.spawn().expect("the run starts"), WITHIN);
    let status = output.status;
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    let too_large = format!("{unwritten}File too large (os error 27)\n");
    assert_eq!((status.code(), notes), (Some(1), too_large));
    let length = fs::metadata(&printed).expect("the output file's length reads");
    assert_eq!(length.len(), OUTPUT_BYTES, "no line is written");
    assert_eq!(fs::read(&limited).expect("the file stands"), bytes);

    // A samples file that a soft file size limit stops exits 1 with no line. The child's limit
    // is one byte under the length of the file a run writes, its standard output is a pipe,
    // which no file size limit holds, and SIGXFSZ is at its default action as it starts. The
    // run names the samples file's write, and the file stands cut at the limit.
    let whole = u64::try_from(bytes.len()).expect("a length");
    let cut = at("cut.jsonl");
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .args(["measure-drive", "dry"])
        .args(words(
            &["--plan", "--tape", "--samples"],
            &[&plan, &tape, &cut],
        ))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    started(&mut command, libc::SIG_DFL, Some(whole - 1));
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let output = bounded_started(command.spawn().expect("the run starts"), WITHIN);
    let status = output.status;
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    let unwritten = "measure-drive: the samples file is not written whole: ";
    let too_large = format!("{unwritten}File too large (os error 27)\n");
    assert_eq!((status.code(), notes), (Some(1), too_large));
    assert_eq!(output.stdout, b"", "no line is printed");
    let held = fs::read(&cut).expect("the cut file stands");
    assert_eq!(
        held,
        bytes[..bytes.len() - 1],
        "the file is cut at the limit"
    );
}

/// `printed` runs `kestrike-tools <checkout>` with `words` and returns its standard output. The
/// run exits 0; [`bounded`] ends a run past [`WITHIN`].
fn printed(words: &[&OsStr]) -> String {
    let mut command = Command::new(BINARY);
    command.arg(tree()).args(words);
    let output = bounded(command, WITHIN);
    let notes = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(0), "{words:?}: {notes}");
    String::from_utf8(output.stdout).expect("standard output is UTF-8")
}

/// With standard output and standard error on one file, a run on a driver's file that exits 0
/// leaves every `MEASURE` line whole in the file and the observation whole behind them, in
/// four forms of the two streams: two opens of the file that each hold an offset of their
/// own, both truncating (`>log 2>log`) and the first for append (`>>log 2>log`); one open
/// file description for both (`>log 2>&1`); and two opens for append (`>>log 2>>log`). The
/// file holds the notes, the lines and the observation in that order, but for the first
/// form, where the lines are written from the file's start over the notes and the file
/// holds the lines, the notes' bytes past the lines' length and the observation.
///
/// The samples file is the one `measure-drive dry` writes for [`SMALL`] with the binary's own
/// tape and plan, with its header's `debug_assertions` stated as `false`, as a build without
/// debug assertions states it, since the command prints no line and no observation for the
/// file of another build. The expected text of each form is put together from the two
/// streams of a run of the same words with each stream on a pipe of its own.
///
/// The case rejects a command that writes the observation at standard error's own offset
/// where that stands short of standard output's, which overwrites the lines in the first
/// two forms. It fails ahead of each file it writes where the test process's soft file size
/// limit is below that file's length.
///
/// The form `>>log 2>log` is run twice more with one descriptor number free in the child
/// beyond its three standard streams, and with two: the run takes no descriptor for its look
/// at the two streams, so it exits 0 with either count, as the run without the look does, and
/// the file holds the notes, the lines and the observation. The second half rejects a command
/// that holds a duplicate of each stream, which with one number free cannot tell that the two
/// are one file and overwrites the lines, and with two leaves no descriptor for the write of
/// the lines. The count is of free numbers and no ceiling: the child is handed one descriptor
/// more at the number 3, as a test process that holds one open for its children hands it on,
/// and the shared hook closes at `exec` each descriptor that the child inherits below
/// its limit. Under a limit alone, set over whatever the child inherits, that one descriptor
/// takes the free number, and the command ends ahead of its look, at the read of its input.
#[test]
fn both_streams_on_one_file_hold_each_line_whole_and_the_observation_behind_them() {
    let scratch = Scratch::within(scratch_root(), "measure-pair");
    let at = |name: &str| scratch.0.join(name);
    let (workload, plan, tape) = (at("workload.json"), at("plan.txt"), at("tape.jsonl"));
    let (dry, samples) = (at("dry.jsonl"), at("samples.jsonl"));
    let put = |path: &Path, text: &str| {
        soft_file_size_at_least(u64::try_from(text.len()).expect("a length"));
        fs::write(path, text).expect("the file is written");
    };
    put(&workload, SMALL);
    let mut taped = vec![OsStr::new("measure-tape"), OsStr::new("tape")];
    taped.extend(words(&["--workload"], &[&workload]));
    taped.extend([OsStr::new("--seed"), OsStr::new("1")]);
    put(&tape, &printed(&taped));
    let mut planned = vec![OsStr::new("measure-drive"), OsStr::new("plan")];
    planned.extend(words(&["--workload"], &[&workload]));
    planned.extend([OsStr::new("--run"), OsStr::new("streams-1")]);
    put(&plan, &printed(&planned));
    let mut dried = vec![OsStr::new("measure-drive"), OsStr::new("dry")];
    dried.extend(words(
        &["--plan", "--tape", "--samples"],
        &[&plan, &tape, &dry],
    ));
    printed(&dried);
    let stated = "\"debug_assertions\":false}";
    let text = fs::read_to_string(&dry).expect("the dry run's file reads");
    let text = text.replacen("\"debug_assertions\":true}", stated, 1);
    let header = text.lines().next().expect("a header");
    assert!(header.ends_with(stated), "{header}");
    put(&samples, &text);

    let lines = |out: Stdio, err: Stdio, free: Option<libc::c_int>| {
        let mut command = Command::new(BINARY);
        command
            .arg(tree())
            .args(["measure-pair", "lines", "--workload"])
            .arg(&workload)
            .arg("--samples")
            .arg(&samples)
            // A driver's file is read beside the client class's sustained rate.
            .args(["--sustained-bits-per-second", "3750000000"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        if let Some(free) = free {
            inherited_at_3(&mut command);
            free_descriptors(&mut command, free);
        }
        waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
        let output = bounded_started(command.spawn().expect("the run starts"), WITHIN);
        assert_eq!(output.status.code(), Some(0), "{}", output.status);
        output
    };
    let apart = lines(Stdio::piped(), Stdio::piped(), None);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the stream is UTF-8");
    let (out, err) = (text(apart.stdout), text(apart.stderr));
    let observed = |line: &&str| line.starts_with("measure-pair: observed: ");
    let (reading, notes): (Vec<&str>, Vec<&str>) = err.split_inclusive('\n').partition(observed);
    let (notes, reading) = (notes.concat(), reading.concat());
    assert_eq!(err, format!("{notes}{reading}"), "the notes stand first");
    assert!(out.starts_with("MEASURE ") && out.ends_with('\n'), "{out}");
    assert!(!notes.is_empty() && !reading.is_empty(), "{err}");

    let in_turn = format!("{notes}{out}{reading}");
    let over = notes.get(out.len()..).unwrap_or_default();
    let over = format!("{out}{over}{reading}");
    let forms = [
        (">log 2>log", false, Some(false), &over),
        (">>log 2>log", true, Some(false), &in_turn),
        (">log 2>&1", false, None, &in_turn),
        (">>log 2>>log", true, Some(true), &in_turn),
    ];
    for (at_form, (form, appended, second, expected)) in forms.into_iter().enumerate() {
        let log = at(&format!("log-{at_form}"));
        let opened = |append: bool| {
            let mut options = fs::OpenOptions::new();
            options.create(true).append(append);
            options.write(true).truncate(!append);
            options.open(&log).expect("the log opens")
        };
        let out = opened(appended);
        let err = match second {
            Some(append) => opened(append),
            None => out.try_clone().expect("the descriptor is copied"),
        };
        lines(out.into(), err.into(), None);
        let held = fs::read_to_string(&log).expect("the log reads");
        assert_eq!(held, **expected, "{form}");
    }

    for free in [1, 2] {
        let log = at(&format!("log-free-{free}"));
        let out = fs::OpenOptions::new().create(true).append(true).open(&log);
        let err = fs::File::create(&log).expect("the log opens");
        lines(out.expect("the log opens").into(), err.into(), Some(free));
        let held = fs::read_to_string(&log).expect("the log reads");
        assert_eq!(held, in_turn, "{free} free descriptors");
    }
}

/// The child holds, at the number 3, a descriptor that it inherits across `exec`: the hook sets
/// a copy of its standard input there, which stands open in the program unless a later hook
/// marks the number to be closed.
fn inherited_at_3(command: &mut Command) {
    // SAFETY: the hook runs in the forked child ahead of `exec`. It calls `dup2` with two
    // integers, one system call that takes no lock and allocates nothing, and `last_os_error`
    // where the call fails.
    unsafe {
        command.pre_exec(|| match libc::dup2(libc::STDIN_FILENO, 3) {
            3 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        });
    }
}
