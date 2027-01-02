//! Failure intake, the record repair, the key bound, the planted control
//! and the counter gate. A test that runs workers needs a delegated
//! cgroup-v2 scope named by `CAMPAIGN_CGROUP_ROOT`; every worker is a
//! shell script, so the tests show how the supervisor handles exits and
//! files.

use std::collections::BTreeSet;
use std::time::Duration;

use super::super::super::pen_tests::Delegation;
use super::super::super::tests::failing_gate;
use super::super::super::{KEYS, OTHER, claim};
use super::super::tests::{
    COPYING, PASSING, PEN, awaited, json, names, plan, started, worker, worker_with,
};
use super::super::{
    BOUNDS, Bounds, Control, Ended, FAILED, MISSED, Plan, Ran, Session, Worker, ending, missed,
    opened, read, reports_counters, store, uncounted, unstarted,
};
use super::*;
use crate::store::fixture::{Case, processes, snapshot};

/// The claim of the planted control.
const PLANTED: &str = "planted: complete violation of the wrong byte";

/// `sha256sum` gives `PLANTED_SHA256` for `b"the planted input"`.
const PLANTED_SHA256: &str = "67811940bb9aee63e60bd97720cd7328d55826a2114cc33bd2ae9d51fe657d09";

/// A shell snippet that keeps `input` and `claim` as the worker keeps a
/// failure, then exits 1.
fn failing(input: &str, claim: &str) -> String {
    format!(
        "printf '%s' '{input}' > \"$artifacts/first-failure.input\"\n\
         printf '%s\\n' '{claim}' > \"$artifacts/first-failure.claim\"\nexit 1"
    )
}

/// The line libFuzzer prints at the start of a worker built with
/// coverage counters.
macro_rules! report {
    () => {
        "INFO: Loaded 1 modules   (7 inline 8-bit counters)"
    };
}
const REPORT: &str = report!();

/// Shell lines that write past a 1 MiB output bound and stay until the
/// run kills the pen.
const FLOOD: &str = "head -c 2000000 /dev/zero >&2\nsleep 60";

/// A shell line that prints [`REPORT`] to standard error.
const COUNTED: &str = concat!("echo '", report!(), "' >&2");

/// A line that names other counters than [`REPORT`] does.
const NEAR: &str = "INFO: Loaded 1 modules   (7 inline counters)";

/// A control worker and control rerun that print a counters line and fail
/// with the planted claim, the control's input and a bundle kept.
fn planted() -> String {
    format!(
        "{COUNTED}\necho \"argv: $target $artifacts $input\" >&2\n\
         cp \"$input\" \"$artifacts/first-failure.input\"\n\
         printf one > \"$artifacts/first-failure.bundle\"\n\
         printf '%s\\n' '{PLANTED}' > \"$artifacts/first-failure.claim\"\nexit 1"
    )
}

/// Files, under `control/` and with no pen, a failure of the run of
/// `session` that kept the claim `key` and no input: the first failure
/// of a key has the rerun `not run`.
fn claimed(session: &Session<'_>, key: &str) -> Filed {
    left(session, "probe", &[("first-failure.claim", key)]);
    let run = session.held_run().unwrap();
    let failure = Failure::new("planted", &[], &run, OsStr::new("probe")).unwrap();
    let base = Base {
        dir: &control(&session.plan.root),
        path: &session.plan.root.join("control"),
    };
    session
        .intake(&base, &session.origin(), &failure, None)
        .unwrap()
}

fn control(root: &Path) -> HeldDir {
    let control = root.join("control");
    std::fs::create_dir_all(&control).unwrap();
    HeldDir::open(&control).unwrap()
}

fn judged_as(root: &Path, rerun: &str) -> String {
    let control = root.join("control");
    let stored = control.join("failures").join(id(PLANTED));
    let mut record = json(&stored.join("record.json"));
    record["rerun"] = json!(rerun);
    record["input_sha256"] = json!(PLANTED_SHA256);
    std::fs::write(stored.join("record.json"), record.to_string()).unwrap();
    std::fs::write(stored.join("input"), "the planted input").unwrap();
    let row = line(&id(PLANTED), &record);
    std::fs::write(control.join("findings.jsonl"), &row).unwrap();
    row
}

/// The control counts and the alarm `fuzz.json` under `root` holds.
fn controls(root: &Path) -> (u64, u64, bool) {
    let record = read(root).unwrap().unwrap();
    (record.control.caught, record.control.missed, record.alarm)
}

/// An artifact directory `name` under the run of `session` that holds
/// each `(file, bytes)` of `files`.
fn left(session: &Session<'_>, name: &str, files: &[(&str, &str)]) -> PathBuf {
    left_at(&session.directory.join(name), files)
}

fn left_at(artifacts: &Path, files: &[(&str, &str)]) -> PathBuf {
    std::fs::create_dir_all(artifacts).unwrap();
    for (file, bytes) in files {
        std::fs::write(artifacts.join(file), bytes).unwrap();
    }
    artifacts.to_owned()
}

/// Files the artifact directory `artifacts` under the root of `session`
/// with no pen, so no rerun runs.
fn filed(session: &Session<'_>, artifacts: &Path) -> Result<Filed, Error> {
    assert_eq!(artifacts.parent(), Some(session.directory.as_path()));
    let (run, arguments) = (session.held_run()?, ["--fuzz".into()]);
    let name = artifacts.file_name().unwrap();
    let failure = Failure::new("campaign", &arguments, &run, name)?;
    session.intake(&session.base(), &session.origin(), &failure, None)
}

fn deadline() -> impl FnMut(crate::step::Step) {
    let mut left = 10_000;
    move |_| {
        left -= 1;
        assert!(left > 0, "the drain passed its deadline of 10,000 steps");
    }
}

fn held_at(path: &Path) -> HeldDir {
    HeldDir::open(path).unwrap()
}

fn discarded_alone(
    base: &Path,
    artifacts: &Path,
    owned: &[&Path],
    bytes: Option<&[u8]>,
) -> Result<(), Error> {
    let mut discards = Discards::default();
    let (base, beside) = (held_at(base), held_at(artifacts.parent().unwrap()));
    let name = artifacts.file_name().unwrap();
    let failure = Failure::new("campaign", &[], &beside, name)?;
    let mut hold = Hold::under(&base, 0, &mut discards);
    let standing = |file: &Path| {
        let name = file.file_name().unwrap();
        let opened = failure.artifacts.opened(name).ok().flatten();
        (name.to_owned(), opened.map(|file| file.identity()))
    };
    let owned: Vec<_> = owned.iter().map(|file| standing(file)).collect();
    discarded(&base, &failure, &owned, bytes, &mut hold)
}

/// The lines of `findings.jsonl` under `base`.
fn findings(base: &Path) -> Vec<Value> {
    std::fs::read_to_string(base.join("findings.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The count `fuzz.json` under `root` holds for `key`.
fn count(root: &Path, key: &str) -> Option<u64> {
    read(root).unwrap().unwrap().keys.get(key).copied()
}

fn known(base: &HeldDir, key: &str) -> Result<bool, Error> {
    super::stored(base, key).map(|stored| stored.is_some())
}

pub(super) fn reported(error: &str, frames: &[&str]) -> String {
    let trace = |frames: &[&str]| -> String {
        let lines = frames.iter().enumerate();
        lines
            .map(|(number, frame)| format!("    #{number} 0xaaaae43c{number:04x} {frame}\n"))
            .collect()
    };
    let allocated = [
        "in malloc (/worker+0x1b89658) (BuildId: dcb18639)",
        "in kestrike::elsewhere::allocated /src/elsewhere.rs:604:21",
    ];
    format!(
        "INFO: Seed: 3093582233\n==160606==ERROR: {error}\nREAD of size 1 at 0xfc1f86414499 \
         thread T0\n{}\n0xfc1f86414499 is located 1 bytes after 8-byte region\nallocated by \
         thread T0 here:\n{}\nSUMMARY: AddressSanitizer\n==160606==ABORTING\nMS: 0 ; base unit: \
         adc83b19\nartifact_prefix='./'; Test unit written to ./crash-b567\nBase64: UEw=\n",
        trace(frames),
        trace(&allocated),
    )
}

/// Claims a root and starts a run with a passing worker. `session!`
/// acquires the [`processes`] guard before creating the root because the
/// seed writer inherits the test process's descriptors until exec.
macro_rules! session {
    ($case:ident, $plan:ident, $worker:ident, $session:ident) => {
        session!($case, $plan, $worker, $session, locked);
    };
    ($case:ident, $plan:ident, $worker:ident, $session:ident, $locked:ident) => {
        let _processes = processes();
        let $case = Case::new();
        let $plan = plan(&$case, 1);
        let $worker = worker(&$case, "worker.sh", PASSING, COPYING);
        let $locked = claim(&$plan.root).unwrap();
        let $session = started(&$plan, &$worker, PEN, &$locked).unwrap();
    };
}

/// A failed worker has exactly one key, the first that applies: its
/// claim without the trailing newline, cut at the key bound; an input
/// kept without a claim; the kind of file libFuzzer wrote, or `other
/// artifact` for another prefix; a kill at a bound; a kill for memory;
/// else an end without an input. An ending that left an input is never
/// keyed as one without, whatever the kill flags say.
#[test]
fn a_failed_worker_has_the_first_key_that_applies() {
    session!(case, plan, worker, session);
    let key = |files: &[(&str, &str)], killed, memory| {
        let artifacts = left(&session, "probe", files);
        let found = evidence(&held_at(&artifacts), &BTreeSet::new(), killed, memory).unwrap();
        std::fs::remove_dir_all(&artifacts).unwrap();
        (found.key, found.input)
    };
    let long = "x".repeat(300);
    let claimed = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
        ("crash-0", "c"),
    ];
    assert_eq!(
        key(&claimed, true, true),
        ("a claim".into(), Some("first-failure.input".into()))
    );
    assert_eq!(
        key(&[("first-failure.claim", &long)], false, false).0,
        "x".repeat(256)
    );
    let unclaimed = [("first-failure.input", "i"), ("timeout-0", "t")];
    assert_eq!(
        key(&unclaimed, true, true),
        (
            "worker: input without a claim".into(),
            Some("first-failure.input".into())
        )
    );
    for (file, expected) in [
        ("timeout-ab", "libfuzzer: timeout"),
        ("oom-ab", "libfuzzer: oom"),
        ("crash-ab", "libfuzzer: crash"),
        ("leak-ab", "libfuzzer: leak"),
        ("other-ab", "libfuzzer: other artifact"),
    ] {
        assert_eq!(
            key(&[(file, "i"), ("slow-unit-0", "s")], true, true),
            (expected.into(), Some(file.into()))
        );
    }
    // A `slow-unit-` file records a completed input.
    let slow = [("slow-unit-0", "s")];
    assert_eq!(
        key(&slow, true, true),
        ("worker: killed at a bound".into(), None)
    );
    assert_eq!(
        key(&slow, false, true),
        ("worker: out of memory".into(), None)
    );
    assert_eq!(
        key(&slow, false, false),
        ("worker: ended without an input".into(), None)
    );
    let slow = [("slow-unit-0", "s"), ("timeout-9", "t"), ("crash-5", "c")];
    assert_eq!(
        key(&slow, false, false),
        ("libfuzzer: timeout".into(), Some("timeout-9".into()))
    );
    assert_eq!(
        key(&[], true, true),
        ("worker: killed at a bound".into(), None)
    );
    assert_eq!(
        key(&[], false, true),
        ("worker: out of memory".into(), None)
    );
    assert_eq!(
        key(&[], false, false),
        ("worker: ended without an input".into(), None)
    );
}

/// Intake removes a directory's files with the file its key rests on
/// last, so a removal a kill cut leaves a directory with the same key:
/// the claim after the input, the input after every other file, and the
/// file libFuzzer wrote for the failing input after its other files.
#[test]
fn the_file_a_key_rests_on_is_removed_last() {
    session!(case, plan, worker, session);
    let order = |files: &[(&str, &str)]| {
        let artifacts = left(&session, "probe", files);
        let found = evidence(&held_at(&artifacts), &BTreeSet::new(), false, false).unwrap();
        std::fs::remove_dir_all(&artifacts).unwrap();
        found.files
    };
    let kept = [
        "first-failure.bundle",
        "first-failure.input",
        "first-failure.claim",
    ];
    assert_eq!(
        order(&[("first-failure.claim", "c"), ("crash-0", "x")])[..1],
        ["crash-0"]
    );
    assert_eq!(order(&[("first-failure.claim", "c")]), kept);
    assert_eq!(
        order(&[("slow-unit-0", "s"), ("timeout-9", "t"), ("crash-5", "c")])[..3],
        ["slow-unit-0", "crash-5", "timeout-9"]
    );
}

/// A filing removes the worker's files in the order of `Evidence::files`.
/// The observer replaces the kept input with a directory at the first
/// check of the removals, so the input's check fails: the filing returns
/// `Error::Held` with the libFuzzer copy removed and the claim in place.
#[test]
fn a_removal_cut_at_the_input_has_removed_its_copy_and_keeps_the_claim() {
    use crate::step::Step;
    let files = [
        ("crash-0", "i"),
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let last = {
        session!(case, plan, worker, session);
        let artifacts = left(&session, "w0", &files);
        let (filed, reached) = crate::store::fixture::scripted([], || filed(&session, &artifacts));
        filed.expect("the filing returns").unwrap();
        assert!(names(&artifacts).is_empty());
        let removals = reached.len() - 12;
        let checks = [Step::Open, Step::Stat, Step::Unlink, Step::Stat].repeat(3);
        assert_eq!(reached[removals..], checks, "the three removals' checks");
        removals
    };
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &files);
    let (mut step, input) = (0, artifacts.join("first-failure.input"));
    let observe = move |_| {
        if step == last {
            std::fs::remove_file(&input).unwrap();
            std::fs::create_dir(&input).unwrap();
        }
        step += 1;
    };
    let cut = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(matches!(cut, Err(Error::Held(_))), "{cut:?}");
    assert_eq!(
        names(&artifacts),
        ["first-failure.claim", "first-failure.input"]
    );
    assert!(artifacts.join("first-failure.input").is_dir());
    assert_eq!(count(&plan.root, "a claim"), Some(1));
}

/// Two bundles have one digest when they differ only in diagnostic and
/// checkpoint records, which carry a run's timings, and another when a
/// semantic record or the bytes after the last whole record differ.
#[test]
fn a_bundles_digest_passes_over_diagnostics_and_checkpoints() {
    let record = |tag: u8, fill: u8| {
        let mut record = [fill; 48];
        record[0] = tag;
        record
    };
    let bundle = |records: &[[u8; 48]], rest: &[u8]| [records.concat(), rest.to_vec()].concat();
    let first = bundle(
        &[record(1, 0), record(10, 1), record(8, 2), record(9, 3)],
        b"",
    );
    let timed = bundle(
        &[record(1, 0), record(10, 7), record(8, 2), record(9, 8)],
        b"",
    );
    assert_eq!(semantic(&first), semantic(&timed));
    let changed = bundle(
        &[record(1, 0), record(10, 1), record(8, 4), record(9, 3)],
        b"",
    );
    assert_ne!(semantic(&first), semantic(&changed));
    let cut = bundle(&[record(1, 0), record(10, 1), record(8, 2)], b"\x09rest");
    assert_ne!(semantic(&first), semantic(&cut));
    assert_ne!(
        semantic(&cut),
        semantic(&bundle(&[record(1, 0), record(8, 2)], b"\x09tail"))
    );
}

/// Two failures with one claim are one finding: one directory, one line
/// and a count of 2, and the second leaves no artifact file.
#[test]
fn two_failures_with_one_claim_are_one_line_and_a_count_of_two() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "one claim\n"),
    ];
    for (name, rerun) in [("w0", Some("not run")), ("w1", None)] {
        let artifacts = left(&session, name, &files);
        let filed = filed(&session, &artifacts).unwrap();
        assert_eq!((filed.key.as_str(), filed.rerun), ("one claim", rerun));
        assert!(names(&artifacts).is_empty());
    }
    assert_eq!(names(&plan.root.join("failures")), [id("one claim")]);
    let lines = findings(&plan.root);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["key"], "one claim");
    assert_eq!(
        lines[0]["directory"],
        format!("failures/{}", id("one claim"))
    );
    assert_eq!(count(&plan.root, "one claim"), Some(2));
}

/// Concurrent filings of the same key must agree on which filing is
/// first. With one key slot left, exactly one distinct key gets the
/// slot; filings for the remaining keys count toward `OTHER`.
#[test]
fn failures_filed_at_once_keep_one_line_per_key_and_the_key_bound() {
    session!(case, plan, worker, session);
    let at_once = |claims: &[String]| {
        let left: Vec<PathBuf> = claims
            .iter()
            .enumerate()
            .map(|(number, claim)| {
                let files = [
                    ("first-failure.input", "i"),
                    ("first-failure.claim", claim.as_str()),
                ];
                left(&session, &format!("w{number}"), &files)
            })
            .collect();
        std::thread::scope(|scope| {
            let threads: Vec<_> = left
                .iter()
                .map(|artifacts| scope.spawn(|| filed(&session, artifacts).unwrap()))
                .collect();
            let filed = threads.into_iter().map(|thread| thread.join().unwrap());
            filed.collect::<Vec<Filed>>()
        })
    };
    let equal = at_once(&vec!["one claim\n".to_owned(); 8]);
    let first = equal.iter().filter(|filed| filed.rerun.is_some()).count();
    assert_eq!(first, 1);
    assert_eq!(names(&plan.root.join("failures")), [id("one claim")]);
    assert_eq!(findings(&plan.root).len(), 1);
    assert_eq!(count(&plan.root, "one claim"), Some(8));

    for number in 0..KEYS - 2 {
        let mut filing = session.filing.lock().unwrap();
        filing.record.keys.insert(format!("key {number}"), 1);
    }
    let claims: Vec<String> = (0..4).map(|number| format!("new {number}\n")).collect();
    let named = at_once(&claims);
    let named = named.iter().filter(|filed| filed.key != OTHER).count();
    assert_eq!(named, 1);
    assert_eq!(count(&plan.root, OTHER), Some(3));
    assert_eq!(findings(&plan.root).len(), 3);
    assert_eq!(session.stop.get(), Some(&"key table full"));
}

/// A finding's directory holds the input, the claim, the bundle, the end
/// of the worker's output and a record that names the run, the build
/// digest and the archive build record's revision, toolchain, cargo,
/// environment, `dirty` and `untracked`. The environment here is the
/// fixture record's, which holds a variable this process's environment
/// lacks, so a record read from the host's environment would differ.
#[test]
fn a_finding_holds_its_evidence_and_names_the_archives_build() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let mut worker = worker(&case, "worker.sh", PASSING, COPYING);
    let text = |text: &str| Text::new(text).unwrap();
    worker
        .provenance
        .environment
        .insert(text("FIXTURE_FLAGS"), text("-Zfixture"));
    assert!(std::env::var_os("FIXTURE_FLAGS").is_none());
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
        ("first-failure.bundle", "the bundle"),
    ];
    let artifacts = left(&session, "w0", &files);
    std::fs::write(
        session.directory.join("w0.stderr"),
        "the worker's last words\n",
    )
    .unwrap();
    filed(&session, &artifacts).unwrap();
    let directory = plan.root.join("failures").join(id("a claim"));
    let file = |name: &str| std::fs::read_to_string(directory.join(name)).unwrap();
    assert_eq!(file("input"), "the input");
    assert_eq!(file("claim"), "a claim\n");
    assert_eq!(file("bundle"), "the bundle");
    assert_eq!(file("stderr.tail"), "the worker's last words\n");
    let record = json(&directory.join("record.json"));
    let provenance = &worker.provenance;
    assert_eq!(record["key"], "a claim");
    assert_eq!(record["run"], 0);
    assert_eq!(record["build"], worker.build.as_str());
    assert_eq!(record["revision"], provenance.revision.as_str());
    assert_eq!(record["toolchain"], provenance.toolchain.as_str());
    assert_eq!(record["cargo"], provenance.cargo.as_str());
    assert_eq!(record["environment"], json!({"FIXTURE_FLAGS": "-Zfixture"}));
    assert_eq!(
        (&record["dirty"], &record["untracked"]),
        (&json!(true), &json!(2))
    );
    assert_eq!(record["worker"], json!(["--fuzz"]));
    assert_eq!(record["rerun"], "not run");
    let rerun: Vec<&str> = record["rerun_arguments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|word| word.as_str().unwrap())
        .collect();
    let (rerun_dir, input) = (directory.join("rerun"), directory.join("input"));
    assert_eq!(
        rerun,
        [
            "--fuzz",
            "campaign",
            "--artifacts",
            rerun_dir.to_str().unwrap(),
            "--",
            input.to_str().unwrap()
        ]
    );
}

/// After intake no corpus file has the failing input's bytes, in the
/// corpus and in a merge's new corpus, and files with other bytes stay.
#[test]
fn the_failing_input_leaves_the_corpus() {
    session!(case, plan, worker, session);
    std::fs::create_dir(plan.root.join("corpus.new")).unwrap();
    for (file, bytes) in [
        ("corpus/same", "the input"),
        ("corpus/longer", "the input."),
        ("corpus/other", "the 1nput"),
        ("corpus.new/same", "the input"),
        ("corpus.new/other", "another"),
    ] {
        std::fs::write(plan.root.join(file), bytes).unwrap();
    }
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    assert_eq!(names(&plan.root.join("corpus")), ["longer", "other"]);
    assert_eq!(names(&plan.root.join("corpus.new")), ["other"]);
    let repeat = [
        ("first-failure.input", "a repeat"),
        ("first-failure.claim", "a claim\n"),
    ];
    std::fs::write(plan.root.join("corpus/again"), "a repeat").unwrap();
    let filed = filed(&session, &left(&session, "w1", &repeat)).unwrap();
    assert_eq!(filed.rerun, None);
    assert_eq!(names(&plan.root.join("corpus")), ["longer", "other"]);
}

#[test]
fn a_slow_unit_file_alone_is_no_failures_file() {
    session!(case, plan, worker, session);
    for (file, expected) in [
        ("first-failure.claim", true),
        ("first-failure.input", true),
        ("crash-0", true),
        ("leak-0", true),
        ("slow-unit-0", false),
    ] {
        let artifacts = left(&session, file, &[(file, "bytes")]);
        assert_eq!(
            super::failing(&held_at(&artifacts), &BTreeSet::new()).unwrap(),
            expected,
            "{file}"
        );
    }
    assert!(!super::failing(&held_at(&left(&session, "empty", &[])), &BTreeSet::new()).unwrap());
}

/// The first failure is stored before anything is removed: when the
/// count cannot be stored, as a process killed there would leave it, the
/// directory holds the input, the claim and the bundle, the line is
/// written, and the worker's files and the corpus copy are all still
/// there. `fuzz.json` is a directory here, so its replacement fails.
#[test]
fn a_failure_is_stored_before_its_files_are_removed() {
    session!(case, plan, worker, session);
    std::fs::write(plan.root.join("corpus/same"), "the input").unwrap();
    let files = [
        ("first-failure.bundle", "the bundle"),
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    std::fs::remove_file(plan.root.join("fuzz.json")).unwrap();
    std::fs::create_dir(plan.root.join("fuzz.json")).unwrap();
    let filed = filed(&session, &artifacts);
    assert!(matches!(filed, Err(Error::Held(_))), "{filed:?}");
    let directory = plan.root.join("failures").join(id("a claim"));
    for name in ["input", "claim", "bundle", "record.json"] {
        assert!(directory.join(name).is_file(), "{name}");
    }
    assert_eq!(findings(&plan.root).len(), 1);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    assert_eq!(names(&plan.root.join("corpus")), ["same"]);
}

/// A corpus that intake cannot list may still hold the failing input, so
/// the intake is held with the worker's files kept for the next start.
/// `corpus` is a regular file here, so its listing fails; `corpus.new`,
/// which only a merge creates, is absent and passed over.
#[test]
fn a_corpus_that_cannot_be_listed_holds_intake_with_the_workers_files_kept() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    std::fs::remove_dir(plan.root.join("corpus")).unwrap();
    std::fs::write(plan.root.join("corpus"), "no directory").unwrap();
    let filed = filed(&session, &artifacts);
    assert!(matches!(filed, Err(Error::Held(_))), "{filed:?}");
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

#[test]
fn a_corpus_entry_whose_status_query_reports_no_file_holds_intake() {
    use crate::step::{Outcome, Step};
    let case = Case::new();
    let discard = |leg: &str, at: Option<usize>| {
        let (base, artifacts) = (case.root.join(leg), case.root.join(leg).join("artifacts"));
        std::fs::create_dir_all(base.join("corpus")).unwrap();
        std::fs::create_dir(&artifacts).unwrap();
        std::fs::write(base.join("corpus/same"), "the input").unwrap();
        let input = artifacts.join("first-failure.input");
        std::fs::write(&input, "the input").unwrap();
        let at = at.map(|at| (at, Outcome::Errno(libc::ENOENT)));
        let (discarded, reached) = crate::store::fixture::scripted(at, || {
            discarded_alone(&base, &artifacts, &[input.as_path()], Some(b"the input"))
        });
        let kept = (base.join("corpus/same").exists(), input.exists());
        (discarded.expect("the discard returns"), reached, kept)
    };
    let (discarded, reached, kept) = discard("read", None);
    discarded.expect("an entry with the input's bytes is discarded");
    assert_eq!(
        kept,
        (false, false),
        "the entry or the worker's input stays"
    );
    let read = reached.iter().position(|step| *step == Step::Read);
    let read = read.expect("the entry's bytes are read");
    assert_eq!(
        reached[read - 2..=read],
        [Step::Open, Step::Stat, Step::Read]
    );
    let (opened, _, kept) = discard("open", Some(read - 2));
    assert!(
        opened.is_ok(),
        "the open's ENOENT reads as no file: {opened:?}"
    );
    assert_eq!(
        kept,
        (true, false),
        "an entry that read as no file is removed"
    );
    let (status, _, kept) = discard("status", Some(read - 1));
    assert!(
        matches!(&status, Err(Error::Unreadable(error)) if crate::store::fixture::vanished(error)),
        "the status query's ENOENT holds intake: {status:?}"
    );
    assert_eq!(
        kept,
        (true, true),
        "the held intake removes the entry or the worker's input"
    );
}

/// A corpus entry that intake cannot read may be the failing input, so
/// the intake is held with the worker's files kept. The entry here is a
/// directory, which no worker puts in a corpus.
#[test]
fn a_corpus_entry_that_cannot_be_read_holds_intake_with_the_workers_files_kept() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    std::fs::create_dir(plan.root.join("corpus/entry")).unwrap();
    let filed = filed(&session, &artifacts);
    assert!(matches!(filed, Err(Error::Unreadable(_))), "{filed:?}");
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

/// Each rename of a new key's storage is followed by the sync of the
/// directory that holds the renamed entry: the four files staged for the
/// key, the rename that gives its directory its name, and `fuzz.json`.
/// So the directory's name outlasts a power loss before the line that
/// names it is appended.
#[test]
fn each_rename_of_a_new_keys_storage_is_followed_by_its_directorys_sync() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let prior = crate::step::install(Some(crate::step::Script::default()));
    let filed = filed(&session, &artifacts);
    let reached = crate::step::install(prior).unwrap().reached;
    filed.unwrap();
    let renames: Vec<usize> = (0..reached.len())
        .filter(|&at| reached[at] == Step::Rename)
        .collect();
    assert_eq!(renames.len(), 6);
    for at in renames {
        let next = reached[at + 1..].iter().find(|step| **step != Step::Check);
        assert_eq!(next, Some(&Step::Sync), "{at}");
    }
}

/// A kill at each point of a new key's storage leaves exactly one
/// complete line per key after the next start. A kill between the
/// directory's rename and the append leaves a directory with no line,
/// which gains its line; a kill during the append leaves a line without
/// its newline, which is cut; a kill between the append and the count
/// leaves a key with no count, which gets the count 1. After each, the
/// same worker files taken in again are a repeat that adds no line. A
/// kill during a rerun leaves a staged directory, which a start passes
/// over and the key's next intake replaces, stale rerun files included.
#[test]
fn a_kill_at_each_point_of_storage_leaves_one_line_per_key() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "a claim\n"),
    ];
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let list = plan.root.join("findings.jsonl");
    let line = std::fs::read_to_string(&list).unwrap();
    let uncounted = || {
        let mut record = read(&plan.root).unwrap().unwrap();
        record.keys.clear();
        super::super::store(locked.dir(), &record).unwrap();
    };
    for (kill, torn) in [
        ("no line", ""),
        ("torn line", &line[..line.len() / 2]),
        ("no count", &line),
    ] {
        std::fs::write(&list, torn).unwrap();
        uncounted();
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        assert_eq!(std::fs::read_to_string(&list).unwrap(), line, "{kill}");
        assert_eq!(count(&plan.root, "a claim"), Some(1), "{kill}");
        filed(&session, &left(&session, "w0", &files)).unwrap();
        assert_eq!(std::fs::read_to_string(&list).unwrap(), line, "{kill}");
        assert_eq!(count(&plan.root, "a claim"), Some(2), "{kill}");
    }
    let staged = plan
        .root
        .join("failures")
        .join(format!("{}.tmp", id("staged")));
    std::fs::create_dir_all(staged.join("rerun")).unwrap();
    std::fs::write(staged.join("rerun/first-failure.claim"), "stale").unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    assert_eq!(std::fs::read_to_string(&list).unwrap(), line);
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "staged\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    assert!(!staged.exists());
    assert!(names(&plan.root.join("failures").join(id("staged")).join("rerun")).is_empty());
}

/// A root keys 256 keys, each under its own name. The first failure
/// with a new key past them is counted under `other` and stored with a directory, a line and its
/// whole claim, and it stops the run. A later one is counted and its
/// files stay. The next start is held before it takes in a file, takes a
/// number or prunes a run directory: every file of the root reads as it
/// did.
#[test]
fn the_257th_key_is_stored_under_other_and_pauses_the_root() {
    session!(case, plan, worker, session, locked);
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "the first\n"),
    ];
    let first = |name: &str| filed(&session, &left(&session, name, &files)).unwrap().key;
    assert_eq!(first("w8"), "the first");
    for number in 0..KEYS - 2 {
        let mut filing = session.filing.lock().unwrap();
        filing.record.keys.insert(format!("key {number}"), 1);
    }
    // The 256th key keeps its own name, and so does a repeat of a stored
    // key on the full table.
    let last = [
        ("first-failure.input", "j"),
        ("first-failure.claim", "the 256th\n"),
    ];
    let last = filed(&session, &left(&session, "w9", &last)).unwrap();
    assert_eq!((last.key.as_str(), session.stop.get()), ("the 256th", None));
    assert_eq!(
        (first("w8").as_str(), session.stop.get()),
        ("the first", None)
    );
    let claim_of = |name: &str| format!("the claim of {name}\n");
    let files = |name: &str| {
        let claim = claim_of(name);
        left(
            &session,
            name,
            &[
                ("first-failure.input", name),
                ("first-failure.claim", &claim),
            ],
        )
    };
    let first = files("w0");
    let stored = filed(&session, &first).unwrap();
    assert_eq!(
        (stored.key.as_str(), stored.rerun),
        (OTHER, Some("not run"))
    );
    assert_eq!(session.stop.get(), Some(&"key table full"));
    let directory = plan.root.join("failures").join(id(OTHER));
    assert_eq!(
        std::fs::read_to_string(directory.join("claim")).unwrap(),
        claim_of("w0")
    );
    assert_eq!(findings(&plan.root)[2]["key"], OTHER);
    assert!(names(&first).is_empty());
    let second = files("w1");
    assert_eq!(filed(&session, &second).unwrap().rerun, None);
    assert_eq!(count(&plan.root, OTHER), Some(2));
    assert_eq!(
        names(&second),
        ["first-failure.claim", "first-failure.input"]
    );
    assert_eq!(findings(&plan.root).len(), 3);
    drop(session);
    let before = snapshot(&plan.root);
    let next = opened(&plan, &worker, PEN, &locked);
    assert!(
        matches!(&next, Err(Error::Held(reason)) if reason.contains("256 keys")),
        "{:?}",
        next.as_ref().err()
    );
    let unfiled = "; directories that still hold failure files: runs/0/w1";
    assert!(
        matches!(&next, Err(Error::Held(reason)) if reason.ends_with(unfiled)),
        "{:?}",
        next.as_ref().err()
    );
    assert_eq!(snapshot(&plan.root), before);
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_worker_that_the_stop_of_a_full_key_table_ended_is_taken_in_with_its_failure() {
    let _processes = processes();
    let host = Delegation::new("intake-full-stop");
    let case = Case::new();
    let mut plan = plan(&case, 2);
    plan.seconds = 30;
    let fuzz = format!(
        "case $artifacts in\n\
         */w1) printf j > \"$artifacts/first-failure.input\"\n\
         printf '%s\\n' 'the claim of w1' > \"$artifacts/first-failure.claim\"\n\
         while :; do sleep 0.05; done;;\n\
         */w0) while [ ! -e w1/first-failure.claim ]; do sleep 0.05; done\n{};;\n\
         esac\n{PASSING}",
        failing("i", "the claim of w0")
    );
    let worker = worker(&case, "worker.sh", &fuzz, COPYING);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let full = (0..KEYS).map(|key| (format!("key {key}"), 1));
    session.filing.lock().unwrap().record.keys.extend(full);
    let ran = session.fuzzed(&host.root()).unwrap();
    assert_eq!(ran.ending, "key table full");
    let ended = |output: &str| {
        let ended = ran.workers.iter().find(|ended| ended.output == output);
        let ended = ended.unwrap_or_else(|| panic!("no {output}"));
        let filed = ended.filed.as_ref();
        (
            ended.stopped,
            filed.map(|filed| (filed.key.as_str(), filed.rerun)),
        )
    };
    assert_eq!(
        ended("w0.stderr"),
        (false, Some((OTHER, Some("unreproduced"))))
    );
    assert_eq!(ended("w1.stderr"), (true, Some((OTHER, None))));
    assert_eq!(count(&plan.root, OTHER), Some(2));
    assert_eq!(
        names(&session.directory.join("w1")),
        ["first-failure.claim", "first-failure.input"]
    );
    assert_eq!(findings(&plan.root).len(), 1);
}

/// A run killed between a worker's failure and its intake leaves the
/// worker's files, and the next start files them as a finding of the
/// killed run before it takes its number. A directory that holds only a
/// file libFuzzer wrote for another cause, as a slow input of a worker
/// that passed leaves, is no failure and stays, and so does an empty
/// directory with its worker's output file. With the same
/// build the record names the build's revision. With another build the
/// current archive cannot rerun the failure, so the finding has `not
/// run`, the killed run's build digest and no build-record field.
#[test]
fn a_killed_runs_failure_files_are_filed_at_the_next_start() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let mut newer = worker_with(&case, "newer.sh", PASSING, COPYING, "exit 0");
    newer.build = Text::new(&"c".repeat(64)).unwrap();
    let locked = claim(&plan.root).unwrap();
    let files =
        |claim: &'static str| [("first-failure.input", "i"), ("first-failure.claim", claim)];
    let killed = started(&plan, &worker, PEN, &locked).unwrap();
    left(&killed, "w0", &files("same build\n"));
    left(&killed, "merge", &files("in the merge\n"));
    left(&killed, "w1", &[("slow-unit-0", "s")]);
    left(&killed, "w0.keep", &files("a copy\n"));
    left(&killed, "w2", &[("leak-0", "the leak")]);
    left(
        &killed,
        "w3",
        &[("first-failure.claim", "worker: ended without an input\n")],
    );
    let outside = case.root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("first-failure.claim"), "outside\n").unwrap();
    std::os::unix::fs::symlink(&outside, killed.directory.join("w4")).unwrap();
    left(&killed, "w5", &[]);
    std::fs::write(killed.directory.join("w5.stderr"), "exit 1").unwrap();
    drop(killed);
    let next = started(&plan, &worker, PEN, &locked).unwrap();
    assert!(names(&plan.root.join("runs/0/w5")).is_empty());
    assert!(plan.root.join("runs/0/w5.stderr").is_file());
    assert_eq!(count(&plan.root, "worker: ended without an input"), None);
    let record = |key: &str| json(&plan.root.join("failures").join(id(key)).join("record.json"));
    let leak = plan.root.join("failures").join(id("libfuzzer: leak"));
    assert_eq!(std::fs::read(leak.join("input")).unwrap(), b"the leak");
    assert_eq!(record("claim: worker: ended without an input")["run"], 0);
    assert_eq!(names(&outside), ["first-failure.claim"]);
    assert!(!plan.root.join("failures").join(id("outside")).exists());
    for key in ["same build", "in the merge"] {
        assert_eq!(record(key)["run"], 0, "{key}");
        assert_eq!(record(key)["build"], worker.build.as_str(), "{key}");
        assert_eq!(
            record(key)["revision"],
            worker.provenance.revision.as_str(),
            "{key}"
        );
    }
    left(&next, "w0", &files("another build\n"));
    drop(next);
    started(&plan, &newer, PEN, &locked).unwrap();
    let record = record("another build");
    assert_eq!(record["run"], 1);
    assert_eq!(record["build"], worker.build.as_str());
    assert_eq!(record["rerun"], "not run");
    for field in [
        "revision",
        "toolchain",
        "cargo",
        "environment",
        "dirty",
        "untracked",
    ] {
        assert!(record.get(field).is_none(), "{field}");
    }
    assert_eq!(findings(&plan.root).len(), 5);
    assert_eq!(names(&plan.root.join("runs/0/w1")), ["slow-unit-0"]);
    assert_eq!(names(&plan.root.join("runs/0/w0.keep")).len(), 2);
}

/// A control is caught only when its failure is the planted violation,
/// its rerun reproduced it, and its directory and line are stored under
/// the control's base. A directory or a list whose state cannot be read
/// is an error. Intake under the control's base sets no stop, also for a
/// claim with the text `other`, whose key is `claim: other`, and keeps
/// the root's records as they are.
#[test]
fn a_control_is_caught_only_by_the_planted_claim_reproduced_and_stored() {
    session!(case, plan, worker, session);
    let base = plan.root.join("control");
    let control = control(&plan.root);
    let filed = |key: &str, rerun| Filed {
        key: key.to_owned(),
        rerun,
        cut: false,
        kept: false,
    };
    // A claim that shares the prefix `planted: ` and is another one.
    let near = "planted: infrastructure defect";
    for (claim, key) in [
        (PLANTED, PLANTED),
        ("another claim", "another claim"),
        (near, near),
        (OTHER, "claim: other"),
    ] {
        let stored = claimed(&session, claim);
        assert_eq!((stored.key.as_str(), stored.cut), (key, false));
        assert_eq!(session.stop.get(), None, "{claim}");
    }
    let caught = |filed: &Filed| caught(&control, filed).unwrap();
    let (record, list) = (
        base.join("failures").join(id(PLANTED)).join("record.json"),
        base.join("findings.jsonl"),
    );
    let verdict = |rerun: &str| {
        let mut stored = json(&record);
        stored["rerun"] = json!(rerun);
        std::fs::write(&record, stored.to_string()).unwrap();
    };
    verdict("reproduced");
    assert!(!caught(&filed(PLANTED, Some("reproduced"))));
    let rows = std::fs::read_to_string(&list).unwrap();
    let rows = rows.replace(r#""rerun":"not run""#, r#""rerun":"reproduced""#);
    std::fs::write(&list, rows).unwrap();
    let input = record.with_file_name("input");
    let unkept = super::caught(&control, &filed(PLANTED, Some("reproduced")));
    assert!(
        matches!(&unkept, Err(Error::Held(reason)) if reason.contains("input is no regular file")),
        "{unkept:?}"
    );
    std::fs::write(&input, "the planted input").unwrap();
    let staged = |digest: Option<&str>| {
        let mut stored = json(&record);
        match digest {
            Some(digest) => stored["input_sha256"] = json!(digest),
            None => drop(stored.as_object_mut().unwrap().remove("input_sha256")),
        }
        let row = line(&id(PLANTED), &stored);
        std::fs::write(&record, stored.to_string()).unwrap();
        std::fs::write(&list, row).unwrap();
    };
    staged(Some(PLANTED_SHA256));
    assert!(caught(&filed(PLANTED, Some("reproduced"))));
    std::fs::write(&input, "THE PLANTED INPUT").unwrap();
    let changed = super::caught(&control, &filed(PLANTED, Some("reproduced")));
    assert!(
        matches!(&changed, Err(Error::Held(reason)) if reason.contains("input holds other bytes")),
        "{changed:?}"
    );
    staged(None);
    let unnamed = super::caught(&control, &filed(PLANTED, Some("reproduced")));
    assert!(
        matches!(&unnamed, Err(Error::Held(reason)) if reason.contains("names no input_sha256")),
        "{unnamed:?}"
    );
    std::fs::write(&input, "the planted input").unwrap();
    staged(Some(PLANTED_SHA256));
    assert!(caught(&filed(PLANTED, Some("reproduced"))));
    verdict("diverged");
    let differs = super::caught(&control, &filed(PLANTED, Some("reproduced")));
    assert!(
        matches!(&differs, Err(Error::Held(reason)) if reason.contains("another rerun")),
        "{differs:?}"
    );
    verdict("reproduced");
    for rerun in [
        Some("unreproduced"),
        Some("diverged"),
        Some("not run"),
        None,
    ] {
        assert!(!caught(&filed(PLANTED, rerun)), "{rerun:?}");
    }
    for key in ["another claim", near] {
        assert!(known(&control, key).unwrap());
        assert!(!caught(&filed(key, Some("reproduced"))), "{key}");
    }
    let unstored = format!("{PLANTED} elsewhere");
    assert!(!caught(&filed(&unstored, Some("reproduced"))));
    // The line alone, its directory moved away, is no stored control.
    let (directory, aside) = (
        base.join("failures").join(id(PLANTED)),
        case.root.join("aside"),
    );
    std::fs::rename(&directory, &aside).unwrap();
    assert!(!caught(&filed(PLANTED, Some("reproduced"))));
    std::fs::rename(&aside, &directory).unwrap();
    assert!(caught(&filed(PLANTED, Some("reproduced"))));
    // The directory alone, its line gone, is none either.
    let list = base.join("findings.jsonl");
    std::fs::write(&list, "").unwrap();
    assert!(!caught(&filed(PLANTED, Some("reproduced"))));
    // A list that cannot be read is an error, never a miss.
    std::fs::remove_file(&list).unwrap();
    std::fs::create_dir(&list).unwrap();
    let unread = super::caught(&control, &filed(PLANTED, Some("reproduced")));
    assert!(matches!(unread, Err(Error::Unreadable(_))), "{unread:?}");
    // The control's base keeps the root's records as they are.
    assert!(!plan.root.join("failures").exists() && !plan.root.join("findings.jsonl").exists());
    assert_eq!(read(&plan.root).unwrap().unwrap().keys.len(), 0);
}

/// A control that ran to its end is counted whatever stop came after
/// it. With a signal holding the run's stop, a worker that exited 0 is
/// a miss that sets the alarm, and so is a failure that kept no input,
/// whose rerun no stop cut. The planted failure stored and reproduced is
/// caught and leaves the alarm set. A count at `u64::MAX` stays there.
#[test]
fn a_control_that_ended_is_counted_whatever_stop_came_after_it() {
    session!(case, plan, worker, session);
    let control = control(&plan.root);
    session.stop.set("signal").unwrap();
    assert_eq!(session.judged(&control, None).unwrap(), Control::Missed);
    assert_eq!(controls(&plan.root), (0, 1, true));
    let mut filed = claimed(&session, PLANTED);
    assert_eq!((filed.rerun, filed.cut), (Some("not run"), false));
    assert_eq!(
        session.judged(&control, Some(&filed)).unwrap(),
        Control::Missed
    );
    filed.rerun = Some("reproduced");
    judged_as(&plan.root, "reproduced");
    assert_eq!(
        session.judged(&control, Some(&filed)).unwrap(),
        Control::Caught
    );
    assert_eq!(controls(&plan.root), (1, 2, true));
    assert_eq!(session.stop.get(), Some(&"signal"));
    {
        let mut filing = session.filing.lock().unwrap();
        let record = &mut filing.record;
        (record.control.caught, record.control.missed) = (u64::MAX, u64::MAX);
        store(session.root, record).unwrap();
    }
    assert_eq!(
        session.judged(&control, Some(&filed)).unwrap(),
        Control::Caught
    );
    assert_eq!(session.judged(&control, None).unwrap(), Control::Missed);
    assert_eq!(controls(&plan.root), (u64::MAX, u64::MAX, true));
}

/// [`Session::controlled`] clears `control/` for each run's control, so
/// a run after a miss would discard the finding that miss stored there.
#[test]
fn a_root_whose_control_was_missed_is_held_at_the_next_start() {
    session!(case, plan, worker, session, locked);
    let base = plan.root.join("control");
    let control = control(&plan.root);
    let filed = claimed(&session, PLANTED);
    assert_eq!(
        session.judged(&control, Some(&filed)).unwrap(),
        Control::Missed
    );
    assert_eq!(controls(&plan.root), (0, 1, true));
    drop(session);
    assert_eq!(names(&base.join("failures")), [id(PLANTED)]);
    let before = snapshot(&plan.root);
    let next = started(&plan, &worker, PEN, &locked).map(|session| session.number);
    assert!(
        matches!(&next, Err(Error::Held(reason)) if reason.contains("control was missed")),
        "{next:?}"
    );
    assert_eq!(snapshot(&plan.root), before);
}

/// A control whose stored finding cannot be checked changes no count,
/// no alarm and no stop: a list that cannot be read, then a `failures`
/// that is a file. Counting a control sets no stop either, and the
/// record of a run that ends as its missed control ends is the one the
/// command exits 1 for.
#[test]
fn an_unchecked_control_changes_no_count_and_a_counted_one_sets_no_stop() {
    session!(case, plan, worker, session);
    let base = plan.root.join("control");
    let control = control(&plan.root);
    let mut filed = claimed(&session, PLANTED);
    filed.rerun = Some("reproduced");
    judged_as(&plan.root, "reproduced");
    let (list, aside) = (base.join("findings.jsonl"), case.root.join("aside"));
    std::fs::rename(&list, &aside).unwrap();
    std::fs::create_dir(&list).unwrap();
    let unread = session.judged(&control, Some(&filed));
    assert!(matches!(unread, Err(Error::Unreadable(_))), "{unread:?}");
    std::fs::remove_dir(&list).unwrap();
    std::fs::rename(&aside, &list).unwrap();
    let failures = base.join("failures");
    std::fs::rename(&failures, &aside).unwrap();
    std::fs::write(&failures, "").unwrap();
    let unread = session.judged(&control, Some(&filed));
    assert!(matches!(unread, Err(Error::Held(_))), "{unread:?}");
    std::fs::remove_file(&failures).unwrap();
    std::fs::rename(&aside, &failures).unwrap();
    assert_eq!(controls(&plan.root), (0, 0, false));
    assert_eq!(session.stop.get(), None);
    assert_eq!(
        session.judged(&control, Some(&filed)).unwrap(),
        Control::Caught
    );
    assert_eq!(controls(&plan.root), (1, 0, false));
    let control = session.judged(&control, None).unwrap();
    assert_eq!(control, Control::Missed);
    assert_eq!(controls(&plan.root), (1, 1, true));
    assert_eq!(session.stop.get(), None);
    let ran = Ran {
        ending: ending(&control, None).unwrap().unwrap(),
        workers: Vec::new(),
        after: 0,
        merge: None,
    };
    let record = session.closed(&ran, Ok(())).unwrap();
    assert_eq!(record["ending"], "control missed");
    assert!(missed(&record));
}

/// A missed control ends its run as missed, also when a signal holds
/// the stop. A caught control lets the workers start only with no stop,
/// and else the run ends with the stop's cause, as an interrupted
/// control's run does. An interrupted control with no stop is an error.
#[test]
fn a_run_ends_by_its_control_and_its_stop() {
    for stop in [None, Some("signal"), Some("key table full")] {
        let missed = ending(&Control::Missed, stop).unwrap();
        assert_eq!(missed, Some("control missed"), "{stop:?}");
        assert_eq!(ending(&Control::Caught, stop).unwrap(), stop);
        let interrupted = ending(&Control::Interrupted, stop);
        match stop {
            Some(_) => assert_eq!(interrupted.unwrap(), stop),
            None => assert!(matches!(interrupted, Err(Error::Held(_)))),
        }
    }
}

/// The counter gate searches the first 1 MiB of the control worker's
/// output for a matching counters line.
#[test]
fn the_counter_gate_reads_the_start_of_the_output() {
    let case = Case::new();
    let log = case.root.join("w.stderr");
    let filler = "x".repeat(1 << 20);
    let written = |text: String| {
        std::fs::write(&log, text).unwrap();
        reports_counters(&crate::store::open_host(&log).unwrap()).unwrap()
    };
    assert!(written(format!("{REPORT}\n{filler}")));
    let edge = &filler[..(1 << 20) - REPORT.len() - 1];
    assert!(written(format!("{edge}{REPORT}\n")));
    assert!(!written(format!("{filler}{REPORT}\n")));
    assert!(!written(format!("{NEAR}\n")));
}

/// The counter gate's refusal names the output file and how the worker
/// ended: its exit status alone, or with the bound the run killed its
/// pen at and the pen's out-of-memory kill.
#[test]
fn the_counter_gates_refusal_states_how_the_worker_ended() {
    use std::os::unix::process::ExitStatusExt;

    let log = Path::new("/root/control/w.stderr");
    let refusal = |killed, memory| {
        let ended = Ended {
            status: Some(std::process::ExitStatus::from_raw(9)),
            killed,
            out_of_memory: memory,
            counts: None,
            output: "w.stderr".into(),
            stopped: false,
            filed: None,
        };
        match uncounted(log, &ended) {
            Error::Rejected(reason) => reason,
            other => panic!("{other:?}"),
        }
    };
    let (time, memory) = ("the time bound", "out-of-memory kill");
    let plain = refusal(None, false);
    assert!(plain.contains("/root/control/w.stderr") && plain.contains("signal: 9"));
    assert!(!plain.contains("bound") && !plain.contains(memory));
    let killed = refusal(Some("time"), false);
    assert!(killed.contains(time) && !killed.contains(memory));
    assert!(refusal(Some("output"), false).contains("the output bound"));
    let both = refusal(Some("time"), true);
    assert!(both.contains(time) && both.contains(memory));
    let starved = refusal(None, true);
    assert!(!starved.contains("bound") && starved.contains(memory));
}

/// A control whose gate exited 125 with its own line at the start of the
/// output never started the worker, so it is held as a worker that cannot
/// start. Exit 125 under other output, and the gate's line under another
/// status, are workers that ran.
#[test]
fn a_control_whose_gate_failed_before_the_worker_started_is_held() {
    use std::os::unix::process::ExitStatusExt;

    let case = Case::new();
    let log = case.root.join("w.stderr");
    let ended = |raw| Ended {
        status: Some(std::process::ExitStatus::from_raw(raw)),
        killed: None,
        out_of_memory: false,
        counts: None,
        output: "w.stderr".into(),
        stopped: false,
        filed: None,
    };
    let gate = format!(
        "{}No such file or directory (os error 2)\n",
        crate::exit::GATE_LINE
    );
    std::fs::write(&log, &gate).unwrap();
    match unstarted(
        &crate::store::open_host(&log).unwrap(),
        &log,
        &ended(125 << 8),
    )
    .unwrap()
    {
        Some(Error::Held(reason)) => assert!(reason.contains("os error 2"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert!(
        unstarted(
            &crate::store::open_host(&log).unwrap(),
            &log,
            &ended(1 << 8)
        )
        .unwrap()
        .is_none()
    );
    std::fs::write(&log, format!("INFO: Seed: 1\n{gate}")).unwrap();
    assert!(
        unstarted(
            &crate::store::open_host(&log).unwrap(),
            &log,
            &ended(125 << 8)
        )
        .unwrap()
        .is_none()
    );
}

/// `started` returns `Error::Held` and preserves the root's entries and
/// file contents when it meets malformed state: a `fuzz.json` that lacks
/// `next` or `failed_merges`, a `record.json` that lacks a `key` or holds
/// the key of another directory, a `failures` entry that is a file, and a
/// last run's entry that is a file. A `fuzz.json` that holds `next` and
/// `failed_merges` alone reads with an empty key table.
#[test]
fn a_start_holds_a_root_whose_records_it_cannot_read() {
    session!(case, plan, worker, session, locked);
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    drop(session);
    let root = &plan.root;
    let held = |context: &str| {
        let before = snapshot(root);
        let next = started(&plan, &worker, PEN, &locked);
        assert!(matches!(next, Err(Error::Held(_))), "{context}");
        assert_eq!(snapshot(root), before, "{context}");
    };
    let record = std::fs::read(root.join("fuzz.json")).unwrap();
    for partial in [r#"{"failed_merges":0}"#, r#"{"next":1}"#] {
        std::fs::write(root.join("fuzz.json"), partial).unwrap();
        held(partial);
    }
    std::fs::write(root.join("fuzz.json"), r#"{"next":7,"failed_merges":2}"#).unwrap();
    let old = read(root).unwrap().unwrap();
    assert_eq!((old.next, old.failed_merges, old.last), (7, 2, None));
    assert!(old.keys.is_empty());
    std::fs::write(root.join("fuzz.json"), &record).unwrap();
    let stored = root
        .join("failures")
        .join(id("a claim"))
        .join("record.json");
    let bytes = std::fs::read(&stored).unwrap();
    for unkeyed in ["{}", r#"{"key":"another claim"}"#, r#"{"key":"a claim"}"#] {
        std::fs::write(&stored, unkeyed).unwrap();
        held(unkeyed);
    }
    std::fs::write(&stored, bytes).unwrap();
    for entry in ["failures", "runs/0"] {
        let away = case.root.join("away");
        std::fs::rename(root.join(entry), &away).unwrap();
        std::fs::write(root.join(entry), "a file").unwrap();
        held(entry);
        std::fs::remove_file(root.join(entry)).unwrap();
        std::fs::rename(&away, root.join(entry)).unwrap();
    }
    let outside = case.root.join("outside");
    left_at(&outside.join("w0"), &files);
    let away = case.root.join("away");
    std::fs::rename(root.join("runs/0"), &away).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("runs/0")).unwrap();
    held("a linked run");
    assert_eq!(names(&outside.join("w0")).len(), 2);
    std::fs::remove_file(root.join("runs/0")).unwrap();
    let next = started(&plan, &worker, PEN, &locked).unwrap();
    assert_eq!(next.number, 1);
    assert_eq!(count(root, "a claim"), Some(1));
}

/// Intake returns `Error::Held` and preserves the submitted artifacts
/// when a kept file's path names a directory and when a symlink stands
/// at the path of a key's directory.
#[test]
fn intake_holds_on_evidence_it_cannot_inspect() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "a claim\n"),
    ];
    let artifacts = left(&session, "w0", &files);
    std::fs::create_dir(artifacts.join("first-failure.bundle")).unwrap();
    let refused = filed(&session, &artifacts);
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    assert!(!plan.root.join("failures").join(id("a claim")).exists());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(names(&artifacts).len(), 3);
    std::fs::remove_dir(artifacts.join("first-failure.bundle")).unwrap();
    let linked = plan.root.join("failures").join(id("a claim"));
    std::fs::create_dir_all(plan.root.join("failures")).unwrap();
    std::os::unix::fs::symlink(&case.root, &linked).unwrap();
    let refused = filed(&session, &artifacts);
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    assert_eq!(names(&artifacts).len(), 2);
    assert_eq!(count(&plan.root, "a claim"), None);
}

/// An artifact directory that is a symlink is held before intake reads
/// through it: the files of the directory it names stay, and nothing is
/// filed. One that becomes a symlink after its evidence is read, as a
/// rerun's process can make it, is held before a file is removed.
#[test]
fn intake_holds_on_an_artifact_directory_that_is_a_symlink() {
    session!(case, plan, worker, session);
    let files = [
        ("crash-1", "i"),
        ("first-failure.claim", "outside\n"),
        ("first-failure.input", "i"),
    ];
    let outside = left_at(&case.root.join("outside"), &files);
    let linked = session.directory.join("w0");
    std::os::unix::fs::symlink(&outside, &linked).unwrap();
    let refused = filed(&session, &linked);
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    let run = session.held_run().unwrap();
    let refused = Failure::new("campaign", &[], &run, OsStr::new("w0")).map(drop);
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    assert_eq!(names(&outside), files.map(|(file, _)| file));
    assert!(findings(&plan.root).is_empty());
    let (inside, moved) = (
        session.directory.join("w1"),
        session.directory.join("moved"),
    );
    left_at(&inside, &files);
    let (from, to, target) = (inside.clone(), moved.clone(), outside.clone());
    let mut swap = Some(move || {
        std::fs::rename(&from, &to).unwrap();
        std::os::unix::fs::symlink(&target, &from).unwrap();
    });
    let prior = crate::step::install(Some(crate::step::Script {
        observe: Some(Box::new(move |step| {
            if step == crate::step::Step::Rename
                && let Some(swap) = swap.take()
            {
                swap();
            }
        })),
        ..Default::default()
    }));
    let refused = filed(&session, &inside);
    crate::step::install(prior);
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    assert_eq!(names(&outside), files.map(|(file, _)| file));
    assert_eq!(names(&moved), files.map(|(file, _)| file));
}

/// An artifact directory swapped for a symlink during a new key's
/// staging is held before the corpus scan: the scan would read the
/// input through the link and remove the corpus files of those bytes.
#[test]
fn a_swapped_artifact_directory_is_held_before_the_corpus_scan() {
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("keep"), "o").unwrap();
    std::fs::write(corpus.join("same"), "i").unwrap();
    let claim = ("first-failure.claim", "a claim\n");
    let outside = left_at(
        &case.root.join("outside"),
        &[claim, ("first-failure.input", "o")],
    );
    let inside = left(&session, "w0", &[claim, ("first-failure.input", "i")]);
    let (from, to) = (inside.clone(), session.directory.join("moved"));
    let mut swap = Some(move || {
        std::fs::rename(&from, &to).unwrap();
        std::os::unix::fs::symlink(&outside, &from).unwrap();
    });
    let prior = crate::step::install(Some(crate::step::Script {
        observe: Some(Box::new(move |step| {
            if step == crate::step::Step::Rename
                && let Some(swap) = swap.take()
            {
                swap();
            }
        })),
        ..Default::default()
    }));
    let refused = filed(&session, &inside);
    crate::step::install(prior);
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    assert_eq!(names(&corpus), ["keep", "same"]);
}

/// A repeat is held on a kept file it cannot inspect before its count
/// rises, as a new key is: the bundle here is a directory.
#[test]
fn a_repeat_with_a_kept_file_it_cannot_inspect_is_held_uncounted() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let artifacts = left(&session, "w1", &files);
    std::fs::create_dir(artifacts.join("first-failure.bundle")).unwrap();
    let refused = filed(&session, &artifacts);
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    assert_eq!(count(&plan.root, "a claim"), Some(1));
    assert_eq!(names(&artifacts).len(), 3);
}

/// A repeat is held on an input it cannot read before its count rises:
/// a libFuzzer-named entry that is a directory, a symlink or a FIFO, and
/// a kept input past the read bound.
#[test]
fn a_repeat_with_an_input_it_cannot_read_is_held_uncounted() {
    session!(case, plan, worker, session);
    filed(&session, &left(&session, "w0", &[("crash-1", "i")])).unwrap();
    let key = "libfuzzer: crash";
    let target = case.root.join("target");
    std::fs::write(&target, "i").unwrap();
    for (name, kind) in [("w1", "directory"), ("w2", "symlink"), ("w3", "fifo")] {
        let artifacts = left(&session, name, &[]);
        let at = artifacts.join("crash-2");
        match kind {
            "directory" => std::fs::create_dir(&at).unwrap(),
            "symlink" => std::os::unix::fs::symlink(&target, &at).unwrap(),
            _ => {
                let made = std::process::Command::new("mkfifo").arg(&at).status();
                assert!(made.unwrap().success());
            }
        }
        let refused = filed(&session, &artifacts);
        assert!(
            matches!(refused, Err(Error::Held(_))),
            "{name}: {refused:?}"
        );
        assert_eq!(count(&plan.root, key), Some(1), "{name}");
        assert_eq!(names(&artifacts), ["crash-2"], "{name}");
    }
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    filed(&session, &left(&session, "w4", &files)).unwrap();
    let artifacts = left(&session, "w5", &files);
    let input = std::fs::OpenOptions::new()
        .write(true)
        .open(artifacts.join("first-failure.input"))
        .unwrap();
    input.set_len(super::ARTIFACT_BOUND + 1).unwrap();
    let refused = filed(&session, &artifacts);
    assert!(matches!(refused, Err(Error::Unreadable(_))), "{refused:?}");
    assert_eq!(count(&plan.root, "a claim"), Some(1));
    assert_eq!(names(&artifacts).len(), 2);
}

/// Intake reads a repeat's input before it stores the count. A repeat
/// whose first read fails with `EIO` is held with its count and its file
/// unchanged, and a repeat that files makes each read before the store
/// of `fuzz.json`.
#[test]
fn a_repeat_whose_input_read_fails_is_held_uncounted() {
    use crate::step::{Outcome, Script, Step};

    session!(case, plan, worker, session);
    filed(&session, &left(&session, "w0", &[("crash-1", "i")])).unwrap();
    let key = "libfuzzer: crash";
    let scripted = |artifacts: &Path, nth| {
        crate::step::install(Some(Script {
            nth,
            ..Default::default()
        }));
        let filed = filed(&session, artifacts);
        (filed, crate::step::install(None).unwrap().reached)
    };
    let artifacts = left(&session, "w1", &[("crash-2", "i")]);
    let fault = (Step::Read, 0, Outcome::Errno(libc::EIO));
    let (refused, _) = scripted(&artifacts, Some(fault));
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    assert_eq!(count(&plan.root, key), Some(1));
    assert_eq!(names(&artifacts), ["crash-2"]);
    let (filed, reached) = scripted(&artifacts, None);
    filed.unwrap();
    assert_eq!(count(&plan.root, key), Some(2));
    let stored = reached.iter().position(|step| *step == Step::Rename);
    assert!(
        !reached[stored.unwrap()..].contains(&Step::Read),
        "{reached:?}"
    );
}

/// A claim whose text reads as a key intake derives from a worker's end
/// or a libFuzzer file has a key of its own, so a failure with that
/// derived key is stored beside it.
#[test]
fn a_claim_that_reads_as_a_derived_key_has_its_own_key() {
    session!(case, plan, worker, session);
    for (name, claim) in [
        ("w0", "worker: ended without an input"),
        ("w1", "libfuzzer: crash"),
    ] {
        let text = format!("{claim}\n");
        let files = [("first-failure.claim", text.as_str())];
        let filed = filed(&session, &left(&session, name, &files)).unwrap();
        assert_eq!(filed.key, format!("claim: {claim}"));
    }
    let bare = filed(&session, &left(&session, "w2", &[])).unwrap();
    assert_eq!(bare.key, "worker: ended without an input");
    assert_eq!(bare.rerun, Some("not run"));
    assert_eq!(findings(&plan.root).len(), 3);
}

/// A repair syncs `failures/` before it appends the line of a directory
/// that has none, so the directory's name outlasts a power loss with the
/// line, as at the directory's first filing.
#[test]
fn a_repair_syncs_the_failures_directory_before_it_appends_a_line() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    std::fs::write(plan.root.join("findings.jsonl"), "").unwrap();
    let prior = crate::step::install(Some(crate::step::Script::default()));
    let repaired = repaired(session.root, &mut BTreeMap::new());
    let reached = crate::step::install(prior).unwrap().reached;
    repaired.unwrap();
    let write = reached.iter().position(|step| *step == Step::Write);
    let ahead = reached[..write.unwrap()].iter();
    let syncs = ahead.filter(|step| **step == Step::Sync).count();
    assert_eq!(
        syncs, 3,
        "the list, its directory and failures/: {reached:?}"
    );
    assert_eq!(findings(&plan.root).len(), 1);
}

/// A corpus that is a symlink is held before intake lists or removes
/// through it: the file of the directory it names stays, though it holds
/// the failing input's bytes, and the worker's files stay.
#[test]
fn intake_holds_on_a_corpus_that_is_a_symlink() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let outside = left_at(&case.root.join("outside"), &[("same", "the input")]);
    std::fs::remove_dir(plan.root.join("corpus")).unwrap();
    std::os::unix::fs::symlink(&outside, plan.root.join("corpus")).unwrap();
    let refused = filed(&session, &artifacts);
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    assert_eq!(names(&outside), ["same"]);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

#[test]
fn a_link_at_failures_holds_the_intake_that_opens_it() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let outside = case.root.join("outside");
    std::fs::create_dir_all(outside.join(id("a claim"))).unwrap();
    std::os::unix::fs::symlink(&outside, plan.root.join("failures")).unwrap();
    let refused = filed(&session, &artifacts);
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    assert_eq!(names(&outside), [id("a claim")]);
    assert!(names(&outside.join(id("a claim"))).is_empty());
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("failures")),
        "{refused:?}"
    );
}

#[test]
fn a_link_at_the_runs_directory_holds_the_intake_of_its_workers() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "outside\n"),
        ("first-failure.input", "i"),
    ];
    let outside = case.root.join("outside");
    let linked = left_at(&outside.join("w0"), &files);
    std::fs::rename(&session.directory, case.root.join("moved")).unwrap();
    std::os::unix::fs::symlink(&outside, &session.directory).unwrap();
    let refused = filed(&session, &session.directory.join("w0"));
    assert_eq!(names(&linked), files.map(|(file, _)| file));
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, "outside"), None);
    let run = format!("the directory {}", session.number);
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains(&run)),
        "{refused:?}"
    );
}

#[test]
fn a_link_at_a_workers_directory_holds_its_intake() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files =
        |claim: &'static str| [("first-failure.claim", claim), ("first-failure.input", "i")];
    let outside = left_at(&case.root.join("outside"), &files("outside\n"));
    let inside = left(&session, "w0", &files("inside\n"));
    let moved = session.directory.join("moved");
    let (from, to, target) = (inside.clone(), moved.clone(), outside.clone());
    let mut swap = Some(move || {
        std::fs::rename(&from, &to).unwrap();
        std::os::unix::fs::symlink(&target, &from).unwrap();
    });
    let observe = move |step| {
        if step == Step::Open
            && let Some(swap) = swap.take()
        {
            swap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || filed(&session, &inside));
    assert!(findings(&plan.root).is_empty());
    for key in ["inside", "outside"] {
        assert_eq!(count(&plan.root, key), None, "{key}");
    }
    let kept = |claim| files(claim).map(|(file, _)| file);
    assert_eq!(names(&outside), kept("outside\n"));
    assert_eq!(names(&moved), kept("inside\n"));
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("the directory w0")),
        "{refused:?}"
    );
}

#[test]
fn a_link_at_the_corpus_redirects_no_removal_and_holds_the_intake_that_opens_it() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let outside = left_at(&case.root.join("outside"), &[("same", "the input")]);
    std::fs::write(plan.root.join("corpus/same"), "the input").unwrap();
    let moved = case.root.join("moved");
    let (root, from, to, target) = (
        plan.root.clone(),
        plan.root.join("corpus"),
        moved.clone(),
        outside.clone(),
    );
    let mut swap = Some(move || {
        std::fs::rename(&from, &to).unwrap();
        std::os::unix::fs::symlink(&target, &from).unwrap();
    });
    let observe = move |step| {
        if step == Step::List
            && count(&root, "a claim").is_some()
            && let Some(swap) = swap.take()
        {
            swap();
        }
    };
    let first = left(&session, "w0", &files);
    let filed_first = crate::store::fixture::observed(observe, || filed(&session, &first));
    assert!(
        plan.root.join("corpus").is_symlink(),
        "premise: the link stands"
    );
    assert_eq!(names(&outside), ["same"]);
    assert!(names(&moved).is_empty());
    assert_eq!(filed_first.unwrap().key, "a claim");
    let second = left(&session, "w1", &files);
    let refused = filed(&session, &second);
    assert_eq!(names(&outside), ["same"]);
    assert_eq!(names(&second), files.map(|(file, _)| file));
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("corpus")),
        "{refused:?}"
    );
}

#[test]
fn a_claim_whose_status_query_fails_holds_its_intake() {
    use crate::step::{Outcome, Script, Step};
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    crate::step::install(Some(Script {
        nth: Some((Step::Stat, 0, Outcome::Errno(libc::ENOENT))),
        ..Default::default()
    }));
    let refused = filed(&session, &artifacts);
    crate::step::install(None);
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
}

#[test]
fn a_finding_is_published_only_as_the_directory_intake_staged() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let staged = plan
        .root
        .join("failures")
        .join(format!("{}.tmp", id("a claim")));
    let (from, aside) = (staged.clone(), case.root.join("aside"));
    let mut swap = Some(move || {
        std::fs::rename(&from, &aside).unwrap();
        std::fs::create_dir(&from).unwrap();
    });
    let observe = move |step| {
        if step == Step::Rename
            && staged.join("record.json").exists()
            && let Some(swap) = swap.take()
        {
            swap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("staged")),
        "{refused:?}"
    );
}

/// A libFuzzer file whose name is no UTF-8 is read and removed under its
/// own name: its bytes are stored as the finding's input and the
/// directory is left empty.
#[test]
fn an_artifact_whose_name_is_no_utf8_is_filed_under_its_own_name() {
    use std::os::unix::ffi::OsStringExt;
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &[]);
    let name = OsString::from_vec(b"crash-\xff".to_vec());
    std::fs::write(artifacts.join(&name), "the input").unwrap();
    let filed = filed(&session, &artifacts).unwrap();
    assert_eq!(filed.key, "libfuzzer: crash");
    let stored = plan.root.join("failures").join(id("libfuzzer: crash"));
    assert_eq!(std::fs::read(stored.join("input")).unwrap(), b"the input");
    assert!(names(&artifacts).is_empty());
}

/// Each failing input of one artifact directory gets its own filing. A
/// merge's processes share a directory: the worker keeps a claim for the
/// first failing input alone, and libFuzzer writes a file for each. The
/// first intake files the claim and removes the files of its input; the
/// file of another input stays, with its corpus copy, and the next
/// intake files it under its libFuzzer key. A file that is no failing
/// input stays.
#[test]
fn each_failing_input_of_a_directory_gets_its_own_filing() {
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("x"), "a").unwrap();
    std::fs::write(corpus.join("y"), "b").unwrap();
    let files = [
        ("crash-1", "a"),
        ("crash-2", "b"),
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "a"),
        ("slow-unit-0", "s"),
    ];
    let artifacts = left(&session, "merge", &files);
    assert_eq!(filed(&session, &artifacts).unwrap().key, "a claim");
    assert_eq!(names(&artifacts), ["crash-2", "slow-unit-0"]);
    assert_eq!(names(&corpus), ["y"]);
    assert_eq!(filed(&session, &artifacts).unwrap().key, "libfuzzer: crash");
    let stored = plan.root.join("failures").join(id("libfuzzer: crash"));
    assert_eq!(std::fs::read(stored.join("input")).unwrap(), b"b");
    assert_eq!(names(&artifacts), ["slow-unit-0"]);
    assert!(names(&corpus).is_empty());
    assert_eq!(findings(&plan.root).len(), 2);
}

#[test]
fn a_failed_comparison_of_a_workers_file_holds_intake_with_its_claim_in_place() {
    use crate::step::{Outcome, Step};
    let files = [
        ("crash-1", "a"),
        ("crash-2", "bb"),
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "a"),
    ];
    let compared = {
        session!(case, plan, worker, session);
        let artifacts = left(&session, "merge", &files);
        let (filed, reached) = crate::store::fixture::scripted([], || filed(&session, &artifacts));
        assert_eq!(filed.expect("the filing returns").unwrap().key, "a claim");
        assert_eq!(names(&artifacts), ["crash-2"]);
        let pair = [Step::Open, Step::Stat, Step::Open, Step::Stat, Step::Read];
        let compared = reached.windows(pair.len()).rposition(|steps| steps == pair);
        let compared = compared.expect("crash-2 is opened and crash-1 is read");
        let read = reached[..compared]
            .iter()
            .filter(|step| **step == Step::Read);
        assert_eq!(
            read.count(),
            4,
            "premise: the claim and the input are read ahead of the comparison: {reached:?}"
        );
        let written = reached.iter().position(|step| {
            matches!(
                step,
                Step::Unlink | Step::Mkdir | Step::Write | Step::Rename
            )
        });
        assert!(
            written.is_some_and(|written| compared + pair.len() <= written),
            "the comparisons precede the filing's first change: {reached:?}"
        );
        compared
    };
    for (at, errno) in [(compared + 3, libc::ENOENT), (compared + 4, libc::EIO)] {
        session!(case, plan, worker, session);
        let artifacts = left(&session, "merge", &files);
        let fault = [(at, Outcome::Errno(errno))];
        let (held, _) = crate::store::fixture::scripted(fault, || filed(&session, &artifacts));
        let held = held.expect("the filing returns");
        assert!(
            held.is_err(),
            "{errno}: the comparison's fault holds intake: {held:?}"
        );
        assert_eq!(names(&artifacts), files.map(|(file, _)| file), "{errno}");
        assert!(findings(&plan.root).is_empty(), "{errno}");
        let directory = plan.root.join("failures").join(id("a claim"));
        assert!(!directory.exists(), "{errno}");
        let storing = session.filing.lock().unwrap().storing.clone();
        assert!(storing.is_empty(), "{errno}: {storing:?}");
        let again = filed(&session, &artifacts).unwrap();
        assert_eq!(again.key, "a claim", "{errno}");
        assert_eq!(count(&plan.root, "a claim"), Some(1), "{errno}");
        assert_eq!(names(&artifacts), ["crash-2"], "{errno}");
        let other = filed(&session, &artifacts).unwrap();
        assert_eq!(other.key, "libfuzzer: crash", "{errno}");
        let stored = plan.root.join("failures").join(id("libfuzzer: crash"));
        assert_eq!(
            std::fs::read(stored.join("input")).unwrap(),
            b"bb",
            "{errno}"
        );
        assert!(names(&artifacts).is_empty(), "{errno}");
        assert_eq!(findings(&plan.root).len(), 2, "{errno}");
    }
}

#[test]
fn a_workers_file_that_is_no_regular_file_holds_intake_with_the_files_kept() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "a"),
    ];
    let artifacts = left(&session, "merge", &files);
    std::fs::create_dir(artifacts.join("crash-1")).unwrap();
    let filed = filed(&session, &artifacts);
    assert!(
        matches!(filed, Err(Error::Unreadable(Unreadable::NotRegular))),
        "{filed:?}"
    );
    assert_eq!(
        names(&artifacts),
        ["crash-1", "first-failure.claim", "first-failure.input"]
    );
    assert!(findings(&plan.root).is_empty());
    assert!(!plan.root.join("failures").join(id("a claim")).exists());
}

#[test]
fn a_repeat_of_a_known_key_with_a_file_it_cannot_compare_is_held_uncounted() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let artifacts = left(&session, "w1", &files);
    std::fs::create_dir(artifacts.join("crash-1")).unwrap();
    let refused = filed(&session, &artifacts);
    assert!(
        matches!(refused, Err(Error::Unreadable(Unreadable::NotRegular))),
        "{refused:?}"
    );
    assert_eq!(count(&plan.root, "a claim"), Some(1));
    assert_eq!(
        names(&artifacts),
        ["crash-1", "first-failure.claim", "first-failure.input"]
    );
    std::fs::remove_dir(artifacts.join("crash-1")).unwrap();
    let repeat = filed(&session, &artifacts).unwrap();
    assert_eq!((repeat.key.as_str(), repeat.rerun), ("a claim", None));
    assert_eq!(count(&plan.root, "a claim"), Some(2));
    assert!(names(&artifacts).is_empty());
}

#[test]
fn a_counted_repeat_under_other_keeps_a_file_it_cannot_compare() {
    session!(case, plan, worker, session);
    for number in 0..KEYS {
        let mut filing = session.filing.lock().unwrap();
        filing.record.keys.insert(format!("key {number}"), 1);
    }
    let first = [
        ("first-failure.claim", "the first\n"),
        ("first-failure.input", "a"),
    ];
    let first = filed(&session, &left(&session, "w0", &first)).unwrap();
    assert_eq!(first.key, OTHER);
    let files = [
        ("first-failure.claim", "the second\n"),
        ("first-failure.input", "b"),
    ];
    let artifacts = left(&session, "w1", &files);
    std::fs::create_dir(artifacts.join("crash-1")).unwrap();
    let repeat = filed(&session, &artifacts).unwrap();
    assert_eq!(repeat.key, OTHER);
    assert_eq!(count(&plan.root, OTHER), Some(2));
    assert_eq!(
        names(&artifacts),
        ["crash-1", "first-failure.claim", "first-failure.input"]
    );
}

/// At `KEYS - 1` recorded keys, a failed comparison leaves `storing`
/// unchanged, so the next distinct failure can reserve its own key. For
/// an already reserved key, `admitted` returns `Admitted::Staged` and
/// preserves the pending fault.
#[test]
fn a_failed_comparison_reserves_no_key_toward_the_bound() {
    {
        let case = Case::new();
        let mut filing = Filing {
            record: super::super::Record::default(),
            storing: BTreeSet::new(),
            refused: BTreeSet::new(),
            charged: BTreeSet::new(),
        };
        for number in 0..KEYS - 1 {
            filing.record.keys.insert(format!("key {number}"), 1);
        }
        let fault = || Some(held(io::Error::from_raw_os_error(libc::EIO)));
        let root = held_at(&case.root);
        let base = Base {
            dir: &root,
            path: &case.root,
        };
        let failed = admitted_read(&mut filing, &base, true, "the failing", &mut fault());
        assert!(matches!(failed, Err(Error::Held(_))), "{failed:?}");
        assert!(filing.storing.is_empty(), "{:?}", filing.storing);
        let other = admitted_read(&mut filing, &base, true, "the other", &mut None);
        assert!(
            matches!(&other, Ok(Admitted::Reserved(key)) if key == "the other"),
            "{other:?}"
        );
        let mut kept = fault();
        let staged = admitted_read(&mut filing, &base, true, "the other", &mut kept);
        assert!(matches!(staged, Ok(Admitted::Staged)), "{staged:?}");
        assert!(kept.is_some());
    }
    session!(case, plan, worker, session);
    for number in 0..KEYS - 1 {
        let mut filing = session.filing.lock().unwrap();
        filing.record.keys.insert(format!("key {number}"), 1);
    }
    let failing = [
        ("first-failure.claim", "the failing\n"),
        ("first-failure.input", "a"),
    ];
    let failing = left(&session, "w0", &failing);
    std::fs::create_dir(failing.join("crash-1")).unwrap();
    let refused = filed(&session, &failing);
    assert!(matches!(refused, Err(Error::Unreadable(_))), "{refused:?}");
    assert!(session.filing.lock().unwrap().storing.is_empty());
    let other = [
        ("first-failure.claim", "the other\n"),
        ("first-failure.input", "b"),
    ];
    let other = filed(&session, &left(&session, "w1", &other)).unwrap();
    assert_eq!(other.key, "the other");
    let failures = plan.root.join("failures");
    assert!(failures.join(id("the other")).exists());
    assert!(!failures.join(id(OTHER)).exists());
    assert!(!failures.join(id("the failing")).exists());
}

#[test]
fn a_full_key_table_sends_a_new_key_to_other_at_the_root_alone() {
    let case = Case::new();
    let mut filing = Filing {
        record: super::super::Record::default(),
        storing: BTreeSet::new(),
        refused: BTreeSet::new(),
        charged: BTreeSet::new(),
    };
    for number in 0..KEYS {
        filing.record.keys.insert(format!("key {number}"), 1);
    }
    let (root, held) = (held_at(&case.root), control(&case.root));
    let control = case.root.join("control");
    let (base, controlled) = (
        Base {
            dir: &root,
            path: &case.root,
        },
        Base {
            dir: &held,
            path: &control,
        },
    );
    let under = admitted_read(&mut filing, &controlled, false, "a new key", &mut None);
    assert!(
        matches!(&under, Ok(Admitted::Reserved(key)) if key == "a new key"),
        "{under:?}"
    );
    let rooted = admitted_read(&mut filing, &base, true, "a new key", &mut None);
    assert!(
        matches!(&rooted, Ok(Admitted::Reserved(key)) if key == OTHER),
        "{rooted:?}"
    );
}

/// Dropping `Reserved` after `release` under the record lock preserves a
/// later reservation for the same key in `storing`.
#[test]
fn a_released_reservation_keeps_a_later_reservation_of_its_key() {
    session!(case, plan, worker, session);
    let entry = (plan.root.clone(), "a claim".to_owned());
    let mut reserved = Reserved {
        session: &session,
        entry: Some(entry.clone()),
    };
    {
        let mut filing = session.filing.lock().unwrap();
        filing.storing.insert(entry.clone());
        reserved.release(&mut filing);
        assert!(filing.storing.is_empty(), "{:?}", filing.storing);
        filing.storing.insert(entry.clone());
    }
    drop(reserved);
    let filing = session.filing.lock().unwrap();
    assert!(filing.storing.contains(&entry), "{:?}", filing.storing);
}

/// A failed intake releases its `(base, key)` reservation before
/// returning, and the next intake of the key files it. The scripted `EIO`
/// fails the first directory creation, which staging makes for a reserved
/// key.
#[test]
fn a_staging_that_fails_frees_its_key_for_the_next_intake() {
    use crate::step::{Outcome, Script, Step};
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    crate::step::install(Some(Script {
        nth: Some((Step::Mkdir, 0, Outcome::Errno(libc::EIO))),
        ..Default::default()
    }));
    let refused = filed(&session, &artifacts);
    let reached = crate::step::install(None).unwrap().reached;
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    let made = reached.iter().filter(|step| **step == Step::Mkdir);
    assert_eq!(
        (made.count(), reached.last()),
        (1, Some(&Step::Mkdir)),
        "premise: the intake ends at its first directory creation: {reached:?}"
    );
    let storing = session.filing.lock().unwrap().storing.clone();
    assert!(storing.is_empty(), "{storing:?}");
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    let again = filed(&session, &artifacts).unwrap();
    assert_eq!(again.key, "a claim");
    assert_eq!(count(&plan.root, "a claim"), Some(1));
    assert!(names(&artifacts).is_empty());
}

/// `release` notifies `stored`, which wakes an intake waiting for the
/// released key. The waiter sends its signal while it holds the record
/// lock, so the releasing thread acquires the lock after the waiter
/// enters its wait.
#[test]
fn a_released_reservation_wakes_an_intake_that_waits_for_its_key() {
    session!(case, plan, worker, session);
    for dropped in [false, true] {
        let entry = (plan.root.clone(), "a claim".to_owned());
        let mut reserved = Reserved {
            session: &session,
            entry: Some(entry.clone()),
        };
        session.filing.lock().unwrap().storing.insert(entry.clone());
        let (waiting, waits) = std::sync::mpsc::channel();
        let (woken, wakes) = std::sync::mpsc::channel();
        let woke = std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut filing = session.filing.lock().unwrap();
                waiting.send(()).unwrap();
                while filing.storing.contains(&entry) {
                    filing = session.stored.wait(filing).unwrap();
                }
                woken.send(()).unwrap();
            });
            waits.recv().unwrap();
            if dropped {
                drop(reserved);
            } else {
                reserved.release(&mut session.filing.lock().unwrap());
            }
            let woke = wakes.recv_timeout(Duration::from_secs(10)).is_ok();
            session.filing.lock().unwrap().storing.remove(&entry);
            session.stored.notify_all();
            woke
        });
        assert!(woke, "dropped {dropped}: the waiting intake wakes");
    }
}

/// If a corpus file grows after its status query, the discard keeps the
/// file even when its prefix matches the failing input, and it removes
/// an exact copy. If the end-of-file probe fails, the discard returns
/// `Error::Held` and preserves both the corpus copy and the worker's
/// input.
#[test]
fn a_corpus_entry_that_grows_after_its_status_query_stays() {
    use crate::step::{Outcome, Step};
    let case = Case::new();
    let setup = |leg: &str| {
        let base = case.root.join(leg);
        let artifacts = base.join("artifacts");
        std::fs::create_dir_all(base.join("corpus")).unwrap();
        std::fs::create_dir(&artifacts).unwrap();
        std::fs::write(base.join("corpus/entry"), "the input").unwrap();
        let input = artifacts.join("first-failure.input");
        std::fs::write(&input, "the input").unwrap();
        (base, artifacts, input)
    };
    let discard = |(base, artifacts, input): &(PathBuf, PathBuf, PathBuf)| {
        discarded_alone(base, artifacts, &[input.as_path()], Some(b"the input"))
    };
    let grown = setup("grown");
    let writer = std::fs::OpenOptions::new()
        .append(true)
        .open(grown.0.join("corpus/entry"))
        .unwrap();
    let mut grow = Some(writer);
    let observe = move |step| {
        if step == Step::Read
            && let Some(mut file) = grow.take()
        {
            io::Write::write_all(&mut file, b" and more").unwrap();
        }
    };
    let result = crate::store::fixture::observed(observe, || discard(&grown));
    result.expect("the discard passes over the grown entry");
    let entry = std::fs::read(grown.0.join("corpus/entry")).unwrap();
    assert_eq!(entry, b"the input and more", "the grown entry stays");
    assert!(!grown.2.exists(), "the worker's input is removed");
    let exact = setup("exact");
    let (result, reached) = crate::store::fixture::scripted([], || discard(&exact));
    result.unwrap().expect("the exact copy is discarded");
    assert!(
        !exact.0.join("corpus/entry").exists(),
        "the exact copy is removed"
    );
    let reads = reached
        .iter()
        .enumerate()
        .filter(|(_, step)| **step == Step::Read);
    let after = reads.map(|(at, _)| at).nth(1);
    let after = after.expect("the byte after the input's bytes is read");
    let faulted = setup("faulted");
    let fault = [(after, Outcome::Errno(libc::EIO))];
    let (result, _) = crate::store::fixture::scripted(fault, || discard(&faulted));
    let result = result.expect("the discard returns");
    assert!(matches!(result, Err(Error::Held(_))), "{result:?}");
    assert!(faulted.0.join("corpus/entry").exists());
    assert!(faulted.2.exists());
}

/// Intake stops before filing if a worker entry is a symlink, whether it
/// targets an exact copy, targets different contents, or dangles.
#[test]
fn a_symlink_among_the_compared_files_holds_intake() {
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "a"),
    ];
    for target in [Some("a"), Some("b"), None] {
        session!(case, plan, worker, session);
        let artifacts = left(&session, "w0", &files);
        let named = case.root.join("named");
        if let Some(bytes) = target {
            std::fs::write(&named, bytes).unwrap();
        }
        std::os::unix::fs::symlink(&named, artifacts.join("crash-1")).unwrap();
        let refused = filed(&session, &artifacts);
        assert!(
            matches!(refused, Err(Error::Unreadable(Unreadable::Symlink))),
            "{target:?}: {refused:?}"
        );
        assert_eq!(
            names(&artifacts),
            ["crash-1", "first-failure.claim", "first-failure.input"],
            "{target:?}"
        );
        assert!(findings(&plan.root).is_empty(), "{target:?}");
        let directory = plan.root.join("failures").join(id("a claim"));
        assert!(!directory.exists(), "{target:?}");
        assert_eq!(count(&plan.root, "a claim"), None, "{target:?}");
        assert_eq!(named.exists(), target.is_some(), "{target:?}");
    }
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &files);
    let named = case.root.join("named");
    std::fs::write(&named, "a").unwrap();
    let corpus = plan.root.join("corpus");
    std::os::unix::fs::symlink(&named, corpus.join("linked")).unwrap();
    let refused = filed(&session, &artifacts);
    assert!(
        matches!(refused, Err(Error::Unreadable(Unreadable::Symlink))),
        "{refused:?}"
    );
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    assert_eq!(names(&corpus), ["linked"]);
    assert_eq!(std::fs::read(&named).unwrap(), b"a");
}

/// A claim is paired with the worker's kept input alone. A kill between
/// the removal of a filed input and of its claim leaves the claim beside
/// another input's libFuzzer file: the claim is then a repeat with no
/// input, which removes the claim alone, and the other input keeps its
/// file and its corpus copy for a filing of its own.
#[test]
fn a_claim_whose_input_is_gone_leaves_another_inputs_file_to_its_own_filing() {
    session!(case, plan, worker, session);
    let whole = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "a"),
    ];
    filed(&session, &left(&session, "w0", &whole)).unwrap();
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("y"), "b").unwrap();
    let cut = [("crash-2", "b"), ("first-failure.claim", "a claim\n")];
    let artifacts = left(&session, "merge", &cut);
    assert_eq!(filed(&session, &artifacts).unwrap().key, "a claim");
    assert_eq!(count(&plan.root, "a claim"), Some(2));
    assert_eq!(names(&artifacts), ["crash-2"]);
    assert_eq!(names(&corpus), ["y"]);
    assert_eq!(filed(&session, &artifacts).unwrap().key, "libfuzzer: crash");
    let stored = plan.root.join("failures").join(id("libfuzzer: crash"));
    assert_eq!(std::fs::read(stored.join("input")).unwrap(), b"b");
    assert!(names(&corpus).is_empty());
}

/// The next start files every failing input a killed run's directory
/// holds, before it prunes. On a full key table the first is stored
/// under `other` and the second is counted with its file left in place,
/// which ends the directory's intake.
#[test]
fn a_start_files_every_failing_input_of_a_killed_runs_directory() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let files = [("crash-2", "y"), ("timeout-1", "x")];
    let killed = started(&plan, &worker, PEN, &locked).unwrap();
    let merge = left(&killed, "merge", &files);
    drop(killed);
    let killed = started(&plan, &worker, PEN, &locked).unwrap();
    assert!(names(&merge).is_empty());
    let keys: Vec<Value> = findings(&plan.root)
        .iter()
        .map(|line| line["key"].clone())
        .collect();
    assert_eq!(keys, ["libfuzzer: timeout", "libfuzzer: crash"]);
    let merge = left(&killed, "merge", &[("leak-3", "z"), ("oom-4", "w")]);
    drop(killed);
    let next = opened(&plan, &worker, PEN, &locked).unwrap();
    for number in 0..KEYS - 2 {
        let mut filing = next.filing.lock().unwrap();
        filing.record.keys.insert(format!("key {number}"), 1);
    }
    let advance = || next.advance(None);
    crate::store::fixture::observed(deadline(), advance).unwrap();
    assert_eq!(count(&plan.root, OTHER), Some(2));
    assert_eq!(names(&merge), ["leak-3"]);
    assert_eq!(next.stop.get(), Some(&"key table full"));
}

#[test]
fn a_start_files_no_directory_whose_handoff_the_killed_run_refused() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let keys = || -> Vec<Value> {
        let lines = findings(&plan.root);
        lines.iter().map(|line| line["key"].clone()).collect()
    };
    let refusal = || Error::Held("a refused handoff".into());
    let killed = started(&plan, &worker, PEN, &locked).unwrap();
    let refused = left(
        &killed,
        "w0",
        &[("first-failure.claim", "a refused claim\n")],
    );
    left(
        &killed,
        "merge",
        &[("first-failure.claim", "a merge claim\n")],
    );
    let spelled = left(
        &killed,
        "w00",
        &[("first-failure.claim", "a spelled claim\n")],
    );
    let stored = killed.refusing("w0".into(), refusal());
    assert!(
        matches!(&stored, Error::Held(text) if text == "a refused handoff"),
        "{stored:?}"
    );
    drop(killed);
    let killed = started(&plan, &worker, PEN, &locked).unwrap();
    assert_eq!(keys(), ["a merge claim"]);
    assert_eq!(names(&refused), ["first-failure.claim"]);
    assert_eq!(names(&spelled), ["first-failure.claim"]);
    let claim = [("first-failure.claim", "a displaced claim\n")];
    left(&killed, "w0", &claim);
    let _ = killed.refusing(killed.number.to_string(), refusal());
    let (run, aside) = (killed.directory.clone(), case.root.join("aside"));
    drop(killed);
    let next = opened(&plan, &worker, PEN, &locked).unwrap();
    next.leftover(None).unwrap();
    assert_eq!(keys(), ["a merge claim"]);
    assert_eq!(names(&run.join("w0")), ["first-failure.claim"]);
    std::fs::rename(&run, &aside).unwrap();
    std::fs::write(&run, "a file at the refused run's name").unwrap();
    next.leftover(None).unwrap();
    std::fs::remove_file(&run).unwrap();
    std::fs::rename(&aside, &run).unwrap();
    next.filing
        .lock()
        .unwrap()
        .record
        .last
        .as_mut()
        .unwrap()
        .refused
        .clear();
    let (from, to, mut moved) = (run.clone(), aside.clone(), false);
    let observe = move |step| {
        if step == crate::step::Step::Read && !std::mem::replace(&mut moved, true) {
            std::fs::rename(&from, &to).unwrap();
            std::fs::create_dir(&from).unwrap();
        }
    };
    let held = crate::store::fixture::observed(observe, || next.leftover(None));
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("runs/1 gives another entry")),
        "{held:?}"
    );
    assert_eq!(keys(), ["a merge claim"]);
    assert_eq!(names(&aside.join("w0")), ["first-failure.claim"]);
}

#[test]
fn a_start_holds_where_a_killed_run_s_empty_listing_is_of_a_directory_that_left_its_name() {
    use crate::step::Step;
    for (displaced, reason) in [
        ("moved", Some("runs/0 gives another entry")),
        ("exchanged", Some("w0 left its name")),
        ("reopened", Some("runs/0/w0 gives another directory")),
        ("vacant", Some("runs/0/w0 left its name")),
        ("absent", None),
    ] {
        let _processes = processes();
        let case = Case::new();
        let plan = plan(&case, 1);
        let worker = worker(&case, "worker.sh", PASSING, COPYING);
        let locked = claim(&plan.root).unwrap();
        let killed = started(&plan, &worker, PEN, &locked).unwrap();
        let claim = [("first-failure.claim", "a claim\n")];
        let (run, aside) = (killed.directory.clone(), case.root.join("aside"));
        let full = match displaced {
            "exchanged" | "reopened" => {
                left(&killed, "w0", &[]);
                left_at(&case.root.join("full"), &claim)
            }
            _ => left(&killed, "w0", &claim),
        };
        drop(killed);
        let next = opened(&plan, &worker, PEN, &locked).unwrap();
        let before = read(&plan.root).unwrap().unwrap();
        let kept = match displaced {
            "vacant" => aside.clone(),
            _ => run.join("w0"),
        };
        let (from, mut stage) = (run.clone(), 0);
        let observe = move |step| match (displaced, stage, step) {
            ("moved", 0, Step::List) => {
                stage = 1;
                std::fs::rename(&from, &aside).unwrap();
                std::fs::create_dir(&from).unwrap();
                std::fs::rename(aside.join("w0"), from.join("w0")).unwrap();
            }
            ("exchanged" | "reopened", 0, Step::Check) | ("exchanged", 1, Step::Open) => stage += 1,
            ("exchanged", 2, _) | ("reopened", 1, Step::Open) => {
                stage = 3;
                std::fs::rename(from.join("w0"), &aside).unwrap();
                std::fs::rename(&full, from.join("w0")).unwrap();
            }
            ("vacant", 0, Step::Check) => {
                stage = 1;
                std::fs::rename(from.join("w0"), &aside).unwrap();
            }
            _ => {}
        };
        if displaced == "absent" {
            std::fs::remove_dir_all(&run).unwrap();
        }
        let advanced = crate::store::fixture::observed(observe, || next.advance(None));
        let Some(reason) = reason else {
            advanced.unwrap();
            assert_eq!(read(&plan.root).unwrap().unwrap().next, 2);
            continue;
        };
        assert!(
            matches!(&advanced, Err(Error::Held(text)) if text.contains(reason)),
            "{displaced}: {advanced:?}"
        );
        assert_eq!(read(&plan.root).unwrap().unwrap(), before, "{displaced}");
        assert_eq!(before.last.as_ref().map(|last| last.run), Some(0));
        assert_eq!(names(&kept), ["first-failure.claim"]);
        assert!(findings(&plan.root).is_empty(), "{displaced}");
    }
}

#[test]
fn a_repair_holds_where_failures_left_its_name_behind_an_empty_or_staged_only_listing() {
    use crate::step::Step;
    for staged in [false, true] {
        session!(case, plan, worker, session);
        let (failures, away) = (plan.root.join("failures"), case.root.join("away"));
        let other = case.root.join("other");
        recorded_at(&other, "a claim");
        std::fs::create_dir(&failures).unwrap();
        if staged {
            std::fs::create_dir(failures.join("staged.tmp")).unwrap();
        }
        let mut keys = BTreeMap::new();
        repaired(session.root, &mut keys).unwrap();
        let mut listing = true;
        let observe = move |step| {
            if step == Step::List && std::mem::take(&mut listing) {
                std::fs::rename(&failures, &away).unwrap();
                std::fs::rename(other.join("failures"), &failures).unwrap();
            }
        };
        let held = crate::store::fixture::observed(observe, || repaired(session.root, &mut keys));
        assert!(
            matches!(&held, Err(Error::Held(text)) if text.contains("the repair listed")),
            "{staged}: {held:?}"
        );
        assert!(keys.is_empty(), "{staged}: {keys:?}");
        assert!(findings(&plan.root).is_empty(), "{staged}");
    }
}

/// Opening a FIFO read-only in blocking mode waits for a writer. If
/// intake stalls there, opening and dropping the writer lets intake
/// observe EOF and the test join its thread. Following a claim symlink
/// can import bytes from outside the artifact directory.
#[test]
fn intake_rejects_a_fifo_a_symlink_and_an_oversize_file_as_a_claim() {
    use std::os::unix::fs::OpenOptionsExt;
    let mut accepted = Vec::new();
    for kind in ["FIFO", "symlink", "oversize"] {
        session!(case, plan, worker, session);
        let artifacts = left(&session, "w0", &[("first-failure.input", "i")]);
        let claim = artifacts.join("first-failure.claim");
        match kind {
            "FIFO" => {
                let directory = std::fs::File::open(&artifacts).unwrap();
                crate::sys::mkfifo(&directory, c"first-failure.claim").unwrap();
            }
            "symlink" => {
                // The linked text is a stored key, so reading through
                // the link makes this failure a repeat.
                let stored = [
                    ("first-failure.input", "i"),
                    ("first-failure.claim", "outside\n"),
                ];
                filed(&session, &left(&session, "w1", &stored)).unwrap();
                let outside = case.root.join("outside");
                std::fs::write(&outside, "outside\n").unwrap();
                std::os::unix::fs::symlink(&outside, &claim).unwrap();
            }
            _ => {
                let file = std::fs::File::create(&claim).unwrap();
                file.set_len(ARTIFACT_BOUND + 1).unwrap();
            }
        }
        let records = || {
            let counts = std::fs::read(plan.root.join("fuzz.json")).unwrap();
            (findings(&plan.root), counts)
        };
        let before = records();
        let (refused, waited) = std::thread::scope(|scope| {
            let intake = scope.spawn(|| filed(&session, &artifacts));
            let deadline = Instant::now() + Duration::from_secs(10);
            while !intake.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            let waited = !intake.is_finished();
            // The writer's open fails until a reader holds the FIFO, so it
            // is tried until the intake thread ends.
            while waited && !intake.is_finished() {
                let mut writer = std::fs::OpenOptions::new();
                let writer = writer.write(true).custom_flags(libc::O_NONBLOCK);
                drop(writer.open(&claim));
                std::thread::sleep(Duration::from_millis(10));
            }
            (intake.join().unwrap(), waited)
        });
        let kept = names(&artifacts) == ["first-failure.claim", "first-failure.input"];
        if waited || refused.is_ok() || records() != before || !kept {
            accepted.push((kind, waited, format!("{refused:?}")));
        }
    }
    assert!(accepted.is_empty(), "{accepted:?}");
}

/// `other` doubles as the overflow key.
#[test]
fn a_claim_of_other_has_its_own_key_and_pauses_no_root() {
    session!(case, plan, worker, session, locked);
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "other\n"),
    ];
    for failures in [1, 2] {
        let artifacts = left(&session, "w0", &files);
        assert_eq!(filed(&session, &artifacts).unwrap().key, "claim: other");
        assert_eq!(session.stop.get(), None, "{failures}");
        assert!(names(&artifacts).is_empty(), "{failures}");
        assert_eq!(count(&plan.root, "claim: other"), Some(failures));
    }
    assert_eq!(count(&plan.root, OTHER), None);
    // The second `claim:` prefix distinguishes the literal claim
    // `claim: other` from the escaped key for `other`.
    let escaped = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "claim: other\n"),
    ];
    let artifacts = left(&session, "w1", &escaped);
    assert_eq!(
        filed(&session, &artifacts).unwrap().key,
        "claim: claim: other"
    );
    assert_eq!(count(&plan.root, "claim: other"), Some(2));
    drop(session);
    let next = started(&plan, &worker, PEN, &locked).map(|next| next.number);
    assert_eq!(next.ok(), Some(1));
}

/// Intake recovers from a partial trailing record in `findings.jsonl`:
/// a new key's line follows the last complete line.
#[test]
fn a_new_line_follows_a_complete_line() {
    session!(case, plan, worker, session);
    let files =
        |claim: &'static str| [("first-failure.input", "i"), ("first-failure.claim", claim)];
    filed(&session, &left(&session, "w0", &files("the first\n"))).unwrap();
    let list = plan.root.join("findings.jsonl");
    let whole = std::fs::read_to_string(&list).unwrap();
    std::fs::write(&list, format!("{whole}{{\"id\":\"to")).unwrap();
    filed(&session, &left(&session, "w1", &files("the second\n"))).unwrap();
    let keys: Vec<Value> = findings(&plan.root)
        .into_iter()
        .map(|line| line["key"].clone())
        .collect();
    assert_eq!(keys, ["the first", "the second"]);
}

/// A repeat of a key whose count is `u64::MAX` keeps that count and
/// removes the submitted artifacts.
#[test]
fn a_full_count_stays_full() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let full = ("a claim".to_owned(), u64::MAX);
    session.filing.lock().unwrap().record.keys.extend([full]);
    let artifacts = left(&session, "w1", &files);
    filed(&session, &artifacts).unwrap();
    assert_eq!(count(&plan.root, "a claim"), Some(u64::MAX));
    assert!(names(&artifacts).is_empty());
}

/// One run of `worker` on the root of `plan`, in pens under `host`, held
/// to `bounds`: the run's record.
fn fuzzed<'a>(plan: &'a Plan, worker: &'a Worker, host: &Delegation, bounds: Bounds) -> Value {
    super::super::tests::run(plan, worker, host, bounds)
}

/// Two workers that fail with one claim give one line and a count of 2,
/// each rerun runs alone in a fresh process into an empty directory and
/// reproduces the claim, and each failed worker is replaced for the time
/// left. Workers 0 and 1 fail here, and their replacements pass. The
/// rerun's script exits 3 unless its artifact directory is empty, and
/// the stored `rerun/` must hold the rerun's own claim and input, so a
/// rerun into a directory that holds the first run's files fails.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn two_workers_failing_alike_are_one_finding_and_each_is_replaced() {
    let _processes = processes();
    let host = Delegation::new("intake-alike");
    let case = Case::new();
    let mut plan = plan(&case, 2);
    plan.seconds = 30;
    let fail = failing("the input", "one claim");
    let fuzz = format!("case $artifacts in */w0|*/w1) {fail};; esac\n{PASSING}");
    let single = format!("[ -z \"$(ls \"$artifacts\")\" ] || exit 3\n{fail}");
    let worker = worker_with(&case, "worker.sh", &fuzz, COPYING, &single);
    let record = fuzzed(&plan, &worker, &host, BOUNDS);
    assert_eq!(record["ending"], "deadline");
    assert_eq!(record["failed"], 2);
    let workers = record["workers"].as_array().unwrap();
    assert_eq!(workers.len(), 4);
    let keyed = workers
        .iter()
        .filter(|worker| worker["key"] == "one claim")
        .count();
    let passed = workers.iter().filter(|worker| worker["code"] == 0).count();
    assert_eq!((keyed, passed), (2, 2));
    // Only the output filenames for each exit code matter; worker order
    // is irrelevant.
    let outputs = |code: i64| {
        let ended = workers.iter().filter(|worker| worker["code"] == code);
        let mut outputs: Vec<&str> = ended
            .map(|worker| worker["output"].as_str().unwrap_or_default())
            .collect();
        outputs.sort_unstable();
        outputs
    };
    assert_eq!(outputs(1), ["w0.stderr", "w1.stderr"]);
    assert_eq!(outputs(0), ["w2.stderr", "w3.stderr"]);
    let lines = findings(&plan.root);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["rerun"], "reproduced");
    assert_eq!(count(&plan.root, "one claim"), Some(2));
    let directory = plan.root.join("failures").join(id("one claim"));
    assert_eq!(
        names(&directory.join("rerun")),
        ["first-failure.claim", "first-failure.input"]
    );
}

/// Worker 0's rerun notes its start and polls for a nonempty
/// `findings.jsonl`, and worker 1 fails with its claim only once that
/// rerun is up, so the filing order distinguishes concurrent intake from
/// serialized intake.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn another_keys_intake_proceeds_during_a_rerun() {
    let _processes = processes();
    let host = Delegation::new("intake-parallel");
    let case = Case::new();
    let mut plan = plan(&case, 2);
    plan.seconds = 30;
    let (slow, quick) = (
        failing("slow", "a slow claim"),
        failing("quick", "a quick claim"),
    );
    let up = case.root.join("up");
    let fuzz = format!(
        "case $artifacts in\n*/w0) {slow};;\n*/w1) n=0\n\
         while [ ! -e '{up}' ] && [ $n -lt 100 ]; do sleep 0.1; n=$((n + 1)); done\n\
         [ -e '{up}' ] || exit 3\n{quick};;\n\
         esac\n{PASSING}",
        up = up.display()
    );
    let single = format!(
        "case $(cat \"$input\") in\nslow) : > '{}'; n=0\n\
         while [ ! -s '{}' ] && [ $n -lt 100 ]; do sleep 0.1; n=$((n + 1)); done\n{slow};;\n\
         esac\n{quick}",
        up.display(),
        plan.root.join("findings.jsonl").display()
    );
    let worker = worker_with(&case, "worker.sh", &fuzz, COPYING, &single);
    fuzzed(&plan, &worker, &host, BOUNDS);
    let filed: Vec<(Value, Value)> = findings(&plan.root)
        .into_iter()
        .map(|line| (line["key"].clone(), line["rerun"].clone()))
        .collect();
    assert_eq!(
        filed,
        [
            (json!("a quick claim"), json!("reproduced")),
            (json!("a slow claim"), json!("reproduced"))
        ]
    );
}

/// A run ends after 16 failed workers with the ending in its record and
/// no merge. The one worker here fails each time with its own claim.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_run_ends_after_sixteen_failed_workers() {
    let _processes = processes();
    let host = Delegation::new("intake-sixteen");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.seconds = 120;
    let fuzz = failing("$artifacts", "$artifacts").replace('\'', "\"");
    let worker = worker(&case, "worker.sh", &fuzz, COPYING);
    let record = fuzzed(&plan, &worker, &host, BOUNDS);
    assert_eq!(record["ending"], "failed workers");
    assert_eq!(record["failed"], FAILED);
    assert_eq!(record["workers"].as_array().unwrap().len(), FAILED as usize);
    assert_eq!(record["merge"], Value::Null);
    let lines = findings(&plan.root);
    assert_eq!(lines.len(), FAILED as usize);
    // The 16th failure's own rerun runs before its filing stops the run.
    assert!(lines.iter().all(|line| line["rerun"] == "unreproduced"));
}

/// A failed worker counts when it ends, before its rerun, and no worker
/// starts once 16 have failed. Worker 0 fails first and its rerun waits
/// for the run's stop. The other thread's worker and each replacement
/// fail with one claim once that rerun is up. The 15th of them is the
/// 16th failed worker: its filing stops the run, which ends worker 0's
/// rerun as `not run`, and no 17th worker starts.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn no_worker_starts_once_sixteen_have_failed() {
    let _processes = processes();
    let host = Delegation::new("intake-counted");
    let case = Case::new();
    let mut plan = plan(&case, 2);
    plan.seconds = 120;
    let up = case.root.join("up");
    let (slow, quick) = (
        failing("slow", "a slow claim"),
        failing("quick", "a quick claim"),
    );
    let fuzz = format!(
        "case $artifacts in\n*/w0) {slow};;\nesac\nn=0\n\
         while [ ! -e '{}' ] && [ $n -lt 100 ]; do sleep 0.1; n=$((n + 1)); done\n{quick}",
        up.display()
    );
    let single = format!(
        "case $(cat \"$input\") in\nslow) : > '{}'; while :; do sleep 0.05; done;;\nesac\n{quick}",
        up.display()
    );
    let worker = worker_with(&case, "worker.sh", &fuzz, COPYING, &single);
    let grace = Bounds {
        grace: Duration::from_secs(1),
        ..BOUNDS
    };
    let record = fuzzed(&plan, &worker, &host, grace);
    assert_eq!(record["ending"], "failed workers");
    assert_eq!(record["failed"], FAILED);
    assert_eq!(record["workers"].as_array().unwrap().len(), FAILED as usize);
    let filed: Vec<(Value, Value)> = findings(&plan.root)
        .into_iter()
        .map(|line| (line["key"].clone(), line["rerun"].clone()))
        .collect();
    assert_eq!(
        filed,
        [
            (json!("a quick claim"), json!("reproduced")),
            (json!("a slow claim"), json!("not run"))
        ]
    );
}

/// A rerun that passes is `unreproduced`, and a rerun with another claim
/// or, under the same claim, a bundle of another digest is `diverged`;
/// each failure is stored. A rerun whose bundle differs from the first
/// only in a diagnostic record is `reproduced`. Worker 0's rerun exits
/// 0, worker 1's fails with another claim, worker 2's keeps a bundle
/// with another semantic record, and worker 3's a bundle with its own
/// process ID in a diagnostic record.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_passing_rerun_is_unreproduced_and_another_claim_diverged() {
    let _processes = processes();
    let host = Delegation::new("intake-rerun");
    let case = Case::new();
    let mut plan = plan(&case, 3);
    plan.seconds = 30;
    // A bundle of one semantic record, then a diagnostic record whose
    // payload is the run's own.
    let bundled = |semantic: &str| {
        let fail = failing("bundled", "claim d");
        format!(
            "{{ printf '\\001%047d' {semantic}; printf '\\012%047d' $$; }} \\\n\
             > \"$artifacts/first-failure.bundle\"\n{fail}"
        )
    };
    let timed = |claim: &str| {
        let fail = failing("timed", claim);
        format!(
            "{{ printf '\\001%047d' 5; printf '\\012%047d' $$; }} \\\n\
             > \"$artifacts/first-failure.bundle\"\n{fail}"
        )
    };
    let fuzz = format!(
        "case $artifacts in\n*/w0) {};;\n*/w1) {};;\n*/w2) {};;\n*/w3) {};;\nesac\n{PASSING}",
        failing("passes", "claim a"),
        failing("differs", "claim b"),
        bundled("1"),
        timed("claim e")
    );
    let single = format!(
        "case $(cat \"$input\") in\npasses) exit 0;;\nbundled) {};;\ntimed) {};;\nesac\n{}",
        bundled("2"),
        timed("claim e"),
        failing("differs", "claim c")
    );
    let worker = worker_with(&case, "worker.sh", &fuzz, COPYING, &single);
    fuzzed(&plan, &worker, &host, BOUNDS);
    let mut reruns: Vec<(String, String)> = findings(&plan.root)
        .iter()
        .map(|line| {
            (
                line["key"].as_str().unwrap().into(),
                line["rerun"].as_str().unwrap().into(),
            )
        })
        .collect();
    reruns.sort();
    assert_eq!(
        reruns,
        [
            ("claim a".into(), "unreproduced".into()),
            ("claim b".into(), "diverged".into()),
            ("claim d".into(), "diverged".into()),
            ("claim e".into(), "reproduced".into())
        ]
    );
    for key in ["claim a", "claim b"] {
        assert!(
            plan.root
                .join("failures")
                .join(id(key))
                .join("input")
                .is_file()
        );
    }
}

/// A pen the kernel killed for memory gives the key `worker: out of
/// memory`, with no rerun since no input exists, and its record names
/// the archive's revision, toolchain, `dirty` and `untracked`. Worker 0
/// here reads zeroes past its pen's 64 MiB.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_pen_killed_for_memory_is_keyed_out_of_memory() {
    let _processes = processes();
    let host = Delegation::new("intake-memory");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.seconds = 30;
    let fuzz = format!("case $artifacts in */w0) exec tail /dev/zero;; esac\n{PASSING}");
    let worker = worker(&case, "worker.sh", &fuzz, COPYING);
    let record = fuzzed(&plan, &worker, &host, BOUNDS);
    assert_eq!(record["workers"][0]["key"], "worker: out of memory");
    let stored = plan.root.join("failures").join(id("worker: out of memory"));
    let stored = json(&stored.join("record.json"));
    assert_eq!(stored["rerun"], "not run");
    assert_eq!(stored["revision"], worker.provenance.revision.as_str());
    assert_eq!(stored["toolchain"], worker.provenance.toolchain.as_str());
    assert_eq!(
        (&stored["dirty"], &stored["untracked"]),
        (&json!(true), &json!(2))
    );
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_unclaimed_input_a_bound_kill_and_another_artifact_have_their_own_keys() {
    let _processes = processes();
    let host = Delegation::new("intake-keys");
    let case = Case::new();
    let mut plan = plan(&case, 3);
    plan.seconds = 30;
    let fuzz = format!(
        "case $artifacts in\n\
         */w0) printf i > \"$artifacts/first-failure.input\"; exit 1;;\n\
         */w1) head -c 2000000 /dev/zero >&2; sleep 60;;\n\
         */w2) printf l > \"$artifacts/other-0\"; exit 1;;\n\
         esac\n{PASSING}"
    );
    let worker = worker_with(&case, "worker.sh", &fuzz, COPYING, "exit 1");
    let bounds = Bounds {
        output: 1 << 20,
        ..BOUNDS
    };
    let record = fuzzed(&plan, &worker, &host, bounds);
    let mut keys: Vec<String> = record["workers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|worker| worker["key"].as_str().map(str::to_owned))
        .collect();
    keys.sort();
    let unclaimed = digest_key("i");
    assert_eq!(
        keys,
        [
            "libfuzzer: other artifact",
            unclaimed.as_str(),
            "worker: killed at a bound"
        ]
    );
    let mut reruns: Vec<(String, String)> = findings(&plan.root)
        .iter()
        .map(|line| {
            let text = |field: &str| line[field].as_str().unwrap().to_owned();
            (text("key"), text("rerun"))
        })
        .collect();
    reruns.sort();
    // A key without a claim is reproduced by a rerun that ends nonzero
    // without a claim, and a failure without an input has no rerun.
    let expected = [
        ("libfuzzer: other artifact", "reproduced"),
        (unclaimed.as_str(), "reproduced"),
        ("worker: killed at a bound", "not run"),
    ];
    assert_eq!(
        reruns,
        expected.map(|(key, rerun)| (key.to_owned(), rerun.to_owned()))
    );
}

/// A worker the run's forwarded stop ended is no failure: it gives no
/// finding and no count, whatever it exits with and also where its claim
/// cannot be read. The worker here exits 1
/// on SIGTERM; the test marks the run stopped once the worker started,
/// and leaves SIGTERM unblocked so the script takes it.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_worker_the_forwarded_stop_ended_gives_no_finding() {
    let _processes = processes();
    for (label, claimed) in [
        (
            "intake-stop",
            "printf 'a claim\\n' > \"$artifacts/first-failure.claim\"",
        ),
        (
            "intake-stop-unread",
            "mkdir \"$artifacts/first-failure.claim\"",
        ),
    ] {
        ended_by_the_stop(label, claimed);
    }
}

fn ended_by_the_stop(label: &str, claimed: &str) {
    let host = Delegation::new(label);
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.seconds = 30;
    let fuzz = format!(
        "trap 'exit 1' TERM\nprintf i > \"$artifacts/first-failure.input\"\n{claimed}\n\
         printf x > \"$artifacts.up\"\nwhile :; do sleep 0.05; done"
    );
    let worker = worker(&case, "worker.sh", &fuzz, COPYING);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let up = session.directory.join("w0.up");
    let ran = std::thread::scope(|scope| {
        scope.spawn(|| {
            awaited(std::slice::from_ref(&up), &session.stop);
            session.stop.set("signal").unwrap();
        });
        session.fuzzed(&host.root()).unwrap()
    });
    assert_eq!(ran.workers.len(), 1);
    assert_eq!(
        ran.workers[0].status.and_then(|status| status.code()),
        Some(1)
    );
    assert!(ran.workers[0].filed.is_none());
    assert!(!plan.root.join("failures").exists());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(
        names(&session.directory.join("w0")),
        ["first-failure.claim", "first-failure.input"]
    );
}

/// A rerun a stop interrupts stores its failure with `not run`. The
/// rerun here notes its start and waits; the test marks the run stopped
/// once it has started, and leaves SIGTERM unblocked so the script
/// takes it.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_interrupted_rerun_stores_its_failure_as_not_run() {
    let _processes = processes();
    let host = Delegation::new("intake-interrupted");
    let waits = "printf x > \"$artifacts.up\"\nwhile :; do sleep 0.05; done";
    let displaces =
        format!("mv \"$artifacts\" \"$artifacts.aside\"\nmkdir \"$artifacts\"\n{waits}");
    for (name, single, displaced) in [("kept.sh", waits, false), ("moved.sh", &displaces, true)] {
        let case = Case::new();
        let mut plan = plan(&case, 1);
        plan.seconds = 30;
        let worker = worker_with(&case, name, &failing("i", "a claim"), COPYING, single);
        let locked = claim(&plan.root).unwrap();
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        let failures = plan.root.join("failures");
        let stage = failures.join(format!("{}.tmp", id("a claim")));
        let up = stage.join("rerun.up");
        let ran = std::thread::scope(|scope| {
            scope.spawn(|| {
                awaited(std::slice::from_ref(&up), &session.stop);
                session.stop.set("signal").unwrap();
            });
            session.fuzzed(&host.root())
        });
        let lines = findings(&plan.root);
        if displaced {
            let held = ran.map(|ran| ran.ending);
            assert!(
                matches!(&held, Err(Error::Held(reason)) if reason.contains("rerun is another directory")),
                "{name}: {held:?}"
            );
            assert_eq!(lines, [] as [Value; 0], "{name}");
            assert_eq!(names(&failures), [format!("{}.tmp", id("a claim"))]);
            assert!(stage.join("rerun.aside").is_dir(), "{name}");
            continue;
        }
        ran.unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(
            (&lines[0]["key"], &lines[0]["rerun"]),
            (&json!("a claim"), &json!("not run"))
        );
        assert!(failures.join(id("a claim")).join("input").is_file());
    }
}

/// A failing input in the merge's artifact directory becomes a finding
/// when the merge exits 0, the merge is still adopted, and the run's
/// record holds the attempt count of the merge's `MERGE-OUTER` line. A
/// second failing input, which has a libFuzzer file and no claim, becomes
/// a finding under that file's key; the record keeps the first key. Its
/// rerun keeps a claim, so it reads `diverged`.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_failure_a_merge_retains_is_a_finding_and_its_attempts_are_recorded() {
    let _processes = processes();
    let host = Delegation::new("intake-merge");
    let case = Case::new();
    let plan = plan(&case, 1);
    let merge = format!(
        "printf m > \"$new/merged\"\nprintf other > \"$artifacts/crash-2\"\n\
         echo 'MERGE-OUTER: successful in 3 attempt(s)' >&2\n\
         mv \"$artifacts.stderr\" \"$artifacts.moved\"\n\
         echo 'MERGE-OUTER: successful in 9 attempt(s)' > \"$artifacts.stderr\"\n{}",
        failing("in the merge", "a merge claim").replace("exit 1", "exit 0")
    );
    let worker = worker_with(
        &case,
        "worker.sh",
        PASSING,
        &merge,
        &failing("i", "a merge claim"),
    );
    let record = fuzzed(&plan, &worker, &host, BOUNDS);
    assert_eq!(record["merge"]["adopted"], true);
    assert_eq!(record["merge"]["attempts"], 3);
    assert_eq!(record["merge"]["key"], "a merge claim");
    let stored = plan.root.join("failures").join(id("a merge claim"));
    let tail = std::fs::read_to_string(stored.join("stderr.tail")).unwrap();
    assert!(tail.contains("successful in 3 attempt"), "{tail}");
    let lines = findings(&plan.root);
    let filed: Vec<_> = lines
        .iter()
        .map(|line| (&line["key"], &line["rerun"]))
        .collect();
    assert_eq!(
        filed,
        [
            (&json!("a merge claim"), &json!("reproduced")),
            (&json!("libfuzzer: crash"), &json!("diverged")),
        ]
    );
    assert!(names(&plan.root.join("runs/0/merge")).is_empty());
}

/// The failure files a killed run left are rerun in a pen at the next
/// start when the archive is the same build, and stored with `not run`
/// when it is another build.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_killed_runs_failure_is_rerun_at_the_next_start_of_its_build() {
    let _processes = processes();
    let host = Delegation::new("intake-leftover");
    let case = Case::new();
    let plan = plan(&case, 1);
    let single = failing("i", "a claim");
    let worker = worker_with(&case, "worker.sh", PASSING, COPYING, &single);
    let mut newer = worker_with(&case, "newer.sh", PASSING, COPYING, &single);
    newer.build = Text::new(&"c".repeat(64)).unwrap();
    let locked = claim(&plan.root).unwrap();
    for (run, (archive, claim, rerun)) in [
        (&worker, "a claim\n", "reproduced"),
        (&newer, "another\n", "not run"),
    ]
    .into_iter()
    .enumerate()
    {
        let killed = started(&plan, &worker, PEN, &locked).unwrap();
        left(
            &killed,
            "w0",
            &[("first-failure.input", "i"), ("first-failure.claim", claim)],
        );
        drop(killed);
        let next = opened(&plan, archive, PEN, &locked).unwrap();
        next.watched(&host.root(), 1, |_, pen, slot| {
            next.advance(Some((pen, slot)))
        })
        .unwrap();
        let line = &findings(&plan.root)[run];
        assert_eq!(
            (&line["run"], &line["rerun"]),
            (&json!(2 * run), &json!(rerun))
        );
    }
}

/// The control of a started run of `single`, the script of the control
/// worker and its rerun: how the control ended, or its error, and the
/// cause of the run's stop when one is set.
fn controlled(
    case: &Case,
    plan: &Plan,
    host: &Delegation,
    name: &str,
    single: &str,
    locked: &crate::store::PrivateDir,
) -> (Result<Control, Error>, Option<&'static str>) {
    let worker = worker_with(case, name, PASSING, COPYING, single);
    let mut session = started(plan, &worker, PEN, locked).unwrap();
    session.bounds.output = 1 << 20;
    let caught = session.controlled(&host.root());
    (caught, session.stop.get().copied())
}

fn rooted() -> (Case, Plan, Worker, crate::store::PrivateDir) {
    let case = Case::new();
    let plan = plan(&case, 1);
    let locked = claim(&plan.root).unwrap();
    let prior = worker(&case, "prior.sh", PASSING, COPYING);
    let session = started(&plan, &prior, PEN, &locked).unwrap();
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    drop(session);
    std::fs::write(plan.root.join("corpus/seed"), "seed").unwrap();
    (case, plan, prior, locked)
}

/// A control run must preserve this snapshot of `root`.
fn records(root: &Path) -> impl PartialEq + std::fmt::Debug {
    let keys = read(root).unwrap().unwrap().keys;
    let list = std::fs::read(root.join("findings.jsonl")).unwrap();
    (
        snapshot(&root.join("failures")),
        list,
        keys,
        names(&root.join("corpus")),
    )
}

/// A caught control adds to the caught count and leaves the root's
/// `failures/` and `findings.jsonl` as they were, with its own finding
/// under `control/`; its worker and its rerun ran the `planted` target,
/// the worker on this run's `upload` seed. Then each control the checks
/// let through is missed: one whose rerun passes, which comes here
/// straight after the caught run, so nothing that run left under
/// `control/` satisfies the check; a planted worker that exits 0, with
/// no evidence and with the planted evidence kept; one that fails with
/// another `planted: ` claim; one whose claim is the text `other`; one
/// whose rerun keeps another bundle; and one the run killed at its output
/// bound after it kept the planted evidence, with a rerun that fails on
/// its own and with a rerun killed alike. The root's finding, list,
/// counts and corpus stay as they were throughout. Each miss sets no
/// stop, sets the alarm, which stays, and adds to the missed count.
/// Each miss case uses a separate root, and the alarm holds the next
/// start of that root.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_caught_control_is_counted_and_each_other_result_is_missed() {
    let _processes = processes();
    let host = Delegation::new("control");
    let (case, plan, _prior, locked) = rooted();
    let before = records(&plan.root);
    let (caught, stop) = controlled(&case, &plan, &host, "caught.sh", &planted(), &locked);
    assert_eq!((caught.unwrap(), stop), (Control::Caught, None));
    assert_eq!(records(&plan.root), before);
    assert_eq!(controls(&plan.root), (1, 0, false));
    let control = plan.root.join("control");
    assert_eq!(names(&control.join("failures")), [id(PLANTED)]);
    assert_eq!(findings(&control)[0]["rerun"], "reproduced");
    // The control worker ran `--fuzz planted --artifacts control/w --
    // runs/1/seeds/upload.input`, each path under the root, and its
    // rerun ran the same target on the staged input.
    let stored = control.join("failures").join(id(PLANTED));
    let seed = plan.root.join("runs/1/seeds/upload.input");
    let record = json(&stored.join("record.json"));
    let (artifacts, input) = (control.join("w"), seed.display().to_string());
    assert_eq!(
        record["worker"],
        json!(["--fuzz", "planted", "--artifacts", artifacts, "--", input])
    );
    let argv = |log: &Path| {
        let log = std::fs::read_to_string(log).unwrap();
        let line = log.lines().find(|line| line.starts_with("argv: "));
        line.unwrap().to_owned()
    };
    assert_eq!(
        argv(&stored.join("stderr.tail")),
        format!(
            "argv: planted {} {}",
            control.join("w").display(),
            seed.display()
        )
    );
    let staged = control
        .join("failures")
        .join(format!("{}.tmp", id(PLANTED)));
    assert_eq!(
        argv(&stored.join("rerun.stderr")),
        format!(
            "argv: planted {} {}",
            staged.join("rerun").display(),
            staged.join("input").display()
        )
    );
    let passes_rerun = format!(
        "case $artifacts in */rerun) {COUNTED}; exit 0;; esac\n{}",
        planted()
    );
    let other_bundle = planted().replace(
        "printf one",
        "case $artifacts in */rerun) printf two;; *) printf one;; esac",
    );
    let misses = [
        ("unreproduced.sh", passes_rerun, "unreproduced"),
        ("passing.sh", format!("{COUNTED}\nexit 0"), ""),
        // It keeps the planted evidence and exits 0; its rerun would fail.
        (
            "kept.sh",
            planted().replace(
                "exit 1",
                "case $artifacts in */rerun) exit 1;; esac\nexit 0",
            ),
            "",
        ),
        (
            "other.sh",
            planted().replace(PLANTED, "planted: infrastructure defect"),
            "reproduced",
        ),
        (
            "literal.sh",
            planted().replace(PLANTED, OTHER),
            "reproduced",
        ),
        ("diverged.sh", other_bundle, "diverged"),
        // It keeps the planted evidence, then writes past the output
        // bound and stays, so the run kills its pen; its rerun fails on
        // its own.
        (
            "flooded.sh",
            planted().replace(
                "exit 1",
                &format!("case $artifacts in */rerun) exit 1;; esac\n{FLOOD}"),
            ),
            "reproduced",
        ),
        // Its rerun is killed at the bound too.
        ("hung.sh", planted().replace("exit 1", FLOOD), "reproduced"),
    ];
    for (name, single, rerun) in misses {
        let (case, plan, prior, locked) = rooted();
        let before = records(&plan.root);
        let (caught, _) = controlled(&case, &plan, &host, "caught.sh", &planted(), &locked);
        assert_eq!(caught.unwrap(), Control::Caught, "{name}");
        let (caught, stop) = controlled(&case, &plan, &host, name, &single, &locked);
        assert_eq!((caught.unwrap(), stop), (Control::Missed, None), "{name}");
        assert_eq!(controls(&plan.root), (1, 1, true), "{name}");
        // The earlier run's directory and line were replaced by this
        // run's own.
        let lines = findings(&plan.root.join("control"));
        if rerun.is_empty() {
            assert!(lines.is_empty(), "{name}");
        } else {
            assert_eq!(lines.len(), 1, "{name}");
            assert_eq!(
                (&lines[0]["run"], &lines[0]["rerun"]),
                (&json!(2), &json!(rerun)),
                "{name}"
            );
        }
        assert_eq!(records(&plan.root), before, "{name}");
        let stored = snapshot(&plan.root);
        let next = started(&plan, &prior, PEN, &locked).map(|session| session.number);
        assert!(
            matches!(&next, Err(Error::Held(reason)) if reason.contains("control was missed")),
            "{name}: {next:?}"
        );
        assert_eq!(snapshot(&plan.root), stored, "{name}");
    }
}

/// A control worker with no counters line is a refusal with the control
/// counts unchanged, whatever the control's result: one that would be
/// caught and one that passes.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_control_worker_without_counters_is_refused_whatever_its_result() {
    let _processes = processes();
    let host = Delegation::new("control-counters");
    let case = Case::new();
    let plan = plan(&case, 1);
    let locked = claim(&plan.root).unwrap();
    let uncounted = planted().replace(REPORT, NEAR);
    let named = format!(
        "mv \"$artifacts.stderr\" \"$artifacts.moved\"\n\
         echo '{REPORT}' > \"$artifacts.stderr\"\nexit 0"
    );
    for (name, single, status) in [
        ("caught.sh", uncounted.as_str(), "exit status: 1"),
        ("passing.sh", "exit 0", "exit status: 0"),
        ("named.sh", named.as_str(), "exit status: 0"),
    ] {
        let (caught, _) = controlled(&case, &plan, &host, name, single, &locked);
        // The refusal names the output file and how the worker ended.
        assert!(
            matches!(&caught, Err(Error::Rejected(reason)) if reason.contains("coverage counters")
                && reason.contains("control/w.stderr") && reason.contains(status)),
            "{name}: {caught:?}"
        );
        assert_eq!(controls(&plan.root), (0, 0, false));
    }
}

/// A control a stop interrupts is neither caught nor missed: no count
/// changes, the alarm stays as it was and the last control's files stay
/// in place. The SIGINT here is pending at the call's start, after a
/// run whose control was caught.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_interrupted_control_changes_no_count_and_sets_no_alarm() {
    let _processes = processes();
    let host = Delegation::new("control-interrupted");
    let case = Case::new();
    let plan = plan(&case, 1);
    let locked = claim(&plan.root).unwrap();
    let (caught, _) = controlled(&case, &plan, &host, "caught.sh", &planted(), &locked);
    assert_eq!(caught.unwrap(), Control::Caught);
    let last = snapshot(&plan.root.join("control"));
    crate::sys::block_interruptions().unwrap();
    crate::sys::interrupt(libc::SIGINT).unwrap();
    let (caught, stop) = controlled(&case, &plan, &host, "worker.sh", &planted(), &locked);
    assert_eq!(
        (caught.unwrap(), stop),
        (Control::Interrupted, Some("signal"))
    );
    assert_eq!(controls(&plan.root), (1, 0, false));
    assert_eq!(snapshot(&plan.root.join("control")), last);
}

/// A stop that ends the running control worker, or the control's rerun,
/// leaves the control neither caught nor missed. The worker here waits
/// before its counters line and the rerun waits in place of failing; the
/// test marks the run stopped once each has started, and leaves SIGTERM
/// unblocked so the scripts take it. The stopped worker files nothing,
/// and the failure whose rerun was stopped is stored under `control/` as
/// `not run`.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_stop_during_the_control_or_its_rerun_changes_no_count() {
    let _processes = processes();
    let host = Delegation::new("control-stopped");
    let case = Case::new();
    let plan = plan(&case, 1);
    let locked = claim(&plan.root).unwrap();
    let waits = "printf x > \"$artifacts.up\"\nwhile :; do sleep 0.05; done";
    let moves = "mv \"$artifacts\" \"$artifacts.aside\"\nmkdir \"$artifacts\"\n\
                 printf x > \"$artifacts.moved\"\nwhile :; do sleep 0.05; done";
    let rerun_waits = format!("case $artifacts in */rerun) {waits};; esac\n{}", planted());
    let rerun_up = format!("control/failures/{}.tmp/rerun.up", id(PLANTED));
    for (name, single, up) in [
        ("worker.sh", waits, "control/w.up"),
        ("moved.sh", moves, "control/w.moved"),
        ("rerun.sh", rerun_waits.as_str(), rerun_up.as_str()),
    ] {
        let worker = worker_with(&case, name, PASSING, COPYING, single);
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        let up = plan.root.join(up);
        let (caught, seen) = std::thread::scope(|scope| {
            // The stop comes once the script is up, or after a minute
            // without it, which fails the test below.
            let stopper = scope.spawn(|| {
                let limit = std::time::Instant::now() + Duration::from_secs(60);
                while !up.exists() && std::time::Instant::now() < limit {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let seen = up.exists();
                let _ = session.stop.set("signal");
                seen
            });
            (session.controlled(&host.root()), stopper.join().unwrap())
        });
        assert!(seen, "{name}: {} never appeared", up.display());
        let control = plan.root.join("control");
        if name == "moved.sh" {
            assert!(
                matches!(&caught, Err(Error::Held(reason)) if reason.contains("w is another directory")),
                "{name}: {caught:?}"
            );
            assert_eq!(controls(&plan.root), (0, 0, false), "{name}");
            assert!(control.join("w.aside").is_dir(), "{name}");
            continue;
        }
        assert_eq!(caught.unwrap(), Control::Interrupted, "{name}");
        assert_eq!(controls(&plan.root), (0, 0, false), "{name}");
        if name == "worker.sh" {
            assert!(!control.join("failures").exists());
            continue;
        }
        let lines = findings(&control);
        assert_eq!(lines.len(), 1);
        assert_eq!(
            (&lines[0]["key"], &lines[0]["run"], &lines[0]["rerun"]),
            (&json!(PLANTED), &json!(session.number), &json!("not run"))
        );
        assert_eq!(names(&control.join("failures")), [id(PLANTED)]);
        assert!(!plan.root.join("findings.jsonl").exists());
    }
}

/// A run starts its fuzz workers only after a caught control. A missed
/// control gives a run with no worker and no merge whose record ends
/// `control missed`, the ending the command exits 1 for, and counts the
/// corpus as the run leaves it. A control worker with no counters line
/// is a refusal that starts no fuzz worker. A run whose control a
/// pending SIGINT keeps from starting ends `signal` with no worker, no
/// merge and the control counts as they were.
/// The missed control's run comes last on the root, because the alarm
/// holds every later start.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn the_workers_start_only_after_a_caught_control() {
    let _processes = processes();
    let host = Delegation::new("control-first");
    let case = Case::new();
    let plan = plan(&case, 1);
    let locked = claim(&plan.root).unwrap();
    let run = |name: &str, single: &str| {
        let worker = worker_with(&case, name, PASSING, COPYING, single);
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        let directory = session.directory.clone();
        // A corpus file that arrives after the run counted its start.
        std::fs::write(plan.root.join("corpus").join(name), name).unwrap();
        let ran = session.ran(&host.root());
        (
            ran.map(|ran| session.closed(&ran, Ok(())).unwrap()),
            directory,
        )
    };
    let (record, directory) = run("caught.sh", &planted());
    let record = record.unwrap();
    assert_eq!(record["ending"], "deadline");
    assert_eq!(record["workers"].as_array().unwrap().len(), 1);
    assert!(directory.join("w0").is_dir());
    let (refused, directory) = run("uncounted.sh", "exit 1");
    assert!(matches!(refused, Err(Error::Rejected(_))), "{refused:?}");
    assert_eq!(names(&directory), ["seeds"]);
    let counts = controls(&plan.root);
    crate::sys::block_interruptions().unwrap();
    crate::sys::interrupt(libc::SIGINT).unwrap();
    let (record, directory) = run("interrupted.sh", &planted());
    let record = record.unwrap();
    assert_eq!(record["ending"], "signal");
    assert_eq!(
        (&record["workers"], &record["merge"]),
        (&json!([]), &Value::Null)
    );
    assert_eq!(names(&directory), ["run.json", "seeds"]);
    assert_eq!(controls(&plan.root), counts);
    let (record, directory) = run("missed.sh", &format!("{COUNTED}\nexit 0"));
    let record = record.unwrap();
    assert_eq!(record["ending"], MISSED);
    assert_eq!(
        (&record["workers"], &record["merge"]),
        (&json!([]), &Value::Null)
    );
    let before = record["corpus"]["before"].as_u64().unwrap();
    assert_eq!(record["corpus"]["after"], json!(before + 1));
    assert_eq!(json(&directory.join("run.json")), record);
    assert_eq!(names(&directory), ["run.json", "seeds"]);
}

/// A gate that fails before it starts the control's rerun holds the run.
/// The rerun's worker never ran, so the control counts and the alarm stay
/// as they were and `control/` lists no finding.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_control_rerun_whose_gate_failed_is_held_uncounted() {
    let _processes = processes();
    let host = Delegation::new("control-gate");
    let (case, plan, _prior, locked) = rooted();
    let worker = worker_with(&case, "caught.sh", PASSING, COPYING, &planted());
    std::fs::write(&worker.gate, failing_gate("*/rerun\\ *")).unwrap();
    let mut session = started(&plan, &worker, PEN, &locked).unwrap();
    session.bounds.output = 1 << 20;
    let held = session.controlled(&host.root());
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("os error 2")),
        "{held:?}"
    );
    assert_eq!(controls(&plan.root), (0, 0, false));
    assert!(findings(&plan.root.join("control")).is_empty());
}

#[test]
fn a_control_directory_that_left_its_name_is_judged_held_with_the_counts_unchanged() {
    session!(case, plan, worker, session);
    let control = control(&plan.root);
    let stored = claimed(&session, PLANTED);
    judged_as(&plan.root, "reproduced");
    let caught = Filed {
        key: stored.key,
        rerun: Some("reproduced"),
        cut: false,
        kept: false,
    };
    let (named, aside) = (plan.root.join("control"), plan.root.join("aside"));
    let displaced = |filed: Option<&Filed>, state: &str| {
        let held = session.judged(&control, filed);
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains("control gives another")),
            "{state}: {held:?}"
        );
        assert_eq!(controls(&plan.root), (0, 0, false), "{state}");
    };
    std::fs::rename(&named, &aside).unwrap();
    std::fs::create_dir(&named).unwrap();
    displaced(None, "another directory");
    displaced(Some(&caught), "another directory behind a stored control");
    std::fs::remove_dir(&named).unwrap();
    displaced(Some(&caught), "a vacant name");
    std::os::unix::fs::symlink(&aside, &named).unwrap();
    displaced(Some(&caught), "a link to the made directory");
    std::fs::remove_file(&named).unwrap();
    std::fs::rename(&aside, &named).unwrap();
    let judged = session.judged(&control, Some(&caught)).unwrap();
    assert_eq!(judged, Control::Caught);
    assert_eq!(controls(&plan.root), (1, 0, false));
}

#[test]
fn a_control_directory_displaced_during_the_judgment_s_reads_is_held_uncounted() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let control = control(&plan.root);
    let stored = claimed(&session, PLANTED);
    judged_as(&plan.root, "reproduced");
    let caught = Filed {
        key: stored.key,
        rerun: Some("reproduced"),
        cut: false,
        kept: false,
    };
    let (named, aside) = (plan.root.join("control"), plan.root.join("aside"));
    for filed in [None, Some(&caught)] {
        let judge = || session.judged(&control, filed);
        let (judged, reached) = crate::store::fixture::scripted([], judge);
        judged.expect("the judgment returns").unwrap();
        let store = reached.iter().position(|step| *step == Step::Rename);
        let ahead = &reached[..store.expect("the judgment stores its count")];
        let compared = ahead.iter().rposition(|step| *step == Step::Check);
        let compared = compared.expect("the judgment compares control with its name");
        assert!(
            compared > 0,
            "premise: {filed:?}: a read precedes the comparison"
        );
        let counted = controls(&plan.root);
        for at in 0..=compared {
            let (from, to, mut step) = (named.clone(), aside.clone(), 0);
            let observe = move |_| {
                if step == at {
                    std::fs::rename(&from, &to).unwrap();
                    std::fs::create_dir(&from).unwrap();
                }
                step += 1;
            };
            let judge = || session.judged(&control, filed);
            let held = crate::store::fixture::observed(observe, judge);
            assert!(aside.is_dir(), "premise: {filed:?}: step {at} is reached");
            assert!(
                matches!(&held, Err(Error::Held(reason)) if reason.contains("control gives another")),
                "{filed:?}, step {at}: {held:?}"
            );
            assert_eq!(controls(&plan.root), counted, "{filed:?}, step {at}");
            std::fs::remove_dir(&named).unwrap();
            std::fs::rename(&aside, &named).unwrap();
        }
    }
}

/// `session.controlled` returns `Error::Held` when `control/` names a
/// directory other than the one the session opened.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_control_directory_moved_aside_under_its_worker_is_held_unfiled_and_uncounted() {
    let _processes = processes();
    let host = Delegation::new("control-moved");
    let (case, plan, _prior, locked) = rooted();
    let moved = format!(
        "{COUNTED}\nroot=${{artifacts%/control/w}}\nmv \"$root/control\" \"$root/aside\"\n\
         mkdir -p \"$root/control/w\"\necho '{REPORT}' > \"$root/control/w.stderr\"\n\
         artifacts=\"$root/control/w\"\n{}",
        failing("i", PLANTED)
    );
    let worker = worker_with(&case, "moved.sh", PASSING, COPYING, &moved);
    let mut session = started(&plan, &worker, PEN, &locked).unwrap();
    session.bounds.output = 1 << 20;
    let held = session.controlled(&host.root());
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("control gives another")),
        "{held:?}"
    );
    assert_eq!(controls(&plan.root), (0, 0, false));
    assert!(findings(&plan.root.join("aside")).is_empty());
    assert!(findings(&plan.root.join("control")).is_empty());
    let kept = names(&plan.root.join("control/w"));
    assert_eq!(kept, ["first-failure.claim", "first-failure.input"]);
}

/// If `runs/0` names a different directory when the worker exits, the
/// supervisor holds the run and leaves the failure artifacts in the
/// replacement directory.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_run_directory_moved_aside_under_a_worker_is_held_unfiled_and_uncounted() {
    let _processes = processes();
    let host = Delegation::new("run-moved-worker");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.seconds = 30;
    let moved = format!(
        "run=${{artifacts%/w0}}\nroot=${{run%/runs/0}}\nmv \"$run\" \"$root/aside\"\n\
         mkdir -p \"$run/w0\"\n{}",
        failing("the input", "a claim")
    );
    let fuzz = format!("case $artifacts in */w0) {moved};; esac\n{PASSING}");
    let worker = worker_with(&case, "moved.sh", &fuzz, COPYING, "exit 1");
    crate::sys::block_interruptions().unwrap();
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let held = session.fuzzed(&host.root()).map(|ran| ran.ending);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("runs/0 gives another")),
        "{held:?}"
    );
    let failed = session.failed.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(failed, 0);
    assert!(findings(&plan.root).is_empty());
    assert!(read(&plan.root).unwrap().unwrap().keys.is_empty());
    assert!(!plan.root.join("failures").exists());
    let kept = names(&plan.root.join("runs/0/w0"));
    assert_eq!(kept, ["first-failure.claim", "first-failure.input"]);
    assert!(names(&plan.root.join("aside/w0")).is_empty());
    let last = read(&plan.root).unwrap().unwrap().last.unwrap();
    assert_eq!((last.run, last.refused), (0, vec!["0".to_owned()]));
}

/// If `runs/0` names a different directory when the merge exits, the
/// supervisor holds the run, leaves the merge's failure artifacts in the
/// replacement directory and keeps the corpus in place.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_run_directory_moved_aside_under_the_merge_is_held_unfiled_and_unadopted() {
    let _processes = processes();
    let host = Delegation::new("run-moved-merge");
    let case = Case::new();
    let plan = plan(&case, 1);
    let merge = format!(
        "run=${{artifacts%/merge}}\nroot=${{run%/runs/0}}\nmv \"$run\" \"$root/aside\"\n\
         mkdir -p \"$run/merge\"\nprintf m > \"$new/merged\"\n{}",
        failing("in the merge", "a merge claim").replace("exit 1", "exit 0")
    );
    let worker = worker_with(&case, "moved.sh", PASSING, &merge, "exit 1");
    crate::sys::block_interruptions().unwrap();
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    std::fs::write(plan.root.join("corpus/seed"), "seed").unwrap();
    let held = session.fuzzed(&host.root()).map(|ran| ran.ending);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("runs/0 gives another")),
        "{held:?}"
    );
    assert!(findings(&plan.root).is_empty());
    assert!(read(&plan.root).unwrap().unwrap().keys.is_empty());
    assert!(!plan.root.join("failures").exists());
    let kept = names(&plan.root.join("runs/0/merge"));
    assert_eq!(kept, ["first-failure.claim", "first-failure.input"]);
    assert!(names(&plan.root.join("aside/merge")).is_empty());
    assert_eq!(names(&plan.root.join("corpus")), ["seed"]);
    assert_eq!(names(&plan.root.join("corpus.new")), ["merged"]);
    let last = read(&plan.root).unwrap().unwrap().last.unwrap();
    assert_eq!((last.run, last.refused), (0, vec!["0".to_owned()]));
}

/// If `failures/ID.tmp` names a different directory when the rerun exits,
/// intake holds the failure before reading `rerun/` or renaming
/// `failures/ID.tmp` to publish the key's directory.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_staged_directory_moved_aside_under_its_rerun_is_held_with_no_verdict_and_no_rename() {
    let _processes = processes();
    let host = Delegation::new("intake-rerun-moved");
    let case = Case::new();
    let plan = plan(&case, 1);
    let moved = "stage=${artifacts%/rerun}\nroot=${stage%/failures/*}\n\
                 mv \"$stage\" \"$root/aside\"\nmkdir -p \"$stage/rerun\"\nexit 1";
    let worker = worker_with(&case, "worker.sh", PASSING, COPYING, moved);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let artifacts = left(&session, "w0", &[("first-failure.input", "the input")]);
    let (run, arguments) = (session.held_run().unwrap(), ["--fuzz".into()]);
    let failure = Failure::new("campaign", &arguments, &run, OsStr::new("w0")).unwrap();
    let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
    let slot = std::sync::Mutex::new(None);
    let (base, origin) = (session.base(), session.origin());
    let held = session.intake(&base, &origin, &failure, Some((&pen, &slot)));
    drop(slot);
    let pen = Arc::into_inner(pen).expect("the case holds the pen alone");
    pen.remove().unwrap();
    let key = &digest_key("the input");
    let staged = format!("failures/{}.tmp gives another", id(key));
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains(&staged)),
        "{held:?}"
    );
    assert!(plan.root.join("aside/rerun.stderr").exists());
    assert!(!plan.root.join("failures").join(id(key)).exists());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, key), None);
    assert!(session.filing.lock().unwrap().storing.is_empty());
    assert_eq!(names(&artifacts), ["first-failure.input"]);
}

#[test]
fn a_failed_sync_ahead_of_a_missed_control_s_record_leaves_the_counts_and_the_alarm() {
    use crate::step::{Outcome, Script, Step};
    session!(case, plan, worker, session);
    let control = control(&plan.root);
    crate::step::install(Some(Script {
        nth: Some((Step::SyncFilesystem, 0, Outcome::Errno(libc::EIO))),
        ..Default::default()
    }));
    let held = session.judged(&control, None);
    let reached = crate::step::install(None).unwrap().reached;
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
    assert_eq!(reached.last(), Some(&Step::SyncFilesystem), "{reached:?}");
    let filing = session.filing.lock().unwrap();
    let record = &filing.record;
    assert_eq!((record.control.missed, record.alarm), (0, false));
    drop(filing);
    assert_eq!(controls(&plan.root), (0, 0, false));
    assert_eq!(session.judged(&control, None).unwrap(), Control::Missed);
    assert_eq!(controls(&plan.root), (0, 1, true));
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_failed_sync_of_a_rerun_s_output_holds_its_finding_unpublished_and_uncounted() {
    use crate::step::{Outcome, Script, Step};
    let _processes = processes();
    let host = Delegation::new("intake-rerun-sync");
    let kept = "printf 'the input' > \"$artifacts/first-failure.input\"\n\
                printf '%s\\n' 'a claim' > \"$artifacts/first-failure.claim\"\n";
    let single = format!("echo 'the rerun ran' >&2\n{kept}exit 1");
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let rerun = |failed: Option<usize>| {
        let case = Case::new();
        let plan = plan(&case, 1);
        let worker = worker_with(&case, "worker.sh", PASSING, COPYING, &single);
        let locked = claim(&plan.root).unwrap();
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        let artifacts = left(&session, "w0", &files);
        let (run, arguments) = (session.held_run().unwrap(), ["--fuzz".into()]);
        let failure = Failure::new("campaign", &arguments, &run, OsStr::new("w0")).unwrap();
        let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
        let slot = std::sync::Mutex::new(None);
        crate::step::install(Some(Script {
            nth: failed.map(|sync| (Step::SyncFilesystem, sync, Outcome::Errno(libc::EIO))),
            ..Default::default()
        }));
        let (base, origin) = (session.base(), session.origin());
        let filed = session.intake(&base, &origin, &failure, Some((&pen, &slot)));
        let reached = crate::step::install(None).unwrap().reached;
        drop(slot);
        let pen = Arc::into_inner(pen).expect("the case holds the pen alone");
        pen.remove().unwrap();
        let stored = plan.root.join("failures").join(id("a claim")).exists();
        let listed = findings(&plan.root).len();
        (
            filed,
            reached,
            (stored, listed, count(&plan.root, "a claim")),
            names(&artifacts),
        )
    };
    let (filed, reached, state, kept) = rerun(None);
    assert_eq!(filed.unwrap().rerun, Some("reproduced"));
    assert_eq!(state, (true, 1, Some(1)));
    assert!(kept.is_empty(), "{kept:?}");
    let at = |step: Step| {
        let reached = reached.iter().enumerate();
        reached.filter(move |(_, reached)| **reached == step)
    };
    let staged = at(Step::Rename).nth(1).expect("the claim's rename").0;
    let barriers: Vec<usize> = at(Step::SyncFilesystem).map(|(sync, _)| sync).collect();
    let [barrier] = barriers[..] else {
        panic!("one sync of the file system behind the rerun: {reached:?}");
    };
    assert!(staged < barrier, "premise: {reached:?}");
    let next = at(Step::Rename).nth(2).expect("the tail's rename").0;
    assert!(barrier < next, "premise: {reached:?}");
    assert!(
        reached[staged..barrier].contains(&Step::Write),
        "the sync follows the rerun's admission to its pen: {reached:?}"
    );
    assert_eq!(
        reached[barrier + 1],
        Step::Open,
        "the sync precedes the read of the worker's output: {reached:?}"
    );
    let (held, reached, state, kept) = rerun(Some(0));
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
    assert_eq!(reached.last(), Some(&Step::SyncFilesystem), "{reached:?}");
    assert_eq!(state, (false, 0, None));
    assert_eq!(kept, files.map(|(file, _)| file));
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_link_at_failures_behind_the_staging_takes_no_output_file_of_the_rerun() {
    use crate::step::Step;
    let _processes = processes();
    let host = Delegation::new("intake-rerun-link");
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker_with(&case, "worker.sh", PASSING, COPYING, "exit 1");
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    left(&session, "w0", &files);
    let (run, arguments) = (session.held_run().unwrap(), ["--fuzz".into()]);
    let failure = Failure::new("campaign", &arguments, &run, OsStr::new("w0")).unwrap();
    let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
    let slot = std::sync::Mutex::new(None);
    let staged = format!("{}.tmp", id("a claim"));
    let (failures, moved) = (plan.root.join("failures"), plan.root.join("moved"));
    let outside = case.root.join("outside");
    std::fs::create_dir_all(outside.join(&staged).join("rerun")).unwrap();
    let (from, to, target, mut swap) = (failures.clone(), moved.clone(), outside.clone(), true);
    let observe = move |step| {
        if step == Step::Rename && std::mem::take(&mut swap) {
            std::fs::rename(&from, &to).unwrap();
            std::os::unix::fs::symlink(&target, &from).unwrap();
        }
    };
    let held = crate::store::fixture::observed(observe, || {
        let (base, origin) = (session.base(), session.origin());
        session.intake(&base, &origin, &failure, Some((&pen, &slot)))
    });
    drop(slot);
    let pen = Arc::into_inner(pen).expect("the case holds the pen alone");
    pen.remove().unwrap();
    assert!(failures.is_symlink(), "premise: the link stands");
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("failures")),
        "{held:?}"
    );
    assert!(!outside.join(&staged).join("rerun.stderr").exists());
    assert!(moved.join(&staged).join("rerun.stderr").exists());
    let argv = std::fs::read_to_string(outside.join(&staged).join("rerun.argv")).unwrap();
    let started_in = moved.join(&staged);
    assert!(
        argv.lines().any(|line| Path::new(line) == started_in),
        "the rerun starts in the staged directory: {argv}"
    );
}

/// Intake returns `Error::Held` when a writer appends to the failing
/// input during its read, before a key is reserved or counted. The worker
/// retains the input, including the appended bytes.
#[test]
fn a_failing_input_that_grows_during_its_read_is_held_unstaged() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &[("first-failure.input", "the input")]);
    let input = artifacts.join("first-failure.input");
    let writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&input)
        .unwrap();
    let mut grow = Some(writer);
    let observe = move |step| {
        if step == Step::Read
            && let Some(mut file) = grow.take()
        {
            io::Write::write_all(&mut file, b" and more").unwrap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    let key = &digest_key("the input");
    assert!(!plan.root.join("failures").join(id(key)).exists());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, key), None);
    assert!(session.filing.lock().unwrap().storing.is_empty());
    assert_eq!(names(&artifacts), ["first-failure.input"]);
    assert_eq!(std::fs::read(&input).unwrap(), b"the input and more");
}

/// When the worker rewrites the input and the claim by path at the first
/// `Step::Mkdir`, staging preserves the input and claim bytes that intake
/// read.
#[test]
fn staging_stores_the_bytes_intake_read() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let rewritten = artifacts.clone();
    let mut rewrite = true;
    let observe = move |step| {
        if step == Step::Mkdir && std::mem::take(&mut rewrite) {
            std::fs::write(rewritten.join("first-failure.input"), "the other").unwrap();
            std::fs::write(rewritten.join("first-failure.claim"), "b claim\n").unwrap();
        }
    };
    let filed = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert_eq!(filed.unwrap().key, "a claim");
    let stored = plan.root.join("failures").join(id("a claim"));
    assert_eq!(std::fs::read(stored.join("input")).unwrap(), b"the input");
    assert_eq!(std::fs::read(stored.join("claim")).unwrap(), b"a claim\n");
    assert_eq!(count(&plan.root, "a claim"), Some(1));
}

/// At `KEYS - 1` stored keys and one key staging at the root,
/// `filing.admitted` returns `Ok(Admitted::Staged)` for a distinct new
/// root key. Once the staging fails, the new key takes the slot; once the
/// staging publishes, a new key goes to `other`. Under another base,
/// `filing.admitted` reserves the new key at once.
#[test]
fn a_new_key_at_the_bound_waits_for_the_stagings_that_decide_it() {
    let case = Case::new();
    let mut filing = Filing {
        record: super::super::Record::default(),
        storing: BTreeSet::new(),
        refused: BTreeSet::new(),
        charged: BTreeSet::new(),
    };
    for number in 0..KEYS - 1 {
        filing.record.keys.insert(format!("key {number}"), 1);
    }
    let staging = (case.root.clone(), "the staging".to_owned());
    filing.storing.insert(staging.clone());
    let (root, held) = (held_at(&case.root), control(&case.root));
    let control = case.root.join("control");
    let (base, controlled) = (
        Base {
            dir: &root,
            path: &case.root,
        },
        Base {
            dir: &held,
            path: &control,
        },
    );
    let waits = admitted_read(&mut filing, &base, true, "the next", &mut None);
    assert!(matches!(waits, Ok(Admitted::Staged)), "{waits:?}");
    assert_eq!(filing.storing, BTreeSet::from([staging.clone()]));
    let under = admitted_read(&mut filing, &controlled, false, "the next", &mut None);
    assert!(
        matches!(&under, Ok(Admitted::Reserved(key)) if key == "the next"),
        "{under:?}"
    );
    filing.storing.clear();
    let freed = admitted_read(&mut filing, &base, true, "the next", &mut None);
    assert!(
        matches!(&freed, Ok(Admitted::Reserved(key)) if key == "the next"),
        "{freed:?}"
    );
    filing.storing.clear();
    filing.record.keys.insert("the staging".to_owned(), 1);
    let full = admitted_read(&mut filing, &base, true, "the last", &mut None);
    assert!(
        matches!(&full, Ok(Admitted::Reserved(key)) if key == OTHER),
        "{full:?}"
    );
}

/// A failed append behind the rename of a new key's directory keeps the
/// key counted toward the bound. The number of recorded keys therefore
/// matches the number of directories under `failures`, and the next
/// intake of the key raises its count to 2.
#[test]
fn a_failed_append_behind_the_rename_keeps_the_key_counted() {
    use crate::step::{Outcome, Script, Step};
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    crate::step::install(Some(Script {
        nth: Some((Step::Write, 0, Outcome::Errno(libc::EIO))),
        ..Default::default()
    }));
    let refused = filed(&session, &artifacts);
    let reached = crate::step::install(None).unwrap().reached;
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    let renamed = reached.iter().rposition(|step| *step == Step::Rename);
    assert!(
        renamed < reached.iter().position(|step| *step == Step::Write),
        "premise: the append fails behind the directory's rename: {reached:?}"
    );
    let failures = plan.root.join("failures");
    assert!(failures.join(id("a claim")).is_dir());
    assert!(findings(&plan.root).is_empty());
    let filing = session.filing.lock().unwrap();
    assert_eq!(filing.record.keys.get("a claim"), Some(&1));
    assert!(filing.storing.is_empty(), "{:?}", filing.storing);
    assert_eq!(filing.record.keys.len(), names(&failures).len());
    drop(filing);
    filed(&session, &artifacts).unwrap();
    assert_eq!(count(&plan.root, "a claim"), Some(2));
}

/// Intake must refuse the FIFO at `findings.jsonl` within 10 seconds while
/// the FIFO has no reader, and the FIFO stays. A reader opened after that
/// bound releases an intake that waits on the FIFO, and the saved timeout
/// still fails the test after the intake thread exits.
#[test]
fn a_fifo_at_the_findings_list_is_refused_without_a_wait() {
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let root = std::fs::File::open(&plan.root).unwrap();
    crate::sys::mkfifo(&root, c"findings.jsonl").unwrap();
    let list = plan.root.join("findings.jsonl");
    let (sent, ends) = std::sync::mpsc::channel();
    let mut reader = None;
    let ended = std::thread::scope(|scope| {
        scope.spawn(|| sent.send(filed(&session, &artifacts)).unwrap());
        let ended = ends.recv_timeout(Duration::from_secs(10));
        if ended.is_err() {
            let mut open = std::fs::OpenOptions::new();
            reader = open
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&list)
                .ok();
        }
        ended
    });
    drop(reader);
    let refused = ended.expect("the intake ends with no wait on the FIFO");
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("no regular file")),
        "{refused:?}"
    );
    let status = std::fs::symlink_metadata(&list).unwrap();
    assert!(status.file_type().is_fifo());
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

/// The fixture starts with `entry` matching the failing input and writes
/// `rewrite` to `entry` by path at the discard's second `Step::Read`. It
/// returns the discard result, the corpus names, and the bytes read from
/// `entry` (an empty vector on read error).
fn rewritten_during_its_comparison(
    case: &Case,
    rewrite: &'static str,
) -> (Result<(), Error>, Vec<String>, Vec<u8>) {
    use crate::step::Step;
    let base = case.root.join(rewrite.replace(' ', "-"));
    let artifacts = base.join("artifacts");
    std::fs::create_dir_all(base.join("corpus")).unwrap();
    std::fs::create_dir(&artifacts).unwrap();
    let entry = base.join("corpus/entry");
    std::fs::write(&entry, "the input").unwrap();
    let input = artifacts.join("first-failure.input");
    std::fs::write(&input, "the input").unwrap();
    let (written, mut reads) = (entry.clone(), 0);
    let observe = move |step| {
        reads += usize::from(step == Step::Read);
        if step == Step::Read && reads == 2 {
            std::fs::write(&written, rewrite).unwrap();
        }
    };
    let discard = || discarded_alone(&base, &artifacts, &[input.as_path()], Some(b"the input"));
    let result = crate::store::fixture::observed(observe, discard);
    let corpus = names(&base.join("corpus"));
    (result, corpus, std::fs::read(&entry).unwrap_or_default())
}

/// When a worker cuts a corpus entry short by path during its comparison,
/// the discard leaves the shortened `entry` as the sole corpus entry.
#[test]
fn a_corpus_entry_cut_short_during_its_comparison_stays() {
    let case = Case::new();
    let (result, corpus, entry) = rewritten_during_its_comparison(&case, "the");
    result.expect("the discard passes");
    assert_eq!((corpus, entry), (vec!["entry".to_owned()], b"the".to_vec()));
}

/// When a worker makes a same-length rewrite by path during comparison,
/// the discard leaves the rewritten `entry` as the sole corpus entry.
#[test]
fn a_corpus_entry_rewritten_during_its_comparison_stays() {
    let case = Case::new();
    let (result, corpus, entry) = rewritten_during_its_comparison(&case, "the other");
    result.expect("the discard passes");
    let kept = (vec!["entry".to_owned()], b"the other".to_vec());
    assert_eq!((corpus, entry), kept);
}

#[test]
fn an_entry_under_an_intake_name_is_compared_as_any_other_entry() {
    let case = Case::new();
    let artifacts = case.root.join("artifacts");
    std::fs::create_dir_all(case.root.join("corpus")).unwrap();
    std::fs::create_dir(&artifacts).unwrap();
    for (name, bytes) in [
        ("entry", "the input"),
        ("entry.intake", "the input"),
        ("other", "the 1nput"),
        ("other.intake", "the 2nput"),
    ] {
        std::fs::write(case.root.join("corpus").join(name), bytes).unwrap();
    }
    let input = artifacts.join("first-failure.input");
    std::fs::write(&input, "the input").unwrap();
    discarded_alone(
        &case.root,
        &artifacts,
        &[input.as_path()],
        Some(b"the input"),
    )
    .unwrap();
    let corpus = case.root.join("corpus");
    assert_eq!(names(&corpus), ["other", "other.intake"]);
    assert_eq!(std::fs::read(corpus.join("other")).unwrap(), b"the 1nput");
    let moved = std::fs::read(corpus.join("other.intake")).unwrap();
    assert_eq!(moved, b"the 2nput");
    assert!(!input.exists());
}

#[test]
fn an_entry_a_worker_writes_behind_its_comparison_returns_to_the_corpus_at_the_settle() {
    use std::os::unix::fs::FileExt;
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    for name in ["copy", "grown", "rewritten"] {
        std::fs::write(corpus.join(name), "the input").unwrap();
    }
    let writer = |name: &str| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).open(corpus.join(name)).unwrap()
    };
    let (grown, rewritten) = (writer("grown"), writer("rewritten"));
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
    let held = plan.root.join("corpus.intake");
    assert_eq!(names(&held).len(), 3);
    grown.write_all_at(b" and more", 9).unwrap();
    rewritten.write_all_at(b"THE", 0).unwrap();
    drop((grown, rewritten));
    session.settled().unwrap();
    assert_eq!(names(&corpus), ["grown", "rewritten"]);
    let read = |name: &str| std::fs::read(corpus.join(name)).unwrap();
    assert_eq!(read("grown"), b"the input and more");
    assert_eq!(read("rewritten"), b"THE input");
    assert!(names(&held).is_empty(), "{:?}", names(&held));
    session.settled().unwrap();
    assert_eq!(names(&corpus), ["grown", "rewritten"]);
}

#[test]
fn a_held_entry_returns_under_its_generated_name_where_a_newer_entry_holds_its_name() {
    use std::os::unix::fs::FileExt;
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("entry"), "the input").unwrap();
    let mut options = std::fs::OpenOptions::new();
    let writer = options.write(true).open(corpus.join("entry")).unwrap();
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    writer.write_all_at(b"THE", 0).unwrap();
    std::fs::write(corpus.join("entry"), "a newer entry").unwrap();
    session.settled().unwrap();
    let generated = format!("intake-{}-0", session.number);
    assert_eq!(names(&corpus), ["entry", generated.as_str()]);
    let read = |name: &str| std::fs::read(corpus.join(name)).unwrap();
    assert_eq!(read("entry"), b"a newer entry");
    assert_eq!(read(&generated), b"THE input");
    assert!(names(&plan.root.join("corpus.intake")).is_empty());
}

#[test]
fn a_held_entry_whose_return_fails_stays_held_and_returns_at_the_next_settle() {
    use crate::step::{Outcome, Script, Step};
    use std::os::unix::fs::FileExt;
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("entry"), "the input").unwrap();
    let mut options = std::fs::OpenOptions::new();
    let writer = options.write(true).open(corpus.join("entry")).unwrap();
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    writer.write_all_at(b"THE", 0).unwrap();
    crate::step::install(Some(Script {
        nth: Some((Step::Rename, 0, Outcome::Errno(libc::EIO))),
        ..Default::default()
    }));
    let settled = session.settled();
    let reached = crate::step::install(None).unwrap().reached;
    assert!(matches!(settled, Err(Error::Held(_))), "{settled:?}");
    assert_eq!(reached.last(), Some(&Step::Rename), "{reached:?}");
    let held = plan.root.join("corpus.intake");
    assert_eq!(names(&held).len(), 1);
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
    session.settled().unwrap();
    assert_eq!(names(&corpus), ["entry"]);
    assert_eq!(std::fs::read(corpus.join("entry")).unwrap(), b"THE input");
    assert!(names(&held).is_empty(), "{:?}", names(&held));
}

#[test]
fn a_corpus_intake_that_is_no_directory_holds_intake_with_every_file_in_place() {
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("entry"), "the input").unwrap();
    std::fs::write(plan.root.join("corpus.intake"), "a file").unwrap();
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let filed = filed(&session, &artifacts);
    assert!(matches!(filed, Err(Error::Held(_))), "{filed:?}");
    assert_eq!(names(&corpus), ["entry"]);
    assert_eq!(std::fs::read(corpus.join("entry")).unwrap(), b"the input");
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    session.settled().unwrap();
    assert_eq!(names(&corpus), ["entry"]);
}

#[test]
fn an_entry_beside_an_occupied_intake_name_is_compared_and_leaves_the_corpus() {
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("entry"), "the input").unwrap();
    std::fs::write(corpus.join("entry.intake"), "other bytes").unwrap();
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    assert_eq!(names(&corpus), ["entry.intake"]);
    let kept = std::fs::read(corpus.join("entry.intake")).unwrap();
    assert_eq!(kept, b"other bytes");
}

#[test]
fn an_entry_whose_name_fills_the_name_limit_is_compared_and_leaves_the_corpus() {
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    let (copy, other) = ("c".repeat(255), "o".repeat(255));
    std::fs::write(corpus.join(&copy), "the input").unwrap();
    std::fs::write(corpus.join(&other), "the 1nput").unwrap();
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    assert_eq!(names(&corpus), [other.as_str()]);
    assert_eq!(std::fs::read(corpus.join(&other)).unwrap(), b"the 1nput");
}

#[test]
fn an_entry_a_killed_discard_left_returns_to_the_corpus_at_the_next_discard() {
    session!(case, plan, worker, session);
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join("corpus.intake"));
    std::fs::write(corpus.join("copy"), "the input").unwrap();
    let first = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &first)).unwrap();
    let recorded = names(&held);
    assert_eq!(recorded.len(), 1);
    std::fs::write(held.join("left-other"), "an entry of other bytes").unwrap();
    std::fs::write(held.join("left-copy"), "another").unwrap();
    let second = [
        ("first-failure.input", "another"),
        ("first-failure.claim", "another claim\n"),
    ];
    filed(&session, &left(&session, "w1", &second)).unwrap();
    assert_eq!(names(&corpus), ["left-other"]);
    let returned = std::fs::read(corpus.join("left-other")).unwrap();
    assert_eq!(returned, b"an entry of other bytes");
    let now = names(&held);
    assert_eq!(now.len(), 2, "{now:?}");
    assert!(now.contains(&recorded[0]), "{now:?}");
    assert!(!now.iter().any(|name| name.starts_with("left-")), "{now:?}");
    session.settled().unwrap();
    assert!(names(&held).is_empty());
    assert_eq!(names(&corpus), ["left-other"]);
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_workers_write_to_an_entry_intake_holds_stands_in_the_corpus_after_the_run() {
    let _processes = processes();
    let host = Delegation::new("intake-held");
    let case = Case::new();
    let mut plan = plan(&case, 2);
    plan.seconds = 30;
    let (opened, failed) = (case.root.join("opened"), case.root.join("failed"));
    let fuzz = format!(
        "case $artifacts in\n\
         */w0) printf 'the input' > \"$corpus/entry\"\nexec 3>> \"$corpus/entry\"\n\
         : > '{opened}'\nn=0\n\
         while [ ! -e '{failed}' -o -e \"${{artifacts%0}}1/first-failure.claim\" ] && [ $n -lt 200 ]\n\
         do sleep 0.05; n=$((n + 1)); done\n\
         [ $n -lt 200 ] || exit 3\nprintf ' and more' >&3;;\n\
         */w1) n=0\n\
         while [ ! -e '{opened}' ] && [ $n -lt 100 ]; do sleep 0.1; n=$((n + 1)); done\n\
         [ -e '{opened}' ] || exit 3\n\
         printf '%s' 'the input' > \"$artifacts/first-failure.input\"\n\
         printf '%s\\n' 'a claim' > \"$artifacts/first-failure.claim\"\n\
         : > '{failed}'\nexit 1;;\n\
         esac\n{PASSING}",
        opened = opened.display(),
        failed = failed.display()
    );
    let worker = worker(&case, "worker.sh", &fuzz, "exit 1");
    let record = fuzzed(&plan, &worker, &host, BOUNDS);
    assert_eq!(record["corpus"]["after"], 1);
    let corpus = plan.root.join("corpus");
    assert_eq!(names(&corpus), ["entry"]);
    let entry = std::fs::read(corpus.join("entry")).unwrap();
    assert_eq!(entry, b"the input and more");
    assert_eq!(count(&plan.root, "a claim"), Some(1));
    assert!(names(&plan.root.join("corpus.intake")).is_empty());
}

#[test]
fn a_claim_and_an_input_replaced_behind_their_read_stay_for_the_next_filing() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let (replaced, mut replace) = (artifacts.clone(), true);
    let observe = move |step| {
        if step == Step::Mkdir && std::mem::take(&mut replace) {
            for (file, bytes) in [
                ("first-failure.input", "another input"),
                ("first-failure.claim", "another claim\n"),
            ] {
                std::fs::remove_file(replaced.join(file)).unwrap();
                std::fs::write(replaced.join(file), bytes).unwrap();
            }
        }
    };
    let first = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert_eq!(first.unwrap().key, "a claim");
    let stored = plan.root.join("failures").join(id("a claim"));
    assert_eq!(std::fs::read(stored.join("input")).unwrap(), b"the input");
    assert_eq!(std::fs::read(stored.join("claim")).unwrap(), b"a claim\n");
    assert_eq!(
        names(&artifacts),
        ["first-failure.claim", "first-failure.input"]
    );
    let left_input = std::fs::read(artifacts.join("first-failure.input")).unwrap();
    assert_eq!(left_input, b"another input");
    let second = filed(&session, &artifacts).unwrap();
    assert_eq!(second.key, "another claim");
    assert!(names(&artifacts).is_empty());
    let counts = (
        count(&plan.root, "a claim"),
        count(&plan.root, "another claim"),
    );
    assert_eq!(counts, (Some(1), Some(1)));
}

#[test]
fn a_corpus_entry_that_ends_early_during_its_comparison_holds_intake() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("entry"), "the input").unwrap();
    let mut options = std::fs::OpenOptions::new();
    let writer = options.write(true).open(corpus.join("entry")).unwrap();
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let (entry, mut cut) = (corpus.join("entry"), Some(writer));
    let observe = move |step| {
        if step == Step::Read
            && !entry.exists()
            && let Some(file) = cut.take()
        {
            file.set_len(3).unwrap();
        }
    };
    let held = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
    assert_eq!(names(&corpus), ["entry"]);
    assert_eq!(std::fs::read(corpus.join("entry")).unwrap(), b"the");
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

#[test]
fn a_failing_input_rewritten_in_place_during_its_read_is_held_unstaged() {
    use crate::step::Step;
    use std::os::unix::fs::FileExt;
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &[("first-failure.input", "the input")]);
    let input = artifacts.join("first-failure.input");
    let mut options = std::fs::OpenOptions::new();
    let mut rewrite = Some(options.write(true).open(&input).unwrap());
    let observe = move |step| {
        if step == Step::Read
            && let Some(file) = rewrite.take()
        {
            file.write_all_at(b"THE", 0).unwrap();
            let earlier = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1);
            file.set_modified(earlier).unwrap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(matches!(refused, Err(Error::Held(_))), "{refused:?}");
    let key = &digest_key("the input");
    assert!(!plan.root.join("failures").join(id(key)).exists());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, key), None);
    assert!(session.filing.lock().unwrap().storing.is_empty());
    assert_eq!(names(&artifacts), ["first-failure.input"]);
    assert_eq!(std::fs::read(&input).unwrap(), b"THE input");
}

fn publication_s_rename(files: &[(&str, &str)]) -> usize {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", files);
    let (filed, reached) = crate::store::fixture::scripted([], || filed(&session, &artifacts));
    filed.expect("the filing returns").unwrap();
    let renames: Vec<usize> = (0..reached.len())
        .filter(|&at| reached[at] == Step::Rename)
        .collect();
    let named = renames[4];
    assert_eq!(reached[named + 1..named + 3], [Step::Check, Step::Sync]);
    named
}

#[test]
fn a_failed_sync_of_failures_behind_the_rename_keeps_the_key_out_of_the_stored_keys() {
    use crate::step::{Outcome, Script, Step};
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let sync = publication_s_rename(&files) + 2;
    session!(case, plan, worker, session, locked);
    let artifacts = left(&session, "w0", &files);
    let failed = [(sync, Outcome::Errno(libc::EIO))];
    let (held, _) = crate::store::fixture::scripted(failed, || filed(&session, &artifacts));
    let held = held.expect("the filing returns");
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
    assert!(plan.root.join("failures").join(id("a claim")).is_dir());
    {
        let mut filing = session.filing.lock().unwrap();
        assert_eq!(filing.record.keys.get("a claim"), None);
        assert!(filing.storing.is_empty(), "{:?}", filing.storing);
        let full: Vec<String> = (1..KEYS).map(|key| format!("key {key}")).collect();
        let counts = full.iter().map(|key| (key.clone(), 1));
        filing.record.keys.extend(counts);
        let over = admitted_read(&mut filing, &session.base(), true, "a new key", &mut None);
        assert!(
            matches!(&over, Ok(Admitted::Reserved(key)) if key == OTHER),
            "the unsynced directory's key fills the table's last slot: {over:?}"
        );
        filing.storing.clear();
        let (stored, aside) = (
            plan.root.join("failures").join(id("a claim")),
            case.root.join("aside"),
        );
        std::fs::rename(&stored, &aside).unwrap();
        let own = admitted_read(&mut filing, &session.base(), true, "a claim", &mut None);
        assert!(
            matches!(&own, Ok(Admitted::Reserved(key)) if key == "a claim"),
            "a charged key whose name is vacant keeps its own slot: {own:?}"
        );
        std::fs::rename(&aside, &stored).unwrap();
        filing.record.keys.retain(|key, _| !full.contains(key));
        filing.storing.clear();
    }
    let other = [
        ("first-failure.claim", "b claim\n"),
        ("first-failure.input", "j"),
    ];
    filed(&session, &left(&session, "w1", &other)).unwrap();
    let counts = |root: &Path| (count(root, "a claim"), count(root, "b claim"));
    assert_eq!(counts(&plan.root), (None, Some(1)));
    for sync in 0..3 {
        crate::step::install(Some(Script {
            nth: Some((Step::Sync, sync, Outcome::Errno(libc::EIO))),
            ..Default::default()
        }));
        let again = filed(&session, &artifacts);
        crate::step::install(None);
        assert!(matches!(again, Err(Error::Held(_))), "{sync}: {again:?}");
        assert_eq!(counts(&plan.root), (None, Some(1)), "{sync}");
    }
    let storing = plan.root.join(".fuzz.json.tmp");
    assert!(!storing.exists(), "the sync precedes the count's store");
    drop(session);
    let reopened = opened(&plan, &worker, PEN, &locked).unwrap();
    assert_eq!(counts(&plan.root), (Some(1), Some(1)));
    assert_eq!(findings(&plan.root).len(), 2);
    drop(reopened);
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_rerun_that_writes_over_the_staged_evidence_is_held_with_no_verdict() {
    let _processes = processes();
    let host = Delegation::new("intake-staged");
    let kept = "printf 'the input' > \"$artifacts/first-failure.input\"\n\
                printf one > \"$artifacts/first-failure.bundle\"\n\
                printf '%s\\n' 'a claim' > \"$artifacts/first-failure.claim\"\n";
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
        ("first-failure.bundle", "one"),
    ];
    for (name, bundled) in [
        ("bundle", true),
        ("input", true),
        ("claim", true),
        ("bundle", false),
    ] {
        let case = Case::new();
        let plan = plan(&case, 1);
        let single = format!("printf other > \"$artifacts/../{name}\"\n{kept}exit 1");
        let worker = worker_with(&case, "worker.sh", PASSING, COPYING, &single);
        let locked = claim(&plan.root).unwrap();
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        let files = &files[..2 + usize::from(bundled)];
        let artifacts = left(&session, "w0", files);
        let (run, arguments) = (session.held_run().unwrap(), ["--fuzz".into()]);
        let failure = Failure::new("campaign", &arguments, &run, OsStr::new("w0")).unwrap();
        let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
        let slot = std::sync::Mutex::new(None);
        let (base, origin) = (session.base(), session.origin());
        let held = session.intake(&base, &origin, &failure, Some((&pen, &slot)));
        drop(slot);
        let pen = Arc::into_inner(pen).expect("the case holds the pen alone");
        pen.remove().unwrap();
        let changed = format!("the staged file {name} changed");
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains(&changed)),
            "{name}, {bundled}: {held:?}"
        );
        let staged = plan.root.join("failures").join(id("a claim") + ".tmp");
        assert_eq!(std::fs::read(staged.join(name)).unwrap(), b"other");
        assert!(staged.join("rerun/first-failure.claim").exists());
        assert!(!plan.root.join("failures").join(id("a claim")).exists());
        assert!(findings(&plan.root).is_empty());
        assert_eq!(count(&plan.root, "a claim"), None);
        assert!(session.filing.lock().unwrap().storing.is_empty());
        let mut kept: Vec<_> = files.iter().map(|(file, _)| *file).collect();
        kept.sort_unstable();
        assert_eq!(names(&artifacts), kept);
    }
}

#[test]
fn a_staged_file_whose_bytes_or_presence_differ_from_staging_s_is_held() {
    let case = Case::new();
    let files = [("input", "the input"), ("claim", "a claim\n")];
    let dir = left_at(&case.root.join("staged"), &files);
    let digest = |bytes: &str| Some(Digest::of(bytes.as_bytes()));
    let written = [
        ("input", digest("the input")),
        ("bundle", None),
        ("claim", digest("a claim\n")),
    ];
    unchanged(&held_at(&dir), &written).unwrap();
    for (name, bytes, restored) in [
        ("input", Some("the 1nput"), Some("the input")),
        ("bundle", Some("one"), None),
        ("claim", None, Some("a claim\n")),
    ] {
        let file = dir.join(name);
        match bytes {
            Some(bytes) => std::fs::write(&file, bytes).unwrap(),
            None => std::fs::remove_file(&file).unwrap(),
        }
        let held = unchanged(&held_at(&dir), &written);
        let changed = format!("the staged file {name} changed");
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains(&changed)),
            "{name}: {held:?}"
        );
        match restored {
            Some(bytes) => std::fs::write(&file, bytes).unwrap(),
            None => std::fs::remove_file(&file).unwrap(),
        }
    }
    unchanged(&held_at(&dir), &written).unwrap();
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_rerun_s_claim_replaced_behind_its_read_is_held_whatever_key_it_gave() {
    use crate::step::Step;
    let _processes = processes();
    let host = Delegation::new("intake-rerun-claim");
    let case = Case::new();
    let plan = plan(&case, 1);
    let single = "printf 'the input' > \"$artifacts/first-failure.input\"\n\
                  printf '%s\\n' 'a claim' > \"$artifacts/first-failure.claim\"\nexit 1";
    let worker = worker_with(&case, "worker.sh", PASSING, COPYING, single);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let files = [("first-failure.input", "the input")];
    let artifacts = left(&session, "w0", &files);
    let (run, arguments) = (session.held_run().unwrap(), ["--fuzz".into()]);
    let failure = Failure::new("campaign", &arguments, &run, OsStr::new("w0")).unwrap();
    let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
    let key = &digest_key("the input");
    let rerun = plan.root.join("failures").join(id(key) + ".tmp/rerun");
    let (dir, mut replace) = (rerun.clone(), true);
    let observe = move |step| {
        let read = step == Step::List && dir.join("first-failure.claim").exists();
        if read && std::mem::take(&mut replace) {
            replaced(&dir, &[("first-failure.claim", "another claim\n")]);
        }
    };
    let slot = std::sync::Mutex::new(None);
    let held = crate::store::fixture::observed(observe, || {
        let (base, origin) = (session.base(), session.origin());
        session.intake(&base, &origin, &failure, Some((&pen, &slot)))
    });
    drop(slot);
    let pen = Arc::into_inner(pen).expect("the case holds the pen alone");
    pen.remove().unwrap();
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("first-failure.claim")),
        "{held:?}"
    );
    let standing = std::fs::read(rerun.join("first-failure.claim")).unwrap();
    assert_eq!(standing, b"another claim\n");
    assert!(!plan.root.join("failures").join(id(key)).exists());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, key), None);
    assert_eq!(names(&artifacts), ["first-failure.input"]);
}

#[test]
fn a_directory_put_at_the_staged_name_behind_the_staging_is_left_unpublished() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let failures = plan.root.join("failures");
    let stage = failures.join(id("a claim") + ".tmp");
    let (at, aside, mut swap) = (stage.clone(), failures.join("aside"), true);
    let observe = move |step| {
        let recording = at.join("stderr.tail").exists() && !at.join("record.json").exists();
        if step == Step::Rename && recording && std::mem::take(&mut swap) {
            std::fs::rename(&at, &aside).unwrap();
            std::fs::create_dir(&at).unwrap();
        }
    };
    let held = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(
        failures.join("aside/record.json").exists(),
        "premise: the staging wrote its record into the directory it holds"
    );
    assert!(!failures.join(id("a claim")).exists(), "{held:?}");
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains(".tmp gives another")),
        "{held:?}"
    );
    assert!(names(&stage).is_empty());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

#[test]
fn a_bundle_replaced_behind_staging_s_read_stays_in_the_worker_s_directory() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.bundle", "the bundle"),
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let (bundle, mut replace) = (artifacts.join("first-failure.bundle"), true);
    let replaced = bundle.clone();
    let observe = move |step| {
        if step == Step::Rename && std::mem::take(&mut replace) {
            std::fs::remove_file(&replaced).unwrap();
            std::fs::write(&replaced, "another bundle of another length").unwrap();
        }
    };
    let filed = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert_eq!(filed.unwrap().key, "a claim");
    let stored = plan.root.join("failures").join(id("a claim"));
    assert_eq!(std::fs::read(stored.join("bundle")).unwrap(), b"the bundle");
    assert_eq!(names(&artifacts), ["first-failure.bundle"]);
    let left_bundle = std::fs::read(&bundle).unwrap();
    assert_eq!(left_bundle, b"another bundle of another length");
}

const SET_A: [(&str, &str); 3] = [
    ("first-failure.bundle", "the bundle"),
    ("first-failure.claim", "a claim\n"),
    ("first-failure.input", "the input"),
];

const SET_B: [(&str, &str); 3] = [
    ("first-failure.bundle", "another bundle of another length"),
    ("first-failure.claim", "another claim\n"),
    ("first-failure.input", "another input"),
];

fn replaced(dir: &Path, files: &[(&str, &str)]) {
    for (file, bytes) in files {
        std::fs::remove_file(dir.join(file)).unwrap();
        std::fs::write(dir.join(file), bytes).unwrap();
    }
}

fn holds(dir: &Path, files: &[(&str, &str)]) {
    let held: Vec<&str> = files.iter().map(|(file, _)| *file).collect();
    assert_eq!(names(dir), held);
    for (file, bytes) in files {
        let read = std::fs::read(dir.join(file)).unwrap();
        assert_eq!(read, bytes.as_bytes(), "{file}");
    }
}

fn unfiled(session: &Session<'_>, keys: &[&str]) {
    let root = &session.plan.root;
    for key in keys {
        let failures = root.join("failures");
        assert!(!failures.join(id(key)).exists(), "{key}");
        assert!(!failures.join(format!("{}.tmp", id(key))).exists(), "{key}");
        assert_eq!(count(root, key), None, "{key}");
    }
    assert!(findings(root).is_empty());
    assert!(session.filing.lock().unwrap().storing.is_empty());
}

fn stored(root: &Path, key: &str, files: &[(&str, &str)]) {
    let directory = root.join("failures").join(id(key));
    for (file, bytes) in files {
        let name = file.strip_prefix("first-failure.").unwrap();
        let read = std::fs::read(directory.join(name)).unwrap();
        assert_eq!(read, bytes.as_bytes(), "{file}");
    }
}

#[test]
fn a_claim_and_an_input_replaced_between_their_reads_are_held_and_stay_together() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &SET_A[1..]);
    let (dir, mut replace) = (artifacts.clone(), true);
    let observe = move |step| {
        if step == Step::List && std::mem::take(&mut replace) {
            replaced(&dir, &SET_B[1..]);
        }
    };
    let held = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("first-failure.claim")),
        "{held:?}"
    );
    unfiled(&session, &["a claim", "another claim"]);
    holds(&artifacts, &SET_B[1..]);
    let second = filed(&session, &artifacts).unwrap();
    assert_eq!(second.key, "another claim");
    stored(&plan.root, "another claim", &SET_B[1..]);
    assert!(names(&artifacts).is_empty());
    assert!(!plan.root.join("failures").join(id("a claim")).exists());
}

#[test]
fn a_repeat_s_set_replaced_behind_the_bundle_s_capture_is_held_uncounted_with_its_bundle() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    filed(&session, &left(&session, "w0", &SET_B[1..])).unwrap();
    assert_eq!(count(&plan.root, "another claim"), Some(1));
    let artifacts = left(&session, "w1", &SET_A);
    let (dir, mut stats, mut replace) = (artifacts.clone(), 0, true);
    let observe = move |step| {
        stats += usize::from(step == Step::Stat);
        if step == Step::Open && stats == 2 && std::mem::take(&mut replace) {
            replaced(&dir, &SET_B);
        }
    };
    let held = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("first-failure.bundle")),
        "{held:?}"
    );
    let counts = |root: &Path| (count(root, "a claim"), count(root, "another claim"));
    assert_eq!(counts(&plan.root), (None, Some(1)));
    holds(&artifacts, &SET_B);
    let second = filed(&session, &artifacts).unwrap();
    assert_eq!((second.key.as_str(), second.rerun), ("another claim", None));
    assert_eq!(counts(&plan.root), (None, Some(2)));
    assert!(names(&artifacts).is_empty());
}

fn staging_s_bundle_open() -> usize {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &SET_A);
    let trace = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = trace.clone();
    let observe = move |step| {
        let held = HELD.with(|held| held.get());
        seen.borrow_mut().push((step, held));
    };
    crate::store::fixture::observed(observe, || filed(&session, &artifacts)).unwrap();
    let trace = trace.borrow();
    let read = trace.iter().position(|(_, held)| *held == 3);
    let read = read.expect("staging holds the bundle beside the claim and the input");
    let reads = trace[..read].iter().rev();
    let reads = reads.take_while(|(step, _)| *step == Step::Read).count();
    let open = read - reads - 4;
    let steps: Vec<Step> = trace[open..read - reads]
        .iter()
        .map(|(step, _)| *step)
        .collect();
    assert_eq!(steps, [Step::Open, Step::Stat, Step::Open, Step::Stat]);
    open
}

#[test]
fn a_bundle_or_a_set_replaced_ahead_of_staging_s_read_is_held_unstaged_with_its_files() {
    let open = staging_s_bundle_open();
    for replacement in [&SET_B[..1], &SET_B[..], &SET_B[1..2], &SET_B[2..]] {
        session!(case, plan, worker, session);
        let artifacts = left(&session, "w0", &SET_A);
        let (dir, mut at) = (artifacts.clone(), 0);
        let observe = move |_| {
            if at == open {
                replaced(&dir, replacement);
            }
            at += 1;
        };
        let held = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains(replacement[0].0)),
            "{held:?}"
        );
        unfiled(&session, &["a claim", "another claim"]);
        let replaces = |file: &str| replacement.iter().find(|(name, _)| *name == file);
        let standing = SET_A.map(|kept| *replaces(kept.0).unwrap_or(&kept));
        holds(&artifacts, &standing);
        let key = standing[1].1.trim_end();
        let second = filed(&session, &artifacts).unwrap();
        assert_eq!(second.key, key);
        stored(&plan.root, key, &standing);
        assert!(names(&artifacts).is_empty());
    }
}

#[test]
fn a_kept_file_that_appears_behind_its_look_holds_the_intake_with_the_whole_set_in_place() {
    use crate::step::Step;
    for (at, late) in SET_A.iter().enumerate() {
        session!(case, plan, worker, session);
        let mut early = SET_A.to_vec();
        early.remove(at);
        let artifacts = left(&session, "w0", &early);
        let (file, mut absent) = (artifacts.join(late.0), true);
        let observe = move |step| {
            if step == Step::List && std::mem::take(&mut absent) {
                std::fs::write(&file, late.1).unwrap();
            }
        };
        let held = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains(late.0)),
            "{late:?}: {held:?}"
        );
        unfiled(&session, &["a claim"]);
        assert!(!plan.root.join("failures").exists(), "{late:?}");
        holds(&artifacts, &SET_A);
        let whole = filed(&session, &artifacts).unwrap();
        assert_eq!(whole.key, "a claim", "{late:?}");
        stored(&plan.root, "a claim", &SET_A);
        assert!(names(&artifacts).is_empty(), "{late:?}");
    }
}

#[test]
fn a_claim_written_behind_the_evidence_s_read_stays_for_the_next_filing() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &[("first-failure.input", "the input")]);
    let (claim, mut write) = (artifacts.join("first-failure.claim"), true);
    let written = claim.clone();
    let observe = move |step| {
        if step == Step::Mkdir && std::mem::take(&mut write) {
            std::fs::write(&written, "a late claim\n").unwrap();
        }
    };
    let first = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert_eq!(first.unwrap().key, digest_key("the input"));
    assert_eq!(names(&artifacts), ["first-failure.claim"]);
    assert_eq!(std::fs::read(&claim).unwrap(), b"a late claim\n");
    let second = filed(&session, &artifacts).unwrap();
    assert_eq!(second.key, "a late claim");
    assert!(names(&artifacts).is_empty());
}

#[test]
fn a_third_discard_under_one_session_number_removes_the_filed_copy_the_second_left() {
    let case = Case::new();
    let (corpus, held) = (case.root.join("corpus"), case.root.join("corpus.intake"));
    let artifacts = case.root.join("artifacts");
    std::fs::create_dir_all(&corpus).unwrap();
    std::fs::create_dir(&artifacts).unwrap();
    left_at(&case.root.join("corpus.new"), &[("merged", "six")]);
    for input in ["one", "two", "six"] {
        std::fs::write(corpus.join(format!("copy-of-{input}")), input).unwrap();
        let discarded = discarded_alone(&case.root, &artifacts, &[], Some(input.as_bytes()));
        discarded.unwrap_or_else(|error| panic!("the discard of {input}: {error}"));
    }
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
    let filed = format!("intake-0-0.filed-{}", Digest::of(b"six"));
    assert_eq!(names(&held), [filed.as_str(), "intake-0-1.new"]);
    let last = std::fs::read(held.join(filed).join("copy-of-six")).unwrap();
    assert_eq!(last, b"six");
}

#[test]
fn an_entry_an_interrupted_discard_left_beside_an_occupied_name_holds_intake_with_both_kept() {
    session!(case, plan, worker, session);
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join("corpus.intake"));
    left_at(&held.join("left"), &[("entry", "the held bytes")]);
    std::fs::write(corpus.join("entry"), "a newer entry").unwrap();
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let refused = filed(&session, &artifacts);
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("both stay")),
        "{refused:?}"
    );
    let kept = std::fs::read(held.join("left/entry")).unwrap();
    assert_eq!(kept, b"the held bytes");
    assert_eq!(
        std::fs::read(corpus.join("entry")).unwrap(),
        b"a newer entry"
    );
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    std::fs::remove_file(corpus.join("entry")).unwrap();
    filed(&session, &artifacts).unwrap();
    assert_eq!(names(&corpus), ["entry"]);
    assert_eq!(
        std::fs::read(corpus.join("entry")).unwrap(),
        b"the held bytes"
    );
    assert!(names(&held).is_empty(), "{:?}", names(&held));
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_rerun_s_files_are_read_with_the_input_as_the_one_buffer_held() {
    use crate::step::Step;
    let _processes = processes();
    let host = Delegation::new("intake-buffers");
    let case = Case::new();
    let plan = plan(&case, 1);
    let kept = "printf 'the input' > \"$artifacts/first-failure.input\"\n\
                printf one > \"$artifacts/first-failure.bundle\"\n\
                printf '%s\\n' 'a claim' > \"$artifacts/first-failure.claim\"\n";
    let single = format!("{kept}exit 1");
    let worker = worker_with(&case, "worker.sh", PASSING, COPYING, &single);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let files = [
        ("first-failure.bundle", "one"),
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    left(&session, "w0", &files);
    let (run, arguments) = (session.held_run().unwrap(), ["--fuzz".into()]);
    let failure = Failure::new("campaign", &arguments, &run, OsStr::new("w0")).unwrap();
    let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
    let staged = format!("{}.tmp/rerun/first-failure.claim", id("a claim"));
    let rerun = plan.root.join("failures").join(staged);
    let held = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = held.clone();
    let observe = move |step| {
        if step == Step::Read && rerun.exists() {
            seen.borrow_mut().push(HELD.with(|held| held.get()));
        }
    };
    let slot = std::sync::Mutex::new(None);
    let filed = crate::store::fixture::observed(observe, || {
        let (base, origin) = (session.base(), session.origin());
        session.intake(&base, &origin, &failure, Some((&pen, &slot)))
    });
    assert_eq!(filed.unwrap().rerun, Some("reproduced"));
    let held = held.borrow();
    assert!(
        held.len() >= 4,
        "the rerun's claim and bundle are read: {held:?}"
    );
    assert!(held.iter().all(|held| *held == 1), "{held:?}");
    drop(slot);
    let pen = Arc::into_inner(pen).expect("the case holds the pen alone");
    pen.remove().unwrap();
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_rerun_s_bundle_replaced_behind_its_claim_s_read_is_held_with_no_verdict() {
    use crate::step::Step;
    let _processes = processes();
    let host = Delegation::new("intake-rerun-set");
    let case = Case::new();
    let plan = plan(&case, 1);
    let kept = "printf 'the input' > \"$artifacts/first-failure.input\"\n\
                printf one > \"$artifacts/first-failure.bundle\"\n\
                printf '%s\\n' 'a claim' > \"$artifacts/first-failure.claim\"\n";
    let single = format!("{kept}exit 1");
    let worker = worker_with(&case, "worker.sh", PASSING, COPYING, &single);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let files = [
        ("first-failure.bundle", "one"),
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let (run, arguments) = (session.held_run().unwrap(), ["--fuzz".into()]);
    let failure = Failure::new("campaign", &arguments, &run, OsStr::new("w0")).unwrap();
    let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
    let staged = format!("{}.tmp/rerun", id("a claim"));
    let rerun = plan.root.join("failures").join(staged);
    let (dir, mut replace) = (rerun.clone(), true);
    let observe = move |step| {
        let read = step == Step::List && dir.join("first-failure.claim").exists();
        if read && std::mem::take(&mut replace) {
            replaced(&dir, &[("first-failure.bundle", "another bundle")]);
        }
    };
    let slot = std::sync::Mutex::new(None);
    let held = crate::store::fixture::observed(observe, || {
        let (base, origin) = (session.base(), session.origin());
        session.intake(&base, &origin, &failure, Some((&pen, &slot)))
    });
    drop(slot);
    let pen = Arc::into_inner(pen).expect("the case holds the pen alone");
    pen.remove().unwrap();
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("first-failure.bundle")),
        "{held:?}"
    );
    let standing = std::fs::read(rerun.join("first-failure.bundle")).unwrap();
    assert_eq!(standing, b"another bundle");
    assert!(!plan.root.join("failures").join(id("a claim")).exists());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, "a claim"), None);
    assert!(session.filing.lock().unwrap().storing.is_empty());
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

/// A symlink at `corpus.intake` holds the intake that opens it. The
/// corpus, worker artifact directory, and symlink target retain their
/// entries.
#[test]
fn a_link_at_the_intake_hold_holds_the_intake_with_every_file_in_place() {
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("entry"), "the input").unwrap();
    let outside = left_at(&case.root.join("outside"), &[("kept", "outside bytes")]);
    std::os::unix::fs::symlink(&outside, plan.root.join("corpus.intake")).unwrap();
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let refused = filed(&session, &artifacts);
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("corpus.intake")),
        "{refused:?}"
    );
    assert_eq!(names(&outside), ["kept"]);
    assert_eq!(names(&corpus), ["entry"]);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

/// A `findings.jsonl` with a second hard link holds a filing's
/// publication and the next start's repair. The bytes under the other
/// name stay, an unterminated last line included.
#[test]
fn a_findings_list_with_a_second_link_is_held_with_its_bytes_in_place() {
    session!(case, plan, worker, session, locked);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let outside = case.root.join("outside.jsonl");
    let torn = "{\"id\":\"kept\"}\nan unterminated line";
    std::fs::write(&outside, torn).unwrap();
    std::fs::hard_link(&outside, plan.root.join("findings.jsonl")).unwrap();
    let published = filed(&session, &artifacts);
    assert!(
        matches!(&published, Err(Error::Held(reason)) if reason.contains("2 links")),
        "{published:?}"
    );
    drop(session);
    let repaired = opened(&plan, &worker, PEN, &locked).map(drop);
    assert!(
        matches!(&repaired, Err(Error::Held(reason)) if reason.contains("2 links")),
        "{repaired:?}"
    );
    assert_eq!(std::fs::read(&outside).unwrap(), torn.as_bytes());
}

/// The observer renames a list with an unterminated last line onto
/// `findings.jsonl` on the first or third `Step::Stat` after the fifth
/// `Step::Rename`. At either injection point, the second filing returns
/// `Error::Held`, and the replacement list retains its bytes.
#[test]
fn a_list_renamed_onto_the_findings_name_during_a_publication_keeps_its_bytes() {
    use crate::step::Step;
    let whole = "{\"id\":\"other\"}\n";
    let cut = "{\"id\":\"other\"}\nan unterminated line";
    for (at, behind, torn) in [(1, false, cut), (3, false, cut), (2, true, whole)] {
        session!(case, plan, worker, session);
        let first = [
            ("first-failure.claim", "a claim\n"),
            ("first-failure.input", "i"),
        ];
        filed(&session, &left(&session, "w0", &first)).unwrap();
        let other = case.root.join("other.jsonl");
        std::fs::write(&other, torn).unwrap();
        let list = plan.root.join("findings.jsonl");
        let (onto, mut renames, mut queries) = (list.clone(), 0, 0);
        let observe = move |step| {
            renames += usize::from(step == Step::Rename);
            let passed = queries == at;
            queries += usize::from(renames == 5 && step == Step::Stat);
            let queried = step == Step::Stat && queries == at;
            if (if behind { passed } else { queried }) && other.exists() {
                std::fs::rename(&other, &onto).unwrap();
            }
        };
        let second = [
            ("first-failure.claim", "b claim\n"),
            ("first-failure.input", "j"),
        ];
        let artifacts = left(&session, "w1", &second);
        let held = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
        assert_eq!(std::fs::read(&list).unwrap(), torn.as_bytes(), "{at}");
        assert!(
            matches!(held, Err(Error::Held(_))),
            "{at}, {torn:?}: {held:?}"
        );
        assert_eq!(names(&artifacts), second.map(|(file, _)| file), "{at}");
    }
}

#[test]
fn a_findings_list_whose_last_record_passes_its_bound_is_held_uncut() {
    session!(case, plan, worker, session, locked);
    drop(session);
    let list = plan.root.join("findings.jsonl");
    let length = LIST_BOUND + 2;
    let sparse = std::fs::File::create(&list).unwrap();
    sparse.set_len(length).unwrap();
    let held = opened(&plan, &worker, PEN, &locked).map(drop);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("passes")),
        "{held:?}"
    );
    assert_eq!(std::fs::metadata(&list).unwrap().len(), length);
}

#[test]
fn a_directory_put_at_the_corpus_name_behind_the_move_takes_no_restored_entry() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let (corpus, first) = (plan.root.join("corpus"), plan.root.join("first"));
    std::fs::write(corpus.join("entry"), "the 1nput").unwrap();
    let (root, from, to) = (plan.root.clone(), corpus.clone(), first.clone());
    let mut swap = Some(move || {
        std::fs::rename(&from, &to).unwrap();
        std::fs::create_dir(&from).unwrap();
    });
    let observe = move |step| {
        if step == Step::Read
            && count(&root, "a claim").is_some()
            && let Some(swap) = swap.take()
        {
            swap();
        }
    };
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let filed = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert_eq!(filed.unwrap().key, "a claim");
    assert!(first.is_dir(), "premise: the corpus was moved aside");
    assert_eq!(names(&first), ["entry"]);
    assert_eq!(std::fs::read(first.join("entry")).unwrap(), b"the 1nput");
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
}

#[test]
fn a_settle_checks_and_removes_the_held_copy_whatever_directory_takes_the_hold_s_name() {
    session!(case, plan, worker, session);
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join("corpus.intake"));
    std::fs::write(corpus.join("copy"), "the input").unwrap();
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let slots = names(&held);
    assert_eq!(slots.len(), 1, "{slots:?}");
    let aside = plan.root.join("aside");
    std::fs::rename(&held, &aside).unwrap();
    let other = left_at(&held.join(&slots[0]), &[("copy", "another file")]);
    session.settled().unwrap();
    assert!(names(&aside).is_empty(), "{:?}", names(&aside));
    assert_eq!(std::fs::read(other.join("copy")).unwrap(), b"another file");
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
}

#[test]
fn a_changed_copy_returns_to_the_corpus_it_left_whatever_directory_takes_the_corpus_s_name() {
    use std::os::unix::fs::FileExt;
    session!(case, plan, worker, session);
    let (corpus, first) = (plan.root.join("corpus"), plan.root.join("first"));
    std::fs::write(corpus.join("entry"), "the input").unwrap();
    let mut options = std::fs::OpenOptions::new();
    let writer = options.write(true).open(corpus.join("entry")).unwrap();
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    writer.write_all_at(b"THE", 0).unwrap();
    std::fs::rename(&corpus, &first).unwrap();
    std::fs::create_dir(&corpus).unwrap();
    session.settled().unwrap();
    assert_eq!(names(&first), ["entry"]);
    assert_eq!(std::fs::read(first.join("entry")).unwrap(), b"THE input");
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
}

#[test]
fn a_second_link_of_a_failure_s_file_is_removed_with_it_and_counted_once() {
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &[("crash-1", "the input")]);
    std::fs::hard_link(artifacts.join("crash-1"), artifacts.join("crash-2")).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let run = session.held_run().unwrap();
    let failure = Failure::new("campaign", &[], &run, OsStr::new("w0")).unwrap();
    let first = session.drained(&session.origin(), &failure, None).unwrap();
    assert_eq!(
        first.map(|filed| filed.key).as_deref(),
        Some("libfuzzer: crash")
    );
    assert!(names(&artifacts).is_empty(), "{:?}", names(&artifacts));
    assert_eq!(count(&plan.root, "libfuzzer: crash"), Some(1));
}

#[test]
fn a_failed_unlink_of_a_second_link_holds_the_intake_and_the_link_is_a_repeat_of_the_next() {
    use crate::step::{Outcome, Step};
    use crate::store::fixture::scripted;
    let linked = |session: &Session<'_>| {
        let artifacts = left(session, "w0", &[("crash-1", "the input")]);
        std::fs::hard_link(artifacts.join("crash-1"), artifacts.join("crash-2")).unwrap();
        artifacts
    };
    let last = {
        session!(case, plan, worker, session);
        let artifacts = linked(&session);
        let (whole, reached) = scripted([], || filed(&session, &artifacts));
        whole.expect("the filing returns").unwrap();
        let mut unlinks = (0..reached.len()).filter(|&at| reached[at] == Step::Unlink);
        unlinks.next_back().expect("the cleanup unlinks")
    };
    session!(case, plan, worker, session);
    let artifacts = linked(&session);
    let failed = [(last, Outcome::Errno(libc::EIO))];
    let (held, _) = scripted(failed, || filed(&session, &artifacts));
    let held = held.expect("the filing returns");
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
    assert_eq!(names(&artifacts).len(), 1, "{:?}", names(&artifacts));
    assert_eq!(count(&plan.root, "libfuzzer: crash"), Some(1));
    let repeat = filed(&session, &artifacts).unwrap();
    assert_eq!(repeat.rerun, None);
    assert!(names(&artifacts).is_empty(), "{:?}", names(&artifacts));
    assert_eq!(count(&plan.root, "libfuzzer: crash"), Some(2));
    assert_eq!(findings(&plan.root).len(), 1);
}

#[test]
fn a_repair_cut_behind_its_first_line_is_completed_by_the_next() {
    use crate::step::{Outcome, Step};
    use crate::store::fixture::scripted;
    session!(case, plan, worker, session);
    for key in ["a claim", "z claim"] {
        recorded_at(&plan.root, key);
    }
    let repair = || repaired(session.root, &mut BTreeMap::new());
    let (whole, reached) = scripted([], repair);
    whole.expect("the repair returns").unwrap();
    let writes = (0..reached.len()).filter(|&at| reached[at] == Step::Write);
    let second = writes.clone().nth(1).expect("two lines are written");
    assert_eq!(writes.count(), 2);
    std::fs::remove_file(plan.root.join("findings.jsonl")).unwrap();
    let (cut, _) = scripted([(second, Outcome::Kill)], repair);
    assert!(cut.is_none(), "the kill ends the repair");
    let first = findings(&plan.root);
    assert_eq!(first.len(), 1);
    repair().unwrap();
    let lines = findings(&plan.root);
    assert_eq!((lines.len(), &lines[0]), (2, &first[0]));
    assert_ne!(lines[0]["id"], lines[1]["id"]);
}

#[test]
fn a_stalled_reader_of_the_output_blocks_no_second_intake_and_holds_no_list() {
    use crate::step::Step;
    use std::sync::mpsc;
    session!(case, plan, worker, session);
    let kept = |name: &str, claim: &str| {
        let files = [
            ("first-failure.input", name),
            ("first-failure.claim", claim),
        ];
        left(&session, name, &files)
    };
    let (first, second) = (kept("w0", "the first\n"), kept("w1", "the second\n"));
    let (printing, printed) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let filed_both = std::thread::scope(|scope| {
        let session = &session;
        let stalled = scope.spawn(move || {
            let observe = move |step| {
                if step == Step::Print {
                    printing.send(()).unwrap();
                    let _ = released.recv_timeout(Duration::from_secs(30));
                }
            };
            crate::store::fixture::observed(observe, || filed(session, &first))
        });
        let reached = printed.recv_timeout(Duration::from_secs(30));
        reached.expect("the first intake prints its line");
        let other = scope.spawn(move || filed(session, &second));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !other.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let unblocked = other.is_finished();
        release.send(()).unwrap();
        let keys = [stalled, other].map(|intake| intake.join().unwrap().unwrap().key);
        (unblocked, keys)
    });
    let keys = ["the first", "the second"].map(str::to_owned);
    assert_eq!(filed_both, (true, keys));

    recorded_at(&plan.root, "a key with no line");
    let list = plan.root.join("findings.jsonl");
    let (locking, locked) = mpsc::channel();
    let observe = move |step| {
        if step == Step::Print {
            let free = std::fs::File::open(&list).is_ok_and(|list| list.try_lock().is_ok());
            locking.send(free).unwrap();
        }
    };
    let mut counted = read(&plan.root).unwrap().unwrap().keys;
    let repair = || repaired(session.root, &mut counted);
    crate::store::fixture::observed(observe, repair).unwrap();
    assert_eq!(locked.try_iter().collect::<Vec<_>>(), [true]);
    assert_eq!(findings(&plan.root).len(), 3);
}

#[test]
fn a_new_key_s_line_is_printed_though_the_write_of_its_count_fails() {
    use crate::step::{Outcome, Step};
    use crate::store::fixture::scripted;
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let store = {
        session!(case, plan, worker, session);
        let artifacts = left(&session, "w0", &files);
        let (whole, reached) = scripted([], || filed(&session, &artifacts));
        whole.expect("the filing returns").unwrap();
        let print = reached.iter().position(|step| *step == Step::Print);
        let print = print.expect("the filing prints its line");
        let store = (0..print).rev().find(|&at| reached[at] == Step::Rename);
        store.expect("a rename stores the count")
    };
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &files);
    let failed = [(store, Outcome::Errno(libc::EIO))];
    let (held, reached) = scripted(failed, || filed(&session, &artifacts));
    let held = held.expect("the filing returns");
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
    assert_eq!(findings(&plan.root).len(), 1, "premise: the line is listed");
    assert_eq!(count(&plan.root, "a claim"), None, "premise: no count");
    assert!(reached.contains(&Step::Print), "{reached:?}");
}

#[test]
fn a_job_s_failure_stands_only_on_the_artifact_directory_the_run_made_whatever_its_exit() {
    use std::os::unix::process::ExitStatusExt;
    session!(case, plan, worker, session);
    let run = session.held_run().unwrap();
    let made = session.made("w7").unwrap();
    std::fs::write(session.directory.join("w7.stderr"), "").unwrap();
    let log = run.opened(OsStr::new("w7.stderr")).unwrap().unwrap();
    let job = Job {
        arguments: Vec::new(),
        log: session.directory.join("w7.stderr"),
        beside: &run,
        artifacts: &made,
        limit: std::time::Instant::now(),
    };
    let ended = Ended {
        status: Some(std::process::ExitStatus::from_raw(0)),
        killed: None,
        out_of_memory: false,
        counts: None,
        output: "w7.stderr".into(),
        stopped: false,
        filed: None,
    };
    let of = || Failure::of("campaign", &run, OsStr::new("w7"), &job, &ended, &log).map(drop);
    of().unwrap();
    let named = session.directory.join("w7");
    std::fs::rename(&named, named.with_extension("aside")).unwrap();
    std::fs::create_dir(&named).unwrap();
    let refused = of();
    assert!(
        matches!(&refused, Err(Unhanded::Another(Error::Held(reason))) if reason.contains("w7 is another directory")),
        "{refused:?}"
    );
}

#[test]
fn a_handoff_that_a_host_fault_ends_is_filed_by_the_next_start_and_a_displaced_one_is_not() {
    use crate::step::{Outcome, Script, Step};
    use std::os::unix::process::ExitStatusExt;
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let run = session.held_run().unwrap();
    let kept = |name: &str| {
        let claim = format!("the claim of {name}\n");
        let files = [
            ("first-failure.input", name),
            ("first-failure.claim", &claim),
        ];
        left(&session, name, &files)
    };
    let handed_off = |name: &str, fault: Option<Step>| {
        let made = session.made(name).unwrap();
        let artifacts = kept(name);
        if fault.is_none() {
            std::fs::rename(&artifacts, artifacts.with_extension("aside")).unwrap();
            kept(name);
        }
        let output = format!("{name}.stderr");
        std::fs::write(session.directory.join(&output), "").unwrap();
        let log = run.opened(OsStr::new(&output)).unwrap().unwrap();
        let job = Job {
            arguments: Vec::new(),
            log: session.directory.join(&output),
            beside: &run,
            artifacts: &made,
            limit: Instant::now(),
        };
        let ended = Ended {
            status: Some(std::process::ExitStatus::from_raw(1 << 8)),
            killed: None,
            out_of_memory: false,
            counts: None,
            output,
            stopped: false,
            filed: None,
        };
        let nth = fault.map(|step| (step, 0, Outcome::Errno(libc::EIO)));
        crate::step::install(Some(Script {
            nth,
            ..Default::default()
        }));
        let failure = Failure::of("campaign", &run, OsStr::new(name), &job, &ended, &log);
        crate::step::install(None);
        let ended = failure.map(drop);
        ended.map_err(|unhanded| session.unhanded(name.to_owned(), unhanded))
    };
    for (name, fault) in [
        ("w0", Some(Step::Open)),
        ("w1", Some(Step::Stat)),
        ("w2", None),
    ] {
        let held = handed_off(name, fault);
        assert!(matches!(&held, Err(Error::Held(_))), "{name}: {held:?}");
    }
    let last = read(&plan.root).unwrap().unwrap().last.unwrap();
    assert_eq!(last.refused, ["w2"]);
    drop(run);
    let directory = session.directory.clone();
    drop(session);
    let _next = started(&plan, &worker, PEN, &locked).unwrap();
    let keys: Vec<Value> = findings(&plan.root)
        .iter()
        .map(|line| line["key"].clone())
        .collect();
    assert_eq!(keys, ["the claim of w0", "the claim of w1"]);
    assert_eq!(
        names(&directory.join("w2")),
        ["first-failure.claim", "first-failure.input"]
    );
}

#[test]
fn a_refused_publication_leaves_its_key_unknown_to_the_intakes_behind_it() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let named = plan.root.join("failures").join(id("a claim"));
    let staged = named.with_extension("tmp");
    let (from, aside) = (staged.clone(), case.root.join("aside"));
    let mut swap = Some(move || {
        std::fs::rename(&from, &aside).unwrap();
        std::fs::create_dir(&from).unwrap();
    });
    let observe = move |step| {
        if step == Step::Rename
            && staged.join("record.json").exists()
            && let Some(swap) = swap.take()
        {
            swap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("staged")),
        "{refused:?}"
    );
    assert!(named.is_dir(), "premise: an entry stands at the key's name");
    let behind = left(&session, "w1", &files);
    let held = filed(&session, &behind);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("did not publish")),
        "{held:?}"
    );
    assert_eq!(count(&plan.root, "a claim"), None);
    assert!(findings(&plan.root).is_empty());
    assert_eq!(names(&behind), files.map(|(file, _)| file));
    assert!(session.filing.lock().unwrap().storing.is_empty());
}

#[test]
fn a_publication_whose_rename_fails_leaves_its_key_free_for_the_next_filing() {
    use crate::step::Outcome;
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let rename = publication_s_rename(&files);
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &files);
    let failed = [(rename, Outcome::Errno(libc::EIO))];
    let (held, _) = crate::store::fixture::scripted(failed, || filed(&session, &artifacts));
    let held = held.expect("the filing returns");
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
    let failures = plan.root.join("failures");
    assert!(!failures.join(id("a claim")).exists());
    let staged = failures.join(id("a claim") + ".tmp");
    assert!(
        staged.join("record.json").exists(),
        "premise: the rename that fails is the one behind the staging"
    );
    let first = filed(&session, &artifacts).unwrap();
    assert_eq!(
        (first.key.as_str(), first.rerun),
        ("a claim", Some("not run"))
    );
    let repeat = filed(&session, &left(&session, "w1", &files)).unwrap();
    assert_eq!((repeat.key.as_str(), repeat.rerun), ("a claim", None));
    assert_eq!(count(&plan.root, "a claim"), Some(2));
    assert_eq!(findings(&plan.root).len(), 1);
}

#[test]
fn the_judgment_reads_the_findings_list_through_an_admitted_handle() {
    session!(case, plan, worker, session);
    let control = control(&plan.root);
    let stored = claimed(&session, PLANTED);
    judged_as(&plan.root, "reproduced");
    let filed = Filed {
        key: stored.key,
        rerun: Some("reproduced"),
        cut: false,
        kept: false,
    };
    let list = plan.root.join("control/findings.jsonl");
    let link = case.root.join("link");
    std::fs::hard_link(&list, &link).unwrap();
    let linked = caught(&control, &filed);
    let refused = |held: &Result<bool, Error>, reason: &str| match held {
        Err(Error::Unreadable(Unreadable::Io(error))) => error.to_string().contains(reason),
        _ => false,
    };
    assert!(refused(&linked, "2 links"), "{linked:?}");
    std::fs::remove_file(&link).unwrap();
    let elsewhere = control.list(&entry("findings.jsonl")).unwrap();
    let busy = caught(&control, &filed);
    assert!(refused(&busy, "open as a list elsewhere"), "{busy:?}");
    drop(elsewhere);
    assert!(caught(&control, &filed).unwrap());
    let (from, to, mut moved) = (list.clone(), case.root.join("moved"), false);
    let observe = move |step| {
        let admitted = || {
            let list = std::fs::File::open(&from).unwrap();
            matches!(list.try_lock(), Err(std::fs::TryLockError::WouldBlock))
        };
        if step == crate::step::Step::Read && !moved && admitted() {
            moved = true;
            std::fs::rename(&from, &to).unwrap();
            std::fs::write(&from, b"").unwrap();
        }
    };
    let judged = crate::store::fixture::observed(observe, || caught(&control, &filed));
    assert_eq!(
        std::fs::read(&list).unwrap(),
        b"",
        "premise: the list is read"
    );
    assert!(
        matches!(&judged, Err(Error::Held(text)) if text.contains("gives another entry")),
        "{judged:?}"
    );
}

#[test]
fn a_repair_reads_the_list_it_admitted_whatever_list_takes_its_name() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let (list, aside) = (plan.root.join("findings.jsonl"), case.root.join("aside"));
    let line = std::fs::read(&list).unwrap();
    std::fs::write(&list, b"").unwrap();
    let (from, to, swapped, mut opens) = (list.clone(), aside.clone(), line.clone(), 0);
    let observe = move |step| {
        opens += usize::from(step == Step::Open);
        if step == Step::Open && opens == 2 {
            std::fs::rename(&from, &to).unwrap();
            std::fs::write(&from, &swapped).unwrap();
        }
    };
    let mut keys = BTreeMap::new();
    let repair = || repaired(session.root, &mut keys);
    let held = crate::store::fixture::observed(observe, repair);
    assert!(
        aside.exists(),
        "premise: the repair reached its second open"
    );
    assert!(matches!(&held, Err(Error::Held(_))), "{held:?}");
    assert_eq!(std::fs::read(&aside).unwrap(), b"");
    assert_eq!(std::fs::read(&list).unwrap(), line);
}

const OVERREAD: &str = "AddressSanitizer: heap-buffer-overflow on address 0xfc1f86414499 at pc \
                        0xaaaae43c5624 bp 0xffffffe970d0 sp 0xffffffe970c8";
const USED: &str = "AddressSanitizer: heap-use-after-free on address 0xfc1f8aa14490 at pc \
                    0xaaaabee554a0 bp 0xffffdf196590 sp 0xffffdf196588";
const FIRST: [&str; 3] = [
    "in core::ptr::read_volatile::<u8> /rustc/library/core/src/ptr/mod.rs:2141:9",
    "in kestrike::a::first /src/a.rs:606:22",
    "in kestrike::sim::fuzz::one_input /src/sim/fuzz.rs:313:19",
];
const SECOND: [&str; 7] = [
    "in __sanitizer_print_stack_trace (/worker+0x1b91100) (BuildId: dcb18639)",
    "in fuzzer::PrintStackTrace() /cargo/libfuzzer/FuzzerUtil.cpp:210:38",
    "in fuzzer::Fuzzer::CrashCallback() /cargo/libfuzzer/FuzzerLoop.cpp:231:18",
    " (/lib64/libc.so.6+0x8d7b0) (BuildId: c5e64e73)",
    "in abort (/lib64/libc.so.6+0x30260) (BuildId: c5e64e73)",
    "in std::process::abort /rustc/library/std/src/process.rs:2638:5",
    "in kestrike::b::second /src/b.rs:655:13",
];
const AT_FIRST: &str =
    "libfuzzer: crash in kestrike::a::first: AddressSanitizer: heap-buffer-overflow";
const AT_SECOND: &str = "libfuzzer: crash in kestrike::b::second: libFuzzer: deadly signal";

fn crashed(session: &Session<'_>, name: &str, file: &str, output: Option<&str>) -> Filed {
    let artifacts = left(session, name, &[(file, name)]);
    if let Some(output) = output {
        let output = output.replace("crash-b567", file);
        std::fs::write(session.directory.join(format!("{name}.stderr")), output).unwrap();
    }
    let filed = filed(session, &artifacts).unwrap();
    assert!(names(&artifacts).is_empty(), "{name} keeps a file");
    filed
}

fn timed_out(frames: &[&str]) -> String {
    let report = reported("libFuzzer: timeout after 61 seconds", frames);
    let (report, unit) = report.split_once("MS: 0").unwrap();
    format!("ALARM: working on the last Unit for 61 seconds\nMS: 0{unit}{report}")
}

fn drained(session: &Session<'_>, name: &str) {
    let run = session.held_run().unwrap();
    let failure = Failure::new("campaign", &[], &run, OsStr::new(name)).unwrap();
    session.drained(&session.origin(), &failure, None).unwrap();
    let left = names(&session.directory.join(name));
    assert!(left.is_empty(), "{name} keeps {left:?}");
}

fn input(root: &Path, key: &str) -> String {
    let stored = root.join("failures").join(id(key));
    std::fs::read_to_string(stored.join("input")).unwrap()
}

fn keys(root: &Path) -> Vec<String> {
    let keys = findings(root).into_iter();
    keys.map(|line| line["key"].as_str().unwrap().to_owned())
        .collect()
}

/// `leaked` builds a LeakSanitizer report for the input file `file`, with `place` as the allocation
/// trace's first caller outside the runtimes.
fn leaked(place: &str, file: &str) -> String {
    let allocator = [
        "in malloc (/worker+0x1c373d8) (BuildId: 135de15e)",
        "in <kestrike::instrument::CountingAlloc as core::alloc::global::GlobalAlloc>::alloc \
         /src/instrument.rs:200:37",
        "in __rustc::__rust_alloc /src/instrument.rs:182:16",
        "in alloc::alloc::alloc /rustc/library/alloc/src/alloc.rs:124:9",
        "in alloc::vec::from_elem::<u8> /rustc/library/alloc/src/vec/mod.rs:3778:5",
    ];
    let callers = [
        format!("in {place} /src/leak.rs:253:26"),
        "in kestrike::sim::fuzz::one_input /src/sim/fuzz.rs:313:17".to_owned(),
    ];
    let frames = allocator.iter().map(|frame| (*frame).to_owned());
    let trace: String = frames
        .chain(callers)
        .enumerate()
        .map(|(number, frame)| format!("    #{number} 0xaaaabe5b{number:04x} {frame}\n"))
        .collect();
    format!(
        "INFO: Seed: 2828382039\n\n==1155031==ERROR: LeakSanitizer: detected memory leaks\n\nDirect \
         leak of 4096 byte(s) in 1 object(s) allocated from:\n{trace}\nSUMMARY: AddressSanitizer: \
         4096 byte(s) leaked in 1 allocation(s).\n\nINFO: to ignore leaks on libFuzzer side use \
         -detect_leaks=0.\n\nMS: 0 ; base unit: adc83b19\n\
         artifact_prefix='./'; Test unit written to ./{file}\n"
    )
}

#[test]
fn leaks_at_two_places_are_two_keys_each_with_its_input() {
    session!(case, plan, worker, session);
    let places = ["kestrike::a::first", "kestrike::b::second"];
    let filed: Vec<Filed> = (places.iter().enumerate())
        .map(|(number, place)| {
            let (name, file) = (format!("w{number}"), format!("leak-{}", number + 1));
            crashed(&session, &name, &file, Some(&leaked(place, &file)))
        })
        .collect();
    assert_ne!(
        filed[0].key, filed[1].key,
        "the leak at the second place is counted under the first leak's key"
    );
    let placed = places
        .map(|place| format!("libfuzzer: leak in {place}: LeakSanitizer: detected memory leaks"));
    assert_eq!([&filed[0].key, &filed[1].key], [&placed[0], &placed[1]]);
    assert_eq!(keys(&plan.root), placed);
    assert_eq!(input(&plan.root, &filed[0].key), "w0");
    assert_eq!(input(&plan.root, &filed[1].key), "w1");
}

#[test]
fn crashes_at_two_places_are_two_keys_each_with_its_input() {
    session!(case, plan, worker, session);
    let other = OVERREAD.replace("0xfc1f86414499", "0xfc1fa3614499");
    let workers = [
        ("w0", reported(OVERREAD, &FIRST), AT_FIRST, Some("not run")),
        (
            "w1",
            reported("libFuzzer: deadly signal", &SECOND),
            AT_SECOND,
            Some("not run"),
        ),
        ("w2", reported(&other, &FIRST), AT_FIRST, None),
    ];
    for (number, (name, output, key, rerun)) in workers.iter().enumerate() {
        let filed = crashed(
            &session,
            name,
            &format!("crash-{}", number + 1),
            Some(output),
        );
        assert_eq!((filed.key.as_str(), filed.rerun), (*key, *rerun), "{name}");
    }
    assert_eq!(keys(&plan.root), [AT_FIRST, AT_SECOND]);
    let mut stored = [id(AT_FIRST), id(AT_SECOND)];
    stored.sort();
    assert_eq!(names(&plan.root.join("failures")), stored);
    assert_eq!(input(&plan.root, AT_FIRST), "w0");
    assert_eq!(input(&plan.root, AT_SECOND), "w1");
    assert_eq!(count(&plan.root, AT_FIRST), Some(2));
    assert_eq!(count(&plan.root, AT_SECOND), Some(1));
    assert_eq!(count(&plan.root, "libfuzzer: crash"), None);
}

#[test]
fn two_error_types_in_one_function_are_two_keys() {
    session!(case, plan, worker, session);
    let used = "libfuzzer: crash in kestrike::a::first: AddressSanitizer: heap-use-after-free";
    let over = crashed(&session, "w0", "crash-1", Some(&reported(OVERREAD, &FIRST)));
    let after = crashed(&session, "w1", "crash-2", Some(&reported(USED, &FIRST)));
    assert_eq!((over.key.as_str(), after.key.as_str()), (AT_FIRST, used));
    assert_eq!(keys(&plan.root), [AT_FIRST, used]);
    assert_eq!(input(&plan.root, AT_FIRST), "w0");
    assert_eq!(input(&plan.root, used), "w1");
    assert_eq!(count(&plan.root, AT_FIRST), Some(1));
    assert_eq!(count(&plan.root, used), Some(1));
}

#[test]
fn a_double_free_from_two_callers_is_two_keys_each_with_its_input() {
    session!(case, plan, worker, session);
    let freed = "AddressSanitizer: attempting double-free on 0xfc2f8ba078b0 in thread T0:";
    let from = |caller: &str| {
        let caller = format!("in {caller} /src/caller.rs:598:18");
        let frames = [
            "in free (/worker+0x1b893ec) (BuildId: dcb18639)",
            "in <kestrike::instrument::CountingAlloc as core::alloc::global::GlobalAlloc>::dealloc \
             /src/instrument.rs:240:25",
            "in __rustc::__rust_dealloc /src/instrument.rs:182:16",
            "in alloc::alloc::dealloc /rustc/library/alloc/src/alloc.rs:162:14",
            &caller,
        ];
        reported(freed, &frames)
    };
    let key = |caller: &str| {
        format!("libfuzzer: crash in {caller}: AddressSanitizer: attempting double-free")
    };
    let callers = ["kestrike::a::first", "kestrike::b::second"];
    for (name, caller) in ["w0", "w1"].into_iter().zip(callers) {
        let filed = crashed(&session, name, "crash-1", Some(&from(caller)));
        assert_eq!((filed.key, filed.rerun), (key(caller), Some("not run")));
        assert_eq!(input(&plan.root, &key(caller)), name);
    }
    assert_eq!(keys(&plan.root), callers.map(key));
}

#[test]
fn an_input_that_no_report_names_keeps_the_kind_key() {
    session!(case, plan, worker, session);
    let output = reported(OVERREAD, &FIRST);
    left(&session, "w0", &[("crash-1", "a"), ("crash-2", "b")]);
    std::fs::write(session.directory.join("w0.stderr"), &output).unwrap();
    drained(&session, "w0");
    assert_eq!(keys(&plan.root), ["libfuzzer: crash"]);
    assert_eq!(count(&plan.root, "libfuzzer: crash"), Some(2));

    left(&session, "w1", &[("crash-3", "c"), ("crash-4", "d")]);
    let named = output.replace("crash-b567", "crash-4");
    std::fs::write(session.directory.join("w1.stderr"), named).unwrap();
    drained(&session, "w1");
    assert_eq!(keys(&plan.root), ["libfuzzer: crash", AT_FIRST]);
    assert_eq!(count(&plan.root, "libfuzzer: crash"), Some(3));
    assert_eq!(count(&plan.root, AT_FIRST), Some(1));
    assert_eq!(input(&plan.root, AT_FIRST), "d");

    left(&session, "merge", &[("crash-5", "e"), ("crash-6", "f")]);
    std::fs::write(session.directory.join("merge.stderr"), &output).unwrap();
    drained(&session, "merge");
    assert_eq!(keys(&plan.root), ["libfuzzer: crash", AT_FIRST]);
    assert_eq!(count(&plan.root, "libfuzzer: crash"), Some(5));
    assert_eq!(input(&plan.root, "libfuzzer: crash"), "a");
}

#[test]
fn each_input_of_a_merge_is_keyed_by_its_own_report() {
    session!(case, plan, worker, session);
    let named = |report: String, file: &str| report.replace("crash-b567", file);
    let filler = "INFO: a line of an inner process\n".repeat(4096);
    let output = [
        named(reported(OVERREAD, &FIRST), "crash-1"),
        filler.clone(),
        named(timed_out(&SECOND), "timeout-3"),
        named(reported("libFuzzer: deadly signal", &SECOND), "crash-2"),
        filler,
        reported(USED, &FIRST),
    ]
    .concat();
    let files = [
        ("crash-1", "a"),
        ("crash-2", "b"),
        ("timeout-3", "c"),
        ("crash-4", "d"),
    ];
    left(&session, "merge", &files);
    std::fs::write(session.directory.join("merge.stderr"), output).unwrap();
    drained(&session, "merge");
    let timed = "libfuzzer: timeout in kestrike::b::second: libFuzzer: timeout";
    let filed = [
        (timed, "c"),
        (AT_FIRST, "a"),
        (AT_SECOND, "b"),
        ("libfuzzer: crash", "d"),
    ];
    assert_eq!(keys(&plan.root), filed.map(|(key, _)| key));
    for (key, bytes) in filed {
        assert_eq!(input(&plan.root, key), bytes, "{key}");
        assert_eq!(count(&plan.root, key), Some(1), "{key}");
    }
}

#[test]
fn a_timeout_and_a_crash_of_one_input_are_two_keys_each_with_that_input() {
    session!(case, plan, worker, session);
    let named = |report: String, file: &str| report.replace("crash-b567", file);
    let output = [
        named(timed_out(&SECOND), "timeout-1"),
        named(reported(OVERREAD, &FIRST), "crash-1"),
    ]
    .concat();
    let files = [("timeout-1", "a"), ("crash-1", "a"), ("slow-unit-1", "a")];
    left(&session, "merge", &files);
    std::fs::write(session.directory.join("merge.stderr"), output).unwrap();
    drained(&session, "merge");
    let timed = "libfuzzer: timeout in kestrike::b::second: libFuzzer: timeout";
    assert_eq!(keys(&plan.root), [timed, AT_FIRST]);
    for key in [timed, AT_FIRST] {
        assert_eq!(input(&plan.root, key), "a", "{key}");
        assert_eq!(count(&plan.root, key), Some(1), "{key}");
    }
}

#[test]
fn an_oom_file_keeps_the_kind_key() {
    session!(case, plan, worker, session);
    let profile = [
        "in malloc (/worker+0x1b89658) (BuildId: dcb18639)",
        "in kestrike::b::grown /src/b.rs:681:27",
    ];
    let output = reported(
        "libFuzzer: out-of-memory (used: 4087Mb; limit: 256Mb)",
        &profile,
    );
    let filed = crashed(&session, "w0", "oom-1", Some(&output));
    assert_eq!(
        (filed.key.as_str(), filed.rerun),
        ("libfuzzer: oom", Some("not run"))
    );
    assert_eq!(keys(&plan.root), ["libfuzzer: oom"]);
}

#[test]
fn a_crash_with_no_frame_in_its_output_keeps_libfuzzer_crash() {
    session!(case, plan, worker, session);
    let unnamed = [" (/worker+0x45a5620)", " (/lib64/libc.so.6+0x8d7b0)"];
    let runtimes = [SECOND[0], SECOND[1], SECOND[4], SECOND[5]];
    let outputs = [
        None,
        Some("INFO: Seed: 3093582233\n".to_owned()),
        Some(reported(OVERREAD, &unnamed)),
        Some(reported("libFuzzer: deadly signal", &runtimes)),
        Some(reported("0xfc1f86414499 is its first word", &FIRST)),
    ];
    for (number, output) in outputs.iter().enumerate() {
        let name = format!("w{number}");
        let filed = crashed(&session, &name, "crash-1", output.as_deref());
        assert_eq!(filed.key, "libfuzzer: crash", "{name}");
    }
    assert_eq!(count(&plan.root, "libfuzzer: crash"), Some(5));
    assert_eq!(input(&plan.root, "libfuzzer: crash"), "w0");

    let placed = crashed(&session, "w5", "crash-1", Some(&reported(OVERREAD, &FIRST)));
    assert_eq!(
        (placed.key.as_str(), placed.rerun),
        (AT_FIRST, Some("not run"))
    );
    let late = crashed(&session, "w6", "timeout-1", Some(&timed_out(&SECOND)));
    let timed = "libfuzzer: timeout in kestrike::b::second: libFuzzer: timeout";
    assert_eq!(late.key, timed);
    assert_eq!(keys(&plan.root), ["libfuzzer: crash", AT_FIRST, timed]);
    assert_eq!(count(&plan.root, "libfuzzer: crash"), Some(5));
    assert_eq!(input(&plan.root, "libfuzzer: crash"), "w0");
}

#[test]
fn a_failed_open_or_read_of_the_output_holds_the_filing_and_gives_no_kind_key() {
    use crate::step::{Outcome, Script, Step};

    session!(case, plan, worker, session);
    let output = |name: &str| {
        let place = format!("in kestrike::a::{name} /src/a.rs:606:22");
        reported(OVERREAD, &[FIRST[0], &place, FIRST[2]]).replace("crash-b567", "crash-1")
    };
    let placed = |name: &str| AT_FIRST.replace("first", name);
    let scripted = |directory: &str, name: &str, nth| {
        let artifacts = left(&session, directory, &[("crash-1", name)]);
        std::fs::write(
            session.directory.join(format!("{directory}.stderr")),
            output(name),
        )
        .unwrap();
        crate::step::install(Some(Script {
            nth,
            ..Default::default()
        }));
        let filed = filed(&session, &artifacts);
        (filed, crate::step::install(None).unwrap().reached)
    };
    for directory in ["w0", "merge"] {
        let clean = format!("clean_{directory}");
        let (filed, reached) = scripted(directory, &clean, None);
        assert_eq!(filed.unwrap().key, placed(&clean));
        let (mut output_held, mut unread) = (0, 0);
        for step in [Step::Open, Step::Read] {
            for nth in 0..reached.iter().filter(|at| **at == step).count() {
                let name = format!("{directory}_{step:?}_{nth}").to_lowercase();
                let fault = (step, nth, Outcome::Errno(libc::EIO));
                match scripted(directory, &name, Some(fault)).0 {
                    Ok(filed) => assert_eq!(filed.key, placed(&name)),
                    Err(Error::Held(text)) if text.contains(&format!("{directory}.stderr")) => {
                        output_held += 1;
                    }
                    Err(_) => {}
                }
                let stored = plan.root.join("failures").join(id(&placed(&name)));
                match std::fs::read_to_string(stored.join("stderr.tail")) {
                    Ok(tail) if tail.is_empty() => unread += 1,
                    Ok(tail) => assert_eq!(tail, output(&name), "{name}: the stored end"),
                    Err(_) => {}
                }
            }
        }
        assert_eq!(
            (output_held, unread),
            (2, 2),
            "{directory}: the open and the read of the output hold the filing that takes its \
             place from the output, and each leaves an empty end where a filing stores the \
             output's end"
        );
    }
    assert_eq!(count(&plan.root, "libfuzzer: crash"), None);
}

#[test]
fn a_place_key_cuts_its_place_and_keeps_its_error_type() {
    session!(case, plan, worker, session);
    let long = format!("in kestrike::{}::first /src/a.rs:606:22", "a".repeat(300));
    let over = reported(OVERREAD, &[&long]);
    let used = reported(USED, &[&long]);
    let over = crashed(&session, "w0", "crash-1", Some(&over));
    let used = crashed(&session, "w1", "crash-2", Some(&used));
    let cut = |kept: usize, error: &str| {
        let place = "a".repeat(kept);
        format!("libfuzzer: crash in kestrike::{place}: AddressSanitizer: {error}")
    };
    let keyed = [
        cut(186, "heap-buffer-overflow"),
        cut(187, "heap-use-after-free"),
    ];
    assert_eq!([over.key, used.key], keyed);
    assert_eq!(keyed.each_ref().map(String::len), [256, 256]);
    assert_eq!(keys(&plan.root), keyed);
    assert_eq!(input(&plan.root, &keyed[0]), "w0");
    assert_eq!(input(&plan.root, &keyed[1]), "w1");
}

const BYTES: &str = "faulted: complete violation fired=03 required=03, identity \
     02010100013600d35fb575692400011c76eac6af6124d90dd88d5e2fe40fbc708a84e3c4d019120000000000";
const HISTORY: &str = "faulted: complete violation fired=03 required=03, identity \
     020102000133009570cdaaea54cf1b904dbb4b70678980e0812e424153fd66820b40c2406b47e80000000000";
const RESOURCES: &str = "faulted: complete violation fired=03 required=03, identity \
     02010400013100bc2074aab2f29448de9b97a7a3836b21b24fbdd0b1d2ef49dd02511b98c7d5e20000000000";
const KEPT_EARLIER: &str = "kept the earlier failure: File exists (os error 17)";
const JUDGED_AT: &str =
    "libfuzzer: crash in sim_worker::sim::fuzz::one_input: libFuzzer: deadly signal";

pub(super) fn judged(claim: &str, kept: &str, file: &str) -> String {
    let own = "in sim_worker::sim::fuzz::one_input /src/sim/fuzz.rs:326:9";
    let frames = SECOND[..6].iter().chain([&own]).enumerate();
    let trace: String = frames
        .map(|(number, frame)| format!("    #{number} 0xaaaae43c{number:04x} {frame}\n"))
        .collect();
    format!(
        "fuzz: audited and tore down campaign: {claim}; 3 teardowns; retained {kept}\n\
         fuzz: campaign executed=1 pass=0 unsuccessful=0 invalid=0 incomplete=0 unsupported=0 \
         failure=1 nonseed_pass=0\n==220044== ERROR: libFuzzer: deadly signal\n{trace}\
         NOTE: libFuzzer has rudimentary signal handlers.\n      Combine libFuzzer with \
         AddressSanitizer or similar for better crash reports.\nSUMMARY: libFuzzer: deadly \
         signal\nMS: 0 ; base unit: 0000000000000000000000000000000000000000\n\
         artifact_prefix='./'; Test unit written to ./{file}\n"
    )
}

fn merged_output() -> String {
    [
        judged(BYTES, "/fuzz/runs/0/merge/first-failure.bundle", "crash-a"),
        "MERGE-OUTER: attempt 2\n".to_owned(),
        judged(HISTORY, KEPT_EARLIER, "crash-b"),
        "MERGE-OUTER: attempt 3\n".to_owned(),
        judged(RESOURCES, KEPT_EARLIER, "crash-c"),
    ]
    .concat()
}

#[test]
fn each_judged_failure_of_a_merge_is_keyed_by_its_own_claim() {
    session!(case, plan, worker, session);
    let first = format!("{BYTES}\n");
    let files = [
        ("first-failure.input", "a"),
        ("first-failure.bundle", "the bundle"),
        ("first-failure.claim", first.as_str()),
        ("crash-a", "a"),
        ("crash-b", "b"),
        ("crash-c", "c"),
    ];
    left(&session, "merge", &files);
    std::fs::write(session.directory.join("merge.stderr"), merged_output()).unwrap();
    drained(&session, "merge");
    assert_eq!(keys(&plan.root), [BYTES, HISTORY, RESOURCES]);
    for (claim, bytes) in [(BYTES, "a"), (HISTORY, "b"), (RESOURCES, "c")] {
        assert_eq!(input(&plan.root, claim), bytes, "{claim}");
        assert_eq!(count(&plan.root, claim), Some(1), "{claim}");
        let stored = plan.root.join("failures").join(id(claim));
        let kept = std::fs::read_to_string(stored.join("claim")).unwrap();
        assert_eq!(kept, format!("{claim}\n"));
    }
    assert_eq!(count(&plan.root, JUDGED_AT), None);
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_merge_s_judged_failures_are_each_rerun_under_their_own_claim() {
    let _processes = processes();
    let host = Delegation::new("intake-judged");
    let case = Case::new();
    let plan = plan(&case, 1);
    let merge = format!(
        "printf m > \"$new/merged\"\nfor unit in a b c; do printf $unit > \
         \"$artifacts/crash-$unit\"; done\nprintf a > \"$artifacts/first-failure.input\"\n\
         printf '%s\\n' '{BYTES}' > \"$artifacts/first-failure.claim\"\n\
         cat >&2 <<'OUTPUT'\n{}OUTPUT\necho 'MERGE-OUTER: successful in 4 attempt(s)' >&2\n\
         exit 0",
        merged_output()
    );
    let single = format!(
        "case $(cat \"$input\") in\na) claim='{BYTES}';;\nb) claim='{HISTORY}';;\n\
         *) claim='{RESOURCES}';;\nesac\ncp \"$input\" \"$artifacts/first-failure.input\"\n\
         printf '%s\\n' \"$claim\" > \"$artifacts/first-failure.claim\"\nexit 1"
    );
    let worker = worker_with(&case, "worker.sh", PASSING, &merge, &single);
    let record = fuzzed(&plan, &worker, &host, BOUNDS);
    assert_eq!(record["merge"]["key"], BYTES);
    let lines = findings(&plan.root);
    let filed: Vec<_> = lines
        .iter()
        .map(|line| {
            (
                line["key"].as_str().unwrap(),
                line["rerun"].as_str().unwrap(),
            )
        })
        .collect();
    let reproduced = [BYTES, HISTORY, RESOURCES].map(|claim| (claim, "reproduced"));
    assert_eq!(filed, reproduced);
    for (claim, bytes) in [(BYTES, "a"), (HISTORY, "b"), (RESOURCES, "c")] {
        assert_eq!(input(&plan.root, claim), bytes, "{claim}");
    }
    assert!(names(&plan.root.join("runs/0/merge")).is_empty());
}

fn digest_key(bytes: &str) -> String {
    use sha2::Digest as _;
    let digest = Sha256::digest(bytes.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("worker: input without a claim: {hex}")
}

#[test]
fn an_input_kept_without_its_claim_takes_the_claim_its_worker_printed() {
    session!(case, plan, worker, session);
    let full = "kept the earlier failure: No space left on device (os error 28)";
    for (name, files) in [
        ("w0", &[("first-failure.input", "i"), ("crash-1", "i")][..]),
        (
            "w1",
            &[
                ("first-failure.input", "j"),
                ("first-failure.claim", ""),
                ("crash-1", "j"),
            ],
        ),
    ] {
        let artifacts = left(&session, name, files);
        let output = judged(HISTORY, full, "crash-1");
        std::fs::write(session.directory.join(format!("{name}.stderr")), output).unwrap();
        let filed = filed(&session, &artifacts).unwrap();
        assert_eq!(filed.key, HISTORY, "{name}");
        assert!(names(&artifacts).is_empty(), "{name}");
    }
    assert_eq!(keys(&plan.root), [HISTORY]);
    assert_eq!(count(&plan.root, HISTORY), Some(2));
    assert_eq!(input(&plan.root, HISTORY), "i");
    let stored = plan.root.join("failures").join(id(HISTORY));
    let kept = std::fs::read_to_string(stored.join("claim")).unwrap();
    assert_eq!(kept, format!("{HISTORY}\n"));
}

#[test]
fn an_input_whose_claim_is_unknown_is_a_repeat_of_its_own_bytes_alone() {
    session!(case, plan, worker, session);
    let unclaimed = |name: &str, files: &[(&str, &str)]| {
        let artifacts = left(&session, name, files);
        let filed = filed(&session, &artifacts).unwrap();
        assert!(names(&artifacts).is_empty(), "{name}");
        (filed.key, filed.rerun)
    };
    let first = unclaimed("w0", &[("first-failure.input", "i")]);
    assert_eq!(first, (digest_key("i"), Some("not run")));
    let second = unclaimed("w1", &[("first-failure.input", "j")]);
    assert_eq!(second, (digest_key("j"), Some("not run")));
    let empty = [("first-failure.input", "k"), ("first-failure.claim", "")];
    assert_eq!(unclaimed("w2", &empty), (digest_key("k"), Some("not run")));
    let again = unclaimed("w3", &[("first-failure.input", "i")]);
    assert_eq!(again, (digest_key("i"), None));
    assert_eq!(keys(&plan.root), ["i", "j", "k"].map(digest_key));
    for (bytes, counted) in [("i", 2), ("j", 1), ("k", 1)] {
        let key = digest_key(bytes);
        assert_eq!(input(&plan.root, &key), bytes);
        assert_eq!(count(&plan.root, &key), Some(counted), "{bytes}");
    }
    assert_eq!(count(&plan.root, "worker: input without a claim"), None);
    assert_eq!(count(&plan.root, ""), None);
}

#[test]
fn one_panic_site_has_one_key_for_each_message_whatever_its_values() {
    session!(case, plan, worker, session);
    let site = "the run panicked at crates/kestrike/src/net/fetch.rs:118:9";
    let other = "the run panicked at crates/kestrike/src/net/fetch.rs:204:13";
    let unknown = "the run panicked at an unknown location";
    let panicked = |name: &str, claim: &str| {
        let claim = format!("{claim}\n");
        let files = [
            ("first-failure.input", name),
            ("first-failure.claim", claim.as_str()),
        ];
        filed(&session, &left(&session, name, &files)).unwrap().key
    };
    let indexed = |index: u8| format!("{site}: the len is 16 but the index is {index}");
    let valued = format!("{site}: the len is # but the index is #");
    assert_eq!(panicked("w0", &indexed(17)), valued);
    assert_eq!(panicked("w1", &indexed(18)), valued);
    let refused = ["Ledger", "BudgetExhausted"]
        .map(|refusal| format!("{site}: a promised extent refused: {refusal}"));
    assert_eq!(panicked("w2", &refused[0]), refused[0]);
    assert_eq!(panicked("w3", &refused[1]), refused[1]);
    let listed = format!("{site}: the extents [#] overlap at #");
    let two = format!("{site}: the extents [3..9, 0x7f3a..0x7f40] overlap at 9c1e");
    let three = format!("{site}: the extents [4..8, 12..16, 0x7f3a..0x7f40] overlap at 5");
    assert_eq!(panicked("w4", &two), listed);
    assert_eq!(panicked("w5", &three), listed);
    let lined = format!("{other}: assertion `left == right` failed");
    let compared = |left: &str| {
        let message = format!("assertion `left == right` failed\n  left: {left}\n right: Ledger");
        format!("{other}: {}", message.escape_debug())
    };
    assert_eq!(panicked("w6", &compared("Suffix")), lined);
    assert_eq!(panicked("w9", &compared("Segment")), lined);
    let path = format!("{other}: {}", r"no file at C:\new".escape_debug());
    assert_eq!(panicked("w10", &path), path);
    let payloads = ["a non-text payload", "left: 3"].map(|text| format!("{unknown}: {text}"));
    assert_eq!(panicked("w7", &payloads[0]), payloads[0]);
    assert_eq!(panicked("w8", &payloads[1]), payloads[1]);
    let stored = [
        &valued,
        &refused[0],
        &refused[1],
        &listed,
        &lined,
        &path,
        &payloads[0],
        &payloads[1],
    ];
    assert_eq!(keys(&plan.root), stored.map(String::as_str));
    for (key, counted, first) in [
        (&valued, 2, "w0"),
        (&listed, 2, "w4"),
        (&lined, 2, "w6"),
        (&refused[1], 1, "w3"),
    ] {
        assert_eq!(count(&plan.root, key), Some(counted), "{key}");
        assert_eq!(input(&plan.root, key), first, "{key}");
    }
    let stored = plan.root.join("failures").join(id(&valued));
    let kept = std::fs::read_to_string(stored.join("claim")).unwrap();
    assert_eq!(kept, format!("{}\n", indexed(17)));
}

#[test]
fn a_root_stored_under_the_earlier_keys_keeps_them_beside_the_new_ones() {
    session!(case, plan, worker, session);
    let earlier = [
        "faulted: complete violation fired=03 required=03",
        "worker: input without a claim",
        "the run panicked at crates/kestrike/src/net/fetch.rs:118:9: the len is 16 but the \
         index is 17",
        "the run panicked at crates/kestrike/src/net/fetch.rs:118:9",
        JUDGED_AT,
        "",
    ];
    let records: Vec<_> = earlier
        .iter()
        .map(|key| {
            let stored = recorded_at(&plan.root, key);
            (
                stored.clone(),
                std::fs::read(stored.join("record.json")).unwrap(),
            )
        })
        .collect();
    let mut counted = BTreeMap::new();
    repaired(session.root, &mut counted).unwrap();
    let stood: BTreeSet<&str> = earlier.into_iter().collect();
    assert_eq!(
        counted.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        stood
    );
    session.filing.lock().unwrap().record.keys = counted;
    let panic = "the run panicked at crates/kestrike/src/net/fetch.rs:118:9: the len is 16 \
                 but the index is 18\n";
    let violation = format!("{BYTES}\n");
    let later = [
        ("w0", &[("first-failure.input", "i")][..]),
        (
            "w1",
            &[("first-failure.input", "j"), ("first-failure.claim", panic)],
        ),
        (
            "w2",
            &[
                ("first-failure.input", "k"),
                ("first-failure.claim", violation.as_str()),
            ],
        ),
    ];
    let filed: Vec<_> = later
        .iter()
        .map(|(name, files)| filed(&session, &left(&session, name, files)).unwrap())
        .collect();
    let fresh = [
        digest_key("i"),
        "the run panicked at crates/kestrike/src/net/fetch.rs:118:9: the len is # but the index \
         is #"
            .to_owned(),
        BYTES.to_owned(),
    ];
    for (filed, key) in filed.iter().zip(&fresh) {
        assert_eq!((&filed.key, filed.rerun), (key, Some("not run")));
        assert_eq!(count(&plan.root, key), Some(1), "{key}");
    }
    for (key, (stored, record)) in earlier.iter().zip(&records) {
        assert_eq!(count(&plan.root, key), Some(1), "{key:?}");
        assert_eq!(&std::fs::read(stored.join("record.json")).unwrap(), record);
    }
    assert_eq!(findings(&plan.root).len(), earlier.len() + fresh.len());
}

#[test]
fn two_intakes_at_once_take_turns_at_the_corpus_discard() {
    use crate::step::Step;
    use std::sync::atomic::{AtomicBool, Ordering};
    const TURN: Duration = Duration::from_millis(250);
    session!(case, plan, worker, session);
    let corpus = plan.root.join("corpus");
    std::fs::write(corpus.join("first"), "the first input").unwrap();
    std::fs::write(corpus.join("second"), "the second input").unwrap();
    let one = [
        ("first-failure.input", "the first input"),
        ("first-failure.claim", "first\n"),
    ];
    let other = [
        ("first-failure.input", "the second input"),
        ("first-failure.claim", "second\n"),
    ];
    let (one, other) = (left(&session, "w0", &one), left(&session, "w1", &other));
    let (go, start) = std::sync::mpsc::channel();
    let (ended, overlapped) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (seen, early, hold, mut go) = (
        ended.clone(),
        overlapped.clone(),
        plan.root.join(ASIDE),
        Some(go),
    );
    let observe = move |step| {
        let held = std::fs::read_dir(&hold).is_ok_and(|slots| {
            slots
                .flatten()
                .any(|slot| slot.path().join("first").exists())
        });
        if step != Step::Read || !held {
            return;
        }
        let Some(go) = go.take() else {
            return;
        };
        go.send(()).unwrap();
        let released = Instant::now();
        while !seen.load(Ordering::SeqCst) && released.elapsed() < TURN {
            std::thread::sleep(Duration::from_millis(1));
        }
        early.store(seen.load(Ordering::SeqCst), Ordering::SeqCst);
    };
    let (first, second) = std::thread::scope(|scope| {
        let (session, other, ended) = (&session, &other, &ended);
        let second = scope.spawn(move || {
            start
                .recv()
                .expect("the first intake's copy reaches the hold");
            let filed = filed(session, other);
            ended.store(true, Ordering::SeqCst);
            filed
        });
        let first = crate::store::fixture::observed(observe, || filed(session, &one));
        (first, second.join().unwrap())
    });
    assert!(
        !overlapped.load(Ordering::SeqCst),
        "the second intake ended while the first's copy stood in {ASIDE}"
    );
    assert_eq!(first.unwrap().key, "first");
    assert_eq!(second.unwrap().key, "second");
    session.settled().unwrap();
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
    let counts = (count(&plan.root, "first"), count(&plan.root, "second"));
    assert_eq!(counts, (Some(1), Some(1)));
    assert_eq!(findings(&plan.root).len(), 2);
}

#[test]
fn a_settle_removes_the_slot_it_holds_and_leaves_another_directory_at_its_name() {
    session!(case, plan, worker, session);
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join(ASIDE));
    std::fs::write(corpus.join("copy"), "the input").unwrap();
    let files = [
        ("first-failure.input", "the input"),
        ("first-failure.claim", "a claim\n"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let slots = names(&held);
    assert_eq!(slots.len(), 1, "{slots:?}");
    let (slot, moved) = (held.join(&slots[0]), held.join("moved"));
    std::fs::rename(&slot, &moved).unwrap();
    std::fs::create_dir(&slot).unwrap();
    let settled = session.settled();
    assert!(slot.is_dir(), "{settled:?}");
    assert!(
        matches!(&settled, Err(Error::Held(reason)) if reason.contains("gives another entry")),
        "{settled:?}"
    );
    assert!(names(&moved).is_empty(), "{:?}", names(&moved));
    std::fs::remove_dir(&slot).unwrap();
    std::fs::rename(&moved, &slot).unwrap();
    session.settled().unwrap();
    assert!(names(&held).is_empty(), "{:?}", names(&held));
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
}

#[test]
fn a_start_returns_what_a_killed_discard_left_ahead_of_its_corpus_count() {
    use std::sync::atomic::Ordering;
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join(ASIDE));
    left_at(&corpus, &[("kept", "a corpus entry")]);
    left_at(
        &held.join("intake-0-0"),
        &[("left", "an entry a discard held")],
    );
    let filed = format!("filed-{}", Digest::of(b"the input"));
    for (slot, name, bytes) in [
        (format!("intake-0-1.{filed}"), "copy", "the input"),
        (format!("intake-0-2.{filed}"), "changed", "other bytes"),
        ("intake-0-3.new".to_owned(), "left", "a merge's output"),
        ("saved.new".to_owned(), "saved", "another party's file"),
        ("intake-00-4.new".to_owned(), "spelled", "no slot of a run"),
        ("intake-0-05.new".to_owned(), "padded", "no slot number"),
        (format!("saved.{filed}"), "foreign", "the input"),
        (format!("intake-0-6.{filed}0"), "long", "the input"),
    ] {
        left_at(&held.join(slot), &[(name, bytes)]);
    }
    let session = opened(&plan, &worker, PEN, &locked).unwrap();
    assert_eq!(
        names(&corpus),
        [
            "changed", "foreign", "kept", "left", "long", "padded", "saved", "spelled"
        ]
    );
    let left = std::fs::read(corpus.join("left")).unwrap();
    assert_eq!(left, b"an entry a discard held");
    assert!(names(&held).is_empty(), "{:?}", names(&held));
    assert_eq!(session.before.load(Ordering::Relaxed), 8);
    drop(session);
    std::os::unix::fs::symlink(corpus.join("kept"), held.join("link")).unwrap();
    let special = restored(&held_at(&plan.root));
    assert!(
        matches!(&special, Err(Error::Held(text)) if text.contains("corpus.intake/link is no")),
        "{special:?}"
    );
    assert!(held.join("link").is_symlink() && !corpus.join("link").exists());
}

#[test]
fn a_restore_holds_at_a_link_inside_a_slot_of_each_mark_with_the_link_in_place() {
    let filed = format!("intake-0-0.filed-{}", Digest::of(b"the input"));
    for slot in ["intake-0-0", "intake-0-0.new", &filed] {
        let case = Case::new();
        let (corpus, held) = (case.root.join("corpus"), case.root.join(ASIDE));
        left_at(&corpus, &[("kept", "a corpus entry")]);
        let link = left_at(&held.join(slot), &[]).join("link");
        std::os::unix::fs::symlink(corpus.join("kept"), &link).unwrap();
        let special = restored(&held_at(&case.root));
        let place = format!("{ASIDE}/{slot}/link: ");
        assert!(
            matches!(&special, Err(Error::Held(text)) if text.starts_with(&place)),
            "{slot}: {special:?}"
        );
        assert!(link.is_symlink(), "{slot}");
        assert_eq!(names(&corpus), ["kept"], "{slot}");
    }
}

#[test]
fn a_restore_removes_a_filed_copy_at_the_artifact_bound_and_returns_one_byte_more() {
    // `at` and `past` give the SHA-256 digests of 64 MiB and 64 MiB + 1
    // byte of zeros, respectively.
    let at = "3b6a07d0d404fab4e23b6d34bc6696a6a312dd92821332385e5af7c01c421351";
    let past = "91990977345985aaf03af1358f4f989d7eaf985b58529efb72f613c588f6599a";
    let case = Case::new();
    let (corpus, held) = (case.root.join("corpus"), case.root.join(ASIDE));
    std::fs::create_dir(&corpus).unwrap();
    for (slot, name, digest, length) in [(0, "at", at, 64 << 20), (1, "past", past, (64 << 20) + 1)]
    {
        let slot = left_at(&held.join(format!("intake-0-{slot}.filed-{digest}")), &[]);
        let sparse = std::fs::File::create(slot.join(name)).unwrap();
        sparse.set_len(length).unwrap();
    }
    restored(&held_at(&case.root)).unwrap();
    assert_eq!(names(&corpus), ["past"]);
    assert!(names(&held).is_empty(), "{:?}", names(&held));
}

#[test]
fn a_copy_replaced_or_removed_during_its_digest_s_read_is_returned_or_counts_as_removed() {
    use crate::step::Step;
    for replacement in [Some("THE INPUT"), None] {
        session!(case, plan, worker, session);
        let (corpus, held) = (plan.root.join("corpus"), plan.root.join(ASIDE));
        let replacing = |file: PathBuf| {
            let mut standing = true;
            move |step| {
                if step == Step::Read && std::mem::take(&mut standing) {
                    std::fs::remove_file(&file).unwrap();
                    if let Some(bytes) = replacement {
                        std::fs::write(&file, bytes).unwrap();
                    }
                }
            }
        };
        let slot = held.join(format!("intake-0-0.filed-{}", Digest::of(b"the input")));
        left_at(&slot, &[("left", "the input")]);
        let observe = replacing(slot.join("left"));
        crate::store::fixture::observed(observe, || restored(session.root)).unwrap();
        std::fs::write(corpus.join("copy"), "the input").unwrap();
        let files = [
            ("first-failure.claim", "a claim\n"),
            ("first-failure.input", "the input"),
        ];
        filed(&session, &left(&session, "w0", &files)).unwrap();
        let observe = replacing(held.join(names(&held).remove(0)).join("copy"));
        crate::store::fixture::observed(observe, || session.settled()).unwrap();
        let returned: &[&str] = replacement.map_or(&[], |_| &["copy", "left"]);
        assert_eq!(names(&corpus), returned, "{replacement:?}");
        for name in returned {
            let bytes = std::fs::read(corpus.join(name)).unwrap();
            assert_eq!(
                Some(bytes.as_slice()),
                replacement.map(str::as_bytes),
                "{name}"
            );
        }
        assert!(names(&held).is_empty(), "{:?}", names(&held));
    }
}

#[test]
fn a_filed_mark_whose_sync_fails_leaves_its_slot_to_the_run_s_settle() {
    use crate::step::{Outcome, Step};
    use crate::store::fixture::scripted;
    let discard = |case: &Case, discards: &mut Discards, fault: Option<usize>| {
        let (corpus, artifacts) = (case.root.join("corpus"), case.root.join("artifacts"));
        left_at(&corpus, &[("copy", "the input")]);
        std::fs::create_dir(&artifacts).unwrap();
        let (base, beside) = (held_at(&case.root), held_at(&case.root));
        let failure = Failure::new("campaign", &[], &beside, OsStr::new("artifacts")).unwrap();
        let mut hold = Hold::under(&base, 0, discards);
        let fault = fault.map(|at| (at, Outcome::Errno(libc::EIO)));
        let (ended, reached) = scripted(fault, || {
            discarded(&base, &failure, &[], Some(b"the input"), &mut hold)
        });
        (ended.expect("the discard returns"), reached)
    };
    let (whole, reached) = discard(&Case::new(), &mut Discards::default(), None);
    whole.unwrap();
    let mut syncs = (0..reached.len()).filter(|&at| reached[at] == Step::Sync);
    let (case, mut discards) = (Case::new(), Discards::default());
    let (held, _) = discard(&case, &mut discards, syncs.next_back());
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
    let slots = case.root.join(ASIDE);
    let slot = slots.join(names(&slots).remove(0));
    assert!(slot.to_string_lossy().contains(".filed-"), "{slot:?}");
    let (base, corpus) = (held_at(&case.root), held_at(&case.root.join("corpus")));
    Hold::under(&base, 0, &mut discards)
        .restored(&corpus)
        .unwrap();
    assert_eq!(
        names(&slot),
        ["copy"],
        "a later discard leaves the live slot"
    );
    let Discards { aside, taken } = &mut discards;
    assert_eq!(aside.len(), 1);
    aside[0].settled(|| fresh(0, taken)).unwrap();
    assert!(names(&slots).is_empty(), "{:?}", names(&slots));
    assert!(names(&case.root.join("corpus")).is_empty());
}

#[test]
fn a_discard_holds_at_the_bound_of_held_copies_with_the_next_copy_in_the_corpus() {
    session!(case, plan, worker, session);
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join(ASIDE));
    for copy in 0..=COPIES {
        std::fs::write(corpus.join(format!("copy-{copy:03}")), "the input").unwrap();
    }
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let bounded = filed(&session, &artifacts);
    assert_eq!(names(&corpus), [format!("copy-{COPIES:03}")], "{bounded:?}");
    assert!(
        matches!(&bounded, Err(Error::Held(reason)) if reason.contains("corpus copies")),
        "{bounded:?}"
    );
    assert_eq!(names(&held).len(), COPIES);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    assert_eq!(count(&plan.root, "a claim"), Some(1));
    session.settled().unwrap();
    assert!(names(&held).is_empty(), "{:?}", names(&held));
    assert_eq!(filed(&session, &artifacts).unwrap().rerun, None);
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
    assert!(names(&artifacts).is_empty());
}

#[test]
fn a_full_hold_passes_over_a_file_of_the_input_s_length_with_other_bytes() {
    session!(case, plan, worker, session);
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join(ASIDE));
    for copy in 0..COPIES {
        std::fs::write(corpus.join(format!("copy-{copy:03}")), "the input").unwrap();
    }
    std::fs::write(corpus.join("other"), "THE INPUT").unwrap();
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "w0", &files);
    let filed = filed(&session, &artifacts).map(|filed| filed.key);
    assert!(matches!(filed.as_deref(), Ok("a claim")), "{filed:?}");
    assert_eq!(names(&corpus), ["other"]);
    assert_eq!(std::fs::read(corpus.join("other")).unwrap(), b"THE INPUT");
    assert_eq!(names(&held).len(), COPIES);
    assert!(names(&artifacts).is_empty());
    assert_eq!(count(&plan.root, "a claim"), Some(1));
}

#[test]
fn a_drain_settles_each_held_copy_behind_its_filing() {
    session!(case, plan, worker, session);
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join(ASIDE));
    std::fs::write(corpus.join("x"), "a").unwrap();
    std::fs::write(corpus.join("y"), "bb").unwrap();
    left(&session, "merge", &[("crash-1", "a"), ("crash-2", "bb")]);
    let run = session.held_run().unwrap();
    let failure = Failure::new("campaign", &[], &run, OsStr::new("merge")).unwrap();
    let copies = |hold: &Path| {
        let slots = std::fs::read_dir(hold).into_iter().flatten();
        let mut copies: Vec<_> = slots
            .flat_map(|slot| names(&slot.unwrap().path()))
            .collect();
        copies.sort();
        copies
    };
    let (seen, states) = std::sync::mpsc::channel();
    let (hold, mut last) = (held.clone(), None);
    let observe = move |_| {
        let standing = copies(&hold);
        if last.as_ref() != Some(&standing) {
            last = Some(standing.clone());
            seen.send(standing).unwrap();
        }
    };
    let first = crate::store::fixture::observed(observe, || {
        session.drained(&session.origin(), &failure, None)
    });
    assert_eq!(first.unwrap().unwrap().key, "libfuzzer: crash");
    let (mut states, end): (Vec<_>, _) = (states.try_iter().collect(), copies(&held));
    if states.last() != Some(&end) {
        states.push(end);
    }
    let (none, one) = (Vec::new(), |copy: &str| vec![copy.to_owned()]);
    let each = [none.clone(), one("x"), none.clone(), one("y"), none];
    assert_eq!(states, each, "the copies held at each step of the drain");
    assert!(names(&held).is_empty(), "{:?}", names(&held));
    assert!(session.discarding.lock().unwrap().aside.is_empty());
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
    assert_eq!(count(&plan.root, "libfuzzer: crash"), Some(2));
}

#[test]
fn a_failures_directory_that_leaves_its_name_behind_the_rename_gives_no_line() {
    use crate::step::Step;
    for moved in ["failures", "failures without the key", "the key alone"] {
        session!(case, plan, worker, session);
        let files = [
            ("first-failure.claim", "a claim\n"),
            ("first-failure.input", "i"),
        ];
        let artifacts = left(&session, "w0", &files);
        let (failures, away) = (plan.root.join("failures"), plan.root.join("away"));
        let renamed = failures.join(id("a claim"));
        let from = match moved {
            "the key alone" => renamed.clone(),
            _ => failures.clone(),
        };
        let (to, mut swap) = (away.clone(), true);
        let observe = move |step| {
            if step == Step::Sync && renamed.exists() && std::mem::take(&mut swap) {
                std::fs::rename(&from, &to).unwrap();
                std::fs::create_dir(&from).unwrap();
                if moved == "failures without the key" {
                    std::fs::rename(to.join(id("a claim")), &renamed).unwrap();
                }
            }
        };
        let held = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
        let stored = match moved {
            "failures" => away.join(id("a claim")),
            "failures without the key" => failures.join(id("a claim")),
            _ => away.clone(),
        };
        assert!(
            stored.join("record.json").exists(),
            "premise: the directory moved behind the publication's rename"
        );
        assert!(away.is_dir(), "{moved}");
        assert!(findings(&plan.root).is_empty(), "{moved}: {held:?}");
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains("gives another entry")),
            "{moved}: {held:?}"
        );
        assert_eq!(count(&plan.root, "a claim"), None);
        assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    }
}

#[test]
fn a_failures_directory_put_at_the_name_behind_the_staged_name_s_check_keeps_its_own_entries() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let (failures, away) = (plan.root.join("failures"), plan.root.join("away"));
    let stage = id("a claim") + ".tmp";
    let (at, to, staged, other) = (
        failures.clone(),
        away.clone(),
        failures.join(&stage).join("record.json"),
        failures.join(&stage).join("another"),
    );
    let mut checks = 0;
    let observe = move |step| match checks {
        0 | 1 if step == Step::Check && staged.exists() => checks += 1,
        2 => {
            checks += 1;
            std::fs::rename(&at, &to).unwrap();
            std::fs::create_dir_all(other.parent().unwrap()).unwrap();
            std::fs::write(&other, "another directory's entry").unwrap();
        }
        _ => {}
    };
    let held = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert!(
        failures.join(&stage).join("another").exists(),
        "the directory put at the name keeps its own {stage}: {held:?}"
    );
    assert!(!failures.join(id("a claim")).exists(), "{held:?}");
    assert!(away.join(id("a claim")).join("record.json").exists());
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("gives another entry")),
        "{held:?}"
    );
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

#[test]
fn a_key_whose_publication_failed_at_its_sync_takes_its_next_failure_as_a_repeat() {
    use crate::step::Outcome;
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let sync = publication_s_rename(&files) + 2;
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &files);
    let failed = [(sync, Outcome::Errno(libc::EIO))];
    let (held, _) = crate::store::fixture::scripted(failed, || filed(&session, &artifacts));
    let held = held.expect("the filing returns");
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
    assert_eq!(count(&plan.root, "a claim"), None);
    let behind = left(&session, "w1", &files);
    let repeat = filed(&session, &behind).unwrap();
    assert_eq!((repeat.key.as_str(), repeat.rerun), ("a claim", None));
    assert_eq!(count(&plan.root, "a claim"), Some(2));
    assert!(names(&behind).is_empty());
}

#[test]
fn a_failure_that_another_intake_stores_ahead_of_its_admission_is_a_repeat() {
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    for at in 0.. {
        session!(case, plan, worker, session);
        let first = left(&session, "w0", &files);
        let second = left(&session, "w1", &files);
        let (step, steps) = std::sync::mpsc::channel();
        let (ack, acks) = std::sync::mpsc::channel();
        let observe = move |_| {
            step.send(()).unwrap();
            acks.recv().unwrap()
        };
        let (repeat, stored) = std::thread::scope(|scope| {
            let session = &session;
            let other = scope.spawn(move || {
                let mut stored = false;
                for reached in 0.. {
                    if steps.recv().is_err() {
                        break;
                    }
                    if reached == at && session.filing.try_lock().is_ok() {
                        filed(session, &first).unwrap();
                        stored = true;
                    }
                    ack.send(()).unwrap();
                }
                stored
            });
            let repeat = crate::store::fixture::observed(observe, || filed(session, &second));
            (repeat, other.join().unwrap())
        });
        if !stored {
            assert!(at > 0, "premise: a step stands ahead of the admission");
            break;
        }
        let repeat = repeat.unwrap_or_else(|held| panic!("stored at step {at}: {held:?}"));
        assert_eq!((repeat.key.as_str(), repeat.rerun), ("a claim", None));
        assert_eq!(count(&plan.root, "a claim"), Some(2), "{at}");
        assert_eq!(findings(&plan.root).len(), 1, "{at}");
        assert!(names(&second).is_empty(), "{at}");
    }
}

#[test]
fn a_directory_at_a_key_s_name_waits_for_the_intake_that_stages_the_key() {
    session!(case, plan, worker, session);
    let base = session.base();
    recorded_at(&plan.root, "a claim");
    let mut filing = session.filing.lock().unwrap();
    let staged = (plan.root.clone(), "a claim".to_owned());
    filing.storing.insert(staged.clone());
    let admitted = admitted_read(&mut filing, &base, true, "a claim", &mut None);
    assert!(matches!(admitted, Ok(Admitted::Staged)), "{admitted:?}");
    filing.storing.remove(&staged);
    let admitted = admitted_read(&mut filing, &base, true, "a claim", &mut None);
    assert!(
        matches!(&admitted, Ok(Admitted::Known(key, _)) if key == "a claim"),
        "{admitted:?}"
    );
}

#[test]
fn a_full_table_reserves_no_key_whose_directory_left_behind_the_admission_s_look() {
    session!(case, plan, worker, session);
    let full = (0..KEYS).map(|key| (format!("key {key}"), 1));
    session.filing.lock().unwrap().record.keys.extend(full);
    let stored = recorded_at(&plan.root, "a claim");
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let (step, steps) = std::sync::mpsc::channel();
    let (ack, acks) = std::sync::mpsc::channel();
    let mut paused = true;
    let observe = move |_| {
        if paused {
            step.send(()).unwrap();
            paused = acks.recv().unwrap();
        }
    };
    let filed = std::thread::scope(|scope| {
        let (session, artifacts, stored) = (&session, &artifacts, &stored);
        scope.spawn(move || {
            let mut locked = 0;
            while locked < 3 && steps.recv().is_ok() {
                locked += usize::from(session.filing.try_lock().is_err());
                if locked == 3 {
                    std::fs::remove_dir_all(stored).unwrap();
                }
                ack.send(locked < 3).unwrap();
            }
        });
        crate::store::fixture::observed(observe, || filed(session, artifacts))
    });
    let filed = filed.unwrap();
    assert_eq!((filed.key.as_str(), filed.rerun), (OTHER, Some("not run")));
    assert_eq!(count(&plan.root, "a claim"), None);
}

#[test]
fn a_finding_moved_away_is_stored_again_with_its_count_kept_and_no_second_line() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let stored = plan.root.join("failures").join(id("a claim"));
    for (number, counted) in [(0, 1), (1, 2), (2, 3)] {
        if number == 2 {
            let full = (1..KEYS).map(|key| (format!("key {key}"), 1));
            session.filing.lock().unwrap().record.keys.extend(full);
        }
        let again = filed(&session, &left(&session, &format!("w{number}"), &files)).unwrap();
        assert_eq!(
            (again.key.as_str(), again.rerun),
            ("a claim", Some("not run"))
        );
        assert_eq!(count(&plan.root, "a claim"), Some(counted), "w{number}");
        assert_eq!(findings(&plan.root).len(), 1, "w{number}");
        assert!(stored.join("input").is_file(), "w{number}");
        std::fs::rename(&stored, case.root.join(format!("triaged-{number}"))).unwrap();
    }
    assert_eq!(session.stop.get(), None);
    std::fs::rename(case.root.join("triaged-2"), &stored).unwrap();
    let mut record = json(&stored.join("record.json"));
    record["run"] = json!(7);
    std::fs::write(stored.join("record.json"), record.to_string()).unwrap();
    let mut keys = read(&plan.root).unwrap().unwrap().keys;
    let repair = || repaired(session.root, &mut keys);
    let (repair, reached) = crate::store::fixture::traced(|_| {}, repair);
    repair.unwrap();
    let syncs = reached
        .iter()
        .filter(|step| **step == crate::step::Step::Sync);
    assert_eq!(syncs.count(), 3, "the list, its directory and failures/");
    assert_eq!(findings(&plan.root).len(), 1);
    assert_eq!(keys["a claim"], 3);
    let (name, list) = (id("a claim"), plan.root.join("findings.jsonl"));
    let lines = || -> Vec<Value> {
        let bytes = std::fs::read(&list).unwrap();
        let lines = bytes.split(|byte| *byte == b'\n').skip(1);
        let lines = lines.filter(|line| !line.is_empty());
        lines
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect()
    };
    let named = |key: &str, revision: &str| {
        let row = json!({
            "id": name, "key": key, "build": "b".repeat(64), "revision": revision, "run": 0,
            "directory": format!("failures/{name}"), "rerun": "not run",
        });
        format!("{row}\n").into_bytes()
    };
    let mut mangled = named("a claim", "R");
    let at = mangled.iter().position(|byte| *byte == b'R').unwrap();
    mangled[at] = 0xff;
    let bare = format!("{}\n", json!({"id": name})).into_bytes();
    let long = named("a claim", &"r".repeat(65));
    let twice = String::from_utf8(named("a claim", "r")).unwrap();
    let twice = twice.replacen('{', r#"{"run":0,"#, 1).into_bytes();
    let outside = |member: &str, value: Value| {
        let mut row: Value = serde_json::from_slice(&named("a claim", "r")).unwrap();
        row[member] = value;
        format!("{row}\n").into_bytes()
    };
    let mut unrevised: Value = serde_json::from_slice(&named("a claim", "r")).unwrap();
    unrevised
        .as_object_mut()
        .unwrap()
        .remove("revision")
        .unwrap();
    let unrevised = format!("{unrevised}\n").into_bytes();
    for row in [
        bare.clone(),
        named("another claim", "r"),
        mangled,
        long,
        twice,
        outside("build", json!("b")),
        outside("rerun", json!("passed")),
        outside("directory", json!("failures")),
        outside("run", json!("0")),
        unrevised,
    ] {
        std::fs::write(&list, &row).unwrap();
        repaired(session.root, &mut keys).unwrap();
        let appended = lines();
        assert_eq!(appended.len(), 1, "{}", String::from_utf8_lossy(&row));
        assert_eq!(
            (&appended[0]["key"], &appended[0]["run"]),
            (&json!("a claim"), &json!(7))
        );
    }
    std::fs::write(&list, named("a claim", "r")).unwrap();
    repaired(session.root, &mut keys).unwrap();
    assert!(
        lines().is_empty(),
        "an earlier whole row of the key is its line"
    );
    std::fs::rename(&stored, case.root.join("triaged-3")).unwrap();
    std::fs::write(&list, &bare).unwrap();
    filed(&session, &left(&session, "w3", &files)).unwrap();
    let published = lines();
    assert_eq!(published.len(), 1);
    assert_eq!(published[0]["key"], "a claim");
}

#[test]
fn a_repair_refuses_directories_and_counts_past_the_key_bound_ahead_of_its_first_line() {
    session!(case, plan, worker, session);
    let counted = (0..KEYS - 1).map(|key| (format!("key {key}"), 1));
    let mut keys: BTreeMap<String, u64> = counted.collect();
    let mut over = keys.clone();
    over.extend([("a claim".to_owned(), 1), ("b claim".to_owned(), 1)]);
    let absent = repaired(session.root, &mut over);
    assert!(
        matches!(&absent, Err(Error::Held(reason)) if reason.contains("more than the 256 keys")),
        "with no failures/: {absent:?}"
    );
    std::fs::create_dir(plan.root.join("failures")).unwrap();
    let empty = repaired(session.root, &mut over);
    assert!(
        matches!(&empty, Err(Error::Held(reason)) if reason.contains("more than the 256 keys")),
        "with an empty failures/: {empty:?}"
    );
    let mut full = keys.clone();
    full.extend([("a claim".to_owned(), 1), (OTHER.to_owned(), 1)]);
    repaired(session.root, &mut full).unwrap();
    for stored in ["key 0", "a claim", "b claim"] {
        recorded_at(&plan.root, stored);
    }
    let held = repaired(session.root, &mut keys);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("more than the 256 keys")),
        "{held:?}"
    );
    for further in 0..40 {
        recorded_at(&plan.root, &format!("further {further}"));
    }
    let repair = || repaired(session.root, &mut keys);
    let (held, reached) = crate::store::fixture::traced(|_| {}, repair);
    assert!(held.is_err(), "{held:?}");
    let records = reached
        .iter()
        .filter(|step| **step == crate::step::Step::Read);
    assert!(
        records.count() < 20,
        "the repair reads no record behind the first key past the bound"
    );
    for further in 0..40 {
        std::fs::remove_dir_all(
            plan.root
                .join("failures")
                .join(id(&format!("further {further}"))),
        )
        .unwrap();
    }
    assert!(!plan.root.join("findings.jsonl").exists());
    assert_eq!(keys.len(), KEYS - 1);
    std::fs::remove_dir_all(plan.root.join("failures").join(id("b claim"))).unwrap();
    repaired(session.root, &mut keys).unwrap();
    assert_eq!((findings(&plan.root).len(), keys.len()), (2, KEYS));
}

#[test]
fn an_append_past_the_list_s_bound_and_a_listing_past_the_scan_s_are_held() {
    use crate::store::fixture::bounded;
    session!(case, plan, worker, session);
    for empty in ["w0", "w1"] {
        left(&session, empty, &[]);
    }
    let (killed, _) = bounded(2, || session.leftover(None));
    let list = plan.root.join("findings.jsonl");
    let mut full = vec![b'x'; LIST_BOUND as usize - 8];
    full.push(b'\n');
    std::fs::write(&list, &full).unwrap();
    recorded_at(&plan.root, "a claim");
    let repair = repaired(session.root, &mut BTreeMap::new());
    let first = filed(&session, &left(&session, "w0", &[("crash-1", "b")]));
    for held in [repair.map(drop), first.map(drop)] {
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains("would pass")),
            "{held:?}"
        );
    }
    assert_eq!(std::fs::metadata(&list).unwrap().len(), full.len() as u64);
    std::fs::remove_file(&list).unwrap();
    let mut keys = session.filing.lock().unwrap().record.keys.clone();
    assert_eq!(keys.get("libfuzzer: crash"), Some(&1), "{keys:?}");
    repaired(session.root, &mut keys).unwrap();
    let lines = findings(&plan.root);
    let mut listed: Vec<&str> = lines
        .iter()
        .filter_map(|line| line["key"].as_str())
        .collect();
    listed.sort_unstable();
    assert_eq!(listed, ["a claim", "libfuzzer: crash"]);
    assert_eq!(keys.len(), 2, "{keys:?}");
    let slot = plan.root.join(ASIDE).join("intake-0-0");
    left_at(&slot, &[("one", "1"), ("two", "2")]);
    let many = left(&session, "w1", &[("crash-1", "a"), ("crash-2", "b")]);
    let (restore, _) = bounded(2, || restored(session.root));
    let (listing, _) = bounded(1, || filed(&session, &many).map(drop));
    let (repair, _) = bounded(1, || repaired(session.root, &mut BTreeMap::new()));
    for held in [restore, listing, repair, killed] {
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains("scan bound")),
            "{held:?}"
        );
    }
    assert_eq!(names(&slot), ["one", "two"]);
    assert_eq!(names(&many), ["crash-1", "crash-2"]);
    bounded(3, || restored(session.root)).0.unwrap();
    assert!(!slot.exists());
}

#[test]
fn a_start_that_ends_at_a_standing_run_directory_stores_that_run_as_refused() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    drop(started(&plan, &worker, PEN, &locked).unwrap());
    let claim = [("first-failure.claim", "a claim\n")];
    let standing = left_at(&plan.root.join("runs/1/w0"), &claim);
    let refused = opened(&plan, &worker, PEN, &locked).unwrap();
    let (held, reached) = crate::store::fixture::traced(|_| {}, || refused.advance(None));
    assert!(
        matches!(&held, Err(Error::Held(text)) if text.contains("stands at runs/1")),
        "{held:?}"
    );
    let stores = reached
        .iter()
        .filter(|step| **step == crate::step::Step::Rename);
    assert_eq!(
        stores.count(),
        1,
        "one write takes the number and refuses the run"
    );
    drop(refused);
    let last = read(&plan.root).unwrap().unwrap().last.unwrap();
    assert_eq!((last.run, last.refused), (1, vec!["1".to_owned()]));
    let next = started(&plan, &worker, PEN, &locked).unwrap();
    assert_eq!(next.number, 2);
    assert_eq!(names(&standing), ["first-failure.claim"]);
    assert!(findings(&plan.root).is_empty());
    drop(next);
    std::fs::write(plan.root.join("runs/3"), "a file at the next run's name").unwrap();
    let unread = started(&plan, &worker, PEN, &locked).map(|session| session.number);
    assert!(
        matches!(&unread, Err(Error::Held(text)) if text.contains("the directory 3")),
        "{unread:?}"
    );
    let last = read(&plan.root).unwrap().unwrap().last.unwrap();
    assert_eq!((last.run, last.refused), (3, vec!["3".to_owned()]));
    let (appearing, mut absent) = (plan.root.join("runs/4/w0"), true);
    let observe = move |step| {
        if step == crate::step::Step::Rename && std::mem::take(&mut absent) {
            left_at(&appearing, &claim);
        }
    };
    let behind = opened(&plan, &worker, PEN, &locked).unwrap();
    let held = crate::store::fixture::observed(observe, || behind.advance(None));
    assert!(matches!(&held, Err(Error::Held(_))), "{held:?}");
    drop(behind);
    let last = read(&plan.root).unwrap().unwrap().last.unwrap();
    assert_eq!((last.run, last.refused), (4, vec!["4".to_owned()]));
    assert_eq!(started(&plan, &worker, PEN, &locked).unwrap().number, 5);
    assert_eq!(names(&plan.root.join("runs/4/w0")), ["first-failure.claim"]);
    assert!(findings(&plan.root).is_empty());
}

#[test]
fn a_root_that_counts_the_overflow_key_is_held_with_its_overflow_directory_moved_away() {
    session!(case, plan, worker, session, locked);
    let mut record = read(&plan.root).unwrap().unwrap();
    record.keys.insert(OTHER.to_owned(), 1);
    store(locked.dir(), &record).unwrap();
    drop(session);
    let held = started(&plan, &worker, PEN, &locked).map(|session| session.number);
    assert!(
        matches!(&held, Err(Error::Held(text)) if text.contains("past its 256 keys")),
        "{held:?}"
    );
    assert_eq!(read(&plan.root).unwrap().unwrap(), record);
    assert!(!plan.root.join("failures").exists());
    record.keys.clear();
    store(locked.dir(), &record).unwrap();
    recorded_at(&plan.root, OTHER);
    let uncounted = started(&plan, &worker, PEN, &locked).map(|session| session.number);
    assert!(
        matches!(&uncounted, Err(Error::Held(text)) if text.contains("past its 256 keys")),
        "{uncounted:?}"
    );
    assert_eq!(count(&plan.root, OTHER), Some(1));
}

#[test]
fn a_filed_mark_is_given_only_to_the_slot_the_discard_made_at_its_name() {
    use crate::step::Step;
    for behind in [false, true] {
        let case = Case::new();
        let (corpus, artifacts) = (case.root.join("corpus"), case.root.join("artifacts"));
        left_at(&corpus, &[("copy", "the input")]);
        std::fs::create_dir(&artifacts).unwrap();
        let (slots, aside) = (case.root.join(ASIDE), case.root.join("aside"));
        let (from, mut renames, mut moved) = (slots.clone(), 0, false);
        let observe = move |step| {
            renames += usize::from(step == Step::Rename);
            let look = !behind && renames == 1 && step == Step::Check;
            let rename = behind && renames == 2 && step == Step::Rename;
            if (look || rename) && !std::mem::replace(&mut moved, true) {
                let slot = from.join(names(&from).remove(0));
                std::fs::rename(&slot, &aside).unwrap();
                std::fs::create_dir(&slot).unwrap();
            }
        };
        let mut discards = Discards::default();
        let (base, beside) = (held_at(&case.root), held_at(&case.root));
        let failure = Failure::new("campaign", &[], &beside, OsStr::new("artifacts")).unwrap();
        let mut hold = Hold::under(&base, 0, &mut discards);
        let discard = || discarded(&base, &failure, &[], Some(b"the input"), &mut hold);
        let held = crate::store::fixture::observed(observe, discard);
        assert!(
            matches!(&held, Err(Error::Held(text)) if text.contains("gives another entry")),
            "{behind}: {held:?}"
        );
        assert_eq!(discards.aside.len(), 1, "{behind}");
        if !behind {
            assert_eq!(names(&slots), ["intake-0-0"]);
        }
    }
}

#[test]
fn a_control_s_finding_replaced_behind_its_record_s_read_is_held_and_not_caught() {
    use crate::step::Step;
    for whole in [false, true] {
        session!(case, plan, worker, session);
        let control = control(&plan.root);
        let key = claimed(&session, PLANTED).key;
        judged_as(&plan.root, "reproduced");
        let filed = Filed {
            key,
            rerun: Some("reproduced"),
            cut: false,
            kept: false,
        };
        let judge = || caught(&control, &filed);
        let (judged, reached) = crate::store::fixture::traced(|_| {}, judge);
        assert!(judged.unwrap());
        let read = reached.iter().rposition(|step| *step == Step::Read);
        let (failures, aside) = (plan.root.join("control/failures"), case.root.join("aside"));
        let (stored, mut at) = (failures.join(id(PLANTED)), 0);
        let observe = move |_| {
            if Some(at) == read && whole {
                std::fs::rename(&failures, &aside).unwrap();
                std::fs::create_dir(&failures).unwrap();
                std::fs::rename(aside.join(id(PLANTED)), &stored).unwrap();
            } else if Some(at) == read {
                std::fs::rename(&stored, &aside).unwrap();
                std::fs::create_dir(&stored).unwrap();
                for file in ["record.json", "input"] {
                    std::fs::copy(aside.join(file), stored.join(file)).unwrap();
                }
            }
            at += 1;
        };
        let held = crate::store::fixture::observed(observe, || caught(&control, &filed));
        let reason = if whole {
            "failures gives another entry"
        } else {
            "changed behind the read"
        };
        assert!(
            matches!(&held, Err(Error::Held(text)) if text.contains(reason)),
            "{whole}: {held:?}"
        );
    }
}

#[test]
fn a_slot_this_run_holds_under_another_name_holds_the_next_discard() {
    session!(case, plan, worker, session);
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join(ASIDE));
    std::fs::write(corpus.join("copy"), "the input").unwrap();
    let first = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    filed(&session, &left(&session, "w0", &first)).unwrap();
    let slot = names(&held).remove(0);
    std::fs::rename(held.join(slot), held.join("moved")).unwrap();
    let next = left(&session, "w1", &[("first-failure.claim", "b claim\n")]);
    let refused = filed(&session, &next);
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("this run holds as")),
        "{refused:?}"
    );
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
    assert_eq!(names(&held.join("moved")), ["copy"]);
}

#[test]
fn a_filing_holds_where_its_run_or_its_artifact_directory_left_its_name_ahead_of_any_store() {
    session!(case, plan, worker, session);
    recorded_at(&plan.root, "a claim");
    let number = session.number.to_string();
    let run = session.held_run().unwrap();
    let first = left(&session, "w0", &[("first-failure.claim", "b claim\n")]);
    let source = Failure::new("campaign", &[], &run, OsStr::new("w0")).unwrap();
    std::fs::rename(&first, first.with_extension("aside")).unwrap();
    std::fs::create_dir(&first).unwrap();
    let held = session.intake(&session.base(), &session.origin(), &source, None);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("w0 left its name")),
        "{held:?}"
    );
    assert!(findings(&plan.root).is_empty());
    assert_eq!(names(&plan.root.join("failures")), [id("a claim")]);
    left(&session, "w1", &[("first-failure.claim", "a claim\n")]);
    let repeat = Failure::new("campaign", &[], &run, OsStr::new("w1")).unwrap();
    let repeat = repeat.under(session.root, &["runs", &number]);
    let aside = case.root.join("aside");
    std::fs::rename(&session.directory, &aside).unwrap();
    std::fs::create_dir(&session.directory).unwrap();
    let held = session.intake(&session.base(), &session.origin(), &repeat, None);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("runs/")),
        "{held:?}"
    );
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&aside.join("w1")), ["first-failure.claim"]);
}

#[test]
fn a_corpus_entry_replaced_during_its_comparison_at_the_bound_of_copies_is_held() {
    use crate::step::Step;
    for (bytes, change, reason) in [
        (
            "THE INPUT",
            Some(Some("a longer entry")),
            Some("changed during its comparison"),
        ),
        ("THE INPUT", Some(None), None),
        ("the input", Some(None), None),
        ("the input", None, Some("corpus copies")),
    ] {
        let case = Case::new();
        let corpus = case.root.join("corpus");
        left_at(&corpus, &[("entry", bytes)]);
        let (base, corpus_held) = (held_at(&case.root), Arc::new(held_at(&corpus)));
        let copy = || Aside {
            corpus: Arc::clone(&corpus_held),
            name: "copy".into(),
            kept: Arc::clone(&corpus_held),
            entry: "slot".into(),
            slot: held_at(&corpus),
            length: 9,
            digest: Digest::of(b"the input"),
        };
        let mut discards = Discards {
            aside: (0..COPIES).map(|_| copy()).collect(),
            taken: 0,
        };
        let mut hold = Hold::under(&base, 0, &mut discards);
        let (entry, mut standing) = (corpus.join("entry"), true);
        let observe = move |step| {
            let Some(replacement) = change.filter(|_| step == Step::Read) else {
                return;
            };
            if std::mem::take(&mut standing) {
                std::fs::remove_file(&entry).unwrap();
                if let Some(replacement) = replacement {
                    std::fs::write(&entry, replacement).unwrap();
                }
            }
        };
        let compared = crate::store::fixture::observed(observe, || {
            let name = OsStr::new("entry");
            taken(&corpus_held, name, b"the input", false, &mut hold)
        });
        let held = match (&compared, reason) {
            (Err(Error::Held(text)), Some(reason)) => text.contains(reason),
            (Ok(()), None) => true,
            _ => false,
        };
        assert!(held, "{bytes} {change:?}: {compared:?}");
        assert_eq!(corpus.join("entry").exists(), change != Some(None));
    }
}

#[test]
fn a_slot_renamed_back_behind_its_open_is_still_a_slot_this_run_holds() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let (corpus, held) = (plan.root.join("corpus"), plan.root.join(ASIDE));
    std::fs::write(corpus.join("copy"), "the input").unwrap();
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let (recorded, moved) = (held.join(names(&held).remove(0)), held.join("moved"));
    std::fs::rename(&recorded, &moved).unwrap();
    let (from, to) = (moved.clone(), recorded.clone());
    let observe = move |step| {
        if matches!(step, Step::Stat | Step::Check) && from.exists() {
            std::fs::rename(&from, &to).unwrap();
        }
    };
    let mut discards = session.discarding.lock().unwrap();
    let mut hold = Hold::under(session.root, session.number, &mut discards);
    let corpus_held = held_at(&corpus);
    let refused = crate::store::fixture::observed(observe, || hold.restored(&corpus_held));
    assert!(
        matches!(&refused, Err(Error::Held(reason)) if reason.contains("this run holds as")),
        "{refused:?}"
    );
    assert!(names(&corpus).is_empty(), "{:?}", names(&corpus));
    assert_eq!(names(&recorded), ["copy"]);
}

#[test]
fn an_uncounted_repeat_syncs_the_failures_directory_that_holds_the_directory_it_read() {
    use crate::step::Step;
    for (at, change, reason) in [
        (
            Step::Check,
            "moved",
            "changed behind the read of the repeat",
        ),
        (Step::Sync, "moved", "the directory the repeat read"),
        (Step::Sync, "returned", "the directory the repeat read"),
        (
            Step::Sync,
            "record",
            "changed behind the read of the repeat",
        ),
    ] {
        session!(case, plan, worker, session);
        let stored = recorded_at(&plan.root, "a claim");
        let files = [("first-failure.claim", "a claim\n")];
        let artifacts = left(&session, "w0", &files);
        let (failures, away, mut swap) = (plan.root.join("failures"), case.root.join("away"), true);
        let observe = move |step| {
            if step != at || !std::mem::take(&mut swap) {
                return;
            }
            if change == "record" {
                std::fs::rename(stored.join("record.json"), &away).unwrap();
                std::fs::copy(&away, stored.join("record.json")).unwrap();
                return;
            }
            std::fs::rename(&failures, &away).unwrap();
            std::fs::create_dir(&failures).unwrap();
            if change == "returned" {
                let name = id("a claim");
                std::fs::rename(away.join(&name), failures.join(&name)).unwrap();
            }
        };
        let file = || filed(&session, &artifacts);
        let (held, reached) = crate::store::fixture::traced(observe, file);
        assert!(
            matches!(&held, Err(Error::Held(text)) if text.contains(reason)),
            "{at:?} {change}: {held:?}"
        );
        assert_eq!(reached.contains(&Step::Sync), at == Step::Sync, "{change}");
        assert_eq!(count(&plan.root, "a claim"), None);
        assert_eq!(names(&artifacts), ["first-failure.claim"]);
    }
}

#[test]
fn a_repair_syncs_the_list_ahead_of_the_count_that_rests_on_its_line() {
    use crate::step::{Outcome, Script, Step};
    session!(case, plan, worker, session);
    recorded_at(&plan.root, "a claim");
    let line = line(&id("a claim"), &whole("a claim"));
    let list = plan.root.join("findings.jsonl");
    for (late, failing) in [false, true]
        .into_iter()
        .flat_map(|late| [(late, Some(0)), (late, Some(1)), (late, None)])
    {
        let _ = std::fs::remove_file(&list);
        let (at, text) = (list.clone(), line.clone());
        let mut absent = true;
        let mut appear = move || {
            if std::mem::take(&mut absent) {
                std::fs::write(&at, &text).unwrap();
            }
        };
        if !late {
            appear();
        }
        let failing = failing.map(|sync| sync + usize::from(late));
        crate::step::install(Some(Script {
            nth: failing.map(|sync| (Step::Sync, sync, Outcome::Errno(libc::EIO))),
            observe: Some(Box::new(move |step| {
                if step == Step::Sync {
                    appear();
                }
            })),
            ..Default::default()
        }));
        let mut keys = BTreeMap::new();
        let repair = repaired(session.root, &mut keys);
        let reached = crate::step::install(None).unwrap().reached;
        match failing {
            None => repair.unwrap(),
            Some(_) => assert!(
                matches!(&repair, Err(Error::Held(_))),
                "{late} {failing:?}: {repair:?}"
            ),
        }
        let counted = failing.map_or(vec![("a claim".to_owned(), 1)], |_| Vec::new());
        assert_eq!(keys, BTreeMap::from_iter(counted), "{late} {failing:?}");
        assert!(!reached.contains(&Step::Write), "{late}: {reached:?}");
        let syncs = reached.iter().filter(|step| **step == Step::Sync).count();
        let clean = "the list, its directory and failures/";
        assert_eq!(syncs, failing.map_or(3, |sync| sync + 1), "{late}: {clean}");
    }
}

#[test]
fn a_finding_stored_again_syncs_the_list_ahead_of_the_count_that_rests_on_its_line() {
    use crate::step::{Outcome, Script, Step};
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let mut ahead = 0;
    for behind in [None, Some(3), Some(2)] {
        session!(case, plan, worker, session);
        filed(&session, &left(&session, "w0", &files)).unwrap();
        let stored = plan.root.join("failures").join(id("a claim"));
        std::fs::rename(&stored, case.root.join("triaged")).unwrap();
        let artifacts = left(&session, "w1", &files);
        crate::step::install(Some(Script {
            nth: behind.map(|behind| (Step::Sync, ahead - behind, Outcome::Errno(libc::EIO))),
            ..Default::default()
        }));
        let again = filed(&session, &artifacts);
        let reached = crate::step::install(None).unwrap().reached;
        if behind.is_none() {
            again.unwrap();
            let store = reached.iter().rposition(|step| *step == Step::Rename);
            let reached = &reached[..store.unwrap()];
            let published = reached.iter().rposition(|step| *step == Step::Rename);
            let syncs = |steps: &[Step]| steps.iter().filter(|step| **step == Step::Sync).count();
            let between = syncs(&reached[published.unwrap()..]);
            assert_eq!(
                between, 4,
                "failures/, the list, its directory and the staged count"
            );
            ahead = syncs(reached);
            assert_eq!(count(&plan.root, "a claim"), Some(2));
            continue;
        }
        assert!(
            matches!(&again, Err(Error::Held(_))),
            "{behind:?}: {again:?}"
        );
        assert_eq!(count(&plan.root, "a claim"), Some(1), "{behind:?}");
        assert_eq!(names(&artifacts), files.map(|(file, _)| file), "{behind:?}");
    }
}

#[test]
fn a_kept_repeat_whose_own_input_changed_behind_its_sync_is_held_with_its_corpus_copies() {
    use crate::step::Step;
    let files = [&SET_A[..], &[("crash-1", "the input")]].concat();
    for (name, replacement) in [
        ("first-failure.input", None),
        ("first-failure.input", Some("another input")),
        ("first-failure.claim", None),
        ("first-failure.bundle", None),
        ("crash-1", None),
    ] {
        session!(case, plan, worker, session);
        filed(&session, &left(&session, "w0", &files)).unwrap();
        let stored = plan.root.join("failures").join(id("a claim"));
        std::fs::write(stored.join("input"), "another input").unwrap();
        let first = left(&session, "w1", &files);
        let (kept, reached) = crate::store::fixture::traced(|_| {}, || filed(&session, &first));
        assert!(kept.unwrap().kept);
        let reads = [Step::Open, Step::Stat, Step::Read, Step::Check, Step::List];
        let synced = reached.iter().position(|step| !reads.contains(step));
        let synced = synced.unwrap();
        let sync = format!("{:?}", reached[synced]);
        assert!(sync.starts_with("Sync"), "premise: {sync}");
        let corpus = plan.root.join("corpus");
        std::fs::write(corpus.join("copy"), "the input").unwrap();
        let artifacts = left(&session, "w2", &files);
        let (file, mut at) = (artifacts.join(name), 0);
        let observe = move |_| {
            if at == synced {
                std::fs::remove_file(&file).unwrap();
                if let Some(bytes) = replacement {
                    std::fs::write(&file, bytes).unwrap();
                }
            }
            at += 1;
        };
        let filing = || filed(&session, &artifacts);
        let (held, again) = crate::store::fixture::traced(observe, filing);
        assert_eq!(again[..=synced], reached[..=synced], "premise: {name}");
        assert!(
            matches!(&held, Err(Error::Held(text)) if text.contains(name)),
            "{name} {replacement:?}: {held:?}"
        );
        assert_eq!(names(&corpus), ["copy"], "{name}");
        assert_eq!(count(&plan.root, "a claim"), Some(1), "{name}");
    }
}

#[test]
fn a_list_that_leaves_its_name_at_its_sync_carries_no_count() {
    use crate::step::Step;
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    for (repair, at) in [(true, 1), (true, 2), (false, 2), (false, 3)] {
        session!(case, plan, worker, session);
        filed(&session, &left(&session, "w0", &files)).unwrap();
        let stored = plan.root.join("failures").join(id("a claim"));
        if !repair {
            std::fs::rename(&stored, case.root.join("triaged")).unwrap();
        }
        let artifacts = left(&session, "w1", &files);
        let list = plan.root.join("findings.jsonl");
        let (from, aside, mut syncs) = (list.clone(), case.root.join("aside"), 0);
        let observe = move |step| {
            syncs += usize::from(step == Step::Sync && stored.exists());
            if step == Step::Sync && syncs == at && !aside.exists() {
                std::fs::rename(&from, &aside).unwrap();
                std::fs::write(&from, b"").unwrap();
            }
        };
        let mut keys = BTreeMap::new();
        let held = crate::store::fixture::observed(observe, || match repair {
            true => repaired(session.root, &mut keys),
            false => filed(&session, &artifacts).map(drop),
        });
        assert_eq!(std::fs::read(&list).unwrap(), b"", "premise: {repair}");
        assert!(
            matches!(&held, Err(Error::Held(text)) if text.contains("gives another entry")),
            "{repair}: {held:?}"
        );
        assert!(keys.is_empty(), "{keys:?}");
        assert_eq!(count(&plan.root, "a claim"), Some(1), "{repair}");
        assert_eq!(names(&artifacts), files.map(|(file, _)| file), "{repair}");
    }
}

#[test]
fn a_failed_sync_of_the_control_s_list_holds_its_judgment_with_the_counts_unchanged() {
    use crate::step::{Outcome, Script, Step};
    session!(case, plan, worker, session);
    let control = control(&plan.root);
    let key = claimed(&session, PLANTED).key;
    judged_as(&plan.root, "reproduced");
    let filed = Filed {
        key,
        rerun: Some("reproduced"),
        cut: false,
        kept: false,
    };
    let syncs = [
        "the list",
        "the list's directory",
        "the stored input",
        "the stored input's directory",
    ];
    let (caught_once, reached) = crate::store::fixture::traced(|_| {}, || caught(&control, &filed));
    assert!(caught_once.unwrap());
    let clean = reached.iter().filter(|step| **step == Step::Sync).count();
    assert_eq!(clean, syncs.len());
    for (sync, synced) in syncs.iter().enumerate() {
        crate::step::install(Some(Script {
            nth: Some((Step::Sync, sync, Outcome::Errno(libc::EIO))),
            ..Default::default()
        }));
        let judged = caught(&control, &filed);
        crate::step::install(None);
        assert!(
            matches!(judged, Err(Error::Held(_))),
            "{synced}: {judged:?}"
        );
    }
    crate::step::install(Some(Script {
        nth: Some((Step::Sync, 0, Outcome::Errno(libc::EIO))),
        ..Default::default()
    }));
    let judged = session.judged(&control, Some(&filed));
    crate::step::install(None);
    assert!(matches!(judged, Err(Error::Held(_))), "{judged:?}");
    let (list, aside) = (
        plan.root.join("control/findings.jsonl"),
        case.root.join("aside"),
    );
    let (from, to, mut synced) = (list.clone(), aside.clone(), 0);
    let observe = move |step| {
        synced += usize::from(step == Step::Sync);
        if synced == 2 && !to.exists() {
            std::fs::rename(&from, &to).unwrap();
        }
    };
    let judge = || session.judged(&control, Some(&filed));
    let judged = crate::store::fixture::observed(observe, judge);
    assert!(
        matches!(&judged, Err(Error::Held(text)) if text.contains("gives another entry")),
        "{judged:?}"
    );
    std::fs::rename(&aside, &list).unwrap();
    assert_eq!(controls(&plan.root), (0, 0, false));
    assert_eq!(
        session.judged(&control, Some(&filed)).unwrap(),
        Control::Caught
    );
}

#[test]
fn a_repair_holds_where_failures_left_its_name_ahead_of_a_line_or_a_count() {
    use crate::step::Step;
    let moved = "the directory the repair read";
    let changed = "changed behind the read of the repair";
    for (at, change, listed, reason) in [
        (Step::Check, "moved", false, moved),
        (Step::Sync, "moved", false, moved),
        (Step::Sync, "returned", false, moved),
        (Step::Sync, "directory", false, changed),
        (Step::Sync, "record", false, changed),
        (Step::Read, "moved", true, moved),
    ] {
        session!(case, plan, worker, session);
        let stored = recorded_at(&plan.root, "a claim");
        let list = plan.root.join("findings.jsonl");
        if listed {
            std::fs::write(&list, line(&id("a claim"), &whole("a claim"))).unwrap();
        }
        let before = std::fs::read(&list).ok();
        let (failures, away) = (plan.root.join("failures"), case.root.join("away"));
        let mut left = if listed { 2 } else { 1 };
        let observe = move |step| {
            left -= i32::from(step == at);
            if step != at || left != 0 {
                return;
            }
            let record = stored.join("record.json");
            match change {
                "record" => {
                    std::fs::rename(&record, &away).unwrap();
                    std::fs::copy(&away, &record).unwrap();
                }
                "directory" => {
                    std::fs::rename(&stored, &away).unwrap();
                    std::fs::create_dir(&stored).unwrap();
                    std::fs::copy(away.join("record.json"), &record).unwrap();
                }
                _ => {
                    std::fs::rename(&failures, &away).unwrap();
                    std::fs::create_dir(&failures).unwrap();
                }
            }
            if change == "returned" {
                let name = id("a claim");
                std::fs::rename(away.join(&name), failures.join(&name)).unwrap();
            }
        };
        let mut keys = BTreeMap::new();
        let repair = || repaired(session.root, &mut keys);
        let (held, reached) = crate::store::fixture::traced(observe, repair);
        assert!(
            matches!(&held, Err(Error::Held(text)) if text.contains(reason)),
            "{at:?} {change}: {held:?}"
        );
        let syncs = reached.iter().filter(|step| **step == Step::Sync).count();
        let list_syncs = if listed { 2 } else { 0 };
        assert_eq!(
            syncs,
            list_syncs + usize::from(at == Step::Sync),
            "{change}"
        );
        assert!(keys.is_empty(), "{at:?} {change}: {keys:?}");
        assert_eq!(std::fs::read(&list).ok(), before, "{at:?} {change}");
    }
}

#[test]
fn a_repeat_keeps_its_files_where_the_stored_input_of_a_rerun_is_gone() {
    session!(case, plan, worker, session);
    let stored = recorded_at(&plan.root, "a claim");
    let mut record = whole("a claim");
    record["rerun"] = json!("reproduced");
    std::fs::write(stored.join("record.json"), record.to_string()).unwrap();
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let held = filed(&session, &artifacts);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("input is no regular file")),
        "{held:?}"
    );
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    std::fs::write(stored.join("input"), "first").unwrap();
    let repeat = filed(&session, &artifacts).unwrap();
    assert_eq!((repeat.key.as_str(), repeat.rerun), ("a claim", None));
    assert!(names(&artifacts).is_empty());
}

/// `sha256sum` gives `INPUT_SHA256` for `b"the input"` and `I_SHA256`
/// for `b"i"`.
const INPUT_SHA256: &str = "65d1a0fe71d083171eb4a5662f92b5a29e061bc5f563411a6dc38dce2f14141c";
const I_SHA256: &str = "de7d1b721a1e0632b7cf04edf5032c8ecffa9f9a08492152b926f1a5a7e765d7";

#[test]
fn a_repeat_keeps_its_files_uncounted_where_the_stored_input_left_the_record_s_digest() {
    use crate::step::{Outcome, Script, Step};
    for damage in [
        "other bytes",
        "absent",
        "a directory",
        "a link",
        "a fifo",
        "a socket",
    ] {
        session!(case, plan, worker, session);
        let files = [
            ("first-failure.claim", "a claim\n"),
            ("first-failure.input", "the input"),
        ];
        let first = filed(&session, &left(&session, "w0", &files)).unwrap();
        assert!(!first.kept, "{damage}");
        let stored = plan.root.join("failures").join(id("a claim"));
        let input = stored.join("input");
        assert_eq!(
            json(&stored.join("record.json"))["input_sha256"],
            INPUT_SHA256
        );
        std::fs::remove_file(&input).unwrap();
        match damage {
            "other bytes" => std::fs::write(&input, "THE INPUT").unwrap(),
            "a directory" => std::fs::create_dir(&input).unwrap(),
            "a link" => {
                std::fs::write(stored.join("first"), "the input").unwrap();
                std::os::unix::fs::symlink("first", &input).unwrap();
            }
            "a fifo" => {
                let directory = std::fs::File::open(&stored).unwrap();
                crate::sys::mkfifo(&directory, c"input").unwrap();
            }
            "a socket" => {
                use std::os::fd::AsRawFd;
                let directory = std::fs::File::open(&stored).unwrap();
                let short = format!("/proc/self/fd/{}/input", directory.as_raw_fd());
                drop(std::os::unix::net::UnixListener::bind(short).unwrap());
            }
            _ => {}
        }
        let corpus = plan.root.join("corpus");
        std::fs::write(corpus.join("copy"), "the input").unwrap();
        let artifacts = left(&session, "w1", &files);
        let failing = |step, sync, place: &str| {
            crate::step::install(Some(Script {
                nth: Some((step, sync, Outcome::Errno(libc::EIO))),
                ..Default::default()
            }));
            let unsynced = filed(&session, &artifacts);
            crate::step::install(None);
            assert!(
                matches!(&unsynced, Err(Error::Held(text)) if text.starts_with(place)),
                "{damage} {sync}: {unsynced:?}"
            );
            assert_eq!(count(&plan.root, "a claim"), Some(1), "{damage} {sync}");
            assert_eq!(
                names(&artifacts),
                files.map(|(file, _)| file),
                "{damage} {sync}"
            );
        };
        failing(Step::SyncFilesystem, 0, "");
        assert_eq!(names(&corpus), ["copy"], "{damage}");
        assert!(!plan.root.join(ASIDE).exists(), "{damage}");
        let single = filed(&session, &artifacts).unwrap();
        assert!(single.kept, "{damage}");
        std::fs::write(corpus.join("copy"), "the input").unwrap();
        let run = session.held_run().unwrap();
        let failure = Failure::new("campaign", &[], &run, OsStr::new("w1")).unwrap();
        let failure = failure.under(session.root, &["runs", "0"]);
        let drain = || session.drained(&session.origin(), &failure, None);
        let drained = crate::store::fixture::observed(deadline(), drain);
        let withheld = drained.unwrap().unwrap();
        assert_eq!((withheld.key.as_str(), withheld.rerun), ("a claim", None));
        assert!(withheld.kept, "{damage}");
        assert_eq!(count(&plan.root, "a claim"), Some(1), "{damage}");
        assert_eq!(names(&artifacts), files.map(|(file, _)| file), "{damage}");
        assert_eq!(findings(&plan.root).len(), 1, "{damage}");
        assert!(names(&corpus).is_empty(), "{damage}");
        assert_eq!(session.stop.get(), None, "{damage}");
        let name = id("a claim");
        let row = json!({
            "id": name, "key": "a claim", "directory": format!("failures/{name}"),
            "stored_input": "differs from input_sha256", "repeat": "runs/0/w1",
        });
        assert_eq!(super::withheld("a claim", &failure), format!("{row}\n"));
        let _ = std::fs::remove_dir(&input).or_else(|_| std::fs::remove_file(&input));
        std::fs::copy(artifacts.join("first-failure.input"), &input).unwrap();
        let place = format!("failures/{name}/input: ");
        failing(Step::Sync, 0, &place);
        failing(Step::Sync, 1, &place);
        let file = || filed(&session, &artifacts);
        let (repeat, reached) = crate::store::fixture::traced(|_| {}, file);
        let repeat = repeat.unwrap();
        let stored = reached
            .iter()
            .position(|step| *step == Step::Rename)
            .unwrap();
        let synced = reached[..stored].iter().filter(|step| **step == Step::Sync);
        assert_eq!(
            synced.count(),
            3,
            "the input, its directory and the staged count"
        );
        assert!(!repeat.kept, "{damage}");
        assert_eq!(count(&plan.root, "a claim"), Some(2), "{damage}");
        assert!(names(&artifacts).is_empty(), "{damage}");
    }
}

#[test]
fn a_change_at_the_stored_input_s_digest_read_keeps_or_holds_the_repeat() {
    use crate::step::Step;
    let changed = Some("changed behind the read of the repeat");
    for (change, reason) in [
        ("input", None),
        ("in place", None),
        ("gone", None),
        ("kind", None),
        ("record", changed),
        ("directory", changed),
    ] {
        session!(case, plan, worker, session);
        let files = [
            ("first-failure.claim", "a claim\n"),
            ("first-failure.input", "the input"),
        ];
        filed(&session, &left(&session, "w0", &files)).unwrap();
        let counted = left(&session, "w1", &files);
        let (clean, reached) = crate::store::fixture::traced(|_| {}, || filed(&session, &counted));
        assert!(!clean.unwrap().kept);
        let store = reached
            .iter()
            .position(|step| *step == Step::Rename)
            .unwrap();
        let read = reached[..store]
            .iter()
            .rposition(|step| *step == Step::Read);
        let stored = plan.root.join("failures").join(id("a claim"));
        let (aside, mut at) = (case.root.join("aside"), 0);
        let observe = move |_| {
            let (input, record) = (stored.join("input"), stored.join("record.json"));
            match change {
                _ if Some(at) != read => {}
                "in place" => {
                    std::fs::write(&input, "THE INPUT").unwrap();
                    let input = std::fs::File::options().write(true).open(&input).unwrap();
                    input
                        .set_modified(std::time::SystemTime::UNIX_EPOCH)
                        .unwrap();
                }
                "input" | "gone" | "kind" => {
                    std::fs::remove_file(&input).unwrap();
                    match change {
                        "input" => std::fs::write(&input, "THE INPUT").unwrap(),
                        "kind" => std::fs::create_dir(&input).unwrap(),
                        _ => {}
                    }
                }
                "record" => {
                    std::fs::rename(&record, &aside).unwrap();
                    std::fs::copy(&aside, &record).unwrap();
                }
                _ => {
                    std::fs::rename(&stored, &aside).unwrap();
                    std::fs::create_dir(&stored).unwrap();
                    for file in ["record.json", "input"] {
                        std::fs::copy(aside.join(file), stored.join(file)).unwrap();
                    }
                }
            }
            at += 1;
        };
        let artifacts = left(&session, "w2", &files);
        let filing = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
        match reason {
            None => assert!(filing.unwrap().kept, "{change}"),
            Some(reason) => assert!(
                matches!(&filing, Err(Error::Held(text)) if text.contains(reason)),
                "{change}: {filing:?}"
            ),
        }
        assert_eq!(count(&plan.root, "a claim"), Some(2), "{change}");
        assert_eq!(names(&artifacts), files.map(|(file, _)| file), "{change}");
    }
}

fn two_changed_inputs(session: &Session<'_>) {
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    filed(session, &left(session, "w0", &files)).unwrap();
    let report = reported(OVERREAD, &FIRST);
    crashed(session, "w1", "crash-1", Some(&report));
    for key in ["a claim", AT_FIRST] {
        let stored = session.plan.root.join("failures").join(id(key));
        std::fs::write(stored.join("input"), "other bytes").unwrap();
    }
}

#[test]
fn a_start_files_an_input_behind_a_kept_repeat_and_one_between_two() {
    let behind = [("crash-1", "a repeat"), ("crash-2", "new")];
    let between = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
        ("first-failure.bundle", "a bundle"),
        ("crash-0", "the input"),
        ("crash-2", "new"),
        ("crash-3", "a repeat"),
    ];
    for files in [&behind[..], &between[..]] {
        session!(case, plan, worker, session, locked);
        two_changed_inputs(&session);
        let artifacts = left(&session, "merge", files);
        let named = |error, frames: &[&str], file: &str| {
            reported(error, frames).replace("crash-b567", file)
        };
        let output = [
            named(OVERREAD, &FIRST, "crash-1"),
            named("libFuzzer: deadly signal", &SECOND, "crash-2"),
            named(OVERREAD, &FIRST, "crash-3"),
        ];
        let log = session.directory.join("merge.stderr");
        std::fs::write(log, output.concat()).unwrap();
        drop(session);
        let start = || started(&plan, &worker, PEN, &locked);
        let next = crate::store::fixture::observed(deadline(), start).unwrap();
        assert_eq!(next.number, 1);
        let kept: BTreeSet<_> = files
            .iter()
            .filter(|(file, _)| *file != "crash-2")
            .collect();
        for (file, bytes) in &kept {
            let left = std::fs::read_to_string(artifacts.join(file)).unwrap();
            assert_eq!(left, *bytes, "{file}");
        }
        assert_eq!(names(&artifacts).len(), kept.len());
        assert_eq!(keys(&plan.root), ["a claim", AT_FIRST, AT_SECOND]);
        for key in ["a claim", AT_FIRST, AT_SECOND] {
            assert_eq!(count(&plan.root, key), Some(1), "{key}");
        }
        assert_eq!(input(&plan.root, AT_SECOND), "new");
        let stored = plan.root.join("failures").join(id(AT_SECOND));
        assert_eq!(
            names(&stored),
            ["input", "record.json", "rerun", "stderr.tail"]
        );
    }
}

#[test]
fn a_drain_offers_each_kept_repeat_once_and_the_next_start_offers_it_again() {
    session!(case, plan, worker, session, locked);
    two_changed_inputs(&session);
    let files = [
        ("crash-0", "the input"),
        ("crash-1", "a repeat"),
        ("first-failure.bundle", "a bundle"),
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    let artifacts = left(&session, "merge", &files);
    let output = reported(OVERREAD, &FIRST).replace("crash-b567", "crash-1");
    std::fs::write(session.directory.join("merge.stderr"), output).unwrap();
    let run = session.held_run().unwrap();
    let failure = Failure::new("campaign", &[], &run, OsStr::new("merge")).unwrap();
    let drain = || session.drained(&session.origin(), &failure, None);
    let (first, reached) = crate::store::fixture::traced(deadline(), drain);
    let first = first.unwrap().unwrap();
    assert_eq!((first.key.as_str(), first.kept), ("a claim", true));
    let syncs = |reached: Vec<crate::step::Step>| {
        let syncs = reached
            .into_iter()
            .filter(|step| *step == crate::step::Step::SyncFilesystem);
        syncs.count()
    };
    assert_eq!(syncs(reached), 2, "one for each kept repeat");
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    drop(session);
    let next = opened(&plan, &worker, PEN, &locked).unwrap();
    let (offered, reached) = crate::store::fixture::traced(deadline(), || next.leftover(None));
    offered.unwrap();
    assert_eq!(syncs(reached), 2, "one for each kept repeat of the start");
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
    for key in ["a claim", AT_FIRST] {
        assert_eq!(count(&plan.root, key), Some(1), "{key}");
    }
}

#[test]
fn a_drain_files_a_claim_that_appears_behind_a_kept_repeat_without_one() {
    session!(case, plan, worker, session);
    two_changed_inputs(&session);
    let artifacts = left(&session, "merge", &[("crash-1", "a repeat")]);
    let output = reported(OVERREAD, &FIRST).replace("crash-b567", "crash-1");
    std::fs::write(session.directory.join("merge.stderr"), output).unwrap();
    let run = session.held_run().unwrap();
    let failure = Failure::new("campaign", &[], &run, OsStr::new("merge")).unwrap();
    let (claim, mut kept) = (artifacts.join("first-failure.claim"), false);
    let mut deadline = deadline();
    let observe = move |step| {
        deadline(step);
        if step == crate::step::Step::SyncFilesystem && !std::mem::replace(&mut kept, true) {
            std::fs::write(&claim, "a late claim\n").unwrap();
        }
    };
    let drain = || session.drained(&session.origin(), &failure, None);
    let first = crate::store::fixture::observed(observe, drain);
    assert_eq!(first.unwrap().unwrap().key, AT_FIRST);
    assert_eq!(keys(&plan.root), ["a claim", AT_FIRST, "a late claim"]);
    assert_eq!(names(&artifacts), ["crash-1"]);
}

#[test]
fn a_host_fault_ahead_of_a_repeat_s_count_is_an_error_and_no_changed_input() {
    use crate::step::{Outcome, Step};
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let counted = left(&session, "w1", &files);
    let (clean, reached) = crate::store::fixture::traced(|_| {}, || filed(&session, &counted));
    assert!(!clean.unwrap().kept);
    let store = reached
        .iter()
        .position(|step| *step == Step::Rename)
        .unwrap();
    let artifacts = left(&session, "w2", &files);
    for (at, step) in reached[..store].iter().enumerate() {
        let fault = Some((at, Outcome::Errno(libc::EIO)));
        let filing = || filed(&session, &artifacts);
        let (failed, _) = crate::store::fixture::scripted(fault, filing);
        let failed = failed.unwrap();
        assert!(failed.is_err(), "{at} {step:?}: {failed:?}");
        assert_eq!(count(&plan.root, "a claim"), Some(2), "{at} {step:?}");
        assert_eq!(names(&artifacts), files.map(|(file, _)| file), "{at}");
    }
}

#[test]
fn a_repeat_of_a_counted_key_syncs_failures_where_its_publication_was_charged() {
    use crate::step::Step;
    for charged in [false, true] {
        session!(case, plan, worker, session);
        recorded_at(&plan.root, "a claim");
        {
            let mut filing = session.filing.lock().unwrap();
            filing.record.keys.insert("a claim".to_owned(), 1);
            filing.charged.extend(charged.then(|| "a claim".to_owned()));
        }
        let artifacts = left(&session, "w0", &[("first-failure.claim", "a claim\n")]);
        let (repeat, reached) =
            crate::store::fixture::traced(|_| {}, || filed(&session, &artifacts));
        repeat.unwrap();
        let store = reached
            .iter()
            .position(|step| *step == Step::Rename)
            .unwrap();
        let synced = reached[..store].iter().filter(|step| **step == Step::Sync);
        assert_eq!(synced.count(), 1 + usize::from(charged));
        assert_eq!(count(&plan.root, "a claim"), Some(2));
    }
}

#[test]
fn a_repeat_under_a_record_with_no_input_digest_is_counted_whatever_bytes_the_stored_input_holds() {
    for rerun in ["not run", "reproduced"] {
        session!(case, plan, worker, session);
        let stored = recorded_at(&plan.root, "a claim");
        let mut record = whole("a claim");
        record["rerun"] = json!(rerun);
        assert!(record.get("input_sha256").is_none());
        std::fs::write(stored.join("record.json"), record.to_string()).unwrap();
        std::fs::write(stored.join("input"), "THE INPUT").unwrap();
        let files = [
            ("first-failure.claim", "a claim\n"),
            ("first-failure.input", "the input"),
        ];
        let artifacts = left(&session, "w0", &files);
        let repeat = filed(&session, &artifacts).unwrap();
        assert!(!repeat.kept, "{rerun}");
        assert_eq!(count(&plan.root, "a claim"), Some(2), "{rerun}");
        assert!(names(&artifacts).is_empty(), "{rerun}");
        let mut malformed = record.clone();
        malformed["input_sha256"] = json!(&INPUT_SHA256[1..]);
        let twice = format!(r#"{{"input_sha256":"{I_SHA256}","input_sha256":"{INPUT_SHA256}","#);
        let twice = record.to_string().replacen('{', &twice, 1);
        for unread in [malformed.to_string(), twice] {
            std::fs::write(stored.join("record.json"), &unread).unwrap();
            let kept = left(&session, "w1", &files);
            let held = filed(&session, &kept);
            assert!(
                matches!(&held, Err(Error::Held(reason)) if reason.contains("is no record")),
                "{rerun}: {unread}: {held:?}"
            );
            assert_eq!(count(&plan.root, "a claim"), Some(2), "{rerun}");
            assert_eq!(names(&kept), files.map(|(file, _)| file), "{rerun}");
            let repair = repaired(session.root, &mut BTreeMap::new());
            assert!(
                matches!(&repair, Err(Error::Held(_))),
                "{rerun}: {repair:?}"
            );
        }
        std::fs::write(stored.join("record.json"), record.to_string()).unwrap();
        std::fs::remove_file(stored.join("input")).unwrap();
        std::os::unix::fs::symlink("record.json", stored.join("input")).unwrap();
        let linked = filed(&session, &left(&session, "w1", &files));
        match rerun {
            "not run" => {
                assert!(!linked.unwrap().kept);
                assert_eq!(count(&plan.root, "a claim"), Some(3));
            }
            _ => assert!(
                matches!(&linked, Err(Error::Held(reason)) if reason.contains("no regular file")),
                "{linked:?}"
            ),
        }
    }
}

#[test]
fn a_record_with_the_input_digest_keeps_every_earlier_member_and_the_same_line() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "the input"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let name = id("a claim");
    let record = json(&plan.root.join("failures").join(&name).join("record.json"));
    let members: Vec<&str> = record
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        members,
        [
            "build",
            "cargo",
            "dirty",
            "environment",
            "input_sha256",
            "key",
            "rerun",
            "rerun_arguments",
            "revision",
            "run",
            "toolchain",
            "untracked",
            "worker"
        ]
    );
    let revision = worker.provenance.revision.as_str();
    let row = json!({
        "id": name, "key": "a claim", "build": "b".repeat(64), "revision": revision,
        "run": 0, "directory": format!("failures/{name}"), "rerun": "not run",
    });
    assert_eq!(findings(&plan.root), [row]);
    let claimed = filed(
        &session,
        &left(&session, "w1", &[("first-failure.claim", "bare\n")]),
    );
    assert_eq!(claimed.unwrap().key, "bare");
    let bare = json(
        &plan
            .root
            .join("failures")
            .join(id("bare"))
            .join("record.json"),
    );
    assert!(bare.get("input_sha256").is_none(), "{bare}");
}

#[test]
fn a_kill_ahead_of_the_publication_s_rename_leaves_the_staged_record_with_its_input_digest() {
    use crate::step::{Outcome, Step};
    use crate::store::fixture::scripted;
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let mut publication = None;
    for killed in [false, true] {
        session!(case, plan, worker, session, locked);
        let artifacts = left(&session, "w0", &files);
        let kill = publication.filter(|_| killed).map(|at| (at, Outcome::Kill));
        let (filing, reached) = scripted(kill, || filed(&session, &artifacts));
        let failures = plan.root.join("failures");
        let (stage, stored) = (
            failures.join(format!("{}.tmp", id("a claim"))),
            failures.join(id("a claim")),
        );
        if !killed {
            filing.unwrap().unwrap();
            let mut renames = (0..reached.len()).filter(|&at| reached[at] == Step::Rename);
            publication = renames.nth(4);
            assert!(publication.is_some() && stored.is_dir() && !stage.exists());
            continue;
        }
        assert!(filing.is_none(), "{filing:?}");
        assert_eq!(json(&stage.join("record.json"))["input_sha256"], I_SHA256);
        assert_eq!(std::fs::read(stage.join("input")).unwrap(), b"i");
        assert!(!stored.exists() && findings(&plan.root).is_empty());
        assert_eq!(names(&artifacts), files.map(|(file, _)| file));
        drop(session);
        started(&plan, &worker, PEN, &locked).unwrap();
        assert_eq!(json(&stored.join("record.json"))["input_sha256"], I_SHA256);
        assert!(!stage.exists() && names(&artifacts).is_empty());
        assert_eq!(findings(&plan.root).len(), 1);
        assert_eq!(count(&plan.root, "a claim"), Some(1));
    }
}

#[test]
fn a_repair_lists_a_directory_whose_only_row_differs_from_its_record() {
    session!(case, plan, worker, session);
    recorded_at(&plan.root, "a claim");
    let name = id("a claim");
    let other = json!({"id": name, "key": "another claim"});
    std::fs::write(plan.root.join("findings.jsonl"), format!("{other}\n")).unwrap();
    for _ in 0..2 {
        repaired(session.root, &mut BTreeMap::new()).unwrap();
        assert_eq!(
            findings(&plan.root),
            [other.clone(), row(&name, &whole("a claim"))]
        );
    }
    let repair = || repaired(session.root, &mut BTreeMap::new());
    let (listed, reached) = crate::store::fixture::traced(|_| {}, repair);
    listed.unwrap();
    let synced = reached
        .iter()
        .filter(|step| **step == crate::step::Step::Sync);
    assert_eq!(
        synced.count(),
        3,
        "the list, its directory and failures/, where the row stands"
    );
}

#[test]
fn a_stored_record_is_read_outside_the_record_lock_and_held_where_its_name_changed() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let stored = recorded_at(&plan.root, "a claim");
    let files = [("first-failure.claim", "a claim\n")];
    let artifacts = left(&session, "w0", &files);
    let (step, steps) = std::sync::mpsc::channel();
    let (ack, acks) = std::sync::mpsc::channel();
    let observe = move |kind| {
        if kind == Step::Read {
            step.send(()).unwrap();
            acks.recv().unwrap()
        }
    };
    let (repeat, locked) = std::thread::scope(|scope| {
        let session = &session;
        let reads = scope.spawn(move || {
            let mut locked = 0;
            while steps.recv().is_ok() {
                locked += usize::from(session.filing.try_lock().is_err());
                ack.send(()).unwrap();
            }
            locked
        });
        let repeat = crate::store::fixture::observed(observe, || filed(session, &artifacts));
        (repeat, reads.join().unwrap())
    });
    let repeat = repeat.unwrap();
    assert_eq!((repeat.key.as_str(), repeat.rerun), ("a claim", None));
    assert_eq!(locked, 0, "reads under the record lock");
    let (record, mut standing) = (stored.join("record.json"), true);
    let observe = move |kind| {
        if kind == Step::Read && std::mem::take(&mut standing) {
            let fresh = record.with_extension("fresh");
            std::fs::write(&fresh, whole("a claim").to_string()).unwrap();
            std::fs::rename(&fresh, &record).unwrap();
        }
    };
    let held = crate::store::fixture::observed(observe, || known(session.root, "a claim"));
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("changed during its read")),
        "{held:?}"
    );
}

#[test]
fn a_finding_that_changes_behind_each_reading_holds_its_repeat_at_the_third() {
    session!(case, plan, worker, session);
    let stored = recorded_at(&plan.root, "a claim");
    let files = [("first-failure.claim", "a claim\n")];
    let artifacts = left(&session, "w0", &files);
    let (step, steps) = std::sync::mpsc::channel();
    let (ack, acks) = std::sync::mpsc::channel();
    let observe = move |_| {
        step.send(()).unwrap();
        acks.recv().unwrap()
    };
    let (held, changes) = std::thread::scope(|scope| {
        let session = &session;
        let changing = scope.spawn(move || {
            let (mut locked, mut changes) = (false, 0);
            while steps.recv().is_ok() {
                let free = !std::mem::replace(&mut locked, session.filing.try_lock().is_err());
                if free && locked && changes < 10 {
                    let fresh = stored.join("fresh");
                    std::fs::write(&fresh, whole("a claim").to_string()).unwrap();
                    std::fs::rename(&fresh, stored.join("record.json")).unwrap();
                    changes += 1;
                }
                ack.send(()).unwrap();
            }
            changes
        });
        let held = crate::store::fixture::observed(observe, || filed(session, &artifacts));
        (held, changing.join().unwrap())
    });
    assert!(
        matches!(&held, Err(Error::Held(text)) if text.contains("each of three readings")),
        "{held:?}"
    );
    assert_eq!(changes, 3, "one change behind each reading");
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&artifacts), ["first-failure.claim"]);
}

fn whole(key: &str) -> Value {
    json!({
        "key": key, "run": 0, "build": "b".repeat(64), "rerun": "not run",
        "worker": ["--fuzz"], "rerun_arguments": [],
    })
}

fn recorded_at(root: &Path, key: &str) -> PathBuf {
    let stored = root.join("failures").join(id(key));
    std::fs::create_dir_all(&stored).unwrap();
    std::fs::write(stored.join("record.json"), whole(key).to_string()).unwrap();
    stored
}

fn admitted_read(
    filing: &mut Filing,
    base: &Base<'_>,
    rooted: bool,
    key: &str,
    fault: &mut Option<Error>,
) -> Result<Admitted, Error> {
    let seen = Seen::read(base.dir, key, rooted);
    filing.admitted(base, rooted, key, seen, fault)
}

#[test]
fn a_repair_refuses_a_record_outside_the_stored_form_ahead_of_its_first_line() {
    session!(case, plan, worker, session);
    let long = "k".repeat(crate::campaign::seeds::KEY_BOUND + 1);
    let build = "b".repeat(64);
    let record = |key: &str, build: &str, rerun: &str| {
        let mut record = whole(key);
        (record["build"], record["rerun"]) = (json!(build), json!(rerun));
        record
    };
    let mut numbered = record("numbered", &build, "not run");
    numbered["revision"] = json!(7);
    let mut lengthy = record("long revision", &build, "not run");
    lengthy["revision"] = json!("r".repeat(65));
    let mut unargued = whole("no worker");
    unargued.as_object_mut().unwrap().remove("worker");
    let mut mixed = whole("mixed arguments");
    mixed["rerun_arguments"] = json!(["--fuzz", 7]);
    let refused = [
        ("a key past the bound", record(&long, &build, "not run")),
        (
            "a build that is no digest",
            record("short build", "b", "not run"),
        ),
        (
            "a rerun outside the four",
            record("odd rerun", &build, "maybe"),
        ),
        ("a revision that is a number", numbered),
        ("a revision past 64 bytes", lengthy),
        ("no worker arguments", unargued),
        ("a rerun argument that is no text", mixed),
    ];
    let list = plan.root.join("findings.jsonl");
    let before = std::fs::read(plan.root.join("fuzz.json")).unwrap();
    for stored in ["a claim", "z claim"] {
        recorded_at(&plan.root, stored);
    }
    for (row, record) in refused {
        let key = record["key"].as_str().unwrap().to_owned();
        let stored = plan.root.join("failures").join(id(&key));
        std::fs::create_dir_all(&stored).unwrap();
        std::fs::write(stored.join("record.json"), record.to_string()).unwrap();
        let mut keys = BTreeMap::new();
        let held = repaired(session.root, &mut keys);
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains("is no record")),
            "{row}: {held:?}"
        );
        assert!(!list.exists(), "{row}: no line ahead of the refusal");
        assert_eq!(
            std::fs::read(plan.root.join("fuzz.json")).unwrap(),
            before,
            "{row}"
        );
        let admitted = known(session.root, &key);
        assert!(
            matches!(admitted, Err(Error::Held(_))),
            "{row}: {admitted:?}"
        );
        std::fs::remove_dir_all(&stored).unwrap();
    }
    // A short build in the last entry of the `failures/` listing holds the
    // repair before it appends the first entry's line.
    let failures = plan.root.join("failures");
    let order = held_at(&failures).names().unwrap();
    assert_eq!(order.len(), 2, "{order:?}");
    let last = order[1].to_str().unwrap();
    let listed_last = |key: &&str| id(key) == last;
    let key = ["a claim", "z claim"]
        .into_iter()
        .find(listed_last)
        .unwrap();
    let mut short = whole(key);
    short["build"] = json!("b");
    std::fs::write(failures.join(last).join("record.json"), short.to_string()).unwrap();
    let mut keys = BTreeMap::new();
    let held = repaired(session.root, &mut keys);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("is no record")),
        "the directory listed last: {held:?}"
    );
    assert!(!list.exists(), "no line of the directory listed first");
    assert!(keys.is_empty(), "{keys:?}");
    recorded_at(&plan.root, key);
    let mut revised = record("a revision", &build, "reproduced");
    revised["revision"] = json!("r".repeat(64));
    let stored = plan.root.join("failures").join(id("a revision"));
    std::fs::create_dir_all(&stored).unwrap();
    std::fs::write(stored.join("record.json"), revised.to_string()).unwrap();
    let mut keys = BTreeMap::new();
    repaired(session.root, &mut keys).unwrap();
    assert_eq!(findings(&plan.root).len(), 3);
    assert_eq!(keys.len(), 3);
}

#[test]
fn a_repair_holds_at_a_directory_removed_behind_its_record_s_read() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    for key in ["a claim", "z claim"] {
        recorded_at(&plan.root, key);
    }
    let failures = plan.root.join("failures");
    let order = held_at(&failures).names().unwrap();
    assert_eq!(order.len(), 2, "{order:?}");
    let listed = |at: usize| order[at].to_str().unwrap().to_owned();
    let (first, last) = (listed(0), listed(1));
    let (removed, mut standing) = (failures.join(&last), true);
    let observe = move |step| {
        if step == Step::Write && std::mem::take(&mut standing) {
            std::fs::remove_dir_all(&removed).unwrap();
        }
    };
    let mut keys = BTreeMap::new();
    let held = crate::store::fixture::observed(observe, || repaired(session.root, &mut keys));
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("changed behind the read of the repair")),
        "{held:?}"
    );
    let lines = findings(&plan.root);
    let listed: Vec<_> = lines.iter().map(|line| &line["id"]).collect();
    assert_eq!(listed, [&json!(first)]);
    let counted: Vec<String> = keys.keys().map(|key| id(key)).collect();
    assert_eq!(counted, [first]);
}

#[test]
fn a_directory_without_a_whole_record_of_its_key_admits_no_repeat() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let stored = plan.root.join("failures").join(id("a claim"));
    std::fs::create_dir_all(&stored).unwrap();
    let mut unnumbered = whole("a claim");
    unnumbered.as_object_mut().unwrap().remove("run");
    let records = [
        None,
        Some("no record".to_owned()),
        Some(whole("another claim").to_string()),
        Some(unnumbered.to_string()),
    ];
    for record in records {
        if let Some(record) = &record {
            std::fs::write(stored.join("record.json"), record).unwrap();
        }
        let held = filed(&session, &artifacts);
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains("record.json is no record")),
            "{record:?}: {held:?}"
        );
        assert_eq!(count(&plan.root, "a claim"), None, "{record:?}");
        assert!(findings(&plan.root).is_empty(), "{record:?}");
        assert_eq!(names(&artifacts), files.map(|(file, _)| file), "{record:?}");
    }
    recorded_at(&plan.root, "a claim");
    let repeat = filed(&session, &artifacts).unwrap();
    assert_eq!((repeat.key.as_str(), repeat.rerun), ("a claim", None));
    assert_eq!(count(&plan.root, "a claim"), Some(2));
    assert!(findings(&plan.root).is_empty());
    assert!(names(&artifacts).is_empty());
}

#[test]
fn a_reservation_dropped_unreleased_refuses_a_directory_at_its_key_s_name() {
    session!(case, plan, worker, session);
    let base = session.base();
    let admitted = |key: &str| {
        let mut filing = session.filing.lock().unwrap();
        admitted_read(&mut filing, &base, true, key, &mut None)
    };
    let reserved = |key: &str| Reserved {
        session: &session,
        entry: Some((plan.root.clone(), key.to_owned())),
    };
    let first = admitted("a claim");
    assert!(matches!(first, Ok(Admitted::Reserved(_))), "{first:?}");
    drop(reserved("a claim"));
    let vacant = admitted("a claim");
    assert!(
        matches!(&vacant, Ok(Admitted::Reserved(key)) if key == "a claim"),
        "a vacant name is staged again: {vacant:?}"
    );
    recorded_at(&plan.root, "a claim");
    drop(reserved("a claim"));
    let standing = admitted("a claim");
    assert!(
        matches!(&standing, Err(Error::Held(reason)) if reason.contains("did not publish")),
        "{standing:?}"
    );
    recorded_at(&plan.root, "b claim");
    let mut released = reserved("b claim");
    released.release(&mut session.filing.lock().unwrap());
    drop(released);
    let published = admitted("b claim");
    assert!(
        matches!(&published, Ok(Admitted::Known(key, _)) if key == "b claim"),
        "{published:?}"
    );
}

#[test]
fn a_failure_behind_a_staging_that_aborted_beside_a_directory_at_its_name_keeps_its_files() {
    use crate::step::{Outcome, Script, Step};
    session!(case, plan, worker, session);
    let first = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let second = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "j"),
    ];
    let (aborting, behind) = (left(&session, "w0", &first), left(&session, "w1", &second));
    let (root, mut put) = (plan.root.clone(), true);
    let observe = move |step| {
        if step == Step::Mkdir && std::mem::take(&mut put) {
            recorded_at(&root, "a claim");
        }
    };
    crate::step::install(Some(Script {
        nth: Some((Step::Mkdir, 0, Outcome::Errno(libc::EIO))),
        observe: Some(Box::new(observe)),
        ..Default::default()
    }));
    let aborted = filed(&session, &aborting);
    crate::step::install(None);
    assert!(matches!(aborted, Err(Error::Held(_))), "{aborted:?}");
    let stored = plan.root.join("failures").join(id("a claim"));
    assert!(
        stored.is_dir(),
        "premise: a directory stands at the key's name"
    );
    let held = filed(&session, &behind);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("did not publish")),
        "{held:?}"
    );
    assert_eq!(count(&plan.root, "a claim"), None);
    assert!(findings(&plan.root).is_empty());
    assert_eq!(names(&behind), second.map(|(file, _)| file));
    assert_eq!(names(&aborting), first.map(|(file, _)| file));
}

#[test]
fn a_run_directory_check_stores_another_entry_and_leaves_a_host_fault_unstored() {
    use crate::step::{Outcome, Script, Step};
    session!(case, plan, worker, session, locked);
    let refused = || read(&plan.root).unwrap().unwrap().last.unwrap().refused;
    let files = [
        ("first-failure.input", "i"),
        ("first-failure.claim", "a claim\n"),
    ];
    let kept = left(&session, "w0", &files);
    let run = session.held_run().unwrap();
    session.standing_run(&run).unwrap();
    let nth = Some((Step::Open, 0, Outcome::Errno(libc::EMFILE)));
    crate::step::install(Some(Script {
        nth,
        ..Default::default()
    }));
    let faulted = session.standing_run(&run);
    crate::step::install(None);
    assert!(
        matches!(&faulted, Err(Error::Held(reason)) if reason.contains("the directory runs")),
        "{faulted:?}"
    );
    drop((run, session));
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let keys: Vec<Value> = findings(&plan.root)
        .iter()
        .map(|line| line["key"].clone())
        .collect();
    assert_eq!(keys, ["a claim"]);
    assert!(names(&kept).is_empty(), "{:?}", names(&kept));

    std::fs::rename(&session.directory, plan.root.join("aside")).unwrap();
    std::fs::create_dir(&session.directory).unwrap();
    let held = session.standing_run(&session.held_run().unwrap());
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("this run made")),
        "{held:?}"
    );
    assert_eq!(refused(), [session.number.to_string()]);
}

#[test]
fn a_second_link_rewritten_behind_its_sibling_s_removal_stays() {
    use crate::step::Step;
    use std::os::unix::fs::{FileExt, MetadataExt};
    session!(case, plan, worker, session);
    let artifacts = left(&session, "w0", &[("crash-1", "the input")]);
    let (kept, removed) = (artifacts.join("crash-1"), artifacts.join("crash-2"));
    std::fs::hard_link(&kept, &removed).unwrap();
    let (link, gone, probe, mut rewrite) = (kept.clone(), removed, case.root.join("probe"), true);
    let observe = move |step| {
        if step != Step::Open || gone.exists() || !std::mem::take(&mut rewrite) {
            return;
        }
        let changed = |file: &Path| {
            let status = std::fs::metadata(file).unwrap();
            (status.ctime(), status.ctime_nsec())
        };
        let (unlinked, modified) = (changed(&link), std::fs::metadata(&link).unwrap().modified());
        // The file system stamps a change with its clock's current tick, so
        // the rewrite waits for a tick later than the removal's.
        while changed(&probe_written(&probe)) <= unlinked {}
        let file = std::fs::OpenOptions::new().write(true).open(&link).unwrap();
        file.write_all_at(b"THE", 0).unwrap();
        file.set_modified(modified.unwrap()).unwrap();
    };
    let filed = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
    assert_eq!(filed.unwrap().key, "libfuzzer: crash");
    assert_eq!(names(&artifacts), ["crash-1"]);
    assert_eq!(std::fs::read(&kept).unwrap(), b"THE input");
}

#[test]
fn a_second_link_that_grew_ahead_of_its_sibling_s_status_read_stays() {
    use crate::step::Step;
    use std::os::unix::fs::FileExt;
    for (run, at, bytes, left) in [
        ("grown", 9, " grown", "the input grown"),
        ("rewritten", 0, "THE", "THE input"),
    ] {
        session!(case, plan, worker, session);
        let artifacts = left_at(&session.directory.join(run), &[("crash-1", "the input")]);
        let (kept, removed) = (artifacts.join("crash-1"), artifacts.join("crash-2"));
        std::fs::hard_link(&kept, &removed).unwrap();
        let (link, gone, mut change) = (kept.clone(), removed, true);
        let observe = move |step| {
            if step != Step::Stat || gone.exists() || !std::mem::take(&mut change) {
                return;
            }
            let file = std::fs::OpenOptions::new().write(true).open(&link).unwrap();
            file.write_all_at(bytes.as_bytes(), at).unwrap();
            file.set_modified(std::time::SystemTime::UNIX_EPOCH)
                .unwrap();
        };
        let filed = crate::store::fixture::observed(observe, || filed(&session, &artifacts));
        assert_eq!(filed.unwrap().key, "libfuzzer: crash", "{run}");
        assert_eq!(names(&artifacts), ["crash-1"], "{run}");
        assert_eq!(std::fs::read(&kept).unwrap(), left.as_bytes(), "{run}");
        let stored = plan.root.join("failures").join(id("libfuzzer: crash"));
        assert_eq!(std::fs::read(stored.join("input")).unwrap(), b"the input");
    }
}

fn probe_written(probe: &Path) -> PathBuf {
    std::fs::write(probe, b"tick").unwrap();
    probe.to_owned()
}

#[test]
fn a_repair_that_found_no_list_reads_the_list_its_append_opens() {
    use crate::step::Step;
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    filed(&session, &left(&session, "w0", &files)).unwrap();
    let list = plan.root.join("findings.jsonl");
    let line = std::fs::read(&list).unwrap();
    std::fs::remove_file(&list).unwrap();
    let (at, taken, mut write) = (list.clone(), line.clone(), true);
    let observe = move |step| {
        if step == Step::Sync && std::mem::take(&mut write) {
            std::fs::write(&at, &taken).unwrap();
        }
    };
    let mut keys = BTreeMap::new();
    crate::store::fixture::observed(observe, || repaired(session.root, &mut keys)).unwrap();
    assert_eq!(std::fs::read(&list).unwrap(), line);
    std::fs::remove_file(&list).unwrap();
    repaired(session.root, &mut keys).unwrap();
    assert_eq!(std::fs::read(&list).unwrap(), line);
}

#[test]
fn a_repeat_admitted_behind_a_wait_checks_its_captures_again() {
    session!(case, plan, worker, session);
    let files = [
        ("first-failure.claim", "a claim\n"),
        ("first-failure.input", "i"),
    ];
    let artifacts = left(&session, "w0", &files);
    let pending = (plan.root.clone(), "pending".to_owned());
    {
        let mut filing = session.filing.lock().unwrap();
        let keys = (1..KEYS).map(|key| (format!("key {key}"), 1));
        filing.record.keys.extend(keys);
        filing.storing.insert(pending.clone());
    }
    let (step, steps) = std::sync::mpsc::channel();
    let (ack, acks) = std::sync::mpsc::channel();
    let mut paused = true;
    let observe = move |_| {
        if paused {
            step.send(()).unwrap();
            paused = acks.recv().unwrap();
        }
    };
    let held = std::thread::scope(|scope| {
        let (session, artifacts, pending) = (&session, &artifacts, &pending);
        scope.spawn(move || {
            while steps.recv().is_ok() {
                let capturing = session.filing.try_lock().is_ok();
                if capturing {
                    ack.send(true).unwrap();
                    continue;
                }
                replaced(artifacts, &[("first-failure.claim", "a longer claim\n")]);
                ack.send(false).unwrap();
                let mut filing = session.filing.lock().unwrap();
                recorded_at(&session.plan.root, "a claim");
                filing.storing.remove(pending);
                session.stored.notify_all();
                break;
            }
        });
        crate::store::fixture::observed(observe, || filed(session, artifacts))
    });
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("first-failure.claim")),
        "{held:?}"
    );
    assert_eq!(count(&plan.root, "a claim"), None);
    assert_eq!(names(&artifacts), files.map(|(file, _)| file));
}

#[test]
fn a_repeat_admitted_with_no_wait_checks_its_captures_and_its_directory_again() {
    session!(case, plan, worker, session);
    recorded_at(&plan.root, "a claim");
    for (name, claim, key, displaced, reason) in [
        ("w0", "a claim\n", "a claim", false, "first-failure.claim"),
        ("w1", "a claim\n", "a claim", true, "left its name"),
        ("w4", "a claim\n", "a claim", false, "crash-1"),
        ("w2", "b claim\n", OTHER, false, "first-failure.claim"),
        ("w3", "b claim\n", OTHER, true, "left its name"),
    ] {
        if name == "w2" {
            recorded_at(&plan.root, OTHER);
            let full = (0..KEYS).map(|key| (format!("key {key}"), 1));
            session.filing.lock().unwrap().record.keys.extend(full);
        }
        let files = [
            ("crash-1", "i"),
            ("first-failure.claim", claim),
            ("first-failure.input", "i"),
        ];
        let changed = match reason {
            "crash-1" => ("crash-1", "jj"),
            _ => ("first-failure.claim", "a longer claim\n"),
        };
        let artifacts = left(&session, name, &files);
        let aside = artifacts.with_extension("aside");
        let (step, steps) = std::sync::mpsc::channel();
        let (ack, acks) = std::sync::mpsc::channel();
        let mut paused = true;
        let observe = move |_| {
            if paused {
                step.send(()).unwrap();
                paused = acks.recv().unwrap();
            }
        };
        let held = std::thread::scope(|scope| {
            let (session, artifacts, aside) = (&session, &artifacts, &aside);
            scope.spawn(move || {
                while steps.recv().is_ok() {
                    if session.filing.try_lock().is_ok() {
                        ack.send(true).unwrap();
                        continue;
                    }
                    if displaced {
                        std::fs::rename(artifacts, aside).unwrap();
                        std::fs::create_dir(artifacts).unwrap();
                    } else {
                        replaced(artifacts, &[changed]);
                    }
                    ack.send(false).unwrap();
                    break;
                }
            });
            crate::store::fixture::observed(observe, || filed(session, artifacts))
        });
        assert!(
            matches!(&held, Err(Error::Held(text)) if text.contains(reason)),
            "{name}: {held:?}"
        );
        assert_eq!(count(&plan.root, key), None, "{name}");
        let kept = if displaced { &aside } else { &artifacts };
        assert_eq!(names(kept), files.map(|(file, _)| file), "{name}");
        let filing = session.filing.lock().unwrap();
        for staged in [claim.trim_end(), key] {
            let staged = (plan.root.clone(), staged.to_owned());
            assert!(!filing.storing.contains(&staged), "{name}: {staged:?}");
        }
    }
}

#[test]
fn a_record_without_its_newline_catches_no_control() {
    let case = Case::new();
    let base = control(&case.root);
    let listed = id(PLANTED);
    std::fs::create_dir_all(case.root.join("control/failures").join(&listed)).unwrap();
    let list = case.root.join("control/findings.jsonl");
    let filed = Filed {
        key: PLANTED.into(),
        rerun: Some("reproduced"),
        cut: false,
        kept: false,
    };
    std::fs::write(&list, format!("{{\"id\":\"{listed}\"}}\n")).unwrap();
    let bare = caught(&base, &filed);
    assert!(
        matches!(&bare, Err(Error::Held(reason)) if reason.contains("is no record")),
        "a row beside a directory with no record catches no control: {bare:?}"
    );
    recorded_at(&case.root.join("control"), PLANTED);
    let row = judged_as(&case.root, "reproduced");
    std::fs::write(&list, row.trim_end()).unwrap();
    assert!(!caught(&base, &filed).unwrap());
    std::fs::write(&list, row).unwrap();
    assert!(caught(&base, &filed).unwrap());
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_artifact_directory_replaced_under_its_worker_is_held_unfiled() {
    let _processes = processes();
    let host = Delegation::new("artifacts-replaced-worker");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.seconds = 30;
    let replaced = "mv \"$artifacts\" \"$artifacts.aside\"\nmkdir \"$artifacts\"\n\
                    printf 'a claim\\n' > \"$artifacts/first-failure.claim\"\nexit 1";
    let fuzz = format!("case $artifacts in */w0) {replaced};; esac\n{PASSING}");
    let worker = worker_with(&case, "replaced.sh", &fuzz, COPYING, "exit 1");
    crate::sys::block_interruptions().unwrap();
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let held = session.fuzzed(&host.root()).map(|ran| ran.ending);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("w0 is another directory")),
        "{held:?}"
    );
    assert!(findings(&plan.root).is_empty());
    assert!(read(&plan.root).unwrap().unwrap().keys.is_empty());
    assert!(!plan.root.join("failures").exists());
    assert!(plan.root.join("runs/0/w0.aside").is_dir());
    let last = read(&plan.root).unwrap().unwrap().last.unwrap();
    assert_eq!((last.run, last.refused), (0, vec!["w0".to_owned()]));
    drop(session);
    started(&plan, &worker, PEN, &locked).unwrap();
    assert!(findings(&plan.root).is_empty());
    assert_eq!(names(&plan.root.join("runs/0/w0")), ["first-failure.claim"]);
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_artifact_directory_removed_and_made_again_is_held_whatever_inode_it_takes() {
    let _processes = processes();
    let again = "first=$(stat -c %i \"$artifacts\")\nturns=0\n\
                 while [ $turns -lt 512 ]; do\n\
                 rmdir \"$artifacts\"\nmkdir \"$artifacts\"\nturns=$((turns + 1))\n\
                 [ \"$(stat -c %i \"$artifacts\")\" = \"$first\" ] && break\n\
                 done\necho $turns > \"$artifacts.turns\"";
    let fuzz = format!("case $artifacts in */w0) {again}\nexit 1;; esac\n{PASSING}");
    let merge = format!("{again}\n{COPYING}");
    crate::sys::block_interruptions().unwrap();
    let mut passed = Vec::new();
    for (name, fuzz, merge, seconds) in
        [("w0", &*fuzz, COPYING, 30), ("merge", PASSING, &*merge, 1)]
    {
        let host = Delegation::new(&format!("artifacts-again-{name}"));
        let case = Case::new();
        let mut plan = plan(&case, 1);
        plan.seconds = seconds;
        let worker = worker_with(&case, "again.sh", fuzz, merge, "exit 1");
        let locked = claim(&plan.root).unwrap();
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        let held = session.fuzzed(&host.root()).map(|ran| ran.ending);
        let turns = plan.root.join(format!("runs/0/{name}.turns"));
        let turns = std::fs::read_to_string(turns).unwrap();
        let refusal = format!("{name} is another directory");
        let refused = matches!(&held, Err(Error::Held(reason)) if reason.contains(&refusal));
        let unfiled = findings(&plan.root).is_empty() && !plan.root.join("failures").exists();
        let last = read(&plan.root).unwrap().unwrap().last.unwrap();
        let stored = last.refused == [name];
        if !(refused && unfiled && stored && turns == "512\n") {
            passed.push(format!(
                "{name}: {turns:?} turns, unfiled {unfiled}, stored {stored}, {held:?}"
            ));
        }
    }
    assert!(passed.is_empty(), "{passed:#?}");
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_artifact_directory_replaced_under_a_process_that_exits_0_is_held() {
    let _processes = processes();
    let replaced = "mv \"$artifacts\" \"$artifacts.aside\"\nmkdir \"$artifacts\"";
    let refused = |held: &Result<String, Error>, name: &str| {
        let reason = format!("{name} is another directory");
        matches!(held, Err(Error::Held(text)) if text.contains(&reason))
    };
    crate::sys::block_interruptions().unwrap();
    {
        let host = Delegation::new("artifacts-zero-worker");
        let case = Case::new();
        let plan = plan(&case, 1);
        let fuzz = format!("case $artifacts in */w0) {replaced};; esac\n{PASSING}");
        let worker = worker_with(&case, "zero.sh", &fuzz, COPYING, "exit 1");
        let locked = claim(&plan.root).unwrap();
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        let held = session
            .fuzzed(&host.root())
            .map(|ran| ran.ending.to_owned());
        assert!(refused(&held, "w0"), "the worker: {held:?}");
        assert!(plan.root.join("runs/0/w0.aside").is_dir());
        assert!(!plan.root.join("runs/0/merge").exists());
    }
    {
        let host = Delegation::new("artifacts-zero-control");
        let case = Case::new();
        let plan = plan(&case, 1);
        let locked = claim(&plan.root).unwrap();
        let single = format!("echo '{REPORT}' >&2\n{replaced}\nexit 0");
        let (held, _) = controlled(&case, &plan, &host, "zero.sh", &single, &locked);
        let held = held.map(|control| format!("{control:?}"));
        assert!(refused(&held, "w"), "the control: {held:?}");
        assert_eq!(controls(&plan.root), (0, 0, false));
    }
    let host = Delegation::new("artifacts-zero-rerun");
    let case = Case::new();
    let plan = plan(&case, 1);
    let single = format!("{replaced}\nexit 0");
    let worker = worker_with(&case, "worker.sh", PASSING, COPYING, &single);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let artifacts = left(&session, "w0", &[("first-failure.input", "the input")]);
    let (run, arguments) = (session.held_run().unwrap(), ["--fuzz".into()]);
    let failure = Failure::new("campaign", &arguments, &run, OsStr::new("w0")).unwrap();
    let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
    let slot = std::sync::Mutex::new(None);
    let (base, origin) = (session.base(), session.origin());
    let held = session.intake(&base, &origin, &failure, Some((&pen, &slot)));
    drop(slot);
    let pen = Arc::into_inner(pen).expect("the case holds the pen alone");
    pen.remove().unwrap();
    let held = held.map(|filed| format!("{filed:?}"));
    assert!(refused(&held, "rerun"), "the rerun: {held:?}");
    let key = &digest_key("the input");
    assert!(!plan.root.join("failures").join(id(key)).exists());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, key), None);
    assert_eq!(names(&artifacts), ["first-failure.input"]);
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_artifact_directory_replaced_under_its_rerun_is_held_with_no_verdict() {
    let _processes = processes();
    let host = Delegation::new("artifacts-replaced-rerun");
    let case = Case::new();
    let plan = plan(&case, 1);
    let single = "mv \"$artifacts\" \"$artifacts.aside\"\nmkdir \"$artifacts\"\nexit 1";
    let worker = worker_with(&case, "worker.sh", PASSING, COPYING, single);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let artifacts = left(&session, "w0", &[("first-failure.input", "the input")]);
    let (run, arguments) = (session.held_run().unwrap(), ["--fuzz".into()]);
    let failure = Failure::new("campaign", &arguments, &run, OsStr::new("w0")).unwrap();
    let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
    let slot = std::sync::Mutex::new(None);
    let (base, origin) = (session.base(), session.origin());
    let held = session.intake(&base, &origin, &failure, Some((&pen, &slot)));
    drop(slot);
    let pen = Arc::into_inner(pen).expect("the case holds the pen alone");
    pen.remove().unwrap();
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("rerun is another directory")),
        "{held:?}"
    );
    let key = &digest_key("the input");
    let staged = plan.root.join("failures").join(id(key) + ".tmp");
    assert!(staged.join("rerun.aside").is_dir());
    assert!(!plan.root.join("failures").join(id(key)).exists());
    assert!(findings(&plan.root).is_empty());
    assert_eq!(count(&plan.root, key), None);
    assert_eq!(names(&artifacts), ["first-failure.input"]);
}
