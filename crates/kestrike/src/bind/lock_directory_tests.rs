//! Each test removes its scratch directory before an outcome assertion can panic.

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

type Taken = (u32, Result<(), io::ErrorKind>, Result<(), io::ErrorKind>);

#[derive(Debug, PartialEq, Eq)]
struct Observed {
    unowned: Result<(), io::ErrorKind>,
    left: Vec<String>,
    link_placed: bool,
    unowned_at_link: Result<(), io::ErrorKind>,
    owned_at_link: Result<(), Option<i32>>,
    target_absent: bool,
    taken: [Taken; 2],
}

#[test]
fn a_lock_directory_another_user_owns_is_refused_before_a_lock_entry_is_opened_or_made() {
    let _live = Live::enter();
    let dir = scratch("lock-directory-owner");
    let owner = fs::metadata(&dir).unwrap().uid();
    let other = owner ^ 1;
    let unowned = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, other));
    let left = names(&dir);
    let target = dir.join("missing-target");
    let entry = dir.join(format!("{BDF}.lock"));
    let link_placed = symlink(&target, &entry).is_ok();
    let unowned_at_link = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, other));
    let owned_at_link = DeviceLock::acquire_expecting_owner(&dir, BDF, owner)
        .map(drop)
        .map_err(|error| error.raw_os_error());
    let target_absent = fs::symlink_metadata(&target).is_err();
    let _ = fs::remove_file(&entry);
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
    let observed = Observed {
        unowned,
        left,
        link_placed,
        unowned_at_link,
        owned_at_link,
        target_absent,
        taken,
    };
    assert_eq!(
        observed,
        Observed {
            unowned: Err(io::ErrorKind::PermissionDenied),
            left: Vec::new(),
            link_placed: true,
            unowned_at_link: Err(io::ErrorKind::PermissionDenied),
            owned_at_link: Err(Some(libc::ELOOP)),
            target_absent: true,
            taken: [0o700, 0o300].map(|mode| (mode, Ok(()), Err(io::ErrorKind::WouldBlock))),
        }
    );
}

const BITS: [u32; 6] = [0o040, 0o020, 0o010, 0o004, 0o002, 0o001];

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
    let opened = BITS.map(|bit| format!("bit-{bit:03o}"));
    for (name, bit) in opened.iter().zip(BITS) {
        fs::create_dir(base.join(name)).unwrap();
        set_mode(&base.join(name), 0o700 | bit);
    }
    let links = ["dangling", "to-file", "to-dir"]
        .map(|name| (name, kind(&DeviceLock::acquire(&base.join(name), BDF))));
    let bits = opened
        .each_ref()
        .map(|name| kind(&DeviceLock::acquire(&base.join(name), BDF)));
    let listed = names(&base);
    let file_len = fs::metadata(base.join("file")).unwrap().len();
    let held = names(&real);
    let bit_entries = opened.each_ref().map(|name| names(&base.join(name)));
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        links,
        [
            ("dangling", Err(io::ErrorKind::AlreadyExists)),
            ("to-file", Err(io::ErrorKind::AlreadyExists)),
            ("to-dir", Err(io::ErrorKind::PermissionDenied)),
        ]
    );
    assert_eq!(bits, [Err(io::ErrorKind::PermissionDenied); 6]);
    let mut expected: Vec<String> = ["dangling", "file", "real", "to-dir", "to-file"]
        .map(String::from)
        .to_vec();
    expected.extend(opened);
    expected.sort();
    assert_eq!(
        (listed, file_len, held, bit_entries),
        (
            expected,
            0,
            Vec::<String>::new(),
            std::array::from_fn(|_| Vec::new())
        )
    );
}
