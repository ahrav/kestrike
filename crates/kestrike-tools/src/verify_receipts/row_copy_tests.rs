//! The scratch copy's unit cases: the one-line change of a mutant, the end of a run behind its
//! copy's removal, and a Git directory as Git names it; and the guard of a temporary
//! directory that a case of the row command makes for itself.

use std::fs;
use std::path::PathBuf;

use super::row_copy::{closing, git_path, mutated};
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
