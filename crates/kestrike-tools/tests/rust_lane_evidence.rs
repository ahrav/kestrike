#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};

use crate::pre_push_checks::push::{Run, top, which};
use crate::restart::executable;
use crate::rust_lane::Lane;

const SCRIPT: &str = "scripts/rust-lane.sh";

const IDENTITY: [&str; 8] = [
    "-c",
    "user.name=case",
    "-c",
    "user.email=case@example.invalid",
    "-c",
    "commit.gpgsign=false",
    "-c",
    "core.hooksPath=",
];

fn git(lane: &Lane, root: &Path, words: &[&str]) -> String {
    let mut command = lane.command(which("git"));
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(name);
        }
    }
    crate::git_support::unmaintained(&mut command)
        .args(IDENTITY)
        .args(words)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", lane.path("git-config"))
        .current_dir(root);
    let ended = lane.run(command);
    assert_eq!(ended.code, Some(0), "{words:?}: {}", ended.stderr);
    ended.stdout.trim().to_owned()
}

/// Each requested branch points to the returned commit.
fn repository(lane: &Lane, branches: &[&str]) -> (PathBuf, String) {
    let root = lane.path("repository");
    fs::create_dir(&root).expect("the repository's directory is made");
    git(lane, &root, &["init", "--quiet", "--template="]);
    git(
        lane,
        &root,
        &["commit", "--quiet", "--allow-empty", "-m", "first"],
    );
    for branch in branches {
        git(lane, &root, &["branch", branch]);
    }
    let commit = git(lane, &root, &["rev-parse", "HEAD"]);
    (root, commit)
}

fn entries(directory: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| entry.expect("an entry reads").file_name())
        .collect();
    names.sort();
    names
}

fn lane_at(lane: &Lane, words: &[&str], evidence: &Path) -> Run {
    executable(&lane.bin().join("curl"), "#!/bin/bash\nexit 22\n");
    let mut command = lane.lane(top(), &top().join(SCRIPT), words);
    command
        .env("EVIDENCE", evidence)
        .env("HOME", lane.path("home"))
        .envs(crate::rust_lane::tool::homes());
    lane.run(command)
}

fn shown(step: &Run) -> String {
    format!("stdout:\n{}\nstderr:\n{}", step.stdout, step.stderr)
}

/// At `refs/heads`, the `tlc` record `exit.txt` and the `genmc` record `failure.txt` are branch
/// names. Each lane exits 2 before its first removal, and each branch keeps its ref and commit.
#[test]
fn a_lane_at_the_branches_of_a_repository_ends_ahead_of_its_first_removal() {
    for (words, branch) in [
        (&["tlc", "pr"][..], "exit.txt"),
        (&["genmc", "pr"][..], "failure.txt"),
    ] {
        let lane = Lane::new();
        let (root, commit) = repository(&lane, &[branch, "report.json"]);
        let heads = root.join(".git/refs/heads");
        let before = entries(&heads);
        let step = lane_at(&lane, words, &heads);
        let row = format!("{words:?}: {}", shown(&step));
        assert_eq!(step.code, Some(2), "{row}");
        let refusal = format!(
            "{}: a lane writes and removes its records under EVIDENCE, and {} stands in a \
             directory named .git\n",
            words[0],
            heads.display()
        );
        assert_eq!(step.stderr, refusal, "{row}");
        assert_eq!(entries(&heads), before, "{row}");
        for name in [branch, "report.json"] {
            let stored = fs::read_to_string(heads.join(name)).expect("the loose ref reads");
            assert_eq!(stored, format!("{commit}\n"), "{name}: {row}");
            let read = git(&lane, &root, &["rev-parse", "--verify", name]);
            assert_eq!(read, commit, "{name}: {row}");
        }
    }
}
