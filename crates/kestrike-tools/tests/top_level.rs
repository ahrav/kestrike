#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;

use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input};
use crate::scan_research_artifacts::Repo;

const NOTE: &str = "docs/note.md";

const RECORD: &str = include_str!("activation_records/fixtures/full.json");

const RECORD_PATH: &str = "{record}";

fn reference() -> String {
    ["The plan stands in ", "#", "12.\n"].concat()
}

fn started(repo: &Repo, top: &Path, cwd: &Path, tool: &str, args: &[&str]) -> Run {
    let mut command = repo.command(BINARY);
    command.arg(top).arg(tool).args(args).current_dir(cwd);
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
