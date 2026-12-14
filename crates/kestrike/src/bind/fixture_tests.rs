//! The spawn guard of the fixture module: a child a test starts through
//! [`status_quiet`] or [`output_quiet`] starts only once no fixture and no
//! lock-holding test lives, and none begins until the child has executed, so
//! the child shares no lock file that one of them has open.

use std::fs;
use std::io;
use std::panic::AssertUnwindSafe;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::fixture::{
    LIVE, Live, QUIET, REQUIRE_BODY, body_ran, inotify_premise, not_run, quiet_noting,
    quiet_within, run_body, status_quiet,
};
use crate::exact_child::{self, ExactChild, Outcome};

/// How long a test holds its state before it reads what the other thread
/// did. A child started at once makes its directory, and a membership let in
/// at once begins, well inside this time; one held off does neither, however
/// long it is.
const HELD: Duration = Duration::from_millis(200);

/// While a membership lives, the child of a [`status_quiet`] call on another
/// thread has not run. Once the membership ends the call returns, and the
/// child has run to its end.
#[test]
fn a_child_of_status_quiet_starts_only_after_the_last_membership_ends() {
    let scratch = crate::scratch::own_dir(&std::env::temp_dir(), "status-quiet", 0o700);
    let made = scratch.join("made");
    let live = Live::enter();
    let (calling, called) = mpsc::channel();
    let spawner = thread::spawn({
        let made = made.clone();
        move || {
            calling.send(()).unwrap();
            status_quiet(Command::new("mkdir").arg(made))
        }
    });
    called.recv().unwrap();
    thread::sleep(HELD);
    let early = made.exists();
    drop(live);
    let status = spawner.join().unwrap().unwrap();
    let late = made.exists();
    fs::remove_dir_all(&scratch).unwrap();
    assert!(!early, "the child ran while a membership lived");
    assert!(late, "the child did not run once none lived: {status}");
}

/// How long a test waits for a membership that a helper whose guard ends at
/// the child's exec lets in at once. Such a helper never uses the time up;
/// one that keeps the guard while the child runs lets none in, however long
/// it is.
const LET_IN: Duration = Duration::from_secs(10);

/// Expiry tests use `BRIEF` as the wait bound.
const BRIEF: Duration = Duration::from_millis(50);

fn once(entered: mpsc::Sender<()>) -> impl FnMut() {
    let mut entered = Some(entered);
    move || {
        if let Some(entered) = entered.take() {
            let _ = entered.send(());
        }
    }
}

#[test]
fn an_expired_latch_returns_the_guard_where_no_membership_lives() {
    let id = "bind::fixture_tests::an_expired_latch_returns_the_guard_where_no_membership_lives";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let expired = AtomicBool::new(true);
        assert_eq!(*quiet_within(QUIET, &expired), 0);
        assert!(!expired.load(Ordering::Relaxed), "the call kept the latch");
        expired.store(true, Ordering::Relaxed);
        let mut notes = 0_u32;
        assert_eq!(*quiet_noting(QUIET, &expired, || notes += 1), 0);
        assert_eq!(notes, 0, "the latched call noted a count of zero");
        assert!(!expired.into_inner(), "the call kept the latch");
    });
}

#[test]
fn a_wait_entered_unlatched_clears_a_latch_set_while_it_waited() {
    let id = "bind::fixture_tests::a_wait_entered_unlatched_clears_a_latch_set_while_it_waited";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let live = Live::enter();
        let expired = Arc::new(AtomicBool::new(false));
        let (waiting, waited) = mpsc::channel();
        let waiter = thread::spawn({
            let expired = Arc::clone(&expired);
            move || *quiet_noting(QUIET, &expired, once(waiting))
        });
        waited
            .recv_timeout(LET_IN)
            .expect("the waiter entered no wait within its limit");
        let entered = LIVE.0.lock().unwrap();
        expired.store(true, Ordering::Relaxed);
        drop(entered);
        drop(live);
        assert_eq!(waiter.join().unwrap(), 0, "the guard holds a count of zero");
        assert!(!expired.load(Ordering::Relaxed), "the wait kept the latch");
    });
}

#[test]
fn the_inotify_premise_names_the_errno_and_the_instance_limit() {
    let limit = fs::read_to_string("/proc/sys/fs/inotify/max_user_instances").unwrap();
    assert_eq!(
        inotify_premise(io::Error::from_raw_os_error(libc::EMFILE)),
        format!(
            "premise: the kernel grants an inotify instance; it refused one with errno 24 (Too many open files (os error 24)) under fs.inotify.max_user_instances {}",
            limit.trim()
        )
    );
}

#[test]
fn the_inotify_premise_names_the_error_of_an_instance_limit_it_cannot_read() {
    let id = "bind::fixture_tests::the_inotify_premise_names_the_error_of_an_instance_limit_it_cannot_read";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        super::tool_tests::refuse(libc::SYS_openat, libc::EACCES);
        assert_eq!(
            inotify_premise(io::Error::from_raw_os_error(libc::EMFILE)),
            "premise: the kernel grants an inotify instance; it refused one with errno 24 (Too many open files (os error 24)) under fs.inotify.max_user_instances unreadable (Permission denied (os error 13))"
        );
    });
}

const OWN: &str = "the case's own panic; ";

/// Under a soft descriptor limit of zero the removal's first open fails with `EMFILE`, so no entry of the tree is
/// removed.
#[test]
fn a_fixture_dropped_in_a_panic_whose_removal_fails_keeps_the_panic_and_the_tree() {
    let id = "bind::fixture_tests::a_fixture_dropped_in_a_panic_whose_removal_fails_keeps_the_panic_and_the_tree";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let fixture = super::fixture::Fixture::new(512);
        let root = fixture.root.clone();
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `limit` is writable for one record.
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
            0
        );
        let zero = libc::rlimit {
            rlim_cur: 0,
            ..limit
        };
        // SAFETY: `zero` is one initialized record; the lowered limit stays inside this one-case child.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &zero) }, 0);
        let caught = std::panic::catch_unwind(AssertUnwindSafe(move || {
            let _fixture = fixture;
            panic!("{OWN}")
        }));
        // SAFETY: `limit` is one initialized record.
        let restored = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
        assert_eq!(restored, 0, "{}", io::Error::last_os_error());
        let left = fs::symlink_metadata(&root).map(|meta| meta.is_dir());
        let removed = fs::remove_dir_all(&root);
        assert!(
            matches!(left, Ok(true)),
            "the fixture's drop removed its tree: {left:?}"
        );
        removed.unwrap_or_else(|error| panic!("remove {}: {error}", root.display()));
        assert_eq!(*quiet_within(BRIEF, &AtomicBool::new(false)), 0);
        let payload = caught.expect_err("the case's own panic");
        assert_eq!(payload.downcast_ref(), Some(&OWN.to_owned()));
    });
}

#[test]
fn a_not_run_path_fails_the_case_s_child_where_the_body_is_required() {
    const ID: &str =
        "bind::fixture_tests::a_not_run_path_fails_the_case_s_child_where_the_body_is_required";
    const WITHHELD: &str = "KESTRIKE_TEST_WITHHELD_PREMISE";
    if exact_child::is_child(ID) {
        run_body(ID, Duration::ZERO, || {
            if std::env::var_os(WITHHELD).is_some() {
                not_run("the premise this case withholds");
            }
        });
        return;
    }
    let child = |required: bool, withheld: bool| {
        let withheld = withheld.then_some((WITHHELD, "1"));
        let child = if required {
            let env: Vec<_> = withheld.into_iter().chain([(REQUIRE_BODY, "1")]).collect();
            ExactChild::spawn(ID, &env)
        } else {
            ExactChild::spawn_under("env", &["-u", REQUIRE_BODY], ID, withheld.as_slice())
        };
        child
            .unwrap_or_else(|error| panic!("spawn {ID}: {error}"))
            .finish_observed(Instant::now() + Duration::from_secs(60))
    };
    let (outcome, _) = child(true, true);
    let refusal = format!(
        "not run where {REQUIRE_BODY} requires the case's body: the premise this case withholds"
    );
    assert!(
        matches!(&outcome, Outcome::Failed { stderr, .. } if stderr.contains(&refusal)),
        "a `not run` path under {REQUIRE_BODY}: {outcome:?}"
    );
    let (outcome, stderr) = child(false, true);
    assert!(
        matches!(&outcome, Outcome::Completed { reports } if *reports == [exact_child::entered(ID)])
            && stderr.contains(&"not run: the premise this case withholds".to_owned()),
        "control: the same path with {REQUIRE_BODY} unset passes with no report of its body's \
         end: {outcome:?}, {stderr:?}"
    );
    let (outcome, _) = child(true, false);
    assert!(
        matches!(&outcome, Outcome::Completed { reports }
            if *reports == [exact_child::entered(ID), body_ran(ID)]),
        "control: a body that returns with no `not run` path reports its end under \
         {REQUIRE_BODY}: {outcome:?}"
    );
}
