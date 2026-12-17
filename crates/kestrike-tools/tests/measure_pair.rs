#![cfg(target_os = "linux")]
//! The tools binary runs `measure-pair lines` with `--record FILE` on a samples file in the hit
//! gate's form, in a child with SIGXFSZ unblocked at its default action and both streams on
//! pipes. The limited arm sets the child's soft file size limit to `LIMIT` bytes, fewer than the
//! record holds: the tool's entry has caught SIGXFSZ, so the record's write returns `EFBIG`, and
//! the command removes the entry it created and exits 1 with no line and the record's
//! diagnostic. The control arm keeps the test process's soft file size limit: the command exits
//! 0 with its four lines, and the record stands with more than `LIMIT` bytes.
//!
//! A second case gives the child standard output opened for append on a file already at the
//! child's soft file size limit, which the record stays under: the record is written whole, the
//! write of the lines returns `EFBIG`, and the command exits 3 with the record standing.

use std::fs;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use kestrike_tools::hit_gate::draw;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::hit_gate::{LIMIT as OUTPUT_BYTES, sized};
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

/// A workload file of the kind `io2`: `RATE` requests a second for `STEADY_S` seconds over four
/// classes of the weights `WEIGHTS`.
const WORKLOAD: &str = r#"{
 "kind": "io2",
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

/// `Scratch` owns a directory made under the scratch root and removes its tree on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("measure-pair-", &root).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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
    let scratch = Scratch::new();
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
        "the entry of a record not written is removed: {entry}"
    );

    let (output, record) = ran(&scratch.0, "control.json", None);
    let lines = String::from_utf8(output.stdout).expect("the lines are UTF-8");
    let note = "measure-pair: 0 samples are neither a hit nor an acknowledged fill and count for \
                no measure\n";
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

/// With standard output opened for append on a file of `OUTPUT_BYTES` bytes and that count as
/// the child's soft file size limit, the record, which is shorter, is written whole and the
/// write of the lines stops at the limit: the binary exits 3, standard error holds the run's
/// note and then the line that the lines are not written whole with the system's text for
/// `EFBIG`, the output file keeps its length, and the record stands, one JSON object on one
/// line. The child runs with SIGXFSZ unblocked at its default action, and the case fails and
/// names the signal where one ends the run; [`bounded_started`] ends a run past [`WITHIN`].
#[test]
fn lines_past_the_file_size_limit_exit_3_with_the_record_standing() {
    soft_file_size_at_least(OUTPUT_BYTES);
    let scratch = Scratch::new();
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
    started(&mut command, libc::SIG_DFL, Some(OUTPUT_BYTES));
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let output = bounded_started(command.spawn().expect("the run starts"), WITHIN);
    let status = output.status;
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    let unwritten = "measure-pair: 0 samples are neither a hit nor an acknowledged fill and count \
                     for no measure\nmeasure-pair: the lines are not written whole: File too \
                     large (os error 27)\n";
    assert_eq!(
        (
            status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ),
        (Some(3), unwritten.to_owned())
    );
    let length = fs::metadata(&lines).expect("the output file's length reads");
    assert_eq!(length.len(), OUTPUT_BYTES, "no line is written");
    let written = fs::read_to_string(&record).expect("the record reads");
    assert!(written.starts_with("{\"form\": \"hit-gate\""), "{written}");
    assert!(written.ends_with("}\n"), "{written}");
    assert_eq!(written.lines().count(), 1, "{written}");
}
