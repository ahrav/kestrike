use std::cell::Cell;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::*;
use crate::environ::{give, set};
use crate::json::parse;
use crate::kani::evidence::Evidence;
use crate::paths::tests::Scratch;

const DECLARATION: &str = r#"{"kani": "0.68.0", "package": "kestrike",
 "cbmc": ["--max-field-sensitivity-array-size", "128"], "batch_budget": {"pr": 2, "scheduled": 2},
 "weights": {}, "sources": ["crates/kestrike/src/a.rs"], "singles": {"m::a": 1, "m::b": 1, "m::c": 1},
 "families": {}, "unreachable": {}, "checks": {"m::a": 4, "m::b": 4, "m::c": 4},
 "compared": ["m::a", "m::b", "m::c"], "argument_only": {},
 "pr": ["m::a"]}"#;
const LOCK: &str = "[[package]]\nname = \"kestrike\"\n";

/// `declared_in` writes a declaration of three harnesses under `top`: the `pr` profile runs `m::a` as
/// one batch, and the `scheduled` profile runs `m::a m::b` and `m::c` as two.
fn declared_in(top: &Path) -> Declaration {
    for (path, text) in [
        (super::super::EXPECTED, DECLARATION),
        (super::super::VERUS, r#"{"tests": {}}"#),
        (super::super::INVENTORY, r#"{"rows": []}"#),
    ] {
        let path = top.join(path);
        fs::create_dir_all(path.parent().expect("a declared file has a directory")).expect("mkdir");
        fs::write(path, text).expect("the declaration is written");
    }
    declaration(top).expect("the declaration loads")
}

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn command(harnesses: &[&str], jobs: &str) -> Vec<String> {
    let mut argv = names(&["cargo", "kani", "-p", "kestrike", "--lib", "--exact"]);
    for harness in harnesses {
        argv.extend(names(&["--harness", harness]));
    }
    argv.extend(names(&[
        "-j",
        jobs,
        "--output-format",
        "terse",
        "--target-dir",
        "target",
    ]));
    argv.extend(names(&["-Z", "unstable-options", "--cbmc-args"]));
    argv.extend(names(&["--max-field-sensitivity-array-size", "128"]));
    argv
}

fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> (Code, String) {
    match result {
        Err(Error::Refusal(refusal)) => (refusal.code(), refusal.reason().to_owned()),
        other => panic!("the call refuses, not {other:?}"),
    }
}

fn failed(reason: &str) -> (Code, String) {
    (Code::ToolFailure, reason.to_owned())
}

fn json(text: &str) -> Value {
    parse(text).expect("the case's JSON parses")
}

fn record(changes: &str) -> Value {
    let mut run = json(
        r#"{"invocation": "abc", "profile": "scheduled", "count": 2, "workers": 2, "cap": null,
        "total": 1800, "clock": 100.0, "runs": [
          {"index": 1, "harnesses": ["m::a", "m::b"], "digests": {}, "start": 2.5, "end": 5.0},
          {"index": 2, "harnesses": ["m::c"], "digests": {}, "start": 7.5, "end": 10.0}],
        "timeout": null, "complete": true}"#,
    );
    let (Value::Object(object), Value::Object(changes)) = (&mut run, json(changes)) else {
        panic!("both are objects");
    };
    for (key, value) in changes.into_members() {
        object.insert(key, value);
    }
    run
}

fn checked(changes: &str) -> (Code, String) {
    refused(check_record(&record(changes), 2))
}

#[test]
fn a_record_the_lane_writes_passes_its_check() {
    check_record(&record("{}"), 2).expect("a complete record of two batches passes");
    check_record(&record(r#"{"cap": 2, "complete": false, "timeout": 2}"#), 2)
        .expect("a bound at the worker count and a timeout at the last batch pass");
}

#[test]
fn a_record_without_an_invocation_is_refused() {
    let reason = failed("kani-run.json names no invocation");
    assert_eq!(checked(r#"{"invocation": ""}"#), reason);
    assert_eq!(checked(r#"{"invocation": 1}"#), reason);
    assert_eq!(refused(check_record(&json("[]"), 2)), reason);
}

#[test]
fn a_record_of_another_batch_count_is_refused() {
    assert_eq!(
        checked(r#"{"count": 3}"#),
        failed("kani-run.json records 3 batches; the scheduled profile declares 2")
    );
    assert_eq!(
        checked(r#"{"count": true, "profile": null}"#),
        failed("kani-run.json records True batches; the None profile declares 2")
    );
}

#[test]
fn a_worker_count_outside_two_to_the_bound_is_refused() {
    for workers in ["1", "1000000", "2.0"] {
        assert_eq!(
            checked(&format!(r#"{{"workers": {workers}}}"#)),
            failed(&format!(
                "kani-run.json records workers {workers}, where the lane records a count of 2 to 999999"
            ))
        );
    }
}

#[test]
fn a_total_that_is_no_positive_integer_is_refused() {
    assert_eq!(
        checked(r#"{"total": "1800"}"#),
        failed(
            "kani-run.json records total '1800', where the lane records a positive count of seconds"
        )
    );
    assert_eq!(
        checked(r#"{"total": 0}"#),
        failed("kani-run.json records total 0, where the lane records a positive count of seconds")
    );
}

#[test]
fn a_worker_bound_below_the_worker_count_is_refused() {
    assert_eq!(
        checked(r#"{"cap": 1}"#),
        failed("kani-run.json records the worker bound 1 beside 2 workers")
    );
    assert_eq!(
        checked(r#"{"cap": "4"}"#),
        failed("kani-run.json records the worker bound '4' beside 2 workers")
    );
}

#[test]
fn a_clock_sample_that_is_no_finite_float_is_refused() {
    for (clock, shown) in [("5", "5"), ("NaN", "nan"), ("-1.0", "-1.0")] {
        assert_eq!(
            checked(&format!(r#"{{"clock": {clock}}}"#)),
            failed(&format!(
                "kani-run.json records the clock sample {shown}, where the lane records a finite, \
                 non-negative float"
            ))
        );
    }
}

#[test]
fn a_record_without_a_list_of_batch_objects_is_refused() {
    let reason = failed("kani-run.json records no list of batches");
    assert_eq!(checked(r#"{"runs": [1]}"#), reason);
    assert_eq!(checked(r#"{"runs": {}}"#), reason);
    assert_eq!(
        checked(
            r#"{"complete": false, "runs": [{"index": 1, "harnesses": [], "digests": {},
            "start": 2.5, "end": 5.0}, 1]}"#
        ),
        reason
    );
    check_record(&record(r#"{"complete": false, "runs": []}"#), 2)
        .expect("an empty list of batches passes");
}

#[test]
fn batches_out_of_order_or_past_the_count_are_refused() {
    assert_eq!(
        checked(r#"{"runs": [{"index": 2}], "complete": false}"#),
        failed(
            "kani-run.json records the batches [2], where the lane records 1 to at most 2 in order"
        )
    );
    assert_eq!(
        checked(r#"{"runs": [{"index": true}, {}], "complete": false}"#),
        failed(
            "kani-run.json records the batches [True, None], where the lane records 1 to at most 2 in order"
        )
    );
    assert_eq!(
        checked(r#"{"runs": [{"index": 1}, {"index": 2}, {"index": 3}]}"#),
        failed(
            "kani-run.json records the batches [1, 2, 3], where the lane records 1 to at most 2 in order"
        )
    );
}

#[test]
fn a_batch_without_its_lists_is_refused() {
    assert_eq!(
        checked(r#"{"runs": [{"index": 1, "harnesses": {}, "digests": {}}], "complete": false}"#),
        failed("kani-run.json records batch 1 without its harness list and file digests")
    );
    assert_eq!(
        checked(r#"{"runs": [{"index": 1, "harnesses": [], "digests": []}], "complete": false}"#),
        failed("kani-run.json records batch 1 without its harness list and file digests")
    );
}
#[test]
fn a_batch_whose_start_or_end_is_no_ordered_instant_is_refused() {
    assert_eq!(
        checked(
            r#"{"runs": [{"index": 1, "harnesses": [], "digests": {}, "start": 2.0, "end": 1.0}], "complete": false}"#
        ),
        failed("kani-run.json records batch 1 from 2.0 to 1.0 s")
    );
    assert_eq!(
        checked(
            r#"{"runs": [{"index": 1, "harnesses": [], "digests": {}, "start": 0}], "complete": false}"#
        ),
        failed("kani-run.json records batch 1 from 0 to None s")
    );
}

#[test]
fn a_start_past_the_last_whole_second_of_the_total_is_refused() {
    let run = |start: &str| {
        record(&format!(
            r#"{{"total": 3, "complete": false, "runs": [{{"index": 1, "harnesses": [], "digests": {{}},
            "start": {start}, "end": 9.0}}]}}"#
        ))
    };
    check_record(&run("2.0"), 2).expect("a start one second before the total passes");
    assert_eq!(
        refused(check_record(&run("2.001"), 2)),
        failed(
            "kani-run.json records batch 1 from 2.001 s, where the total of 3 s leaves no whole second: \
             the lane records the timeout at that batch"
        )
    );
}

#[test]
fn a_start_before_the_last_batch_ended_is_refused() {
    let run = |start: &str| {
        record(&format!(
            r#"{{"runs": [{{"index": 1, "harnesses": [], "digests": {{}}, "start": 2.5, "end": 5.0}},
            {{"index": 2, "harnesses": [], "digests": {{}}, "start": {start}, "end": 10.0}}]}}"#
        ))
    };
    check_record(&run("5.0"), 2).expect("a start at the last end passes");
    assert_eq!(
        refused(check_record(&run("4.999"), 2)),
        failed("kani-run.json records batch 2 from 4.999 s, before batch 1 ended at 5.0 s")
    );
}

#[test]
fn a_timeout_other_than_the_last_or_next_batch_is_refused() {
    for (timeout, shown) in [("1", "1"), ("3", "3"), ("true", "True"), ("2.0", "2.0")] {
        assert_eq!(
            checked(&format!(r#"{{"timeout": {timeout}, "complete": false}}"#)),
            failed(&format!(
                "kani-run.json records the timeout {shown}, where the lane records the last or the next \
                 batch of 2"
            ))
        );
    }
    check_record(&record(r#"{"timeout": 2, "complete": false}"#), 2)
        .expect("the timeout at the last recorded batch passes");
}

#[test]
fn a_completion_flag_that_is_no_boolean_is_refused() {
    assert_eq!(
        checked(r#"{"complete": 1}"#),
        failed("kani-run.json records the completion flag 1, where the lane records true or false")
    );
    assert_eq!(
        refused(check_record(&record_without("complete"), 2)),
        failed(
            "kani-run.json records the completion flag None, where the lane records true or false"
        )
    );
}

fn record_without(key: &str) -> Value {
    let mut run = record("{}");
    if let Value::Object(object) = &mut run {
        object.remove(key);
    }
    run
}

#[test]
fn a_completion_without_every_batch_or_beside_a_timeout_is_refused() {
    let reason =
        failed("kani-run.json is marked complete without its 2 batches or beside a timeout");
    assert_eq!(
        checked(
            r#"{"runs": [{"index": 1, "harnesses": [], "digests": {}, "start": 0.0, "end": 1.0}]}"#
        ),
        reason
    );
    assert_eq!(checked(r#"{"timeout": 2}"#), reason);
}

#[test]
fn the_run_of_another_profile_or_without_a_record_is_refused() {
    let scratch = Scratch::new("kani-run-profile");
    let evidence = &scratch.0;
    assert_eq!(
        refused(check_run(&Evidence::new(evidence), "scheduled", 2)),
        failed("the evidence holds no run record kani-run.json")
    );
    fs::write(evidence.join(RUN_RECORD), r#"{"profile": "pr"}"#).expect("the record is written");
    assert_eq!(
        refused(check_run(&Evidence::new(evidence), "scheduled", 2)),
        failed("kani-run.json records a run of the 'pr' profile, not 'scheduled'")
    );
    let text = crate::json::indented(&record("{}")).expect("the record writes");
    fs::write(evidence.join(RUN_RECORD), text).expect("the record is written");
    let read = check_run(&Evidence::new(evidence), "scheduled", 2).expect("the record passes");
    assert!(equal(&read, &record("{}")), "{read:?}");
}

fn stop(timeout: &str, codes: &[Option<u64>]) -> Result<Option<Refusal>, Error> {
    check_stop(
        &json(&format!(r#"{{"timeout": {timeout}, "total": 1800}}"#)),
        codes,
        "scheduled",
        2,
    )
}

fn incomplete(reason: &str) -> Option<Refusal> {
    Some(Refusal::with_completion(
        Code::Incomplete,
        reason.to_owned(),
        "timeout",
    ))
}

#[test]
fn a_run_the_lane_did_not_stop_has_no_stop() {
    assert_eq!(stop("null", &[Some(0), Some(1)]).expect("no stop"), None);
    assert_eq!(stop("null", &[Some(0), None]).expect("no stop"), None);
}

#[test]
fn an_exit_of_124_at_the_last_batch_with_its_timeout_is_an_interrupted_run() {
    assert_eq!(
        stop("2", &[Some(0), Some(124)]).expect("the stop passes"),
        incomplete("the scheduled run was interrupted (exit 124) (batch 2 of 2)")
    );
}

#[test]
fn an_exit_of_130_or_143_at_the_last_batch_without_a_timeout_is_an_interrupted_run() {
    for code in [130, 143] {
        assert_eq!(
            stop("null", &[Some(code)]).expect("the stop passes"),
            incomplete(&format!(
                "the scheduled run was interrupted (exit {code}) (batch 1 of 2)"
            ))
        );
    }
}

#[test]
fn a_timeout_at_the_batch_after_the_last_is_a_total_that_ran_out() {
    assert_eq!(
        stop("2", &[Some(0)]).expect("the stop passes"),
        incomplete("the scheduled run's total of 1800 s ran out at batch 2 of 2")
    );
}

#[test]
fn an_interrupt_before_the_last_recorded_batch_is_refused() {
    assert_eq!(
        refused(stop("null", &[Some(143), Some(0)])),
        failed(
            "batch 1 exited 143, after which the lane stops, and kani-run.json records 1 batches after it"
        )
    );
}

#[test]
fn an_exit_of_124_without_its_timeout_or_an_interrupt_beside_one_is_refused() {
    let tail = "; the lane records the timeout at a batch that exits 124 and none at one that exits 130 or 143";
    assert_eq!(
        refused(stop("null", &[Some(0), Some(124)])),
        failed(&format!(
            "kani-run.json records the timeout None beside batch 2's exit 124{tail}"
        ))
    );
    assert_eq!(
        refused(stop("2", &[Some(0), Some(130)])),
        failed(&format!(
            "kani-run.json records the timeout 2 beside batch 2's exit 130{tail}"
        ))
    );
}

#[test]
fn a_timeout_at_a_recorded_batch_that_exited_otherwise_than_124_is_refused() {
    for (code, shown) in [(Some(0), "0"), (None, "None")] {
        assert_eq!(
            refused(stop("2", &[Some(0), code])),
            failed(&format!(
                "kani-run.json records the timeout at batch 2, which exited {shown}; the lane records the \
                 timeout at a recorded batch only when that batch exits 124"
            ))
        );
    }
}

#[test]
fn a_record_without_a_timeout_member_is_malformed() {
    let result = check_stop(&json("{}"), &[], "scheduled", 2);
    assert!(
        matches!(&result, Err(Error::Key(key)) if key == "'timeout'"),
        "{result:?}"
    );
}

#[test]
fn the_command_is_the_batchs_one_terse_parallel_run() {
    let scratch = Scratch::new("kani-run-command");
    let expected = declared_in(&scratch.0);
    let harnesses = names(&["m::a", "m::b"]);
    assert_eq!(
        expected_command(&expected, &harnesses, &command(&["m::a", "m::b"], "2")),
        Ok(2)
    );
    assert_eq!(
        expected_command(&expected, &harnesses, &command(&["m::a", "m::b"], "999999")),
        Ok(999_999)
    );
    let refusal = |argv: &[String]| {
        Refusal::new(
            Code::ToolFailure,
            format!(
                "the lane ran {}..., not cargo kani -p kestrike --lib --exact with the batch's 2 harnesses, -j N \
                 for N of 2 or more, --output-format terse, --target-dir DIR, -Z unstable-options and \
                 --cbmc-args --max-field-sensitivity-array-size 128",
                texts(
                    argv.iter()
                        .take(9)
                        .map(|argument| Text::from(argument.as_str()))
                )
            ),
        )
    };
    for jobs in ["1", "1234567", "02x", ""] {
        let argv = command(&["m::a", "m::b"], jobs);
        assert_eq!(
            expected_command(&expected, &harnesses, &argv),
            Err(refusal(&argv)),
            "{jobs}"
        );
    }
    let mut extra = command(&["m::a", "m::b"], "2");
    extra.push("--extra".to_owned());
    let reversed = command(&["m::b", "m::a"], "2");
    let short = command(&["m::a", "m::b"], "2")[..10].to_vec();
    let valid = command(&["m::a", "m::b"], "2");
    let z = valid
        .iter()
        .position(|word| word == "-Z")
        .expect("the command holds -Z");
    let mut flagged = valid.clone();
    flagged.insert(z, "--no-unwinding-checks".to_owned());
    let mut sized = valid.clone();
    *sized.last_mut().expect("the command has a last word") = "256".to_owned();
    let mut passed = valid.clone();
    passed.insert(valid.len() - 2, "--no-assertions".to_owned());
    let untailed = valid[..valid.len() - 5].to_vec();
    let unsized_tail = valid[..valid.len() - 2].to_vec();
    let inexact: Vec<String> = valid
        .iter()
        .filter(|word| *word != "--exact")
        .cloned()
        .collect();
    let every_target: Vec<String> = valid
        .iter()
        .filter(|word| *word != "--lib")
        .cloned()
        .collect();
    for argv in [
        extra,
        reversed,
        short,
        flagged,
        sized,
        passed,
        untailed,
        unsized_tail,
        inexact,
        every_target,
    ] {
        assert_eq!(
            expected_command(&expected, &harnesses, &argv),
            Err(refusal(&argv))
        );
    }
    assert_eq!(
        refusal(&command(&["m::a"], "1"))
            .reason()
            .split("...")
            .next(),
        Some(
            "the lane ran ['cargo', 'kani', '-p', 'kestrike', '--lib', '--exact', '--harness', 'm::a', '-j']"
        )
    );
    let mut unnamed = expected.clone();
    unnamed.package = Some(json("5"));
    let numbered: Vec<String> = valid
        .iter()
        .map(|word| if word == "kestrike" { "5" } else { word })
        .map(str::to_owned)
        .collect();
    let found = expected_command(&unnamed, &harnesses, &numbered).expect_err("5 is no string");
    assert!(
        found
            .reason()
            .contains("..., not cargo kani -p 5 --lib --exact with the batch's 2 harnesses"),
        "{found:?}"
    );
}
const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

fn provenance(changes: &str, batch: &str) -> Result<(), Error> {
    let scratch = Scratch::new("kani-run-provenance");
    fs::write(scratch.0.join("Cargo.lock"), LOCK).expect("the lock is written");
    let lock = hexdigest(LOCK.as_bytes());
    let run = json(
        &format!(
            r#"{{"revision": "{REVISION}", "clean": true, "lock": "{lock}", "runs": [{{"index": 1,
            "revision": "{REVISION}", "clean": true, "lock": "{lock}"}}]}}"#
        )
        .replace("\"runs\"", &format!("{changes} \"runs\""))
        .replace("}]", &format!("{batch}}}]")),
    );
    check_provenance(&Evidence::new(&scratch.0), &run, Some(REVISION))
}

#[test]
fn a_record_of_the_judged_revision_clean_tree_and_lock_passes() {
    provenance("", "").expect("the record matches its evidence");
}

#[test]
fn a_judged_revision_that_is_no_commit_object_id_is_refused() {
    let scratch = Scratch::new("kani-run-revision");
    fs::write(scratch.0.join("Cargo.lock"), LOCK).expect("the lock is written");
    let run = json("{}");
    for (revision, shown) in [
        (None, "None"),
        (Some("HEAD"), "'HEAD'"),
        (
            Some(&"G".repeat(40)[..]),
            &format!("'{}'", "G".repeat(40))[..],
        ),
    ] {
        assert_eq!(
            refused(check_provenance(&Evidence::new(&scratch.0), &run, revision)),
            failed(&format!(
                "the judged revision {shown} is no commit object id; a judgment binds a resolved revision"
            ))
        );
    }
}

#[test]
fn a_record_of_another_revision_tree_or_lock_is_refused() {
    let other = "f".repeat(40);
    assert_eq!(
        refused(provenance(&format!(r#""revision": "{other}","#), "")),
        failed(&format!(
            "kani-run.json records revision '{other}', not the judged '{REVISION}'"
        ))
    );
    assert_eq!(
        refused(provenance(r#""clean": 1,"#, "")),
        failed(&format!(
            "kani-run.json records a tree whose tracked files differed from revision {REVISION}"
        ))
    );
    assert_eq!(
        refused(provenance(r#""lock": null,"#, "")),
        failed("kani-run.json records another Cargo.lock than the evidence's")
    );
}

#[test]
fn a_batch_of_another_revision_tree_or_lock_is_refused() {
    let tail = format!("; the run began at {REVISION} on a clean tree");
    assert_eq!(
        refused(provenance("", r#", "revision": null"#)),
        failed(&format!(
            "kani-run.json records batch 1 at revision None on a clean tree{tail}"
        ))
    );
    assert_eq!(
        refused(provenance("", r#", "clean": false"#)),
        failed(&format!(
            "kani-run.json records batch 1 at revision '{REVISION}' on a changed tree{tail}"
        ))
    );
    assert_eq!(
        refused(provenance("", r#", "lock": "0""#)),
        failed("kani-run.json records batch 1 against another Cargo.lock than the evidence's")
    );
}

fn batch_files_in(present: &[&[u8]], count: usize, recorded: usize) -> Result<(), Error> {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("kani-run-files");
    for name in present {
        fs::write(scratch.0.join(std::ffi::OsStr::from_bytes(name)), "")
            .expect("the file is written");
    }
    fs::write(scratch.0.join("kani-run.json"), "").expect("the record is written");
    check_batch_files(
        &Evidence::new(&scratch.0)
            .names()
            .expect("the directory is listed"),
        "scheduled",
        &batch_files(count)[..recorded],
    )
}

#[test]
fn the_batch_files_of_the_recorded_batches_pass() {
    let first: [&[u8]; 3] = [b"kani-1.argv", b"kani-1.txt", b"kani-1.exit"];
    batch_files_in(&first, 2, 1).expect("the first batch's files pass");
    batch_files_in(&[], 2, 0).expect("a run that recorded no batch holds no batch file");
}

#[test]
fn missing_and_stray_batch_files_are_refused() {
    let present: [&[u8]; 4] = [
        b"kani-1.argv",
        b"kani-1.txt",
        b"kani.exit",
        b"kani-\xff.txt",
    ];
    assert_eq!(
        refused(batch_files_in(&present, 2, 1)),
        failed(
            "the scheduled run's batch files differ from its 1 recorded batches: missing ['kani-1.exit'], \
             stray ['kani-\\udcff.txt', 'kani.exit']"
        )
    );
    assert_eq!(
        refused(batch_files_in(&[b"kani-3.txt"], 2, 0)),
        failed(
            "the scheduled run's batch files differ from its 0 recorded batches: missing [], stray ['kani-3.txt']"
        )
    );
}

#[test]
fn a_profile_with_none_of_its_batch_files_has_no_recorded_run() {
    let present: [&[u8]; 2] = [b"kani.txt", b"notes.txt"];
    assert_eq!(
        refused(batch_files_in(&present, 2, 2)),
        failed("the scheduled profile has no recorded run; stray ['kani.txt']")
    );
}
struct Batch {
    scratch: Scratch,
    expected: Declaration,
    files: BatchFiles,
}

impl Batch {
    fn new(argv: &[u8], txt: &[u8], exit: &[u8]) -> Self {
        let scratch = Scratch::new("kani-run-batch");
        let expected = declared_in(&scratch.0);
        let files = batch_files(2).remove(0);
        for (name, data) in files.names().into_iter().zip([argv, txt, exit]) {
            fs::write(scratch.0.join(name), data).expect("the batch file is written");
        }
        Self {
            scratch,
            expected,
            files,
        }
    }

    fn entry(&self, harnesses: &str) -> Value {
        let mut digests = Object::new();
        for (kind, name) in KINDS.iter().zip(self.files.names()) {
            let data = fs::read(self.scratch.0.join(name)).expect("the batch file reads");
            digests.insert(*kind, Value::String(Text::from(hexdigest(&data))));
        }
        let mut entry = Object::new();
        entry.insert("digests", Value::Object(digests));
        entry.insert("harnesses", json(harnesses));
        Value::Object(entry)
    }

    fn read(&self, entry: &Value, workers: &str) -> Result<(u64, String), Error> {
        read_batch(
            &Evidence::new(&self.scratch.0),
            &self.expected,
            &names(&["m::a", "m::b"]),
            &self.files,
            entry,
            &json(workers),
        )
    }
}

fn argv_bytes(jobs: &str) -> Vec<u8> {
    let mut text = command(&["m::a", "m::b"], jobs).join("\r\n");
    text.push('\n');
    text.into_bytes()
}

const HARNESSES: &str = r#"["m::a", "m::b"]"#;

#[test]
fn a_batch_whose_files_match_their_digests_gives_its_exit_code_and_text() {
    let batch = Batch::new(&argv_bytes("4"), b"out \xff\n", b" 124\r\n");
    assert_eq!(
        batch
            .read(&batch.entry(HARNESSES), "4")
            .expect("the batch reads"),
        (124, "out \u{fffd}\n".to_owned())
    );
    let evidence = Evidence::new(&batch.scratch.0);
    let entry = batch.entry(HARNESSES);
    read_batch(
        &evidence,
        &batch.expected,
        &names(&["m::a", "m::b"]),
        &batch.files,
        &entry,
        &json("4"),
    )
    .expect("the batch reads");
    for (kind, name) in KINDS.iter().zip(batch.files.names()) {
        let Entry::Digest { sha256 } = &*evidence.entry(OsStr::new(name)).expect("reads") else {
            panic!("the evidence keeps the digest of {name} alone");
        };
        assert_eq!(
            Some(&Value::String(Text::from(sha256.as_str()))),
            lookup(member(&entry, "digests").expect("digests"), kind).expect("a digest")
        );
    }
}

#[test]
fn a_batch_file_that_differs_from_its_digest_is_refused() {
    let batch = Batch::new(&argv_bytes("4"), b"out\n", b"0\n");
    let entry = batch.entry(HARNESSES);
    fs::write(batch.scratch.0.join("kani-1.txt"), "changed\n").expect("the output changes");
    assert_eq!(
        refused(batch.read(&entry, "4")),
        failed("the files of kani-1 differ from the digests kani-run.json records for its batch")
    );
}

#[test]
fn a_command_that_is_no_utf8_is_refused() {
    let batch = Batch::new(b"cargo\n\xff\n", b"out\n", b"0\n");
    assert_eq!(
        refused(batch.read(&batch.entry(HARNESSES), "4")),
        failed(
            "kani-1.argv is not UTF-8: 'utf-8' codec can't decode byte 0xff in position 6: invalid start byte"
        )
    );
}

#[test]
fn a_batch_run_of_another_command_is_refused() {
    let batch = Batch::new(b"cargo\nkani\n", b"out\n", b"0\n");
    assert_eq!(
        refused(batch.read(&batch.entry(HARNESSES), "4")),
        failed(
            "the lane ran ['cargo', 'kani']..., not cargo kani -p kestrike --lib --exact with the batch's 2 \
             harnesses, -j N for N of 2 or more, --output-format terse, --target-dir DIR, -Z \
             unstable-options and --cbmc-args --max-field-sensitivity-array-size 128"
        )
    );
}

#[test]
fn a_batch_run_at_another_worker_count_than_the_record_is_refused() {
    let batch = Batch::new(&argv_bytes("4"), b"out\n", b"0\n");
    assert_eq!(
        refused(batch.read(&batch.entry(HARNESSES), "3")),
        failed("the batch ran -j 4; kani-run.json records 3 workers")
    );
    batch
        .read(&batch.entry(HARNESSES), "4.0")
        .expect("a worker count equal as a number passes");
}

#[test]
fn a_recorded_harness_list_other_than_the_batchs_is_refused() {
    let batch = Batch::new(&argv_bytes("4"), b"out\n", b"0\n");
    assert_eq!(
        refused(batch.read(&batch.entry(r#"["m::b", "m::a"]"#), "4")),
        failed("kani-run.json records another harness list for the batch than the declaration's")
    );
}

#[test]
fn an_exit_file_of_other_than_one_to_three_digits_is_refused() {
    for (exit, shown) in [
        (&b"1234\n"[..], "b'1234\\n'"),
        (b"", "b''"),
        (
            b"x'\x00\\0123456789012345678",
            "b\"x'\\x00\\\\0123456789012345\"",
        ),
    ] {
        let batch = Batch::new(&argv_bytes("4"), b"out\n", exit);
        assert_eq!(
            refused(batch.read(&batch.entry(HARNESSES), "4")),
            failed(&format!(
                "the run records no exit code in kani-1.exit: {shown}"
            ))
        );
    }
}
fn isolated() -> Environ {
    let mut environ: Environ = std::env::vars_os()
        .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_"))
        .collect();
    set(&mut environ, "GIT_CONFIG_GLOBAL", "/dev/null".into());
    set(&mut environ, "GIT_CONFIG_NOSYSTEM", "1".into());
    set(&mut environ, "GIT_TEMPLATE_DIR", OsString::new());
    environ
}

fn git_in(root: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    command.arg("-C").arg(root);
    command.args([
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.hooksPath=/dev/null",
    ]);
    command.args([
        "-c",
        "user.name=case",
        "-c",
        "user.email=case@example.invalid",
    ]);
    command.args(args).env_clear().stdin(Stdio::null());
    give(&mut command, &isolated());
    let output = command.output().expect("git starts");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("git prints UTF-8")
}

/// `repository` makes a scratch repository whose one commit holds `a.txt` and `files`, and returns it
/// with the commit's object id.
fn repository(label: &str, files: &[(&str, &str)]) -> (Scratch, String) {
    let scratch = Scratch::new(label);
    let root = scratch.0.join("repo");
    fs::create_dir(&root).expect("the repository's directory is made");
    git_in(&root, &["init", "-q"]);
    fs::write(root.join("a.txt"), "a\n").expect("a.txt is written");
    for (path, text) in files {
        fs::write(root.join(path), text).expect("the file is written");
    }
    git_in(&root, &["add", "."]);
    git_in(&root, &["commit", "-qm", "a"]);
    let revision = git_in(&root, &["rev-parse", "HEAD"]).trim().to_owned();
    (scratch, revision)
}

fn root(scratch: &Scratch) -> PathBuf {
    scratch.0.join("repo")
}

fn sampler(environ: &Environ) -> Git<'_> {
    Git {
        environ,
        limit: GIT_SECONDS,
    }
}

#[test]
fn a_tree_whose_tracked_files_show_their_commit_is_clean() {
    let (scratch, revision) = repository("kani-run-clean", &[]);
    let root = root(&scratch);
    refresh_in(&root, &sampler(&isolated())).expect("the refresh runs");
    fs::write(root.join("untracked.txt"), "u\n").expect("an untracked file is written");
    assert_eq!(
        tree_state_in(&root, &sampler(&isolated())).expect("the tree samples"),
        (Some(revision), true)
    );
}

#[test]
fn a_tracked_edit_makes_the_tree_changed() {
    let (scratch, revision) = repository("kani-run-edit", &[]);
    let root = root(&scratch);
    fs::write(root.join("a.txt"), "edited\n").expect("a.txt is edited");
    assert_eq!(
        tree_state_in(&root, &sampler(&isolated())).expect("the tree samples"),
        (Some(revision.clone()), false)
    );
    fs::write(root.join("a.txt"), "a\n").expect("a.txt is restored");
    assert_eq!(
        tree_state_in(&root, &sampler(&isolated())).expect("the tree samples"),
        (Some(revision), true)
    );
}

#[test]
fn a_skip_worktree_flag_makes_the_tree_changed() {
    let (scratch, revision) = repository("kani-run-flag", &[]);
    let root = root(&scratch);
    git_in(&root, &["update-index", "--skip-worktree", "a.txt"]);
    assert_eq!(
        tree_state_in(&root, &sampler(&isolated())).expect("the tree samples"),
        (Some(revision.clone()), false)
    );
    git_in(&root, &["update-index", "--no-skip-worktree", "a.txt"]);
    assert_eq!(
        tree_state_in(&root, &sampler(&isolated())).expect("the tree samples"),
        (Some(revision), true)
    );
}

fn cloned(scratch: &Scratch) -> String {
    let clone = scratch.0.join("clone");
    let second = clone.to_str().expect("a UTF-8 scratch path").to_owned();
    git_in(&root(scratch), &["clone", "-q", ".", &second]);
    second
}

const STATUS: [&str; 4] = [
    "--no-optional-locks",
    "status",
    "--porcelain",
    "--untracked-files=no",
];

#[test]
fn the_sample_reads_the_files_under_the_top_whatever_tree_core_worktree_names() {
    let (scratch, revision) = repository("kani-run-second", &[]);
    let root = root(&scratch);
    let second = cloned(&scratch);
    git_in(&root, &["config", "core.worktree", &second]);
    fs::write(root.join("a.txt"), "edited\n").expect("a.txt is edited");
    assert_eq!(git_in(&root, &STATUS), "");
    let environ = isolated();
    refresh_in(&root, &sampler(&environ)).expect("the refresh runs");
    let sampled = || tree_state_in(&root, &sampler(&environ)).expect("the tree samples");
    assert_eq!(sampled(), (Some(revision.clone()), false));
    fs::write(root.join("a.txt"), "a\n").expect("a.txt is restored");
    fs::write(Path::new(&second).join("a.txt"), "edited\n").expect("the clone is edited");
    assert_eq!(git_in(&root, &STATUS), " M a.txt\n");
    assert_eq!(sampled(), (Some(revision.clone()), true));
    let above = scratch.0.to_str().expect("a UTF-8 scratch path");
    git_in(&root, &["config", "core.worktree", above]);
    assert_eq!(git_in(&root, &STATUS), " D a.txt\n");
    assert_eq!(sampled(), (Some(revision), true));
}

#[test]
fn the_sample_reads_the_files_under_the_top_whatever_tree_git_work_tree_names() {
    let (scratch, revision) = repository("kani-run-variable", &[]);
    let root = root(&scratch);
    let second = cloned(&scratch);
    fs::write(root.join("a.txt"), "edited\n").expect("a.txt is edited");
    let named = [&["--work-tree", second.as_str()][..], &STATUS].concat();
    assert_eq!(git_in(&root, &named), "");
    let mut environ = isolated();
    set(&mut environ, "GIT_WORK_TREE", second.into());
    assert_eq!(
        tree_state_in(&root, &sampler(&environ)).expect("the tree samples"),
        (Some(revision), false)
    );
}

#[test]
fn the_sample_reads_the_top_s_repository_under_the_repository_variables_of_another() {
    let (scratch, revision) = repository("kani-run-foreign", &[]);
    let root = root(&scratch);
    let second = cloned(&scratch);
    let clone = Path::new(&second);
    fs::write(clone.join("b.txt"), "b\n").expect("b.txt is written");
    git_in(clone, &["add", "."]);
    git_in(clone, &["commit", "-qm", "b"]);
    assert_ne!(git_in(clone, &["rev-parse", "HEAD"]).trim(), revision);
    let mut environ = isolated();
    set(&mut environ, "GIT_DIR", clone.join(".git").into());
    set(
        &mut environ,
        "GIT_INDEX_FILE",
        clone.join(".git/index").into(),
    );
    let git = sampler(&environ);
    assert_eq!(
        tree_state_in(&root, &git).expect("the tree samples"),
        (Some(revision.clone()), true)
    );
    assert_eq!(
        git_revision_in(&root, &git).expect("the lookup runs"),
        Some(revision)
    );
}

/// `git --work-tree=. status` reports a clean tree because `below/a.txt` matches the parent
/// repository's tracked `a.txt`.
#[test]
fn a_top_below_its_repository_s_top_level_samples_no_revision_and_leaves_the_index_above_it() {
    let (scratch, revision) = repository("kani-run-below", &[]);
    let root = root(&scratch);
    let below = root.join("below");
    fs::create_dir(&below).expect("the directory below is made");
    fs::write(below.join("a.txt"), "a\n").expect("the copy is written");
    let pinned = [&["--work-tree=."][..], &STATUS].concat();
    assert_eq!(git_in(&below, &pinned), "");
    assert_eq!(git_in(&below, &["rev-parse", "HEAD"]).trim(), revision);
    let before = set_back(&root);
    let environ = isolated();
    let git = sampler(&environ);
    refresh_in(&below, &git).expect("the refresh runs");
    assert_eq!(
        tree_state_in(&below, &git).expect("the tree samples"),
        (None, false)
    );
    assert_eq!(
        git_revision_in(&below, &git).expect("the lookup runs"),
        None
    );
    assert_eq!(stamp(&root), before);
}

#[test]
fn begin_records_a_changed_tree_for_an_edit_that_core_worktree_hides_behind_a_clean_clone() {
    let lane = Lane::new("kani-run-begin-second");
    let top = lane.top();
    let second = cloned(&lane.scratch);
    git_in(&top, &["config", "core.worktree", &second]);
    fs::write(top.join("a.txt"), "edited\n").expect("a.txt is edited");
    assert_eq!(git_in(&top, &STATUS), "");
    lane.begin("1800");
    let run = lane.run();
    assert_eq!(member(&run, "clean").expect("clean"), &Value::Bool(false));
    let revision = &lane.revision;
    assert_eq!(
        refused(check_provenance(
            &Evidence::new(&lane.evidence()),
            &run,
            Some(revision)
        )),
        failed(&format!(
            "kani-run.json records a tree whose tracked files differed from revision {revision}"
        ))
    );
}

#[test]
fn a_checkout_on_an_unborn_branch_samples_no_revision() {
    let scratch = Scratch::new("kani-run-unborn");
    let root = root(&scratch);
    fs::create_dir(&root).expect("the repository's directory is made");
    git_in(&root, &["init", "-q"]);
    git_in(&root, &["symbolic-ref", "HEAD"]);
    assert_eq!(
        git_revision_in(&root, &sampler(&isolated())).expect("the lookup runs"),
        None
    );
    assert_eq!(
        tree_state_in(&root, &sampler(&isolated())).expect("the tree samples"),
        (None, false)
    );
}
/// `Ticks` reads 100.0 s on its monotonic clock and 2.5 s more at each later read.
struct Ticks(Cell<f64>);

impl Clock for Ticks {
    fn monotonic(&self) -> io::Result<f64> {
        let now = self.0.get();
        self.0.set(now + 2.5);
        Ok(now)
    }

    fn time(&self) -> io::Result<f64> {
        Ok(1_700_000_000.25)
    }

    fn invocation(&self) -> io::Result<String> {
        Ok("0123456789abcdef0123456789abcdef".to_owned())
    }
}

struct Lane {
    scratch: Scratch,
    revision: String,
    clock: Ticks,
}

impl Lane {
    fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let top = scratch.0.join("repo");
        fs::create_dir(&top).expect("the checkout's directory is made");
        declared_in(&top);
        fs::write(top.join("Cargo.lock"), LOCK).expect("the lock is written");
        fs::write(top.join("a.txt"), "a\n").expect("a.txt is written");
        git_in(&top, &["init", "-q"]);
        git_in(&top, &["add", "."]);
        git_in(&top, &["commit", "-qm", "declaration"]);
        let revision = git_in(&top, &["rev-parse", "HEAD"]).trim().to_owned();
        fs::create_dir(scratch.0.join("evidence")).expect("the evidence directory is made");
        fs::write(scratch.0.join("evidence/Cargo.lock"), LOCK).expect("the lock is copied");
        Self {
            scratch,
            revision,
            clock: Ticks(Cell::new(100.0)),
        }
    }

    fn top(&self) -> PathBuf {
        self.scratch.0.join("repo")
    }

    fn evidence(&self) -> PathBuf {
        self.scratch.0.join("evidence")
    }

    fn act(&self, action: &str, options: &[(&str, &str)]) -> Result<String, Error> {
        let option = |name: &str| {
            options
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| *value)
        };
        let evidence = self.evidence();
        let record = Record {
            action: Action::parse(action).expect("the case names an action"),
            profile: option("profile"),
            evidence: &evidence,
            workers: option("workers"),
            cap: option("cap"),
            total: option("total"),
            index: option("index"),
            start: option("start"),
        };
        let mut out = Vec::new();
        record_in(&self.top(), &record, &self.clock, &mut out, &isolated())?;
        Ok(String::from_utf8(out).expect("the printed line is UTF-8"))
    }

    fn run(&self) -> Value {
        json(&fs::read_to_string(self.evidence().join(RUN_RECORD)).expect("the record reads"))
    }

    fn refused(&self, action: &str, options: &[(&str, &str)], reason: &str) {
        let before = fs::read(self.evidence().join(RUN_RECORD)).ok();
        assert_eq!(
            refused(self.act(action, options)),
            failed(reason),
            "{action} {options:?}"
        );
        assert_eq!(
            fs::read(self.evidence().join(RUN_RECORD)).ok(),
            before,
            "{action} {options:?}"
        );
    }

    fn begin(&self, total: &str) {
        self.act(
            "begin",
            &[
                ("profile", "scheduled"),
                ("workers", "2"),
                ("cap", "4"),
                ("total", total),
            ],
        )
        .expect("begin records the run");
    }

    /// `batch` writes batch `index`'s files with `exit` as its exit file, as the lane does after the
    /// batch's child exits, and records the batch at the start `remaining` prints.
    fn batch(&self, index: usize, exit: &str) -> Result<String, Error> {
        let printed = self.act("remaining", &[]).expect("remaining prints");
        let start = printed
            .split_whitespace()
            .nth(1)
            .expect("remaining prints the seconds")
            .to_owned();
        let harnesses: &[&str] = if index == 1 {
            &["m::a", "m::b"]
        } else {
            &["m::c"]
        };
        let files = &batch_files(2)[index - 1];
        let evidence = self.evidence();
        fs::write(
            evidence.join(&files.argv),
            command(harnesses, "2").join("\n") + "\n",
        )
        .expect("argv");
        fs::write(evidence.join(&files.txt), "out\n").expect("txt");
        fs::write(evidence.join(&files.exit), exit).expect("exit");
        let index = index.to_string();
        self.act("batch", &[("index", &index), ("start", &start)])
    }
}
#[test]
fn the_record_follows_the_lane_batch_by_batch_and_the_judge_reads_it() {
    let lane = Lane::new("kani-run-lane");
    lane.begin("1800");
    let lock = hexdigest(LOCK.as_bytes());
    let begun = json(&format!(
        r#"{{"invocation": "0123456789abcdef0123456789abcdef", "profile": "scheduled",
        "revision": "{}", "clean": true, "lock": "{lock}", "workers": 2, "cap": 4, "total": 1800,
        "started": 1700000000.25, "clock": 100.0, "count": 2, "runs": [], "timeout": null,
        "complete": false}}"#,
        lane.revision
    ));
    assert!(equal(&lane.run(), &begun), "{:?}", lane.run());
    assert_eq!(
        lane.act("remaining", &[]).expect("remaining prints"),
        "1797 2.500\n"
    );
    lane.batch(1, "0\n").expect("batch 1 is recorded");
    lane.batch(2, "0\n").expect("batch 2 is recorded");
    lane.act("complete", &[]).expect("the run completes");
    let run = lane.run();
    let entries = listed(member(&run, "runs").expect("runs"), "runs")
        .expect("a list")
        .into_owned();
    let spans: Vec<(Value, Value, Value, Value)> = entries
        .iter()
        .map(|entry| {
            let get = |key| member(entry, key).expect("an entry member").clone();
            (get("index"), get("harnesses"), get("start"), get("end"))
        })
        .collect();
    assert_eq!(
        spans,
        [
            (
                json("1"),
                json(r#"["m::a", "m::b"]"#),
                json("5.0"),
                json("7.5")
            ),
            (json("2"), json(r#"["m::c"]"#), json("10.0"), json("12.5")),
        ]
    );
    assert_eq!(
        member(&run, "complete").expect("complete"),
        &Value::Bool(true)
    );
    let evidence = lane.evidence();
    assert_eq!(
        check_run(&Evidence::new(&evidence), "scheduled", 2).expect("the judge reads the record"),
        run
    );
    check_provenance(&Evidence::new(&evidence), &run, Some(&lane.revision))
        .expect("the provenance matches");
    let files = batch_files(2);
    let names = Evidence::new(&evidence).names();
    check_batch_files(
        &names.expect("the directory is listed"),
        "scheduled",
        &files,
    )
    .expect("the batch files match");
    let expected = declaration(&lane.top()).expect("the declaration loads");
    let planned = batches(&expected, Some("scheduled")).expect("the profile cuts");
    let codes: Vec<Option<u64>> = entries
        .iter()
        .enumerate()
        .map(|(at, entry)| {
            let workers = member(&run, "workers").expect("workers");
            Some(
                read_batch(
                    &Evidence::new(&evidence),
                    &expected,
                    &planned[at],
                    &files[at],
                    entry,
                    workers,
                )
                .expect("read")
                .0,
            )
        })
        .collect();
    assert_eq!(
        check_stop(&run, &codes, "scheduled", 2).expect("no stop"),
        None
    );
}

#[test]
fn remaining_prints_no_fewer_than_zero_seconds() {
    let lane = Lane::new("kani-run-remaining");
    lane.begin("2");
    assert_eq!(
        lane.act("remaining", &[]).expect("remaining prints"),
        "0 2.500\n"
    );
}

#[test]
fn a_batch_out_of_order_is_refused() {
    let lane = Lane::new("kani-run-order");
    lane.begin("1800");
    lane.refused(
        "batch",
        &[("index", "2"), ("start", "0")],
        "record batch --index 2 does not follow the 0 recorded of 2 batches",
    );
    lane.act("batch", &[("index", "1"), ("start", "0")])
        .expect("batch 1 follows");
}

#[test]
fn a_batch_or_timeout_after_a_timeout_or_a_completion_is_refused() {
    let lane = Lane::new("kani-run-after");
    lane.begin("1800");
    lane.act("timeout", &[("index", "1")])
        .expect("the total ran out before batch 1");
    lane.refused(
        "batch",
        &[("index", "1"), ("start", "0")],
        "record batch --index 1 does not follow the 0 recorded of 2 batches beside a recorded timeout",
    );
    let lane = Lane::new("kani-run-complete");
    lane.begin("1800");
    lane.batch(1, "0\n").expect("batch 1 is recorded");
    lane.batch(2, "0\n").expect("batch 2 is recorded");
    lane.act("complete", &[]).expect("the run completes");
    lane.refused(
        "timeout",
        &[("index", "2")],
        "record timeout --index 2 does not follow the 2 recorded of 2 batches of a complete run",
    );
}
#[test]
fn a_timeout_at_a_recorded_batch_that_exited_otherwise_than_124_is_refused_at_record() {
    let lane = Lane::new("kani-run-timeout");
    lane.begin("1800");
    lane.batch(1, "0\n").expect("batch 1 is recorded");
    lane.refused(
        "timeout",
        &[("index", "1")],
        "kani-run.json records the timeout at batch 1, which exited 0; the lane records the timeout at a \
         recorded batch only when that batch exits 124",
    );
    lane.act("timeout", &[("index", "2")])
        .expect("the timeout at the next batch is recorded");
}

#[test]
fn a_batch_after_an_exit_of_124_is_refused() {
    let lane = Lane::new("kani-run-stopped");
    lane.begin("1800");
    lane.batch(1, "124\n")
        .expect("batch 1 is recorded before its timeout");
    let path = lane.evidence().join(RUN_RECORD);
    let before = fs::read(&path).expect("the stopped record reads");
    assert_eq!(
        refused(lane.batch(2, "0\n")),
        failed(
            "batch 1 exited 124, after which the lane stops, and kani-run.json records 1 batches after it"
        )
    );
    assert_eq!(fs::read(&path).expect("the record still reads"), before);
}

#[test]
fn a_completion_between_an_exit_of_124_and_its_timeout_is_refused() {
    let lane = Lane::new("kani-run-between");
    lane.begin("1800");
    lane.batch(1, "124\n")
        .expect("batch 1 is recorded before its timeout");
    lane.refused(
        "complete",
        &[],
        "kani-run.json records the timeout None beside batch 1's exit 124; the lane records the timeout \
         at a batch that exits 124 and none at one that exits 130 or 143",
    );
    lane.act("timeout", &[("index", "1")])
        .expect("the timeout at batch 1 is recorded");
    lane.act("complete", &[])
        .expect("the stopped run completes");
    assert_eq!(
        member(&lane.run(), "complete").expect("complete"),
        &Value::Bool(false)
    );
}

#[test]
fn a_start_later_than_the_clock_is_refused() {
    let lane = Lane::new("kani-run-start");
    lane.begin("1800");
    lane.refused(
        "batch",
        &[("index", "1"), ("start", "1e9")],
        "record batch --start 1e9 is later than the 2.5 s since begin",
    );
    lane.act("batch", &[("index", "1"), ("start", "5.0")])
        .expect("a start at the clock passes");
}

#[test]
fn a_clock_sample_later_than_the_hosts_is_refused() {
    let lane = Lane::new("kani-run-clock");
    lane.begin("1800");
    let mut run = lane.run();
    if let Value::Object(object) = &mut run {
        object.insert("clock", Value::Float(1e300));
    }
    let text = crate::json::indented(&run).expect("the record writes");
    fs::write(lane.evidence().join(RUN_RECORD), text).expect("the record is written");
    for action in ["remaining", "complete"] {
        lane.refused(
            action,
            &[],
            "kani-run.json records the clock sample 1e+300, which is later than this host's monotonic clock",
        );
    }
}

#[test]
fn a_malformed_option_is_refused_and_writes_no_record() {
    let lane = Lane::new("kani-run-options");
    for (options, reason) in [
        (
            &[("workers", "1"), ("total", "1800")][..],
            "record needs --workers of 2 to 999999: '1'",
        ),
        (
            &[("workers", "\u{ff11}"), ("total", "1800")],
            "record needs --workers of 2 to 999999: '\u{ff11}'",
        ),
        (
            &[("workers", "2"), ("total", "1e400")],
            "record needs --total as a number: '1e400'",
        ),
        (
            &[("workers", "2"), ("total", "0")],
            "record needs --total of at least 1: '0'",
        ),
        (
            &[("workers", "2")],
            "record needs --total as a number: None",
        ),
        (
            &[("workers", "3"), ("cap", "2"), ("total", "9")],
            "record needs --cap of at least 3: '2'",
        ),
    ] {
        let mut options = options.to_vec();
        options.push(("profile", "scheduled"));
        lane.refused("begin", &options, reason);
        assert!(!lane.evidence().join(RUN_RECORD).exists());
    }
    lane.begin("1800");
    for (options, reason) in [
        (
            &[("index", "True"), ("start", "0")][..],
            "record needs --index as a number: 'True'",
        ),
        (
            &[("index", "0"), ("start", "0")],
            "record needs --index of at least 1: '0'",
        ),
        (
            &[("index", "\u{0660}"), ("start", "0")],
            "record needs --index of at least 1: '\u{0660}'",
        ),
        (
            &[("index", "1"), ("start", "nan")],
            "record needs --start as a finite number: 'nan'",
        ),
        (
            &[("index", "1"), ("start", "-1")],
            "record needs --start of at least 0: '-1'",
        ),
        (
            &[("index", "1"), ("start", "x")],
            "record needs --start as a number: 'x'",
        ),
        (
            &[("index", "1"), ("start", "5__0")],
            "record needs --start as a number: '5__0'",
        ),
    ] {
        lane.refused("batch", options, reason);
    }
}

#[test]
fn a_record_of_an_undeclared_profile_is_refused() {
    let lane = Lane::new("kani-run-undeclared");
    fs::write(
        lane.evidence().join(RUN_RECORD),
        r#"{"profile": "nightly"}"#,
    )
    .expect("written");
    lane.refused(
        "remaining",
        &[],
        "kani-run.json is not a run record the lane began",
    );
}

#[test]
fn a_record_with_a_non_finite_member_is_not_written() {
    let scratch = Scratch::new("kani-run-write");
    let result = write_run(&scratch.0, &record(r#"{"started": NaN}"#));
    assert!(
        matches!(&result, Err(Error::Value(text)) if text.contains("not JSON compliant")),
        "{result:?}"
    );
    assert!(!scratch.0.join(RUN_RECORD).exists());
    write_run(&scratch.0, &record("{}")).expect("a finite record is written");
    assert!(scratch.0.join(RUN_RECORD).exists());
}

/// `stand_in` writes `text` as an executable `git` into a new directory of mode 0700 under `scratch`
/// and returns an environment whose `PATH` names that directory alone.
fn stand_in(scratch: &Scratch, text: &str) -> (PathBuf, Environ) {
    use std::os::unix::fs::DirBuilderExt;
    let bin = scratch.0.join("bin");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&bin)
        .expect("the stand-in's directory is new");
    crate::fixtures::tests::script(&bin.join("git"), text);
    let environ = vec![(OsString::from("PATH"), bin.clone().into_os_string())];
    (bin, environ)
}

/// When the stand-in's `sleep 30` exceeds the 3 s limit, the refusal names the Git command and its
/// arguments, and the call returns within 20 seconds with the child already reaped. The capture stops
/// the child. When the stand-in runs `sleep 0`, `refresh_in` returns `()`, `tree_state_in` returns
/// `(None, false)` and `git_revision_in` returns `None`, all inside `Ok`.
#[test]
fn a_git_child_past_its_limit_is_refused_and_reaped() {
    use std::time::{Duration, Instant};
    let scratch = Scratch::new("kani-run-git-limit");
    let (bin, environ) = stand_in(
        &scratch,
        "#!/bin/sh\necho $$ > \"${0%/*}/pid\"\nexec /usr/bin/sleep \"$(/usr/bin/cat \"${0%/*}/length\")\"\n",
    );
    let git = Git {
        environ: &environ,
        limit: Duration::from_secs(3),
    };
    let top = scratch.0.as_path();
    let words = [
        "config --type=bool --get core.trustctime",
        "status --porcelain=v2 --branch --no-ahead-behind --untracked-files=no",
        "rev-parse --verify --quiet HEAD^{commit}",
    ];
    fs::write(bin.join("length"), "30").expect("the length is written");
    for (row, words) in words.iter().enumerate() {
        let _ = fs::remove_file(bin.join("pid"));
        let began = Instant::now();
        let result = match row {
            0 => refresh_in(top, &git).map(|()| None),
            1 => tree_state_in(top, &git).map(|(revision, _)| revision),
            _ => git_revision_in(top, &git),
        };
        assert_eq!(
            refused(result),
            failed(&format!("git {words} did not end within 3 seconds"))
        );
        assert!(began.elapsed() < Duration::from_secs(20), "{words}");
        let pid = fs::read_to_string(bin.join("pid"))
            .unwrap_or_else(|error| panic!("the stand-in for {words} started: {error}"));
        let pid: u32 = pid.trim().parse().expect("the stand-in writes its id");
        assert_eq!(
            crate::process::held(pid).expect("the kernel answers"),
            crate::process::Held::Gone,
            "{words}"
        );
    }
    fs::write(bin.join("length"), "0").expect("the length is written");
    let git = Git {
        environ: &environ,
        limit: GIT_SECONDS,
    };
    refresh_in(top, &git).expect("a prompt refresh passes");
    assert_eq!(
        tree_state_in(top, &git).expect("a prompt sample passes"),
        (None, false)
    );
    assert_eq!(
        git_revision_in(top, &git).expect("a prompt lookup passes"),
        None
    );
}

#[test]
fn a_revision_lookup_that_exits_otherwise_than_0_gives_no_revision() {
    let scratch = Scratch::new("kani-run-git-exit");
    let (bin, environ) = stand_in(
        &scratch,
        &format!("#!/bin/sh\necho {REVISION}\nexit \"$(/usr/bin/cat \"${{0%/*}}/code\")\"\n"),
    );
    let git = sampler(&environ);
    fs::write(bin.join("code"), "1").expect("the code is written");
    assert_eq!(
        git_revision_in(&scratch.0, &git).expect("the lookup runs"),
        None
    );
    fs::write(bin.join("code"), "0").expect("the code is written");
    assert_eq!(
        git_revision_in(&scratch.0, &git).expect("the lookup runs"),
        Some(REVISION.to_owned())
    );
}

#[test]
fn byte_lines_end_at_each_line_feed_carriage_return_and_pair() {
    assert_eq!(
        byte_lines(b"a\rb\r\nc\n\rd"),
        [&b"a"[..], b"b", b"c", b"", b"d"]
    );
}

#[test]
fn the_host_invocation_is_a_version_4_uuid_in_hex() {
    let invocation = HostClock
        .invocation()
        .expect("the kernel gives random bytes");
    assert_eq!(invocation.len(), 32, "{invocation}");
    assert!(
        invocation
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{invocation}"
    );
    assert_eq!(&invocation[12..13], "4", "{invocation}");
    assert!(
        matches!(&invocation[16..17], "8" | "9" | "a" | "b"),
        "{invocation}"
    );
}

/// The test allows `HostClock.monotonic` to fall up to 1 µs outside the interval between two
/// `CLOCK_MONOTONIC` readings and requires `HostClock.time` to differ from the wall clock by less than
/// 60 seconds. Comparing each reading with its reference detects a clock swap.
#[test]
fn the_host_clocks_read_the_monotonic_and_the_wall_clock() {
    use crate::hardware_host::{Clocks, System};
    let before = System.monotonic_ns().expect("the clock reads") as f64 / 1e9;
    let reading = HostClock.monotonic().expect("the monotonic clock reads");
    let after = System.monotonic_ns().expect("the clock reads") as f64 / 1e9;
    assert!(
        before <= reading + 1e-6 && reading <= after + 1e-6,
        "{before} {reading} {after}"
    );
    let wall = HostClock.time().expect("the wall clock reads");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the wall clock is past the epoch")
        .as_secs_f64();
    assert!((now - wall).abs() < 60.0, "{wall} {now}");
}

/// `Trickle` gives `bytes` at most three at a time, behind one interrupted read.
struct Trickle {
    bytes: Vec<u8>,
    at: usize,
    interrupted: bool,
}

impl io::Read for Trickle {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if !self.interrupted {
            self.interrupted = true;
            return Err(io::ErrorKind::Interrupted.into());
        }
        let count = buffer.len().min(3).min(self.bytes.len() - self.at);
        buffer[..count].copy_from_slice(&self.bytes[self.at..self.at + count]);
        self.at += count;
        Ok(count)
    }
}

#[test]
fn the_invocation_holds_all_sixteen_bytes_with_the_version_and_variant_bits() {
    let mut source = Trickle {
        bytes: (0..16).collect(),
        at: 0,
        interrupted: false,
    };
    assert_eq!(
        uuid_from(&mut source).expect("sixteen bytes read"),
        "000102030405460788090a0b0c0d0e0f"
    );
    let mut short = Trickle {
        bytes: (0..15).collect(),
        at: 0,
        interrupted: false,
    };
    let error = uuid_from(&mut short).expect_err("fifteen bytes are too few");
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
}

#[test]
fn a_nanosecond_count_converts_to_seconds_within_the_range_of_an_i64() {
    for (nanoseconds, seconds) in [
        (1_800_000_000_000_000_000, 1_800_000_000.0),
        (3_000_000_000, 3.0),
        (1_500_000_001, 1_500_000_001.0 / 1e9),
        (i64::MAX as u64, i64::MAX as f64 / 1e9),
    ] {
        assert_eq!(
            monotonic_seconds(nanoseconds).expect("the count converts"),
            seconds,
            "{nanoseconds}"
        );
    }
    let error = monotonic_seconds(i64::MAX as u64 + 1).expect_err("the count passes an i64");
    assert_eq!(
        error.to_string(),
        "the clock reads more nanoseconds than an i64 holds"
    );
}

#[test]
fn each_action_parses_from_its_word_and_no_other_text_parses() {
    let words: Vec<&str> = Action::ALL.iter().map(|action| action.word()).collect();
    assert_eq!(words, super::super::ACTIONS);
    for action in Action::ALL {
        assert_eq!(Action::parse(action.word()), Some(action));
    }
    for word in ["", "Begin", "completed", "batch "] {
        assert_eq!(Action::parse(word), None, "{word:?}");
    }
}

#[test]
fn a_start_takes_underscores_between_digits_and_every_decimal_digit_of_unicode_13() {
    for (text, wanted) in [
        ("5_0", 50.0),
        ("0.0_1", 0.01),
        ("1e1_0", 1e10),
        ("\u{661}\u{662}", 12.0),
        ("\u{660}.\u{665}", 0.5),
        (" 2.5\n", 2.5),
    ] {
        assert_eq!(
            seconds(Some(text), "--start").expect("the start converts"),
            wanted,
            "{text:?}"
        );
    }
    for text in ["5__0", "_5", "5_", "1_.0", "1._5", "1_e5", "\u{16ac1}"] {
        assert_eq!(
            refused(seconds(Some(text), "--start")),
            failed(&format!(
                "record needs --start as a number: {}",
                Text::from(text).repr()
            )),
            "{text:?}"
        );
    }
}

#[test]
fn a_start_in_arabic_indic_digits_records_the_start_of_its_ascii_spelling() {
    let lane = Lane::new("kani-run-digits");
    lane.begin("1800");
    lane.act("batch", &[("index", "1"), ("start", "\u{660}.\u{665}")])
        .expect("batch 1 is recorded");
    let run = lane.run();
    let entries = listed(member(&run, "runs").expect("runs"), "runs").expect("a list");
    assert_eq!(member(&entries[0], "start").expect("start"), &json("0.5"));
}

#[test]
fn a_batch_start_past_the_total_or_before_the_last_end_leaves_the_record_as_it_was() {
    let lane = Lane::new("kani-run-late-total");
    lane.begin("2");
    lane.refused(
        "batch",
        &[("index", "1"), ("start", "1.5")],
        "kani-run.json records batch 1 from 1.5 s, where the total of 2 s leaves no whole second: the \
         lane records the timeout at that batch",
    );
    let lane = Lane::new("kani-run-late-end");
    lane.begin("1800");
    lane.batch(1, "0\n").expect("batch 1 is recorded");
    lane.refused(
        "batch",
        &[("index", "2"), ("start", "4.999")],
        "kani-run.json records batch 2 from 4.999 s, before batch 1 ended at 5.0 s",
    );
}

#[test]
fn a_batch_after_an_exit_of_130_or_143_leaves_the_record_as_it_was() {
    for code in ["130", "143"] {
        let lane = Lane::new("kani-run-signalled");
        lane.begin("1800");
        lane.batch(1, &format!("{code}\n"))
            .expect("batch 1 is recorded");
        let path = lane.evidence().join(RUN_RECORD);
        let before = fs::read(&path).expect("the record reads");
        assert_eq!(
            refused(lane.batch(2, "0\n")),
            failed(&format!(
                "batch 1 exited {code}, after which the lane stops, and kani-run.json records 1 batches \
                 after it"
            ))
        );
        assert_eq!(fs::read(&path).expect("the record still reads"), before);
    }
}

/// `set_back` dates the index an hour back, so every entry reads as racily clean, and returns the
/// index's bytes and modification time.
fn set_back(root: &Path) -> (Vec<u8>, std::time::SystemTime) {
    let index = root.join(".git/index");
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(&index)
        .expect("the index opens")
        .set_modified(past)
        .expect("the index's time is set");
    stamp(root)
}

fn stamp(root: &Path) -> (Vec<u8>, std::time::SystemTime) {
    let index = root.join(".git/index");
    let time = fs::metadata(&index)
        .and_then(|metadata| metadata.modified())
        .expect("the index's time reads");
    (fs::read(&index).expect("the index reads"), time)
}

#[test]
fn the_refresh_rewrites_the_index_unless_git_skips_the_change_time_or_the_full_stat() {
    let (scratch, _) = repository("kani-run-refresh", &[]);
    let root = root(&scratch);
    let entries = git_in(&root, &["ls-files", "-s", "-z"]);
    let before = set_back(&root);
    refresh_in(&root, &sampler(&isolated())).expect("the refresh runs");
    assert_ne!(stamp(&root).1, before.1, "the refresh rewrites the index");
    assert_eq!(git_in(&root, &["ls-files", "-s", "-z"]), entries);
    for config in [["core.trustctime", "false"], ["core.checkStat", "MINIMAL"]] {
        let (scratch, _) = repository("kani-run-skip", &[]);
        let skipped = scratch.0.join("repo");
        git_in(&skipped, &["config", config[0], config[1]]);
        let before = set_back(&skipped);
        refresh_in(&skipped, &sampler(&isolated())).expect("the refresh runs");
        assert_eq!(stamp(&skipped), before, "{config:?}");
    }
}

/// A tree sample leaves a racily clean index as it was, where a plain `git status` on the same index
/// rewrites it.
#[test]
fn a_tree_sample_leaves_the_index_as_it_was() {
    let (scratch, revision) = repository("kani-run-sample", &[]);
    let root = root(&scratch);
    let before = set_back(&root);
    assert_eq!(
        tree_state_in(&root, &sampler(&isolated())).expect("the tree samples"),
        (Some(revision), true)
    );
    assert_eq!(stamp(&root), before);
    git_in(&root, &["status"]);
    assert_ne!(
        stamp(&root).1,
        before.1,
        "a plain status rewrites the index"
    );
}

#[test]
fn each_batch_records_the_tree_as_it_stands_at_that_batch() {
    let lane = Lane::new("kani-run-tree");
    lane.begin("1800");
    fs::write(lane.top().join("a.txt"), "edited\n").expect("a.txt is edited");
    lane.batch(1, "0\n").expect("batch 1 is recorded");
    fs::write(lane.top().join("a.txt"), "a\n").expect("a.txt is restored");
    lane.batch(2, "0\n").expect("batch 2 is recorded");
    let run = lane.run();
    let entries = listed(member(&run, "runs").expect("runs"), "runs").expect("a list");
    let flags: Vec<&Value> = [&run, &entries[0], &entries[1]]
        .into_iter()
        .map(|value| member(value, "clean").expect("clean"))
        .collect();
    assert_eq!(
        flags,
        [&Value::Bool(true), &Value::Bool(false), &Value::Bool(true)]
    );
    let revision = &lane.revision;
    assert_eq!(
        refused(check_provenance(
            &Evidence::new(&lane.evidence()),
            &run,
            Some(revision)
        )),
        failed(&format!(
            "kani-run.json records batch 1 at revision '{revision}' on a changed tree; the run began at \
             {revision} on a clean tree"
        ))
    );
}
