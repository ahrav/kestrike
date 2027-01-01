//! [`HeldDirectory`] requires each entry name to be a single normal path component free of NUL bytes and resolves
//! it relative to the held directory even after that directory moves.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use super::configfs_pin_tests::{
    MOUNT_FAILED, NO_MOUNT, in_a_copy, mount_code, own_user_namespace,
};
use super::fixture::{not_run, run_body};
use super::held_directory::{HeldDirectory, Place};

const CHILD_DEADLINE: Duration = Duration::from_secs(60);

fn scratch(name: &str) -> std::path::PathBuf {
    crate::scratch::own_dir(&super::fixture::temp_base(), &format!("held-{name}"), 0o700)
}

#[test]
fn a_name_that_is_no_single_component_is_refused_and_touches_no_entry() {
    let dir = scratch("component");
    fs::create_dir(dir.join("inner")).unwrap();
    fs::write(dir.join("inner/record"), b"kept").unwrap();
    fs::write(dir.join("record"), b"kept").unwrap();
    let held = HeldDirectory::open(&dir.join("inner")).unwrap();
    let absolute = fs::canonicalize(dir.join("record")).unwrap();
    let names: [&[u8]; 6] = [
        b"",
        b".",
        b"..",
        b"../record",
        absolute.as_os_str().as_bytes(),
        b"rec\0ord",
    ];
    let mut seen = Vec::new();
    for name in names {
        let name = OsStr::from_bytes(name);
        let kind = |result: std::io::Result<()>| result.map_err(|error| error.kind());
        seen.push([
            kind(held.entry(name, libc::O_RDONLY, 0).map(drop)),
            kind(held.target_metadata(name).map(drop)),
            kind(held.unlink(name)),
            kind(held.rename(OsStr::new("record"), name)),
            kind(held.rename(name, OsStr::new("record"))),
            kind(held.rename_noreplace(OsStr::new("record"), name)),
            kind(held.rename_noreplace(name, OsStr::new("absent"))),
        ]);
    }
    let kept = (
        fs::read(dir.join("record")).unwrap(),
        fs::read(dir.join("inner/record")).unwrap(),
    );
    fs::remove_dir_all(dir).unwrap();
    let refused = Err(ErrorKind::InvalidInput);
    assert_eq!(seen, [[refused; 7]; 6]);
    assert_eq!(kept, (b"kept".to_vec(), b"kept".to_vec()));
}

/// A dangling symbolic link at the target counts as a taken name, as a regular file does.
#[test]
fn a_no_replace_rename_moves_an_entry_to_a_free_name_and_refuses_a_taken_name_or_an_absent_source()
{
    let dir = scratch("no-replace");
    fs::write(dir.join("from"), b"the renamed entry").unwrap();
    fs::write(dir.join("taken"), b"the taken name's entry").unwrap();
    std::os::unix::fs::symlink("absent", dir.join("dangling")).unwrap();
    let held = HeldDirectory::open(&dir).unwrap();
    let rename = |from: &str, to: &str| {
        let renamed = held.rename_noreplace(OsStr::new(from), OsStr::new(to));
        renamed.map_err(|error| error.kind())
    };

    let onto_taken = [rename("from", "taken"), rename("from", "dangling")];
    let read = |name: &str| fs::read(dir.join(name)).map_err(|error| error.kind());
    let both = (read("from"), read("taken"));
    let link = fs::read_link(dir.join("dangling")).map_err(|error| error.kind());
    let onto_free = rename("from", "free");
    let moved = (read("from"), read("free"));
    let from_absent = rename("from", "elsewhere");
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(onto_taken, [Err(ErrorKind::AlreadyExists); 2]);
    assert_eq!(
        both,
        (
            Ok(b"the renamed entry".to_vec()),
            Ok(b"the taken name's entry".to_vec())
        )
    );
    assert_eq!(link, Ok(std::path::PathBuf::from("absent")));
    assert_eq!(onto_free, Ok(()));
    assert_eq!(
        moved,
        (Err(ErrorKind::NotFound), Ok(b"the renamed entry".to_vec()))
    );
    assert_eq!(from_absent, Err(ErrorKind::NotFound));
}

/// An exchange swaps two entries in one call: each name then links the other's file, by inode and by bytes,
/// and the directory holds the same two entries. An exchange with a name that links nothing is refused
/// `NotFound`, whichever side is absent, and a name that is no single component `InvalidInput`; behind each
/// refusal both entries stand under their own names and the absent name stays absent. The exchange acts in
/// the held directory behind a re-pointed path, and leaves the stand-in at that path as it stood.
#[test]
fn an_exchange_swaps_two_entries_by_inode_and_refuses_an_absent_name_with_both_as_they_stood() {
    use std::os::unix::fs::MetadataExt;
    let dir = scratch("exchange");
    let (held_at, aside) = (dir.join("state"), dir.join("aside"));
    fs::create_dir(&held_at).unwrap();
    fs::write(held_at.join("one"), b"the first entry").unwrap();
    fs::write(held_at.join("other"), b"the second entry").unwrap();
    let held = HeldDirectory::open(&held_at).unwrap();
    fs::rename(&held_at, &aside).unwrap();
    fs::create_dir(&held_at).unwrap();
    fs::write(held_at.join("one"), b"the stand-in's entry").unwrap();
    // The inode and the bytes a name of the held directory links, or `None` twice for an absent name.
    let seen = |name: &str| {
        let path = aside.join(name);
        let inode = fs::metadata(&path).ok().map(|meta| meta.ino());
        (inode, fs::read(&path).ok())
    };
    let exchange = |one: &str, other: &str| {
        let exchanged = held.exchange(OsStr::new(one), OsStr::new(other));
        exchanged.map_err(|error| error.kind())
    };

    let (first, second) = (seen("one"), seen("other"));
    let refused = [
        exchange("one", "absent"),
        exchange("absent", "one"),
        exchange("one", "../one"),
        exchange("", "other"),
    ];
    let stood = (seen("one"), seen("other"), seen("absent"));
    let exchanged = exchange("one", "other");
    let swapped = (seen("one"), seen("other"));
    let entries = fs::read_dir(&aside).unwrap().count();
    let stand_in = fs::read(held_at.join("one")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_ne!(first.0, second.0, "premise: two files");
    assert_eq!(
        (first.1.as_deref(), second.1.as_deref()),
        (
            Some(&b"the first entry"[..]),
            Some(&b"the second entry"[..])
        )
    );
    let (absent, component) = (Err(ErrorKind::NotFound), Err(ErrorKind::InvalidInput));
    assert_eq!(refused, [absent, absent, component, component]);
    assert_eq!(stood, (first.clone(), second.clone(), (None, None)));
    assert_eq!(exchanged, Ok(()));
    assert_eq!(swapped, (second, first), "each name links the other's file");
    assert_eq!(entries, 2, "the exchange removes no entry and makes none");
    assert_eq!(stand_in, b"the stand-in's entry");
}

/// The exchange's seam fails the calling thread's next exchange with the scripted errno ahead of the call, as
/// a file system without `RENAME_EXCHANGE` answers `EINVAL`: both names keep their entries, that one call
/// takes the seam, and the exchange behind it swaps them.
#[test]
fn a_scripted_refusal_of_the_exchange_leaves_both_names_and_the_next_exchange_swaps_them() {
    use super::held_directory::EXCHANGE_ERRNO;
    let dir = scratch("exchange-refused");
    fs::write(dir.join("one"), b"the first entry").unwrap();
    fs::write(dir.join("other"), b"the second entry").unwrap();
    let held = HeldDirectory::open(&dir).unwrap();
    let read = || (fs::read(dir.join("one")), fs::read(dir.join("other")));
    let bytes = |(one, other): (std::io::Result<Vec<u8>>, std::io::Result<Vec<u8>>)| {
        (one.unwrap(), other.unwrap())
    };

    EXCHANGE_ERRNO.set(Some(libc::EINVAL));
    let refused = held.exchange(OsStr::new("one"), OsStr::new("other"));
    let taken = EXCHANGE_ERRNO.take().is_none();
    let stood = bytes(read());
    let exchanged = held.exchange(OsStr::new("one"), OsStr::new("other"));
    let swapped = bytes(read());
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        refused.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EINVAL))
    );
    assert!(taken, "the refused exchange took the seam");
    let (first, second) = (b"the first entry".to_vec(), b"the second entry".to_vec());
    assert_eq!(stood, (first.clone(), second.clone()));
    assert_eq!(exchanged.map_err(|error| error.kind()), Ok(()));
    assert_eq!(swapped, (second, first));
}

#[test]
fn every_operation_stays_in_the_held_directory_behind_a_re_pointed_path() {
    let dir = scratch("re-pointed");
    let (held_at, aside) = (dir.join("state"), dir.join("aside"));
    fs::create_dir(&held_at).unwrap();
    fs::write(held_at.join("record"), b"the held directory's record").unwrap();
    let held = HeldDirectory::open(&held_at).unwrap();
    fs::rename(&held_at, &aside).unwrap();
    fs::create_dir(&held_at).unwrap();
    fs::write(held_at.join("record"), b"the stand-in's record").unwrap();
    fs::write(held_at.join("stand-in-only"), b"").unwrap();

    let names = held.names().unwrap();
    let length = held.link_metadata(OsStr::new("record")).unwrap().len();
    held.rename(OsStr::new("record"), OsStr::new("moved"))
        .unwrap();
    held.rename_noreplace(OsStr::new("moved"), OsStr::new("placed"))
        .unwrap();
    let moved = fs::read(aside.join("placed")).unwrap();
    held.unlink(OsStr::new("placed")).unwrap();
    held.readable().unwrap().sync_all().unwrap();

    let is_aside = held.is(&fs::metadata(&aside).unwrap()).unwrap();
    let is_named = held.is(&fs::metadata(&held_at).unwrap()).unwrap();
    let left = fs::read_dir(&aside).unwrap().count();
    let stand_in = fs::read(held_at.join("record")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(names, ["record"]);
    assert_eq!(length, b"the held directory's record".len() as u64);
    assert_eq!(moved, b"the held directory's record");
    assert_eq!((is_aside, is_named, left), (true, false, 0));
    assert_eq!(stand_in, b"the stand-in's record");
}

#[test]
fn a_bounded_listing_returns_the_names_at_its_limit_and_refuses_one_name_past_it() {
    let dir = scratch("bounded-listing");
    for name in ["kept-1", "kept-2", "dropped"] {
        fs::write(dir.join(name), b"").unwrap();
    }
    let held = HeldDirectory::open(&dir).unwrap();
    let listed = |limit: usize| {
        let mut calls = 0;
        let names = held.names_within(limit, |name| {
            calls += 1;
            name.starts_with(b"kept")
        });
        let names = names.map(|mut names| {
            names.sort();
            names
        });
        (
            names.map_err(|error| (error.kind(), error.to_string())),
            calls,
        )
    };
    let seen = [4, 3, 2, 0].map(listed);
    fs::remove_dir_all(dir).unwrap();
    let names = vec![
        std::ffi::OsString::from("kept-1"),
        std::ffi::OsString::from("kept-2"),
    ];
    let past = |limit: usize| {
        Err((
            ErrorKind::Other,
            format!("the listing holds more than {limit} entries"),
        ))
    };
    assert_eq!(
        seen,
        [
            (Ok(names.clone()), 3),
            (Ok(names), 3),
            (past(2), 2),
            (past(0), 0)
        ],
        "(the listing of three entries, the calls of its filter) under a limit of four, three, two and no names"
    );
}

#[test]
fn the_parent_is_the_directory_above_the_held_one_where_it_stands_and_the_root_is_its_own() {
    let dir = scratch("parent");
    let (first, second) = (dir.join("first"), dir.join("second"));
    fs::create_dir_all(first.join("held")).unwrap();
    fs::create_dir(&second).unwrap();
    let held = HeldDirectory::open(&first.join("held")).unwrap();
    let above = |directory: &Path| {
        let parent = held.parent().unwrap();
        parent.is(&fs::metadata(directory).unwrap()).unwrap()
    };
    let before = (above(&first), above(&second));
    fs::rename(first.join("held"), second.join("held")).unwrap();
    let after = (above(&first), above(&second));
    let root = HeldDirectory::open(Path::new("/")).unwrap();
    let own = root
        .parent()
        .unwrap()
        .is(&root.metadata().unwrap())
        .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        (before, after, own),
        ((true, false), (false, true), true),
        "(the parent is (`first`, `second`) before the held directory moves, the same behind its move, the \
         root's parent is the root)"
    );
}

#[test]
fn a_place_is_the_directory_s_device_and_inode_with_the_id_of_its_mount() {
    use std::os::unix::fs::MetadataExt;
    fn listed(held: &HeldDirectory) -> u64 {
        let info = held
            .anchored()
            .to_str()
            .unwrap()
            .replace("/fd/", "/fdinfo/");
        let info = fs::read_to_string(info).unwrap();
        let id = info.lines().find_map(|line| line.strip_prefix("mnt_id:\t"));
        id.unwrap().parse().unwrap()
    }
    let dir = scratch("place");
    fs::create_dir(dir.join("held")).unwrap();
    let held = HeldDirectory::open(&dir.join("held")).unwrap();
    let other = HeldDirectory::open(Path::new("/proc")).unwrap();
    let (place, above, elsewhere) = (
        held.place().unwrap(),
        held.parent().unwrap().place().unwrap(),
        other.place().unwrap(),
    );
    let meta = fs::metadata(dir.join("held")).unwrap();
    let listed = (listed(&held), listed(&other));
    let root = HeldDirectory::open(Path::new("/")).unwrap();
    let own = root.parent().unwrap().place().unwrap() == root.place().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_ne!(
        listed.0, listed.1,
        "the premise: the kernel lists the scratch directory and `/proc` on two mounts"
    );
    let twin = Place {
        mount: place.mount ^ 1,
        ..place
    };
    assert_ne!(
        place, twin,
        "two places of one device and inode whose mount IDs differ"
    );
    assert_eq!(
        (
            (place.dev, place.ino),
            (place.mount, elsewhere.mount),
            place.mount == above.mount,
            place == above,
            own
        ),
        ((meta.dev(), meta.ino()), listed, true, false, true),
        "((the place's device and inode), (its mount ID, the mount ID of `/proc`'s place) against the IDs \
         the kernel lists for the two descriptors, it shares its parent's mount ID, it equals its parent's \
         place, the root's place equals its parent's)"
    );
}

#[test]
fn a_path_that_continues_past_its_last_name_or_has_none_holds_no_directory() {
    let dir = scratch("containing");
    fs::write(dir.join("record"), b"kept").unwrap();
    let mut seen = Vec::new();
    for tail in ["record/", "record/.", "..", ""] {
        let path = format!("{}/{tail}", dir.display());
        seen.push(
            HeldDirectory::containing(Path::new(&path))
                .map(drop)
                .map_err(|error| error.kind()),
        );
    }
    let plain = dir.join("record");
    let (held, name) = HeldDirectory::containing(&plain).unwrap();
    let named = (name == OsStr::new("record")) && held.is(&fs::metadata(&dir).unwrap()).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(seen, [Err(ErrorKind::InvalidInput); 4]);
    assert!(
        named,
        "a plain path holds its parent and returns its last name"
    );
}

#[test]
fn a_record_write_under_a_name_that_is_no_single_component_touches_no_staging_entry() {
    use std::os::unix::fs::MetadataExt;
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (name, sentinel) in [
        (".", "..tmp"),
        ("", ".tmp"),
        ("..", "...tmp"),
        ("a/b", "b.tmp"),
    ] {
        let dir = scratch("staging-name");
        fs::create_dir(dir.join("a")).unwrap();
        let staging = match name {
            "a/b" => dir.join("a").join(sentinel),
            _ => dir.join(sentinel),
        };
        fs::write(&staging, b"kept").unwrap();
        let inode = fs::metadata(&staging).unwrap().ino();
        let held = HeldDirectory::open(&dir).unwrap();
        let written = super::Mappings::write_bytes_in(&held, OsStr::new(name), b"written");
        let left = (
            fs::read(&staging).ok(),
            fs::metadata(&staging).ok().map(|meta| meta.ino()),
        );
        fs::remove_dir_all(&dir).unwrap();
        seen.push((name, written.map_err(|error| error.kind()), left));
        expected.push((
            name,
            Err(ErrorKind::InvalidInput),
            (Some(b"kept".to_vec()), Some(inode)),
        ));
    }
    assert_eq!(
        seen, expected,
        "(name, the write, (the sentinel's bytes, its inode))"
    );
}

/// If every attempt returns `EINTR`, a descriptor-relative open returns the last `EINTR` after `OPEN_RETRIES` retries.
/// The open returns the file even if only the final retry succeeds.
#[test]
fn an_open_that_every_attempt_interrupts_returns_interrupted_once_its_retries_are_spent() {
    use super::held_directory::INTERRUPTED;
    type Open = fn(&HeldDirectory) -> std::io::Result<()>;
    let opens: [(&str, Open); 9] = [
        ("entry", |held| {
            held.entry(OsStr::new("record"), libc::O_RDONLY, 0)
                .map(drop)
        }),
        ("entry that creates", |held| {
            let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
            held.entry(OsStr::new("created"), flags, 0o600).map(drop)
        }),
        ("link_metadata", |held| {
            held.link_metadata(OsStr::new("record")).map(drop)
        }),
        ("subdirectory", |held| {
            held.subdirectory(OsStr::new("inner")).map(drop)
        }),
        ("target_metadata", |held| {
            held.target_metadata(OsStr::new("record")).map(drop)
        }),
        ("parent", |held| held.parent().map(drop)),
        ("readable", |held| held.readable().map(drop)),
        ("unnamed", |held| held.unnamed_with(0o600).map(drop)),
        ("names", |held| held.names().map(drop)),
    ];
    let attempts = 9;
    let interrupted = Err((ErrorKind::Interrupted, Some(libc::EINTR)));
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (open, call) in opens {
        for (scripted, answer) in [
            (0, Ok(())),
            (8, Ok(())),
            (9, interrupted),
            (12, interrupted),
        ] {
            let dir = scratch("interrupted-open");
            fs::create_dir(dir.join("inner")).unwrap();
            fs::write(dir.join("record"), b"kept").unwrap();
            let held = HeldDirectory::open(&dir).unwrap();
            INTERRUPTED.set(scripted);
            let opened = call(&held).map_err(|error| (error.kind(), error.raw_os_error()));
            let made = scripted - INTERRUPTED.replace(0);
            let created = dir.join("created").exists();
            fs::remove_dir_all(&dir).unwrap();
            seen.push((open, scripted, opened, made, created));
            let creates = open == "entry that creates" && answer.is_ok();
            expected.push((open, scripted, answer, scripted.min(attempts), creates));
        }
    }
    assert_eq!(
        seen, expected,
        "(the open, the attempts scripted to end with EINTR, the open's answer, the interrupted attempts it made, \
         whether the created entry stands)"
    );
}

#[test]
fn an_unnamed_file_takes_writes_and_holds_no_name_in_the_held_directory() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let dir = scratch("unnamed");
    let held = HeldDirectory::open(&dir).unwrap();
    let mut file = held.unnamed_with(0o600).unwrap();
    let written = file.write_all(b"staged").map_err(|error| error.kind());
    let own = file.metadata().unwrap();
    let entries = fs::read_dir(&dir).unwrap().count();
    let refused = held
        .entry(OsStr::new("."), libc::O_WRONLY | libc::O_TMPFILE, 0o600)
        .map(drop)
        .map_err(|error| error.kind());
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        (written, own.is_file(), own.len(), own.nlink(), entries),
        (Ok(()), true, 6, 0, 0),
        "(the write, a regular file, its length, its link count, the directory's entries)"
    );
    assert_eq!(
        refused,
        Err(ErrorKind::InvalidInput),
        "an entry name of `.` is refused, so the unnamed open is the method's alone"
    );
}

pub(crate) const DEFAULT_ACL: &std::ffi::CStr = c"system.posix_acl_default";

/// `OWNER_ALONE` encodes a version 2 default ACL with owner, owning-group and other entries:
/// `user::rw-,group::---,other::---`. Each entry holds a tag, permission bits and the undefined ID.
pub(crate) const OWNER_ALONE: [u8; 28] = [
    2, 0, 0, 0, 1, 0, 6, 0, 255, 255, 255, 255, 4, 0, 0, 0, 255, 255, 255, 255, 32, 0, 0, 0, 255,
    255, 255, 255,
];

pub(crate) fn default_acl(directory: &Path, acl: &[u8]) -> std::io::Result<()> {
    let path = std::ffi::CString::new(directory.as_os_str().as_bytes()).unwrap();
    // SAFETY: `path` and the attribute's name are NUL-terminated strings and `acl` is readable for its length;
    // each outlives the call.
    let set = unsafe {
        libc::setxattr(
            path.as_ptr(),
            DEFAULT_ACL.as_ptr(),
            acl.as_ptr().cast(),
            acl.len(),
            0,
        )
    };
    if set != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn unread_acl(path: &Path) -> Option<i32> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `path` and the attribute's name are NUL-terminated strings that outlive the call, and a null
    // buffer of size 0 asks for the attribute's size alone.
    let size =
        unsafe { libc::getxattr(path.as_ptr(), DEFAULT_ACL.as_ptr(), std::ptr::null_mut(), 0) };
    (size < 0).then(|| std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
}

#[test]
fn a_directory_inherits_an_acl_only_where_its_default_acl_holds_bytes() {
    let dir = scratch("default-acl");
    let held = HeldDirectory::open(&dir).unwrap();
    let inherits = |held: &HeldDirectory| held.inherits_acl().map_err(|error| error.kind());
    let plain = (unread_acl(&dir), inherits(&held));
    let procfs = Path::new("/proc");
    let unsupported = (
        unread_acl(procfs),
        inherits(&HeldDirectory::open(procfs).unwrap()),
    );
    let set = default_acl(&dir, &OWNER_ALONE).map_err(|error| error.raw_os_error());
    let carried = (unread_acl(&dir), inherits(&held));
    let emptied = default_acl(&dir, &[]).map_err(|error| error.raw_os_error());
    let removed = (unread_acl(&dir), inherits(&held));
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        unsupported,
        (Some(libc::EOPNOTSUPP), Ok(false)),
        "(premise: procfs answers the attribute's read with `EOPNOTSUPP`, the answer)"
    );
    if set == Err(Some(libc::EOPNOTSUPP)) {
        assert_eq!(plain, (Some(libc::EOPNOTSUPP), Ok(false)));
        not_run("the scratch file system refuses a default ACL");
        return;
    }
    assert_eq!(
        (plain, set, carried, emptied, removed),
        (
            (Some(libc::ENODATA), Ok(false)),
            Ok(()),
            (None, Ok(true)),
            Ok(()),
            (Some(libc::ENODATA), Ok(false)),
        ),
        "((premise: a directory with no default ACL answers the read with `ENODATA`, the answer), the set of \
         a default ACL, (the read's error behind it, the answer), the set of no bytes, which removes the ACL, \
         (the read's error behind it, the answer))"
    );
}

#[test]
fn a_link_names_an_unnamed_file_in_the_held_directory_once_and_replaces_no_entry() {
    let dir = scratch("link");
    let (first, moved) = (dir.join("first"), dir.join("moved"));
    fs::create_dir(&first).unwrap();
    let held = HeldDirectory::open(&first).unwrap();
    fs::rename(&first, &moved).unwrap();
    fs::create_dir(&first).unwrap();
    fs::write(moved.join("taken"), b"kept").unwrap();
    let file = held.unnamed_with(0o600).unwrap();
    let link = |name: &str| {
        held.link(&file, OsStr::new(name))
            .map_err(|error| error.kind())
    };
    let made = [
        link("named"),
        link("named"),
        link("taken"),
        link("a/b"),
        link(".."),
    ];
    let linked = held.links(OsStr::new("named"), &file).ok();
    let kept = fs::read(moved.join("taken")).unwrap();
    let entries = [&moved, &first].map(|at| fs::read_dir(at).unwrap().count());
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        made,
        [
            Ok(()),
            Err(ErrorKind::AlreadyExists),
            Err(ErrorKind::AlreadyExists),
            Err(ErrorKind::InvalidInput),
            Err(ErrorKind::InvalidInput),
        ],
        "a link at (a free name, the same name again, a taken name, a path of two components, `..`)"
    );
    assert_eq!(
        (linked, kept.as_slice(), entries),
        (Some(true), &b"kept"[..], [2, 0]),
        "(the free name links the file, the taken name's bytes, the entries of the held directory and of the \
         directory that took its path)"
    );
}

#[test]
fn an_open_error_other_than_eintr_returns_from_the_one_call_that_met_it() {
    use super::held_directory::{CALLS, INTERRUPTED};
    let dir = scratch("open-error");
    let held = HeldDirectory::open(&dir).unwrap();
    let mut seen = Vec::new();
    for scripted in [0, 2] {
        INTERRUPTED.set(scripted);
        CALLS.set(0);
        let opened = held
            .entry(OsStr::new("absent"), libc::O_RDONLY, 0)
            .map(drop)
            .map_err(|error| (error.kind(), error.raw_os_error()));
        let made = scripted - INTERRUPTED.replace(0);
        seen.push((scripted, opened, made, CALLS.replace(0)));
    }
    fs::remove_dir_all(&dir).unwrap();
    let absent = Err((ErrorKind::NotFound, Some(libc::ENOENT)));
    assert_eq!(
        seen,
        [(0, absent, 0, 1), (2, absent, 2, 1)],
        "(the attempts scripted to end with EINTR, the open's answer, the interrupted attempts it made, its \
         `openat` calls)"
    );
}

#[test]
fn a_place_is_taken_only_from_an_answer_that_holds_the_mount_id_and_the_inode() {
    let answer = |mask: u32| {
        // SAFETY: `statx` is a record of plain integers, for which zero is a valid value.
        let mut found: libc::statx = unsafe { std::mem::zeroed() };
        (found.stx_mask, found.stx_mnt_id, found.stx_ino) = (mask, 7, 9);
        (found.stx_dev_major, found.stx_dev_minor) = (8, 1);
        Place::read(&found).map_err(|error| error.kind())
    };
    let whole = libc::STATX_MNT_ID | libc::STATX_INO;
    let read = [
        0,
        libc::STATX_INO,
        libc::STATX_MNT_ID,
        libc::STATX_BASIC_STATS,
        whole,
        whole | libc::STATX_BASIC_STATS,
    ]
    .map(answer);
    let place = Place {
        mount: 7,
        dev: libc::makedev(8, 1),
        ino: 9,
    };
    let refused = Err(ErrorKind::Unsupported);
    assert_eq!(
        read,
        [refused, refused, refused, refused, Ok(place), Ok(place)],
        "the place read from an answer whose mask holds (nothing, the inode alone, the mount ID alone, the \
         basic fields, which hold the inode and no mount ID, both, both among the basic fields)"
    );
}

fn statx_error(path: &Path, flags: libc::c_int) -> Option<i32> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: `path` is NUL-terminated and outlives the call, and `found` is writable for one `statx` record.
    let result = unsafe {
        libc::statx(
            libc::AT_FDCWD,
            path.as_ptr(),
            flags,
            libc::STATX_INO,
            found.as_mut_ptr(),
        )
    };
    (result != 0).then(|| std::io::Error::last_os_error().raw_os_error().unwrap())
}

/// Installs a seccomp filter that returns `EIO` for every `statx` of the calling thread whose flags lack
/// `AT_STATX_DONT_SYNC`. The filter lasts for the thread's life.
fn fail_a_statx_without_dont_sync() {
    let statement = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    };
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    // `seccomp_data` holds the system call's number in its first word and the call's third argument, the
    // `statx` flags, in the 64-bit word at offset 32, low half first on a little-endian target.
    let flags = if cfg!(target_endian = "big") { 36 } else { 32 };
    let filter = [
        statement(load, 0, 0, 0),
        statement(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            0,
            3,
            libc::SYS_statx as u32,
        ),
        statement(load, 0, 0, flags),
        statement(
            libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K,
            1,
            0,
            libc::AT_STATX_DONT_SYNC as u32,
        ),
        statement(
            libc::BPF_RET,
            0,
            0,
            libc::SECCOMP_RET_ERRNO | libc::EIO as u32,
        ),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    crate::seccomp::install(&filter, 0);
}

/// A dedicated child isolates filter installation from the test runner.
#[test]
fn a_place_is_read_by_a_statx_that_carries_dont_sync() {
    crate::exact_child::run(
        "bind::held_directory_tests::a_place_is_read_by_a_statx_that_carries_dont_sync",
        CHILD_DEADLINE,
        || {
            let dir = scratch("dont-sync");
            let held = HeldDirectory::open(&dir).unwrap();
            let unfiltered = held.place().map_err(|error| error.raw_os_error());
            let filtered = std::thread::scope(|scope| {
                let filtered = scope.spawn(|| {
                    fail_a_statx_without_dont_sync();
                    (
                        statx_error(&dir, 0),
                        statx_error(&dir, libc::AT_STATX_DONT_SYNC),
                        held.place().map_err(|error| error.raw_os_error()),
                    )
                });
                filtered.join().unwrap()
            });
            fs::remove_dir_all(&dir).unwrap();
            assert!(unfiltered.is_ok(), "premise: {unfiltered:?}");
            assert_eq!(
                filtered,
                (Some(libc::EIO), None, unfiltered),
                "under the filter: (the premise, a statx with no flag fails, the premise, a statx with \
                 `AT_STATX_DONT_SYNC` passes, the place)"
            );
        },
    );
}

const ANOTHER_FILE: i32 = 20;
const ONE_MOUNT: i32 = 21;
const EQUAL_PLACES: i32 = 22;

fn bound_places(first: &Path, second: &Path) -> i32 {
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    if let Err(code) = mount_code(first, second, c"", libc::MS_BIND) {
        return code;
    }
    let [first, second] =
        [first, second].map(|path| HeldDirectory::open(path).unwrap().place().unwrap());
    if (first.dev, first.ino) != (second.dev, second.ino) {
        ANOTHER_FILE
    } else if first.mount == second.mount {
        ONE_MOUNT
    } else if first == second {
        EQUAL_PLACES
    } else {
        0
    }
}

#[test]
fn a_directory_bound_at_a_second_path_has_two_places_of_one_device_and_inode() {
    run_body(
        "bind::held_directory_tests::a_directory_bound_at_a_second_path_has_two_places_of_one_device_and_inode",
        CHILD_DEADLINE,
        || {
            let dir = scratch("bound");
            let (first, second) = (dir.join("first"), dir.join("second"));
            fs::create_dir(&first).unwrap();
            fs::create_dir(&second).unwrap();
            let outcome = in_a_copy(|| bound_places(&first, &second));
            fs::remove_dir_all(&dir).unwrap();
            match outcome {
                0 => {}
                NO_MOUNT => not_run("this host refuses a mount in a user and mount namespace"),
                MOUNT_FAILED => {
                    panic!("premise: the bind fails with an error other than a refusal")
                }
                ANOTHER_FILE => panic!("premise: the bind has the device and inode of its source"),
                ONE_MOUNT => panic!("the places of the two paths carry one mount ID"),
                EQUAL_PLACES => {
                    panic!("two places of one device and inode on two mounts are equal")
                }
                code => panic!("the copy exited {code}"),
            }
        },
    );
}

#[test]
fn a_link_names_an_unnamed_file_at_a_free_name_and_refuses_a_dangling_link_or_a_directory_there() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let dir = scratch("unnamed-link");
    let held = HeldDirectory::open(&dir).unwrap();
    let mut file = held.unnamed().unwrap();
    file.write_all(b"the staged record").unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "an unnamed file");
    std::os::unix::fs::symlink("nowhere", dir.join("dangling.tmp")).unwrap();
    fs::create_dir(dir.join("directory.tmp")).unwrap();
    let refused = ["dangling.tmp", "directory.tmp"].map(|name| {
        let linked = held.link(&file, OsStr::new(name));
        linked.map_err(|error| error.kind())
    });
    held.link(&file, OsStr::new("record.tmp")).unwrap();
    let staged = fs::symlink_metadata(dir.join("record.tmp")).unwrap();
    let own = file.metadata().unwrap();
    let kept = (
        fs::read_link(dir.join("dangling.tmp")).unwrap(),
        fs::symlink_metadata(dir.join("directory.tmp"))
            .unwrap()
            .is_dir(),
        fs::read(dir.join("record.tmp")).unwrap(),
    );
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(refused, [Err(ErrorKind::AlreadyExists); 2]);
    assert_eq!(
        kept,
        ("nowhere".into(), true, b"the staged record".to_vec()),
        "(the link's target, the directory, the linked file's bytes)"
    );
    assert_eq!(
        (staged.dev(), staged.ino(), staged.mode() & 0o777),
        (own.dev(), own.ino(), 0o600)
    );
}

#[test]
fn a_record_read_by_path_returns_its_bytes_where_statx_omits_the_mount_id() {
    let dir = scratch("no-mount-id");
    let path = dir.join("record");
    fs::write(&path, b"the record").unwrap();
    super::held_directory::UNREPORTED.set(libc::STATX_MNT_ID);
    let read = super::Mappings::read_bytes(&path, 64, |_| true);
    super::held_directory::UNREPORTED.set(0);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        read.map_err(|error| error.to_string()),
        Ok(b"the record".to_vec()),
        "a read by path of a regular file whose mount ID the kernel omits"
    );
}

type Open = fn(&HeldDirectory, &OsStr, bool) -> std::io::Result<fs::File>;

#[test]
fn a_name_replaced_between_the_pin_and_the_reopen_is_read_as_the_pinned_entry_alone() {
    a_replaced_name_reads_as_the_pin(HeldDirectory::regular);
}

#[test]
fn a_name_replaced_between_the_pin_and_the_placed_reopen_is_read_as_the_pinned_entry_alone() {
    a_replaced_name_reads_as_the_pin(HeldDirectory::regular_placed);
}

#[test]
fn a_path_replaced_between_the_pin_and_the_reopen_is_read_as_the_pinned_entry_alone() {
    a_replaced_name_reads_as_the_pin(|held, name, write| {
        HeldDirectory::regular_at(&held.anchored().join(name), write)
    });
}

fn a_replaced_name_reads_as_the_pin(open: Open) {
    use std::io::Read;

    use super::held_directory::PINNED;
    let mut seen = Vec::new();
    for pinned_fifo in [true, false] {
        let dir = scratch("replaced");
        let (record, other) = (dir.join("record"), dir.join("other"));
        match pinned_fifo {
            true => super::fixture::make_fifo(&record),
            false => fs::write(&record, b"the pinned file").unwrap(),
        }
        fs::write(&other, b"the new file").unwrap();
        let held = HeldDirectory::open(&dir).unwrap();
        let (from, to) = (other.clone(), record.clone());
        PINNED.set(Some(Box::new(move || fs::rename(&from, &to).unwrap())));
        let mut opened = None;
        let new_opened = super::fixture::data_opened(&other, || {
            opened = Some(open(&held, OsStr::new("record"), false));
        });
        let renamed = PINNED.take().is_none();
        let read = opened
            .unwrap()
            .map_err(|error| error.kind())
            .map(|mut file| {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).unwrap();
                bytes
            });
        let named = super::host::Host::bytes_of(&record, 64);
        fs::remove_dir_all(&dir).unwrap();
        seen.push((pinned_fifo, read, new_opened, renamed, named));
    }
    assert_eq!(
        seen,
        [
            (
                true,
                Err(ErrorKind::InvalidData),
                false,
                true,
                Some(b"the new file".to_vec())
            ),
            (
                false,
                Ok(b"the pinned file".to_vec()),
                false,
                true,
                Some(b"the new file".to_vec())
            ),
        ],
        "(a FIFO was pinned, the read, a data open of the new file, the rename ran behind the pin, the bytes of a \
         regular file under the name behind the read)"
    );
}

#[test]
fn a_pin_by_path_makes_its_open_through_the_bounded_loop_and_returns_interrupted_once_its_retries_are_spent()
 {
    use super::held_directory::{CALLS, INTERRUPTED};
    let interrupted = Err((ErrorKind::Interrupted, Some(libc::EINTR)));
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (scripted, answer, calls) in [
        (0, Ok(()), 2),
        (8, Ok(()), 2),
        (9, interrupted, 0),
        (12, interrupted, 0),
    ] {
        let dir = scratch("interrupted-pin");
        fs::write(dir.join("record"), b"kept").unwrap();
        CALLS.set(0);
        INTERRUPTED.set(scripted);
        let opened = HeldDirectory::regular_at(&dir.join("record"), false)
            .map(drop)
            .map_err(|error| (error.kind(), error.raw_os_error()));
        let made = scripted - INTERRUPTED.replace(0);
        fs::remove_dir_all(&dir).unwrap();
        seen.push((scripted, opened, made, CALLS.replace(0)));
        expected.push((scripted, answer, scripted.min(9), calls));
    }
    assert_eq!(
        seen, expected,
        "(the attempts scripted to end with EINTR, the open's answer, the interrupted attempts made, the open \
         calls the loop made: one for the pin and one for the reopen)"
    );
}

#[test]
fn a_reopen_that_every_attempt_interrupts_returns_interrupted_once_its_retries_are_spent() {
    use super::held_directory::{INTERRUPTED, PINNED};
    let interrupted = Err((ErrorKind::Interrupted, Some(libc::EINTR)));
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for write in [false, true] {
        for (scripted, answer) in [
            (0, Ok(())),
            (8, Ok(())),
            (9, interrupted),
            (12, interrupted),
        ] {
            let dir = scratch("interrupted-reopen");
            fs::write(dir.join("record"), b"kept").unwrap();
            let held = HeldDirectory::open(&dir).unwrap();
            PINNED.set(Some(Box::new(move || INTERRUPTED.set(scripted))));
            let opened = held
                .regular(OsStr::new("record"), write)
                .map(drop)
                .map_err(|error| (error.kind(), error.raw_os_error()));
            let made = scripted - INTERRUPTED.replace(0);
            fs::remove_dir_all(&dir).unwrap();
            seen.push((write, scripted, opened, made));
            expected.push((write, scripted, answer, scripted.min(9)));
        }
    }
    assert_eq!(
        seen, expected,
        "(a write open, the reopen's attempts scripted to end with EINTR, the open's answer, the interrupted \
         attempts the reopen made)"
    );
}

#[test]
fn a_record_read_opens_only_a_regular_file_for_data_and_keeps_each_reader_s_errors() {
    use super::mappings::Mappings;
    let dir = scratch("regular");
    fs::write(dir.join("record"), b"the record").unwrap();
    fs::create_dir(dir.join("directory")).unwrap();
    std::os::unix::fs::symlink("record", dir.join("link")).unwrap();
    super::fixture::make_fifo(&dir.join("fifo"));
    super::fixture::make_socket(&dir.join("socket"));
    let held = HeldDirectory::open(&dir).unwrap();
    let kind = |opened: std::io::Result<fs::File>| {
        opened
            .map(drop)
            .map_err(|error| format!("{:?}", error.kind()))
    };
    let mut seen = Vec::new();
    for (name, write) in [
        ("record", false),
        ("record", true),
        ("absent", false),
        ("link", false),
        ("directory", false),
        ("directory", true),
        ("fifo", false),
        ("fifo", true),
        ("socket", false),
    ] {
        let at = dir.join(name);
        let mut answers = Vec::new();
        let mut act = || {
            answers.push(kind(held.regular(OsStr::new(name), write)));
            answers.push(kind(HeldDirectory::regular_at(&at, write)));
            if !write {
                answers.push(
                    Mappings::read_bytes(&at, 64, |_| true)
                        .map(drop)
                        .map_err(|error| format!("{:?}", error.kind())),
                );
                answers.push(
                    Mappings::read_bytes_in(&held, OsStr::new(name), 64, |_| true)
                        .map(drop)
                        .map_err(|error| format!("{:?}", error.kind())),
                );
            }
        };
        let opened = match name {
            "absent" => {
                act();
                false
            }
            _ => super::fixture::data_opened(&at, &mut act),
        };
        seen.push((name, write, opened, answers));
    }
    let tells = super::fixture::watch_tells_a_pin(&dir.join("fifo"));
    fs::remove_dir_all(&dir).unwrap();
    assert!(tells, "{}", super::fixture::NO_WATCH);
    let all = |answer: Result<(), &str>, write: bool| {
        let answer = answer.map_err(str::to_owned);
        match write {
            true => vec![answer; 2],
            false => vec![answer; 4],
        }
    };
    assert_eq!(
        seen,
        [
            ("record", false, true, all(Ok(()), false)),
            ("record", true, true, all(Ok(()), true)),
            ("absent", false, false, all(Err("NotFound"), false)),
            ("link", false, false, all(Err("FilesystemLoop"), false)),
            ("directory", false, false, all(Err("InvalidData"), false)),
            ("directory", true, false, all(Err("IsADirectory"), true)),
            ("fifo", false, false, all(Err("InvalidData"), false)),
            ("fifo", true, false, all(Err("InvalidData"), true)),
            ("socket", false, false, all(Err("InvalidData"), false)),
        ],
        "(the entry, a write open, a data open of the entry, each reader's answer)"
    );
}

#[test]
fn an_open_by_path_holds_o_path_and_the_final_link_itself_under_o_nofollow() {
    use std::os::fd::AsRawFd;

    use super::fixture::flags_of;
    use super::held_directory::{CALLS, opened_path};
    let dir = scratch("path-descriptor");
    std::os::unix::fs::symlink(&dir, dir.join("link")).unwrap();
    let held = |opened: std::io::Result<fs::File>| {
        opened.map_err(|error| error.raw_os_error()).map(|file| {
            let flags = flags_of(file.as_raw_fd());
            let link = file.metadata().unwrap().file_type().is_symlink();
            (flags & libc::O_PATH != 0, link)
        })
    };
    CALLS.set(0);
    let directory = held(opened_path(&dir, libc::O_PATH | libc::O_DIRECTORY, 0));
    let pin = libc::O_PATH | libc::O_NOFOLLOW;
    let link = held(opened_path(&dir.join("link"), pin, 0));
    let by_path = CALLS.replace(0);
    let held_directory = HeldDirectory::open(&dir)
        .map(drop)
        .map_err(|error| error.kind());
    let by_open = CALLS.replace(0);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        (directory, link, by_path),
        (Ok((true, false)), Ok((true, true)), 2),
        "(the descriptor's status flags hold `O_PATH`, it holds a symbolic link) for [a directory under \
         `O_DIRECTORY`, a link to it under `O_NOFOLLOW`], and the module's `openat` calls of the two opens: an \
         open that lost `O_PATH` fails on the link with `ELOOP`, and an open through the standard library's \
         options counts no call"
    );
    assert_eq!(
        (held_directory, by_open),
        (Ok(()), 1),
        "(the held directory's open, the module's `openat` calls it made)"
    );
}

/// `/proc/self/mountinfo` lists each mount's ID in its first field and its parent mount's ID in its second. The
/// parent of the mount at `/proc` is the mount that holds the directory `/`.
#[test]
fn a_placement_refusal_prints_the_mount_id_of_the_entry_and_then_its_directory_s() {
    let table = fs::read_to_string("/proc/self/mountinfo").unwrap();
    let listed: Vec<[&str; 2]> = (table.lines())
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let ids = [fields.next()?, fields.next()?];
            (fields.nth(2)? == "/proc").then_some(ids)
        })
        .collect();
    let [[entry, directory]] = listed[..] else {
        panic!("premise: the mount table lists one mount at /proc: {listed:?}");
    };
    let root = HeldDirectory::open(Path::new("/")).unwrap();
    let refused = root.placed(OsStr::new("proc")).map(drop);
    assert_eq!(
        refused.map_err(|error| (error.kind(), error.to_string())),
        Err((
            ErrorKind::InvalidData,
            format!(
                "the file proc stands on another mount (mount ID {entry}) than its directory (mount ID \
                 {directory})"
            )
        )),
        "the placement of `/proc`, read through a descriptor of `/`"
    );
}

/// A look at a name of a held directory beside a caller's file tells three states apart, by device and inode
/// first and by the file's link count second. The name of the caller's file reads `Linked`. A name that
/// links another file reads `Another`, also once the caller's file has lost its last link: a look that reads
/// the link count first answers `Unlinked` there. Where the entry the look pinned is the caller's file and
/// that file's name is unlinked behind the pin, the look reads `Unlinked`: a look that holds no link count
/// answers `Linked`, and one that tells the two apart no further answers `Another` for a name that links
/// nothing. `links_placed` answers `true` for `Linked` alone, and a name that links nothing is `NotFound`
/// under both. Over stated identities, with no file, an equal inode on another device is another file, with
/// a link and with none: a look that compares the inode alone answers `Linked` and `Unlinked` there. Where
/// the caller's file loses its last link behind the pin and the comparison answers two mount IDs at that
/// same look, the look answers the mount's error: one that answers by the link count ahead of its mount
/// comparison answers `Unlinked` there.
///
/// Each `fstat` of the look names its descriptor where it fails, under `link_placed` and under
/// `links_placed` alike: the entry's name for the pinned entry and
/// the descriptor's number for the caller's file, with the operation and the read's errno, under the
/// read's own kind, and under `Other` for a `NotFound`, which a caller would else read as a name that links
/// nothing. A look that hands a failed read on as it came names no descriptor and fails the eight rows, and
/// a `links_placed` that reads a file's metadata by a way of its own fails its four.
#[test]
fn a_placed_look_tells_a_file_that_lost_its_link_from_another_file_and_names_the_descriptor_of_a_failed_read()
 {
    use std::os::fd::AsRawFd;

    use super::behind_open::{BehindOpen, STAND_IN_READ};
    use super::held_directory::{MOUNTED, PINNED, PlacedLink};
    let dir = scratch("placed-link");
    let held = HeldDirectory::open(&dir).unwrap();
    let [named, other, second, apart] = ["named", "other", "second", "apart"].map(OsStr::new);
    for name in [named, other, second, apart] {
        fs::write(dir.join(name), name.as_bytes()).unwrap();
    }
    let file = fs::File::open(dir.join(named)).unwrap();
    let looked = |name: &OsStr| {
        let link = held.link_placed(name, &file).map_err(|error| error.kind());
        let linked = held.links_placed(name, &file);
        (link, linked.map_err(|error| error.kind()))
    };
    assert_eq!(
        (looked(named), looked(other)),
        (
            (Ok(PlacedLink::Linked), Ok(true)),
            (Ok(PlacedLink::Another), Ok(false))
        ),
        "(the caller's file at its name, another file's name)"
    );

    let answers = [
        (((1, 7), (1, 7), 1), PlacedLink::Linked),
        (((1, 7), (1, 7), 0), PlacedLink::Unlinked),
        (((2, 7), (1, 7), 1), PlacedLink::Another),
        (((2, 7), (1, 7), 0), PlacedLink::Another),
    ];
    for ((entry, own, links), answer) in answers {
        assert_eq!(
            PlacedLink::of(entry, own, links),
            answer,
            "an entry of {entry:?} beside a file of {own:?} with {links} links, by device and inode"
        );
    }

    // One failed read of each descriptor, by an errno that keeps its kind and by the one of an absent entry,
    // under the look and under its yes-or-no reading.
    let descriptor = format!("descriptor {}", file.as_raw_fd());
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for opened in ["named", descriptor.as_str()] {
        for (errno, kind) in [
            (libc::EACCES, ErrorKind::PermissionDenied),
            (libc::ENOENT, ErrorKind::Other),
        ] {
            for yes_or_no in [false, true] {
                let through = opened.to_owned();
                STAND_IN_READ.set(Some(Box::new(move |operation, object| {
                    (operation == "fstat" && object.to_string() == through).then_some(errno)
                })));
                let refused = match yes_or_no {
                    false => held.link_placed(named, &file).map(drop),
                    true => held.links_placed(named, &file).map(drop),
                };
                STAND_IN_READ.set(None);
                let error = refused.expect_err("a look whose read fails");
                let cause = BehindOpen::of(&error).map(|cause| {
                    (
                        cause.operation,
                        cause.opened.clone(),
                        cause.source.raw_os_error(),
                    )
                });
                seen.push((error.kind(), cause, error.to_string()));
                let source = std::io::Error::from_raw_os_error(errno);
                expected.push((
                    kind,
                    Some(("fstat", opened.to_owned(), Some(errno))),
                    format!("fstat of {opened} behind its open: {source}"),
                ));
            }
        }
    }
    assert_eq!(seen, expected, "each failed read names its descriptor");

    // The file's name is unlinked behind the look's pin, and then the file has no link at all.
    let at = dir.join(named);
    PINNED.set(Some(Box::new(move || fs::remove_file(&at).unwrap())));
    let unlinked = held.link_placed(named, &file).map_err(|error| error.kind());
    let left = PINNED.take().is_some();
    assert_eq!(
        (unlinked, left, looked(other), looked(named)),
        (
            Ok(PlacedLink::Unlinked),
            false,
            (Ok(PlacedLink::Another), Ok(false)),
            (Err(ErrorKind::NotFound), Err(ErrorKind::NotFound))
        ),
        "(the name unlinked behind the pin, whether the action behind the pin was left, another file's \
         name beside a file with no link, the name that links nothing)"
    );
    let file = fs::File::open(dir.join(second)).unwrap();
    let at = dir.join(second);
    PINNED.set(Some(Box::new(move || fs::remove_file(&at).unwrap())));
    assert_eq!(
        held.links_placed(second, &file)
            .map_err(|error| error.kind()),
        Ok(false),
        "a file whose name is unlinked behind the pin is not linked at the name"
    );

    // The caller's file loses its last link behind the look's pin, and the comparison answers two mount IDs
    // at that same look: the answer is the mount's error, and no link count.
    let file = fs::File::open(dir.join(apart)).unwrap();
    let at = dir.join(apart);
    PINNED.set(Some(Box::new(move || fs::remove_file(&at).unwrap())));
    MOUNTED.set(Some((7, 3)));
    let misplaced =
        (held.link_placed(apart, &file)).map_err(|error| (error.kind(), error.to_string()));
    let left = (PINNED.take().is_some(), MOUNTED.take().is_some());
    let elsewhere =
        "the file apart stands on another mount (mount ID 7) than its directory (mount ID 3)";
    assert_eq!(
        (misplaced, left),
        (
            Err((ErrorKind::InvalidData, elsewhere.to_owned())),
            (false, false)
        ),
        "(a file with no link left on another mount than its directory, whether a seam was left unspent)"
    );
    fs::remove_dir_all(dir).unwrap();
}
