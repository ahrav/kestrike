//! `open` follows symlinks in the root's path and reports the first symlink below the root as
//! `Unopened::Linked`.

use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{Unopened, open};
use crate::paths::tests::Scratch;

fn text_of(opened: Result<File, Unopened>) -> String {
    let mut text = String::new();
    opened
        .expect("the file opens")
        .read_to_string(&mut text)
        .expect("the file reads");
    text
}

fn linked_at(opened: Result<File, Unopened>) -> PathBuf {
    match opened {
        Err(Unopened::Linked(link)) => link,
        other => panic!("{other:?} names no link"),
    }
}

fn errno_of(opened: Result<File, Unopened>) -> Option<i32> {
    match opened {
        Err(Unopened::System(error)) => error.raw_os_error(),
        other => panic!("{other:?} is no system error"),
    }
}

fn tree(label: &str) -> Scratch {
    let scratch = Scratch::new(label);
    fs::create_dir_all(scratch.0.join("real/sub")).expect("the directories are made");
    fs::write(scratch.0.join("real/sub/file"), "held").expect("the file is written");
    symlink("real", scratch.0.join("via")).expect("the link is made");
    symlink("sub", scratch.0.join("real/hop")).expect("the link is made");
    symlink("file", scratch.0.join("real/sub/alias")).expect("the link is made");
    scratch
}

#[test]
fn a_name_of_directories_and_a_file_opens_the_file() {
    let scratch = tree("walk-plain");
    assert_eq!(
        text_of(open(&scratch.0, Path::new("real/sub/file"))),
        "held"
    );
    assert_eq!(
        text_of(open(&scratch.0, Path::new("./real/./sub/file"))),
        "held"
    );
}

/// The joined-path read distinguishes a symlink refusal from a target lookup failure.
#[test]
fn a_link_at_a_directory_or_at_the_file_is_refused_with_its_path_below_the_root() {
    let scratch = tree("walk-linked");
    for (name, link) in [
        ("via/sub/file", "via"),
        ("real/hop/file", "real/hop"),
        ("real/sub/alias", "real/sub/alias"),
    ] {
        let joined = fs::read_to_string(scratch.0.join(name)).expect("the path resolves");
        assert_eq!(joined, "held", "{name}");
        assert_eq!(
            linked_at(open(&scratch.0, Path::new(name))),
            Path::new(link),
            "{name}"
        );
    }
}

#[test]
fn links_in_the_root_s_own_path_are_followed() {
    let scratch = tree("walk-root");
    assert_eq!(
        text_of(open(&scratch.0.join("via"), Path::new("sub/file"))),
        "held"
    );
}

#[test]
fn a_name_that_leaves_the_root_or_names_no_entry_is_unnamed() {
    let scratch = tree("walk-unnamed");
    for name in ["", ".", "..", "real/../real/sub/file", "/real/sub/file"] {
        assert!(
            matches!(open(&scratch.0, Path::new(name)), Err(Unopened::Unnamed)),
            "{name:?}"
        );
    }
}

#[test]
fn a_missing_entry_and_a_file_in_a_directory_s_place_are_the_system_s_errors() {
    let scratch = tree("walk-system");
    for (root, name, errno) in [
        ("", "real/absent/file", libc::ENOENT),
        ("", "real/sub/absent", libc::ENOENT),
        ("", "real/sub/file/below", libc::ENOTDIR),
        ("absent", "file", libc::ENOENT),
    ] {
        assert_eq!(
            errno_of(open(&scratch.0.join(root), Path::new(name))),
            Some(errno),
            "{root:?} {name:?}"
        );
    }
}
