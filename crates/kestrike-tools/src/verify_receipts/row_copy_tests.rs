//! The scratch copy's unit cases: the one-line change of a mutant, the end of a run behind its
//! copy's removal, a Git directory as Git names it, and the judgment of a link's target against
//! the commit's entries; and the guard of a temporary
//! directory that a case of the row command makes for itself.

use std::fs;
use std::path::PathBuf;

use super::row_copy::{closing, git_path, mutated, outside};
use super::row_receipt::refusal;
use crate::measurement_frame::tracked_tree::{environ, output};
use crate::paths::tests::Scratch;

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
