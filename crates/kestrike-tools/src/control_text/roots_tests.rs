//! Descriptor checks distinguish sibling includes from ordinary source reads.

use std::fs::{self, File};
use std::io::{Seek, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::paths::tests::Scratch;

use super::roots::{
    crate_roots, open_sibling, open_source, open_source_with, read_source, sibling_text,
    source_text,
};

fn flags(file: &File) -> i32 {
    // SAFETY: `file` holds the descriptor open and F_GETFL reads no third argument.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "{}", std::io::Error::last_os_error());
    flags
}

#[test]
fn source_opens_follow_a_final_link_and_sibling_opens_refuse_it() {
    let scratch = Scratch::new("source-open");
    let regular = scratch.0.join("regular");
    File::create_new(&regular).unwrap();
    let link = scratch.0.join("link");
    symlink(&regular, &link).unwrap();
    assert_ne!(
        flags(&open_source(&link).unwrap().unwrap()) & libc::O_NONBLOCK,
        0
    );
    assert_ne!(
        flags(&open_sibling(&regular).unwrap()) & libc::O_NONBLOCK,
        0
    );
    assert_eq!(
        open_sibling(&link).unwrap_err().raw_os_error(),
        Some(libc::ELOOP)
    );
}

fn fifo(path: &Path) {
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
fn sibling_descriptors_check_the_type_and_consume_at_most_one_excess_byte() {
    let scratch = Scratch::new("sibling-read");
    let path = scratch.0.join("regular");
    let file = File::create_new(&path).unwrap();
    assert_eq!(
        sibling_text(open_sibling(&path).unwrap()).as_deref(),
        Some("")
    );
    let (reader, writer) = UnixStream::pair().unwrap();
    drop(writer);
    assert_eq!(sibling_text(File::from(OwnedFd::from(reader))), None);
    let limit = 8 << 20;
    file.set_len(limit + 2).unwrap();
    let mut reader = open_sibling(&path).unwrap();
    assert_eq!(sibling_text(reader.try_clone().unwrap()), None);
    assert_eq!(reader.stream_position().unwrap(), limit + 1);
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
