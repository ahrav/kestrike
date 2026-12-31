#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input};
use crate::scan_research_artifacts::Repo;

const NOTE: &str = "docs/note.md";

const RECORD: &str = include_str!("activation_records/fixtures/full.json");

const RECORD_PATH: &str = "{record}";

fn reference() -> String {
    ["The plan stands in ", "#", "12.\n"].concat()
}

fn started(repo: &Repo, top: &Path, cwd: &Path, tool: &str, args: &[&str]) -> Run {
    started_in(repo, top, cwd, tool, args, &[])
}

fn started_in(
    repo: &Repo,
    top: &Path,
    cwd: &Path,
    tool: &str,
    args: &[&str],
    set: &[(&str, &OsStr)],
) -> Run {
    let mut command = repo.command(BINARY);
    command.arg(top).arg(tool).args(args).current_dir(cwd);
    command.envs(set.iter().copied());
    for (name, _) in std::env::vars_os() {
        let name_bytes = name.as_bytes();
        if name_bytes.starts_with(b"CARGO_") || name_bytes.ends_with(b"RUSTFLAGS") {
            command.env_remove(&name);
        }
    }
    command.env("TMPDIR", &repo.temp);
    finished(spawn_with_input(&mut command, ""))
}

const LEGS: [&str; 14] = [
    "--package",
    "demo",
    "--target",
    "lib",
    "--test",
    "one",
    "--expect",
    "text",
    "--carry",
    "Cargo.toml",
    "--base",
    "HEAD",
    "--head",
    "HEAD",
];

fn refused_in_a_copy(label: &str, lead: &str, starts: &[(&str, &[&str])]) {
    let repo = Repo::new(label);
    repo.commit(&[("docs/a.md", "one\n")]);
    repo.commit(&[("docs/a.md", "two\n")]);
    let copy = repo.repo.join("copy");
    fs::create_dir_all(copy.join("docs")).expect("the copy is made");
    fs::write(copy.join(NOTE), reference()).expect("the note is written");
    let record = repo.temp.join("record.json");
    fs::write(&record, RECORD).expect("the record is written");
    let record = record.to_str().expect("a UTF-8 scratch path");
    let level = repo.repo.canonicalize().expect("the repository resolves");
    let refusal = format!(
        "{lead}{} is not the top level of its repository, {}\n",
        copy.display(),
        level.display()
    );
    let mut passed = Vec::new();
    for (tool, args) in starts {
        for cwd in [copy.clone(), copy.join("docs")] {
            let args: Vec<&str> = args
                .iter()
                .map(|word| if *word == RECORD_PATH { record } else { word })
                .collect();
            let run = started(&repo, &copy, &cwd, tool, &args);
            let found = (run.code, run.stdout, run.stderr);
            if found != (Some(2), String::new(), refusal.clone()) {
                passed.push(format!("{tool} {args:?} in {}: {found:?}", cwd.display()));
            }
        }
    }
    assert!(passed.is_empty(), "{}", passed.join("\n"));
    for written in [repo.repo.join("target"), copy.join("target")] {
        assert!(!written.exists(), "{}", written.display());
    }
}

#[test]
fn tracker_references_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let tool = "tracker-references";
    let starts: [(&str, &[&str]); 2] = [(tool, &["--commit", "HEAD"]), (tool, &["--staged"])];
    refused_in_a_copy("top-level-tracker", "tracker-references: ", &starts);
}

#[test]
fn no_python_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let tool = "no-python";
    let starts: [(&str, &[&str]); 2] = [(tool, &["--commit", "HEAD"]), (tool, &["--staged"])];
    refused_in_a_copy("top-level-no-python", "no-python: ", &starts);
}

#[test]
fn scan_research_artifacts_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let starts: [(&str, &[&str]); 1] = [("scan-research-artifacts", &["--head", "HEAD"])];
    refused_in_a_copy("top-level-artifacts", "scan-research-artifacts: ", &starts);
}

#[test]
fn scan_weakened_tests_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let starts: [(&str, &[&str]); 1] = [("scan-weakened-tests", &["--base", "HEAD~2"])];
    refused_in_a_copy("top-level-weakened", "scan-weakened-tests: ", &starts);
}

#[test]
fn scan_document_figures_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let starts: [(&str, &[&str]); 1] = [("scan-document-figures", &["--base", "HEAD~2"])];
    refused_in_a_copy("top-level-figures", "scan-document-figures: ", &starts);
}

#[test]
fn mutants_diff_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let starts: [(&str, &[&str]); 1] = [("mutants-diff", &["--base", "HEAD", "--head", "HEAD"])];
    refused_in_a_copy("top-level-mutants", "mutants rejected: ", &starts);
}

#[test]
fn red_green_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let starts: [(&str, &[&str]); 1] = [("red-green", &LEGS)];
    refused_in_a_copy("top-level-red-green", "red-green rejected: ", &starts);
}

#[test]
fn plant_runner_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let run: [(&str, &[&str]); 1] = [("plant-runner", &[])];
    refused_in_a_copy("top-level-plants", "plant-runner rejected: ", &run);
}

#[test]
fn plant_runner_judge_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let judged = [
        "judge",
        "--score=score.json",
        "--work=work",
        "--runner-exit=0",
        "--workers=1",
    ];
    let judge: [(&str, &[&str]); 1] = [("plant-runner", &judged)];
    refused_in_a_copy("top-level-plants-judge", "plant-runner judge: ", &judge);
}

#[test]
fn activation_records_refuses_a_top_with_no_git_entry_below_another_repository_s_top() {
    let tool = "activation-records";
    let strict = ["check", "--record", RECORD_PATH, "--commit", "HEAD"];
    let partial = [&strict[..], &["--partial"]].concat();
    let lead = "activation-records: the runbook is unread: ";
    let from_the_copy: [(&str, &[&str]); 2] = [(tool, &strict), (tool, &partial)];
    refused_in_a_copy("top-level-activation", lead, &from_the_copy);
}

#[test]
fn a_start_in_the_top_s_own_repository_or_outside_the_top_reads_the_repository_git_finds() {
    let repo = Repo::new("top-level-stays");
    repo.commit(&[(NOTE, reference().as_str())]);
    let top = repo.repo.clone();
    let linked = repo.temp.join("linked");
    let path = linked.to_str().expect("a UTF-8 scratch path");
    repo.git(&["worktree", "add", "-q", "--detach", path, "HEAD"]);
    let link = repo.temp.join("link");
    symlink(&top, &link).expect("the link is made");
    let outside = repo.temp.join("outside");
    fs::create_dir(&outside).expect("the directory is made");
    for (top, cwd) in [
        (top.clone(), top.clone()),
        (top.clone(), top.join("docs")),
        (linked.clone(), linked.clone()),
        (linked.clone(), linked.join("docs")),
        (link.clone(), link.clone()),
        (link.clone(), link.join("docs")),
        (outside.clone(), top.clone()),
        (outside, top.join("docs")),
    ] {
        let place = format!("{} in {}", top.display(), cwd.display());
        let found = started(
            &repo,
            &top,
            &cwd,
            "tracker-references",
            &["--commit", "HEAD"],
        );
        assert_eq!(found.code, Some(1), "{place}: {}", found.stderr);
        assert!(found.stdout.starts_with("docs/note.md:1: "), "{place}");
        let scanned = started(
            &repo,
            &top,
            &cwd,
            "scan-research-artifacts",
            &["--head", "HEAD"],
        );
        assert_eq!(
            (
                scanned.code,
                scanned.stdout.as_str(),
                scanned.stderr.as_str()
            ),
            (Some(0), "", ""),
            "{place}"
        );
    }
}

fn git_at(repo: &Repo, at: &Path, args: &[&str]) {
    let done = repo.command("git").current_dir(at).args(args).output();
    let done = done.expect("git starts");
    let said = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "git {args:?}: {said}");
}

fn noted(repo: &Repo, at: &Path) {
    fs::create_dir_all(at.join("docs")).expect("the directory is made");
    git_at(repo, at, &["init", "-q", "-b", "main", "--template="]);
    fs::write(at.join(NOTE), reference()).expect("the note is written");
    git_at(repo, at, &["add", "--", NOTE]);
    git_at(repo, at, &["commit", "-q", "-m", "note"]);
}

fn finds_the_note(run: &Run, place: &str) {
    assert_eq!(run.code, Some(1), "{place}: {}", run.stderr);
    assert!(run.stdout.starts_with("docs/note.md:1: "), "{place}");
}

#[test]
fn a_repository_of_its_own_below_a_copy_with_no_git_entry_is_the_one_read() {
    let repo = Repo::new("top-level-nested");
    let copy = repo.repo.join("copy");
    let nested = copy.join("nested");
    noted(&repo, &nested);
    for cwd in [nested.clone(), nested.join("docs")] {
        let found = started(
            &repo,
            &copy,
            &cwd,
            "tracker-references",
            &["--commit", "HEAD"],
        );
        finds_the_note(&found, &cwd.display().to_string());
    }
}

#[test]
fn a_relative_git_dir_is_read_from_the_working_directory() {
    let repo = Repo::new("top-level-git-dir");
    repo.commit(&[(NOTE, reference().as_str())]);
    assert!(!repo.temp.join(".git").exists());
    let set = [
        ("GIT_DIR", OsStr::new("../.git")),
        ("GIT_WORK_TREE", OsStr::new("..")),
    ];
    let found = started_in(
        &repo,
        &repo.repo,
        &repo.repo.join("docs"),
        "tracker-references",
        &["--commit", "HEAD"],
        &set,
    );
    finds_the_note(&found, "docs");
}

#[test]
fn a_copy_that_the_repository_above_names_as_its_work_tree_is_read_by_no_tool() {
    let repo = Repo::new("top-level-work-tree");
    repo.commit(&[(NOTE, reference().as_str())]);
    repo.commit(&[("docs/a.md", "two\n")]);
    let copy = repo.repo.join("copy");
    fs::create_dir_all(copy.join("docs")).expect("the copy is made");
    let record = repo.temp.join("record.json");
    fs::write(&record, RECORD).expect("the record is written");
    let record = record.to_str().expect("a UTF-8 scratch path");
    let path = copy.to_str().expect("a UTF-8 scratch path");
    repo.git(&["config", "core.worktree", path]);
    let judged = [
        "judge",
        "--score=score.json",
        "--work=work",
        "--runner-exit=0",
        "--workers=1",
    ];
    let unfound = "fatal: not a git repository";
    let runners: [(&str, &[&str], &str); 4] = [
        (
            "mutants-diff",
            &["--base", "HEAD", "--head", "HEAD"],
            "mutants rejected: git rev-parse --show-toplevel: fatal: not a git repository",
        ),
        (
            "red-green",
            &LEGS,
            "red-green rejected: the invoking directory is not in a Git checkout\n",
        ),
        (
            "plant-runner",
            &[],
            "plant-runner rejected: the invoking directory is outside a Git checkout\n",
        ),
        (
            "plant-runner",
            &judged,
            "plant-runner judge: the invoking directory is outside a Git checkout\n",
        ),
    ];
    let scanners: [(&str, &[&str]); 5] = [
        ("tracker-references", &["--commit", "HEAD"]),
        ("no-python", &["--commit", "HEAD"]),
        ("scan-research-artifacts", &["--head", "HEAD"]),
        ("scan-weakened-tests", &["--base", "HEAD~1"]),
        (
            "activation-records",
            &["check", "--record", record, "--commit", "HEAD"],
        ),
    ];
    for cwd in [copy.clone(), copy.join("docs")] {
        for (tool, args, lead) in runners {
            let run = started(&repo, &copy, &cwd, tool, args);
            assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""), "{tool}");
            assert!(
                run.stderr.starts_with(lead),
                "{tool} {args:?}: {}",
                run.stderr
            );
        }
        for (tool, args) in scanners {
            let run = started(&repo, &copy, &cwd, tool, args);
            assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""), "{tool}");
            assert!(run.stderr.contains(unfound), "{tool}: {}", run.stderr);
        }
    }
    for written in [repo.repo.join("target"), copy.join("target")] {
        assert!(!written.exists(), "{}", written.display());
    }
}

#[test]
fn a_copy_named_as_a_work_tree_below_a_directory_with_a_colon_is_refused() {
    let repo = Repo::new("top-level-colon");
    let outer = repo.temp.join("a:b").join("outer");
    noted(&repo, &outer);
    let copy = outer.join("copy");
    fs::create_dir_all(&copy).expect("the copy is made");
    let path = copy.to_str().expect("a UTF-8 scratch path");
    git_at(&repo, &outer, &["config", "core.worktree", path]);
    let run = started(
        &repo,
        &copy,
        &copy,
        "tracker-references",
        &["--commit", "HEAD"],
    );
    refused_with_no_ceiling(&run, &outer, &copy);
}

fn refused_with_no_ceiling(run: &Run, above: &Path, copy: &Path) {
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr
    );
    let lead = format!("tracker-references: {} holds a colon, so ", above.display());
    let end = format!(
        ", and no directory from {} up to it holds a .git entry\n",
        copy.display()
    );
    assert!(
        run.stderr.starts_with(&lead) && run.stderr.ends_with(&end),
        "{}",
        run.stderr
    );
}

#[test]
fn a_copy_in_a_bare_repository_below_a_directory_with_a_colon_is_refused() {
    let repo = Repo::new("top-level-bare");
    let source = repo.temp.join("source");
    noted(&repo, &source);
    let bare = repo.temp.join("a:b").join("bare");
    let path = bare.to_str().expect("a UTF-8 scratch path");
    let cloned = ["clone", "-q", "--bare", "--template=", ".", path];
    git_at(&repo, &source, &cloned);
    let copy = bare.join("copy");
    fs::create_dir_all(&copy).expect("the copy is made");
    let run = started(
        &repo,
        &copy,
        &copy,
        "tracker-references",
        &["--commit", "HEAD"],
    );
    refused_with_no_ceiling(&run, &bare, &copy);
}

fn host_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH is set");
    let found = std::env::split_paths(&path).map(|entry| entry.join("git"));
    found
        .into_iter()
        .find(|candidate| candidate.is_file())
        .expect("git stands on PATH")
}

#[test]
fn a_git_entry_lost_behind_the_first_read_leaves_no_verdict_on_the_repository_above() {
    let repo = Repo::new("top-level-lost");
    repo.commit(&[(NOTE, reference().as_str())]);
    let inner = repo.repo.join("inner");
    repo.git(&["clone", "-q", ".", "inner"]);
    let stand = repo.temp.join("stand");
    fs::create_dir(&stand).expect("the directory is made");
    let body = "#!/bin/sh\n\"$REAL_GIT\" \"$@\"\ncode=$?\n\
                if [ -d \"$INNER/.git\" ]; then mv \"$INNER/.git\" \"$AWAY\"; fi\nexit $code\n";
    let stand_in = stand.join("git");
    crate::stand_in::executable(&stand_in, body);
    let mut path = stand.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").expect("PATH is set"));
    let (real, away) = (host_git(), repo.temp.join("away"));
    let set = [
        ("PATH", path.as_os_str()),
        ("REAL_GIT", real.as_os_str()),
        ("INNER", inner.as_os_str()),
        ("AWAY", away.as_os_str()),
    ];
    let args = ["--commit", "HEAD"];
    let run = started_in(&repo, &inner, &inner, "tracker-references", &args, &set);
    assert!(away.is_dir(), "the entry was moved behind the first read");
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("fatal: not a git repository"),
        "{}",
        run.stderr
    );
}
