//! Descriptor checks distinguish sibling includes from ordinary source reads.

use std::fs::{self, File};
use std::io::{Seek, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use crate::ownership::PathError;
use crate::paths::tests::Scratch;

#[cfg(target_os = "linux")]
use super::roots::sibling_with;
use super::roots::{
    open_source, open_source_with, placed_root, read_source, sibling_text, source_text,
};

/// The library root of `package` as [`placed_root`] reads it, by its name and its text.
fn placed_text(package: &Path) -> Result<Option<(&'static str, String)>, PathError> {
    Ok(placed_root(package, false)?.map(|(name, root)| (name, root.text)))
}

/// What a walk reads for `body`, the text of an inline module of the library root of
/// `package`, once it selects the module: the text with its sibling includes spliced from the
/// root's sibling files, or `body` as written where none is replaced.
fn selected(package: &Path, body: &str) -> Result<String, PathError> {
    let (_, root) = placed_root(package, false)?.expect("the package holds a library root");
    let mut siblings = root
        .siblings
        .expect("a placed root keeps its sibling files");
    let spliced = siblings.module_spliced(body, &mut |_| {})?;
    Ok(spliced.unwrap_or_else(|| body.to_owned()))
}

fn flags(file: &File) -> i32 {
    // SAFETY: `file` holds the descriptor open and F_GETFL reads no third argument.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "{}", std::io::Error::last_os_error());
    flags
}

#[test]
fn a_source_open_follows_a_final_link_and_carries_o_nonblock() {
    let scratch = Scratch::new("source-open");
    let regular = scratch.0.join("regular");
    File::create_new(&regular).unwrap();
    let link = scratch.0.join("link");
    symlink(&regular, &link).unwrap();
    assert_ne!(
        flags(&open_source(&link).unwrap().unwrap()) & libc::O_NONBLOCK,
        0
    );
}

pub(crate) fn fifo(path: &Path) {
    let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

fn cleared(path: &Path) {
    fs::remove_dir(path)
        .or_else(|_| fs::remove_file(path))
        .unwrap();
}

#[test]
fn an_entry_swapped_behind_its_open_is_read_as_the_file_the_open_found() {
    let scratch = Scratch::new("source-swap");
    let path = scratch.0.join("module.rs");
    let other = scratch.0.join("other.rs");
    let renamed = || {
        fs::write(&other, "second").unwrap();
        fs::rename(&other, &path).unwrap();
    };
    let directory = || {
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
    };
    let pipe = || {
        fs::remove_file(&path).unwrap();
        fifo(&path);
    };
    let swaps: [(&dyn Fn(), Option<&str>); 3] = [
        (&renamed, Some("second")),
        (&directory, None),
        (&pipe, None),
    ];
    for (swap, later) in swaps {
        fs::write(&path, "first").unwrap();
        let file = open_source_with(&path, swap).unwrap().unwrap();
        assert_eq!(source_text(file, &path).unwrap(), "first");
        assert_eq!(read_source(&path).unwrap().as_deref(), later);
        cleared(&path);
    }
}

#[test]
fn a_directory_or_a_fifo_at_the_open_is_no_source_after_a_file_takes_its_path() {
    let scratch = Scratch::new("source-kind");
    let path = scratch.0.join("module.rs");
    let other = scratch.0.join("other.rs");
    let replace = || {
        fs::write(&other, "text").unwrap();
        cleared(&path);
        fs::rename(&other, &path).unwrap();
    };
    fs::create_dir(&path).unwrap();
    assert!(open_source_with(&path, replace).unwrap().is_none());
    assert_eq!(read_source(&path).unwrap().as_deref(), Some("text"));
    fs::remove_file(&path).unwrap();
    fifo(&path);
    assert!(open_source_with(&path, replace).unwrap().is_none());
    assert_eq!(read_source(&path).unwrap().as_deref(), Some("text"));
}

#[test]
fn sibling_descriptors_check_the_type_and_read_no_byte_of_a_file_above_the_limit() {
    let scratch = Scratch::new("sibling-read");
    let path = scratch.0.join("regular");
    let file = File::create_new(&path).unwrap();
    let mut read = 0;
    assert_eq!(
        sibling_text(File::open(&path).unwrap(), &mut read)
            .ok()
            .as_deref(),
        Some("")
    );
    let (reader, writer) = UnixStream::pair().unwrap();
    drop(writer);
    let socket = File::from(OwnedFd::from(reader));
    assert_eq!(sibling_text(socket, &mut read).ok(), None);
    let limit = 8 << 20;
    file.set_len(limit + 2).unwrap();
    let mut reader = File::open(&path).unwrap();
    let over = sibling_text(reader.try_clone().unwrap(), &mut read);
    assert_eq!(over.ok(), None);
    assert_eq!((reader.stream_position().unwrap(), read), (0, 0));
}

#[test]
fn a_linked_package_splices_a_sibling_under_its_resolved_directory() {
    let scratch = Scratch::new("linked-package");
    let package = scratch.0.join("original");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let alias = scratch.0.join("alias");
    symlink(&package, &alias).unwrap();
    fs::write(source.join("lib.rs"), "::core::include!(\"part\");").unwrap();
    let absent = placed_text(&alias).unwrap_err();
    assert_eq!(absent.path(), alias.join("src/part"));
    fs::write(source.join("part"), "body").unwrap();
    let read = Some(("lib.rs", "body".to_owned()));
    assert_eq!(placed_text(&alias).unwrap(), read);
}

#[test]
fn a_source_of_the_limit_reads_and_one_byte_more_is_refused_with_its_path() {
    let scratch = Scratch::new("source-limit");
    let path = scratch.0.join("module.rs");
    let limit: u64 = 8 << 20;
    let mut file = File::create_new(&path).unwrap();
    file.write_all(&vec![b'a'; limit as usize]).unwrap();
    let whole = read_source(&path).unwrap().unwrap();
    assert_eq!(whole.len() as u64, limit);
    file.write_all("é".as_bytes()).unwrap();
    for read in [
        read_source(&path),
        source_text(open_source(&path).unwrap().unwrap(), &path).map(Some),
    ] {
        let error = read.unwrap_err();
        assert_eq!(error.path(), path);
        assert_eq!(error.error().kind(), std::io::ErrorKind::FileTooLarge);
    }
    let package = scratch.0.join("package");
    fs::create_dir_all(package.join("src")).unwrap();
    fs::rename(&path, package.join("src/lib.rs")).unwrap();
    let error = placed_text(&package).unwrap_err();
    assert_eq!(error.path(), package.join("src/lib.rs"));
    assert_eq!(error.error().kind(), std::io::ErrorKind::FileTooLarge);
    fs::write(&path, [b'a', 0xff]).unwrap();
    let error = read_source(&path).unwrap_err();
    assert_eq!(error.error().kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(
        error.error().to_string(),
        "stream did not contain valid UTF-8"
    );
}

/// A data open of `path` generates an `IN_OPEN` event; an `O_PATH` open leaves the queue unchanged.
#[cfg(target_os = "linux")]
pub(crate) fn watched(path: &Path) -> File {
    use rustix::fs::inotify;
    let queue = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC)
        .expect("the watch's queue is made");
    inotify::add_watch(&queue, path, inotify::WatchFlags::OPEN).expect("the watch is added");
    File::from(queue)
}

/// `opens` counts the records of `queue` since its last read. The kernel merges an `IN_OPEN`
/// record into an unread one before it, so each case reads the count behind one call.
#[cfg(target_os = "linux")]
pub(crate) fn opens(queue: &mut File) -> usize {
    use std::io::Read;
    let record = size_of::<libc::inotify_event>();
    let mut records = [0u8; 1024];
    match queue.read(&mut records) {
        Ok(read) => {
            assert_eq!(
                read % record,
                0,
                "a watch on one entry queues records with no name"
            );
            read / record
        }
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => 0,
        Err(error) => panic!("the watch's queue reads: {error}"),
    }
}

#[cfg(target_os = "linux")]
fn socket(path: &Path) {
    use rustix::fs::{CWD, FileType, Mode, mknodat};
    mknodat(CWD, path, FileType::Socket, Mode::from_raw_mode(0o600), 0)
        .expect("the socket's entry is made");
}

/// Opening a FIFO for reading lets a writer blocked in `open` proceed.
#[cfg(target_os = "linux")]
#[test]
fn a_fifo_or_a_socket_at_a_source_path_gets_no_data_open_and_a_regular_file_gets_one() {
    let scratch = Scratch::new("source-opens");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let (root, part, bound) = (
        source.join("lib.rs"),
        source.join("part"),
        source.join("bound.rs"),
    );
    let call = "::core::include!(\"part\");";
    fs::write(&root, call).unwrap();
    fifo(&part);
    socket(&bound);
    let (mut at_root, mut at_part, mut at_bound) =
        (watched(&root), watched(&part), watched(&bound));
    for (path, queue) in [(&part, &mut at_part), (&bound, &mut at_bound)] {
        assert!(open_source(path).unwrap().is_none());
        assert_eq!(opens(queue), 0, "{}", path.display());
        assert_eq!(read_source(path).unwrap(), None);
        assert_eq!(opens(queue), 0, "{}", path.display());
    }
    assert_eq!(read_source(&root).unwrap().as_deref(), Some(call));
    assert_eq!(opens(&mut at_root), 1);
    assert_eq!(placed_text(&package).unwrap_err().path(), part);
    assert_eq!((opens(&mut at_root), opens(&mut at_part)), (1, 0));
    fs::remove_file(&part).unwrap();
    fs::write(&part, "body").unwrap();
    let mut at_part = watched(&part);
    let read = Some(("lib.rs", "body".to_owned()));
    assert_eq!(placed_text(&package).unwrap(), read);
    assert_eq!(opens(&mut at_part), 1);
}

#[test]
fn a_sibling_include_is_read_through_a_link_that_stays_inside_its_package() {
    let scratch = Scratch::new("sibling-outside");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("lib.rs"), "::core::include!(\"part\");").unwrap();
    let outside = scratch.0.join("outside");
    fs::write(&outside, "body").unwrap();
    let part = source.join("part");
    symlink(&outside, &part).unwrap();
    assert_eq!(placed_text(&package).unwrap_err().path(), part);
    fs::remove_file(&part).unwrap();
    fs::rename(&outside, source.join("inside")).unwrap();
    symlink("inside", &part).unwrap();
    let read = Some(("lib.rs", "body".to_owned()));
    assert_eq!(placed_text(&package).unwrap(), read);
}

#[test]
fn a_path_with_a_nul_byte_is_no_source() {
    let scratch = Scratch::new("source-nul");
    let nul = scratch.0.join("a\0b.rs");
    assert!(open_source(&nul).unwrap().is_none());
    assert_eq!(read_source(&nul).unwrap(), None);
}

#[cfg(target_os = "linux")]
#[test]
fn a_directory_closed_to_this_process_is_no_source() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("source-closed");
    let closed = scratch.0.join("closed.rs");
    fs::create_dir(&closed).unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let found = open_source(&closed);
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(found.unwrap().is_none());
}

/// `denied` holds where this process is refused the read open of `path`; a process that passes
/// permission checks reads a file of mode 0.
fn denied(path: &Path) -> bool {
    match File::open(path) {
        Ok(_) => false,
        Err(error) => {
            assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
            true
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_under_a_write_lease_is_a_fault_of_would_block_that_names_it() {
    use crate::red_green::evidence::tests::Lease;

    let scratch = Scratch::new("source-lease");
    let path = scratch.0.join("module.rs");
    fs::write(&path, "text").unwrap();
    let Some(lease) = Lease::take(&path) else {
        eprintln!("the filesystem refuses a write lease, so the property is not exercised");
        return;
    };
    let found = open_source(&path);
    assert!(lease.broken(), "the read open meets the lease");
    let fault = found.unwrap_err();
    assert_eq!(fault.path(), path);
    assert_eq!(fault.error().raw_os_error(), Some(libc::EWOULDBLOCK));
    assert_eq!(read_source(&path).unwrap().as_deref(), Some("text"));
}

#[test]
fn a_file_this_process_may_not_read_is_a_fault_that_names_it() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("source-denied");
    let path = scratch.0.join("module.rs");
    fs::write(&path, "text").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if !denied(&path) {
        assert_eq!(read_source(&path).unwrap().as_deref(), Some("text"));
        return;
    }
    let fault = open_source(&path).unwrap_err();
    assert_eq!(fault.path(), path);
    assert_eq!(fault.error().kind(), std::io::ErrorKind::PermissionDenied);
}

#[cfg(target_os = "linux")]
#[test]
fn a_thread_with_its_own_descriptor_table_reads_a_root_and_its_sibling() {
    let scratch = Scratch::new("source-unshared");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("lib.rs"), "::core::include!(\"part\");").unwrap();
    fs::write(source.join("part"), "body").unwrap();
    let read = std::thread::spawn(move || {
        // SAFETY: `unshare` takes one flag word, and `CLONE_FILES` gives the calling thread a copy
        // of the descriptor table.
        let unshared = unsafe { libc::unshare(libc::CLONE_FILES) };
        assert_eq!(unshared, 0, "{}", std::io::Error::last_os_error());
        placed_text(&package)
    })
    .join()
    .unwrap();
    assert_eq!(read.unwrap(), Some(("lib.rs", "body".to_owned())));
}

#[cfg(target_os = "linux")]
#[test]
fn an_include_whose_held_name_is_removed_is_not_read_under_a_package_named_for_its_link() {
    let scratch = Scratch::new("sibling-removed");
    let package = scratch.0.join("sample (deleted)");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let outside = scratch.0.join("sample");
    let part = source.join("part");
    symlink(&outside, &part).unwrap();
    let removed = || fs::remove_file(&outside).unwrap();

    fs::write(&outside, "body").unwrap();
    assert_eq!(sibling_with(&part, &package, &mut 0, || {}).ok(), None);
    assert_eq!(sibling_with(&part, &package, &mut 0, removed).ok(), None);

    fs::write(&outside, "body").unwrap();
    fs::hard_link(&outside, scratch.0.join("second")).unwrap();
    assert_eq!(sibling_with(&part, &package, &mut 0, removed).ok(), None);

    let inside = source.join("inside");
    fs::write(&inside, "body").unwrap();
    assert_eq!(
        sibling_with(&inside, &package, &mut 0, || {})
            .ok()
            .as_deref(),
        Some("body")
    );
    assert_eq!(
        sibling_with(&inside, &package, &mut 0, || fs::remove_file(&inside)
            .unwrap())
        .ok(),
        None
    );
}

#[test]
fn a_root_whose_text_with_its_includes_passes_the_limit_is_refused_with_its_path() {
    let scratch = Scratch::new("root-sum");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let limit: usize = 8 << 20;
    fs::write(source.join("part"), "a".repeat((1 << 20) - 1)).unwrap();
    let calls = "::core::include!(\"part\");\n".repeat(8);
    fs::write(source.join("lib.rs"), &calls).unwrap();
    let (_, whole) = placed_text(&package).unwrap().unwrap();
    assert_eq!(whole.len(), limit);
    fs::write(source.join("lib.rs"), format!("{calls}b")).unwrap();
    let error = placed_text(&package).unwrap_err();
    assert_eq!(error.path(), source.join("lib.rs"));
    assert_eq!(error.error().kind(), std::io::ErrorKind::FileTooLarge);
}

#[test]
fn a_root_within_the_limit_once_spliced_reads_whatever_the_order_of_its_includes() {
    let limit: usize = 8 << 20;
    let (grow, shrink) = (
        "::core::include!(\"grow\");",
        "::core::include!(\"a_part_with_no_text\");",
    );
    for calls in [[grow, shrink], [shrink, grow]] {
        let scratch = Scratch::new("root-sum-order");
        let package = scratch.0.join("package");
        let source = package.join("src");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("grow"), "a".repeat(grow.len() + 8)).unwrap();
        fs::write(source.join("a_part_with_no_text"), "").unwrap();
        let padding = "/".repeat(limit - grow.len() - shrink.len() - 3);
        let text = format!("{}\n{padding}\n{}\n", calls[0], calls[1]);
        assert_eq!(text.len(), limit);
        fs::write(source.join("lib.rs"), &text).unwrap();
        let (_, placed) = placed_text(&package).unwrap().unwrap();
        assert_eq!(placed.len(), limit + 8 - shrink.len(), "{calls:?}");
    }
}

/// In CR CR LF, the second CR pairs with LF and the first is lone. `placed_root` checks an
/// included sibling before CRLF normalization, so the first CR triggers `InvalidData` with the
/// sibling's path and line. A sibling whose lines end in CR LF is the control.
#[test]
fn a_placed_root_refuses_a_sibling_with_a_lone_carriage_return_ahead_of_a_line_end() {
    let scratch = Scratch::new("sibling-returns");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("lib.rs"), "::core::include!(\"body.rs\");\n").unwrap();
    let body = source.join("body.rs");
    fs::write(&body, "#[test]\r\nfn t() {}\r\n").unwrap();
    let read = ("lib.rs", "#[test]\nfn t() {}\n\n".to_owned());
    assert_eq!(placed_text(&package).unwrap(), Some(read));
    fs::write(
        &body,
        "#[test]\r\nfn t() {}\r\n// note\r\r\nfn hidden() {}\n",
    )
    .unwrap();
    let refused = placed_text(&package).unwrap_err();
    assert_eq!(refused.path(), body);
    assert_eq!(refused.error().kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(
        refused.error().to_string(),
        "line 3: a carriage return with no line feed behind it"
    );
}

/// Tokens inside the parentheses or brackets of a macro call are the call's input. `placed_root`
/// preserves the attributed include of `returned.rs` as macro input and
/// splices the top-level include. Inside an inline module it leaves an
/// unattributed include and one with an outer attribute as written, and the walk that selects the
/// module splices the first and rejects the second with the root's path.
#[test]
fn a_placed_root_preserves_an_include_inside_parentheses_or_brackets() {
    let scratch = Scratch::new("sibling-inert");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("body.rs"), "#[test]\nfn t() {}\n").unwrap();
    fs::write(source.join("returned.rs"), "// note\rfn hidden() {}\n").unwrap();
    let lib = source.join("lib.rs");
    for (open, close) in [("(", ")"), ("[", "]")] {
        let inert = format!(
            "discard!{open}\n#[cfg(any())]\n::core::include!(\"returned.rs\");\n{close};\n"
        );
        fs::write(&lib, format!("{inert}::core::include!(\"body.rs\");\n")).unwrap();
        let read = ("lib.rs", format!("{inert}#[test]\nfn t() {{}}\n\n"));
        assert_eq!(placed_text(&package).expect(open), Some(read));
    }
    let held = "mod held {\n    #[cfg(any())]\n    ::core::include!(\"body.rs\");\n}\n";
    fs::write(&lib, held).unwrap();
    let written = Some(("lib.rs", held.to_owned()));
    assert_eq!(placed_text(&package).unwrap(), written);
    let refused = selected(&package, &held["mod held {".len()..held.len() - 2]).unwrap_err();
    assert_eq!(refused.path(), lib);
    let words = refused.error().to_string();
    assert!(
        words.starts_with("an outer attribute on the include"),
        "{words}"
    );
    let plain = held.replace("    #[cfg(any())]\n", "");
    fs::write(&lib, &plain).unwrap();
    assert_eq!(
        placed_text(&package).unwrap(),
        Some(("lib.rs", plain.clone()))
    );
    let body = &plain["mod held {".len()..plain.len() - 2];
    assert_eq!(
        selected(&package, body).unwrap(),
        "\n#[test]\nfn t() {}\n\n"
    );
}

/// The rules of a `macro_rules!` definition are expanded where the macro is called and never at
/// the definition. An include inside the definition's braces, attributed or not, stays as written
/// and has no file opened, at the root's outer depth and inside an inline module, and
/// the include below the definition is spliced.
#[test]
fn a_root_preserves_an_attributed_include_inside_a_macro_definition() {
    let scratch = Scratch::new("sibling-defined");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("body.rs"), "#[test]\nfn t() {}\n").unwrap();
    fs::write(source.join("returned.rs"), "// note\rfn hidden() {}\n").unwrap();
    let lib = source.join("lib.rs");
    let rules = "() => {\n    #[cfg(any())]\n    ::core::include!(\"returned.rs\");\n};\n";
    for defined in [
        format!("macro_rules! unused {{\n{rules}}}\n"),
        format!("macro_rules ! r#try\n{{\n{rules}}}\n"),
        format!("mod held {{\nmacro_rules! unused {{\n{rules}}}\n}}\n"),
    ] {
        fs::write(&lib, format!("{defined}::core::include!(\"body.rs\");\n")).unwrap();
        let read = ("lib.rs", format!("{defined}#[test]\nfn t() {{}}\n\n"));
        assert_eq!(placed_text(&package).expect(&defined), Some(read));
    }
    let plain = "macro_rules! unused {\n() => {\n    ::core::include!(\"returned.rs\");\n};\n}\n";
    fs::write(&lib, plain).unwrap();
    let read = ("lib.rs", plain.to_owned());
    assert_eq!(placed_text(&package).unwrap(), Some(read));
}

/// A sibling that opens with a byte order mark is spliced without it, and an include whose sibling
/// leaves a block comment open stays as written.
#[test]
fn a_sibling_loses_its_byte_order_mark_and_stays_out_with_an_open_comment() {
    let scratch = Scratch::new("sibling-mark");
    let source = scratch.0.join("src");
    fs::create_dir(&source).unwrap();
    let root = "::core::include!(\"marked.rs\");\n::core::include!(\"open.rs\");\n";
    fs::write(source.join("lib.rs"), root).unwrap();
    fs::write(source.join("marked.rs"), "\u{feff}fn t() {}\n").unwrap();
    fs::write(source.join("open.rs"), "fn u() {}\n/* a note\n").unwrap();
    let spliced = "fn t() {}\n\n::core::include!(\"open.rs\");\n".to_owned();
    assert_eq!(placed_text(&scratch.0).unwrap(), Some(("lib.rs", spliced)));
}

/// Rust decodes the escapes of a cooked string literal, so `include!("a\x2ers")` includes
/// `a.rs`. `placed_root` refuses a root whose item include has a literal that holds a backslash and
/// opens no file for it, beside a file whose name is the literal's written spelling.
#[test]
fn a_placed_root_refuses_an_include_whose_literal_holds_a_backslash() {
    let scratch = Scratch::new("sibling-escaped");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let root = "::core::include!(\"a\\x2ers\");\n::core::include!(\"plain.rs\");\n";
    fs::write(source.join("lib.rs"), root).unwrap();
    fs::write(source.join("a.rs"), "#[test]\nfn real() {}\n").unwrap();
    fs::write(source.join("a\\x2ers"), "#[test]\nfn decoy() {}\n").unwrap();
    fs::write(source.join("plain.rs"), "#[test]\nfn t() {}\n").unwrap();
    let lib = source.join("lib.rs");
    let refused = placed_text(&package).unwrap_err();
    assert_eq!(refused.path(), lib);
    let words = refused.error().to_string();
    assert!(words.contains("a name that holds a backslash"), "{words}");
    let mut asked = Vec::new();
    let opened = &mut |path: &Path| asked.push(path.to_owned());
    super::roots::spliced_with(root, &source, &package, &lib, opened).unwrap_err();
    assert_eq!(asked, Vec::<PathBuf>::new());
}

/// The splice opens no file for a call that gives the root no item, in the place of a constant's
/// value, and none for a call whose macro it cannot name, which refuses the root.
#[test]
fn a_placed_root_opens_no_file_for_an_include_of_a_value_or_of_an_unclear_name() {
    let scratch = Scratch::new("sibling-unopened");
    let source = scratch.0.join("src");
    let asked = |root: &str| {
        let mut asked = Vec::new();
        let opened = &mut |path: &Path| asked.push(path.to_owned());
        let lib = source.join("lib.rs");
        let read = super::roots::spliced_with(root, &source, &scratch.0, &lib, opened);
        (read.is_ok(), asked)
    };
    let call = "::core::include!(\"part.rs\");\n";
    assert_eq!(asked(&format!("const X: u8 =\n{call}")), (true, vec![]));
    for root in [
        call.replace("::core::", ""),
        call.replace("::core::", "::std::"),
        format!("extern crate self as core;\n{call}"),
    ] {
        assert_eq!(asked(&root), (false, vec![]), "{root}");
    }
    assert_eq!(asked(call), (false, vec![source.join("part.rs")]));
}

/// The compiler reads an `r` into the token ahead of it also where marks stand between it and the
/// quote, as an edition ahead of 2024 takes `"a"r#"b"#`, and a text that ends such a token with
/// another letter, or that parts the two with a blank, is read.
#[test]
fn a_text_with_an_r_that_touches_the_token_ahead_of_a_quote_is_refused() {
    use super::lexed;

    let path = Path::new("a.rs");
    let refused = |text: &str| lexed(format!("quiet!({text});\n"), path).is_err();
    for text in [
        "\"a\"r\"b\"",
        "\"a\"r#\"b\"#",
        "'a'br##\"b\"##",
        "\"a\"r#cr\"b\"",
    ] {
        assert!(refused(text), "{text}");
    }
    for text in [
        "\"a\" r\"b\"",
        "\"a\"s\"b\"",
        "a.r\"b\"",
        "br#\"b\"#",
        "(\"a\")r\"b\"",
    ] {
        assert!(!refused(text), "{text}");
    }
}

/// The splice imports a sibling where the build puts its items in a module the reader
/// follows: at the root's own scope, or directly inside inline modules. The braces of a macro's
/// input and a function's body, at the root or inside an inline module, are token trees it
/// leaves opaque: `placed_root` opens no file for an include there, so the sibling with a lone
/// carriage return is no fault, and splices the include at the root's own scope. The include
/// inside two inline modules stays as written in the root's text, and the walk that selects
/// the inner module splices it.
#[test]
fn a_placed_root_imports_a_sibling_at_the_scope_of_a_module_alone() {
    let scratch = Scratch::new("sibling-scope");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("body.rs"), "#[test]\nfn t() {}\n").unwrap();
    fs::write(source.join("returned.rs"), "// note\rfn hidden() {}\n").unwrap();
    let opaque = concat!(
        "keep! {\n::core::include!(\"returned.rs\");\n}\n",
        "fn outer() {\n::core::include!(\"returned.rs\");\n}\n",
        "mod held {\nfn inner() {\n::core::include!(\"returned.rs\");\n}\n}\n",
    );
    let modules =
        |inner: &str, body: &str| format!("mod first {{\nmod second {{\n{inner}}}\n}}\n{body}");
    let call = "::core::include!(\"body.rs\");\n";
    let root = format!("{opaque}{}", modules(call, call));
    fs::write(source.join("lib.rs"), root).unwrap();
    let read = format!("{opaque}{}", modules(call, "#[test]\nfn t() {}\n\n"));
    assert_eq!(placed_text(&package).unwrap(), Some(("lib.rs", read)));
    let first = format!("\nmod second {{\n{call}}}\n");
    assert_eq!(selected(&package, &first).unwrap(), first);
    let second = selected(&package, &format!("\n{call}")).unwrap();
    assert_eq!(second, "\n#[test]\nfn t() {}\n\n");
    let inner = "\nfn inner() {\n::core::include!(\"returned.rs\");\n}\n";
    assert_eq!(selected(&package, inner).unwrap(), inner);
}

/// Text spliced into an inline module has no file of its own, so a module the sibling declares
/// would be resolved under the inline module's directory and not beside the sibling. A strict
/// read leaves such an include as written: the module below it names no test, and the file
/// under the inline module's directory does not answer for it. A sibling that declares no
/// module is spliced into an inline module, and a sibling's module list at the root's own
/// scope is read.
#[test]
fn a_placed_root_leaves_a_sibling_that_declares_a_module_out_of_an_inline_module() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let scratch = Scratch::new("sibling-modules");
    let package = scratch.0.join("crates/k");
    let source = package.join("src");
    fs::create_dir_all(source.join("held")).unwrap();
    let listed = "::core::include!(\"listing.rs\");\n";
    let root = format!(
        "mod held {{\n{listed}}}\nmod plain {{\n::core::include!(\"body.rs\");\n}}\n{listed}"
    );
    fs::write(source.join("lib.rs"), root).unwrap();
    fs::write(source.join("listing.rs"), "mod child;\n").unwrap();
    fs::write(source.join("body.rs"), "#[test]\nfn t() {}\n").unwrap();
    let under = "#[test]\nfn t() {\n    under()\n}\n";
    fs::write(source.join("held/child.rs"), under).unwrap();
    let beside = "#[test]\nfn t() {\n    beside()\n}\n";
    fs::write(source.join("child.rs"), beside).unwrap();
    let read = format!(
        "mod held {{\n{listed}}}\nmod plain {{\n::core::include!(\"body.rs\");\n}}\nmod child;\n\n"
    );
    assert_eq!(placed_text(&package).unwrap(), Some(("lib.rs", read)));
    assert_eq!(
        selected(&package, &format!("\n{listed}")).unwrap(),
        format!("\n{listed}")
    );
    assert_eq!(
        selected(&package, "\n::core::include!(\"body.rs\");\n").unwrap(),
        "\n#[test]\nfn t() {}\n\n"
    );
    let k = OsStr::new("k");
    let mut reader = Reader::new(&scratch.0);
    let library = Start::Library;
    assert!(
        !reader
            .declares_test_from("held::child::t", k, library)
            .unwrap()
    );
    assert!(reader.declares_test_from("plain::t", k, library).unwrap());
    assert!(reader.declares_test_from("child::t", k, library).unwrap());
    let text = reader.control_text_from("child::t", k, library).unwrap();
    assert!(text.contains("beside()"), "{text}");
}

/// Rust reads an included file as token trees of its own. Spliced as text, a sibling that
/// closes a brace it did not open ends the scope it is spliced into and puts the items behind
/// it outside that scope, and one that leaves a brace open puts the root's next item inside
/// a module of its own. A strict read refuses each by a count of the sibling's masked
/// delimiters, with the sibling's path, so no test is taken from the moved items: the first
/// where a walk selects the inline module that includes it, the second at the root's read. A
/// sibling whose groups close is spliced, and so is the module tree that the kernel's roots
/// include.
#[test]
fn a_placed_root_refuses_a_sibling_that_closes_or_leaves_open_a_scope_of_its_includer() {
    use std::ffi::OsStr;

    use super::recorded_tests::checkout;
    use super::roots::source_root;
    use super::{Reader, Start};

    let scratch = Scratch::new("sibling-balance");
    let package = scratch.0.join("crates/k");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let (lib, part) = (source.join("lib.rs"), source.join("part.rs"));
    let k = OsStr::new("k");
    let held = "mod held {\n::core::include!(\"part.rs\");\n}\n";
    for (root, body, moved) in [
        (
            held,
            "}\n#[test]\nfn moved() {}\nconst _: () = {\n",
            "held::moved",
        ),
        (
            "::core::include!(\"part.rs\");\n#[test]\nfn next() {}\n}\n",
            "mod wrapped {\n",
            "wrapped::next",
        ),
    ] {
        fs::write(&lib, root).unwrap();
        fs::write(&part, body).unwrap();
        let mut reader = Reader::new(&scratch.0);
        let refused = reader
            .declares_test_from(moved, k, Start::Library)
            .unwrap_err();
        assert_eq!(refused.path(), part, "{moved}");
        assert_eq!(refused.error().kind(), std::io::ErrorKind::InvalidData);
    }
    fs::write(&lib, held).unwrap();
    fs::write(
        &part,
        "#[test]\nfn kept() {\n    if on() {\n        call(&[1]);\n    }\n}\n",
    )
    .unwrap();
    let mut reader = Reader::new(&scratch.0);
    let kept = reader.declares_test_from("held::kept", k, Start::Library);
    assert!(kept.unwrap());
    let kernel = checkout().join("crates/kestrike");
    let (_, library) = placed_text(&kernel).unwrap().unwrap();
    assert!(library.contains("\npub mod storage;\n"));
    assert!(source_root(&kernel, "worker.rs").unwrap().is_some());
}

/// A root's splices open a sibling file at the first include that names it and keep what was
/// read for every later one, at the root's own scope and in each inline module a walk
/// selects: the include of a module list at the root's scope and sixteen selections of an
/// inline module that includes the list, where it is left as written, cost one open, and two
/// selections of a module that includes a plain sibling cost one. The file-scope module list
/// and the plain inline sibling are spliced.
#[test]
fn a_strict_splice_opens_each_sibling_file_once_whatever_the_count_of_its_includes() {
    use super::roots::spliced_with;

    let scratch = Scratch::new("sibling-once");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let root = source.join("lib.rs");
    let (listing, body) = (source.join("listing.rs"), source.join("body.rs"));
    fs::write(&listing, "mod child;\n").unwrap();
    fs::write(&body, "#[test]\nfn t() {}\n").unwrap();
    let (held, plain) = (
        "\n::core::include!(\"listing.rs\");\n",
        "\n::core::include!(\"body.rs\");\n",
    );
    let modules = format!("mod held {{{held}}}\nmod plain {{{plain}}}\n");
    let text = format!("{modules}::core::include!(\"listing.rs\");\n");
    let mut opens = Vec::new();
    let mut opened = |path: &Path| opens.push(path.to_owned());
    let read = spliced_with(&text, &source, &package, &root, &mut opened).unwrap();
    assert_eq!(read.text, format!("{modules}mod child;\n\n"));
    let mut siblings = read.siblings.unwrap();
    for _ in 0..16 {
        let left = siblings.module_spliced(held, &mut opened).unwrap();
        assert_eq!(left, None);
    }
    for _ in 0..2 {
        let spliced = siblings.module_spliced(plain, &mut opened).unwrap();
        assert_eq!(spliced.as_deref(), Some("\n#[test]\nfn t() {}\n\n"));
    }
    assert_eq!(opens, [listing, body]);
}

/// The bytes of the sibling files a root's splices read stay within the limit of a root with
/// its includes in all, for a file left as written as for one that is spliced: a module list
/// of half the limit, included inside an inline module, is read once and left there, and a
/// second such file passes the sum and is refused with the root's path.
#[test]
fn a_strict_splice_charges_each_sibling_file_it_reads_spliced_or_left_as_written() {
    use super::roots::spliced_with;

    let scratch = Scratch::new("sibling-charge");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let root = source.join("lib.rs");
    let limit: usize = 8 << 20;
    let list = format!("mod child;\n{}\n", "/".repeat(limit / 2));
    for name in ["first.rs", "second.rs"] {
        fs::write(source.join(name), &list).unwrap();
    }
    let (first, second) = (
        "\n::core::include!(\"first.rs\");\n",
        "\n::core::include!(\"second.rs\");\n",
    );
    let text = format!("mod a {{{first}}}\nmod b {{{second}}}\n");
    let read = spliced_with(&text, &source, &package, &root, &mut |_| {}).unwrap();
    assert_eq!(read.text, text);
    let mut siblings = read.siblings.unwrap();
    for _ in 0..4 {
        let left = siblings.module_spliced(first, &mut |_| {}).unwrap();
        assert_eq!(left, None);
    }
    let refused = siblings.module_spliced(second, &mut |_| {}).unwrap_err();
    assert_eq!(refused.path(), root);
    assert_eq!(refused.error().kind(), std::io::ErrorKind::FileTooLarge);
}

/// A walk opens the sibling of an include inside an inline module when it selects the
/// module, behind the module's gates. A sibling the reader cannot read, here one with a
/// carriage return alone, faults no test where the build leaves its module out or where the
/// test's way does not enter the module; the same sibling in a module the build compiles is
/// the fault of a test below that module alone. A readable sibling of a module the build
/// compiles gives its test, and a module behind a condition the build cannot weigh, as the
/// worker's contract case stands in the kernel, is refused for the tests below it and opens
/// no file for the others.
#[test]
fn a_sibling_inside_an_inline_module_is_opened_where_the_walk_selects_the_module() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let scratch = Scratch::new("sibling-selected");
    let source = scratch.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    let returned = source.join("returned.rs");
    fs::write(&returned, "// note\r#[test]\nfn hidden() {}\n").unwrap();
    fs::write(source.join("body.rs"), "#[test]\nfn t() {}\n").unwrap();
    let root = concat!(
        "#[cfg(target_arch = \"left_out\")]\nmod off {\n    ::core::include!(\"returned.rs\");\n}\n",
        "#[cfg(protocol_contract)]\nmod contract {\n    ::core::include!(\"returned.rs\");\n}\n",
        "mod broken {\n    ::core::include!(\"returned.rs\");\n}\n",
        "#[cfg(test)]\nmod on {\n    ::core::include!(\"body.rs\");\n}\n",
        "#[test]\nfn live() {}\n",
    );
    fs::write(source.join("lib.rs"), root).unwrap();
    let k = OsStr::new("k");
    let mut reader = Reader::new(&scratch.0);
    let mut gate = |attributes: &str| {
        if attributes.contains("protocol_contract") {
            return None;
        }
        Some(!attributes.contains("left_out"))
    };
    let mut declares =
        |id: &str| reader.declares_test_in(id, k, Start::Library, "probe", &mut gate);
    assert!(declares("live").unwrap());
    assert!(declares("on::t").unwrap());
    assert!(!declares("off::hidden").unwrap());
    assert_eq!(declares("broken::hidden").unwrap_err().path(), returned);
    let refused = declares("contract::hidden").unwrap_err();
    assert_eq!(refused.path(), source.join("lib.rs"));
}

/// A root holds a sibling's declarations in the place of its include, and each stands in the
/// sibling's file. A module of the sibling whose gate the reader's build cannot weigh is
/// refused with the sibling's path, at the sibling's own scope and inside an inline module of
/// it, and a gated module behind the include in the root's own text with the root's path. A
/// module of the sibling whose gate the build weighs is followed.
#[test]
fn a_gate_the_reader_cannot_weigh_names_the_sibling_file_that_holds_its_declaration() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let scratch = Scratch::new("sibling-gates");
    let source = scratch.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    let wide = "#[cfg(feature = \"wide\")]\n";
    let root = format!("::core::include!(\"mod.rs\");\n{wide}mod own;\n");
    fs::write(source.join("lib.rs"), root).unwrap();
    let tree =
        format!("{wide}mod gated;\n#[cfg(test)]\nmod known;\nmod outer {{\n{wide}mod inner;\n}}\n");
    fs::write(source.join("mod.rs"), tree).unwrap();
    fs::write(source.join("known.rs"), "#[test]\nfn t() {}\n").unwrap();
    let k = OsStr::new("k");
    let mut reader = Reader::new(&scratch.0);
    let mut gate = |attributes: &str| (!attributes.contains("feature")).then_some(true);
    let mut declares =
        |id: &str| reader.declares_test_in(id, k, Start::Library, "probe", &mut gate);
    for (id, file) in [
        ("gated::t", "mod.rs"),
        ("outer::inner::t", "mod.rs"),
        ("own::t", "lib.rs"),
    ] {
        let refused = declares(id).unwrap_err();
        assert_eq!(refused.path(), source.join(file), "{id}");
        let words = refused.error().to_string();
        assert!(words.contains("feature = \"wide\""), "{id}: {words}");
    }
    assert!(declares("known::t").unwrap());
}

/// On a case-folding directory the kernel can spell a package otherwise than its caller does.
/// The rename models the difference between the held package's path and the caller's spelling.
/// The caller's spelling is vacant after the rename when `taken` is false and names a
/// replacement directory when `taken` is true.
#[cfg(target_os = "linux")]
#[test]
fn an_include_inside_a_package_the_kernel_spells_otherwise_than_the_caller_is_spliced() {
    for taken in [false, true] {
        let scratch = Scratch::new("sibling-respelled");
        let package = scratch.0.join("package");
        let source = package.join("src");
        fs::create_dir_all(&source).unwrap();
        let inside = source.join("inside");
        fs::write(&inside, "body").unwrap();
        let respelled = || {
            fs::rename(&package, scratch.0.join("moved")).unwrap();
            if taken {
                fs::create_dir(&package).unwrap();
            }
        };
        assert_eq!(
            sibling_with(&inside, &package, &mut 0, respelled)
                .ok()
                .as_deref(),
            Some("body"),
            "a directory at the caller's spelling: {taken}"
        );
    }
}

/// The held package is the directory the caller's path named at the hold, so an include is judged
/// against it where another directory holds that path at the check.
#[cfg(target_os = "linux")]
#[test]
fn an_include_under_a_directory_that_takes_the_package_s_path_behind_its_hold_is_not_read() {
    let scratch = Scratch::new("sibling-replaced");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let other = scratch.0.join("other");
    fs::create_dir_all(other.join("src")).unwrap();
    fs::write(other.join("src/outside"), "body").unwrap();
    let part = source.join("part");
    symlink(other.join("src/outside"), &part).unwrap();
    assert_eq!(sibling_with(&part, &package, &mut 0, || {}).ok(), None);
    let replaced = || {
        fs::rename(&package, scratch.0.join("kept")).unwrap();
        fs::rename(&other, &package).unwrap();
    };
    assert_eq!(sibling_with(&part, &package, &mut 0, replaced).ok(), None);
    assert_eq!(
        sibling_with(&package.join("src/outside"), &package, &mut 0, || {})
            .ok()
            .as_deref(),
        Some("body")
    );
}

/// The kernel writes ` (deleted)` behind the path of a held directory whose name is removed, so
/// that text is the path of a directory `sample (deleted)` beside a removed package `sample`.
#[cfg(target_os = "linux")]
#[test]
fn an_include_under_a_directory_named_as_the_kernel_spells_a_removed_package_is_not_read() {
    let scratch = Scratch::new("package-removed");
    let package = scratch.0.join("sample");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let named = scratch.0.join("sample (deleted)");
    fs::create_dir(&named).unwrap();
    fs::write(named.join("outside"), "body").unwrap();
    let part = source.join("part");
    symlink(named.join("outside"), &part).unwrap();
    let removed = || {
        fs::remove_file(&part).unwrap();
        fs::remove_dir(&source).unwrap();
        fs::remove_dir(&package).unwrap();
    };
    assert_eq!(sibling_with(&part, &package, &mut 0, removed).ok(), None);
    assert_eq!(
        sibling_with(&named.join("outside"), &named, &mut 0, || {})
            .ok()
            .as_deref(),
        Some("body")
    );
}

/// `soft_descriptor_limit` sets the soft limit on open descriptors and returns the limit it
/// replaced.
#[cfg(target_os = "linux")]
fn soft_descriptor_limit(soft: libc::rlim_t) -> libc::rlim_t {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is one initialized `rlimit` that outlives both calls.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit), 0);
        let replaced = limit.rlim_cur;
        limit.rlim_cur = soft;
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit), 0);
        replaced
    }
}

/// `sibling_with` can read the include with four descriptor slots free. Running the test in a
/// child process preserves the parent's descriptor limit.
#[cfg(target_os = "linux")]
#[test]
fn a_sibling_include_is_read_where_four_descriptor_slots_are_free() {
    use crate::restart::{case_id, rerun, started_alone};

    const NAME: &str = "a_sibling_include_is_read_where_four_descriptor_slots_are_free";
    const ROLE: &str = "KESTRIKE_SIBLING_FOUR_SLOTS";
    if started_alone(ROLE, &case_id(module_path!(), NAME)).is_none() {
        let command = std::process::Command::new(std::env::current_exe().unwrap());
        return rerun(command, module_path!(), NAME, ROLE);
    }
    let scratch = Scratch::new("sibling-slots");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let inside = source.join("inside");
    fs::write(&inside, "body").unwrap();
    // SAFETY: `fcntl` with `F_GETFD` takes a descriptor's number and touches no memory of the
    // caller.
    let free =
        |slot: &libc::c_int| unsafe { libc::fcntl(*slot, libc::F_GETFD, 0 as libc::c_ulong) } < 0;
    let fourth = (0..libc::c_int::MAX).filter(free).nth(3).unwrap();
    let replaced = soft_descriptor_limit(libc::rlim_t::try_from(fourth + 1).unwrap());
    let opened: Vec<_> = (0..5).map(|_| File::open(&inside)).collect();
    let fits: Vec<bool> = opened.iter().map(Result::is_ok).collect();
    let fifth = opened[4]
        .as_ref()
        .err()
        .and_then(std::io::Error::raw_os_error);
    drop(opened);
    let read = sibling_with(&inside, &package, &mut 0, || {}).ok();
    soft_descriptor_limit(replaced);
    assert_eq!(fits, [true, true, true, true, false]);
    assert_eq!(fifth, Some(libc::EMFILE));
    assert_eq!(read.as_deref(), Some("body"));
}

/// A walk reads a module file that it holds to its checkout where four descriptor slots
/// are free, the walk's own count for the read of one source: the check is of the descriptor
/// the walk holds and opens the checkout's top alone beside it. Running the test in a child
/// process preserves the parent's descriptor limit.
#[cfg(target_os = "linux")]
#[test]
fn a_module_file_held_to_the_checkout_is_read_where_four_descriptor_slots_are_free() {
    use crate::restart::{case_id, rerun, started_alone};

    use super::Start;
    use super::walk::{Declared, constant_gate, scopes_from};

    const NAME: &str =
        "a_module_file_held_to_the_checkout_is_read_where_four_descriptor_slots_are_free";
    const ROLE: &str = "KESTRIKE_MODULE_FOUR_SLOTS";
    if started_alone(ROLE, &case_id(module_path!(), NAME)).is_none() {
        let command = std::process::Command::new(std::env::current_exe().unwrap());
        return rerun(command, module_path!(), NAME, ROLE);
    }
    let scratch = Scratch::new("module-slots");
    let source = scratch.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    let leaf = "#[test]\nfn t() {}\n";
    fs::write(
        source.join("lib.rs"),
        "mod flat;\n#[path = \"named.rs\"]\nmod pathed;\n",
    )
    .unwrap();
    fs::write(source.join("flat.rs"), leaf).unwrap();
    fs::write(source.join("named.rs"), leaf).unwrap();
    // SAFETY: `fcntl` with `F_GETFD` takes a descriptor's number and touches no memory of the
    // caller.
    let free =
        |slot: &libc::c_int| unsafe { libc::fcntl(*slot, libc::F_GETFD, 0 as libc::c_ulong) } < 0;
    let fourth = (0..libc::c_int::MAX).filter(free).nth(3).unwrap();
    let replaced = soft_descriptor_limit(libc::rlim_t::try_from(fourth + 1).unwrap());
    let opened: Vec<_> = (0..5).map(|_| File::open(source.join("flat.rs"))).collect();
    let fits: Vec<bool> = opened.iter().map(Result::is_ok).collect();
    let fifth = opened[4]
        .as_ref()
        .err()
        .and_then(std::io::Error::raw_os_error);
    drop(opened);
    let read = ["flat::t", "pathed::t"].map(|id| {
        let (declared, gate) = (&mut Declared::default(), &mut constant_gate);
        let k = std::ffi::OsStr::new("k");
        scopes_from(&scratch.0, id, k, Start::Library, declared, gate)
            .map(|found| found.into_iter().map(|(text, _)| text).collect::<Vec<_>>())
            .map_err(|refused| refused.to_string())
    });
    soft_descriptor_limit(replaced);
    assert_eq!(fits, [true, true, true, true, false]);
    assert_eq!(fifth, Some(libc::EMFILE));
    for scopes in read {
        assert_eq!(scopes, Ok(vec![Some(leaf.to_owned())]));
    }
}

/// A strict walk reads the sibling of each include it takes or refuses the root: an include
/// that names a file it cannot read, at a scope the build compiles, stands for items the
/// reader does not hold, so no test of that root is certified beside it. Each kind is
/// refused with the sibling's path, the root that includes it and the kind's reason: a
/// file that is absent, an entry that is no regular file, a link that resolves outside the
/// package, a file this process may not open, one above the limit and one outside UTF-8.
/// The root reads once the file stands. A process that passes permission checks reads
/// a file of mode 0, so that kind is asked only where the open is refused. The splice of
/// an inline module's scope refuses as the splice of the root's own does.
#[test]
fn a_strict_splice_refuses_a_root_for_each_sibling_it_cannot_read() {
    use std::ffi::OsStr;
    use std::os::unix::fs::PermissionsExt;

    use super::{Reader, Start};

    let limit: usize = 8 << 20;
    let k = OsStr::new("k");
    let root =
        "::core::include!(\"gone.rs\");\n::core::include!(\"body.rs\");\n#[test]\nfn t() {}\n";
    let kinds = [
        ("absent", "No such file or directory"),
        ("directory", "is no regular file"),
        ("outside", "resolves outside the package"),
        ("denied", "Permission denied"),
        ("large", "holds more than 8388608 bytes"),
        ("encoded", "holds bytes outside UTF-8"),
    ];
    let mut found = Vec::new();
    for (kind, _) in kinds {
        let scratch = Scratch::new("sibling-unread");
        let package = scratch.0.join("crates/k");
        let source = package.join("src");
        fs::create_dir_all(&source).unwrap();
        let (lib, gone) = (source.join("lib.rs"), source.join("gone.rs"));
        fs::write(&lib, root).unwrap();
        fs::write(source.join("body.rs"), "#[test]\nfn kept() {}\n").unwrap();
        match kind {
            "absent" => {}
            "directory" => fs::create_dir(&gone).unwrap(),
            "outside" => {
                fs::write(scratch.0.join("outside.rs"), "fn helper() {}\n").unwrap();
                symlink(scratch.0.join("outside.rs"), &gone).unwrap();
            }
            "denied" => {
                fs::write(&gone, "fn helper() {}\n").unwrap();
                fs::set_permissions(&gone, fs::Permissions::from_mode(0o000)).unwrap();
                if !denied(&gone) {
                    eprintln!("this process reads a file of mode 0, so the kind is not asked");
                    continue;
                }
            }
            "large" => fs::write(&gone, vec![b'/'; limit + 1]).unwrap(),
            _ => fs::write(&gone, [b'a', 0xff]).unwrap(),
        }
        let mut reader = Reader::new(&scratch.0);
        let read = reader.declares_test_from("t", k, Start::Library);
        let told = match read {
            Ok(declared) => format!("read, and t is a test: {declared}"),
            Err(refused) => {
                assert_eq!(refused.path(), gone, "{kind}");
                assert_eq!(refused.error().kind(), std::io::ErrorKind::InvalidData);
                let words = refused.error().to_string();
                assert!(
                    words.contains(&lib.display().to_string()),
                    "{kind}: {words}"
                );
                words
            }
        };
        found.push((kind, told));
        if kind == "denied" {
            fs::set_permissions(&gone, fs::Permissions::from_mode(0o600)).unwrap();
        }
        if kind != "absent" {
            cleared(&gone);
        }
        fs::write(&gone, "fn helper() {}\n").unwrap();
        let mut reader = Reader::new(&scratch.0);
        for id in ["t", "kept"] {
            let read = reader.declares_test_from(id, k, Start::Library);
            assert!(read.unwrap(), "{kind}: {id}");
        }
    }
    for (kind, told) in &found {
        let (_, reason) = kinds.iter().find(|(name, _)| name == kind).unwrap();
        assert!(told.contains(reason), "{kind}: {told}");
    }
    let scratch = Scratch::new("sibling-unread-module");
    let source = scratch.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    let within = "mod m {\n    ::core::include!(\"gone.rs\");\n    #[test]\n    fn t() {}\n}\n";
    fs::write(source.join("lib.rs"), within).unwrap();
    let mut reader = Reader::new(&scratch.0);
    let refused = reader
        .declares_test_from("m::t", k, Start::Library)
        .unwrap_err();
    assert_eq!(refused.path(), source.join("gone.rs"));
    let words = refused.error().to_string();
    assert!(words.contains("No such file or directory"), "{words}");
}

/// Every byte a splice reads from a sibling file is charged to its root, ahead of the
/// answer on the file's text: a sibling refused for its encoding costs its bytes as
/// one that is spliced does. Of two siblings outside UTF-8, whose bytes together pass the limit
/// of a root with its includes in all, the first is refused by its own path and the second with
/// the root's.
#[test]
fn a_splice_charges_the_bytes_of_a_sibling_it_refuses_for_its_encoding() {
    let scratch = Scratch::new("sibling-read-charge");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let limit: usize = 8 << 20;
    let outside = vec![0xff_u8; limit / 2 + 1];
    fs::write(source.join("first.rs"), &outside).unwrap();
    let mut read = 0;
    let refused = sibling_text(File::open(source.join("first.rs")).unwrap(), &mut read);
    let words = refused.unwrap_err().to_string();
    assert_eq!(words, "the file holds bytes outside UTF-8");
    assert_eq!(read, outside.len() as u64);
    fs::write(source.join("second.rs"), &outside).unwrap();
    let lib = source.join("lib.rs");
    fs::write(&lib, "mod a {}\n").unwrap();
    let (_, root) = placed_root(&package, false).unwrap().unwrap();
    let mut siblings = root.siblings.unwrap();
    let mut refused = |name: &str| {
        let body = format!("\n::core::include!(\"{name}\");\n");
        let refused = siblings.module_spliced(&body, &mut |_| {}).unwrap_err();
        (refused.path().to_owned(), refused.error().kind())
    };
    let first = (source.join("first.rs"), std::io::ErrorKind::InvalidData);
    assert_eq!(refused("first.rs"), first);
    let over = (lib, std::io::ErrorKind::FileTooLarge);
    assert_eq!(refused("second.rs"), over);
}

/// A line comment that ends a sibling with no line feed runs on, in the spliced text,
/// through the rest of the include's line: an attribute there, which gates the item on the
/// next line in the build, is a comment's text to the reader. A strict splice refuses such
/// a sibling with its path, so the module below is credited in no build that leaves it out;
/// the same sibling with its line feed, or with a block comment at its end, is spliced, and
/// the gate is weighed.
#[test]
fn a_strict_splice_refuses_a_sibling_that_ends_in_a_line_comment_with_no_line_feed() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let scratch = Scratch::new("sibling-comment-end");
    let source = scratch.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    let (lib, part) = (source.join("lib.rs"), source.join("part.rs"));
    let root =
        "::core::include!(\"part.rs\"); #[cfg(any())]\nmod gone {\n    #[test]\n    fn t() {}\n}\n";
    fs::write(&lib, root).unwrap();
    let k = OsStr::new("k");
    fs::write(&part, "fn helper() {}\n// end").unwrap();
    let mut reader = Reader::new(&scratch.0);
    let refused = reader
        .declares_test_from("gone::t", k, Start::Library)
        .unwrap_err();
    assert_eq!(refused.path(), part);
    assert_eq!(refused.error().kind(), std::io::ErrorKind::InvalidData);
    let words = refused.error().to_string();
    assert!(words.contains(&lib.display().to_string()), "{words}");
    assert!(words.contains("ends in a line comment"), "{words}");
    for closed in ["fn helper() {}\n// end\n", "fn helper() {}\n/* end */"] {
        fs::write(&part, closed).unwrap();
        let mut reader = Reader::new(&scratch.0);
        let read = reader.declares_test_from("gone::t", k, Start::Library);
        assert!(!read.unwrap(), "{closed:?}");
    }
}

/// The compiler refuses an inner attribute in an included file, wherever the include stands:
/// at a root's head, behind an item and inside an inline module. So a splice refuses, with
/// the sibling's path, a sibling whose first token is one: `#` and `!` behind blanks and
/// comments, in any spacing, or an inner doc comment. The sibling's interpreter line is
/// blank first, as the compiler discards it: a line that opens a block comment hides
/// nothing of the gate below it. A reader that asks the sibling's text as written reads
/// that gate as a comment, and one that asks the head of the root's spliced text finds the
/// gate behind the root's item, where no scope's head is read: both take the sibling's
/// test, which no build holds. A sibling that opens with an interpreter line alone, with
/// an outer doc comment or with plain comments is spliced.
#[test]
fn a_placed_root_refuses_a_sibling_that_opens_with_an_inner_attribute() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let scratch = Scratch::new("sibling-inner-attribute");
    let source = scratch.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    let (lib, part) = (source.join("lib.rs"), source.join("part.rs"));
    let k = OsStr::new("k");
    let test = "#[test]\nfn t() {}\n";
    let roots = [
        ("fn root_item() {}\n::core::include!(\"part.rs\");\n", "t"),
        ("::core::include!(\"part.rs\");\nfn root_item() {}\n", "t"),
        (
            "mod held {\n    ::core::include!(\"part.rs\");\n}\n",
            "held::t",
        ),
    ];
    for head in [
        "#!/usr/bin/env tool /*\n#![cfg(any())] // */\n",
        "#![cfg(any())]\n",
        "#![allow(unused)]\n",
        "// a note\n/* b */ # ! [allow(unused)]\n",
        "//! An inner doc comment.\n",
        "// a note\n/*! An inner doc comment. */\n",
    ] {
        fs::write(&part, format!("{head}{test}")).unwrap();
        for (root, id) in roots {
            fs::write(&lib, root).unwrap();
            let mut reader = Reader::new(&scratch.0);
            let read = reader.declares_test_from(id, k, Start::Library);
            let Err(refused) = read else {
                panic!("{head:?} below {root:?} is read: {read:?}");
            };
            assert_eq!(refused.path(), part, "{head:?}");
            assert_eq!(refused.error().kind(), std::io::ErrorKind::InvalidData);
            let words = refused.error().to_string();
            assert!(words.contains(&lib.display().to_string()), "{words}");
            assert!(words.contains("opens with an inner attribute"), "{words}");
        }
    }
    for head in [
        "",
        "#!/usr/bin/env tool\n",
        "#!/usr/bin/env tool #![cfg(any())]\n",
        "// a note\n/// An outer doc comment.\n",
        "//// A plain comment of four slashes.\n/***/ /**/\n",
    ] {
        fs::write(&part, format!("{head}{test}")).unwrap();
        for (root, id) in roots {
            fs::write(&lib, root).unwrap();
            let mut reader = Reader::new(&scratch.0);
            let read = reader.declares_test_from(id, k, Start::Library);
            assert!(read.unwrap(), "{head:?} below {root:?}");
        }
    }
}
