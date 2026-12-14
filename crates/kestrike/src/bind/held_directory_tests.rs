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
    let names: [&[u8]; 6] = [b"", b".", b"..", b"../record", b"/record", b"rec\0ord"];
    let mut seen = Vec::new();
    for name in names {
        let name = OsStr::from_bytes(name);
        let kind = |result: std::io::Result<()>| result.map_err(|error| error.kind());
        seen.push((
            kind(held.entry(name, libc::O_RDONLY, 0).map(drop)),
            kind(held.target_metadata(name).map(drop)),
            kind(held.unlink(name)),
            kind(held.rename(OsStr::new("record"), name)),
            kind(held.rename(name, OsStr::new("record"))),
        ));
    }
    let kept = (
        fs::read(dir.join("record")).unwrap(),
        fs::read(dir.join("inner/record")).unwrap(),
    );
    fs::remove_dir_all(dir).unwrap();
    let refused = Err(ErrorKind::InvalidInput);
    assert_eq!(seen, [(refused, refused, refused, refused, refused); 6]);
    assert_eq!(kept, (b"kept".to_vec(), b"kept".to_vec()));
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
    let moved = fs::read(aside.join("moved")).unwrap();
    held.unlink(OsStr::new("moved")).unwrap();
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
