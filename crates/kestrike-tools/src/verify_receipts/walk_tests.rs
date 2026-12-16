//! `open` follows symlinks in the root's path and reports the first symlink below the root as
//! `Unopened::Linked`.

use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::Unopened;
use crate::paths::tests::Scratch;

fn open(root: &Path, name: &Path, directory: bool) -> Result<File, Unopened> {
    super::open(root, name, directory, &mut |_| {})
}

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
        text_of(open(&scratch.0, Path::new("real/sub/file"), false)),
        "held"
    );
    assert_eq!(
        text_of(open(&scratch.0, Path::new("./real/./sub/file"), false)),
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
            linked_at(open(&scratch.0, Path::new(name), false)),
            Path::new(link),
            "{name}"
        );
    }
}

#[test]
fn links_in_the_root_s_own_path_are_followed() {
    let scratch = tree("walk-root");
    assert_eq!(
        text_of(open(&scratch.0.join("via"), Path::new("sub/file"), false)),
        "held"
    );
}

#[test]
fn a_name_that_leaves_the_root_or_names_no_entry_is_unnamed() {
    let scratch = tree("walk-unnamed");
    for name in ["", ".", "..", "real/../real/sub/file", "/real/sub/file"] {
        assert!(
            matches!(
                open(&scratch.0, Path::new(name), false),
                Err(Unopened::Unnamed)
            ),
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
            errno_of(open(&scratch.0.join(root), Path::new(name), false)),
            Some(errno),
            "{root:?} {name:?}"
        );
    }
}

#[test]
fn the_file_opens_with_o_nonblock() {
    use std::os::fd::AsRawFd;

    let scratch = tree("walk-flags");
    let file = open(&scratch.0, Path::new("real/sub/file"), false).expect("the file opens");
    // SAFETY: `file` holds the descriptor open, and `F_GETFL` reads its two named arguments alone.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "{}", std::io::Error::last_os_error());
    assert_ne!(flags & libc::O_NONBLOCK, 0);
}

/// A process that lists a directory of mode 0100 passes permission checks, so its walk shows
/// nothing of the flags.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn a_root_and_a_directory_with_search_permission_alone_are_walked() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = tree("walk-search");
    let (real, sub) = (scratch.0.join("real"), scratch.0.join("real/sub"));
    let mode = |directory: &Path, mode: u32| {
        fs::set_permissions(directory, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    mode(&sub, 0o100);
    mode(&real, 0o100);
    let listed = fs::read_dir(&real).is_ok();
    let below = open(&scratch.0, Path::new("real/sub/file"), false);
    let rooted = open(&real, Path::new("sub/file"), false);
    mode(&real, 0o700);
    mode(&sub, 0o700);
    if !listed {
        assert_eq!(text_of(below), "held");
        assert_eq!(text_of(rooted), "held");
    }
}

#[test]
fn a_component_with_a_nul_byte_is_a_system_error_of_invalid_input() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let scratch = tree("walk-nul");
    for name in [&b"real/a\0b"[..], b"a\0b/file"] {
        match open(&scratch.0, Path::new(OsStr::from_bytes(name)), false) {
            Err(Unopened::System(error)) => {
                assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
            }
            other => panic!("{other:?} is no system error"),
        }
    }
}

#[test]
fn a_directory_requirement_refuses_a_file_names_a_link_and_opens_a_directory() {
    let scratch = tree("walk-directory");
    assert_eq!(
        errno_of(open(&scratch.0, Path::new("real/sub/file"), true)),
        Some(libc::ENOTDIR)
    );
    for link in ["real/sub/alias", "real/hop"] {
        assert_eq!(
            linked_at(open(&scratch.0, Path::new(link), true)),
            Path::new(link)
        );
    }
    let directory = open(&scratch.0, Path::new("real/sub"), true).expect("the directory opens");
    assert!(directory.metadata().expect("the status reads").is_dir());
}

#[cfg(target_os = "linux")]
#[test]
fn a_regular_file_this_process_may_not_read_is_held_and_its_reopen_is_the_error() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = tree("walk-unreadable");
    let file = scratch.0.join("real/sub/file");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let by_path = fs::read(&file);
    let walked = open(&scratch.0, Path::new("real/sub/file"), false);
    if by_path.is_err() {
        match walked {
            Err(Unopened::Reopened(error)) => {
                assert_eq!(error.raw_os_error(), Some(libc::EACCES));
            }
            other => panic!("{other:?} is no error of the reopen"),
        }
    }
}
