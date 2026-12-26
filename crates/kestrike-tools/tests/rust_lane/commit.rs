//! The tests check whether the run's evidence belongs to a single commit.

use std::fs;
use std::path::{Path, PathBuf};

use crate::pre_push_checks::push::{Run, top};

use super::fixture::git;
use super::suite::body;
use super::{Lane, made};

const SCRIPT: &str = "scripts/rust-lane.sh";
const IDENTITY: [&str; 4] = [
    "-c",
    "user.name=lane",
    "-c",
    "user.email=lane@example.invalid",
];

const HEAD_OF: &str = "set -Eeuo pipefail\nexport EVIDENCE=$PWD/evidence\nLAUNCHER=$PWD/scripts/tool.sh LANE_COMMIT= LOCK_PATH=\n\
    fail() { printf 'failed: %s\\n' \"$1\"; exit 1; }\ndeadline() { shift; \"$@\"; }\n";

fn cut(names: &[&str]) -> String {
    let script = fs::read_to_string(top().join(SCRIPT)).expect("the lane script reads");
    let one = |name: &&str| format!("{name}() {{{}\n}}\n", body(&script, name));
    format!("{HEAD_OF}{}", names.iter().map(one).collect::<String>())
}

fn program(between: &str) -> String {
    let functions = cut(&["commit_changes", "commit_record", "commit_check"]);
    format!("{functions}commit_record\n{between}\ncommit_check\n")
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
    started(lane, start, &program(between), &[])
}

fn started(lane: &Lane, start: &Path, program: &str, variables: &[(&str, &str)]) -> Run {
    let mut command = lane.command("bash");
    command.args(["-c", program]).current_dir(start);
    command.envs(variables.iter().copied());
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
    assert_eq!(
        (step.code, step.stdout.as_str(), step.stderr.as_str()),
        (Some(0), "", ""),
        "{step:?}"
    );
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

    for (name, between, names, why) in [
        (
            "unborn-later",
            "git update-ref -d HEAD",
            "no commit",
            "git status shows A  .gitignore",
        ),
        (
            "unread-index",
            "echo torn > .git/index",
            "",
            "Git cannot read the checkout's status or index",
        ),
    ] {
        let root = checkout(&lane, name);
        let started = git(&lane, &root, &["rev-parse", "HEAD"]);
        let step = ran(&lane, &root, between);
        let names = if names.is_empty() { &started } else { names };
        let reason = format!(
            "failed: the checkout left the commit the lane started on, {started}: HEAD names {names}, and {why}; the run's evidence is of no one commit\n"
        );
        assert_eq!(
            (step.code, step.stdout.as_str()),
            (Some(1), reason.as_str()),
            "{name}"
        );
    }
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
    let above = lane.dir().to_str().expect("the scratch path is UTF-8");
    let unrecorded = |shows: &str, start: &Path, between: &str, why: &str| {
        stale(start);
        let ceiling = [("GIT_CEILING_DIRECTORIES", above)];
        let step = started(&lane, start, &program(between), &ceiling);
        let said = format!(
            "the lane writes no commit.txt, so verify-receipts row judges no stored run of this evidence: {why}\n"
        );
        assert_eq!(
            (step.code, step.stdout.as_str(), step.stderr.as_str()),
            (Some(0), "", said.as_str()),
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
        "git status shows  M tracked.txt",
    );

    let torn = checkout(&lane, "torn");
    fs::write(torn.join(".git/index"), "torn\n").expect("an index Git cannot read");
    unrecorded(
        "an index that Git cannot read",
        &torn,
        ":",
        "Git cannot read the checkout's status or index",
    );

    let below = checkout(&lane, "below").join("part");
    made(&below);
    made(&below.join("evidence"));
    unrecorded(
        "a start below a repository's top",
        &below,
        ":",
        "the lane starts below the top of its repository",
    );

    let bare = lane.dir().join("no-repository");
    made(&bare);
    made(&bare.join("evidence"));
    unrecorded(
        "a start in no repository",
        &bare,
        ":",
        "Git reads no repository at the lane's start",
    );

    let unborn = lane.dir().join("unborn");
    made(&unborn);
    made(&unborn.join("evidence"));
    git(&lane, &unborn, &["init", "-q", "-b", "main", "--template="]);
    unrecorded(
        "a repository with no commit",
        &unborn,
        ":",
        "HEAD names no commit",
    );
}

#[test]
fn a_trace_of_git_on_standard_error_fails_no_check_of_an_unchanged_checkout() {
    let lane = Lane::new();
    let root = checkout(&lane, "traced");
    let head = git(&lane, &root, &["rev-parse", "HEAD"]);
    let step = started(&lane, &root, &program(":"), &[("GIT_TRACE", "1")]);
    assert_eq!((step.code, step.stdout.as_str()), (Some(0), ""), "{step:?}");
    assert_eq!(record(&root), Some(format!("{head}\n")));
}

#[test]
fn a_change_that_the_index_hides_from_git_s_status_records_no_commit_and_fails_the_check() {
    let lane = Lane::new();
    let hide = "git update-index --assume-unchanged tracked.txt && echo hidden >> tracked.txt";
    let shown = |root: &Path| {
        let words = ["status", "--porcelain", "--untracked-files=no"];
        assert_eq!(
            git(&lane, root, &words),
            "",
            "Git's status shows the change"
        );
    };
    let hidden = checkout(&lane, "hidden");
    let step = started(&lane, &hidden, &format!("{hide}\n{}", program(":")), &[]);
    assert_eq!((step.code, step.stdout.as_str()), (Some(0), ""), "{step:?}");
    assert_eq!(record(&hidden), None);
    shown(&hidden);

    let later = checkout(&lane, "hidden-later");
    let started_on = git(&lane, &later, &["rev-parse", "HEAD"]);
    let step = ran(&lane, &later, hide);
    let reason = format!(
        "failed: the checkout left the commit the lane started on, {started_on}: HEAD names {started_on}, and the index marks an entry as other than a plain tracked file, h tracked.txt; the run's evidence is of no one commit\n"
    );
    assert_eq!(
        (step.code, step.stdout.as_str()),
        (Some(1), reason.as_str())
    );
    shown(&later);
}

#[test]
fn a_start_removes_the_verdict_files_of_an_earlier_run_and_keeps_every_other_file() {
    let lane = Lane::new();
    let earlier = ["receipt.json", "exit.txt", "run.txt"];
    let seeded = |root: &Path| {
        for name in earlier.iter().chain(&["toolchains.txt"]) {
            fs::write(root.join("evidence").join(name), "an earlier run\n").expect("a file");
        }
    };
    let left = |root: &Path| {
        let mut names: Vec<String> = fs::read_dir(root.join("evidence"))
            .expect("the evidence lists")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    };
    let recorded = checkout(&lane, "again");
    seeded(&recorded);
    let step = ran(&lane, &recorded, ":");
    assert_eq!(step.code, Some(0), "{step:?}");
    assert_eq!(left(&recorded), ["commit.txt", "toolchains.txt"]);
    let unrecorded = checkout(&lane, "again-edited");
    fs::write(unrecorded.join("tracked.txt"), "changed\n").expect("a tracked change");
    seeded(&unrecorded);
    let step = ran(&lane, &unrecorded, ":");
    assert_eq!(step.code, Some(0), "{step:?}");
    assert_eq!(left(&unrecorded), ["toolchains.txt"]);
}

#[test]
fn a_commit_record_that_a_repository_tracks_is_left_with_its_bytes() {
    let lane = Lane::new();
    let root = checkout(&lane, "tracked-record");
    fs::write(root.join(".gitignore"), "").expect("the ignore rule goes");
    fs::write(root.join("evidence/commit.txt"), "a tracked file\n").expect("a tracked file");
    git(&lane, &root, &["add", "-A"]);
    git(
        &lane,
        &root,
        &[
            "commit",
            "-q",
            "-m",
            "the evidence directory holds a tracked file",
        ],
    );
    fs::write(root.join("evidence/commit.txt"), "an edit of the user\n").expect("an edit");
    let step = ran(&lane, &root, ":");
    let reason = "failed: a repository tracks commit.txt of the evidence directory ";
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(step.stdout.starts_with(reason), "{step:?}");
    assert_eq!(record(&root).as_deref(), Some("an edit of the user\n"));
}

const TOOL: &str = "#!/bin/bash\ncase \"$1 ${2-}\" in\n  \"lane-read tlc-prefix\") echo 0123456789abcdef-0123456789abcdef ;;\n  \
    \"json-field \"*) if [ \"${3-}\" = workers ]; then echo 1; else echo a reason; fi ;;\n  \
    \"select-tests run\") echo selected >> \"$EVIDENCE/selector-ran\"; echo '{\"credited\": false}' ;;\n  \
    \"tla-check \"*) eval \"${AT_CHECK-:}\" ;;\n  \
    \"judge-tlc judge\") echo judged >> \"$EVIDENCE/judge-ran\"; eval \"${AT_JUDGE-:}\" ;;\nesac\n";

fn tooled(lane: &Lane, name: &str) -> PathBuf {
    let root = checkout(lane, name);
    made(&root.join("scripts"));
    fs::write(root.join("scripts/tool.sh"), TOOL).expect("the stand-in launcher");
    let entry = root.join("home/.cache/kestrike-tlc/0123456789abcdef-0123456789abcdef");
    fs::create_dir_all(entry.join("jdk/bin")).expect("the cache entry");
    fs::write(entry.join("tla2tools.jar"), "a jar\n").expect("the jar");
    root
}

fn moving() -> String {
    format!(
        "git {} commit -q --allow-empty -m moved",
        IDENTITY.join(" ")
    )
}

#[test]
fn a_checkout_that_moves_during_a_failing_suite_leaves_no_report_of_it() {
    let lane = Lane::new();
    let functions = cut(&["commit_changes", "commit_record", "commit_check", "judge"]);
    let program = format!(
        "{functions}commit_record\nRUN=(bash -c \"$SUITE\")\njudge 1m --cfg loom --module m\ncommit_check\n"
    );
    let exists = |root: &Path, name: &str| root.join("evidence").join(name).exists();
    let unmoved = tooled(&lane, "suite-fails");
    let step = started(&lane, &unmoved, &program, &[("SUITE", "exit 101")]);
    assert_eq!(step.code, Some(0), "{step:?}");
    assert!(exists(&unmoved, "report.json") && exists(&unmoved, "selector-ran"));
    let moved = tooled(&lane, "suite-fails-and-moves");
    let suite = format!("{}; exit 101", moving());
    let step = started(&lane, &moved, &program, &[("SUITE", &suite)]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let reason = "failed: the checkout left the commit the lane started on, ";
    assert!(step.stdout.contains(reason), "{step:?}");
    assert!(!exists(&moved, "report.json") && !exists(&moved, "selector-ran"));
    let exit = fs::read_to_string(moved.join("evidence/exit.txt")).expect("the suite's exit");
    assert_eq!(exit, "101\n");
}

#[test]
fn the_tlc_lane_records_its_end_behind_its_checks_of_the_checkout() {
    let lane = Lane::new();
    let functions = cut(&[
        "commit_changes",
        "commit_record",
        "commit_check",
        "lock_check",
        "step",
        "tlc_prefix",
        "tlc_tools",
        "tlc",
    ]);
    let program = format!("{functions}HOME=$PWD/home TLC_MEASURED_SECONDS=30\ntlc pr\n");
    let exists = |root: &Path, name: &str| root.join("evidence").join(name).exists();
    let end = |root: &Path| fs::read_to_string(root.join("evidence/exit.txt")).ok();
    let clean = tooled(&lane, "tlc-clean");
    let head = git(&lane, &clean, &["rev-parse", "HEAD"]);
    let step = started(&lane, &clean, &program, &[]);
    assert_eq!(step.code, Some(0), "{step:?}");
    assert_eq!(record(&clean), Some(format!("{head}\n")));
    assert!(exists(&clean, "judge-ran"));
    assert_eq!(end(&clean).as_deref(), Some("0\n"));
    let reason = "failed: the checkout left the commit the lane started on, ";
    let ahead = tooled(&lane, "tlc-moves-ahead-of-the-judge");
    let step = started(&lane, &ahead, &program, &[("AT_CHECK", &moving())]);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(step.stdout.contains(reason), "{step:?}");
    assert!(
        !exists(&ahead, "judge-ran"),
        "the judge ran over a moved checkout"
    );
    assert_eq!(end(&ahead), None);
    let behind = tooled(&lane, "tlc-moves-during-the-judge");
    let step = started(&lane, &behind, &program, &[("AT_JUDGE", &moving())]);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(step.stdout.contains(reason), "{step:?}");
    assert!(exists(&behind, "judge-ran"));
    assert_eq!(
        end(&behind),
        None,
        "the lane recorded its end ahead of its checks"
    );
}
