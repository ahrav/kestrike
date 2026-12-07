//! A scratch repository's reads: [`judged`] calls the tool's read on it in this process, and
//! [`started`] starts the built binary in it.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use kestrike_tools::environ::Environ;
use kestrike_tools::tools::python_rise::{NAME, ROWS, Range, read};

use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input};
use crate::scan_research_artifacts::Repo;

/// `row` is the path of the row file of the Python file at `python`.
pub fn row(python: &str) -> String {
    format!("{ROWS}{python}.lines")
}

/// `within` is the environment of the repository's Git children with `GIT_DIR` and
/// `GIT_WORK_TREE` naming the repository at `top`, so a Git child started in this process's
/// working directory reads it.
pub fn within(repo: &Repo, top: &Path) -> Environ {
    let mut environ = repo.env.clone();
    environ.push((OsString::from("GIT_DIR"), top.join(".git").into_os_string()));
    environ.push((OsString::from("GIT_WORK_TREE"), top.as_os_str().to_owned()));
    environ
}

fn environ(repo: &Repo) -> Environ {
    within(repo, &repo.repo)
}

/// `read_in` reads the range from `base` to `head` with every Git child started in `environ`,
/// and returns the verdict, or the refusal's text.
pub fn read_in(environ: &Environ, base: &str, head: &str) -> Result<Range, String> {
    read(environ, OsStr::new(base), OsStr::new(head)).map_err(|refusal| refusal.to_string())
}

/// `judged` is [`read_in`] for the repository `repo`.
pub fn judged(repo: &Repo, base: &str, head: &str) -> Result<Range, String> {
    read_in(&environ(repo), base, head)
}

/// `faults` gives the fault lines of the range in `repo`, or the one line `refused: ` and the
/// refusal's text, so a case that compares the lines fails at its own assertion on a refusal.
pub fn faults(repo: &Repo, base: &str, head: &str) -> Vec<String> {
    match judged(repo, base, head) {
        Ok(read) => read.faults,
        Err(refusal) => vec![format!("refused: {refusal}")],
    }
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

/// A stand-in `git` for one word of a command line: where an argument is `STAND_WORD`, it
/// writes the bytes of the file `STAND_REPLY` to standard output and those of `STAND_ERROR` to
/// standard error and exits with `STAND_EXIT`; every other command line goes to the `git` of
/// `STAND_PATH`, the search path of the repository's own children.
const STAND_IN: &str = r#"#!/bin/sh
PATH=$STAND_PATH
export PATH
for word in "$@"; do
  if [ "$word" = "$STAND_WORD" ]; then
    cat "$STAND_REPLY"
    cat "$STAND_ERROR" >&2
    exit "$STAND_EXIT"
  fi
done
exec git "$@"
"#;

/// `stood_in` is the environment of [`judged`] for [`read_in`], with the stand-in `git` ahead of every other:
/// a Git child whose command line holds `word` answers `reply` on standard output and `error`
/// on standard error and exits with `exit`. The stand-in's files stand in a directory the call
/// makes under the repository's scratch directory, and a writer child holds the script's one
/// descriptor for writing, so the script starts whatever child another case forks meanwhile.
pub fn stood_in(repo: &Repo, word: &str, reply: &[u8], error: &str, exit: u8) -> Environ {
    let stand = crate::pre_push_checks::push::fresh(&repo.temp, "stand-in-");
    crate::restart::executable(&stand.join("git"), STAND_IN);
    std::fs::write(stand.join("reply"), reply).expect("the reply is written");
    std::fs::write(stand.join("error"), error).expect("the error text is written");
    let mut environ = environ(repo);
    let path = kestrike_tools::environ::get(&environ, "PATH")
        .cloned()
        .expect("the repository's children have a PATH");
    for (name, value) in [
        ("STAND_PATH", path),
        ("STAND_WORD", OsString::from(word)),
        ("STAND_REPLY", stand.join("reply").into_os_string()),
        ("STAND_ERROR", stand.join("error").into_os_string()),
        ("STAND_EXIT", OsString::from(exit.to_string())),
        ("PATH", stand.into_os_string()),
    ] {
        kestrike_tools::environ::set(&mut environ, name, value);
    }
    environ
}
