//! The supervisor credits only a child's completed one-test run and reaps
//! every child it starts. The cases run `a_control_child` of this
//! executable in a child, with the scenario its environment names.

use std::path::Path;
use std::time::{Duration, Instant};

use super::{ExactChild, Outcome, credited, entered, enters, is_child, report, run};
use crate::detaches::detaches;

const CONTROL: &str = "child::tests::a_control_child";
const SCENARIO: &str = "EXACT_CHILD_SCENARIO";
const DEADLINE: Duration = Duration::from_secs(60);
/// Bounds a stalled control child's lifetime if its parent is killed.
const STRAY: Duration = Duration::from_secs(600);

/// An ordinary run passes `a_control_child` at once; its scenarios run only
/// under the supervisor.
#[test]
fn a_control_child() {
    if !is_child(CONTROL) {
        return;
    }
    report(&entered(CONTROL));
    match std::env::var(SCENARIO).as_deref() {
        Ok("pass") => report("passing"),
        Ok("panic") => panic!("the control child's test fails"),
        Ok("stall") => {
            report("stalling");
            let start = Instant::now();
            while start.elapsed() < STRAY {
                std::thread::park_timeout(STRAY);
            }
            std::process::exit(4);
        }
        scenario => panic!("no scenario {scenario:?}"),
    }
}

fn control(scenario: &str) -> ExactChild {
    ExactChild::spawn(CONTROL, &[(SCENARIO, scenario)]).unwrap()
}

/// A child that exits zero after its one test passed is credited, with the
/// lines it reported, in order.
#[test]
fn a_child_that_passes_its_one_test_is_credited_with_its_reports() {
    let outcome = control("pass").finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
    let Outcome::Completed { reports } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(reports, [entered(CONTROL), "passing".to_owned()]);
}

/// A child whose one test fails is not credited, although it entered the
/// body: libtest exits 101, and the outcome carries the child's output.
#[test]
fn a_child_whose_test_fails_is_not_credited() {
    let outcome = control("panic").finish(Instant::now() + DEADLINE);
    assert!(!credited(CONTROL, &outcome), "{outcome:?}");
    let Outcome::Failed { status, stdout, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(status.code(), Some(101));
    assert!(stdout.iter().any(|line| line.contains(&entered(CONTROL))));
}

/// A child still running at its deadline is killed and reaped before
/// `finish` returns: the outcome is a stall that holds what the child
/// reported, it is not credited, and the child's process is gone.
#[test]
fn a_child_still_running_at_its_deadline_is_killed_and_reaped() {
    let mut child = control("stall");
    let id = child.id();
    let until = Instant::now() + DEADLINE;
    while child
        .next_report(until)
        .is_some_and(|line| line != "stalling")
    {}
    let outcome = child.finish(Instant::now());
    assert!(!credited(CONTROL, &outcome), "{outcome:?}");
    let Outcome::Stalled { reports, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(*reports, [entered(CONTROL), "stalling".to_owned()]);
    if Path::new("/proc/self").exists() {
        assert!(!Path::new(&format!("/proc/{id}")).exists());
    }
}

/// A child that outlives its bound is killed and reaped at the bound: the
/// call returns well inside the minute the child would sleep, the outcome
/// is a stall, which nothing credits, and the child's process is gone.
#[test]
fn a_child_that_outlives_its_bound_is_killed_at_the_bound() {
    let id = "child::tests::a_child_that_outlives_its_bound_is_killed_at_the_bound";
    if is_child(id) {
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let started = Instant::now();
    let child = ExactChild::spawn(id, &[]).unwrap();
    let process = child.id();
    let outcome = child.finish(Instant::now() + Duration::from_millis(500));
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(30), "{elapsed:?}");
    assert!(matches!(outcome, Outcome::Stalled { .. }), "{outcome:?}");
    assert!(!credited(id, &outcome), "{outcome:?}");
    assert!(
        format!("{outcome:?}").starts_with("stalled\n"),
        "{outcome:?}"
    );
    if Path::new("/proc/self").exists() {
        assert!(!Path::new(&format!("/proc/{process}")).exists());
    }
}

/// The threads that read a child's pipes are kept: the calling thread
/// detaches no thread across a child's start and its end.
#[test]
fn a_childs_start_and_end_detach_no_thread() {
    let before = detaches();
    let outcome = control("pass").finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
    assert_eq!(detaches() - before, 0);
}

/// `enters` is true in the child alone, where the marker names the case,
/// and false in the parent once the child's one test has passed.
#[test]
fn enters_is_true_in_the_child_alone() {
    let id = "child::tests::enters_is_true_in_the_child_alone";
    if !enters(id, DEADLINE) {
        assert!(!is_child(id));
        return;
    }
    assert!(is_child(id));
    report("the child entered");
}

/// `run` runs its body in the child alone, where the marker names the
/// case, and returns in the parent once the child's one test has passed.
#[test]
fn run_runs_its_body_in_the_child_alone() {
    let id = "child::tests::run_runs_its_body_in_the_child_alone";
    run(id, DEADLINE, || {
        assert!(is_child(id));
        report("the body ran");
    });
}

/// A child that has ended with both its pipes closed leaves no reader
/// thread unjoined: the supervisor joins each reader once the drain of its
/// pipe finds the reader gone. The case runs alone in a child process, so
/// the list of kept readers there holds this case's own and no other's.
#[test]
fn a_finished_childs_readers_are_joined_at_its_end() {
    let id = "child::tests::a_finished_childs_readers_are_joined_at_its_end";
    run(id, DEADLINE, || {
        let outcome = control("pass").finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert_eq!(super::READERS.held(), 0);
    });
}
