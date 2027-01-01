//! The second judgment's control for stale pins, in the form the tool credits.
//!
//! The recorded rows `workspace-complete` and `stale-evidence` hold the frozen script's results.
//! Their lane script declares neither the bound of a test process's tree nor the list of the lab
//! cases, and their evidence holds a peak record without a tree's figure and no log of the lab
//! step. The tool refuses both rows for what they lack, so the refusal of `stale-evidence` does
//! not tell stale pins from fresh ones. The case below plants the recorded checkout and the
//! artifact of `workspace-complete` with the two declarations, a peak record that holds the
//! tree's figure, the lab step's log with the line by which the lane says that each of its lab
//! commands returned 0, and the lane's commit, and has the tool derive
//! the artifact's receipt.

use std::ffi::OsString;
use std::fs;

use super::catalog::{Planted, aggregated, lane_entry, recorded_checkout};
use super::json::{self, Object, Value};
use super::runner::{Seam, document, manifests, plant};
use super::{CHILDREN, CommandLine};

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
/// The recorded row whose checkout files and artifact the case plants.
const ROW: &str = "workspace-complete";
/// The artifact's directory below the work directory.
const ARTIFACT: &str = "lanes/evidence-workspace-7-1";
/// The recorded peak record, one figure a process, and the record with the tree's figure.
const PEAK: [&str; 2] = [
    "replay-0a1b2c3d4e5f6a7b\texit 0\t32768\n",
    "replay-0a1b2c3d4e5f6a7b\texit 0\t32768\t32768\n",
];

fn held<'r>(row: &'r Object, name: &str) -> &'r Object {
    match row.get(name) {
        Some(Value::Object(files)) => files,
        other => panic!("the row {ROW} holds its {name}: {other:?}"),
    }
}

/// `present` plants the recorded checkout with the files of [`ROW`] and the two declarations the
/// recorded lane script lacks, and the row's artifact in the form the tool credits, with a
/// receipt that the tool derives from it under the artifact's run and attempt.
fn present() -> Planted {
    let Value::Object(recorded) = document(CHILDREN) else {
        panic!("the recorded file holds an object");
    };
    let Some(Value::Array(rows)) = recorded.get("rows") else {
        panic!("the recorded file holds its rows");
    };
    let named = format!("\"{ROW}\"");
    let row = rows.iter().find_map(|row| match row {
        Value::Object(row) if row.get("name").map(json::line).as_deref() == Some(&named) => {
            Some(row)
        }
        _ => None,
    });
    let row = row.unwrap_or_else(|| panic!("the recorded file holds the row {ROW}"));
    let (scratch, removed) = CommandLine.scratch();
    let (top, work) = (scratch.join("checkout"), scratch.join("work"));
    for directory in [&top, &work] {
        fs::create_dir(directory).expect("the scratch directory is made");
    }
    plant(&top, &recorded_checkout()).expect("the recorded checkout is written");
    plant(&top, held(row, "files")).expect("the row's files are written");
    manifests(&top).expect("the checkout's crate gets its manifest");
    let lane = top.join("scripts/rust-lane.sh");
    let script = fs::read_to_string(&lane).expect("the recorded lane script reads");
    assert!(script.ends_with('\n'), "{script}");
    let declared = format!("{script}LIBRARY_TREE_PEAK_MIB=128\nLAB_CASES=lab::one\n");
    fs::write(&lane, declared).expect("the lane script takes the two declarations");
    plant(&work, held(row, "work")).expect("the row's artifact is written");
    let evidence = work.join(ARTIFACT);
    let peak = evidence.join("peak-rss.txt");
    let figure = fs::read_to_string(&peak).expect("the recorded peak record reads");
    assert_eq!(figure, PEAK[0]);
    fs::write(&peak, PEAK[1]).expect("the peak record takes the tree's figure");
    let log = format!("test lab::one ... ok\n{}\n", crate::mount_cases::END);
    fs::write(evidence.join("lab-test.txt"), log).expect("the lab step's log is written");
    fs::write(evidence.join("commit.txt"), format!("{REVISION}\n"))
        .expect("the lane's commit is written");
    fs::remove_file(evidence.join("receipt.json")).expect("the recorded receipt is removed");
    let words: Vec<OsString> = [
        "receipt",
        "--job",
        "workspace",
        "--revision",
        REVISION,
        "--evidence",
    ]
    .into_iter()
    .map(OsString::from)
    .chain([evidence.into_os_string()])
    .collect();
    let environ = [
        ("PATH", "/usr/bin:/bin"),
        ("GITHUB_JOB", "workspace"),
        ("GITHUB_RUN_ID", "7"),
        ("GITHUB_RUN_ATTEMPT", "1"),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let (code, stdout, stderr) = CommandLine.run(&top, &words, &environ);
    assert_eq!(
        code,
        0,
        "the tool derives the receipt: {} {}",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    );
    Planted {
        top,
        work,
        _removed: removed,
    }
}

/// `judged` is the workspace lane's `complete` and `reason` in the aggregate's report over
/// `planted`, each as its JSON text.
fn judged(planted: &Planted) -> (String, String) {
    let (code, report) = aggregated(planted);
    assert_eq!(
        code, 1,
        "the other lanes of the gate did not run: {report:?}"
    );
    let entry = lane_entry(&report, "workspace");
    let shown = |name: &str| entry.get(name).map(json::line).unwrap_or_default();
    (shown("complete"), shown("reason"))
}

/// The aggregate reads the artifact as a complete workspace lane. With the pins alone changed
/// behind the receipt, its second judgment refuses the lane for the changed input and for nothing
/// else, so the refusal is the pins' own: a second judgment that reads no evidence file again
/// passes the changed pins, and one that refuses the artifact whatever its pins hold fails the
/// first reading.
#[test]
fn the_aggregate_reads_a_present_workspace_artifact_as_complete_and_refuses_stale_pins_alone() {
    let planted = present();
    assert_eq!(judged(&planted), ("true".to_owned(), "null".to_owned()));
    let pins = planted.work.join(ARTIFACT).join("pins.txt");
    let fresh = fs::read_to_string(&pins).expect("the pins read");
    fs::write(
        &pins,
        format!("{fresh}- a pin written behind the receipt\n"),
    )
    .expect("the pins are changed");
    assert_eq!(
        judged(&planted),
        (
            "false".to_owned(),
            "\"credit refused: ['unbound-input']\"".to_owned()
        )
    );
}
