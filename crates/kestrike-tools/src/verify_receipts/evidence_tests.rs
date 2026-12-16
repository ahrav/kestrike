//! Each case plants an entry the reader refuses beside one it reads, so a reader that follows a
//! link below its root, or leaves the root by a name, fails here.

use std::ffi::CStr;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::evidence::{Status, found, opened, opened_with, read_once, read_once_with, read_open};
use super::fault::Fault;
use super::walk::Unopened;
use crate::json::Text;
use crate::paths::tests::Scratch;

const LIMIT: u64 = 1 << 10;

/// The root `tree` holds `held.txt` and `plain/held.txt`. The directory `outside` stands beside
/// the root and holds a `held.txt` of its own bytes.
struct Planted(Scratch);

impl Planted {
    fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        for (file, bytes) in [
            ("tree/held.txt", "inside"),
            ("tree/plain/held.txt", "nested"),
            ("outside/held.txt", "outside"),
        ] {
            let path = scratch.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        Self(scratch)
    }

    fn tree(&self) -> PathBuf {
        self.0.0.join("tree")
    }
}

/// The fault of both entry points for `name` below `root`, which must agree.
fn refused(root: &Path, name: &str) -> String {
    let read = read_once(root, name, LIMIT)
        .expect_err("the read is refused")
        .to_string();
    let open = opened(root, name)
        .expect_err("the open is refused")
        .to_string();
    assert_eq!(open, read, "{name}");
    read
}

#[test]
fn a_linked_directory_on_the_way_to_a_file_is_refused_by_its_name() {
    let planted = Planted::new("evidence-linked-parent");
    let tree = planted.tree();
    assert_eq!(
        read_once(&tree, "plain/held.txt", LIMIT).unwrap(),
        b"nested"
    );

    symlink("../outside", tree.join("linked")).unwrap();
    symlink("../../outside", tree.join("plain/linked")).unwrap();
    symlink("plain", tree.join("near")).unwrap();
    // Each file stands behind its link by path, so a reader that followed the link reads it.
    assert_eq!(fs::read(tree.join("linked/held.txt")).unwrap(), b"outside");
    assert_eq!(
        fs::read(tree.join("plain/linked/held.txt")).unwrap(),
        b"outside"
    );
    assert_eq!(fs::read(tree.join("near/held.txt")).unwrap(), b"nested");

    for (name, spelled, link) in [
        ("linked/held.txt", "linked/held.txt", "linked"),
        (
            "plain/linked/held.txt",
            "plain/linked/held.txt",
            "plain/linked",
        ),
        ("near/held.txt", "near/held.txt", "near"),
        ("./linked//held.txt", "linked/held.txt", "linked"),
    ] {
        assert_eq!(
            refused(&tree, name),
            format!(
                "OSError: {}: '{link}' is a symbolic link",
                tree.join(spelled).display()
            ),
            "{name}"
        );
    }
}

#[test]
fn a_link_at_the_file_s_own_name_is_refused_by_its_name() {
    let planted = Planted::new("evidence-linked-file");
    let tree = planted.tree();
    symlink("held.txt", tree.join("alias.txt")).unwrap();
    symlink("../outside/held.txt", tree.join("far.txt")).unwrap();
    symlink("nothing.txt", tree.join("dangling.txt")).unwrap();
    symlink("held.txt", tree.join("plain/alias.txt")).unwrap();
    for name in ["alias.txt", "far.txt", "dangling.txt", "plain/alias.txt"] {
        assert_eq!(
            refused(&tree, name),
            format!(
                "OSError: {}: '{name}' is a symbolic link",
                tree.join(name).display()
            ),
            "{name}"
        );
    }
}

#[test]
fn a_name_that_leaves_the_root_or_names_no_entry_is_refused() {
    let planted = Planted::new("evidence-unnamed");
    let tree = planted.tree();
    let absolute = tree.join("held.txt");
    let absolute = absolute.to_str().unwrap();
    for name in [
        "..",
        "../outside/held.txt",
        "plain/../held.txt",
        absolute,
        "",
        ".",
        "./",
    ] {
        assert_eq!(
            refused(&tree, name),
            format!(
                "ValueError: '{name}' names no file below {}",
                tree.display()
            ),
            "{name}"
        );
    }
}

#[test]
fn a_name_with_no_entry_reads_as_absent_and_the_root_is_opened_as_spelled() {
    let planted = Planted::new("evidence-absent");
    let tree = planted.tree();
    let nowhere = planted.0.0.join("nowhere");
    for (root, name) in [
        (tree.as_path(), "absent.txt"),
        (tree.as_path(), "absent/held.txt"),
        (tree.as_path(), "held.txt/below"),
        (tree.as_path(), "plain/held.txt/below"),
        (nowhere.as_path(), "held.txt"),
        (&tree.join("held.txt"), "below"),
    ] {
        assert!(opened(root, name).unwrap().is_none(), "{name}");
    }
    assert_eq!(
        read_once(&tree, "absent.txt", LIMIT)
            .unwrap_err()
            .to_string(),
        format!(
            "FileNotFoundError: [Errno 2] No such file or directory: '{}'",
            tree.join("absent.txt").display()
        )
    );

    assert_eq!(
        refused(&tree, "held\0.txt"),
        format!(
            "OSError: the name holds a NUL byte: '{}/held\\x00.txt'",
            tree.display()
        )
    );

    symlink("tree", planted.0.0.join("alias")).unwrap();
    let alias = planted.0.0.join("alias");
    assert_eq!(read_once(&alias, "held.txt", LIMIT).unwrap(), b"inside");
    assert_eq!(read_once(&tree, "held.txt", LIMIT).unwrap(), b"inside");
    assert!(opened(&tree, "plain/held.txt").unwrap().is_some());
}

fn failing<const ERRNO: i32>(_: Option<&File>, _: &CStr) -> io::Result<libc::mode_t> {
    Err(io::Error::from_raw_os_error(ERRNO))
}

#[test]
fn a_failed_status_read_is_the_fault_of_each_reader_and_no_absent_file() {
    let planted = Planted::new("evidence-status");
    let tree = planted.tree();
    symlink("plain", tree.join("near")).unwrap();
    // `held.txt` is a file. The open of `held.txt` as a directory fails with `ENOTDIR`, and
    // `read_once_with` and `opened_with` then call `status`.
    let name = "held.txt/below";
    let path = tree.join(name);
    let system = |errno: i32| Fault::system(&path, &io::Error::from_raw_os_error(errno));
    let rows: [(Status, i32, &str); 3] = [
        (failing::<{ libc::EACCES }>, libc::EACCES, "PermissionError"),
        (
            failing::<{ libc::ENOENT }>,
            libc::ENOENT,
            "FileNotFoundError",
        ),
        (
            failing::<{ libc::ENOTDIR }>,
            libc::ENOTDIR,
            "NotADirectoryError",
        ),
    ];
    for (status, errno, class) in rows {
        let fault = system(errno);
        assert_eq!(fault.class(), class);
        let read = read_once_with(&tree, name, LIMIT, status);
        assert_eq!(read, Err(fault.clone()), "{class}");
        let open = opened_with(&tree, name, status).map(|file| file.is_some());
        assert_eq!(open, Err(fault), "{class}");
    }

    assert!(opened(&tree, name).unwrap().is_none());
    assert_eq!(
        read_once(&tree, name, LIMIT).unwrap_err(),
        system(libc::ENOTDIR)
    );
    assert_eq!(
        refused(&tree, "near/held.txt"),
        format!(
            "OSError: {}: {} is a symbolic link",
            tree.join("near/held.txt").display(),
            Text::from("near").repr()
        )
    );
    let denied: Status = failing::<{ libc::EACCES }>;
    assert_eq!(
        read_once_with(&tree, "plain/held.txt", LIMIT, denied).unwrap(),
        b"nested"
    );
    assert!(
        opened_with(&tree, "absent/held.txt", denied)
            .unwrap()
            .is_none()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_search_only_directory_is_walked_and_one_without_search_is_a_fault() {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let planted = Planted::new("evidence-modes");
    let tree = planted.tree();
    let name = "plain/held.txt";
    let set = |folder: &Path, mode: u32| {
        fs::set_permissions(folder, Permissions::from_mode(mode)).unwrap();
    };
    for folder in [tree.clone(), tree.join("plain")] {
        set(&folder, 0o300);
        let listed = fs::read_dir(&folder).map(|_| ());
        let by_path = fs::read(tree.join(name));
        let read = read_once(&tree, name, LIMIT);
        let open = opened(&tree, name).map(|file| file.is_some());
        set(&folder, 0o600);
        let unsearched = (
            read_once(&tree, name, LIMIT).map_err(|fault| fault.class()),
            opened(&tree, name)
                .map(|file| file.is_some())
                .map_err(|fault| fault.class()),
        );
        set(&folder, 0o700);
        assert!(
            listed.is_err(),
            "{}: the listing is denied",
            folder.display()
        );
        assert_eq!(by_path.unwrap(), b"nested", "{}", folder.display());
        assert_eq!(read.unwrap(), b"nested", "{}", folder.display());
        assert_eq!(open, Ok(true), "{}", folder.display());
        assert_eq!(
            unsearched,
            (Err("PermissionError"), Err("PermissionError")),
            "{}",
            folder.display()
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_fifo_or_a_socket_at_an_evidence_name_gets_no_data_open_and_a_regular_file_gets_one() {
    use rustix::fs::{CWD, FileType, Mode, mknodat};

    use crate::control_text::roots_tests::{opens, watched};

    let planted = Planted::new("evidence-kinds");
    let tree = planted.tree();
    for (name, kind) in [
        ("plain/pipe.txt", FileType::Fifo),
        ("plain/socket.txt", FileType::Socket),
    ] {
        let path = tree.join(name);
        mknodat(CWD, &path, kind, Mode::from_raw_mode(0o600), 0).unwrap();
        let mut queue = watched(&path);
        let refusal = format!("ValueError: {}: it is no regular file", path.display());
        assert_eq!(
            read_once(&tree, name, LIMIT).unwrap_err().to_string(),
            refusal,
            "{name}"
        );
        let held = opened(&tree, name).unwrap().expect("the entry is held");
        assert_eq!(
            read_open(held, &path, LIMIT).unwrap_err().to_string(),
            refusal,
            "{name}"
        );
        assert_eq!(opens(&mut queue), 0, "{name}");
    }
    let mut queue = watched(&tree.join("plain/held.txt"));
    assert_eq!(
        read_once(&tree, "plain/held.txt", LIMIT).unwrap(),
        b"nested"
    );
    assert_eq!(opens(&mut queue), 1);
}

#[test]
fn a_failure_behind_the_hold_of_the_last_component_is_a_fault_and_no_absent_file() {
    let planted = Planted::new("evidence-behind");
    let tree = planted.tree();
    let name = Path::new("held.txt");
    let path = tree.join(name);
    for errno in [libc::ENOENT, libc::ENOTDIR, libc::EACCES] {
        let error = || io::Error::from_raw_os_error(errno);
        let fault = Fault::system(&path, &error());
        for behind in [Unopened::Reopened(error()), Unopened::Status(error())] {
            let read = found(&tree, name, Err(behind)).map(|file| file.is_some());
            assert_eq!(read, Err(fault.clone()), "{errno}");
        }
    }
    let absent = |errno: i32| Unopened::System(io::Error::from_raw_os_error(errno));
    for errno in [libc::ENOENT, libc::ENOTDIR] {
        assert!(found(&tree, name, Err(absent(errno))).unwrap().is_none());
    }
    assert!(found(&tree, name, Err(absent(libc::EACCES))).is_err());
}
