//! The tests check whether the run's evidence belongs to a single commit.

use std::fs;
use std::path::{Path, PathBuf};

use crate::pre_push_checks::push::{Run, top};

use super::suite::body;
use super::{Lane, made};

const SCRIPT: &str = "scripts/rust-lane.sh";
const IDENTITY: [&str; 4] = [
    "-c",
    "user.name=lane",
    "-c",
    "user.email=lane@example.invalid",
];

fn program(between: &str) -> String {
    let script = fs::read_to_string(top().join(SCRIPT)).expect("the lane script reads");
    let cut = |name: &str| format!("{name}() {{{}\n}}\n", body(&script, name));
    format!(
        "set -Eeuo pipefail\nEVIDENCE=$PWD/evidence LAUNCHER=$PWD/scripts/tool.sh LANE_COMMIT=\n\
         fail() {{ printf 'failed: %s\\n' \"$1\"; exit 1; }}\n{}{}commit_record\n{between}\ncommit_check\n",
        cut("commit_record"),
        cut("commit_check")
    )
}

fn git(lane: &Lane, root: &Path, words: &[&str]) -> String {
    let mut command = lane.command("git");
    command.arg("-C").arg(root).args(IDENTITY).args(words);
    let ran = lane.run(command);
    assert_eq!(ran.code, Some(0), "git {words:?}: {ran:?}");
    ran.stdout.trim().to_owned()
}

fn checkout(lane: &Lane, name: &str) -> PathBuf {
    let root = lane.dir().join(name);
    made(&root);
    made(&root.join("evidence"));
    git(lane, &root, &["init", "-q", "-b", "main", "--template="]);
    fs::write(root.join("tracked.txt"), "tracked\n").expect("the tracked file is written");
    fs::write(root.join(".gitignore"), "evidence/\n").expect("the ignore rule is written");
    git(lane, &root, &["add", "-A"]);
    git(lane, &root, &["commit", "-q", "-m", "the lane's commit"]);
    root
}

fn ran(lane: &Lane, start: &Path, between: &str) -> Run {
    let mut command = lane.command("bash");
    command.args(["-c", &program(between)]).current_dir(start);
    lane.run(command)
}

fn record(start: &Path) -> Option<String> {
    fs::read_to_string(start.join("evidence/commit.txt")).ok()
}

#[test]
fn a_lane_in_a_checkout_at_one_commit_records_that_commit_and_passes_its_check() {
    let lane = Lane::new();
    let root = checkout(&lane, "clean");
    let head = git(&lane, &root, &["rev-parse", "HEAD"]);
    assert_eq!(head.len(), 40, "{head}");
    fs::write(
        root.join("evidence/commit.txt"),
        "an earlier run's record\n",
    )
    .expect("a record");
    let step = ran(&lane, &root, ":");
    assert_eq!((step.code, step.stdout.as_str()), (Some(0), ""), "{step:?}");
    assert_eq!(record(&root), Some(format!("{head}\n")));
}

#[test]
fn a_head_that_moves_or_a_tracked_file_that_changes_during_the_lane_fails_its_check() {
    let lane = Lane::new();
    let moved = checkout(&lane, "moved");
    let started = git(&lane, &moved, &["rev-parse", "HEAD"]);
    let commit = format!(
        "git {} commit -q --allow-empty -m moved",
        IDENTITY.join(" ")
    );
    let step = ran(&lane, &moved, &commit);
    let head = git(&lane, &moved, &["rev-parse", "HEAD"]);
    assert_ne!(started, head);
    let reason = format!(
        "failed: the checkout left the commit the lane started on, {started}: HEAD names {head}; the run's evidence is of no one commit\n"
    );
    assert_eq!(
        (step.code, step.stdout.as_str()),
        (Some(1), reason.as_str())
    );
    assert_eq!(record(&moved), Some(format!("{started}\n")));

    let changed = checkout(&lane, "changed");
    let started = git(&lane, &changed, &["rev-parse", "HEAD"]);
    let step = ran(&lane, &changed, "echo changed >> tracked.txt");
    let reason = format!(
        "failed: the checkout left the commit the lane started on, {started}: HEAD names {started}, and git status shows  M tracked.txt; the run's evidence is of no one commit\n"
    );
    assert_eq!(
        (step.code, step.stdout.as_str()),
        (Some(1), reason.as_str())
    );
}

#[test]
fn a_start_that_is_no_checkout_at_one_commit_records_none_and_removes_an_earlier_record() {
    let lane = Lane::new();
    let stale = |start: &Path| {
        fs::write(
            start.join("evidence/commit.txt"),
            "an earlier run's record\n",
        )
        .expect("a record");
    };
    let unrecorded = |shows: &str, start: &Path, between: &str| {
        stale(start);
        let step = ran(&lane, start, between);
        assert_eq!(
            (step.code, step.stdout.as_str()),
            (Some(0), ""),
            "{shows}: {step:?}"
        );
        assert_eq!(record(start), None, "{shows}");
    };
    let dirty = checkout(&lane, "dirty");
    fs::write(dirty.join("tracked.txt"), "changed\n").expect("a tracked change");
    unrecorded(
        "a tracked change at the start",
        &dirty,
        "echo again >> tracked.txt",
    );

    let below = checkout(&lane, "below").join("part");
    made(&below);
    made(&below.join("evidence"));
    unrecorded("a start below a repository's top", &below, ":");

    let unborn = lane.dir().join("unborn");
    made(&unborn);
    made(&unborn.join("evidence"));
    git(&lane, &unborn, &["init", "-q", "-b", "main", "--template="]);
    unrecorded("a repository with no commit", &unborn, ":");
}
