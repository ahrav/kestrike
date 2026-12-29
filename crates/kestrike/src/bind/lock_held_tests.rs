//! `OwnerLock::acquire_held` locks the directory of the descriptor it is given and makes its lock entry there.
//! It returns the lock only while the state path names that directory under the lock.

use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};

use super::fixture::Live;
use super::held_directory::HeldDirectory;
use super::lock::{LOCK_NAME, OtherDirectory, OwnerLock};
use super::replay_control::ahead_of;

fn scene(name: &str) -> (PathBuf, PathBuf) {
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, &format!("lock-held-{name}"), 0o700);
    let state = dir.join("owner");
    fs::create_dir(&state).unwrap();
    (dir, state)
}

fn place(directory: &Path) -> (u64, u64) {
    let entry = fs::metadata(directory).unwrap();
    (entry.dev(), entry.ino())
}

type Places = ((u64, u64), (u64, u64));

fn places(error: &io::Error) -> Option<Places> {
    OtherDirectory::of(error).map(|other| (other.held, other.named))
}

fn refusal(taken: io::Result<OwnerLock>) -> (io::ErrorKind, Option<Places>, String) {
    let error = taken.expect_err("the lock is refused");
    (error.kind(), places(&error), format!("{error:?}"))
}

/// A lock taken through a held directory whose path still names it excludes a second acquisition by the path
/// and through the descriptor, and its lock entry stands in that directory.
#[test]
fn a_held_directory_is_locked_as_its_path_is() {
    let _live = Live::enter();
    let (dir, state) = scene("plain");
    let held = HeldDirectory::open(&state).unwrap();
    let lock = OwnerLock::acquire_held(&held, &state).unwrap();
    let identity = fs::metadata(&state).unwrap();
    let names = (lock.state_dir().to_owned(), lock.named().to_owned());
    let holds = lock.directory().is(&identity).unwrap();
    let entry = fs::symlink_metadata(state.join(LOCK_NAME)).map(|entry| entry.is_file());
    let by_path = OwnerLock::acquire(&state).map(drop).map_err(|e| e.kind());
    let through = OwnerLock::acquire_held(&held, &state)
        .map(drop)
        .map_err(|e| e.kind());
    drop(lock);
    let freed = super::fixture::acquired_once_free(&state)
        .map(drop)
        .map_err(|e| e.kind());
    fs::remove_dir_all(&dir).unwrap();
    assert!(holds, "the lock's directory is the held one");
    assert_eq!(names, (state.clone(), state));
    assert_eq!(entry.ok(), Some(true), "the lock entry");
    assert_eq!(by_path, Err(io::ErrorKind::WouldBlock));
    assert_eq!(through, Err(io::ErrorKind::WouldBlock));
    assert_eq!(freed, Ok(()));
}

#[test]
fn a_state_path_that_names_another_directory_refuses_the_held_lock() {
    let _live = Live::enter();
    let (dir, state) = scene("moved");
    let aside = dir.join("owner-aside");
    let held = HeldDirectory::open(&state).unwrap();
    fs::rename(&state, &aside).unwrap();
    fs::create_dir(&state).unwrap();
    let expected = (place(&aside), place(&state));
    let renamed = refusal(OwnerLock::acquire_held(&held, &state));
    let made = (
        aside.join(LOCK_NAME).exists(),
        state.join(LOCK_NAME).exists(),
    );
    let freed = super::fixture::acquired_once_free(&aside)
        .map(drop)
        .map_err(|e| e.kind());

    let (link, other) = (dir.join("link"), dir.join("other"));
    fs::create_dir(&other).unwrap();
    symlink(&aside, &link).unwrap();
    let through = HeldDirectory::open(&link).unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&other, &link).unwrap();
    let asked = || OwnerLock::acquire_held(&through, &link);
    let relinked = refusal(super::fixture::once_free(
        asked,
        super::fixture::would_block,
    ));
    let target = (place(&aside), place(&other));
    let unmade = other.join(LOCK_NAME).exists();
    fs::remove_dir_all(&dir).unwrap();
    let said = "Custom { kind: Other, error: \"the state path names another directory than the one its lock holds\" }";
    let refused = |places: Places| (io::ErrorKind::Other, Some(places), said.to_owned());
    assert_eq!(renamed, refused(expected));
    assert_eq!(
        made,
        (true, false),
        "the lock entry is the held directory's"
    );
    assert_eq!(freed, Ok(()), "the refused lock is given back");
    assert_eq!(relinked, refused(target));
    assert!(!unmade, "the link's new target gets no lock entry");
}

#[test]
fn a_canonical_path_that_names_another_entry_keeps_the_lock_s_sentence() {
    let _live = Live::enter();
    let (dir, state) = scene("canonical");
    let (link, aside) = (dir.join("link"), dir.join("owner-aside"));
    symlink(&state, &link).unwrap();
    let held = HeldDirectory::open(&link).unwrap();
    let (from, to, through) = (state.clone(), aside.clone(), link.clone());
    let ahead = ahead_of("ownerLockNames", move || {
        fs::rename(&from, &to).unwrap();
        fs::create_dir(&from).unwrap();
        fs::remove_file(&through).unwrap();
        symlink(&to, &through).unwrap();
    });
    let taken = OwnerLock::acquire_held(&held, &link);
    drop(ahead);
    let reached = fs::metadata(&link).and_then(|entry| held.is(&entry));
    let refused = refusal(taken);
    let freed = OwnerLock::acquire(&aside).map(drop).map_err(|e| e.kind());
    fs::remove_dir_all(&dir).unwrap();
    let said = "Custom { kind: Other, error: \"the state path names another directory than the one its lock holds\" }";
    assert_eq!(
        reached.ok(),
        Some(true),
        "the link leads to the held directory"
    );
    assert_eq!(refused, (io::ErrorKind::Other, None, said.to_owned()));
    assert_eq!(freed, Ok(()), "the refused lock is given back");
}

#[test]
fn a_held_directory_s_lock_file_is_held_to_one_name() {
    let _live = Live::enter();
    let (dir, state) = scene("names");
    let held = HeldDirectory::open(&state).unwrap();
    drop(OwnerLock::acquire_held(&held, &state).unwrap());
    fs::hard_link(state.join(LOCK_NAME), state.join("second")).unwrap();
    let through = OwnerLock::acquire_held(&held, &state)
        .map(drop)
        .map_err(|e| e.kind());
    let by_path = OwnerLock::acquire(&state).map(drop).map_err(|e| e.kind());
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(through, Err(io::ErrorKind::PermissionDenied));
    assert_eq!(by_path, through, "as the path acquisition");
}

#[test]
fn a_lock_tells_a_path_that_reaches_its_directory_from_one_that_does_not() {
    let _live = Live::enter();
    let (dir, state) = scene("reached");
    let (link, other) = (dir.join("link"), dir.join("other"));
    fs::create_dir(&other).unwrap();
    symlink(&state, &link).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let own = lock.is_at(&state).map_err(|e| e.kind());
    let linked = lock.is_at(&link).map_err(|e| e.kind());
    let elsewhere = lock.is_at(&other).expect_err("another directory");
    let absent = lock.is_at(&dir.join("none")).map_err(|e| e.kind());
    let expected = (place(&state), place(&other));
    drop(lock);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!((own, linked), (Ok(()), Ok(())));
    assert_eq!(elsewhere.kind(), io::ErrorKind::Other);
    assert_eq!(places(&elsewhere), Some(expected));
    assert_eq!(absent, Err(io::ErrorKind::NotFound));
}
