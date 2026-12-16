//! The workspace arm's unit cases: a child of the arm in a scratch copy, and the arm's recipe
//! against the hosted workflow: the steps the arm runs in a scratch copy are the steps of the
//! workflow's `workspace` job, under the job's count of Cargo's jobs.

use std::fs;
use std::path::Path;

use super::super::admit::WORKFLOW;
use super::super::row_copy::Scratch;
use super::{JOBS, RECIPE, child};
use crate::environ;
use crate::measurement_frame::tracked_tree::{self, commit, repository};
use crate::paths::tests::Scratch as Directory;

/// A scratch copy of a commit that the repository lacks is refused ahead of its directory, and
/// a child that cannot start in a copy is a refusal that names the child; the copy's removal
/// then leaves the temporary directory empty and the repository with its one worktree.
#[test]
fn a_child_that_cannot_start_is_refused_by_name_and_the_copy_is_removed() {
    let repository = repository("row-child", &[("a.txt", b"a\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let scratch = Directory::new("row-child-tmp");
    let mut environ = tracked_tree::environ();
    environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
    let held = || {
        fs::read_dir(&scratch.0)
            .expect("the directory lists")
            .count()
    };
    let absent = "0123456789abcdef0123456789abcdef01234567";
    let refused = Scratch::new(top, &environ, absent).err().expect("no copy");
    let reason = refused.reason().to_string();
    assert!(
        reason.starts_with("no scratch copy: git lists no tree of "),
        "{reason}"
    );
    assert_eq!(held(), 0, "a refused copy leaves no directory");
    let copy = Scratch::new(top, &environ, &head).expect("a scratch copy");
    assert_eq!(held(), 1);
    let program = copy.beside("no-such-program");
    let ended = child(&copy, "step", &[program.as_os_str()], &environ);
    let refused = ended.err().expect("a child that cannot start");
    let reason = refused.reason().to_string();
    assert!(reason.starts_with("step did not run: "), "{reason}");
    copy.close().expect("the copy is removed");
    assert_eq!(held(), 0, "a closed copy leaves no directory");
    let listed = tracked_tree::git(top, &["worktree", "list", "--porcelain"]).stdout;
    let listed = String::from_utf8_lossy(&listed)
        .matches("worktree ")
        .count();
    assert_eq!(listed, 1, "a closed copy leaves no worktree");
}

/// The `workspace` job of the hosted workflow runs the lane under its limit and Cargo's job
/// count, then the lane's summary, then the receipt step, in that order, and the arm's recipe
/// holds the first two word for word.
#[test]
fn the_recipe_is_the_workspace_job_s_steps_ahead_of_its_receipt_step() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = fs::read_to_string(top.join(WORKFLOW)).expect("the hosted workflow reads");
    let (_, job) = workflow
        .split_once("\n  workspace:\n")
        .expect("the workflow holds the workspace job");
    let job = job.split("\n  campaigns:\n").next().unwrap_or_default();
    let words: Vec<&str> = job.split_whitespace().collect();
    let words = words.join(" ");
    let jobs = format!("env: {}: \"{}\" run: >- {}", JOBS.0, JOBS.1, RECIPE[0]);
    let summary = RECIPE[1].strip_prefix("exec ").expect("the summary step");
    let receipt =
        "run: bash scripts/tool.sh verify-receipts credit --job workspace --evidence evidence";
    let mut rest = words.as_str();
    for step in [jobs.as_str(), &format!("run: {summary}"), receipt] {
        let (_, behind) = rest
            .split_once(step)
            .unwrap_or_else(|| panic!("the workspace job holds, in order: {step}"));
        rest = behind;
    }
}
