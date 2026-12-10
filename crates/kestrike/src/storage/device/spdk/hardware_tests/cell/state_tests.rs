//! The state directory's files: a publish replaces a regular file whole, and a directory, a link and a FIFO are refused without a wait.
use std::os::unix::ffi::OsStrExt;

use super::owner_tests::Scratch;
use super::state::{TEXT_LIMIT, publish, read, read_bounded, remove};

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

/// A file installed beside its staging link reads as the writer's own, and its removal unlinks both names. A file that another writer puts at the name, by a rename over it or behind an unlink of it, reads as another's: the removal leaves it by its inode and its bytes, removes the staging link and returns the error `replaced` reads true for. A plain install leaves no staging link, so its file reads as no writer's own.
#[test]
fn a_removal_of_the_writer_s_own_file_leaves_a_file_another_writer_put_at_the_name() {
    use super::state::{lodged, lodged_beside, own, remove_own, replaced};
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let (record, staged) = (dir.join("record"), dir.join("record.tmp"));
    let inode = |path: &std::path::Path| std::fs::symlink_metadata(path).unwrap().ino();
    remove_own(dir, "record").unwrap();
    assert!(lodged_beside(dir, "record", b"one\n").unwrap());
    assert!(own(dir, "record").unwrap());
    assert_eq!(inode(&record), inode(&staged));
    assert!(
        !lodged_beside(dir, "record", b"two\n").unwrap(),
        "a standing entry"
    );
    assert_eq!(read(dir, "record").unwrap().as_deref(), Some("one\n"));
    assert!(
        !staged.exists(),
        "the refused install's staged file is removed"
    );
    assert!(!own(dir, "record").unwrap(), "no staging link, no own file");
    std::fs::remove_file(&record).unwrap();

    for renamed in [true, false] {
        assert!(lodged_beside(dir, "record", b"one\n").unwrap());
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
        assert!(!staged.exists(), "{renamed}");
        std::fs::remove_file(&record).unwrap();
    }

    assert!(lodged_beside(dir, "record", b"one\n").unwrap());
    remove_own(dir, "record").unwrap();
    assert!(!record.exists() && !staged.exists());
    assert!(lodged(dir, "record", b"one\n").unwrap());
    assert!(!staged.exists() && !own(dir, "record").unwrap());
    assert!(replaced(&remove_own(dir, "record").unwrap_err()));
    assert_eq!(read(dir, "record").unwrap().as_deref(), Some("one\n"));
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
