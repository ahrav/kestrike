//! The state directory's files: a publish replaces a regular file whole, and a directory, a link and a FIFO are refused without a wait.
use std::os::unix::ffi::OsStrExt;

use super::owner_tests::{Scratch, own_uid, staged_mode};
use super::state::{
    TEXT_LIMIT, aside, cleared, locked_by, made_private, made_private_by, private_dir, publish,
    read, read_bounded, remove, staging,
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

/// `private_dir` returns `Ok(false)` for a missing path and `Ok(true)` for a mode-0700 directory owned by the supplied UID. It reports `InvalidData` for an owner or mode mismatch or a symlink at the path.
#[test]
fn a_private_directory_is_held_to_the_user_it_names() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let dir = scratch.path().join("device");
    assert!(!private_dir(&dir, own_uid()).unwrap());
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(private_dir(&dir, own_uid()).unwrap());
    let other = private_dir(&dir, own_uid() + 1).unwrap_err();
    assert_eq!(other.kind(), std::io::ErrorKind::InvalidData);
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let linked = private_dir(&link, own_uid()).unwrap_err();
    assert_eq!(linked.kind(), std::io::ErrorKind::InvalidData);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o750)).unwrap();
    let mode = private_dir(&dir, own_uid()).unwrap_err();
    assert_eq!(mode.kind(), std::io::ErrorKind::InvalidData);
    for bits in [0o1700, 0o2700, 0o4700] {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(bits)).unwrap();
        assert_eq!(staged_mode(&dir), Some(bits));
        let special = private_dir(&dir, own_uid()).unwrap_err();
        assert_eq!(special.kind(), std::io::ErrorKind::InvalidData, "{bits:o}");
    }
    let file = scratch.path().join("file");
    std::fs::write(&file, b"").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(staged_mode(&file), Some(0o700));
    let regular = private_dir(&file, own_uid()).unwrap_err();
    assert_eq!(regular.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn an_empty_staging_directory_is_removed_for_its_owner_and_kept_for_another_user() {
    let scratch = Scratch::new();
    let staged = staging(&scratch.path().join("device"), 7).unwrap();
    std::fs::create_dir(&staged).unwrap();
    let other = cleared(&staged, own_uid() + 1).unwrap_err();
    assert_eq!(other.kind(), std::io::ErrorKind::InvalidData);
    assert!(std::fs::symlink_metadata(&staged).unwrap().is_dir());
    cleared(&staged, own_uid()).unwrap();
    assert_eq!(staged_mode(&staged), None);
    cleared(&staged, own_uid()).unwrap();
}

#[test]
fn a_contended_lock_is_tried_one_hundred_times_with_a_pause_between_two_attempts() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let opened = || std::fs::File::open(scratch.path()).unwrap();
    let (holder, waiter) = (opened(), opened());
    holder.try_lock().unwrap();
    let mut pauses = 0;
    let blocked = locked_by(&waiter, &mut || pauses += 1).unwrap_err();
    assert_eq!(blocked.kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(pauses, 99);

    let mut holder = Some(holder);
    let mut pauses = 0;
    // A child forked by another thread keeps the released lock until its `exec`, so each pause after the release sleeps.
    let taken = locked_by(&waiter, &mut || {
        pauses += 1;
        match pauses {
            3 => drop(holder.take()),
            4.. => std::thread::sleep(std::time::Duration::from_millis(10)),
            _ => {}
        }
    });
    taken.unwrap();
    assert!(pauses >= 3, "{pauses}");
    let late = opened();
    assert!(matches!(
        late.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
}

/// Under a set-group-ID parent, `mkdir` with mode 0700 inherits the set-group-ID bit and creates a mode-02700 directory. `made_private` installs a mode-0700 directory and clears the staging name.
#[test]
fn a_first_creation_under_a_set_group_id_parent_installs_mode_0700() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let parent = scratch.path().join("parent");
    std::fs::create_dir(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o2700)).unwrap();
    assert_eq!(staged_mode(&parent), Some(0o2700));
    let plain = parent.join("plain");
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&plain)
        .unwrap();
    assert_eq!(
        staged_mode(&plain),
        Some(0o2700),
        "the bit a mkdir inherits"
    );
    let device = parent.join("device");
    made_private(&device).unwrap();
    assert_eq!(staged_mode(&device), Some(0o700));
    assert_eq!(
        staged_mode(&staging(&device, std::process::id()).unwrap()),
        None
    );
}

/// `made_private_by` preserves an existing private directory and its entries. If another creator installs the live directory between the check and the rename, `made_private_by` preserves the winner and removes its own staging directory. It succeeds for mode 0700 and returns `InvalidData` for mode 0750. If this process's staging path holds a file or a non-empty directory, `made_private` preserves the entry and returns `InvalidData`. If another process's staging path holds a file, `made_private` preserves the file and creates the live directory.
fn inode(path: &std::path::Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

#[test]
fn a_live_directory_that_stands_is_kept_and_a_foreign_staging_entry_is_refused() {
    use std::os::unix::fs::PermissionsExt;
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

    for (name, winner, entry) in [
        ("raced", 0o700, true),
        ("empty", 0o700, false),
        ("open", 0o750, false),
    ] {
        let raced = scratch.path().join(name);
        let identity = std::cell::Cell::new(None);
        let racing = |staged: &std::path::Path, live: &std::path::Path| {
            creating.create(live).unwrap();
            std::fs::set_permissions(live, std::fs::Permissions::from_mode(winner)).unwrap();
            if entry {
                std::fs::write(live.join("entry"), b"theirs\n").unwrap();
            }
            identity.set(Some(inode(live)));
            aside(staged, live)
        };
        let made = made_private_by(&raced, &racing);
        assert_eq!(
            Some(inode(&raced)),
            identity.get(),
            "{name}: the winner stands"
        );
        match winner {
            0o700 => made.unwrap(),
            _ => assert_eq!(made.unwrap_err().kind(), std::io::ErrorKind::InvalidData),
        }
        assert_eq!(staged_mode(&raced), Some(winner), "{name}");
        assert_eq!(
            std::fs::read(raced.join("entry")).ok().is_some(),
            entry,
            "{name}"
        );
        let staged = staging(&raced, std::process::id()).unwrap();
        assert_eq!(staged_mode(&staged), None, "{name}");
    }

    let foreign = scratch.path().join("foreign");
    let own = staging(&foreign, std::process::id()).unwrap();
    std::fs::write(&own, b"a file\n").unwrap();
    let refused = made_private(&foreign).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(std::fs::read(&own).unwrap(), b"a file\n");
    std::fs::remove_file(&own).unwrap();
    creating.create(&own).unwrap();
    std::fs::write(own.join("entry"), b"kept\n").unwrap();
    let refused = made_private(&foreign).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(std::fs::read(own.join("entry")).unwrap(), b"kept\n");
    assert_eq!(staged_mode(&foreign), None);
    std::fs::remove_dir_all(&own).unwrap();
    let other = staging(&foreign, i32::MAX as u32).unwrap();
    std::fs::write(&other, b"a file\n").unwrap();
    made_private(&foreign).unwrap();
    assert_eq!(std::fs::read(&other).unwrap(), b"a file\n");
    assert_eq!(staged_mode(&foreign), Some(0o700));
}

#[test]
fn a_publish_under_a_regular_file_returns_its_lookup_error_with_no_step() {
    let scratch = Scratch::new();
    let file = scratch.path().join("file");
    std::fs::write(&file, b"kept\n").unwrap();
    let (published, reached) = super::owner_tests::scripted(Vec::new(), Box::new(|_| {}), || {
        publish(&file, "record", b"line\n")
    });
    assert_eq!(
        published.unwrap_err().kind(),
        std::io::ErrorKind::NotADirectory
    );
    assert_eq!(reached, []);
    assert_eq!(std::fs::read(&file).unwrap(), b"kept\n");
}
