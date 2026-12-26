//! `restore` bases its decisions on the mark bytes it loads from the sealed copy.

use std::fs;
use std::path::{Path, PathBuf};

use super::after_stop::flip;
use super::plane::CHANGES;
use super::restoring::{digest, dumps};
use super::sealing::{marks_in, parse, window_end};
use super::steps::Step;
use super::stop_run::time;
use super::{Case, member, text_of};
use crate::host_stop_support::{TARGET, set, value};
use kestrike_tools::json::{Text, Value};

fn sealed_abort(label: &str) -> (Case, PathBuf) {
    let mut case = Case::new(label);
    case.faulted(flip("gd2-guardrail-1", "ALARM"), false);
    assert_eq!(case.run(), 1, "{}", case.output());
    let root = case.copy(&[], &[]);
    case.advance_to(window_end().0 + 30.0);
    assert_eq!(case.seal_at(&root), 0, "{}", case.output());
    case.start_target(0);
    (case, root)
}

/// `change` runs once, at the first `lstat` of `injection/collected.json`, the file step `restore`
/// performs before the sealed load.
fn at_the_seals_lookup(case: &Case, root: &Path, change: impl Fn(&Path) + 'static) {
    let (root, mut changed) = (root.to_path_buf(), false);
    case.plant(Box::new(move |_, step| {
        let looked =
            matches!(step, Step::Lstat(path) if path.ends_with("injection/collected.json"));
        if looked && !changed {
            changed = true;
            change(&root);
        }
        None
    }));
}

#[cfg(all(
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_restore_after_the_seal_opens_the_stopped_report_and_the_abort_once_each() {
    use crate::measure::{Opens, held};
    let label = "a restore after the seal";
    let (mut case, root) = sealed_abort("sealed-marks-once");
    let reviewed = case.scratch.0.join("reviewed.json");
    fs::write(&reviewed, dumps(&case.review())).expect("the review is written");
    // Inotify merges adjacent identical events in its queue. Each watch takes a file's close
    // with its open, so one read of the file queues two events.
    let mask = libc::IN_OPEN | libc::IN_CLOSE_NOWRITE;
    let watch = |name: &str| held(label, Opens::of(&root.join("injection").join(name), mask));
    let (Some(mut stopped), Some(mut abort)) = (watch("stopped.json"), watch("abort.json")) else {
        return;
    };
    let calls = case.log().len();
    assert_eq!(
        case.restore_at(&root, Some(&reviewed)),
        0,
        "{}",
        case.output()
    );
    assert_eq!(
        (stopped.taken(), abort.taken()),
        (2, 2),
        "{}",
        case.output()
    );
    let ops = &case.ops()[calls..];
    assert!(
        !ops.is_empty() && !ops.iter().any(|op| CHANGES.contains(&op.as_str())),
        "{ops:?}"
    );
    let restoration = parse(&root.join("injection/restoration.json"));
    assert_eq!(text_of(&restoration, "reviewed_sha256"), digest(&reviewed));
}

#[test]
fn a_restore_after_the_seal_takes_the_marks_that_stand_from_its_load() {
    let (mut case, root) = sealed_abort("sealed-marks-stand");
    let (abort, aside) = (root.join("injection/abort.json"), root.join("abort.json"));
    let sealed = digest(&abort);
    fs::rename(&abort, &aside).expect("the abort is moved aside");
    at_the_seals_lookup(&case, &root, |root| {
        fs::rename(root.join("abort.json"), root.join("injection/abort.json"))
            .expect("the abort is put back");
    });
    let (calls, seen) = (case.log().len(), case.output().len());
    assert_eq!(case.restore_at(&root, None), 2, "{}", case.output());
    let output = case.output();
    let asked = format!(
        "an abort stands: restore needs --reviewed, the operator's record that GD-2's \
         restoration steps were done: a file kept outside the evidence directory that holds, \
         with its reviewer and its time filled in, {{\"abort_sha256\": \"{sealed}\""
    );
    assert!(output[seen..].contains(&asked), "{output}");
    assert_eq!(case.log().len(), calls, "{output}");
    assert!(
        !marks_in(&root).contains(&"restoration.json".to_owned()),
        "{output}"
    );
}

#[test]
fn a_restore_after_the_seal_refuses_a_load_that_holds_neither_mark() {
    let mut case = Case::new("sealed-marks-neither");
    assert_eq!(case.run(), 0, "{}", case.output());
    let root = case.copy(&[], &[]);
    let stopped = root.join("injection/stopped.json");
    let report = fs::read(&stopped).expect("the stopped report reads");
    fs::remove_file(&stopped).expect("the stopped report is removed");
    case.advance_to(window_end().0 + 30.0);
    assert_eq!(case.seal_at(&root), 0, "{}", case.output());
    fs::write(&stopped, report).expect("the stopped report is written again");
    at_the_seals_lookup(&case, &root, |root| {
        fs::remove_file(root.join("injection/stopped.json")).expect("the report is removed");
    });
    case.start_target(0);
    let (calls, seen) = (case.log().len(), case.output().len());
    assert_eq!(case.restore_at(&root, None), 2, "{}", case.output());
    let output = case.output();
    assert!(
        output[seen..].contains("the run ended with neither stopped.json nor abort.json"),
        "{output}"
    );
    assert_eq!(case.log().len(), calls, "{output}");
}

#[test]
fn a_restore_after_the_seal_refuses_a_load_that_holds_a_restoration() {
    let mut case = Case::new("sealed-marks-restored");
    let root = case.restored_copy();
    case.advance_to(window_end().0 + 30.0);
    assert_eq!(case.seal_at(&root), 0, "{}", case.output());
    let (mark, aside) = (
        root.join("injection/restoration.json"),
        root.join("restoration.json"),
    );
    let sealed = fs::read(&mark).expect("the restoration reads");
    fs::rename(&mark, &aside).expect("the restoration is moved aside");
    at_the_seals_lookup(&case, &root, |root| {
        fs::rename(
            root.join("restoration.json"),
            root.join("injection/restoration.json"),
        )
        .expect("the restoration is put back");
    });
    let (calls, seen) = (case.log().len(), case.output().len());
    assert_eq!(case.restore_at(&root, None), 2, "{}", case.output());
    let output = case.output();
    assert!(
        output[seen..]
            .contains("injection/restoration.json exists: the restoration is written once"),
        "{output}"
    );
    assert_eq!(case.log().len(), calls, "{output}");
    assert_eq!(
        fs::read(&mark).expect("the restoration reads"),
        sealed,
        "{output}"
    );
}

const OTHER_STOP: &str = "the sealed evidence holds other bytes for injection/stop.json than restore \
                          read before it took the lock, or holds none";

fn assert_stop_refused(case: &mut Case, root: &Path) {
    case.start_target(0);
    let reviewed = case.scratch.0.join("reviewed.json");
    fs::write(&reviewed, dumps(&case.review())).expect("the review is written");
    let (calls, seen) = (case.log().len(), case.output().len());
    assert_eq!(
        case.restore_at(root, Some(&reviewed)),
        2,
        "{}",
        case.output()
    );
    let output = case.output();
    assert!(output[seen..].contains(OTHER_STOP), "{output}");
    assert_eq!(case.log().len(), calls, "{output}");
    assert!(
        !marks_in(root).contains(&"restoration.json".to_owned()),
        "{output}"
    );
}

#[test]
fn a_restore_after_the_seal_refuses_a_stop_request_other_than_the_sealed_one() {
    let mut case = Case::new("sealed-marks-stop");
    case.plane.borrow_mut().stop_after = None;
    assert_eq!(case.run(), 1, "{}", case.output());
    let root = case.copy(&[], &[]);
    case.advance_to(window_end().0 + 30.0);
    assert_eq!(case.seal_at(&root), 0, "{}", case.output());
    let stop = root.join("injection/stop.json");
    let sealed = fs::read(&stop).expect("the stop request reads");
    let mut earlier = parse(&stop);
    let at = value(&format!("{}", time(&earlier) - 1.0));
    set(&mut earlier, &["time"], at);
    fs::write(&stop, dumps(&earlier)).expect("the earlier request is written");
    at_the_seals_lookup(&case, &root, move |root| {
        fs::write(root.join("injection/stop.json"), &sealed).expect("the sealed request is back");
    });
    assert_stop_refused(&mut case, &root);
}

#[test]
fn a_restore_after_the_seal_refuses_a_stop_request_the_sealed_evidence_lacks() {
    let mut case = Case::new("sealed-marks-no-stop");
    case.snapshot("shards.jsonl", |rows| {
        set(&mut rows[3], &["standby"], Value::String(Text::from("h3")));
    });
    assert_eq!(case.run(), 1, "{}", case.output());
    let root = case.copy(&[("s4", value(r#"{"standby": "h3"}"#))], &[]);
    case.advance_to(window_end().0 + 30.0);
    assert_eq!(case.seal_at(&root), 0, "{}", case.output());
    assert!(!root.join("injection/stop.json").exists());
    let abort = parse(&root.join("injection/abort.json"));
    let mut request = value(r#"{"instance": "", "identity": "", "time": 0}"#);
    set(
        &mut request,
        &["instance"],
        Value::String(Text::from(TARGET)),
    );
    let identity = member(&case.operator, "identity").clone();
    set(&mut request, &["identity"], identity);
    let at = value(&format!("{}", time(&abort) - 1.0));
    set(&mut request, &["time"], at);
    fs::write(root.join("injection/stop.json"), dumps(&request)).expect("a request is written");
    at_the_seals_lookup(&case, &root, |root| {
        fs::remove_file(root.join("injection/stop.json")).expect("the request is removed");
    });
    assert_stop_refused(&mut case, &root);
}
