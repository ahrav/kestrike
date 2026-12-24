use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::run;
use crate::paths::tests::Scratch;

fn renamed(from: &Path, to: &Path) -> u8 {
    run(Path::new("."), &[OsString::from(from), OsString::from(to)])
}

#[test]
fn a_vacant_name_takes_the_file_and_the_source_name_is_gone() {
    let scratch = Scratch::new("rename-noreplace-vacant");
    let (from, to) = (scratch.0.join("staged"), scratch.0.join("copy"));
    std::fs::write(&from, "staged").unwrap();
    let inode = std::fs::metadata(&from).unwrap().ino();
    assert_eq!(renamed(&from, &to), 0);
    assert!(!from.exists() && !from.is_symlink());
    assert_eq!(std::fs::metadata(&to).unwrap().ino(), inode);
}

#[test]
fn an_entry_at_the_name_stands_and_the_source_stays() {
    let scratch = Scratch::new("rename-noreplace-occupied");
    let from = scratch.0.join("staged");
    std::fs::write(&from, "staged").unwrap();
    let file = scratch.0.join("file");
    std::fs::write(&file, "other").unwrap();
    let dangling = scratch.0.join("dangling");
    std::os::unix::fs::symlink("nowhere", &dangling).unwrap();
    let linked = scratch.0.join("linked");
    std::fs::hard_link(&from, &linked).unwrap();
    assert_eq!(renamed(&from, &file), 1, "another file");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "other");
    assert_eq!(renamed(&from, &dangling), 1, "a dangling link");
    assert_eq!(std::fs::read_link(&dangling).unwrap(), Path::new("nowhere"));
    assert_eq!(renamed(&from, &linked), 1, "a second name of the same file");
    for name in [&from, &linked] {
        assert_eq!(std::fs::read_to_string(name).unwrap(), "staged", "{name:?}");
    }
}

const APART: [&str; 3] = ["/dev/shm", "/tmp", "/var/tmp"];

/// Cross-device rename coverage requires a path in [`APART`] whose device ID differs from the scratch
/// directory's. The missing-source and usage checks run regardless of device availability.
#[test]
fn a_rename_the_kernel_refuses_moves_nothing() {
    let scratch = Scratch::new("rename-noreplace-refused");
    let from = scratch.0.join("staged");
    std::fs::write(&from, "staged").unwrap();
    let device = |path: &Path| std::fs::metadata(path).map(|status| status.dev()).ok();
    let near = device(&scratch.0).expect("the scratch directory's device");
    let apart = APART
        .iter()
        .map(Path::new)
        .find(|other| device(other).is_some_and(|other| other != near));
    if let Some(other) = apart {
        let other = Scratch::within(other, "rename-noreplace-apart");
        assert_ne!(device(&other.0), Some(near), "a second file system");
        let to = other.0.join("copy");
        assert_eq!(renamed(&from, &to), 2, "a rename across file systems");
        assert!(
            !to.exists() && !to.is_symlink(),
            "no copy stands at the name"
        );
    } else {
        eprintln!(
            "not run: the rename across file systems; each of {APART:?} is absent or lies on the scratch \
             directory's file system"
        );
    }
    assert_eq!(std::fs::read_to_string(&from).unwrap(), "staged");
    let to = scratch.0.join("copy");
    assert_eq!(renamed(&scratch.0.join("absent"), &to), 2);
    assert!(
        !to.exists() && !to.is_symlink(),
        "no entry stands at the name"
    );
    assert_eq!(run(Path::new("."), &[OsString::from("one")]), 2, "usage");
}
