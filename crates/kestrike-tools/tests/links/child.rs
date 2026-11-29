use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

use kestrike_tools::json::Value;
use kestrike_tools::links::Outcome;

use super::support::{ALL, MODEL, Scratch, Tree, ended, lines, string};

#[test]
fn a_failed_step_of_identifiers_ends_the_check_with_its_class() {
    let mut tree = Tree::new("findall");
    tree.exchange("identifiers-raise", &["definitions", "identifiers"]);
    assert_eq!(
        tree.check(),
        ended("the check stopped on RuntimeError: planted findall")
    );
    tree.asked();
}

#[test]
fn a_result_of_another_type_ends_the_check_as_a_type_error() {
    let mut tree = Tree::new("number");
    tree.exchange("definitions-number", &["definitions"]);
    assert_eq!(
        tree.check(),
        ended("the check stopped on TypeError: definitions of tla/check.py gives a int")
    );
    tree.asked();
    let mut tree = Tree::new("groups");
    tree.exchange("identifiers-groups", &["definitions", "identifiers"]);
    assert_eq!(
        tree.check(),
        ended(
            "the check stopped on TypeError: findall of IDENTIFIER of tla/check.py gives a tuple"
        )
    );
    tree.asked();
}

#[test]
fn no_python3_on_the_path_ends_the_check_at_the_start() {
    let empty = Scratch::new("empty-path");
    let mut tree = Tree::new("no-python");
    tree.env[0].1 = empty.0.clone().into_os_string();
    assert_eq!(
        tree.check(),
        ended(
            "the check stopped: `python3` cannot be started: No such file or directory (os error 2)"
        )
    );
    assert!(!tree.started());
    let mut control = Tree::new("python");
    control.models("runner", &ALL);
    assert_eq!(control.check(), lines(&[]));
    control.asked();
}

#[test]
fn answers_closed_between_two_requests_of_a_model_end_the_check() {
    let mut tree = Tree::new("closed");
    tree.env.push(("LINKS_CLOSE_AFTER".into(), "1".into()));
    tree.env.push(("LINKS_EXIT".into(), "7".into()));
    tree.model("Lifecycle");
    assert_eq!(
        tree.check(),
        ended(
            "the check stopped: `python3` closed its answers before an answer was whole and exited 7"
        )
    );
    tree.asked();
}

#[test]
fn a_child_that_exits_other_than_0_at_the_close_ends_a_passing_check() {
    let mut tree = Tree::new("close-exit");
    tree.env.push(("LINKS_EXIT".into(), "3".into()));
    tree.models("runner", &ALL);
    assert_eq!(
        tree.check(),
        ended("the check stopped: `python3` exited 3 once its input closed")
    );
    tree.asked();
}

fn enroll(tree: &Tree, path: &str) {
    let mut data = tree.registry();
    let Value::Object(object) = &mut data else {
        panic!("the registry is an object");
    };
    let Some(Value::Array(models)) = object.get_mut("models") else {
        panic!("the registry holds models");
    };
    let mut enrolled = kestrike_tools::json::Object::new();
    enrolled.insert("path", string(path));
    enrolled.insert("kinds", Value::Array(vec![string("action")]));
    models.push(Value::Object(enrolled));
    tree.write_registry(&data);
}

#[test]
fn a_model_path_with_a_nul_reads_as_outside_the_tree() {
    let mut tree = Tree::new("nul");
    enroll(&tree, "tla/\u{0}.tla");
    tree.models("runner", &ALL);
    let refusal = "tla/\u{0}.tla: an enrolled model must be named tla/<file> and lie in tla/ of the tree, where \
                   tla/check.py reads its models";
    assert_eq!(tree.check(), lines(&[refusal]));
    tree.asked();
    let mut control = Tree::new("nul-control");
    enroll(&control, "tla/Absent.tla");
    control.models("runner", &ALL);
    assert_eq!(
        control.check(),
        ended("tla/Absent.tla cannot be read: No such file or directory (os error 2)")
    );
    control.asked();
}

#[test]
fn a_model_without_next_before_one_that_is_no_utf8_gives_the_second_line_alone() {
    let mut tree = Tree::new("two-faults");
    tree.edit(MODEL, "\nNext ==\n", "\nStep ==\n");
    fs::write(tree.path("tla/Identity.tla"), b"\xff").expect("the model is written");
    tree.model("no-next");
    assert_eq!(
        tree.check(),
        ended("tla/Identity.tla cannot be read: invalid utf-8 sequence of 1 bytes from index 0")
    );
    tree.asked();
}

#[test]
fn a_runner_that_does_not_load_beside_a_model_that_is_no_utf8_gives_the_load_line_alone() {
    let mut tree = Tree::new("load-first");
    fs::write(tree.path(MODEL), b"\xff").expect("the model is written");
    tree.load("load-runner");
    assert_eq!(
        tree.check(),
        ended("tla/check.py cannot be loaded: invalid syntax (check.py, line 1)")
    );
    tree.asked();
}

fn field_22(stat: &str) -> Option<String> {
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_whitespace().nth(19).map(str::to_owned)
}

fn start_time(pid: &str) -> Option<String> {
    field_22(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

fn stopped_behind_the_first_request(tree: &Tree) {
    let calls = AtomicUsize::new(0);
    let held = std::sync::Mutex::new(None);
    let read = |name: &str| {
        fs::read_to_string(tree.scratch.0.join(name)).expect("the stand-in's record reads")
    };
    let outcome = tree.check_with(&mut || {
        if calls.fetch_add(1, Ordering::SeqCst) < 2 {
            return false;
        }
        let pid = read("pid").trim().to_owned();
        let started = field_22(&read("stat")).expect("the stand-in recorded its start time");
        assert_eq!(
            start_time(&pid),
            Some(started.clone()),
            "the idle child is found"
        );
        *held.lock().expect("the record locks") = Some((pid, started));
        true
    });
    assert_eq!(outcome, Outcome::Stopped);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "the probe is asked before the start and each request"
    );
    let (pid, started) = held
        .lock()
        .expect("the record locks")
        .take()
        .expect("the probe said stop");
    assert_ne!(
        start_time(&pid),
        Some(started),
        "the closed child is reaped"
    );
    assert!(
        tree.ended_at_input_end(),
        "the stopped check closed the child's input"
    );
}

#[test]
fn a_probe_that_says_stop_behind_the_first_request_closes_and_reaps_the_child() {
    let mut tree = Tree::new("stop");
    tree.exchange("Lifecycle", &["definitions"]);
    stopped_behind_the_first_request(&tree);
    tree.asked();
}

#[test]
fn a_stopped_check_whose_child_exits_other_than_0_is_still_stopped() {
    let mut tree = Tree::new("stop-exit");
    tree.env.push(("LINKS_EXIT".into(), "3".into()));
    tree.exchange("Lifecycle", &["definitions"]);
    stopped_behind_the_first_request(&tree);
    tree.asked();
}

#[test]
fn a_probe_that_says_stop_before_the_start_starts_no_child() {
    let tree = Tree::new("stop-first");
    assert_eq!(tree.check_with(&mut || true), Outcome::Stopped);
    assert!(!tree.started());
    assert!(!tree.ended_at_input_end());
    let mut control = Tree::new("stop-first-control");
    control.models("runner", &ALL);
    assert_eq!(control.check_with(&mut || false), lines(&[]));
    control.asked();
    assert!(control.ended_at_input_end());
}

#[test]
fn errors_whose_rendering_raised_and_errors_behind_definitions_end_at_the_outer_line() {
    let mut tree = Tree::new("unrendered");
    tree.load("load-unprintable");
    assert_eq!(
        tree.check(),
        ended("the check stopped on ValueError: unprintable")
    );
    tree.asked();
    for (record, asks, line) in [
        (
            "definitions-short",
            &["definitions"][..],
            "the check stopped on IndexError: tuple index out of range",
        ),
        (
            "definitions-unprintable",
            &["definitions"][..],
            "the check stopped on ValueError: unprintable",
        ),
        (
            "identifiers-exit",
            &["definitions", "identifiers"][..],
            "the check stopped on SystemExit: 4",
        ),
        (
            "cases-unprintable",
            &["definitions", "identifiers", "cases"][..],
            "the check stopped on ValueError: unprintable",
        ),
    ] {
        let mut tree = Tree::new("outer");
        tree.exchange(record, asks);
        assert_eq!(tree.check(), ended(line), "{record}");
        tree.asked();
    }
}

#[test]
fn a_close_that_fails_behind_refusals_ends_the_check_in_their_place() {
    let mut tree = Tree::new("close-refusals");
    tree.env.push(("LINKS_EXIT".into(), "3".into()));
    tree.change_row("CBegin", |rows, at| {
        let row = rows[at].clone();
        rows.push(row);
    });
    tree.models("runner", &ALL);
    assert_eq!(
        tree.check(),
        ended("the check stopped: `python3` exited 3 once its input closed")
    );
    tree.asked();
}

#[test]
fn the_probe_is_asked_before_the_start_and_before_each_request() {
    let mut tree = Tree::new("probe-count");
    tree.models("runner", &ALL);
    let calls = AtomicUsize::new(0);
    let outcome = tree.check_with(&mut || {
        calls.fetch_add(1, Ordering::SeqCst);
        false
    });
    assert_eq!(outcome, lines(&[]));
    tree.asked();
    assert_eq!(calls.load(Ordering::SeqCst), 1 + tree.requests().len());
}
