//! [`HeldDirectory`] requires each entry name to be a single normal path component free of NUL bytes and resolves
//! it relative to the held directory even after that directory moves.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::held_directory::HeldDirectory;

fn scratch(name: &str) -> std::path::PathBuf {
    crate::scratch::own_dir(&std::env::temp_dir(), &format!("held-{name}"), 0o700)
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
