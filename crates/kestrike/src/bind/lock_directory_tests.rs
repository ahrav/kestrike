//! An owner mismatch stops acquisition before the device lock opens or creates a lock entry, and each other
//! refused state of the lock directory path retains its error code.
//!
//! Cleanup precedes the outcome assertions so a failed assertion leaves no scratch directory.

use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::fixture::{BDF, Live};
use super::lock::DeviceLock;

fn scratch(prefix: &str) -> PathBuf {
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), prefix, 0o700);
    set_mode(&dir, 0o700);
    dir
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn kind<T>(result: &io::Result<T>) -> Result<(), io::ErrorKind> {
    result.as_ref().map(drop).map_err(io::Error::kind)
}

#[test]
fn a_lock_directory_another_user_owns_is_refused_before_a_lock_entry_is_opened_or_made() {
    let _live = Live::enter();
    let dir = scratch("lock-directory-owner");
    let owner = fs::metadata(&dir).unwrap().uid();
    let other = owner ^ 1;
    let empty = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, other));
    let left_empty = names(&dir);
    let target = dir.join("missing-target");
    let entry = dir.join(format!("{BDF}.lock"));
    symlink(&target, &entry).unwrap();
    let linked = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, other));
    let opened = DeviceLock::acquire_expecting_owner(&dir, BDF, owner)
        .map(drop)
        .map_err(|error| error.raw_os_error());
    let target_absent = fs::symlink_metadata(&target).is_err();
    fs::remove_file(&entry).unwrap();
    let taken = [0o700, 0o300].map(|mode| {
        set_mode(&dir, mode);
        let first = DeviceLock::acquire_expecting_owner(&dir, BDF, owner);
        let second = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, owner));
        let outcome = (mode, kind(&first), second);
        drop(first);
        let _ = fs::remove_file(&entry);
        outcome
    });
    set_mode(&dir, 0o700);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        (empty, left_empty, linked, opened, target_absent),
        (
            Err(io::ErrorKind::PermissionDenied),
            Vec::<String>::new(),
            Err(io::ErrorKind::PermissionDenied),
            Err(Some(libc::ELOOP)),
            true
        )
    );
    assert_eq!(
        taken,
        [0o700, 0o300].map(|mode| (mode, Ok(()), Err(io::ErrorKind::WouldBlock)))
    );
}

#[test]
fn each_refused_state_of_the_lock_directory_path_keeps_its_code() {
    let base = scratch("lock-directory-states");
    symlink(base.join("absent"), base.join("dangling")).unwrap();
    fs::write(base.join("file"), "").unwrap();
    symlink(base.join("file"), base.join("to-file")).unwrap();
    let real = base.join("real");
    fs::create_dir(&real).unwrap();
    set_mode(&real, 0o700);
    symlink(&real, base.join("to-dir")).unwrap();
    for (name, mode) in [("group", 0o710), ("other", 0o701)] {
        fs::create_dir(base.join(name)).unwrap();
        set_mode(&base.join(name), mode);
    }
    let outcomes = ["dangling", "to-file", "to-dir", "group", "other"]
        .map(|name| (name, kind(&DeviceLock::acquire(&base.join(name), BDF))));
    let listed = names(&base);
    let file_len = fs::metadata(base.join("file")).unwrap().len();
    let held = ["real", "group", "other"].map(|name| names(&base.join(name)));
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        outcomes,
        [
            ("dangling", Err(io::ErrorKind::AlreadyExists)),
            ("to-file", Err(io::ErrorKind::AlreadyExists)),
            ("to-dir", Err(io::ErrorKind::PermissionDenied)),
            ("group", Err(io::ErrorKind::PermissionDenied)),
            ("other", Err(io::ErrorKind::PermissionDenied)),
        ]
    );
    assert_eq!(
        (listed, file_len, held),
        (
            [
                "dangling", "file", "group", "other", "real", "to-dir", "to-file"
            ]
            .map(String::from)
            .to_vec(),
            0,
            [Vec::<String>::new(), Vec::new(), Vec::new()]
        )
    );
}
