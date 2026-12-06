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
    use super::binding::{RecordStep, SCRIPT, Script};
    let scratch = Scratch::new();
    let dir = scratch.path();
    publish(dir, "record", b"one\n").unwrap();
    let staged = dir.join("record.tmp");
    let script = Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |at| {
            if at == RecordStep::Rename {
                std::fs::remove_file(&staged).unwrap();
                std::fs::write(&staged, b"other\n").unwrap();
            }
        }),
    };
    SCRIPT.with(|slot| *slot.borrow_mut() = Some(script));
    let published = publish(dir, "record", b"two\n");
    let script = SCRIPT.with(|slot| slot.borrow_mut().take()).unwrap();
    assert!(
        script
            .reached
            .iter()
            .any(|(at, _)| *at == RecordStep::Rename)
    );
    let refused = published.unwrap_err();
    let named = format!(
        "{} is another entry than the file written",
        dir.join("record").display()
    );
    assert_eq!(refused.to_string(), named);
    assert_eq!(read(dir, "record").unwrap().as_deref(), Some("other\n"));
}

#[test]
fn only_the_state_module_of_the_cell_calls_the_bind_module_s_record_writers() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut sources = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut sources);
    let unchecked: Vec<&str> = (sources.iter())
        .filter(|(path, text)| {
            let writes = text.contains("write_kept(") || text.contains("write_bytes(");
            path != "state.rs" && !path.ends_with("_tests.rs") && writes
        })
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(
        unchecked,
        Vec::<&str>::new(),
        "a call of write_kept or write_bytes outside state.rs"
    );
}
