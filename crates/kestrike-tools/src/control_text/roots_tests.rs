//! Descriptor checks distinguish sibling includes from ordinary source reads.

use std::fs::{self, File};
use std::io::{Seek, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixStream;

use crate::paths::tests::Scratch;

use super::roots::{crate_roots, open_sibling, open_source, sibling_text};

fn flags(file: &File) -> i32 {
    // SAFETY: `file` holds the descriptor open and F_GETFL reads no third argument.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "{}", std::io::Error::last_os_error());
    flags
}

#[test]
fn ordinary_source_opens_block_while_sibling_opens_refuse_final_links() {
    let scratch = Scratch::new("source-open");
    let regular = scratch.0.join("regular");
    File::create_new(&regular).unwrap();
    let link = scratch.0.join("link");
    symlink(&regular, &link).unwrap();
    assert_eq!(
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
