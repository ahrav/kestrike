//! The command's exit and both streams, from starts of the built binary in a repository the case
//! writes.

use kestrike_tools::tools::python_rise::ROWS;

use super::history::{granted, row, started, stood_in};
use std::fs::File;
use std::process::Stdio;

use crate::pre_push_checks::push::{BINARY, Tool, finished, spawn_with_input};
use crate::scan_research_artifacts::Repo;

const FILE: &str = "scripts/a.py";
const USAGE: &str = "usage: python-rise [-h] --base BASE [--head HEAD]\n";

fn held(name: &str) -> (Repo, String) {
    let repo = granted(name);
    let base = repo.commit(&[(FILE, "one\ntwo\nthree\n"), (row(FILE).as_str(), "3\n")]);
    (repo, base)
}

#[test]
fn a_range_that_passes_exits_0_with_one_line_on_standard_output() {
    let (repo, base) = held("passes");
    repo.commit(&[(FILE, "one\nthree\n")]);
    let head = repo.commit(&[("crates/demo/src/lib.rs", "// one\n")]);
    let run = started(&repo, &["--base", &base]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            Some(0),
            format!("python-rise: {base}..{head}: 2 commits read, 1 Python file changed\n")
                .as_str(),
            ""
        ),
        "the head is HEAD where the command names none"
    );
    let one = started(&repo, &["--base", "HEAD~1", "--head", &head]);
    assert_eq!(
        (one.code, one.stderr.as_str()),
        (Some(0), ""),
        "{}",
        one.stdout
    );
    assert!(
        one.stdout.ends_with(&format!(
            "..{head}: 1 commit read, 0 Python files changed\n"
        )),
        "{}",
        one.stdout
    );
}

#[test]
fn a_range_with_faults_exits_1_with_one_line_a_fault_on_standard_error() {
    let (repo, base) = held("faults");
    let first = repo.commit(&[("scripts/new.py", "a = 1\n")]);
    let second = repo.commit(&[(FILE, "one\n2\n2b\nthree\n")]);
    let third = repo.commit(&[
        (FILE, "one\n2\n2b\n2c\nthree\n"),
        (row(FILE).as_str(), "5\n"),
    ]);
    let run = started(&repo, &["--base", &base, "--head", &third]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            Some(1),
            "",
            format!(
                "python-rise: {first} scripts/new.py: +1 -0 lines: the commit adds the file\n\
                 python-rise: {second} {FILE}: +2 -1 lines: the commit adds more lines than it \
                 removes\n"
            )
            .as_str()
        ),
        "the third commit sets the row file to its file's count and has no line"
    );
    let below = repo.repo.join("crates/demo/src");
    let mut command = repo.command(BINARY);
    command
        .arg(&repo.temp)
        .arg("python-rise")
        .args(["--base", &base])
        .current_dir(below);
    let inside = finished(spawn_with_input(&mut command, ""));
    assert_eq!(
        (inside.code, inside.stdout, inside.stderr),
        (Some(1), String::new(), run.stderr),
        "a start below the repository's top reads the same range and names each path whole"
    );
}

#[test]
fn a_refused_range_exits_2_with_one_line_on_standard_error() {
    let (repo, base) = held("refused");
    repo.git(&["checkout", "-q", "-b", "side"]);
    let side = repo.commit(&[("crates/demo/src/lib.rs", "// side\n")]);
    repo.git(&["checkout", "-q", "main"]);
    let head = repo.commit(&[("crates/demo/src/main.rs", "fn main() {}\n")]);
    for (args, line) in [
        (
            vec!["--base", side.as_str()],
            format!(
                "python-rise: the base {side} is not on the first-parent line of the head {head}\n"
            ),
        ),
        (
            vec!["--base", "absent"],
            "python-rise: git rev-parse --verify --end-of-options absent^{commit}: fatal: \
             Needed a single revision\n"
                .to_owned(),
        ),
        (
            vec!["--base", base.as_str(), "--head", "^HEAD"],
            "python-rise: --head '^HEAD' names no single commit\n".to_owned(),
        ),
    ] {
        let run = started(&repo, &args);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (Some(2), "", line.as_str()),
            "{args:?}"
        );
    }
    let empty = repo.temp.join("no-programs");
    std::fs::create_dir(&empty).expect("the directory is made");
    let mut outside = repo.command(BINARY);
    outside
        .arg(&repo.temp)
        .arg("python-rise")
        .args(["--base", &base])
        .current_dir(&empty);
    let run = finished(spawn_with_input(&mut outside, ""));
    assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""));
    assert!(
        run.stderr.starts_with("python-rise: git rev-parse ")
            && run.stderr.contains("not a git repository")
            && run.stderr.matches('\n').count() == 1
            && run.stderr.ends_with('\n'),
        "a directory below the ceiling of the repository search, outside every repository: {}",
        run.stderr
    );
    let mut unstarted = repo.command(BINARY);
    unstarted
        .arg(&repo.temp)
        .arg("python-rise")
        .args(["--base", &base])
        .env("PATH", &empty);
    let run = finished(spawn_with_input(&mut unstarted, ""));
    assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""));
    assert!(
        run.stderr.starts_with("python-rise: git: ") && run.stderr.matches('\n').count() == 1,
        "a PATH that holds no git: {}",
        run.stderr
    );
}

#[test]
fn a_refused_command_line_exits_2_with_the_usage_and_the_help_exits_0() {
    let (repo, base) = held("words");
    for (args, message) in [
        (
            vec![],
            "the following arguments are required: --base".to_owned(),
        ),
        (
            vec!["--head", "HEAD"],
            "the following arguments are required: --base".to_owned(),
        ),
        (
            vec!["--base"],
            "argument --base: expected one argument".to_owned(),
        ),
        (
            vec!["--bas", base.as_str()],
            "the following arguments are required: --base".to_owned(),
        ),
        (
            vec!["--base", base.as_str(), "--hea", "HEAD"],
            "unrecognized arguments: --hea HEAD".to_owned(),
        ),
        (
            vec!["--base", base.as_str(), "extra"],
            "unrecognized arguments: extra".to_owned(),
        ),
    ] {
        let run = started(&repo, &args);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            (
                Some(2),
                "",
                format!("{USAGE}python-rise: error: {message}\n")
            ),
            "{args:?}"
        );
    }
    for word in ["-h", "--help"] {
        let run = started(&repo, &[word]);
        assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
        assert!(run.stdout.starts_with(USAGE), "{}", run.stdout);
        assert!(
            run.stdout.contains(&format!("{ROWS}PATH.lines")),
            "the help names the row file's place: {}",
            run.stdout
        );
    }
}

#[test]
fn a_git_error_of_two_lines_is_one_line_on_standard_error() {
    let (repo, base) = held("lines");
    let head = repo.commit(&[("crates/demo/src/lib.rs", "// one\n")]);
    let environ = stood_in(&repo, "rev-list", b"", "fatal: no\nobject\n", 3);
    let mut command = std::process::Command::new(BINARY);
    command
        .env_clear()
        .envs(environ)
        .arg(&repo.temp)
        .arg("python-rise")
        .args(["--base", &base])
        .current_dir(&repo.repo);
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(2),
            "",
            format!(
                "python-rise: git rev-list --first-parent --parents {head} ^{base} --: fatal: \
                 no\\nobject\n"
            )
        )
    );
}

#[test]
fn a_failed_write_of_the_verdict_or_of_a_fault_exits_120() {
    let (repo, base) = held("unwritten");
    let start = |stdout: Stdio, stderr: Stdio| {
        let mut command = repo.command(BINARY);
        command
            .arg(&repo.temp)
            .arg("python-rise")
            .args(["--base", &base])
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr);
        finished(Tool::from(command.spawn().expect("the tool starts")))
    };
    let read_only = || Stdio::from(File::open("/dev/null").expect("the null device opens"));
    let passing = start(read_only(), Stdio::piped());
    assert_eq!(passing.code, Some(120), "{}", passing.stderr);
    assert!(
        passing.stderr.starts_with("python-rise: standard output: "),
        "{}",
        passing.stderr
    );
    repo.commit(&[("scripts/new.py", "a = 1\n")]);
    let failing = start(Stdio::piped(), read_only());
    assert_eq!((failing.code, failing.stdout.as_str()), (Some(120), ""));
    let control = start(Stdio::piped(), Stdio::piped());
    assert_eq!(control.code, Some(1), "{}", control.stderr);
}

#[test]
fn a_base_that_is_the_head_exits_0_with_no_commit_read() {
    let (repo, head) = held("same");
    for args in [
        vec!["--base", head.as_str()],
        vec!["--base", &head, "--head", &head],
    ] {
        let run = started(&repo, &args);
        assert_eq!(
            (run.code, run.stdout, run.stderr.as_str()),
            (
                Some(0),
                format!("python-rise: {head}..{head}: 0 commits read, 0 Python files changed\n"),
                ""
            ),
            "{args:?}"
        );
    }
}
