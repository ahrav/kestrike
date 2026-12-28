//! The state directory's lock gates a `check`'s read of the host's free hugepages.

use std::cell::Cell;

use super::super::hosted::{CHECK_WAIT, checked};
use super::*;

fn refused_with(code: &str) -> String {
    format!(
        "RESULT {{\"ok\": false, \"open\": null, \"reason_code\": \"{code}\", \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}}\n"
    )
}

#[test]
fn a_check_reads_the_host_s_count_under_its_lock_alone() {
    // A child another case forks while the lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let state = private_scratch("unlocked-check");
    let reads = Cell::new(0_u32);
    let tried = Cell::new(None);
    let check_of = |state: &Path| {
        reads.set(0);
        let mut count = || {
            reads.set(reads.get() + 1);
            // The read probes the check's lock: while the check holds it, `OwnerLock::acquire(state)` returns `WouldBlock` even in the same process.
            tried.set(OwnerLock::acquire(state).err().map(|error| error.kind()));
            free(10)
        };
        let mut out = Vec::new();
        let status = checked(state, &mut count, &mut out);
        (status, String::from_utf8(out).unwrap(), reads.get())
    };
    let holder = OwnerLock::acquire(&state).unwrap();
    assert_eq!(
        check_of(&state),
        (0, refused_with("check:running"), 0),
        "another holder has the lock"
    );
    drop(holder);
    assert_eq!(
        check_of(&state.join("absent")),
        (0, refused_with("check:state"), 0),
        "a state directory that is absent"
    );
    assert_eq!(
        check_of(&state),
        (0, refused_with("check:record"), 1),
        "the control: the lock is free"
    );
    assert_eq!(
        tried.get(),
        Some(std::io::ErrorKind::WouldBlock),
        "the control's read stands while the check holds the lock"
    );
    let _ = std::fs::remove_dir_all(&state);
}

/// A `check` waits out a holder that lets go inside its wait, as another `check` does behind its one read, and answers from the record. A `check` that tries the lock once answers `check:running` there with no start up.
/// The control is a holder that keeps the lock: the check answers `check:running`, and no sooner than its wait.
#[test]
fn a_check_waits_out_a_holder_that_lets_go_inside_its_wait() {
    // A child another case forks while the lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let state = private_scratch("waited-check");
    let check = || {
        let (mut out, began) = (Vec::new(), Instant::now());
        let status = checked(&state, &mut || free(10), &mut out);
        (status, String::from_utf8(out).unwrap(), began.elapsed())
    };
    let holder = OwnerLock::acquire(&state).unwrap();
    let (status, line, waited) = check();
    assert_eq!((status, line), (0, refused_with("check:running")));
    assert!(waited >= CHECK_WAIT, "the control waited {waited:?}");
    drop(holder);
    // The holder lets go a fifth of the wait in. A round whose holder the host scheduled past the wait shows nothing of the check and is run again.
    let answered = (0..8).find_map(|_| {
        let holder = OwnerLock::acquire(&state).unwrap();
        let began = Instant::now();
        let holding = std::thread::spawn(move || {
            std::thread::sleep(CHECK_WAIT / 5);
            drop(holder);
            began.elapsed()
        });
        let (status, line, _) = check();
        let held = holding.join().unwrap();
        (held < CHECK_WAIT).then_some((status, line))
    });
    let answered = answered.expect("premise: a holder let go inside the wait");
    assert_eq!(answered, (0, refused_with("check:record")));
    let _ = std::fs::remove_dir_all(&state);
}
