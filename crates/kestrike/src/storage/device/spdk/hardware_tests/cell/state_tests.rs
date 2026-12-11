//! The state directory's files: a publish replaces a regular file whole, and a directory, a link and a FIFO are refused without a wait.
use std::os::unix::ffi::OsStrExt;

use super::owner_tests::{Scratch, own_uid, staged_mode};
use super::state::{
    TEXT_LIMIT, aside, cleared, cleared_by, lock_file, lock_path, locked_by, made_private,
    made_private_by, private_dir, publish, read, read_bounded, remove, staging,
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
    let record = dir.join("record");
    let observe = Box::new(move |at| {
        if at == RecordStep::DirectorySync {
            std::fs::remove_file(&record).unwrap();
        }
    });
    let (published, _) =
        super::owner_tests::scripted(Vec::new(), observe, || publish(&dir, "record", b"two\n"));
    let kind = std::io::ErrorKind::NotFound;
    let removed = published.unwrap_err();
    assert_eq!(removed.kind(), kind, "a name removed behind the rename");
    assert!(!super::state::replaced(&removed), "a name removed");
    let other = std::io::Error::other("an error of kind Other");
    assert!(!super::state::replaced(&other), "{other}");
}

#[test]
fn a_cleanup_unlinks_a_name_only_where_it_reads_there_the_bytes_it_wrote() {
    use super::state::{remove_written, replaced};
    let scratch = Scratch::new();
    let dir = scratch.path();
    remove_written(dir, "record", b"one\n").unwrap();
    publish(dir, "record", b"one\n").unwrap();
    for (bytes, what) in [
        (&b"two\n"[..], "other bytes"),
        (b"one", "a prefix of the file"),
        (b"one\n\n", "the file as a prefix"),
        (b"", "no bytes"),
    ] {
        let refused = remove_written(dir, "record", bytes).unwrap_err();
        let named = dir.join("record").display().to_string();
        assert!(replaced(&refused), "{what}: {refused}");
        assert!(refused.to_string().starts_with(&named), "{what}: {refused}");
        assert_eq!(read(dir, "record").unwrap().as_deref(), Some("one\n"));
    }
    remove_written(dir, "record", b"one\n").unwrap();
    assert_eq!(read(dir, "record").unwrap(), None, "the bytes written");
    std::fs::write(dir.join("target"), "one\n").unwrap();
    std::os::unix::fs::symlink(dir.join("target"), dir.join("link")).unwrap();
    std::fs::create_dir(dir.join("taken")).unwrap();
    for name in ["link", "taken"] {
        let refused = remove_written(dir, name, b"one\n").unwrap_err();
        let named = dir.join(name).display().to_string();
        assert!(refused.to_string().starts_with(&named), "{refused}");
        assert!(std::fs::symlink_metadata(dir.join(name)).is_ok(), "{name}");
    }
    assert_eq!(std::fs::read(dir.join("target")).unwrap(), b"one\n");
}

fn names_a_record_writer(text: &str) -> bool {
    let tokens = crate::oracle::guard_tests::tokens(text);
    (tokens.iter()).any(|token| matches!(*token, "write_kept" | "write_bytes"))
}

#[test]
fn only_the_state_module_of_the_cell_names_write_kept_or_write_bytes() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut sources = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut sources);
    let unchecked: Vec<&str> = (sources.iter())
        .filter(|(path, text)| {
            path != "state.rs" && !path.ends_with("_tests.rs") && names_a_record_writer(text)
        })
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(
        unchecked,
        Vec::<&str>::new(),
        "a code reference to write_kept or write_bytes outside state.rs"
    );
    for (text, names) in [
        ("let write = Files::write_kept;\n", true),
        ("Files::write_bytes (path, b\"x\")?;\n", true),
        ("// write_kept(path)\nlet text = \"write_bytes(\";\n", false),
    ] {
        assert_eq!(names_a_record_writer(text), names, "{text}");
    }
}

#[test]
fn only_the_binding_files_and_the_head_form_s_bodies_name_an_item_of_the_bind_module() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut sources = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut sources);
    let needles = [concat!("crate::", "bind::"), concat!("crate::", "bind;")];
    let names = |text: &str| needles.iter().any(|needle| text.contains(needle));
    let head_only = |path: &str| {
        matches!(
            path,
            "binding.rs" | "binding_start.rs" | "owner_tests/reach.rs"
        ) || path.starts_with("binding/")
    };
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
}
