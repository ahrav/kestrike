//! The scratch copy's unit cases: the one-line change of a mutant, the end of a run behind its
//! copy's removal, the removal's stop at an entry of another device, a Git directory as Git
//! names it, the judgment of a link's target against
//! the commit's entries, and the check of the one temporary directory under which a run makes
//! its own files; and the guard of a temporary
//! directory that a case of the row command makes for itself.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::row_copy::{closing, git_path, mutated, outside, removal, temporary};
use super::row_receipt::refusal;
use crate::environ::Environ;
use crate::measurement_frame::tracked_tree::{environ, git, output};
use crate::paths::tests::Scratch;
use crate::temp_dir::make_temp_dir;
use crate::tools::pre_push_checks::crossed;

/// A directory that a case of the row command made with `make_temp_dir` at a place of its own
/// choosing, the directory beside the test executable among them, as the temporary directory
/// of a run's scratch copies. The guard holds the path it was given and removes that
/// directory with what it holds when it is dropped; a removal that fails is passed over. A
/// case that makes its directory so keeps its own branch for a place that another user can
/// write, where the command refuses a copy: the crate's scratch helper refuses such a parent
/// itself, ahead of the case.
pub(super) struct Temporary(pub(super) PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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

/// A run removes its scratch copy on the copy's own file system alone. A mount needs a
/// privilege that the suite does not ask for, so the case states another device than the copy's
/// in the place of a mounted entry's: that of `/proc`. The removal then refuses by the name of
/// an entry and removes nothing: the file that stands in the worktree, the one beside it and
/// both worktrees of the repository are left, so no removal ran ahead of the comparison. With
/// the device of the copy's directory it removes the copy and its entry of the worktree list,
/// also where the worktree holds an empty directory that nobody may list.
#[test]
fn a_copy_with_an_entry_of_another_device_is_refused_with_nothing_removed() {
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
    let author = [
        "-c",
        "user.name=row",
        "-c",
        "user.email=row@example.invalid",
    ];
    let commit = ["commit", "--quiet", "--allow-empty", "-m", "a commit"];
    git(&top, &["init", "--quiet"]);
    git(&top, &[&author[..], &commit].concat());
    git(&top, &["worktree", "add", "--quiet", "--detach", place]);
    let planted = [tree.join("planted"), copy.join("planted")];
    for file in &planted {
        fs::write(file, "a file of a child").expect("a child's file is written");
    }
    let closed = tree.join("closed");
    fs::create_dir(&closed).expect("a child's directory is made");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("its mode is set");
    let device = |path: &Path| fs::metadata(path).expect("the directory's status").dev();
    let worktrees = || {
        let listed = git(&top, &["worktree", "list", "--porcelain"]).stdout;
        String::from_utf8_lossy(&listed)
            .matches("worktree ")
            .count()
    };
    let environ = environ();
    let refused = removal(&top, &environ, &copy, device(Path::new("/proc")));
    let left = planted.each_ref().map(|file| file.is_file());
    assert_eq!(
        (left, worktrees()),
        ([true, true], 2),
        "the removal removed a file"
    );
    let reason = refused.expect_err("an entry of another device is refused");
    let reason = reason.reason().to_string();
    let named = format!("{} stands on another file system", copy.display());
    assert!(reason.contains(&named), "{reason}");
    removal(&top, &environ, &copy, device(&copy)).expect("the copy is removed");
    assert_eq!((copy.exists(), worktrees()), (false, 1));
}

/// The reading ahead of a removal goes below the copy's directory: a file system mounted there
/// is found though the directory itself stands on the stated device. `/dev` holds such mounts
/// on a Linux host, its `pts` among them, and is read and not removed. The entry that the
/// reading names stands below `/dev` on another device. The case refuses a reading of the
/// directory's own device alone, which the case above passes.
#[test]
fn the_reading_ahead_of_a_removal_finds_a_file_system_mounted_below_the_directory() {
    let device = |path: &Path| fs::symlink_metadata(path).expect("an entry's status").dev();
    let directory = Path::new("/dev");
    let own = device(directory);
    assert_ne!(device(&directory.join("pts")), own, "/dev/pts is a mount");
    let found = crossed(directory, own).map_err(|unread| unread.to_string());
    let found = found.expect("the reading ends").expect("it finds a mount");
    assert!(found.starts_with(directory), "{}", found.display());
    assert_ne!(device(&found), own, "{}", found.display());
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
