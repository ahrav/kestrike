//! Each test removes its scratch directory before an outcome assertion can panic.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::fixture::{BDF, Live};
use super::lock::DeviceLock;

fn scratch(prefix: &str) -> PathBuf {
    let base = std::path::absolute(std::env::temp_dir()).unwrap();
    let dir = crate::scratch::own_dir(&base, prefix, 0o700);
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

type Taken = (
    u32,
    Result<(), io::ErrorKind>,
    Result<(), io::ErrorKind>,
    Result<(), io::ErrorKind>,
);

#[derive(Debug, PartialEq, Eq)]
struct Observed {
    unowned: Vec<Result<(), io::ErrorKind>>,
    left: Vec<String>,
    link_placed: bool,
    unowned_at_link: Vec<Result<(), io::ErrorKind>>,
    owned_at_link: Result<(), Option<i32>>,
    target_absent: bool,
    taken: [Taken; 2],
}

#[test]
fn a_lock_directory_another_user_owns_is_refused_before_a_lock_entry_is_opened_or_made() {
    let _live = Live::enter();
    let dir = scratch("lock-directory-owner");
    let owner = fs::metadata(&dir).unwrap().uid();
    let others: Vec<u32> = [0, owner.wrapping_add(1)]
        .into_iter()
        .filter(|&other| other != owner)
        .collect();
    let refused = |dir: &Path| {
        others
            .iter()
            .map(|&other| kind(&DeviceLock::acquire_expecting_owner(dir, BDF, other)))
            .collect::<Vec<_>>()
    };
    let unowned = refused(&dir);
    let left = names(&dir);
    let target = dir.join("missing-target");
    let entry = dir.join(format!("{BDF}.lock"));
    let link_placed = symlink(&target, &entry).is_ok();
    let unowned_at_link = refused(&dir);
    let owned_at_link = DeviceLock::acquire_expecting_owner(&dir, BDF, owner)
        .map(drop)
        .map_err(|error| error.raw_os_error());
    let target_absent = matches!(
        fs::symlink_metadata(&target),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    );
    let taken = [0o700, 0o300].map(|mode| {
        let _ = fs::remove_file(&entry);
        set_mode(&dir, mode);
        let listing = kind(&fs::read_dir(&dir));
        let first = DeviceLock::acquire_expecting_owner(&dir, BDF, owner);
        let second = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, owner));
        (mode, listing, kind(&first), second)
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
    let refusals = vec![Err(io::ErrorKind::PermissionDenied); others.len()];
    let listing = |mode| match mode {
        0o300 if owner != 0 => Err(io::ErrorKind::PermissionDenied),
        _ => Ok(()),
    };
    assert_eq!(
        observed,
        Observed {
            unowned: refusals.clone(),
            left: Vec::new(),
            link_placed: true,
            unowned_at_link: refusals,
            owned_at_link: Err(Some(libc::ELOOP)),
            target_absent: true,
            taken: [0o700, 0o300].map(|mode| (
                mode,
                listing(mode),
                Ok(()),
                Err(io::ErrorKind::WouldBlock)
            )),
        }
    );
}

const BITS: [u32; 6] = [0o040, 0o020, 0o010, 0o004, 0o002, 0o001];

const SEED: &[u8] = b"seed";

#[test]
fn each_refused_state_of_the_lock_directory_path_keeps_its_code() {
    let base = scratch("lock-directory-states");
    symlink(base.join("absent"), base.join("dangling")).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(base.join("file"))
        .unwrap()
        .write_all(SEED)
        .unwrap();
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
    let content = fs::read(base.join("file")).map_err(|error| error.kind());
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
        (listed, content, held, bit_entries),
        (
            expected,
            Ok(SEED.to_vec()),
            Vec::<String>::new(),
            std::array::from_fn(|_| Vec::new())
        )
    );
}

/// The lock directory's path fits `PATH_MAX`, but the joined entry path exceeds it.
#[test]
fn the_lock_entry_opens_in_the_checked_directory_where_its_joined_path_exceeds_path_max() {
    let _live = Live::enter();
    let base = scratch("lock-directory-long");
    let entry = format!("{BDF}.lock");
    let limit = usize::try_from(libc::PATH_MAX).unwrap();
    let mut dir = base.clone();
    while dir.as_os_str().len() < limit - 6 {
        let room = limit - 6 - dir.as_os_str().len() - 1;
        dir.push("d".repeat(room.clamp(1, 200)));
    }
    let length = dir.as_os_str().len();
    assert!(length < limit && length + 1 + entry.len() >= limit);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .unwrap();
    set_mode(&dir, 0o700);
    let by_path = fs::symlink_metadata(dir.join(&entry)).map_err(|error| error.raw_os_error());
    let first = DeviceLock::acquire(&dir, BDF);
    let second = kind(&DeviceLock::acquire(&dir, BDF));
    let listed = names(&dir);
    let taken = kind(&first);
    drop(first);
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        (by_path.map(drop), taken, second, listed),
        (
            Err(Some(libc::ENAMETOOLONG)),
            Ok(()),
            Err(io::ErrorKind::WouldBlock),
            vec![entry]
        )
    );
}
