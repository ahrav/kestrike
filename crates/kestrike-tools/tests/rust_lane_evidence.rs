#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::symlink;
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

const LEAD: &str = "a lane writes and removes its records under EVIDENCE";

#[test]
fn a_lane_ends_at_a_git_directory_behind_a_link_and_at_one_under_a_tree_it_removes() {
    let lane = Lane::new();
    let (root, commit) = repository(&lane, &["failure.txt"]);
    let alias = lane.path("alias");
    symlink(root.join(".git"), &alias).expect("the link is made");
    let heads = alias.join("refs/heads");
    let step = lane_at(&lane, &["verus"], &heads);
    assert_eq!(step.code, Some(2), "{}", shown(&step));
    let refusal = format!(
        "verus: {LEAD}, and {} stands in a directory named .git\n",
        heads.display()
    );
    assert_eq!(step.stderr, refusal, "{}", shown(&step));
    let read = git(&lane, &root, &["rev-parse", "--verify", "failure.txt"]);
    assert_eq!(read, commit, "{}", shown(&step));

    let held = lane.path("held");
    let planted = held.join("tlc/states/planted");
    fs::create_dir_all(&planted).expect("the tree is made");
    git(
        &lane,
        &planted,
        &["init", "--quiet", "--bare", "--template="],
    );
    let before = entries(&planted);
    let step = lane_at(&lane, &["tlc", "pr"], &held);
    assert_eq!(step.code, Some(2), "{}", shown(&step));
    let refusal = format!(
        "tlc: {LEAD}, and {}/tlc holds the Git directory {}\n",
        held.display(),
        planted.display()
    );
    assert_eq!(step.stderr, refusal, "{}", shown(&step));
    assert_eq!(entries(&planted), before, "{}", shown(&step));
}

#[test]
fn a_lane_writes_through_no_link_at_its_summary_or_at_a_step_s_log() {
    let lane = Lane::new();
    let outside = lane.path("outside.txt");
    let held = lane.path("held");
    fs::create_dir(&held).expect("the evidence directory is made");
    fs::write(&outside, "kept\n").expect("the link's target is written");
    symlink(&outside, held.join("summary.md")).expect("the link is made");
    executable(&lane.bin().join("curl"), "#!/bin/bash\nexit 22\n");
    let mut command = lane.lane(top(), &top().join(SCRIPT), &["verus"]);
    command
        .env("EVIDENCE", &held)
        .env("HOME", lane.path("home"))
        .envs(crate::rust_lane::tool::homes())
        .env_remove("GITHUB_STEP_SUMMARY");
    let step = lane.run(command);
    assert_eq!(step.code, Some(2), "{}", shown(&step));
    let refusal = format!(
        "verus: {LEAD}, and {}/summary.md is a symbolic link\n",
        held.display()
    );
    assert_eq!(step.stderr, refusal, "{}", shown(&step));
    assert_eq!(
        fs::read_to_string(&outside).expect("the target reads"),
        "kept\n"
    );

    fs::remove_file(held.join("summary.md")).expect("the link is removed");
    symlink(&outside, held.join("tlctools.txt")).expect("the link is made");
    let step = lane_at(&lane, &["tlctools"], &held);
    assert_eq!(step.code, Some(1), "{}", shown(&step));
    let unshown = "tlctools: tlctools.txt in the evidence is a link or a file this step did not \
                   create; the lane prints none of its lines\n";
    assert!(step.stdout.contains(unshown), "{}", shown(&step));
    assert_eq!(
        fs::read_to_string(&outside).expect("the target reads"),
        "kept\n"
    );
    let failure = fs::read_to_string(held.join("failure.txt")).expect("the failure reads");
    assert_eq!(
        failure,
        "tlctools failed; see tlctools.txt in the evidence\n"
    );
}

fn summarized(lane: &Lane, evidence: &Path, summary: Option<&Path>) -> Run {
    let mut command = lane.lane(top(), &top().join(SCRIPT), &["summary", "verus"]);
    command
        .env("EVIDENCE", evidence)
        .env("HOME", lane.path("home"))
        .envs(crate::rust_lane::tool::homes());
    match summary {
        Some(path) => command.env("GITHUB_STEP_SUMMARY", path),
        None => command.env_remove("GITHUB_STEP_SUMMARY"),
    };
    lane.run(command)
}

#[test]
fn a_summary_ends_at_a_linked_summary_under_each_spelling_and_in_a_git_directory() {
    let lane = Lane::new();
    let outside = lane.path("outside.txt");
    let held = lane.path("held");
    fs::create_dir(&held).expect("the evidence directory is made");
    fs::write(&outside, "kept\n").expect("the link's target is written");
    symlink(&outside, held.join("summary.md")).expect("the link is made");
    let refusal = format!(
        "summary: {LEAD}, and {}/summary.md is a symbolic link\n",
        held.display()
    );
    let mut refused = lane.lane(top(), &top().join(SCRIPT), &["verus"]);
    refused
        .env("EVIDENCE", &held)
        .env("HOME", lane.path("home"))
        .envs(crate::rust_lane::tool::homes())
        .env_remove("GITHUB_STEP_SUMMARY");
    let step = lane.run(refused);
    assert_eq!(step.code, Some(2), "{}", shown(&step));
    let spelled = held.join("./summary.md");
    for summary in [None, Some(spelled.as_path())] {
        let step = summarized(&lane, &held, summary);
        assert_eq!(step.code, Some(2), "{summary:?}: {}", shown(&step));
        assert_eq!(step.stderr, refusal, "{summary:?}: {}", shown(&step));
        assert_eq!(step.stdout, "", "{summary:?}");
        let text = fs::read_to_string(&outside).expect("the target reads");
        assert_eq!(text, "kept\n", "{summary:?}");
    }
    let (root, _) = repository(&lane, &["failure.txt"]);
    let heads = root.join(".git/refs/heads");
    let before = entries(&heads);
    let step = summarized(&lane, &heads, None);
    assert_eq!(step.code, Some(2), "{}", shown(&step));
    assert_eq!(entries(&heads), before, "{}", shown(&step));
}

#[test]
fn a_fuzz_lane_ends_at_a_link_left_at_its_seeds_or_its_artifacts() {
    for name in ["seeds", "artifacts"] {
        let lane = Lane::new();
        let (held, outside) = (lane.path("held"), lane.path("outside"));
        fs::create_dir(&held).expect("the evidence directory is made");
        fs::create_dir(&outside).expect("the link's target is made");
        symlink(&outside, held.join(name)).expect("the link is made");
        let step = lane_at(&lane, &["fuzz-smoke"], &held);
        assert_eq!(step.code, Some(2), "{name}: {}", shown(&step));
        let refusal = format!(
            "fuzz-smoke: {LEAD}, and {}/{name} is a symbolic link\n",
            held.display()
        );
        assert_eq!(step.stderr, refusal, "{name}: {}", shown(&step));
        assert_eq!(
            entries(&outside),
            Vec::<std::ffi::OsString>::new(),
            "{name}"
        );
    }
}

#[test]
fn each_tree_a_lane_removes_under_its_evidence_is_removed_on_one_file_system() {
    let script = fs::read_to_string(top().join(SCRIPT)).expect("the lane script reads");
    let removals: Vec<&str> = script
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("rm -rf ") && line.contains("EVIDENCE"))
        .chain(
            script
                .lines()
                .map(str::trim_start)
                .filter(|line| line.starts_with("rm -rf ") && line.contains("_reports")),
        )
        .collect();
    assert_eq!(removals.len(), 5, "{removals:?}");
    let mut kept_at_a_mount = 0;
    for line in removals {
        assert!(line.starts_with("rm -rf --one-file-system "), "{line}");
        if line.ends_with("\"$EVIDENCE/tlc\"") {
            assert!(script.contains("mountpoint -q -- \"$EVIDENCE/tlc\""));
        } else {
            assert!(
                line.starts_with("rm -rf --one-file-system --preserve-root=all "),
                "{line}"
            );
            kept_at_a_mount += 1;
        }
    }
    assert_eq!(kept_at_a_mount, 4);
}

#[test]
fn the_word_s_git_children_write_no_trace_to_a_file_the_caller_names() {
    let lane = Lane::new();
    let (root, _) = repository(&lane, &[]);
    fs::write(root.join("tracked.txt"), "tracked\n").expect("a file of the repository is written");
    git(&lane, &root, &["add", "tracked.txt"]);
    let held = root.join("held");
    let started = lane.path("git-started");
    executable(
        &lane.bin().join("git"),
        "#!/bin/bash\n: > \"$STARTED\"\nPATH=${PATH#*:} exec git \"$@\"\n",
    );
    let traces = [
        ("GIT_TRACE", lane.path("trace.txt")),
        ("GIT_TRACE2_EVENT", lane.path("events.txt")),
    ];
    let mut command = lane.command("bash");
    command
        .arg(top().join("scripts/tool.sh"))
        .args(["lane-read", "evidence", "lane"])
        .arg(&held)
        .current_dir(top())
        .env("STARTED", &started)
        .envs(crate::rust_lane::tool::homes());
    for (name, file) in &traces {
        fs::write(file, "").expect("the trace file is made");
        command.env(name, file);
    }
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", shown(&step));
    assert!(
        started.exists(),
        "the word started no Git: {}",
        shown(&step)
    );
    for (name, file) in &traces {
        let traced = fs::read_to_string(file).expect("the trace file reads");
        assert_eq!(traced, "", "{name}: {}", shown(&step));
    }
}
