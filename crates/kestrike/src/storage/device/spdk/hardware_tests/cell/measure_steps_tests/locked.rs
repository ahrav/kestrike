//! The cases of the custody check over the directory that the owner lock holds: the check judges the locked directory whatever takes its path, and fails where the path of the lock's own descriptor stops resolving. The head form alone compiles them: the file's whole body stands inside the macro that the binding file defines for the head form alone, which its start form expands to nothing.

super::super::binding::head_form! {
use super::*;

/// Under the owner lock the judged directory is the locked one, since the caller hands the check the path of
/// the lock's own descriptor. A mark of this boot that a removal set aside in the locked directory refuses
/// there, by a line that names the entry where the directory stands, also once another directory, which holds
/// no mark, has taken the lock's path. The plain path reads that other directory and passes, which is what a
/// caller that handed it under the lock would read. The start form hands the check the lock's path, so this
/// tree alone compiles the case.
#[test]
fn under_the_owner_lock_the_check_judges_the_locked_directory_whatever_takes_its_path() {
    let scratch = Scratch::new();
    let (state, moved) = (scratch.path().join("state"), scratch.path().join("moved"));
    let standing = standing(&scratch);
    std::fs::create_dir(&state).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    std::fs::write(state.join(aside_of_another()), LATER).unwrap();
    std::fs::rename(&state, &moved).unwrap();
    std::fs::create_dir(&state).unwrap();
    let entry = std::fs::canonicalize(&moved)
        .unwrap()
        .join(aside_of_another());
    let read = (
        marked(&super::super::binding::held_state(&lock), LATER),
        marked(&state, LATER),
    );
    let locked = Err(format!("{}: {standing}", entry.display()));
    assert_eq!(read, (locked, Ok(())));
}

/// Under the owner lock the check is handed the path of the lock's own descriptor, which names the locked
/// directory only on a thread that holds that descriptor at that number. Where that path stops resolving
/// while the lock still holds the directory, the check fails by the open's error: a directory that did not
/// open shows no name free of a mark. The locked directory holds a mark of this boot at a name aside. The
/// case runs in a child of its own, where a second thread takes a descriptor table of its own and closes
/// its copy of the lock's descriptor, so the lock, which the first thread's table holds, stands throughout.
#[test]
fn under_the_owner_lock_a_directory_whose_path_stops_resolving_fails_the_check() {
    super::super::tools_tests::on_a_table_of_its_own_in_a_child(
        "storage::device::spdk::hardware_tests::cell::measure_steps_tests::locked::under_the_owner_lock_a_directory_whose_path_stops_resolving_fails_the_check",
        &[],
        read_where_the_lock_s_path_stops_resolving,
    );
}

/// The body of the case of a locked directory whose path stops resolving. It returns `false` where the host
/// refuses `unshare(CLONE_FILES)`.
fn read_where_the_lock_s_path_stops_resolving() -> bool {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    std::fs::write(state.join(aside_of_another()), LATER).unwrap();
    let held = super::super::binding::held_state(&lock);
    let entry = std::fs::canonicalize(&state).unwrap().join(aside_of_another());
    let aside = Err(format!("{}: {}", entry.display(), standing(&scratch)));
    assert_eq!(marked(&held, LATER), aside, "the mark aside, read where the path resolves");
    let number = held.file_name().and_then(|number| number.to_str());
    let descriptor: i32 = number.and_then(|number| number.parse().ok()).unwrap();
    let apart = || {
        let mut quiet = super::super::binding::spawn_quiet();
        // SAFETY: `CLONE_FILES` gives this thread a descriptor table of its own. The thread uses no descriptor that a value of another thread owns: it closes its own table's copy of the lock's descriptor, and every descriptor the check opens behind that is opened and closed in this table.
        let alone = unsafe { super::super::binding::unshared(&mut quiet, libc::CLONE_FILES) } == 0;
        drop(quiet);
        alone.then(|| {
            // SAFETY: the descriptor is this table's copy of the lock's, which no value of this thread owns; the lock's own descriptor stays open in the first thread's table.
            let closed = unsafe { libc::close(descriptor) };
            assert_eq!(closed, 0, "{}", io::Error::last_os_error());
            (marked(&held, LATER), carried(&held, LATER))
        })
    };
    let read = std::thread::scope(|scope| scope.spawn(apart).join().unwrap());
    let Some(read) = read else {
        return false;
    };
    let absent = io::Error::from_raw_os_error(libc::ENOENT);
    let failed = format!("cell-unstopped: the state directory: {absent}");
    assert_eq!(read, (Err(failed.clone()), Err(failed)));
    assert_eq!(marked(&held, LATER), aside, "the lock's descriptor in the first thread's table");
    let kept = std::fs::read(state.join(aside_of_another())).unwrap();
    assert_eq!(kept, LATER.as_bytes());
    true
}
}
