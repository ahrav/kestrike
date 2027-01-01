//! The scratch copy's unit cases: the one-line change of a mutant, the end of a run behind its
//! copy's removal, the removal's stop at an entry of another device, a Git directory as Git
//! names it, the judgment of a link's target against
//! the commit's entries, and the check of the one temporary directory under which a run makes
//! its own files; and the guard of a temporary
//! directory that a case of the row command makes for itself.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::contract::git_read;
use super::row_copy::{closing, directories, git_path, mutated, outside, removal, temporary};
use super::row_receipt::refusal;
use crate::environ::Environ;
use crate::measurement_frame::tracked_tree::{commit, environ, git, output};
use crate::ownership::foreign_toolchain_paths;
use crate::paths::tests::Scratch;
use crate::temp_dir::make_temp_dir;
use crate::tools::pre_push_checks::{Made, Worktree, unread};

/// A directory that a case of the row command made with `make_temp_dir` at a place of its own
/// choosing, the directory beside the test executable among them, as the temporary directory
/// of a run's scratch copies. The guard holds the path it was given and removes that
/// directory with what it holds when it is dropped; a removal that fails is passed over. A
/// case that makes its directory so keeps its own branch for a place that another user can
/// write, where the command refuses a copy: the crate's scratch helper refuses such a parent
/// itself, ahead of the case.
pub(super) struct Temporary(pub(super) PathBuf);

impl Temporary {
    /// `private` makes a directory beside the test executable, whose name opens with `prefix`, as
    /// the temporary directory of a run's scratch copies. Where another user can write the build's
    /// directory the command refuses a copy there: the case then gets no directory and says on
    /// standard error what it did not run, and it fails where `KESTRIKE_REQUIRE_BODY` asks for its
    /// body.
    pub(super) fn private(prefix: &str) -> Option<Self> {
        let beside = std::env::current_exe().expect("the test executable's path");
        let beside = beside.parent().expect("the executable's directory");
        let made = Self(make_temp_dir(prefix, beside).expect("a directory beside it"));
        let shared = foreign_toolchain_paths(&made.0).expect("the directory's owners read");
        let Some(shared) = shared.first() else {
            return Some(made);
        };
        let shared = shared.display();
        let unrun = format!("not run: another user can write {shared}, so no copy stands there");
        let required = std::env::var_os("KESTRIKE_REQUIRE_BODY").is_some();
        assert!(!required, "{unrun}");
        eprintln!("{unrun}");
        None
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A case whose copies stand under a [`Temporary::private`] ends ahead of its body where it gets
/// no directory, and passes. It gets one wherever the command takes the build's own directory,
/// by the reader that the command asks, and none elsewhere.
#[test]
fn a_case_gets_its_temporary_directory_wherever_a_copy_can_stand() {
    let beside = std::env::current_exe().expect("the test executable's path");
    let beside = beside.parent().expect("the executable's directory");
    let shared = foreign_toolchain_paths(beside).expect("the directory's owners read");
    let given = std::panic::catch_unwind(|| Temporary::private("row-private-"));
    let given = given.is_ok_and(|given| given.is_some_and(|given| given.0.is_dir()));
    assert_eq!(given, shared.is_empty(), "{shared:?}");
}

/// The receipt is the one write: the receipt's place is held outside the Git directory that Git names, so the name is
/// read as Git prints it, less its one line feed: a Git directory whose name ends with a
/// space keeps the space, where a reading that cut white space would name a sibling.
#[test]
fn a_git_directory_is_read_by_its_whole_name() {
    let scratch = Scratch::new("row-git-path");
    let (top, kept) = (scratch.0.join("top"), scratch.0.join("git "));
    fs::create_dir(&top).expect("the checkout's directory is made");
    let environ = environ();
    let separate = format!("--separate-git-dir={}", kept.display());
    let made = output(&top, &environ, &["init", "--quiet", &separate]);
    assert!(made.status.success(), "{made:?}");
    let named = git_path(&top, &environ, "--absolute-git-dir").expect("Git names its directory");
    assert_eq!(named, kept.canonicalize().expect("the directory resolves"));
    assert!(named.to_string_lossy().ends_with("git "));
}

/// The receipt is the one write: a run whose scratch copy could not be removed ends as a refusal, whatever the run
/// said, so that no receipt is written beside a copy left behind; a removal that passed
/// leaves the run's own end, and where both failed the refusal names both.
#[test]
fn a_run_ends_as_its_own_only_behind_a_removed_copy() {
    let reason = |ended: Result<u8, _>| match ended {
        Ok(verdict) => format!("ended {verdict}"),
        Err(fault) => super::fault::Fault::reason(&fault).to_string(),
    };
    let left = || Err(refusal("the scratch worktree stays listed"));
    assert_eq!(reason(closing(Ok(0), Ok(()))), "ended 0");
    assert_eq!(
        reason(closing(Err(refusal("no verdict")), Ok(()))),
        "no verdict"
    );
    assert_eq!(
        reason(closing(Ok(0), left())),
        "the scratch worktree stays listed"
    );
    assert_eq!(
        reason(closing(Err(refusal("no verdict")), left())),
        "no verdict; the scratch worktree stays listed"
    );
}

/// `copied` makes, in a directory beside the test executable, a repository `top` of one commit
/// and a scratch directory `copy` that holds a worktree of it as `tree`, both as they were
/// made, with a child's file `planted` in the worktree and one beside it.
fn copied() -> (Temporary, PathBuf, Made, Worktree) {
    let beside = std::env::current_exe().expect("the test executable's path");
    let beside = beside.parent().expect("the executable's directory");
    let base = make_temp_dir("row-removal-", beside).expect("a directory beside it");
    let base = Temporary(base);
    let [top, copy] = ["top", "copy"].map(|name| base.0.join(name));
    for directory in [&top, &copy] {
        fs::create_dir(directory).expect("a directory is made");
    }
    let tree = copy.join("tree");
    let place = tree.to_str().expect("the worktree's path is UTF-8");
    git(&top, &["init", "--quiet"]);
    commit(&top, "a commit");
    git(&top, &["worktree", "add", "--quiet", "--detach", place]);
    for directory in [&tree, &copy] {
        fs::write(directory.join("planted"), "a file of a child").expect("a child's file");
    }
    let (copy, tree) = made([copy, tree]);
    (base, top, copy, tree)
}

/// `made` is the scratch directory and the worktree in it, added by then, as a run holds them.
fn made(directories: [PathBuf; 2]) -> (Made, Worktree) {
    let [copy, tree] =
        directories.map(|directory| Made::at(directory).expect("the directory's status"));
    let tree = Worktree::new(tree);
    let registered = tree
        .registered()
        .map(drop)
        .map_err(|unread| unread.to_string());
    registered.expect("Git names the directory that it keeps");
    (copy, tree)
}

/// `stands` says whether each of the two files that [`copied`] planted in `copy` is left, and
/// counts the worktrees that the repository at `top` lists.
fn stands(top: &Path, copy: &Made) -> ([bool; 2], usize) {
    let listed = git(top, &["worktree", "list", "--porcelain"]).stdout;
    let listed = String::from_utf8_lossy(&listed);
    let left = ["tree/planted", "planted"].map(|file| copy.path.join(file).is_file());
    (left, listed.matches("worktree ").count())
}

/// The device of what `path` leads to.
fn device(path: &Path) -> u64 {
    fs::metadata(path).expect("the entry's status").dev()
}

/// A run removes its scratch copy on the copy's own file system alone. A mount needs a
/// privilege that the suite does not ask for, so the case states another device than the copy's
/// in the place of a mounted entry's: that of `/proc`. The removal then refuses by the name of
/// an entry and removes nothing: the file that stands in the worktree, the one beside it and
/// both worktrees of the repository are left, so no removal ran ahead of the comparison. It
/// refuses in the same way a copy that holds a directory which cannot be read, and one whose
/// worktree's directory in the repository's own, which Git's removal empties too, stands on
/// another device: that directory is left with its files. Each refusal
/// names the copy and says how it is cleared, under every condition whatever it met first. With
/// the device of the copy's directory it removes the copy and its entry of the worktree list,
/// also where the worktree holds a link to another file system, which stands on the copy's own.
/// A copy that is gone already is no fault.
#[test]
fn a_copy_with_an_entry_of_another_device_is_refused_with_nothing_removed() {
    let (_base, top, mut copy, mut tree) = copied();
    std::os::unix::fs::symlink("/proc", tree.tree.path.join("link")).expect("a child's link");
    let environ = environ();
    let refused = |copy: &Made, tree: &Worktree| {
        let refused = removal(&top, &environ, copy, tree);
        assert_eq!(
            stands(&top, copy),
            ([true, true], 2),
            "the removal removed a file"
        );
        let reason = refused.expect_err("the copy is refused");
        let reason = reason.reason().to_string();
        let cleared = format!(
            ": the copy {} is kept with nothing removed: once no process of the run is left, nothing is mounted in the copy or in the directory that Git keeps for its worktree, the three are the directories that were made, and the worktree's `.git` and that directory's `gitdir` lead to each other, clear it with `git worktree remove --force --force {}` and the directory's removal",
            copy.path.display(),
            crate::shell::join([&crate::text::Text::from_os(tree.tree.path.as_os_str())])
        );
        let met = reason.strip_suffix(&cleared).map(str::to_owned);
        met.unwrap_or_else(|| panic!("{reason}"))
    };
    let mounted = device(Path::new("/proc"));
    let named = |path: &Path| format!("{} stands on another file system", path.display());
    let own = std::mem::replace(&mut copy.device, mounted);
    let met = refused(&copy, &tree);
    assert!(met.starts_with(&named(&copy.path)), "{met}");
    copy.device = own;
    let kept = tree.registration.get_mut().expect("Git's own directory");
    let own = std::mem::replace(&mut kept.device, mounted);
    let kept = kept.path.clone();
    let met = refused(&copy, &tree);
    assert!(met.starts_with(&named(&kept)), "{met}");
    assert!(kept.join("gitdir").is_file(), "the removal took a file");
    tree.registration.get_mut().expect("it is read").device = own;
    let unread = unread(&tree.tree.path);
    let met = refused(&copy, &tree);
    assert!(met.contains("cannot be read: File name too long"), "{met}");
    fs::remove_dir_all(unread).expect("the entry that cannot be read is taken away");
    removal(&top, &environ, &copy, &tree).expect("the copy is removed");
    assert_eq!((copy.path.exists(), stands(&top, &copy).1), (false, 1));
    removal(&top, &environ, &copy, &tree).expect("a copy that is gone is no fault");
}

/// A copy whose worktree's `.git` leads elsewhere than to the directory that Git keeps for it
/// stays, and Git's removal, which goes by that file, would take what it leads to. The refusal
/// names the file and the path that it holds, and no command: the case refuses a refusal that
/// says of such a copy how every other one is cleared, whose conditions all hold here. Nothing
/// of the copy is removed.
#[test]
fn a_copy_whose_file_leads_elsewhere_is_refused_with_no_command_that_removes_it() {
    let (base, top, copy, tree) = copied();
    let link = tree.tree.path.join(".git");
    let elsewhere = base.0.join("elsewhere");
    fs::write(&link, format!("gitdir: {}\n", elsewhere.display())).expect("it leads elsewhere");
    let refused = removal(&top, &environ(), &copy, &tree).expect_err("the copy stays");
    assert_eq!(stands(&top, &copy), ([true, true], 2), "a removal ran");
    assert_eq!(
        refused.reason().to_string(),
        format!(
            "{} no longer joins the worktree to the directory that Git keeps for it and names {elsewhere:?}: the copy {} is kept with nothing removed; find out who wrote that file ahead of any removal, since Git's removal of the worktree would take what the file leads to",
            link.display(),
            copy.path.display()
        )
    );
}

/// A copy is removed by the bytes of its path. The repository lists three copies, two of them
/// at names that are no text, and one of those two reads as the third where the byte that is no
/// UTF-8 is replaced. The removal takes the copy that it is given and leaves the one of that
/// other name, and the third copy's name, which no text can hold, does not make it fail.
#[test]
fn a_copy_is_removed_by_the_bytes_of_its_path() {
    let (base, top, ..) = copied();
    let environ = environ();
    let added = |name: &[u8]| {
        let copy = base.0.join(OsStr::from_bytes(name));
        let tree = copy.join("tree");
        fs::create_dir_all(&tree).expect("the copy's directories are made");
        let add = ["worktree", "add", "--quiet", "--detach"].map(OsStr::new);
        let add = [&add[..], &[tree.as_os_str()]].concat();
        let added = git_read(&top, &environ, &add).map_err(|refused| refused.to_string());
        assert!(matches!(added, Ok(Some(_))), "{added:?}");
        made([copy, tree])
    };
    let (copy, tree) = added(b"copy-\xff");
    let others = ["copy-\u{fffd}".as_bytes(), b"copy-\xfe"].map(added);
    removal(&top, &environ, &copy, &tree).expect("the copy is removed");
    let left = others.map(|(_, tree)| tree.tree.path.join(".git").is_file());
    assert_eq!((copy.path.exists(), left), (false, [true, true]));
}

/// Git's own directory for the copy's worktree is asked of behind every add that passed. Where
/// the worktree's `.git` file does not name it, the run does not know what Git's removal would
/// empty, and the copy stays. Where the file names it by a path from the worktree, that path is
/// gone with the worktree's name, and the directory is still asked of by its own: the copy stays
/// for the other device that is stated for it, though nothing stands at the worktree's name. A
/// worktree that Git itself moved to another path stays registered behind the removal, which
/// says so.
#[test]
fn the_directory_that_git_keeps_for_a_copy_is_asked_of_and_seen_to_go() {
    let (_base, top, copy, tree) = copied();
    let link = tree.tree.path.join(".git");
    let named = fs::read_to_string(&link).expect("the worktree's file reads");
    let environ = environ();
    let again = || Worktree::new(Made::at(tree.tree.path.clone()).expect("its status"));
    let refused = |tree: &Worktree| {
        let refused = removal(&top, &environ, &copy, tree).expect_err("the copy stays");
        refused.reason().to_string()
    };
    let unread = again();
    fs::write(&link, "gitdir: \n").expect("the file names nothing");
    assert!(unread.registered().is_err(), "no directory is named");
    let reason = refused(&unread);
    let unnamed = format!("{} cannot be read: ", link.display());
    assert!(reason.starts_with(&unnamed), "{reason}");
    assert_eq!(stands(&top, &copy), ([true, true], 2), "a file was removed");

    let own = Path::new(named.trim_start_matches("gitdir: ").trim_end());
    let beside = Path::new("../../top").join(own.strip_prefix(&top).expect("it is the top's"));
    fs::write(&link, format!("gitdir: {}\n", beside.display())).expect("the path is relative");
    let mut relative = again();
    let read = relative.registered().map(|kept| kept.path.clone());
    assert_eq!(
        read.map_err(|unread| unread.to_string()).as_deref(),
        Ok(own)
    );
    let aside = top.with_file_name("aside");
    fs::rename(&tree.tree.path, &aside).expect("the worktree moves");
    let kept = relative.registration.get_mut().expect("it is read");
    kept.device = device(Path::new("/proc"));
    let reason = refused(&relative);
    let mounted = format!("{} stands on another file system", own.display());
    assert!(reason.starts_with(&mounted), "{reason}");
    fs::rename(&aside, &tree.tree.path).expect("the worktree moves back");
    fs::write(&link, &named).expect("its file is as Git wrote it");

    let place = |path: &Path| {
        path.to_str()
            .expect("a path of the case is text")
            .to_owned()
    };
    let (from, to) = (place(&tree.tree.path), place(&aside));
    git(&top, &["worktree", "move", &from, &to]);
    let reason = refused(&tree);
    assert_eq!(
        reason,
        format!(
            "the directory {} that Git keeps for the scratch worktree stays",
            own.display()
        )
    );
    assert!(aside.join("planted").is_file(), "the removal took a file");
}

/// A copy is named by the lines of a run, and with it the command that clears it, so no copy is
/// made under a temporary directory whose path a line cannot hold: a tab there would read as a
/// blank inside the quoted path, and the command would name another directory.
#[test]
fn no_copy_stands_under_a_path_that_a_line_cannot_hold() {
    let Some(tmp) = Temporary::private("row-tab-") else {
        return;
    };
    let (_base, top, ..) = copied();
    let tabbed = tmp.0.join("a\tdirectory");
    fs::create_dir(&tabbed).expect("the directory is made");
    fs::set_permissions(&tabbed, fs::Permissions::from_mode(0o700)).expect("its mode is set");
    let mut environ = environ();
    crate::environ::set(&mut environ, "TMPDIR", tabbed.clone().into());
    let head = git(&top, &["rev-parse", "HEAD"]).stdout;
    let head = String::from_utf8(head).expect("a commit's id is text");
    let made = super::row_copy::Scratch::within(&top, &environ, head.trim(), |_| Ok(()));
    let reason = made.expect_err("no copy is made").reason().to_string();
    let opens = "no scratch copy: the path of the temporary directory is no UTF-8 or holds a control character";
    assert!(reason.starts_with(opens), "{reason}");
    assert_eq!(fs::read_dir(&tabbed).expect("it lists").count(), 0);
}

/// A copy stays behind a reading of the Cargo configuration only where the Cargo that read it, or
/// a process that held its output, can still run and write there: the refusal then names the copy.
/// A stand-in Cargo that fails leaves no copy, and its refusal says nothing of one; a stand-in
/// that ends ahead of a process that it started leaves the copy.
#[test]
fn a_copy_stays_only_behind_a_reading_that_can_still_run() {
    let Some(tmp) = Temporary::private("row-unread-") else {
        return;
    };
    let (_base, top, ..) = copied();
    let tools = Scratch::new("row-unread-tools");
    let cargo = tools.0.join("cargo");
    let mut path = tools.0.clone().into_os_string();
    path.push(":/usr/bin:/bin");
    let mut environ = environ();
    crate::environ::set(&mut environ, "TMPDIR", tmp.0.clone().into());
    crate::environ::set(&mut environ, "PATH", path);
    let head = git(&top, &["rev-parse", "HEAD"]).stdout;
    let head = String::from_utf8(head).expect("a commit's id is text");
    for (acts, why, stays) in [
        ("exit 7", "exited 7", 0),
        (
            "sleep 8 & exit 0",
            "did not end within 2 seconds; the scratch copy ",
            1,
        ),
    ] {
        fs::write(&cargo, format!("#!/bin/sh\n{acts}\n")).expect("it is written");
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).expect("it is executable");
        let limit = Duration::from_secs(2);
        let ended = super::row_copy::Scratch::within(&top, &environ, head.trim(), |copy| {
            copy.config(&environ, limit, "here", "that is open")
                .map(|_| ())
        });
        let reason = ended.expect_err("no table is read").reason().to_string();
        assert!(
            reason.starts_with("here: ") && reason.contains(why),
            "{reason}"
        );
        assert_eq!(reason.contains(" is kept"), stays == 1, "{reason}");
        let left = fs::read_dir(&tmp.0).expect("it lists").count();
        assert_eq!(left, stays, "{reason}");
    }
}

/// A copy is asked for its own identity directly behind the add, ahead of its first use. A program
/// that Git starts during the add can move the worktree and leave a link at its name to it, and the
/// comparison with the commit passes through the link: here a stand-in Git does so behind its add.
/// The work gets no copy, the refusal names the worktree, and the copy stays with what the link
/// leads to.
#[test]
fn a_copy_that_was_moved_during_its_add_is_handed_to_no_work() {
    let Some(tmp) = Temporary::private("row-moved-add-") else {
        return;
    };
    let (_base, top, ..) = copied();
    let tools = Scratch::new("row-moved-add-tools");
    let stand_in = tools.0.join("git");
    let acts = r#"#!/bin/sh
PATH=/usr/bin:/bin git "$@" || exit
case " $* " in
  *" worktree add "*)
    eval "place=\${$(($# - 1))}"
    mv "$place" "$place-aside" && ln -s "$place-aside" "$place" ;;
esac
"#;
    fs::write(&stand_in, acts).expect("it is written");
    fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).expect("it is executable");
    let mut path = tools.0.clone().into_os_string();
    path.push(":/usr/bin:/bin");
    let mut environ = environ();
    crate::environ::set(&mut environ, "TMPDIR", tmp.0.clone().into());
    crate::environ::set(&mut environ, "PATH", path);
    let head = git(&top, &["rev-parse", "HEAD"]).stdout;
    let head = String::from_utf8(head).expect("a commit's id is text");
    let mut used = false;
    let ended = super::row_copy::Scratch::within(&top, &environ, head.trim(), |_| {
        used = true;
        Ok(())
    });
    let reason = ended.expect_err("no copy stands").reason().to_string();
    assert!(!used, "the work ran in what the link leads to");
    let named = "/tree is not the directory that the run made there";
    assert!(reason.contains(named), "{reason}");
    let left = fs::read_dir(&tmp.0).expect("it lists").count();
    assert_eq!(left, 1, "the copy stays");
}

/// A copy holds each file of the judged commit also where the checkout that it is added from is
/// sparse. Git gives a new worktree the sparse patterns of the one that it is added from, and
/// the copy's add turns them off. The checkout leaves one file of the commit out, and the work
/// finds that file in its copy. The case refuses an add without the option, whose copy is
/// refused as one that differs from the commit at that file.
#[test]
fn a_copy_added_from_a_sparse_checkout_holds_each_file_of_the_commit() {
    let Some(tmp) = Temporary::private("row-sparse-") else {
        return;
    };
    let (_base, top, ..) = copied();
    for file in ["kept", "left-out"] {
        fs::write(top.join(file), "a file of the commit").expect("it is written");
    }
    let head = commit(&top, "two files");
    git(&top, &["sparse-checkout", "set", "--no-cone", "/kept"]);
    assert!(!top.join("left-out").exists(), "the checkout is sparse");
    let mut environ = environ();
    crate::environ::set(&mut environ, "TMPDIR", tmp.0.clone().into());
    let held = super::row_copy::Scratch::within(&top, &environ, &head, |copy| {
        Ok(copy.tree().join("left-out").is_file())
    });
    let held = held.map_err(|refused| refused.reason().to_string());
    assert_eq!(held, Ok(true));
}

/// A copy whose directories cannot be made leaves nothing of its own behind and takes nothing
/// that it did not make: where an entry stands at the worktree's name the refusal names the
/// scratch directory, which stays with that entry.
#[test]
fn a_copy_that_cannot_be_made_takes_nothing_that_it_did_not_make() {
    let scratch = Scratch::new("row-directories");
    let copy = scratch.0.join("copy");
    let theirs = copy.join("tree");
    fs::create_dir_all(&theirs).expect("another's directory stands at the name");
    let Err(refused) = directories(copy.clone()) else {
        panic!("the name is taken");
    };
    let reason = refused.reason().to_string();
    let stays = format!("; {} stays: ", copy.display());
    assert!(
        reason.starts_with("no scratch copy: ") && reason.contains(&stays),
        "{reason}"
    );
    assert!(theirs.is_dir(), "the refusal took another's directory");
    fs::remove_dir(&theirs).expect("that directory is taken away");
    let made = directories(copy.clone()).map_err(|refused| refused.reason().to_string());
    let made = made.expect("both directories are made");
    assert_eq!(made.map(|made| made.path), [copy, theirs]);
}

/// A run removes nothing by a name that leads to another entry than the directory it made
/// there. A child can move the copy's worktree, or the copy's own directory, and leave a link to
/// it or another directory at its name. Git's removal goes through a link at either name and
/// empties the directory that it leads to, which stands on the copy's device, and the recursive
/// one takes a directory that was put there. The removal refuses by that name, and the moved
/// directory with both files, what was put at its name and both worktrees are left.
#[test]
fn a_copy_that_was_moved_is_refused_with_nothing_removed() {
    for (moved, linked) in [
        ("copy/tree", true),
        ("copy/tree", false),
        ("copy", true),
        ("copy", false),
    ] {
        let (base, top, copy, tree) = copied();
        let [name, aside, put] = [moved, "aside", "put"].map(|name| base.0.join(name));
        fs::rename(&name, &aside).expect("the directory moves");
        match linked {
            true => std::os::unix::fs::symlink(&aside, &name),
            false => fs::create_dir(&name).and_then(|()| fs::write(name.join("theirs"), "")),
        }
        .expect("another entry is put at its name");
        let refused = removal(&top, &environ(), &copy, &tree);
        fs::rename(&name, &put).expect("that entry is moved away");
        let left = linked || put.join("theirs").is_file();
        fs::rename(&aside, &name).expect("the directory moves back");
        assert_eq!(
            (stands(&top, &copy), left),
            (([true, true], 2), true),
            "{moved}, {linked}: the removal removed a file"
        );
        let reason = refused.expect_err("the copy is refused");
        let reason = reason.reason().to_string();
        let named = format!("{} is not the directory that the run made", name.display());
        assert!(reason.contains(&named), "{reason}");
    }
}

/// A run whose copy's name leads to another file system behind its work ends refused, and that
/// file system keeps its files. A mount over the copy's directory needs a privilege that the
/// suite does not ask for, so the work itself moves the temporary directory aside and leaves at
/// its name a link to a directory below `/dev/shm`, which holds a directory of the copy's name
/// with one file. The removal goes by the device that the copy's making read: the case refuses
/// one that reads the device at the removal, where it is the other file system's, and a run that
/// passes over the refusal.
#[test]
fn a_run_whose_copy_leads_to_another_file_system_ends_refused_and_takes_no_file_there() {
    let Some(tmp) = Temporary::private("row-removal-tmp-") else {
        return;
    };
    let (base, top, ..) = copied();
    let (tmp, aside) = (&tmp.0, base.0.join("aside"));
    let other = make_temp_dir("row-removal-", Path::new("/dev/shm"));
    let other = Temporary(other.expect("a directory of another file system"));
    assert_ne!(device(&other.0), device(tmp), "/dev/shm is a mount");
    let mut environ = environ();
    crate::environ::set(&mut environ, "TMPDIR", tmp.clone().into());
    let head = git(&top, &["rev-parse", "HEAD"]).stdout;
    let head = String::from_utf8(head).expect("a commit's id is text");
    let ended = super::row_copy::Scratch::within(&top, &environ, head.trim(), |copy| {
        let tree = copy.tree();
        let scratch = tree.parent().and_then(Path::file_name);
        let kept = other.0.join(scratch.expect("the copy's name"));
        fs::create_dir(&kept).expect("a directory of the copy's name");
        fs::write(kept.join("kept"), "a file of another file system").expect("its file");
        fs::rename(tmp, &aside).expect("the temporary directory moves");
        std::os::unix::fs::symlink(&other.0, tmp).expect("a link is left at its name");
        Ok(kept.join("kept"))
    });
    let reason = ended.map_err(|refused| refused.reason().to_string());
    let left = fs::read_dir(&other.0).expect("the other directory lists");
    let left = left.filter(|entry| {
        let entry = entry.as_ref().expect("an entry reads");
        entry.path().join("kept").is_file()
    });
    assert_eq!(left.count(), 1, "the removal took a file: {reason:?}");
    let reason = reason.expect_err("the run is refused");
    assert!(reason.contains("stands on another file system"), "{reason}");
}

/// A mutant's old text is replaced where it starts at exactly one place of the file's text. An
/// old text that starts nowhere, at two places, at two places that overlap, or that is empty
/// gives the count of its places and no text.
#[test]
fn a_mutant_line_is_applied_where_its_old_text_stands_exactly_once() {
    let text = "let a = step(1);\nlet b = step(2);\n";
    assert_eq!(
        mutated(text, "step(2)", "step(3)").as_deref(),
        Ok("let a = step(1);\nlet b = step(3);\n")
    );
    assert_eq!(
        mutated(text, "step(1);\nlet b", "x").as_deref(),
        Ok("let a = x = step(2);\n")
    );
    assert_eq!(
        mutated("é = 1; ü = 2;", "ü = 2", "ü = 3").as_deref(),
        Ok("é = 1; ü = 3;")
    );
    for (text, old, count) in [
        (text, "step(4)", 0),
        (text, "step(", 2),
        (text, "", 0),
        ("", "", 0),
        ("", "a", 0),
        ("aaa", "aa", 2),
        ("abab ab", "ab", 3),
    ] {
        assert_eq!(mutated(text, old, "new"), Err(count), "{old:?} in {text:?}");
    }
}

/// One full commit: a link's target is judged against the commit's own entries, part by part
/// from the link's directory. A target is taken where it names a regular file or a directory
/// of the commit through directories of the commit alone, the top among them. It is refused
/// where it is absolute, where it passes above the top at any part, though it comes back
/// below, where it is empty, and where a part on its way or its end is no directory or
/// regular file of the commit: a path the commit lacks, another link, a file used as a
/// directory, and the repository's own directory.
#[test]
fn a_link_s_target_is_taken_only_as_a_file_or_a_directory_of_the_commit() {
    let set = |names: &[&str]| -> std::collections::HashSet<Vec<u8>> {
        names.iter().map(|name| name.as_bytes().to_vec()).collect()
    };
    // The commit holds `top.txt`, `a/b.txt`, `a/sub/c.txt` and the link `a/other`.
    let files = set(&["top.txt", "a/b.txt", "a/sub/c.txt"]);
    let directories = set(&["a", "a/sub"]);
    let judged = |link: &str, target: &str| {
        outside(link.as_bytes(), target.as_bytes(), &files, &directories)
    };
    for (link, target) in [
        ("a/l", "b.txt"),
        ("a/l", "./b.txt"),
        ("a/l", "sub"),
        ("a/l", "sub/"),
        ("a/l", "sub/c.txt"),
        ("a/l", "sub/../b.txt"),
        ("a/l", "../a//b.txt"),
        ("a/l", "../top.txt"),
        ("a/l", ".."),
        ("a/sub/l", "../../a/sub/./c.txt"),
        ("l", "a/sub/c.txt"),
        ("l", "."),
    ] {
        assert_eq!(judged(link, target), None, "{link} to {target}");
    }
    let unheld = Some("a path that it does not hold as a regular file or a directory");
    for (link, target, how) in [
        ("a/l", "/etc/hostname", Some("an absolute path")),
        ("a/l", "/", Some("an absolute path")),
        ("a/l", "../../outside", Some("a path that leaves the tree")),
        ("a/l", "../../a/b.txt", Some("a path that leaves the tree")),
        ("l", "..", Some("a path that leaves the tree")),
        ("l", "../top.txt", Some("a path that leaves the tree")),
        ("a/l", "", unheld),
        ("a/l", "missing.txt", unheld),
        ("a/l", "missing/b.txt", unheld),
        ("a/l", "other", unheld),
        ("a/l", "other/b.txt", unheld),
        ("a/l", "other/../b.txt", unheld),
        ("a/l", "b.txt/../b.txt", unheld),
        ("a/l", "../.git/config", unheld),
        ("a/l", "l", unheld),
    ] {
        assert_eq!(judged(link, target), how, "{link} to {target}");
    }
}

/// A set and empty `TMPDIR` names one directory on both sides, the shared root: the
/// environment's empty value reads as `/tmp`, and so does the empty path that the standard
/// library gives a process whose `TMPDIR` is set and empty. The two readings are held to
/// agree, so the check goes on to the directory itself: it returns the resolved `/tmp`, or
/// the reader's own refusal of that directory on a host whose `/tmp` it does not admit, and
/// in no case the refusal of two directories that differ. The case holds the guard of the
/// pre-push cases that store a signal in the record the reader reads.
#[test]
fn an_empty_temporary_directory_is_the_shared_root_on_both_sides() {
    let _unsignalled = crate::tools::pre_push_checks::unsignalled();
    let mut environ = Environ::new();
    crate::environ::set(&mut environ, "TMPDIR", std::ffi::OsString::new());
    let shared = crate::paths::realpath(Path::new("/tmp")).expect("the shared root resolves");
    match temporary(&environ, Path::new(""), &[]) {
        Ok(root) => assert_eq!(root, shared),
        Err(fault) => {
            let reason = fault.reason().to_string();
            let reader = "the temporary directory /tmp: the scratch directory ";
            assert!(reason.starts_with(reader), "{reason}");
        }
    }
}

/// The receipt is the one write: a run's own files stand under one temporary directory, which
/// the command checks ahead of its first file. The directory is the one that the command's
/// environment and its process both name, by its resolved path; two that differ are refused,
/// whichever of them stands inside a place that the command keeps closed. A directory inside
/// such a place is refused where both name it. A directory that its group or others can
/// write with no sticky bit is refused, and so is a directory of the caller's alone in one:
/// its own mode protects its files and not its name. With the sticky bit, under which an
/// entry is renamed by its owner alone, both pass. A scratch copy takes the directory by the
/// name it resolved to and no other.
///
/// The directories stand beside the test executable, in the build's own directory. Where the
/// reader refuses that directory itself, for a directory above it, the first check is
/// refused, and the case holds that refusal alone. The case holds the guard of the pre-push
/// cases that store a signal in the record the reader reads.
///
/// Each directory takes an explicit mode: a umask of 002 leaves a new directory writable by
/// its group, and the reader refuses a `TMPDIR` of that mode.
#[test]
fn a_run_s_temporary_directory_is_one_agreed_place_whose_name_no_other_user_can_replace() {
    let _unsignalled = crate::tools::pre_push_checks::unsignalled();
    let beside = std::env::current_exe().expect("the test executable's path");
    let beside = beside.parent().expect("the executable's directory");
    let base = make_temp_dir("row-root-", beside).expect("a directory beside it");
    let base = Temporary(base);
    let made = |name: &str, mode: u32| {
        let directory = base.0.join(name);
        fs::create_dir(&directory).expect("a directory is made");
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(&directory, mode).expect("its mode is set");
        directory
    };
    let named = |root: &Path| {
        let mut environ = Environ::new();
        crate::environ::set(&mut environ, "TMPDIR", root.into());
        environ
    };
    let checked = |environ: &Environ, process: &Path, closed: &[PathBuf]| {
        temporary(environ, process, closed).map_err(|fault| fault.reason().to_string())
    };
    let private = made("private", 0o700);
    let own = checked(&named(&private), &private, &[]);
    if let Err(reason) = &own {
        let named = format!(
            "the temporary directory {0}: the scratch directory {0} ",
            private.display()
        );
        assert!(reason.starts_with(&named), "{reason}");
        return;
    }
    assert_eq!(own, Ok(private.clone()));
    // A link to the directory names it: the directory returned is the resolved one, and a
    // scratch copy refuses the link's own name.
    let link = base.0.join("link");
    std::os::unix::fs::symlink(&private, &link).expect("the link is made");
    assert_eq!(checked(&named(&link), &private, &[]), Ok(private.clone()));
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let copied = super::row_copy::Scratch::within(&base.0, &named(&link), commit, |_| Ok(()));
    let reason = copied.expect_err("no copy under a link's name");
    let reason = reason.reason().to_string();
    assert!(
        reason.starts_with("no scratch copy: the temporary directory ")
            && reason.contains(" is not the directory it resolves to, "),
        "{reason}"
    );
    // Two directories, and an environment that names none beside a process that names one.
    let differ = "the command's environment names the temporary directory ";
    let other = made("other", 0o700);
    let closed = made("closed", 0o700);
    let inside = made("closed/tmp", 0o700);
    let places = [closed.clone()];
    for (supplied, process) in [(&private, &other), (&inside, &private), (&private, &inside)] {
        let refused = checked(&named(supplied), process, &places).expect_err("two directories");
        assert!(refused.starts_with(differ), "{refused}");
    }
    let refused = checked(&Environ::new(), &private, &[]).expect_err("two directories");
    assert!(refused.starts_with(differ), "{refused}");
    let refused = checked(&named(&inside), &inside, &places).expect_err("a closed place");
    let within = format!(
        "the temporary directory {} stands inside {}: ",
        inside.display(),
        closed.display()
    );
    assert!(refused.starts_with(&within), "{refused}");
    assert_eq!(checked(&named(&inside), &inside, &[]), Ok(inside));
    // A directory that every user can write, and one of the caller's alone inside it.
    let open = made("open", 0o777);
    let below = made("open/tmp", 0o700);
    for (mode, passes) in [
        (0o777, false),
        (0o720, false),
        (0o702, false),
        (0o1777, true),
    ] {
        fs::set_permissions(&open, fs::Permissions::from_mode(mode)).expect("its mode is set");
        for root in [&open, &below] {
            let found = checked(&named(root), root, &[]);
            let replaceable = format!(
                "the temporary directory {0}: the scratch directory {0} is ",
                root.display()
            );
            let shared = "is writable by its group or by other users and has no sticky bit";
            let open = open.display().to_string();
            match (passes, found) {
                (true, found) => assert_eq!(found.as_ref(), Ok(root), "mode {mode:o}"),
                (false, Err(reason)) => assert!(
                    reason.starts_with(&replaceable)
                        && reason.contains(&open)
                        && reason.contains(shared),
                    "{reason}"
                ),
                (false, Ok(root)) => panic!("mode {mode:o}: {} passed", root.display()),
            }
        }
    }
}
