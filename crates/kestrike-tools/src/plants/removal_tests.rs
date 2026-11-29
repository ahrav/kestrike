//! The removal of a run's directory: past what it cannot remove, through links inside the tree, past
//! `PATH_MAX`, under a parent it cannot read, and within its depth bound.

use std::fs;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{PermissionsExt, symlink};

use super::{REMOVAL_DEPTH, remove, remove_at, remove_with, status_at};
use crate::paths::tests::Scratch;

/// The removal goes past an entry it cannot remove, removes the rest, and leaves a link at its path.
#[test]
fn a_removal_goes_past_what_it_cannot_remove_and_leaves_a_link() {
    let scratch = Scratch::new("remove");
    let tree = scratch.0.join("tree");
    fs::create_dir_all(tree.join("pinned")).expect("made");
    fs::create_dir_all(tree.join("free")).expect("made");
    fs::write(tree.join("pinned/file"), "held").expect("written");
    fs::write(tree.join("free/file"), "free").expect("written");
    fs::set_permissions(tree.join("pinned"), fs::Permissions::from_mode(0o500)).expect("chmod");
    let link = scratch.0.join("link");
    symlink(&tree, &link).expect("linked");
    remove(&link);
    assert!(
        fs::symlink_metadata(&link).is_ok() && tree.join("free").exists(),
        "a link stays as it is"
    );
    remove(&tree);
    // SAFETY: `geteuid` takes no argument and always succeeds.
    let root = unsafe { libc::geteuid() } == 0;
    assert!(!tree.join("free").exists());
    assert_eq!(tree.join("pinned/file").exists(), !root);
    fs::set_permissions(tree.join("pinned"), fs::Permissions::from_mode(0o700)).ok();
}

/// The removal walk treats directory symlinks as leaves.
#[test]
fn a_removal_removes_a_link_inside_the_tree_and_keeps_its_target() {
    let scratch = Scratch::new("remove-inner-link");
    let (tree, outside) = (scratch.0.join("tree"), scratch.0.join("outside"));
    fs::create_dir_all(tree.join("inner")).expect("made");
    fs::create_dir_all(&outside).expect("made");
    fs::write(outside.join("sentinel"), "kept").expect("written");
    symlink(&outside, tree.join("inner/link")).expect("linked");
    remove(&tree);
    assert!(!tree.exists());
    assert_eq!(
        fs::read_to_string(outside.join("sentinel")).expect("reads"),
        "kept"
    );
}

/// Each level adds a 200-byte name and a slash to the path, so some 22 levels pass `PATH_MAX` and the
/// removal holds about 25 descriptors; directory-relative calls let the test build past `PATH_MAX`.
#[test]
fn a_removal_reaches_a_path_past_path_max() {
    let scratch = Scratch::new("remove-deep");
    let tree = scratch.0.join("tree");
    fs::create_dir(&tree).expect("made");
    let mut parent = fs::File::open(&tree).expect("opens");
    let name = std::ffi::CString::new("d".repeat(200)).expect("a name");
    let depth = usize::try_from(libc::PATH_MAX).expect("a bound") / 201 + 2;
    for _ in 0..depth {
        // SAFETY: `parent` is an open directory and `name` a NUL-terminated string.
        let made = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) };
        assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
        // SAFETY: `parent` is an open directory and `name` a NUL-terminated string.
        let next = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        assert!(next >= 0, "{}", std::io::Error::last_os_error());
        // SAFETY: `next` is a new open descriptor that this loop alone owns.
        parent = unsafe { fs::File::from_raw_fd(next) };
    }
    // SAFETY: `parent` is an open directory and the name a NUL-terminated literal.
    let file = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            c"file".as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_CLOEXEC,
            0o600,
        )
    };
    assert!(file >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `file` is a new open descriptor, closed here once.
    unsafe { libc::close(file) };
    drop(parent);
    remove(&tree);
    assert!(!tree.exists());
}

/// A directory put at the root's path between the status read and the open has another inode, so the
/// removal leaves it and its entries as they are.
#[test]
fn a_root_substituted_after_its_status_read_stays() {
    let scratch = Scratch::new("remove-swap");
    let tree = scratch.0.join("tree");
    let moved = scratch.0.join("moved");
    fs::create_dir(&tree).expect("made");
    fs::write(tree.join("first"), "first").expect("written");
    remove_with(&tree, |name| {
        assert_eq!(name, c"tree", "the seam runs for the root's name");
        fs::rename(&tree, &moved).expect("moved");
        fs::create_dir(&tree).expect("made again");
        fs::write(tree.join("marker"), "kept").expect("written");
    });
    assert_eq!(
        fs::read_to_string(tree.join("marker")).expect("reads"),
        "kept"
    );
    assert_eq!(
        fs::read_to_string(moved.join("first")).expect("reads"),
        "first"
    );
}

/// A link at an ancestor of the root is followed: the status read of the root and the open of its
/// parent both resolve the path by name, so the removal empties and removes the directory the path
/// reaches through the link, outside the directory that holds the link, and the link stays.
#[test]
fn a_link_at_an_ancestor_of_the_root_sends_the_removal_to_its_target() {
    let scratch = Scratch::new("remove-ancestor-link");
    let (work, outside) = (scratch.0.join("work"), scratch.0.join("outside"));
    fs::create_dir_all(outside.join("target/inner")).expect("made");
    fs::write(outside.join("target/inner/file"), "outside").expect("written");
    fs::write(outside.join("beside"), "kept").expect("written");
    fs::create_dir(&work).expect("made");
    symlink(&outside, work.join("proof")).expect("linked");
    remove(&work.join("proof/target"));
    assert!(
        !outside.join("target").exists(),
        "the directory behind the linked ancestor is removed"
    );
    assert_eq!(
        fs::read_to_string(outside.join("beside")).expect("reads"),
        "kept"
    );
    assert!(
        fs::symlink_metadata(work.join("proof"))
            .expect("the link stands")
            .file_type()
            .is_symlink()
    );
}

/// A directory below the root that is put at its name between that name's status read and its open
/// has another inode, so the removal leaves it and its entries as they are, and with it the levels
/// above it; the directory the status named, moved aside, keeps its entry too. The tree holds two
/// directories and the case substitutes whichever the walk names first, so the other one, which the
/// walk reaches after the mismatch in any listing order, shows that the walk went on: it is removed.
#[test]
fn a_nested_directory_substituted_after_its_status_read_stays() {
    let scratch = Scratch::new("remove-nested-swap");
    let (tree, moved) = (scratch.0.join("tree"), scratch.0.join("moved"));
    for name in ["one", "two"] {
        fs::create_dir_all(tree.join(name)).expect("made");
        fs::write(tree.join(name).join("first"), "first").expect("written");
    }
    let mut seen: Vec<std::ffi::CString> = Vec::new();
    remove_with(&tree, |name| {
        if name != c"tree" && seen.is_empty() {
            let inner = tree.join(name.to_str().expect("a name of the fixture"));
            fs::rename(&inner, &moved).expect("moved");
            fs::create_dir(&inner).expect("made again");
            fs::write(inner.join("marker"), "kept").expect("written");
        }
        if name != c"tree" {
            seen.push(name.to_owned());
        }
    });
    assert_eq!(seen.len(), 2, "the walk reached both directories: {seen:?}");
    let name = |at: usize| tree.join(seen[at].to_str().expect("a name of the fixture"));
    assert_eq!(
        fs::read_to_string(name(0).join("marker")).expect("the substitute's marker reads"),
        "kept"
    );
    assert_eq!(
        fs::read_to_string(moved.join("first")).expect("reads"),
        "first"
    );
    assert!(!name(1).exists(), "the walk went on past the substitute");
}

/// The walk goes 512 levels below the root. The case starts the walk at the root as level 511: the
/// directory at level 512 is walked, so its file is unlinked, and the directory at level 513 stays
/// with its file, and with it the levels above it.
#[test]
fn a_removal_leaves_what_lies_past_its_depth_bound() {
    assert_eq!(REMOVAL_DEPTH, 512);
    let scratch = Scratch::new("remove-bound");
    let tree = scratch.0.join("tree");
    fs::create_dir_all(tree.join("d/d")).expect("made");
    fs::write(tree.join("d/file"), "at 512").expect("written");
    fs::write(tree.join("d/d/file"), "at 513").expect("written");
    let parent = fs::File::open(&scratch.0).expect("opens");
    let status = status_at(parent.as_raw_fd(), c"tree", libc::AT_SYMLINK_NOFOLLOW)
        .expect("the root's status reads");
    remove_at(&parent, c"tree", &status, 511, &mut |_| {});
    assert!(
        !tree.join("d/file").exists(),
        "a file in the last level the walk opens is unlinked"
    );
    assert_eq!(
        fs::read_to_string(tree.join("d/d/file")).expect("the level past the bound stays"),
        "at 513"
    );
}

/// The parent of the removed directory is opened for its path alone, so a parent this user may search
/// and write and may not read still lets the directory go.
#[test]
fn a_removal_goes_through_a_parent_it_cannot_read() {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let scratch = Scratch::new("remove-unreadable-parent");
    let parent = scratch.0.join("parent");
    let tree = parent.join("tree");
    fs::create_dir_all(tree.join("inner")).expect("made");
    fs::write(tree.join("inner/file"), "gone").expect("written");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o300)).expect("chmod");
    remove(&tree);
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).expect("chmod");
    assert!(
        !tree.exists(),
        "the directory went through a parent of mode 0300"
    );
}
