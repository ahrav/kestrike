//! The state directory's files: a publish replaces a regular file whole, and a directory, a link and a FIFO are refused without a wait.
use std::os::unix::ffi::OsStrExt;

use super::owner_tests::{Scratch, own_uid, staged_mode};
use super::state::{
    TEXT_LIMIT, aside, cleared, cleared_by, lock_file, lock_path, locked_by, made_private,
    made_private_by, private_dir, publish, read, read_bounded, remove, staging, unfollowed,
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

#[test]
fn a_read_of_a_fifo_pins_it_and_a_writer_that_waits_for_a_reader_keeps_waiting() {
    use std::io::Read;
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    let scratch = Scratch::new();
    let dir = scratch.path();
    let fifo = dir.join("fifo");
    let named = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: `named` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
    let (opened, done) = std::sync::mpsc::channel();
    let at = fifo.clone();
    let writer = std::thread::spawn(move || {
        let end = std::fs::OpenOptions::new().write(true).open(at);
        let _ = opened.send(());
        end.map(drop)
    });
    let mut released = Vec::new();
    for round in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        assert!(read(dir, "fifo").is_err(), "round {round}");
        let mut pin = unfollowed(dir, "fifo").unwrap().expect("the entry stands");
        let kind = pin.metadata().unwrap().file_type().is_fifo();
        let unread = pin.read(&mut [0; 1]).map_err(|error| error.raw_os_error());
        assert_eq!(
            (kind, unread),
            (true, Err(Some(libc::EBADF))),
            "round {round}"
        );
        if done.try_recv().is_ok() {
            released.push(round);
        }
    }
    let reader = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    writer.join().unwrap().unwrap();
    drop(reader);
    assert_eq!(
        released,
        Vec::<i32>::new(),
        "the rounds behind which the writer's open had returned: an open of the FIFO for reading returns it"
    );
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
    let unread = |_: &std::path::Path| Err(std::io::Error::from_raw_os_error(libc::EIO));
    let failed = cleared_by(&staged, own_uid(), &unread).unwrap_err();
    assert_eq!(failed.raw_os_error(), Some(libc::EIO));
    assert!(std::fs::symlink_metadata(&staged).unwrap().is_dir());
    cleared(&staged, own_uid()).unwrap();
    assert_eq!(staged_mode(&staged), None);
    cleared(&staged, own_uid()).unwrap();
}

#[test]
fn a_contended_lock_is_tried_one_hundred_times_with_a_pause_between_two_attempts() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let device = scratch.path().join("device");
    let opened = || lock_file(&device, own_uid()).unwrap();
    let (holder, waiter) = (opened(), opened());
    holder.try_lock().unwrap();
    let mut pauses = 0;
    let blocked = locked_by(&waiter, &mut || pauses += 1).unwrap_err();
    assert_eq!(blocked.kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(pauses, 99);

    drop(holder);
    for freed in [3, 99] {
        waiter.unlock().unwrap();
        let mut holder = Some(opened());
        holder.as_ref().unwrap().try_lock().unwrap();
        let mut pauses = 0;
        let taken = locked_by(&waiter, &mut || {
            pauses += 1;
            if pauses == freed {
                drop(holder.take());
            }
        });
        taken.unwrap();
        assert_eq!(
            pauses, freed,
            "the attempt behind pause {freed} takes the lock"
        );
        let late = opened();
        assert!(matches!(
            late.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
    }
}

#[test]
fn a_lock_file_that_is_a_link_or_no_private_file_of_its_user_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let device = scratch.path().join("device");
    let path = lock_path(&device).unwrap();
    assert_eq!(path, scratch.path().join(".device.staging.lock"));
    drop(lock_file(&device, own_uid()).unwrap());
    assert_eq!(staged_mode(&path), Some(0o600));
    let other = lock_file(&device, own_uid() + 1).unwrap_err();
    assert_eq!(other.kind(), std::io::ErrorKind::InvalidData);
    for mode in [0o640, 0o604, 0o660, 0o606] {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        let open = lock_file(&device, own_uid()).unwrap_err();
        assert_eq!(open.kind(), std::io::ErrorKind::InvalidData, "{mode:o}");
        let refused = made_private(&device).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{mode:o}");
    }
    std::fs::remove_file(&path).unwrap();
    let target = scratch.path().join("target");
    std::fs::write(&target, b"").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let linked = lock_file(&device, own_uid()).unwrap_err();
    assert_eq!(linked.raw_os_error(), Some(libc::ELOOP));
    let refused = made_private(&device).unwrap_err();
    assert_eq!(refused.raw_os_error(), Some(libc::ELOOP));
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let taken = lock_file(&device, own_uid()).unwrap_err();
    assert_eq!(taken.raw_os_error(), Some(libc::EISDIR));
    assert_eq!(staged_mode(&device), None, "nothing created");
    let staged = staging(&device, std::process::id()).unwrap();
    assert_eq!(staged_mode(&staged), None, "nothing staged");
    std::fs::remove_dir(&path).unwrap();
    made_private(&device).unwrap();
    assert_eq!(staged_mode(&device), Some(0o700));
}

#[test]
fn a_creator_that_waited_stages_nothing_for_a_directory_installed_meanwhile() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let device = scratch.path().join("device");
    let mut holder = Some(lock_file(&device, own_uid()).unwrap());
    holder.as_ref().unwrap().try_lock().unwrap();
    let unused = |_: &std::path::Path, _: &std::path::Path| -> std::io::Result<()> {
        panic!("a directory installed during the wait needs no installation")
    };
    let mut pauses = 0;
    let mut installed = || {
        pauses += 1;
        let mut creating = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut creating, 0o700);
        creating.create(&device).unwrap();
        std::fs::write(device.join("entry"), b"theirs\n").unwrap();
        drop(holder.take());
    };
    made_private_by(&device, &unused, &mut installed).unwrap();
    assert_eq!(pauses, 1);
    assert_eq!(std::fs::read(device.join("entry")).unwrap(), b"theirs\n");
    let staged = staging(&device, std::process::id()).unwrap();
    assert_eq!(staged_mode(&staged), None);
    lock_file(&device, own_uid()).unwrap().try_lock().unwrap();
}

/// The duplicate shares the creator's open file description, so closing the creator's descriptor alone would leave the lock held. The case reads the listing of `/proc/self/fd` to its end and then duplicates, so the listing holds the creator's descriptors alone: a duplicate made while the listing is open can take the first number past the descriptor table's size, which the listing's next read returns as a second descriptor of the lock file.
#[test]
fn a_first_creation_unlocks_its_lock_while_a_duplicate_of_its_descriptor_stays_open() {
    use std::os::fd::{BorrowedFd, OwnedFd};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let device = std::fs::canonicalize(scratch.path())
        .unwrap()
        .join("device");
    let path = lock_path(&device).unwrap();
    let kept = std::cell::RefCell::new(Vec::<OwnedFd>::new());
    let installing = |staged: &std::path::Path, live: &std::path::Path| {
        let named = |entry: std::io::Result<std::fs::DirEntry>| {
            let entry = entry.unwrap();
            let linked = std::fs::read_link(entry.path()).is_ok_and(|target| target == path);
            linked.then(|| entry.file_name().to_str().unwrap().parse::<i32>().unwrap())
        };
        let listing = std::fs::read_dir("/proc/self/fd").unwrap();
        let held: Vec<i32> = listing.filter_map(named).collect();
        for fd in held {
            // SAFETY: `fd` names this case's lock file, which `made_private_by` holds open until `installing` returns.
            let held = unsafe { BorrowedFd::borrow_raw(fd) };
            kept.borrow_mut().push(held.try_clone_to_owned().unwrap());
        }
        aside(staged, live)
    };
    let mut unpaused = || panic!("an uncontended lock needs no pause");
    made_private_by(&device, &installing, &mut unpaused).unwrap();
    let mut kept = kept.into_inner();
    let duplicate = kept.pop().map(std::fs::File::from);
    let duplicate = duplicate.filter(|_| kept.is_empty());
    let duplicate = duplicate.expect("premise: the creator holds one descriptor of its lock file");
    let fresh = lock_file(&device, own_uid()).unwrap();
    fresh.try_lock().unwrap();
    fresh.unlock().unwrap();
    duplicate.try_lock().unwrap();
    assert!(
        matches!(fresh.try_lock(), Err(std::fs::TryLockError::WouldBlock)),
        "premise: the duplicate locks the lock file"
    );
}

/// A new directory inherits its parent's set-group-ID bit even when creation requests mode 0700. `made_private_by` passes a mode-0700 staged directory to the installer so the installed directory satisfies `private_dir`.
#[test]
fn a_directory_made_private_below_a_set_group_id_parent_carries_mode_0700_and_no_inherited_bit() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let parent = scratch.path().join("parent");
    let mut creating = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut creating, 0o700);
    creating.create(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o2700)).unwrap();
    assert_eq!(staged_mode(&parent), Some(0o2700), "a set-group-ID parent");
    let plain = parent.join("plain");
    creating.create(&plain).unwrap();
    assert_eq!(
        staged_mode(&plain),
        Some(0o2700),
        "premise: the bit is inherited"
    );
    let inherited = private_dir(&plain, own_uid()).unwrap_err();
    assert_eq!(inherited.kind(), std::io::ErrorKind::InvalidData);

    let device = parent.join("device");
    let staged_as = std::cell::Cell::new(None);
    let installing = |staged: &std::path::Path, live: &std::path::Path| {
        staged_as.set(staged_mode(staged));
        aside(staged, live)
    };
    let mut unpaused = || panic!("an uncontended lock needs no pause");
    let made = made_private_by(&device, &installing, &mut unpaused);
    assert_eq!(made.map_err(|error| error.kind()), Ok(()));
    assert_eq!(staged_as.get(), Some(0o700), "the staged directory");
    assert_eq!(staged_mode(&device), Some(0o700));
    assert_eq!(private_dir(&device, own_uid()).ok(), Some(true));
    let staged = staging(&device, std::process::id()).unwrap();
    assert_eq!(staged_mode(&staged), None);

    let other = parent.join("other");
    let made = made_private(&other);
    assert_eq!(made.map_err(|error| error.kind()), Ok(()));
    assert_eq!(staged_mode(&other), Some(0o700));
}

fn inode(path: &std::path::Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

/// `made_private_by` preserves an existing private directory and its entries. If another creator installs the live directory between the check and the rename, `made_private_by` preserves the winner and removes its own staging directory. It succeeds for mode 0700 and returns `InvalidData` for mode 0750. If this process's staging path holds a file or a non-empty directory, `made_private` preserves the entry and returns `InvalidData`. If another process's staging path holds a file, `made_private` preserves the file and creates the live directory.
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
    let mut unpaused = || panic!("an uncontended lock needs no pause");
    made_private_by(&device, &unused, &mut unpaused).unwrap();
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
        let made = made_private_by(&raced, &racing, &mut unpaused);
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

#[test]
fn a_publish_refuses_an_entry_at_its_name_that_is_not_the_file_it_wrote() {
    use super::binding::RecordStep;
    use std::cell::Cell;
    use std::os::unix::fs::MetadataExt;
    use std::rc::Rc;
    let identity_of = |path: &std::path::Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    for (bytes, what) in [
        (&b"other\n"[..], "other bytes"),
        (b"two\n", "the bytes written"),
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path().to_owned();
        publish(&dir, "record", b"one\n").unwrap();
        let (staged, replaced) = (dir.join("record.tmp"), Rc::new(Cell::new(None)));
        let held = Rc::clone(&replaced);
        let observe = Box::new(move |at| {
            if at == RecordStep::Rename {
                let written = identity_of(&staged);
                std::fs::remove_file(&staged).unwrap();
                std::fs::write(&staged, bytes).unwrap();
                assert_ne!(identity_of(&staged), written, "{what}");
                held.set(Some(identity_of(&staged)));
            }
        });
        let (published, reached) =
            super::owner_tests::scripted(Vec::new(), observe, || publish(&dir, "record", b"two\n"));
        assert!(reached.iter().any(|(at, _)| *at == RecordStep::Rename));
        let refused = published.unwrap_err();
        let named = format!(
            "{} is another entry than the file written",
            dir.join("record").display()
        );
        let kind = std::io::ErrorKind::Other;
        assert_eq!(
            (refused.kind(), refused.to_string()),
            (kind, named),
            "{what}"
        );
        assert!(super::state::replaced(&refused), "{what}");
        assert_eq!(
            Some(identity_of(&dir.join("record"))),
            replaced.get(),
            "{what}"
        );
        assert_eq!(std::fs::read(dir.join("record")).unwrap(), bytes, "{what}");
    }

    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let staged = dir.join("record.tmp");
    let alias = dir.join("alias");
    let observe = Box::new(move |at| {
        if at == RecordStep::Rename {
            std::fs::hard_link(&staged, &alias).unwrap();
            std::fs::remove_file(&staged).unwrap();
            std::os::unix::fs::symlink(&alias, &staged).unwrap();
        }
    });
    let (published, _) =
        super::owner_tests::scripted(Vec::new(), observe, || publish(&dir, "record", b"two\n"));
    assert_eq!(published.unwrap_err().kind(), std::io::ErrorKind::Other);
    let link = std::fs::symlink_metadata(dir.join("record")).unwrap();
    assert!(link.file_type().is_symlink(), "a link to the written file");

    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let (record, moved) = (dir.join("record"), dir.join("moved"));
    let aside = moved.clone();
    let observe = Box::new(move |at| {
        if at == RecordStep::DirectorySync {
            std::fs::rename(&record, &aside).unwrap();
        }
    });
    let ((written, published), _) = super::owner_tests::scripted(Vec::new(), observe, || {
        super::state::published(&dir, "record", b"two\n")
    });
    let kind = std::io::ErrorKind::NotFound;
    let removed = published.unwrap_err();
    assert_eq!(removed.kind(), kind, "a name removed behind the rename");
    assert!(!super::state::replaced(&removed), "a name removed");
    // The writer returned success, and the publication's own look failed: the written file is handed back
    // beside that look's error.
    let written = written.expect("the written file beside the look's error");
    let (written, moved) = (
        written.metadata().unwrap(),
        std::fs::symlink_metadata(&moved).unwrap(),
    );
    assert_eq!(
        (written.dev(), written.ino()),
        (moved.dev(), moved.ino()),
        "the file this call wrote"
    );
    let other = std::io::Error::other("an error of kind Other");
    assert!(!super::state::replaced(&other), "{other}");
}

/// A replacement that the record writer saw is not withdrawn. At the rename another writer's file takes the
/// staged file's place, so the head form's writer reads it at the name behind its rename, and it is gone from the
/// name at the failed directory sync, ahead of the publication's own look. The publication still reads a
/// replacement. The start form's writer takes no look, and the publication returns the failed sync's error there.
#[test]
fn a_replacement_that_the_writer_saw_stands_where_the_name_is_vacant_behind_it() {
    use super::binding::{RecordStep, Scripted};
    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let (staged, record) = (dir.join("record.tmp"), dir.join("record"));
    let observe = Box::new(move |at| match at {
        RecordStep::Rename => {
            std::fs::remove_file(&staged).unwrap();
            std::fs::write(&staged, b"other\n").unwrap();
        }
        RecordStep::DirectorySync => std::fs::remove_file(&record).unwrap(),
        _ => {}
    });
    let failed = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let (published, reached) =
        super::owner_tests::scripted(vec![failed], observe, || publish(&dir, "record", b"two\n"));
    assert_eq!(reached.last(), Some(&(failed.0, Some(failed.1))), "premise");
    let refused = published.unwrap_err();
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    assert_eq!(super::state::replaced(&refused), head, "{refused}");
    assert_eq!(names(&dir), [""; 0], "the name stays vacant");
}

/// A publication that fails removes the staging file it created and no other. Behind a failed file sync,
/// ahead of its rename, nothing of the call stands at the staging name, and a regular file that another writer
/// put in the staging file's place at that sync keeps its inode and its bytes: the writer's cleanup unlinks
/// the staging name only while that name links the file this call created. Behind a failed directory sync,
/// which follows the rename, the publication hands its file back and unlinks nothing at the staging name, so
/// a regular file that another writer put there at that sync keeps its inode and its bytes. Both forms of the
/// binding file hold each row.
#[test]
fn a_failed_publish_removes_the_staging_file_it_created_and_no_other() {
    use super::binding::{RecordStep, Scripted};
    use std::cell::Cell;
    use std::rc::Rc;
    let eio = std::io::Error::from_raw_os_error(libc::EIO).kind();
    for (at, foreign) in [
        (RecordStep::FileSync, false),
        (RecordStep::FileSync, true),
        (RecordStep::DirectorySync, true),
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path().to_owned();
        publish(&dir, "record", b"one\n").unwrap();
        let staged = dir.join("record.tmp");
        let (planted, name) = (Rc::new(Cell::new(None)), staged.clone());
        let seen = Rc::clone(&planted);
        // At the failing step another writer puts its file at the staging name, in the place of the staging
        // file that the start form's writer holds there ahead of its rename.
        let observe = Box::new(move |step| {
            if foreign && step == at && seen.get().is_none() {
                let _ = std::fs::remove_file(&name);
                std::fs::write(&name, b"another writer's file").unwrap();
                seen.set(Some(inode(&name)));
            }
        });
        let failed = (at, Scripted::Errno(libc::EIO));
        let publication = || super::state::published(&dir, "record", b"two\n");
        let ((written, published), reached) =
            super::owner_tests::scripted(vec![failed], observe, publication);
        let refused = published.expect_err("the scripted step fails");
        let row = format!("{at:?}, another writer's file: {foreign}");
        assert_eq!(
            (
                refused.kind(),
                super::state::foreign_staging(&refused),
                super::state::replaced(&refused)
            ),
            (eio, false, false),
            "{row}"
        );
        assert_eq!(reached.last(), Some(&(failed.0, Some(failed.1))), "{row}");
        assert_eq!(planted.get().is_some(), foreign, "{row}: premise");
        let renamed = at == RecordStep::DirectorySync;
        assert_eq!(
            written.is_some(),
            renamed,
            "{row}: the written file is handed back behind the rename alone"
        );
        let stands = std::fs::symlink_metadata(&staged)
            .is_ok()
            .then(|| (inode(&staged), std::fs::read(&staged).unwrap()));
        let kept = planted
            .get()
            .map(|planted| (planted, b"another writer's file".to_vec()));
        assert_eq!(stands, kept, "{row}: the entry at the staging name");
        let record = read(&dir, "record").unwrap();
        let holds = if renamed { "two\n" } else { "one\n" };
        assert_eq!(record.as_deref(), Some(holds), "{row}");
    }
}

/// A removal by the bytes read unlinks the name only where the predicate accepts the bytes of the file it opened and that file still stands at the name. A file of other bytes, a file longer than the limit, a link and a directory stay, and an absent name reads as nothing removed.
#[test]
fn a_removal_by_the_bytes_read_unlinks_only_the_file_whose_bytes_it_read() {
    use super::state::remove_read;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let one = |held: &[u8]| held == b"one\n";
    assert!(
        !remove_read(dir, "record", 8, one).unwrap(),
        "an absent name"
    );
    for (bytes, what) in [
        (&b"two\n"[..], "other bytes"),
        (b"one", "a prefix of the bytes"),
        (b"one\n\n", "the bytes as a prefix"),
        (b"", "no bytes"),
    ] {
        publish(dir, "record", bytes).unwrap();
        assert!(!remove_read(dir, "record", 8, one).unwrap(), "{what}");
        assert_eq!(std::fs::read(dir.join("record")).unwrap(), bytes, "{what}");
    }
    publish(dir, "record", b"one\n").unwrap();
    assert!(
        !remove_read(dir, "record", 3, |_| true).unwrap(),
        "past the limit"
    );
    assert_eq!(read(dir, "record").unwrap().as_deref(), Some("one\n"));
    let replace = |_: &[u8]| {
        std::fs::write(dir.join("side"), b"one\n").unwrap();
        std::fs::rename(dir.join("side"), dir.join("record")).unwrap();
        true
    };
    assert!(
        !remove_read(dir, "record", 8, replace).unwrap(),
        "another file"
    );
    assert_eq!(read(dir, "record").unwrap().as_deref(), Some("one\n"));
    assert!(remove_read(dir, "record", 8, one).unwrap(), "the file read");
    assert_eq!(read(dir, "record").unwrap(), None);
    std::fs::write(dir.join("target"), "one\n").unwrap();
    std::os::unix::fs::symlink(dir.join("target"), dir.join("link")).unwrap();
    std::fs::create_dir(dir.join("taken")).unwrap();
    for name in ["link", "taken"] {
        assert!(remove_read(dir, name, 8, one).is_err(), "{name}");
        assert!(std::fs::symlink_metadata(dir.join(name)).is_ok(), "{name}");
    }
    assert_eq!(std::fs::read(dir.join("target")).unwrap(), b"one\n");
}

/// A file installed by the held form reads as the writer's own, and its removal unlinks it. A file that another writer puts at the name, by a rename over it or behind an unlink of it, reads as another's: the removal leaves it by its inode and its bytes and returns the error `replaced` reads true for. A plain install holds no file, so its file reads as no writer's own. The directory holds no other entry than the one at the name behind each step.
#[test]
fn a_removal_of_the_writer_s_own_file_leaves_a_file_another_writer_put_at_the_name() {
    use super::state::{lodged, lodged_held, own, remove_own, replaced};
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let record = dir.join("record");
    let inode = |path: &std::path::Path| std::fs::symlink_metadata(path).unwrap().ino();
    remove_own(dir, "record").unwrap();
    assert!(lodged_held(dir, "record", b"one\n").unwrap());
    assert!(own(dir, "record").unwrap());
    let first = inode(&record);
    assert!(
        !lodged_held(dir, "record", b"two\n").unwrap(),
        "a standing entry"
    );
    assert_eq!(read(dir, "record").unwrap().as_deref(), Some("one\n"));
    assert_eq!(inode(&record), first, "the refused install keeps the entry");
    assert!(own(dir, "record").unwrap(), "the standing own file");
    assert_eq!(names(dir), ["record"]);
    remove_own(dir, "record").unwrap();
    assert_eq!(names(dir), [""; 0]);

    for renamed in [true, false] {
        assert!(lodged_held(dir, "record", b"one\n").unwrap());
        match renamed {
            true => {
                std::fs::write(dir.join("side"), b"one\n").unwrap();
                std::fs::rename(dir.join("side"), &record).unwrap();
            }
            false => {
                std::fs::remove_file(&record).unwrap();
                std::fs::write(&record, b"one\n").unwrap();
            }
        }
        let another = inode(&record);
        assert!(!own(dir, "record").unwrap(), "{renamed}");
        let refused = remove_own(dir, "record").unwrap_err();
        assert!(replaced(&refused), "{renamed}: {refused}");
        assert_eq!(inode(&record), another, "{renamed}: by its inode");
        assert_eq!(read(dir, "record").unwrap().as_deref(), Some("one\n"));
        assert_eq!(names(dir), ["record"], "{renamed}");
        std::fs::remove_file(&record).unwrap();
    }

    assert!(lodged_held(dir, "record", b"one\n").unwrap());
    remove_own(dir, "record").unwrap();
    assert_eq!(names(dir), [""; 0]);
    assert!(lodged(dir, "record", b"one\n").unwrap());
    assert!(!own(dir, "record").unwrap());
    assert!(replaced(&remove_own(dir, "record").unwrap_err()));
    assert_eq!(read(dir, "record").unwrap().as_deref(), Some("one\n"));
    assert_eq!(names(dir), ["record"]);
}

fn names(dir: &std::path::Path) -> Vec<String> {
    let name = |entry: std::io::Result<std::fs::DirEntry>| {
        entry.unwrap().file_name().to_string_lossy().into_owned()
    };
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(name).collect();
    names.sort();
    names
}

/// An install writes a file with no name, so it reads, replaces and removes no entry beside the one at its name: a file that another writer keeps at the name with `.tmp` behind it stays by its inode and its bytes behind a made install, a refused install and a removal, of the plain form and the held form alike.
#[test]
fn an_install_and_a_removal_leave_the_entry_at_the_staging_name() {
    use super::state::{lodged, lodged_held, remove_own};
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let staged = dir.join("record.tmp");
    std::fs::write(&staged, b"another\n").unwrap();
    let planted = std::fs::symlink_metadata(&staged).unwrap().ino();
    let kept = |what: &str| {
        let bytes = std::fs::read(&staged).ok();
        assert_eq!(bytes.as_deref(), Some(&b"another\n"[..]), "{what}");
        let inode = std::fs::symlink_metadata(&staged).unwrap().ino();
        assert_eq!(inode, planted, "{what}");
    };
    assert!(lodged_held(dir, "record", b"one\n").unwrap());
    kept("a held install");
    assert!(!lodged_held(dir, "record", b"two\n").unwrap());
    kept("a refused held install");
    assert!(!lodged(dir, "record", b"two\n").unwrap());
    kept("a refused install");
    remove_own(dir, "record").unwrap();
    kept("a removal of the writer's own file");
    assert!(lodged(dir, "record", b"one\n").unwrap());
    kept("an install");
    assert!(remove_own(dir, "record").is_err());
    kept("a refused removal");
    assert_eq!(names(dir), ["record", "record.tmp"]);
}

/// An install links the file it wrote by that file's descriptor. A file that arrives at the name with `.tmp` behind it between the write and the link is never the entry at the install's name, whose bytes are the install's from its first moment.
#[test]
fn an_install_links_the_file_it_wrote_whatever_arrives_at_the_staging_name() {
    use super::state::{PLACING, lodged, lodged_held};
    for held in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let staged = dir.join("record.tmp");
        let arrive = move || {
            let _ = std::fs::remove_file(&staged);
            std::fs::write(&staged, b"another\n").unwrap();
        };
        PLACING.set(Some(Box::new(arrive)));
        let installed = match held {
            true => lodged_held(dir, "record", b"one\n").map_err(|unlodged| unlodged.error),
            false => lodged(dir, "record", b"one\n"),
        };
        assert!(PLACING.take().is_none(), "premise: the file arrived");
        let entry = read(dir, "record").unwrap();
        assert_eq!(entry.as_deref(), Some("one\n"), "{held}: {installed:?}");
        assert!(installed.unwrap(), "{held}");
    }
}

/// A removal takes the entry off its name by a rename that replaces nothing and unlinks it only where it is the file the removal checked. A file that another writer renames over the name between the check and the take is put back at the name by its inode and its bytes, the held form returns the error `replaced` reads true for and the read form returns false, and no entry stays at the name the removal took it to. A removal whose private name is taken changes nothing.
#[test]
fn a_file_that_arrives_between_a_removal_s_check_and_its_take_stays_at_the_name() {
    use super::state::{TAKING, lodged_held, own, remove_own, remove_read, replaced};
    use std::os::unix::fs::MetadataExt;
    for held in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let record = dir.join("record");
        match held {
            true => assert!(lodged_held(dir, "record", b"one\n").unwrap()),
            false => std::fs::write(&record, b"one\n").unwrap(),
        }
        let arrived = std::rc::Rc::new(std::cell::Cell::new(0));
        let arrive = {
            let (record, side, arrived) = (record.clone(), dir.join("side"), arrived.clone());
            move || {
                std::fs::write(&side, b"two\n").unwrap();
                std::fs::rename(&side, &record).unwrap();
                arrived.set(std::fs::symlink_metadata(&record).unwrap().ino());
            }
        };
        TAKING.set(Some(Box::new(arrive)));
        let removed = match held {
            true => remove_own(dir, "record").map(|()| true),
            false => remove_read(dir, "record", 8, |_| true),
        };
        assert!(TAKING.take().is_none(), "premise: the file arrived");
        let entry = read(dir, "record").unwrap();
        assert_eq!(entry.as_deref(), Some("two\n"), "{held}: {removed:?}");
        let inode = std::fs::symlink_metadata(&record).unwrap().ino();
        assert_eq!(inode, arrived.get(), "{held}: by its inode");
        match (held, removed) {
            (true, Err(refused)) => assert!(replaced(&refused), "{refused}"),
            (false, Ok(false)) => {}
            (_, removed) => panic!("{held}: {removed:?}"),
        }
        assert_eq!(names(dir), ["record"], "{held}");
    }

    let scratch = Scratch::new();
    let dir = scratch.path();
    let aside = format!("record.{}.aside", std::process::id());
    assert!(lodged_held(dir, "record", b"one\n").unwrap());
    std::fs::write(dir.join(&aside), b"kept\n").unwrap();
    let refused = remove_own(dir, "record").unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
    assert!(own(dir, "record").unwrap(), "the own file stays held");
    assert_eq!(std::fs::read(dir.join(&aside)).unwrap(), b"kept\n");
    std::fs::remove_file(dir.join(&aside)).unwrap();
    remove_own(dir, "record").unwrap();
    assert_eq!(names(dir), [""; 0]);
}

#[test]
fn a_removal_that_returns_another_writer_s_file_and_fails_its_sync_reports_both() {
    use super::binding::{RecordStep, Scripted};
    use super::state::{TAKING, remove_read, replaced, restored_unsynced};
    for errno in [libc::EIO, libc::ENOENT] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let record = dir.join("record");
        std::fs::write(&record, b"one\n").unwrap();
        let arrived = std::rc::Rc::new(std::cell::Cell::new(None));
        let arrive = {
            let (record, side, arrived) = (record.clone(), dir.join("side"), arrived.clone());
            move || {
                std::fs::write(&side, b"two\n").unwrap();
                std::fs::rename(&side, &record).unwrap();
                arrived.set(Some(inode(&record)));
            }
        };
        TAKING.set(Some(Box::new(arrive)));
        let failed = (RecordStep::DirectorySync, Scripted::Errno(errno));
        let remove = || remove_read(dir, "record", 8, |_| true);
        let returned = {
            let (record, arrived) = (record.clone(), arrived.clone());
            move |step: RecordStep| {
                if step == RecordStep::DirectorySync {
                    let stands = std::fs::symlink_metadata(&record).ok();
                    let stands = stands.map(|_| inode(&record));
                    assert!(stands.is_some(), "the sync finds the name empty");
                    assert_eq!(
                        stands,
                        arrived.get(),
                        "the other writer's file, at its name"
                    );
                }
            }
        };
        let (removed, reached) =
            super::owner_tests::scripted(vec![failed], Box::new(returned), remove);
        assert!(TAKING.take().is_none(), "premise: the file arrived");
        assert!(reached.contains(&(failed.0, Some(failed.1))), "{reached:?}");
        let refused = removed.unwrap_err();
        assert!(
            restored_unsynced(&refused) && !replaced(&refused),
            "{refused}"
        );
        let synced = std::io::Error::from_raw_os_error(errno).kind();
        assert_eq!(refused.kind(), synced, "the failed sync's kind: {refused}");
        let told = refused.to_string();
        let unsynced = "is another entry than the file written, and the directory sync behind its return failed: ";
        assert!(
            told.contains(unsynced) && told.ends_with(&format!("(os error {errno})")),
            "{told}"
        );
        assert_eq!(read(dir, "record").unwrap().as_deref(), Some("two\n"));
        assert_eq!(Some(inode(&record)), arrived.get(), "by its inode");
        assert_eq!(names(dir), ["record"]);
    }
}

/// If a third file occupies `record` before the removal's rename back, the rename fails and both files stay at their paths: the file taken aside at the aside name and the third file at `record`. Each removal form propagates the rename's error kind and names the inode mismatch, the aside path and `record`. `replaced` and `restored_unsynced` both return `false` for that error.
#[test]
fn a_removal_that_cannot_return_another_writer_s_file_leaves_each_entry_and_names_the_failed_return()
 {
    use super::state::{
        RETURNING, TAKING, remove_read, replaced, restored_unsynced, unlinked, unlinked_unsynced,
    };
    for form in ["synced", "unsynced", "read"] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let record = dir.join("record");
        std::fs::write(&record, b"one\n").unwrap();
        let file = std::fs::File::open(&record).unwrap();
        let taken = dir.join(format!("record.{}.aside", std::process::id()));
        let arrived = std::rc::Rc::new(std::cell::Cell::new(None));
        let arrive = {
            let (record, side, arrived) = (record.clone(), dir.join("side"), arrived.clone());
            move || {
                std::fs::write(&side, b"two\n").unwrap();
                std::fs::rename(&side, &record).unwrap();
                arrived.set(Some(inode(&record)));
            }
        };
        let retaken = std::rc::Rc::new(std::cell::Cell::new(None));
        let retake = {
            let (record, taken, retaken) = (record.clone(), taken.clone(), retaken.clone());
            let arrived = arrived.clone();
            move || {
                assert_eq!(Some(inode(&taken)), arrived.get(), "premise: taken aside");
                std::fs::write(&record, b"three\n").unwrap();
                retaken.set(Some(inode(&record)));
            }
        };
        TAKING.set(Some(Box::new(arrive)));
        RETURNING.set(Some(Box::new(retake)));
        let removed = match form {
            "synced" => unlinked(dir, "record", &file),
            "unsynced" => unlinked_unsynced(dir, "record", &file),
            _ => remove_read(dir, "record", 8, |_| true),
        };
        assert!(TAKING.take().is_none(), "{form}: premise: the file arrived");
        assert!(
            RETURNING.take().is_none(),
            "{form}: premise: the name was taken again"
        );
        let refused = removed.unwrap_err();
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::AlreadyExists,
            "{form}: {refused}"
        );
        assert!(
            !replaced(&refused) && !restored_unsynced(&refused),
            "{form}: {refused}"
        );
        let told = refused.to_string();
        let another = format!(
            "{} is another entry than the file written",
            record.display()
        );
        let kept = format!(
            "the entry taken from {} to {} was not returned: ",
            record.display(),
            taken.display()
        );
        assert!(
            told.starts_with(&another) && told.contains(&kept) && told.ends_with("(os error 17)"),
            "{form}: {told}"
        );
        assert!(super::state::unreturned(&refused), "{form}: {told}");
        assert_eq!(
            names(dir),
            ["record", taken.file_name().unwrap().to_str().unwrap()]
        );
        assert_eq!(Some(inode(&record)), retaken.get(), "{form}: by its inode");
        assert_eq!(read(dir, "record").unwrap().as_deref(), Some("three\n"));
        assert_eq!(Some(inode(&taken)), arrived.get(), "{form}: by its inode");
        assert_eq!(std::fs::read(&taken).unwrap(), b"two\n", "{form}");
    }
}

#[test]
fn a_head_read_takes_the_whole_bound_and_leaves_the_offset_a_duplicate_set() {
    use std::io::{Seek, SeekFrom};
    let scratch = Scratch::new();
    let named = scratch.path().join("record");
    let bytes: Vec<u8> = (0..10_000u32).map(|at| (at % 251) as u8).collect();
    std::fs::write(&named, &bytes).unwrap();
    let file = std::fs::File::open(&named).unwrap();
    let mut moved = file.try_clone().unwrap();
    moved.seek(SeekFrom::Start(3)).unwrap();
    for limit in [0, 7, 4095, 4096, 9_999, 10_000, 20_000] {
        let read = super::state::head(&file, limit).unwrap();
        let whole = bytes.len().min(limit + 1);
        assert_eq!(read, bytes[..whole], "a limit of {limit}");
        let left = moved.stream_position().unwrap();
        assert_eq!(left, 3, "the shared offset behind a limit of {limit}");
    }
}

#[test]
fn a_removal_whose_aside_entry_leaves_ahead_of_its_comparison_names_the_failed_return() {
    use super::state::{COMPARING, remove_read, replaced, unlinked, unlinked_unsynced, unreturned};
    for form in ["synced", "unsynced", "read"] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let record = dir.join("record");
        std::fs::write(&record, b"one\n").unwrap();
        let file = std::fs::File::open(&record).unwrap();
        let written = inode(&record);
        let taken = dir.join(format!("record.{}.aside", std::process::id()));
        let moved = dir.join("moved");
        let leave = {
            let (taken, moved) = (taken.clone(), moved.clone());
            move || std::fs::rename(&taken, &moved).unwrap()
        };
        COMPARING.set(Some(Box::new(leave)));
        let removed = match form {
            "synced" => unlinked(dir, "record", &file),
            "unsynced" => unlinked_unsynced(dir, "record", &file),
            _ => remove_read(dir, "record", 8, |_| true),
        };
        assert!(COMPARING.take().is_none(), "{form}: premise: it left");
        let refused = removed.unwrap_err();
        let kind = std::io::ErrorKind::NotFound;
        assert_eq!(refused.kind(), kind, "{form}: {refused}");
        assert!(
            unreturned(&refused) && !replaced(&refused),
            "{form}: {refused}"
        );
        let told = refused.to_string();
        let unread = format!("the entry taken from {} is unread: ", record.display());
        assert!(
            told.starts_with(&unread) && told.contains(", and its return failed: "),
            "{form}: {told}"
        );
        assert_eq!(names(dir), ["moved"], "{form}");
        assert_eq!(inode(&moved), written, "{form}: by its inode");
    }
}

/// After `unlinked` or `unlinked_unsynced` matches the aside entry's device and inode to `file`, a second lookup selects the entry to unlink. If a writer moves the matched file to `kept` and replaces the aside entry between lookups, the removal unlinks the replacement and returns `true`. Only `kept` remains, with the matched file's inode and bytes.
#[test]
fn a_file_swapped_onto_the_aside_name_between_a_removal_s_comparison_and_its_unlink_is_unlinked() {
    use super::state::{DISCARDING, unlinked, unlinked_unsynced};
    for synced in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let record = dir.join("record");
        std::fs::write(&record, b"one\n").unwrap();
        let file = std::fs::File::open(&record).unwrap();
        let compared = inode(&record);
        let taken = dir.join(format!("record.{}.aside", std::process::id()));
        let swapped = std::rc::Rc::new(std::cell::Cell::new(None));
        let swap = {
            let (kept, side, swapped) = (dir.join("kept"), dir.join("side"), swapped.clone());
            move || {
                assert_eq!(
                    inode(&taken),
                    compared,
                    "premise: the compared file is aside"
                );
                std::fs::rename(&taken, &kept).unwrap();
                std::fs::write(&side, b"two\n").unwrap();
                swapped.set(Some(inode(&side)));
                std::fs::rename(&side, &taken).unwrap();
            }
        };
        DISCARDING.set(Some(Box::new(swap)));
        let removed = match synced {
            true => unlinked(dir, "record", &file),
            false => unlinked_unsynced(dir, "record", &file),
        };
        assert!(DISCARDING.take().is_none(), "premise: the swap ran");
        assert_ne!(swapped.get(), Some(compared), "{synced}: another file");
        assert!(removed.unwrap(), "{synced}: the removal reports an unlink");
        assert_eq!(
            names(dir),
            ["kept"],
            "{synced}: the writer's file is unlinked"
        );
        assert_eq!(inode(&dir.join("kept")), compared, "{synced}: by its inode");
        let held = read(dir, "kept").unwrap();
        assert_eq!(held.as_deref(), Some("one\n"), "{synced}: by its bytes");
    }
}

/// Three code tokens by which a source of the cell could call the bind module's record writer: `write_kept`,
/// which hands its file back on success alone, `write_bytes`, which hands none back, and `write_kept_answered`,
/// which returns the written file beside the writer's answer. The guard reads no other write of that module,
/// such as `write_private` or the typed `Mappings::write`.
const WRITERS: [&str; 3] = ["write_kept", "write_bytes", "write_kept_answered"];

fn names_a_record_writer(text: &str) -> bool {
    let tokens = crate::oracle::guard_tests::tokens(text);
    (tokens.iter()).any(|token| WRITERS.contains(token))
}

/// The cell calls the record writer by one of the names of `WRITERS` in one place, the head form's item
/// `written`, which `state::published` calls, so the one reader of the writer's refusals reads every write that
/// a source of the cell makes by one of those names. The handoff's typed write of the mappings record, in
/// `handed` of both binding files, stands outside them and reads its own error. Among the cell's sources
/// that hold no cases, the head form's binding file alone names a writer, once and in that item: the entry
/// point that returns the written file. The start form's file names none: its item `written` is the
/// harness's own writer, which hands its file back behind its rename as that entry point does. A second source
/// that called the entry point itself would pass a reading of `write_kept` and `write_bytes` alone.
#[test]
fn only_the_binding_file_s_item_written_names_a_record_writer_of_the_cell() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut sources = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut sources);
    let unchecked: Vec<&str> = (sources.iter())
        .filter(|(path, text)| {
            let binding = path == "binding.rs" || path == "binding_start.rs";
            !binding && !path.ends_with("_tests.rs") && names_a_record_writer(text)
        })
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(
        unchecked,
        Vec::<&str>::new(),
        "a code reference to a record writer outside the two binding files"
    );
    let source = |file: &str| {
        let found = (sources.iter()).find(|(path, _)| path == file);
        let (_, text) = found.unwrap_or_else(|| panic!("{file} is a source of the cell"));
        text.as_str()
    };
    let named = |file: &str| {
        let tokens = crate::oracle::guard_tests::tokens(source(file));
        WRITERS.map(|writer| tokens.iter().filter(|token| **token == writer).count())
    };
    let item = |file: &str| {
        let text = source(file);
        let opening = "pub(crate) fn written(path: &Path, bytes: &[u8])";
        let from = text.find(opening);
        let body = &text[from.unwrap_or_else(|| panic!("{file} holds the item written"))..];
        &body[..body.find("\n}\n").expect("the item's closing brace")]
    };
    // Laid over the start commit, `binding.rs` holds the bytes of `binding_start.rs`, so there neither file
    // names a writer.
    let built = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => [0, 0, 0],
        false => [0, 0, 1],
    };
    for (file, writers) in [("binding_start.rs", [0, 0, 0]), ("binding.rs", built)] {
        assert_eq!(named(file), writers, "{file}: {WRITERS:?}");
        let in_its_item = names_a_record_writer(item(file));
        assert_eq!(in_its_item, writers != [0, 0, 0], "{file}: in its item");
    }
    for (text, names) in [
        ("let write = Files::write_kept;\n", true),
        ("Files::write_bytes (path, b\"x\")?;\n", true),
        ("Mappings::write_kept_answered(path, bytes)\n", true),
        ("// write_kept(path)\nlet text = \"write_bytes(\";\n", false),
    ] {
        assert_eq!(names_a_record_writer(text), names, "{text}");
    }
}

fn outside_the_start_form(path: &str) -> bool {
    matches!(
        path,
        "binding.rs"
            | "commands_tests/replaced.rs"
            | "gate_tests.rs"
            | "holds_tests/gone.rs"
            | "owner_tests/reach.rs"
            | "replace_tests/act.rs"
            | "counted.rs"
            | "lent.rs"
            | "owners.rs"
            | "owners_tests.rs"
            | "shipped.rs"
            | "shipped_tests.rs"
            | "shipped_ebs_tests.rs"
            | "shipped_hdd_tests.rs"
    ) || path.starts_with("binding/")
        || path.starts_with("counted/")
}

#[test]
fn only_the_binding_files_and_the_head_form_s_bodies_name_an_item_of_the_bind_module() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut sources = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut sources);
    let needles = [concat!("crate::", "bind::"), concat!("crate::", "bind;")];
    let names = |text: &str| needles.iter().any(|needle| text.contains(needle));
    let head_only = |path: &str| path == "binding_start.rs" || outside_the_start_form(path);
    let naming: Vec<&str> = (sources.iter())
        .filter(|(path, text)| !head_only(path) && names(text))
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(
        naming,
        Vec::<&str>::new(),
        "a file the start form compiles names an item of the bind module"
    );
    let held: Vec<&str> = (sources.iter())
        .filter(|(path, text)| head_only(path) && names(text))
        .map(|(path, _)| path.as_str())
        .collect();
    assert!(
        held.contains(&"binding.rs"),
        "the scan finds the name where it stands: {held:?}"
    );
}

/// An empty entry marks a match of the scratch module's path that lacks a direct item name.
fn scratch_items(text: &str) -> Vec<&str> {
    let module = concat!("crate::", "scratch");
    let named = |(at, _): (usize, &str)| {
        let item = text[at + module.len()..].strip_prefix("::").unwrap_or("");
        let word = |c: char| c == '_' || c.is_ascii_alphanumeric();
        &item[..item.find(|c| !word(c)).unwrap_or(item.len())]
    };
    text.match_indices(module).map(named).collect()
}

/// The start commit's scratch module supplies `own_dir` as its only item available to cell files.
#[test]
fn a_file_the_start_form_compiles_names_own_dir_alone_of_the_scratch_module() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut sources = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut sources);
    let compiled = || (sources.iter()).filter(|(path, _)| !outside_the_start_form(path));
    let named: Vec<(&str, &str)> = compiled()
        .flat_map(|(path, text)| {
            let items = scratch_items(text).into_iter();
            items.map(move |item| (path.as_str(), item))
        })
        .collect();
    let lacked: Vec<&(&str, &str)> = (named.iter())
        .filter(|(_, item)| *item != "own_dir")
        .collect();
    assert_eq!(
        lacked,
        Vec::<&(&str, &str)>::new(),
        "a file the start form compiles names an item the start commit's scratch module lacks"
    );
    assert!(
        named.contains(&("device_tests.rs", "own_dir")),
        "the scan finds the name where it stands: {named:?}"
    );
    let module = concat!("crate::", "scratch");
    for (text, items) in [
        (
            format!("let dir = {module}::own_dir(base, \"cell\", 0o700);"),
            vec!["own_dir"],
        ),
        (
            format!("let base = {module}::select(temp, home, owner);"),
            vec!["select"],
        ),
        (format!("use {module}::{{own_dir, select}};"), vec![""]),
        (format!("use {module};"), vec![""]),
        (format!("{module}_tests::base()"), vec![""]),
        (
            format!("{module}::own_dir(a); {module}::temp_base(b)"),
            vec!["own_dir", "temp_base"],
        ),
    ] {
        assert_eq!(scratch_items(&text), items, "{text}");
    }
}

#[test]
fn a_removal_whose_directory_sync_reports_not_found_returns_that_error_with_no_second_sync() {
    use super::binding::{RecordStep, Scripted};
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let scratch = Scratch::new();
    let dir = scratch.path();
    publish(dir, "record", b"one\n").unwrap();
    let failed = (RecordStep::DirectorySync, Scripted::Errno(libc::ENOENT));
    let (removed, reached) =
        super::owner_tests::scripted(vec![failed], Box::new(|_| {}), || remove(dir, "record"));
    assert_eq!(
        removed.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound)
    );
    assert_eq!(
        reached,
        [
            (RecordStep::Unlink, None),
            (RecordStep::DirectoryOpen, None),
            (RecordStep::DirectorySync, Some(failed.1)),
        ]
    );
    assert!(!dir.join("record").exists());
    let (absent, reached) =
        super::owner_tests::scripted(vec![], Box::new(|_| {}), || remove(dir, "record"));
    assert_eq!(absent.map_err(|error| error.kind()), Ok(()));
    assert_eq!(reached.len(), 3, "{reached:?}");

    let other = Scratch::new();
    for (synced, kind) in [(dir, Err(Some(libc::EIO))), (other.path(), Ok(()))] {
        publish(dir, "record", b"one\n").unwrap();
        let failed = (RecordStep::DirectorySync, super::binding::eio_on(synced));
        let (removed, reached) =
            super::owner_tests::scripted(vec![failed], Box::new(|_| {}), || remove(dir, "record"));
        let sync = "the removal syncs the directory that held the record";
        assert_eq!(
            removed.map_err(|error| error.raw_os_error()),
            kind,
            "{sync}"
        );
        assert_eq!(reached.len(), 3, "{reached:?}");
        assert!(!dir.join("record").exists());
        assert!(other.path().read_dir().unwrap().next().is_none());
    }

    publish(dir, "record", b"one\n").unwrap();
    let unopened = (RecordStep::DirectoryOpen, Scripted::Errno(libc::ENOENT));
    let (removed, reached) =
        super::owner_tests::scripted(vec![unopened], Box::new(|_| {}), || remove(dir, "record"));
    assert_eq!(
        removed.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound),
        "a directory open that reports NotFound"
    );
    assert_eq!(
        reached,
        [
            (RecordStep::Unlink, None),
            (RecordStep::DirectoryOpen, Some(unopened.1)),
        ]
    );
    assert!(!dir.join("record").exists());
}

#[test]
fn a_failed_directory_sync_leaves_each_install_s_collision_and_its_identity_check_in_force() {
    use super::binding::{RecordStep, Scripted};
    use super::state::{lodged, lodged_first, replaced};
    use std::os::unix::fs::MetadataExt;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Row {
        FirstLinkFindsAnEntry,
        FirstLinkReplacedAtTheSync,
        PlainLinkFindsAnEntry,
    }
    let rows = [
        Row::FirstLinkFindsAnEntry,
        Row::FirstLinkReplacedAtTheSync,
        Row::PlainLinkFindsAnEntry,
    ];
    for row in rows {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let record = dir.join("record");
        let planted = std::rc::Rc::new(std::cell::Cell::new(None));
        let plant = {
            let (record, side, planted) = (record.clone(), dir.join("side"), planted.clone());
            move || {
                std::fs::write(&side, b"another\n").unwrap();
                std::fs::rename(&side, &record).unwrap();
                planted.set(Some(std::fs::symlink_metadata(&record).unwrap().ino()));
            }
        };
        let mut at_sync = None;
        match row {
            Row::FirstLinkReplacedAtTheSync => at_sync = Some(plant),
            _ => plant(),
        }
        let observe = Box::new(move |step| {
            if step == RecordStep::DirectorySync
                && let Some(plant) = at_sync.take()
            {
                plant();
            }
        });
        let failed = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
        let (returned, reached) =
            super::owner_tests::scripted(vec![failed], observe, || match row {
                Row::PlainLinkFindsAnEntry => lodged(dir, "record", b"one\n"),
                _ => lodged_first(dir, "record", b"one\n").map(|()| true),
            });
        let label = format!("{row:?}: {returned:?}, {reached:?}");
        match (row, returned) {
            (Row::PlainLinkFindsAnEntry, Ok(false)) => {}
            (Row::FirstLinkFindsAnEntry | Row::FirstLinkReplacedAtTheSync, Err(error))
                if replaced(&error) => {}
            _ => panic!("{label}"),
        }
        let synced = reached
            .iter()
            .any(|(step, _)| *step == RecordStep::DirectorySync);
        assert_eq!(synced, row == Row::FirstLinkReplacedAtTheSync, "{label}");
        let planted = planted
            .get()
            .expect("the premise: the other file was planted");
        let inode = std::fs::symlink_metadata(&record).unwrap().ino();
        assert_eq!(inode, planted, "{label}: the other file by its inode");
        assert_eq!(std::fs::read(&record).unwrap(), b"another\n", "{label}");
        assert_eq!(names(dir), ["record"], "{label}");
    }
}

#[test]
fn a_file_rewritten_in_place_between_a_removal_s_read_and_its_take_stays_at_the_name() {
    use super::state::{TAKING, remove_read};
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let record = dir.join("record");
    std::fs::write(&record, b"one\n").unwrap();
    let planted = std::fs::symlink_metadata(&record).unwrap().ino();
    let rewrite = {
        let record = record.clone();
        move || {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&record)
                .unwrap();
            file.write_all(b"two\n").unwrap();
        }
    };
    TAKING.set(Some(Box::new(rewrite)));
    let removed = remove_read(dir, "record", 8, |held| held == b"one\n");
    assert!(TAKING.take().is_none(), "premise: the file was rewritten");
    assert!(!removed.unwrap(), "the rewritten file is no removal");
    assert_eq!(std::fs::read(&record).unwrap(), b"two\n");
    let inode = std::fs::symlink_metadata(&record).unwrap().ino();
    assert_eq!(inode, planted, "the rewritten file by its inode");
    assert_eq!(names(dir), ["record"]);

    let grow = {
        let record = record.clone();
        move || {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&record)
                .unwrap();
            file.write_all(b"tail\n").unwrap();
        }
    };
    TAKING.set(Some(Box::new(grow)));
    let removed = remove_read(dir, "record", 4, |held| held == b"two\n");
    assert!(TAKING.take().is_none(), "premise: the file grew");
    assert!(
        !removed.unwrap(),
        "a file grown past the limit is no removal"
    );
    assert_eq!(std::fs::read(&record).unwrap(), b"two\ntail\n");
    assert_eq!(names(dir), ["record"]);
    assert!(remove_read(dir, "record", 16, |held| held == b"two\ntail\n").unwrap());
    assert_eq!(names(dir), [""; 0]);
}

#[test]
fn a_held_install_that_fails_ahead_of_its_link_says_so_and_the_first_one_s_file_stays() {
    use super::state::{REFUSED, lodged_held, own, remove_own};
    let scratch = Scratch::new();
    let dir = scratch.path();
    assert!(lodged_held(dir, "record", b"one\n").unwrap());
    let first = inode(&dir.join("record"));

    REFUSED.set(Some(libc::ENOSPC));
    let second = lodged_held(dir, "record", b"two\n").unwrap_err();
    assert!(
        REFUSED.take().is_none(),
        "premise: the second install was refused"
    );
    assert_eq!(
        (second.linked, second.error.raw_os_error()),
        (false, Some(libc::ENOSPC)),
        "the call made no link"
    );
    assert!(
        own(dir, "record").unwrap(),
        "the first install is still held"
    );
    assert_eq!(read(dir, "record").unwrap().as_deref(), Some("one\n"));
    assert_eq!(inode(&dir.join("record")), first, "by its inode");

    use super::binding::{RecordStep, Scripted};
    let other = Scratch::new();
    let dir = other.path();
    let unsynced = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let install = || lodged_held(dir, "record", b"one\n");
    let (linked, _) = super::owner_tests::scripted(unsynced, Box::new(|_| {}), install);
    let linked = linked.unwrap_err();
    assert_eq!(
        (linked.linked, linked.error.raw_os_error()),
        (true, Some(libc::EIO)),
        "the call linked its file ahead of the failed sync"
    );
    assert!(own(dir, "record").unwrap(), "and holds it for its removal");
    remove_own(dir, "record").unwrap();
    assert_eq!(names(dir), Vec::<String>::new());
}
