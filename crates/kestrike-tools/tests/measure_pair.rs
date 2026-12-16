#![cfg(target_os = "linux")]
//! The tools binary runs `measure-pair lines` with `--record FILE` on a samples file in the hit
//! gate's form, in a child with SIGXFSZ unblocked at its default action and both streams on
//! pipes. The limited arm sets the child's soft file size limit to `LIMIT` bytes, fewer than the
//! record holds: the tool's entry has caught SIGXFSZ, so the record's write returns `EFBIG`, and
//! the command removes the entry it created and exits 1 with no line and the record's
//! diagnostic. The control arm keeps the test process's soft file size limit: the command exits
//! 0 with its four lines, and the record stands with more than `LIMIT` bytes.

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use kestrike_tools::hit_gate::draw;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::pre_push_checks::file_size::started;
use crate::restart::bounded;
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
/// entry leaves it at its default action.
#[test]
fn a_record_past_the_file_size_limit_exits_1_with_no_line_and_without_a_limit_is_written() {
    crate::hit_gate::headroom();
    let scratch = Scratch::new();
    fs::write(scratch.0.join("workload.json"), WORKLOAD).expect("the workload file is written");
    fs::write(scratch.0.join("samples.jsonl"), samples()).expect("the samples file is written");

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
