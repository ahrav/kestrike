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
