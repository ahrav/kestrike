//! Distinct path spellings can observe different revisions of one file within a single census.

use super::{
    Store,
    test_support::{top, val},
};
use crate::{
    json::{Object, Value},
    paths::tests::Scratch,
    text::Text,
};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

use super::{
    spans::PARSES,
    store::{FAIL_CLOSE, OPENS, read_complete},
};

#[test]
fn allocation_failure_ends_the_read_unless_close_failed() {
    use std::io::{Error, ErrorKind};
    let alloc = || Err(Error::from(ErrorKind::OutOfMemory));
    assert_eq!(
        read_complete(alloc(), Ok(())),
        Err(super::End::SourceMemory)
    );
    assert_eq!(
        read_complete(alloc(), Err(Error::other("close"))),
        Ok(false)
    );
    assert_eq!(
        read_complete(Err(Error::from_raw_os_error(libc::ENOMEM)), Ok(())),
        Ok(false)
    );
    assert_eq!(
        read_complete(Err(ErrorKind::WouldBlock.into()), Ok(())),
        Ok(false)
    );
    assert_eq!(read_complete(Ok(1), Ok(())), Ok(true));
}

#[test]
fn an_empty_top_reads_the_current_directory_for_both_globs_and_sources() {
    let mut store = Store::new(std::path::Path::new(""));
    assert!(
        store
            .globbed(&[val("Cargo.tom*")])
            .unwrap()
            .contains(&Text::from("Cargo.toml"))
    );
    assert_eq!(
        store.globbed(&[val("Cargo.tom*")]).unwrap(),
        Store::new(std::path::Path::new("."))
            .globbed(&[val("Cargo.tom*")])
            .unwrap()
    );
    assert!(store.load(&val("Cargo.toml")).unwrap().is_some());
    let top = std::path::Path::new("sub//./dir/../");
    assert_eq!(Store::new(top).top.as_os_str(), top.as_os_str());
}

#[cfg(target_os = "linux")]
#[test]
fn only_an_explicit_dot_spends_two_bytes_of_the_relative_path_limit() {
    use std::path::Path;

    std::thread::spawn(|| {
        let dir = Scratch::new("census-relative-limit");
        // SAFETY: CLONE_FS takes no pointer and gives this thread a private working directory on success.
        assert_eq!(unsafe { libc::unshare(libc::CLONE_FS) }, 0);
        std::env::set_current_dir(&dir.0).unwrap();
        let component = "d".repeat(254);
        let parent = [component.as_str(); 16].join("/");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&parent)
            .unwrap();
        let leaf = format!("{parent}/atomic-field.rs");
        assert_eq!(leaf.len() + 1, libc::PATH_MAX as usize);
        File::create_new(&leaf)
            .unwrap()
            .write_all(b"fn atomic() {}")
            .unwrap();
        let pattern = [val(&leaf.replacen(&component, "*", 1))];
        let mut bare = Store::new(Path::new(""));
        assert_eq!(bare.text(&val(&leaf)).unwrap(), Some("fn atomic() {}"));
        assert_eq!(
            bare.globbed(&pattern).unwrap().as_ref(),
            [Text::from(leaf.as_str())]
        );
        let mut dotted = Store::new(Path::new("."));
        assert_eq!(dotted.text(&val(&leaf)).unwrap(), None);
        assert!(matches!(
            dotted.globbed(&pattern),
            Err(super::End::GlobIo {
                errno: Some(libc::ENAMETOOLONG),
                ..
            })
        ));
    })
    .join()
    .unwrap();
}

#[test]
fn an_open_source_survives_a_status_error_except_for_a_bad_descriptor() {
    let dir = Scratch::new("source-status");
    File::create_new(dir.0.join("src.rs"))
        .unwrap()
        .write_all(b"abc\r\ndef")
        .unwrap();
    for (errno, expected) in [(libc::EIO, Some("abc\ndef")), (libc::EBADF, None)] {
        let mut store = Store::new(&dir.0);
        super::store::STATUS_ERROR.set(Some(std::io::Error::from_raw_os_error(errno)));
        assert_eq!(store.text(&val("src.rs")).unwrap(), expected);
    }
}

/// A source is scanned as the compiler reads it. A carriage return with no line feed behind it keeps a
/// line comment open, so a source that holds one ends the read with its file and line. The interpreter
/// line of a source is blank: the quote on it opens no literal over the item below.
#[test]
fn a_source_is_read_without_its_interpreter_line_and_refused_for_a_lone_carriage_return() {
    let dir = Scratch::new("source-form");
    let item = "static X: AtomicU8 = 0;\n";
    for (name, text) in [
        ("line.rs", format!("#!/bin/tool \"\n{item}")),
        ("lone.rs", format!("// a note\r{item}")),
    ] {
        fs::write(dir.0.join(name), text).unwrap();
    }
    let mut store = Store::new(&dir.0);
    let blank = " ".repeat("#!/bin/tool \"".len());
    let read = store.text(&val("line.rs")).unwrap();
    assert_eq!(read, Some(format!("{blank}\n{item}").as_str()));
    let Err(super::End::SourceForm(reason)) = store.text(&val("lone.rs")) else {
        panic!("the read ends")
    };
    assert!(reason.contains("lone.rs: line 1: "), "{reason}");
}

#[test]
fn a_source_read_failure_reaches_the_word_as_an_end_or_a_refusal() {
    let dir = Scratch::new("word-read");
    File::create_new(dir.0.join("src"))
        .unwrap()
        .write_all(b"static X: AtomicU8 = 0;")
        .unwrap();
    for alloc in [true, false] {
        let mut store = Store::new(&dir.0);
        super::store::READ_ERROR.set(Some(if alloc {
            std::io::ErrorKind::OutOfMemory.into()
        } else {
            std::io::Error::from_raw_os_error(libc::ENOMEM)
        }));
        let mut refs = Vec::new();
        let result = store.atomics(
            &[static_word("src", "X")],
            |_, _| false,
            |code, r| refs.push((code, r)),
        );
        assert!(super::store::READ_ERROR.take().is_none());
        if alloc {
            assert_eq!(result, Err(super::End::SourceMemory));
            assert!(refs.is_empty());
        } else {
            assert!(result.unwrap().is_empty());
            assert_eq!(
                refs,
                [(
                    "missing-source",
                    Text::from(
                        "words entry {'path': 'src', 'static': 'X'} names no readable declaration"
                    )
                )]
            );
        }
    }
}

#[test]
fn an_open_directory_is_rejected_before_the_source_read() {
    let dir = Scratch::new("word-dir");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(dir.0.join("directory"))
        .unwrap();
    std::os::unix::fs::symlink("directory", dir.0.join("link")).unwrap();
    File::create_new(dir.0.join("file")).unwrap();
    let mut store = Store::new(&dir.0);
    super::store::READ_ERROR.set(Some(std::io::ErrorKind::OutOfMemory.into()));
    assert!(store.load(&val("link")).unwrap().is_none());
    assert!(matches!(
        store.load(&val("file")),
        Err(super::End::SourceMemory)
    ));
    assert!(super::store::READ_ERROR.take().is_none());
}

#[test]
fn a_nonblocking_prefix_becomes_source_only_after_eof() {
    use std::{os::fd::OwnedFd, os::unix::net::UnixStream};
    let (r, mut writer) = UnixStream::pair().unwrap();
    r.set_nonblocking(true).unwrap();
    let reader = File::from(OwnedFd::from(r));
    for bytes in [b"".as_slice(), b"static X: AtomicU8 = 0;", b"\xff"] {
        writer.write_all(bytes).unwrap();
        assert!(
            super::store::read_opened(reader.try_clone().unwrap(), Path::new("source"))
                .unwrap()
                .is_none()
        );
    }
    writer.write_all(b"static X: AtomicU8 = 0;").unwrap();
    writer.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(
        super::store::read_opened(reader, Path::new("source"))
            .unwrap()
            .unwrap()
            .original,
        "static X: AtomicU8 = 0;"
    );
}

#[test]
fn a_word_at_the_readers_maximum_depth_keeps_its_complete_refusal() {
    let levels = crate::json::MAX_DEPTH - 1;
    let value = format!("{}0{}", "[".repeat(levels), "]".repeat(levels));
    let word = crate::json::parse_unique(&format!("{{\"a\":{value}}}")).unwrap();
    let mut refs = Vec::new();
    Store::new(&top())
        .atomics(
            &[word],
            |_, _| false,
            |code, reason| refs.push((code, reason)),
        )
        .unwrap();
    assert_eq!(
        refs,
        [(
            "missing-source",
            Text::from(format!(
                "words entry {{'a': {value}}} names no readable declaration"
            ))
        )]
    );
}

fn static_word(path: &str, name: &str) -> Value {
    let mut word = Object::new();
    word.insert("path", val(path));
    word.insert("static", val(name));
    Value::Object(word)
}

#[test]
fn a_failed_close_caches_an_unreadable_source_and_refuses_its_word() {
    let dir = Scratch::new("census-close");
    File::create_new(dir.0.join("src.rs"))
        .unwrap()
        .write_all(b"static X: AtomicU8 = 0;")
        .unwrap();
    let mut store = Store::new(&dir.0);
    FAIL_CLOSE.set(true);
    assert!(store.load(&val("src.rs")).unwrap().is_none());
    let mut refs = Vec::new();
    let read = store
        .atomics(
            &[static_word("src.rs", "X"), static_word("./src.rs", "X")],
            |_, _| false,
            |code, reason| refs.push((code, reason)),
        )
        .unwrap();
    assert_eq!(
        refs,
        [(
            "missing-source",
            Text::from(
                "words entry {'path': 'src.rs', 'static': 'X'} names no readable declaration"
            )
        )]
    );
    assert_eq!(
        read,
        [(
            Text::from("X"),
            std::sync::Arc::from([Text::from("./src.rs")])
        )]
    );
}

#[test]
fn a_long_static_keeps_its_complete_name_and_visible_path() {
    let dir = Scratch::new("census-static");
    let name = super::test_support::long_name();
    writeln!(
        File::create_new(dir.0.join("src.rs")).unwrap(),
        "static {name}: AtomicU8 = 0;"
    )
    .unwrap();
    let fields = Store::new(&dir.0)
        .atomics(
            &[static_word("src.rs", &name)],
            |_, _| false,
            |code, _| panic!("unexpected {code}"),
        )
        .unwrap();
    assert_eq!(fields.len(), 1);
    assert!(fields[0].0.to_str() == Some(name.as_str()));
    assert_eq!(&*fields[0].1, [Text::from("src.rs")]);
}

#[test]
fn a_root_status_error_leaves_the_glob_available_for_a_retry() {
    let dir = Scratch::new("census-retry");
    let blocked = dir.0.join("blocked");
    let top = blocked.join("inner");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&top)
        .unwrap();
    File::create_new(top.join("leaf.rs")).unwrap();
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = top
        .metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
    let mut store = Store::new(&top);
    let args = [val("*.rs")];
    let first = store.globbed(&args);
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o700)).unwrap();
    if denied {
        assert!(matches!(
            first,
            Err(super::End::GlobIo {
                kind: std::io::ErrorKind::PermissionDenied,
                ..
            })
        ));
    } else {
        assert_eq!(first.unwrap().as_ref(), [Text::from("leaf.rs")]);
    }
    assert_eq!(
        store.globbed(&args).unwrap().as_ref(),
        [Text::from("leaf.rs")]
    );
}

#[test]
fn directory_status_distinguishes_absence_from_unreadable_metadata() {
    for errno in [libc::ENOENT, libc::ENOTDIR, libc::ELOOP, libc::EBADF] {
        assert!(
            super::files::status::<()>(Err(std::io::Error::from_raw_os_error(errno)))
                .unwrap()
                .is_none()
        );
    }
    for errno in [libc::EACCES, libc::EPERM, libc::ENAMETOOLONG] {
        assert_eq!(
            super::files::status::<()>(Err(std::io::Error::from_raw_os_error(errno)))
                .unwrap_err()
                .raw_os_error(),
            Some(errno)
        );
    }
}

#[test]
fn analyses_and_spans_share_the_first_read_of_each_spelling() {
    OPENS.set(0);
    PARSES.set(0);
    let dir = Scratch::new("census-read");
    let mut store = Store::new(&dir.0);
    let path = val("a.rs");
    let alias = val("./a.rs");
    assert_eq!(store.text(&path).unwrap(), None);
    let file = dir.0.join("a.rs");
    File::create_new(&file)
        .unwrap()
        .write_all(b"fn live() {}")
        .unwrap();
    assert_eq!(store.text(&alias).unwrap(), Some("fn live() {}"));
    assert_eq!(store.text(&path).unwrap(), None);
    fs::remove_file(file).unwrap();
    assert_eq!(OPENS.get(), 2);
    assert_eq!(PARSES.get(), 0);
    assert!(!store.parsed(&Text::from("./a.rs")));
    let spans = store.spans(&alias).unwrap();
    assert_eq!(spans[0].name, "live");
    let first = spans.as_ptr();
    assert!(store.parsed(&Text::from("./a.rs")));
    assert_eq!(store.spans(&alias).unwrap().as_ptr(), first);
    assert_eq!(OPENS.get(), 2);
    assert_eq!(PARSES.get(), 1);
}

#[test]
fn a_deep_glob_reaches_the_leaf_with_pending_siblings_at_each_level() {
    let dir = Scratch::new("census-siblings");
    let mut dirs = Vec::new();
    let mut parent = dir.0.clone();
    for _ in 0..64 {
        for name in ["a", "b"] {
            let child = parent.join(name);
            fs::DirBuilder::new().mode(0o700).create(&child).unwrap();
            dirs.push(child);
        }
        parent = fs::read_dir(parent)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
    }
    let leaf = parent.join("leaf.rs");
    File::create_new(&leaf).unwrap();
    let result = Store::new(&dir.0).globbed(&[val("**/*.rs")]);
    fs::remove_file(&leaf).unwrap();
    for child in dirs.iter().rev() {
        fs::remove_dir(child).unwrap();
    }
    assert_eq!(
        result.unwrap().as_ref(),
        [Text::from_os(
            leaf.strip_prefix(&dir.0).unwrap().as_os_str()
        )]
    );
}

#[test]
fn repeated_globs_keep_the_listing_of_the_first_call() {
    let dir = Scratch::new("census-list");
    let mut store = Store::new(&dir.0);
    let glob = val("*.rs");
    assert!(
        store
            .globbed(std::slice::from_ref(&glob))
            .unwrap()
            .is_empty()
    );
    File::create_new(dir.0.join("a.rs")).unwrap();
    assert_eq!(
        store
            .globbed(&[glob.clone(), glob.clone()])
            .unwrap()
            .as_ref(),
        [Text::from("a.rs"), Text::from("a.rs")]
    );
    assert!(store.globbed(&[glob]).unwrap().is_empty());
}

#[test]
fn a_private_word_is_visible_to_the_declaring_modules_descendants() {
    let mut store = Store::new(&top());
    let path = |name: &str| Text::from(format!("crates/kestrike/src/storage/{name}"));
    let closing = path("closing.rs");
    assert_eq!(
        store.visible(&closing, "    ").unwrap().as_ref(),
        std::slice::from_ref(&closing)
    );
    let volume = store.visible(&path("volume/mod.rs"), "    ").unwrap();
    assert!(volume.contains(&path("volume/mod.rs")));
    assert!(volume.contains(&path("volume/attach.rs")));
    assert!(!volume.contains(&closing));
    let device = store.visible(&path("device/mod.rs"), "    ").unwrap();
    assert!(device.contains(&path("device/spdk/mod.rs")));
    assert!(device.iter().all(|p| p.starts_with(&path("device/"))));
    let parent = store
        .visible(&path("volume/mod.rs"), "    pub(super) ")
        .unwrap();
    assert!(parent.contains(&closing));
    let native = Text::from("crates/kestrike/src/native/env.rs");
    assert!(!parent.contains(&native));
    assert!(
        store
            .visible(&path("volume/mod.rs"), "    pub(crate) ")
            .unwrap()
            .contains(&native)
    );
}
