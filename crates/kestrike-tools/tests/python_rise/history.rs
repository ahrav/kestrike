//! A scratch repository's reads: [`judged`] calls the tool's read on it in this process, and
//! [`started`] starts the built binary in it.

use std::ffi::{OsStr, OsString};

use kestrike_tools::environ::Environ;
use kestrike_tools::tools::python_rise::{NAME, ROWS, Range, read};

use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input};
use crate::scan_research_artifacts::Repo;

/// `row` is the path of the row file of the Python file at `python`.
pub fn row(python: &str) -> String {
    format!("{ROWS}{python}.lines")
}

/// `environ` is the environment of the repository's Git children with `GIT_DIR` and
/// `GIT_WORK_TREE` naming the repository, so a Git child started in this process's working
/// directory reads it.
fn environ(repo: &Repo) -> Environ {
    let mut environ = repo.env.clone();
    environ.push((
        OsString::from("GIT_DIR"),
        repo.repo.join(".git").into_os_string(),
    ));
    environ.push((
        OsString::from("GIT_WORK_TREE"),
        repo.repo.clone().into_os_string(),
    ));
    environ
}

/// `judged` reads the range from `base` to `head` in `repo` and returns the verdict, or the
/// refusal's text.
pub fn judged(repo: &Repo, base: &str, head: &str) -> Result<Range, String> {
    read(&environ(repo), OsStr::new(base), OsStr::new(head)).map_err(|refusal| refusal.to_string())
}

/// `faults` is [`judged`] for a range that has a verdict: the fault lines alone.
pub fn faults(repo: &Repo, base: &str, head: &str) -> Vec<String> {
    judged(repo, base, head)
        .expect("the range has a verdict")
        .faults
}

/// `started` runs the tool with `args` in the repository's directory and environment.
pub fn started(repo: &Repo, args: &[&str]) -> Run {
    let mut command = repo.command(BINARY);
    command.arg(&repo.temp).arg(NAME).args(args);
    finished(spawn_with_input(&mut command, ""))
}

/// `removed` commits the removal of `path`.
pub fn removed(repo: &Repo, path: &str) -> String {
    repo.git(&["rm", "-q", "--", path]);
    repo.commit(&[] as &[(&str, &str)])
}
