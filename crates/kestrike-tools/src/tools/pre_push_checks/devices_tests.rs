//! The reading ahead of a removal, and a tree whose reading fails, for the cases of the callers
//! of [`strayed`].

use std::fs::{self, DirEntry, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::{Made, Stray, Worktree, asked, crossed, strayed};
use crate::measurement_frame::tracked_tree::{commit, environ, git, output};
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
/// nothing and one that names a file are each refused, and the question
/// then has no answer. A file whose path leads through a link to a directory gives that directory,
/// which is the one that Git's removal empties.
#[test]
fn a_worktree_s_git_file_is_a_regular_file_that_names_a_directory() {
    let scratch = Scratch::new("pre-push-pointer");
    let below = |name: &str| scratch.0.join(name);
    for name in ["tree", "kept"] {
        fs::create_dir(below(name)).expect("a directory is made");
    }
    let link = below("tree/.git");
    let names = |path: &Path| format!("gitdir: {}\n", path.display());
    fs::write(below("kept/gitdir"), format!("{}\n", link.display())).expect("it is written");
    symlink(below("kept"), below("alias")).expect("a link is made");
    fs::write(below("file"), names(&below("kept"))).expect("a file is written");
    let read = || {
        let tree = Worktree::new(Made::at(below("tree")).expect("its status"));
        let kept = tree.registered().map(|kept| kept.path.clone()).ok();
        let stray = strayed(None, &tree, false);
        fs::remove_file(&link).expect("the entry is taken away");
        (kept, stray.map(|stray| matches!(stray, Stray::Unread(_))))
    };
    for named in ["kept", "alias"] {
        fs::write(&link, names(&below(named))).expect("it is written");
        assert_eq!(read(), (Some(below("kept")), None), "{named}");
    }
    let unread = (None, Some(true));
    symlink(below("file"), &link).expect("a link is made");
    assert_eq!(read(), unread, "a link");
    let fifo = rustix::fs::Mode::from_raw_mode(0o600);
    rustix::fs::mkfifoat(rustix::fs::CWD, &link, fifo).expect("a FIFO is made");
    assert_eq!(read(), unread, "a FIFO");
    for named in [String::from("gitdir: \n"), names(&below("file"))] {
        fs::write(&link, &named).expect("it is written");
        assert_eq!(read(), unread, "{named}");
    }
}

/// `added` makes a repository `top` of one commit in `scratch` with the worktrees `tree` and `other`
/// of it, added under Git's `config`, and returns `tree` as a caller holds it that has read nothing
/// behind its add.
fn added(scratch: &Scratch, config: &str) -> Worktree {
    let top = scratch.0.join("top");
    fs::create_dir(&top).expect("the repository's directory is made");
    git(&top, &["init", "--quiet"]);
    commit(&top, "a commit");
    for name in ["../tree", "../other"] {
        let add = ["worktree", "add", "--quiet", "--detach", name];
        git(&top, &[&["-c", config], &add[..]].concat());
    }
    Worktree::new(Made::at(scratch.0.join("tree")).expect("its status"))
}

/// The path of the entry that `stray` names, where one of the two files that join a worktree to its
/// directory of Git leads elsewhere.
fn parted(stray: Option<Stray>) -> Option<PathBuf> {
    match stray {
        Some(Stray::Parted(file, _)) => Some(file),
        _ => None,
    }
}

/// The two files that join a worktree to the directory that Git keeps for it are read at each
/// question, whether or not the caller still needs the worktree. A child that rewrites one of them
/// behind the add, to lead to another worktree of the same commit, has Git take that one for this:
/// each file is named, and with both as Git wrote them the question passes, by paths from the root
/// and by paths from the file that holds each.
#[test]
fn a_worktree_whose_pointer_was_rewritten_is_named_by_that_file_at_each_question() {
    for relative in [false, true] {
        named_where_rewritten(&format!("worktree.useRelativePaths={relative}"));
    }
}

fn named_where_rewritten(config: &str) {
    let scratch = Scratch::new("pre-push-parted");
    let tree = added(&scratch, config);
    let kept = tree.registered().map(|kept| kept.path.clone());
    let kept = kept
        .map_err(|unread| unread.to_string())
        .expect("it is read");
    let other = kept.with_file_name("other");
    for (file, theirs) in [
        (scratch.0.join("tree/.git"), scratch.0.join("other/.git")),
        (kept.join("gitdir"), other.join("gitdir")),
    ] {
        let own = fs::read(&file).expect("it reads");
        for needs in [true, false] {
            assert!(
                strayed(None, &tree, needs).is_none(),
                "{file:?} under {config}"
            );
            fs::write(&file, fs::read(&theirs).expect("it reads")).expect("it is written");
            assert_eq!(parted(strayed(None, &tree, needs)), Some(file.clone()));
            fs::write(&file, &own).expect("it is written back");
        }
    }
}

/// The path of the directory that Git keeps for `tree`.
fn kept_for(tree: &Worktree) -> PathBuf {
    let kept = tree.registered().map(|kept| kept.path.clone());
    kept.map_err(|unread| unread.to_string())
        .expect("it is read")
}

/// Where the directory that Git keeps for a worktree is gone, the worktree's `.git` still says which
/// one Git's removal takes. A file that leads nowhere lets the removal run, as it did, and one that
/// leads to the directory of another worktree is named.
#[test]
fn a_worktree_whose_registration_is_gone_is_named_by_a_file_that_leads_to_another() {
    let scratch = Scratch::new("pre-push-gone");
    let tree = added(&scratch, "worktree.useRelativePaths=false");
    fs::remove_dir_all(kept_for(&tree)).expect("the registration goes");
    assert!(strayed(None, &tree, false).is_none(), "it leads nowhere");
    let [link, theirs] = ["tree/.git", "other/.git"].map(|name| scratch.0.join(name));
    fs::copy(theirs, &link).expect("it leads elsewhere");
    assert_eq!(parted(strayed(None, &tree, false)), Some(link));
}

/// Git takes the directory above the file that `gitdir` names for the worktree. A hard link to the
/// worktree's `.git` is that file by its device and inode, and stands in another directory, or in
/// the worktree under a name that Git does not read: each is named.
#[test]
fn a_hard_link_to_the_worktree_s_git_file_is_not_taken_for_it() {
    let scratch = Scratch::new("pre-push-hard-link");
    let tree = added(&scratch, "worktree.useRelativePaths=false");
    let back = kept_for(&tree).join("gitdir");
    fs::create_dir(scratch.0.join("away")).expect("a directory is made");
    for name in ["away/.git", "tree/git"] {
        let linked = scratch.0.join(name);
        fs::hard_link(scratch.0.join("tree/.git"), &linked).expect("it is linked");
        fs::write(&back, format!("{}\n", linked.display())).expect("it is written");
        for needs in [true, false] {
            let named = parted(strayed(None, &tree, needs));
            assert_eq!(named.as_ref(), Some(&back), "{name}");
        }
    }
}

/// An add that failed can have registered the worktree, as one does whose checkout ends in an error
/// behind Git's own files: the `.git` file that it wrote names the directory, and the question is
/// asked of that directory too, here one whose own file leads elsewhere. A worktree with no `.git`
/// is one
/// that Git's removal refuses, by its own validation, with the registration left whole, so the
/// question passes without it.
#[test]
fn the_directory_of_an_add_that_failed_is_asked_of_where_the_worktree_names_it() {
    let scratch = Scratch::new("pre-push-failed-add");
    let tree = added(&scratch, "worktree.useRelativePaths=false");
    let [link, away] = ["tree/.git", "tree/away"].map(|name| scratch.0.join(name));
    let top = scratch.0.join("top");
    let kept = top.join(".git/worktrees/tree");
    assert!(
        strayed(None, &tree, false).is_none(),
        "both directories stand"
    );
    let again = Worktree::new(Made::at(scratch.0.join("tree")).expect("its status"));
    let own = fs::read(kept.join("gitdir")).expect("it reads");
    let theirs = kept.with_file_name("other").join("gitdir");
    fs::copy(theirs, kept.join("gitdir")).expect("it leads elsewhere");
    assert_eq!(
        parted(strayed(None, &again, false)),
        Some(kept.join("gitdir"))
    );
    fs::write(kept.join("gitdir"), own).expect("it is written back");
    let unnamed = Worktree::new(Made::at(scratch.0.join("tree")).expect("its status"));
    fs::rename(&link, &away).expect("the file moves");
    assert!(
        strayed(None, &unnamed, false).is_none(),
        "nothing names one"
    );
    let removal = ["worktree", "remove", "--force", "--force", "../tree"];
    let removed = output(&top, &environ(), &removal);
    assert!(!removed.status.success(), "{removed:?}");
    assert!(kept.join("gitdir").is_file() && away.is_file(), "both stay");
}

/// A directory that another one replaced is named by its own name with nothing below it read: the
/// other one can be of any size and is none of the caller's. The one that stands at the name here
/// holds a chain that no process can list by its path, which a reading ahead of the comparison would
/// name in its place.
#[test]
fn a_replaced_directory_is_named_with_none_of_its_entries_read() {
    let scratch = Scratch::new("pre-push-replaced");
    let path = scratch.0.join("made");
    fs::create_dir(&path).expect("the directory is made");
    let made = Worktree::new(Made::at(path.clone()).expect("its status"));
    let deep = unread(&path);
    assert!(matches!(strayed(None, &made, true), Some(Stray::Unread(_))));
    fs::rename(&path, scratch.0.join("aside")).expect("it moves");
    fs::create_dir(&path).expect("another one takes its name");
    let other = unread(&path);
    assert_eq!(other, deep);
    for needs in [true, false] {
        assert!(matches!(strayed(None, &made, needs), Some(Stray::Moved(at)) if at == path));
    }
}

/// The walks take their time in a large tree, and a directory of the same device that takes the
/// worktree's name meanwhile is no entry that they name. The question is asked again behind them:
/// here the reading of the first directory's status puts another one there, and it is named.
#[test]
fn a_directory_that_is_replaced_during_the_walk_is_named_behind_it() {
    let scratch = Scratch::new("pre-push-replaced-walk");
    let [path, aside] = ["made", "aside"].map(|name| scratch.0.join(name));
    fs::create_dir_all(path.join("below")).expect("the directories are made");
    let made = Worktree::new(Made::at(path.clone()).expect("its status"));
    let replaces = |entry: &DirEntry| {
        let status = entry.metadata();
        fs::rename(&path, &aside).expect("it moves");
        fs::create_dir(&path).expect("another one takes its name");
        status
    };
    let stray = asked(None, &made, false, &replaces).err();
    assert!(matches!(stray, Some(Stray::Moved(at)) if at == path));
    assert!(aside.join("below").is_dir(), "the walk read an entry");
}
