//! Descriptor checks distinguish sibling includes from ordinary source reads.

use std::fs::{self, File};
use std::io::{Seek, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::ownership::PathError;
use crate::paths::tests::Scratch;

#[cfg(target_os = "linux")]
use super::roots::sibling_with;
use super::roots::{
    crate_roots, open_source, open_source_with, placed_root, read_source, sibling_text, source_text,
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
    let call = "include!(\"part\");";
    File::create_new(source.join("lib.rs"))
        .unwrap()
        .write_all(call.as_bytes())
        .unwrap();
    assert_eq!(crate_roots(&alias).unwrap(), [("lib.rs", call.to_owned())]);
    File::create_new(source.join("part"))
        .unwrap()
        .write_all(b"body")
        .unwrap();
    assert_eq!(crate_roots(&alias).unwrap(), [("lib.rs", "body".into())]);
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
    let error = crate_roots(&package).unwrap_err();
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
    let call = "include!(\"part\");";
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
    assert_eq!(
        crate_roots(&package).unwrap(),
        [("lib.rs", call.to_owned())]
    );
    assert_eq!((opens(&mut at_root), opens(&mut at_part)), (1, 0));
    fs::remove_file(&part).unwrap();
    fs::write(&part, "body").unwrap();
    let mut at_part = watched(&part);
    assert_eq!(crate_roots(&package).unwrap(), [("lib.rs", "body".into())]);
    assert_eq!(opens(&mut at_part), 1);
}

#[test]
fn a_sibling_include_that_resolves_outside_its_package_is_left_as_written() {
    let scratch = Scratch::new("sibling-outside");
    let source = scratch.0.join("package/src");
    fs::create_dir_all(&source).unwrap();
    let call = "include!(\"part\");";
    fs::write(source.join("lib.rs"), call).unwrap();
    let outside = scratch.0.join("outside");
    fs::write(&outside, "body").unwrap();
    symlink(&outside, source.join("part")).unwrap();
    let roots = || crate_roots(&scratch.0.join("package")).unwrap();
    assert_eq!(roots(), [("lib.rs", call.to_owned())]);
    fs::remove_file(source.join("part")).unwrap();
    fs::rename(&outside, source.join("inside")).unwrap();
    symlink("inside", source.join("part")).unwrap();
    assert_eq!(roots(), [("lib.rs", "body".into())]);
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
    fs::write(source.join("lib.rs"), "include!(\"part\");").unwrap();
    fs::write(source.join("part"), "body").unwrap();
    let read = std::thread::spawn(move || {
        // SAFETY: `unshare` takes one flag word, and `CLONE_FILES` gives the calling thread a copy
        // of the descriptor table.
        let unshared = unsafe { libc::unshare(libc::CLONE_FILES) };
        assert_eq!(unshared, 0, "{}", std::io::Error::last_os_error());
        crate_roots(&package)
    })
    .join()
    .unwrap();
    assert_eq!(read.unwrap(), [("lib.rs", "body".into())]);
}

#[cfg(target_os = "linux")]
#[test]
fn an_include_whose_held_name_is_removed_is_left_as_written_under_a_package_named_for_its_link() {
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
    let calls = "include!(\"part\");\n".repeat(8);
    fs::write(source.join("lib.rs"), &calls).unwrap();
    let roots = crate_roots(&package).unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].1.len(), limit);
    fs::write(source.join("lib.rs"), format!("{calls}b")).unwrap();
    let error = crate_roots(&package).unwrap_err();
    assert_eq!(error.path(), source.join("lib.rs"));
    assert_eq!(error.error().kind(), std::io::ErrorKind::FileTooLarge);
}

#[test]
fn a_root_within_the_limit_once_spliced_reads_whatever_the_order_of_its_includes() {
    let limit: usize = 8 << 20;
    let (grow, shrink) = ("include!(\"grow\");", "include!(\"a_part_with_no_text\");");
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
        let spliced = limit + 8 - shrink.len();
        let roots = crate_roots(&package).unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].1.len(), spliced, "{calls:?}");
        let (_, placed) = placed_root(&package, false).unwrap().unwrap();
        assert_eq!(placed.text.len(), spliced, "{calls:?}");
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
    fs::write(source.join("lib.rs"), "include!(\"body.rs\");\n").unwrap();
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
    let spliced = "#[test]\nfn t() {}\n// note\r\nfn hidden() {}\n\n";
    assert_eq!(
        crate_roots(&package).unwrap(),
        [("lib.rs", spliced.to_owned())]
    );
}

/// Tokens inside the parentheses or brackets of a macro call are the call's input. `placed_root`
/// and `crate_roots` preserve the attributed `include!("returned.rs")` as macro input and
/// splice the top-level include. Inside an inline module, `crate_roots` splices an
/// unattributed include and rejects an include with an outer attribute; `placed_root` leaves
/// both as written, and the walk that selects the module splices the first and rejects the
/// second with the root's path.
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
        let inert =
            format!("discard!{open}\n#[cfg(any())]\ninclude!(\"returned.rs\");\n{close};\n");
        fs::write(&lib, format!("{inert}include!(\"body.rs\");\n")).unwrap();
        let read = ("lib.rs", format!("{inert}#[test]\nfn t() {{}}\n\n"));
        assert_eq!(placed_text(&package).expect(open), Some(read.clone()));
        assert_eq!(crate_roots(&package).expect(open), [read], "{open}");
    }
    let held = "mod held {\n    #[cfg(any())]\n    include!(\"body.rs\");\n}\n";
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
    assert_eq!(crate_roots(&package).unwrap_err().path(), lib);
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
    let read = ("lib.rs", "mod held {\n#[test]\nfn t() {}\n\n}\n".to_owned());
    assert_eq!(crate_roots(&package).unwrap(), [read]);
}

/// The rules of a `macro_rules!` definition are expanded where the macro is called and never at
/// the definition. An attributed include inside the definition's braces stays as written for
/// `placed_root` and `crate_roots`, at the root's outer depth and inside an inline module, and
/// both splice the include below the definition. `placed_root` opens no file for an
/// unattributed include inside the braces, where `crate_roots` splices it.
#[test]
fn a_root_preserves_an_attributed_include_inside_a_macro_definition() {
    let scratch = Scratch::new("sibling-defined");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("body.rs"), "#[test]\nfn t() {}\n").unwrap();
    fs::write(source.join("returned.rs"), "// note\rfn hidden() {}\n").unwrap();
    let lib = source.join("lib.rs");
    let rules = "() => {\n    #[cfg(any())]\n    include!(\"returned.rs\");\n};\n";
    for defined in [
        format!("macro_rules! unused {{\n{rules}}}\n"),
        format!("macro_rules ! r#try\n{{\n{rules}}}\n"),
        format!("mod held {{\nmacro_rules! unused {{\n{rules}}}\n}}\n"),
    ] {
        fs::write(&lib, format!("{defined}include!(\"body.rs\");\n")).unwrap();
        let read = ("lib.rs", format!("{defined}#[test]\nfn t() {{}}\n\n"));
        assert_eq!(placed_text(&package).expect(&defined), Some(read.clone()));
        assert_eq!(crate_roots(&package).expect(&defined), [read], "{defined}");
    }
    let plain = "macro_rules! unused {\n() => {\n    include!(\"returned.rs\");\n};\n}\n";
    fs::write(&lib, plain).unwrap();
    let read = ("lib.rs", plain.to_owned());
    assert_eq!(placed_text(&package).unwrap(), Some(read));
    let spliced = "macro_rules! unused {\n() => {\n// note\rfn hidden() {}\n\n};\n}\n";
    assert_eq!(
        crate_roots(&package).unwrap(),
        [("lib.rs", spliced.to_owned())]
    );
}

/// Rust decodes the escapes of a cooked string literal, so `include!("a\x2ers")` includes
/// `a.rs`. `placed_root` opens no file for a literal that holds a backslash and leaves the
/// include as written, beside a file whose name is the literal's written spelling;
/// `crate_roots` reads that file.
#[test]
fn a_placed_root_leaves_an_include_whose_literal_holds_a_backslash_as_written() {
    let scratch = Scratch::new("sibling-escaped");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let root = "include!(\"a\\x2ers\");\ninclude!(\"plain.rs\");\n";
    fs::write(source.join("lib.rs"), root).unwrap();
    fs::write(source.join("a.rs"), "#[test]\nfn real() {}\n").unwrap();
    fs::write(source.join("a\\x2ers"), "#[test]\nfn decoy() {}\n").unwrap();
    fs::write(source.join("plain.rs"), "#[test]\nfn t() {}\n").unwrap();
    let kept = "include!(\"a\\x2ers\");\n#[test]\nfn t() {}\n\n";
    let read = ("lib.rs", kept.to_owned());
    assert_eq!(placed_text(&package).unwrap(), Some(read));
    let opened = "#[test]\nfn decoy() {}\n\n#[test]\nfn t() {}\n\n";
    assert_eq!(
        crate_roots(&package).unwrap(),
        [("lib.rs", opened.to_owned())]
    );
}

/// A strict read imports a sibling where the build puts its items in a module the reader
/// follows: at the root's own scope, or directly inside inline modules. The braces of a macro's
/// input and a function's body, at the root or inside an inline module, are token trees it
/// leaves opaque: `placed_root` opens no file for an include there, so the sibling with a lone
/// carriage return is no fault, and splices the include at the root's own scope. The include
/// inside two inline modules stays as written in the root's text, and the walk that selects
/// the inner module splices it. `crate_roots` splices an include inside any brace.
#[test]
fn a_placed_root_imports_a_sibling_at_the_scope_of_a_module_alone() {
    let scratch = Scratch::new("sibling-scope");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("body.rs"), "#[test]\nfn t() {}\n").unwrap();
    fs::write(source.join("returned.rs"), "// note\rfn hidden() {}\n").unwrap();
    let opaque = concat!(
        "keep! {\ninclude!(\"returned.rs\");\n}\n",
        "fn outer() {\ninclude!(\"returned.rs\");\n}\n",
        "mod held {\nfn inner() {\ninclude!(\"returned.rs\");\n}\n}\n",
    );
    let modules =
        |inner: &str, body: &str| format!("mod first {{\nmod second {{\n{inner}}}\n}}\n{body}");
    let call = "include!(\"body.rs\");\n";
    let root = format!("{opaque}{}", modules(call, call));
    fs::write(source.join("lib.rs"), root).unwrap();
    let read = format!("{opaque}{}", modules(call, "#[test]\nfn t() {}\n\n"));
    assert_eq!(placed_text(&package).unwrap(), Some(("lib.rs", read)));
    let first = format!("\nmod second {{\n{call}}}\n");
    assert_eq!(selected(&package, &first).unwrap(), first);
    let second = selected(&package, &format!("\n{call}")).unwrap();
    assert_eq!(second, "\n#[test]\nfn t() {}\n\n");
    let inner = "\nfn inner() {\ninclude!(\"returned.rs\");\n}\n";
    assert_eq!(selected(&package, inner).unwrap(), inner);
    let roots = crate_roots(&package).unwrap();
    let [(_, text)] = &roots[..] else {
        panic!("one root, not {roots:?}");
    };
    assert_eq!(text.matches("fn hidden()").count(), 3, "{text}");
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
    let listed = "include!(\"listing.rs\");\n";
    let root =
        format!("mod held {{\n{listed}}}\nmod plain {{\ninclude!(\"body.rs\");\n}}\n{listed}");
    fs::write(source.join("lib.rs"), root).unwrap();
    fs::write(source.join("listing.rs"), "mod child;\n").unwrap();
    fs::write(source.join("body.rs"), "#[test]\nfn t() {}\n").unwrap();
    let under = "#[test]\nfn t() {\n    under()\n}\n";
    fs::write(source.join("held/child.rs"), under).unwrap();
    let beside = "#[test]\nfn t() {\n    beside()\n}\n";
    fs::write(source.join("child.rs"), beside).unwrap();
    let read = format!(
        "mod held {{\n{listed}}}\nmod plain {{\ninclude!(\"body.rs\");\n}}\nmod child;\n\n"
    );
    assert_eq!(placed_text(&package).unwrap(), Some(("lib.rs", read)));
    assert_eq!(
        selected(&package, &format!("\n{listed}")).unwrap(),
        format!("\n{listed}")
    );
    assert_eq!(
        selected(&package, "\ninclude!(\"body.rs\");\n").unwrap(),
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
/// sibling whose groups close is spliced, and the two siblings the kernel's roots include
/// are read: the module tree of its roots and the worker's contract case.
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
    let held = "mod held {\ninclude!(\"part.rs\");\n}\n";
    for (root, body, moved) in [
        (
            held,
            "}\n#[test]\nfn moved() {}\nconst _: () = {\n",
            "held::moved",
        ),
        (
            "include!(\"part.rs\");\n#[test]\nfn next() {}\n}\n",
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
    use super::walk::Walk;

    let scratch = Scratch::new("sibling-once");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let root = source.join("lib.rs");
    let (listing, body) = (source.join("listing.rs"), source.join("body.rs"));
    fs::write(&listing, "mod child;\n").unwrap();
    fs::write(&body, "#[test]\nfn t() {}\n").unwrap();
    let (held, plain) = (
        "\ninclude!(\"listing.rs\");\n",
        "\ninclude!(\"body.rs\");\n",
    );
    let modules = format!("mod held {{{held}}}\nmod plain {{{plain}}}\n");
    let text = format!("{modules}include!(\"listing.rs\");\n");
    let mut opens = Vec::new();
    let mut opened = |path: &Path| opens.push(path.to_owned());
    let read = spliced_with(&text, &source, &package, &root, Walk::Placed, &mut opened).unwrap();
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
    use super::walk::Walk;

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
        "\ninclude!(\"first.rs\");\n",
        "\ninclude!(\"second.rs\");\n",
    );
    let text = format!("mod a {{{first}}}\nmod b {{{second}}}\n");
    let read = spliced_with(&text, &source, &package, &root, Walk::Placed, &mut |_| {}).unwrap();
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
        "#[cfg(target_arch = \"left_out\")]\nmod off {\n    include!(\"returned.rs\");\n}\n",
        "#[cfg(protocol_contract)]\nmod contract {\n    include!(\"returned.rs\");\n}\n",
        "mod broken {\n    include!(\"returned.rs\");\n}\n",
        "#[cfg(test)]\nmod on {\n    include!(\"body.rs\");\n}\n",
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
    let root = format!("include!(\"mod.rs\");\n{wide}mod own;\n");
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
fn an_include_under_a_directory_that_takes_the_package_s_path_behind_its_hold_is_left_as_written() {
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
fn an_include_under_a_directory_named_as_the_kernel_spells_a_removed_package_is_left_as_written() {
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

/// A strict walk reads the sibling of each include it takes or refuses the root: an include
/// that names a file it cannot read, at a scope the build compiles, stands for items the
/// reader does not hold, so no test of that root is certified beside it. Each kind is
/// refused with the sibling's path, the root that includes it and the kind's reason: a
/// file that is absent, an entry that is no regular file, a link that resolves outside the
/// package, a file this process may not open, one above the limit and one outside UTF-8.
/// The readable sibling beside it is spliced, and the walk over a package's roots
/// leaves the unreadable include as written. A process that passes permission checks reads
/// a file of mode 0, so that kind is asked only where the open is refused. The splice of
/// an inline module's scope refuses as the splice of the root's own does.
#[test]
fn a_strict_splice_refuses_a_root_for_each_sibling_it_cannot_read() {
    use std::ffi::OsStr;
    use std::os::unix::fs::PermissionsExt;

    use super::{Reader, Start};

    let limit: usize = 8 << 20;
    let k = OsStr::new("k");
    let root = "include!(\"gone.rs\");\ninclude!(\"body.rs\");\n#[test]\nfn t() {}\n";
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
        let lenient = crate_roots(&package).unwrap();
        let written = "include!(\"gone.rs\");\n#[test]\nfn kept() {}\n\n#[test]\nfn t() {}\n";
        assert_eq!(lenient, [("lib.rs", written.to_owned())], "{kind}");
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
    let within = "mod m {\n    include!(\"gone.rs\");\n    #[test]\n    fn t() {}\n}\n";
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
/// answer on the file's text: a sibling left as written for its encoding costs its bytes as
/// one that is spliced does. Two siblings outside UTF-8 whose bytes pass the limit of a root
/// with its includes in all refuse the walk over a package's roots with the root's path,
/// where one such sibling is left as written.
#[test]
fn a_splice_charges_the_bytes_of_a_sibling_it_leaves_as_written_for_its_encoding() {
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
    let one = "include!(\"first.rs\");\n";
    fs::write(source.join("lib.rs"), one).unwrap();
    assert_eq!(crate_roots(&package).unwrap(), [("lib.rs", one.to_owned())]);
    fs::write(source.join("second.rs"), &outside).unwrap();
    let two = format!("{one}include!(\"second.rs\");\n");
    fs::write(source.join("lib.rs"), &two).unwrap();
    let refused = crate_roots(&package).unwrap_err();
    assert_eq!(refused.path(), source.join("lib.rs"));
    assert_eq!(refused.error().kind(), std::io::ErrorKind::FileTooLarge);
}

/// A line comment that ends a sibling with no line feed runs on, in the spliced text,
/// through the rest of the include's line: an attribute there, which gates the item on the
/// next line in the build, is a comment's text to the reader. A strict splice refuses such
/// a sibling with its path, so the module below is credited in no build that leaves it out;
/// the same sibling with its line feed, or with a block comment at its end, is spliced, and
/// the gate is weighed. The walk over a package's roots splices the sibling as it stands.
#[test]
fn a_strict_splice_refuses_a_sibling_that_ends_in_a_line_comment_with_no_line_feed() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let scratch = Scratch::new("sibling-comment-end");
    let source = scratch.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    let (lib, part) = (source.join("lib.rs"), source.join("part.rs"));
    let root = "include!(\"part.rs\"); #[cfg(any())]\nmod gone {\n    #[test]\n    fn t() {}\n}\n";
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
    let lenient = crate_roots(&scratch.0.join("crates/k")).unwrap();
    let run_on =
        "fn helper() {}\n// end #[cfg(any())]\nmod gone {\n    #[test]\n    fn t() {}\n}\n";
    assert_eq!(lenient, [("lib.rs", run_on.to_owned())]);
    for closed in ["fn helper() {}\n// end\n", "fn helper() {}\n/* end */"] {
        fs::write(&part, closed).unwrap();
        let mut reader = Reader::new(&scratch.0);
        let read = reader.declares_test_from("gone::t", k, Start::Library);
        assert!(!read.unwrap(), "{closed:?}");
    }
}

/// A strict splice takes a sibling include that the build reads as a call of the built-in
/// macro. The line `include!("part.rs");` can be another macro's call where the root's own
/// text spells a definition or an import of a macro named `include`, at any place of that
/// text, and it is one where a path
/// qualifier ends on the line above, so that the call's path runs on into it. A strict
/// splice leaves such a call as written and opens no file for it: the test that the sibling
/// alone declares is no test of the root. The call is spliced behind the end of an item,
/// behind the scope's inner attributes, beside a macro of another name and beside an import
/// that renames `include` away. The walk over a package's roots splices each of them. A
/// call behind an outer attribute is refused with the root, also in a root that spells such
/// a macro: no test of that root is read beside it.
#[test]
fn a_strict_splice_leaves_a_call_that_may_be_another_macro_s_as_written() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let scratch = Scratch::new("sibling-other-macro");
    let package = scratch.0.join("crates/k");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let part = "fn first() {}\n#[test]\nfn t() {}\n";
    fs::write(source.join("part.rs"), part).unwrap();
    let call = "include!(\"part.rs\");\n";
    let k = OsStr::new("k");
    let read = |root: &str| {
        fs::write(source.join("lib.rs"), root).unwrap();
        let (_, placed) = placed_root(&package, false).unwrap().unwrap();
        let opened = placed.siblings.as_ref().map(|siblings| siblings.opened());
        let mut reader = Reader::new(&scratch.0);
        let declared = reader.declares_test_from("t", k, Start::Library).unwrap();
        let lenient = crate_roots(&package).unwrap();
        assert_eq!(
            lenient,
            [("lib.rs", root.replace(call, &format!("{part}\n")))]
        );
        (placed.text, opened, declared)
    };
    for ahead in [
        "",
        "use helpers::first_of;\n",
        "fn above() {}\n",
        "mod held {}\n",
        "#![allow(dead_code)]\n",
        "macro_rules! included {\n    () => {};\n}\n",
        "use helpers::include as listed;\n",
        "use include::helpers;\n",
    ] {
        let spliced = format!("{ahead}{part}\n");
        let root = format!("{ahead}{call}");
        assert_eq!(read(&root), (spliced, Some(1), true), "{ahead}");
    }
    let local = "macro_rules! include {\n    ($($input:tt)*) => {};\n}\n";
    for root in [
        format!("{local}{call}"),
        format!("{call}{local}"),
        format!("use helpers::include;\n{call}"),
        format!("mod held {{\n    use helpers::{{first_of, include}};\n}}\n{call}"),
        format!("helpers::\n{call}"),
        format!("::helpers:: // a path\n\n{call}"),
    ] {
        assert_eq!(read(&root), (root.clone(), Some(0), false), "{root}");
    }
    let root = format!("{local}mod held {{\n{call}}}\n");
    fs::write(source.join("lib.rs"), &root).unwrap();
    let body = format!("\n{call}");
    assert_eq!(selected(&package, &body).unwrap(), body);
    fs::write(source.join("lib.rs"), format!("mod held {{\n{call}}}\n")).unwrap();
    assert_eq!(selected(&package, &body).unwrap(), format!("\n{part}\n"));
    let qualified = format!("\nhelpers::\n{call}");
    assert_eq!(selected(&package, &qualified).unwrap(), qualified);
    let own = "#[test]\nfn own() {}\n";
    for root in [
        format!("{local}#[cfg(any())]\n{call}{own}"),
        format!("#[cfg(any())]\n{call}{own}{local}"),
        format!("#[cfg(any())]\n{call}{own}"),
    ] {
        let lib = source.join("lib.rs");
        fs::write(&lib, &root).unwrap();
        let refused = placed_root(&package, false).unwrap_err();
        assert_eq!(refused.path(), lib, "{root}");
        let words = refused.error().to_string();
        assert!(
            words.contains("an outer attribute on the include"),
            "{words}"
        );
        let mut reader = Reader::new(&scratch.0);
        let refused = reader.declares_test_from("own", k, Start::Library);
        assert_eq!(refused.unwrap_err().path(), lib, "{root}");
    }
}
