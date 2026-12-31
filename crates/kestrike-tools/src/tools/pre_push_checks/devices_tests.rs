//! The reading ahead of a removal, and a tree whose reading fails, for the cases of the callers
//! of [`strayed`].

use std::fs::{self, DirEntry, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::{Made, Stray, Worktree, crossed, strayed};
use crate::paths::tests::Scratch;

/// `unread` makes below `tree` a chain of directories that is longer than the longest path the
/// system takes, and returns its first directory. The chain's last ones cannot be listed by
/// their paths, while a removal, which goes from one directory to the next, reaches them. Each
/// directory is made by the descriptor of the one that holds it.
pub(crate) fn unread(tree: &Path) -> PathBuf {
    let name = "d".repeat(250);
    let mut at = File::open(tree).expect("the tree opens");
    for _ in 0..=libc::PATH_MAX / 250 {
        let holder = Path::new("/proc/self/fd").join(at.as_raw_fd().to_string());
        let next = holder.join(&name);
        fs::create_dir(&next).expect("a directory of the chain is made");
        at = File::open(&next).expect("it opens");
    }
    tree.join(name)
}

/// The reading ahead of a removal goes to every directory below the tree's own. A mount needs a
/// privilege that the suite does not ask for, so the status of one entry is replaced: by that of
/// `/proc`, which stands on another device, or by an error. A directory two levels down is named
/// where it stands on the other device, beside directories of the tree's own. A file whose
/// status names the other device refuses nothing, since no removal goes below it. A directory
/// whose status is denied ends the reading by its name, and so does one that cannot be listed;
/// a process that may list any directory reads the second one through.
#[test]
fn the_reading_ahead_of_a_removal_reaches_each_directory_below_the_tree() {
    let scratch = Scratch::new("pre-push-crossed");
    let below = |name: &str| scratch.0.join(name);
    for name in ["a/b/mount", "a/c", "d/e"] {
        fs::create_dir_all(below(name)).expect("a directory is made");
    }
    fs::write(below("a/b/file"), "").expect("a file is written");
    let own = fs::metadata(&scratch.0)
        .expect("the tree's own status")
        .dev();
    let read = |name: &str, given: &dyn Fn() -> io::Result<fs::Metadata>| {
        let status = |entry: &DirEntry| match entry.file_name() == name {
            true => given(),
            false => entry.metadata(),
        };
        crossed(&scratch.0, own, &status).map_err(|unread| unread.path().to_owned())
    };
    let proc = || fs::metadata("/proc");
    assert_ne!(proc().expect("its status").dev(), own, "/proc is a mount");
    assert_eq!(read("none", &proc), Ok(None));
    assert_eq!(read("mount", &proc), Ok(Some(below("a/b/mount"))));
    assert_eq!(read("file", &proc), Ok(None));
    let denied = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
    assert_eq!(read("mount", &denied), Err(below("a/b/mount")));
    let gone = || Err(io::Error::from(io::ErrorKind::NotFound));
    assert_eq!(read("mount", &gone), Ok(None));
    let closed = below("d/e");
    let mode = |mode| fs::set_permissions(&closed, fs::Permissions::from_mode(mode));
    mode(0o000).expect("a directory is closed");
    let listed = fs::read_dir(&closed).map(drop);
    let found = read("none", &proc);
    mode(0o700).expect("its mode is set back");
    assert_eq!(found, listed.map(|()| None).map_err(|_| closed));
}

/// A removed directory's inode number can be given to the next one that is made, so a directory
/// that takes the name and the number would pass for the one that was made. A [`Made`] holds its
/// directory open, which keeps the number: this process has the directory open behind its
/// removal, as the system's list of its descriptors shows, and the one that stands at the name
/// by then is another.
#[test]
fn a_made_directory_is_held_open_so_no_later_one_takes_its_number() {
    let scratch = Scratch::new("pre-push-made");
    let path = scratch.0.join("made");
    let open = || {
        let listed = fs::read_dir("/proc/self/fd").expect("the descriptors list");
        let led = listed.filter_map(|entry| fs::read_link(entry.ok()?.path()).ok());
        let deleted = PathBuf::from(format!("{} (deleted)", path.display()));
        led.filter(|led| *led == deleted).count()
    };
    fs::create_dir(&path).expect("the directory is made");
    let made = Worktree::new(Made::at(path.clone()).expect("its status"));
    let asked = |needs| strayed(None, &made, needs);
    assert!(asked(true).is_none(), "the directory stands");
    fs::remove_dir(&path).expect("the directory is removed");
    assert!(asked(false).is_none(), "nothing stands at its name");
    assert!(matches!(asked(true), Some(Stray::Gone(at)) if at == path));
    assert_eq!(open(), 1, "the directory is held");
    fs::create_dir(&path).expect("another one takes its name");
    assert!(matches!(asked(false), Some(Stray::Moved(at)) if at == path));
}

/// The directory that Git keeps for a worktree is taken from a regular `.git` file that names
/// one. A link at that name, a FIFO, which would hold the read for a writer, a file that names
/// nothing, one that names a file, and one that names a link are each refused, and the question
/// then has no answer.
#[test]
fn a_worktree_s_git_file_is_a_regular_file_that_names_a_directory() {
    let scratch = Scratch::new("pre-push-pointer");
    let below = |name: &str| scratch.0.join(name);
    for name in ["tree", "kept"] {
        fs::create_dir(below(name)).expect("a directory is made");
    }
    let link = below("tree/.git");
    let names = |path: &Path| format!("gitdir: {}\n", path.display());
    fs::write(below("file"), names(&below("kept"))).expect("a file is written");
    let read = || {
        let tree = Worktree::new(Made::at(below("tree")).expect("its status"));
        let kept = tree.registered().map(|kept| kept.path.clone()).ok();
        let stray = strayed(None, &tree, false);
        fs::remove_file(&link).expect("the entry is taken away");
        (kept, matches!(stray, Some(Stray::Unread(_))))
    };
    fs::write(&link, names(&below("kept"))).expect("it is written");
    assert_eq!(read(), (Some(below("kept")), false));
    std::os::unix::fs::symlink(below("file"), &link).expect("a link is made");
    assert_eq!(read(), (None, true), "a link");
    let fifo = rustix::fs::Mode::from_raw_mode(0o600);
    rustix::fs::mkfifoat(rustix::fs::CWD, &link, fifo).expect("a FIFO is made");
    assert_eq!(read(), (None, true), "a FIFO");
    for named in [String::from("gitdir: \n"), names(&below("file"))] {
        fs::write(&link, &named).expect("it is written");
        assert_eq!(read(), (None, true), "{named}");
    }
}
