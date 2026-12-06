//! Successive pushes that hold the row lock use the same worktree path. If that path already holds
//! a worktree, the push runs its checks at a generated path.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::chaos_checks::HOST_STOP_CASES;
use super::push::{Fixture, Tool, directory, finished};
use super::row_place::{INPUT, ROW_TREE, entries, own, real, row};

/// The stand-in `cargo` runs this text in the worktree: it logs the top entries and the row's input,
/// then leaves an untracked file and one the tip's `.gitignore` names.
const PROBE: &str = "{ LC_ALL=C ls -A; cat scripts/host-stop-fixtures/operator.json; } \
                     >> \"$STUB_LOG.tree\"; : > untracked; : > ignored";

const TOP: [&str; 6] = [
    ".git",
    "Cargo.lock",
    "Cargo.toml",
    "crates",
    "scripts",
    "verification",
];

pub(super) fn row_tree(fx: &Fixture) -> PathBuf {
    real(&own(fx).join(ROW_TREE))
}

/// The line of a push of `head` that found `tree` at the row's name, as the tool spells the path.
pub(super) fn left_line(tree: &Path, head: &str) -> String {
    format!(
        "pre-push: {}: an earlier push left the worktree {tree}, or Git still lists it, so this \
         tip's checks run in a worktree of a drawn name, where a Cargo row compiles the tools crate \
         whole; once no process of that push runs, remove it with git worktree remove --force \
         --force -- {tree}, and where Git answers that it cannot, delete that directory and run the \
         command again",
        &head[..12],
        tree = tree.display()
    )
}

/// `tree` names the worktree where the stand-in `cargo` ran. `drawn` checks that the worktree sat in
/// the row worktree's parent directory under a generated name distinct from the row's, and that the
/// path no longer exists.
pub(super) fn drawn(tree: &str, fx: &Fixture) {
    let tree = Path::new(tree);
    assert_eq!(tree.parent(), row_tree(fx).parent());
    let name = tree.file_name().expect("the worktree has a name");
    let name = name.to_string_lossy();
    assert!(name.starts_with("kestrike-pre-push-"), "{name}");
    assert_eq!(name.len(), "kestrike-pre-push-".len() + 8, "{name}");
    assert!(!tree.exists(), "{name} is removed");
}

pub(super) fn said(stderr: &str) -> Vec<&str> {
    stderr
        .lines()
        .filter(|line| line.contains("an earlier push left"))
        .collect()
}

#[test]
fn two_pushes_one_behind_the_other_run_the_row_at_one_path_each_on_its_own_tip_s_files() {
    let mut fx = Fixture::new();
    fx.set("STUB_IN_TREE", PROBE);
    let held = fx.commit(&[
        (HOST_STOP_CASES, ""),
        (".gitignore", "ignored\n"),
        ("gone", "\n"),
    ]);
    let first = fx.commit(&[(INPUT, "{\"tip\": 1}\n")]);
    fx.git(&["rm", "-q", "gone"]);
    let second = fx.commit(&[(INPUT, "{\"tip\": 2}\n")]);
    for (tip, base) in [(&first, &held), (&second, &first)] {
        let run = fx.push(&[(tip, base)]);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(said(&run.stderr), Vec::<&str>::new());
    }
    let tree = row_tree(&fx).display().to_string();
    assert_eq!(fx.cargo_dirs(), [tree.clone(), tree]);
    let mut seen = vec![TOP[0], ".gitignore"];
    seen.extend(&TOP[1..4]);
    seen.extend(["gone", TOP[4], TOP[5], "{\"tip\": 1}", TOP[0], ".gitignore"]);
    seen.extend(&TOP[1..]);
    seen.push("{\"tip\": 2}");
    assert_eq!(fx.lines(".tree"), seen);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn a_directory_at_the_row_s_name_that_a_process_stands_in_is_left_as_it_is() {
    let mut fx = Fixture::new();
    fx.set("STUB_IN_TREE", PROBE);
    let (held, head) = row(&fx);
    for dir in ["target", "target/tools"] {
        directory(&fx.top.join(dir), 0o755);
    }
    directory(&own(&fx), 0o700);
    let left = own(&fx).join(ROW_TREE);
    directory(&left, 0o700);
    fs::write(left.join("held"), "held\n").expect("the file is written");
    let before = fs::metadata(&left).expect("the directory reads");
    let holder = Command::new("/bin/sh")
        .args(["-c", "exec 3< held && { read line; cat <&3; }"])
        .current_dir(&left)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the holder starts");
    let holder = Tool::from(holder);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(said(&run.stderr), [left_line(&left, &head)]);
    let dirs = fx.cargo_dirs();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    drawn(&dirs[0], &fx);
    let mut seen = TOP.to_vec();
    seen.push("{}");
    assert_eq!(fx.lines(".tree"), seen);
    assert_eq!(entries(&own(&fx)), [ROW_TREE]);
    assert_eq!(entries(&left), ["held"]);
    let after = fs::metadata(&left).expect("the directory reads");
    assert_eq!(
        (after.mtime(), after.mtime_nsec(), after.ino()),
        (before.mtime(), before.mtime_nsec(), before.ino())
    );
    let held = finished(holder);
    assert_eq!((held.code, held.stdout.as_str()), (Some(0), "held\n"));
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn a_worktree_that_git_still_lists_at_the_row_s_name_stays_listed_and_the_push_draws_a_name() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let left = own(&fx).join(ROW_TREE);
    let path = left.to_str().expect("the scratch path is UTF-8");
    fx.git(&["worktree", "add", "-q", "--detach", path, &held]);
    fs::remove_dir_all(&left).expect("the worktree's directory is removed");
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(said(&run.stderr), [left_line(&left, &head)]);
    let dirs = fx.cargo_dirs();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    drawn(&dirs[0], &fx);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 2, "Git still lists the worktree");
    fx.git(&["worktree", "remove", "--force", "--force", "--", path]);
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(said(&run.stderr), Vec::<&str>::new());
    assert_eq!(fx.cargo_dirs(), [row_tree(&fx).display().to_string()]);
}
