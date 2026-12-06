//! The state directory's files: a publish replaces a regular file whole, and a directory, a link and a FIFO are refused without a wait.
use std::os::unix::ffi::OsStrExt;

use super::owner_tests::Scratch;
use super::state::{
    TEXT_LIMIT, aside, made_private, made_private_by, private_dir, publish, read, read_bounded,
    remove, staging,
};

/// A publish replaces a regular file and a read returns the last bytes; a directory and a link are refused by both, a FIFO's read returns an error at once, and no staged file stays behind.
#[test]
fn a_file_is_published_whole_and_an_entry_of_another_kind_is_refused() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    assert_eq!(read(dir, "record").unwrap(), None);
    publish(dir, "record", b"one\n").unwrap();
    publish(dir, "record", b"two\n").unwrap();
    assert_eq!(read(dir, "record").unwrap().as_deref(), Some("two\n"));
    remove(dir, "record").unwrap();
    assert_eq!(read(dir, "record").unwrap(), None);
    remove(dir, "record").unwrap();

    std::fs::create_dir(dir.join("taken")).unwrap();
    assert!(publish(dir, "taken", b"x").is_err());
    assert!(read(dir, "taken").is_err());
    std::fs::write(dir.join("target"), b"kept\n").unwrap();
    std::os::unix::fs::symlink(dir.join("target"), dir.join("link")).unwrap();
    assert!(publish(dir, "link", b"x").is_err());
    assert!(read(dir, "link").is_err());
    let link = std::fs::symlink_metadata(dir.join("link")).unwrap();
    assert!(link.file_type().is_symlink());
    assert_eq!(std::fs::read(dir.join("target")).unwrap(), b"kept\n");
    std::fs::write(dir.join("long"), [b'a'; 20]).unwrap();
    assert_eq!(read_bounded(dir, "long", 8).unwrap().unwrap().len(), 9);
    assert_eq!(read_bounded(dir, "long", 20).unwrap().unwrap().len(), 20);
    std::fs::write(dir.join("long"), vec![b'a'; TEXT_LIMIT]).unwrap();
    assert_eq!(
        read(dir, "long").unwrap().map(|text| text.len()),
        Some(TEXT_LIMIT)
    );
    std::fs::write(dir.join("long"), vec![b'a'; TEXT_LIMIT + 1]).unwrap();
    assert!(read(dir, "long").is_err());
    std::fs::write(dir.join("long"), [0xff]).unwrap();
    assert!(read(dir, "long").is_err());
    let fifo = std::ffi::CString::new(dir.join("fifo").as_os_str().as_bytes()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert!(read(dir, "fifo").is_err());
    let mut left: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["fifo", "link", "long", "taken", "target"]);
}

fn uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").unwrap().uid()
}

fn mode(path: &std::path::Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .ok()
        .map(|meta| meta.mode() & 0o7777)
}

/// `private_dir` returns `Ok(false)` for a missing path and `Ok(true)` for a mode-0700 directory owned by the supplied UID. It reports `InvalidData` for an owner or mode mismatch or a symlink at the path.
#[test]
fn a_private_directory_is_held_to_the_user_it_names() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let dir = scratch.path().join("device");
    assert!(!private_dir(&dir, uid()).unwrap());
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(private_dir(&dir, uid()).unwrap());
    let other = private_dir(&dir, uid() + 1).unwrap_err();
    assert_eq!(other.kind(), std::io::ErrorKind::InvalidData);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o750)).unwrap();
    let mode = private_dir(&dir, uid()).unwrap_err();
    assert_eq!(mode.kind(), std::io::ErrorKind::InvalidData);
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let linked = private_dir(&link, uid()).unwrap_err();
    assert_eq!(linked.kind(), std::io::ErrorKind::InvalidData);
}

/// Under a set-group-ID parent, `mkdir` with mode 0700 inherits the set-group-ID bit and creates a mode-02700 directory. `made_private` installs a mode-0700 directory and clears the staging name.
#[test]
fn a_first_creation_under_a_set_group_id_parent_installs_mode_0700() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let parent = scratch.path().join("parent");
    std::fs::create_dir(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o2700)).unwrap();
    assert_eq!(mode(&parent), Some(0o2700));
    let plain = parent.join("plain");
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&plain)
        .unwrap();
    assert_eq!(mode(&plain), Some(0o2700), "the bit a mkdir inherits");
    let device = parent.join("device");
    made_private(&device).unwrap();
    assert_eq!(mode(&device), Some(0o700));
    assert_eq!(mode(&staging(&device, std::process::id()).unwrap()), None);
}

/// `made_private_by` preserves an existing private directory and its entries. If another creator installs the live directory between the check and the rename, `made_private_by` preserves that directory and clears the staging name. If the staging name holds a file, `made_private_by` returns `InvalidData` and preserves the file.
#[test]
fn a_live_directory_that_stands_is_kept_and_a_foreign_staging_entry_is_refused() {
    let scratch = Scratch::new();
    let device = scratch.path().join("device");
    let mut creating = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut creating, 0o700);
    creating.create(&device).unwrap();
    std::fs::write(device.join("entry"), b"kept\n").unwrap();
    let unused = |_: &std::path::Path, _: &std::path::Path| -> std::io::Result<()> {
        panic!("a standing directory needs no installation")
    };
    made_private_by(&device, &unused).unwrap();
    assert_eq!(std::fs::read(device.join("entry")).unwrap(), b"kept\n");

    let raced = scratch.path().join("raced");
    let racing = |staged: &std::path::Path, live: &std::path::Path| {
        creating.create(live).unwrap();
        std::fs::write(live.join("entry"), b"theirs\n").unwrap();
        aside(staged, live)
    };
    made_private_by(&raced, &racing).unwrap();
    assert_eq!(std::fs::read(raced.join("entry")).unwrap(), b"theirs\n");
    assert_eq!(mode(&staging(&raced, std::process::id()).unwrap()), None);

    let foreign = scratch.path().join("foreign");
    let staged = staging(&foreign, i32::MAX as u32).unwrap();
    std::fs::write(&staged, b"a file\n").unwrap();
    let refused = made_private(&foreign).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(std::fs::read(&staged).unwrap(), b"a file\n");
    assert_eq!(mode(&foreign), None);
}
