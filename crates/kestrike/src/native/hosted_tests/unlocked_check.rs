//! The state directory's lock gates a `check`'s read of the host's free hugepages.

use std::cell::Cell;

use super::super::hosted::checked;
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
