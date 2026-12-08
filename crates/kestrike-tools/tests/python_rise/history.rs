//! A scratch repository's reads: [`judged`] calls the tool's read on it in this process, and
//! [`started`] starts the built binary in it.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use kestrike_tools::environ::Environ;
use kestrike_tools::tools::python_rise::{EXCEPTIONS, NAME, ROWS, Range, read};

use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input};
use crate::scan_research_artifacts::Repo;

/// `row` is the path of the row file of the Python file at `python`.
pub fn row(python: &str) -> String {
    format!("{ROWS}{python}.lines")
}

/// `excepting` is the text of an exceptions file with one entry for each of `paths`.
pub fn excepting(paths: &[&str]) -> String {
    let entry = |path: &&str| {
        format!(
            "{{\"path\": \"{path}\", \"reason\": \"The port of the file is open.\", \
             \"decision\": \"2026-12-07. A rise needs an exception.\", \"issue\": \"#358\", \
             \"leaves\": \"2027-01-31\"}}"
        )
    };
    let entries: Vec<String> = paths.iter().map(entry).collect();
    format!("[{}]\n", entries.join(",\n"))
}

/// The Python paths that the exceptions file of [`granted`] names.
const GRANTED: [&str; 12] = [
    "scripts/a.py",
    "scripts/b.py",
    "scripts/c.py",
    "scripts/new.py",
    "scripts/more.py",
    "scripts/low.py",
    "scripts/high.py",
    "scripts/z.py",
    "scripts/link.py",
    "vendored.py",
    "z.py",
    "a/b.py",
];

/// `granted` makes a repository whose head adds an exceptions file that names each path of
/// [`GRANTED`], so a range whose base is that commit or a later one judges each of them by its
/// row file.
pub fn granted(name: &str) -> Repo {
    let repo = Repo::new(name);
    repo.commit(&[(EXCEPTIONS, excepting(&GRANTED).as_str())]);
    repo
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
/// `STAND_PATH`, the search path of the repository's own children, and so does the first such
/// command line while the file `STAND_FIRST` stands, which that call removes.
const STAND_IN: &str = r#"#!/bin/sh
PATH=$STAND_PATH
export PATH
for word in "$@"; do
  if [ "$word" = "$STAND_WORD" ]; then
    if [ -e "$STAND_FIRST" ]; then
      rm "$STAND_FIRST"
      exec git "$@"
    fi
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
    stood_in_behind(repo, word, reply, error, exit, false)
}

/// `stood_in_behind` is [`stood_in`], and with `first` set the first Git child whose command line
/// holds `word` goes to the repository's own `git`: the read of the base's exceptions file,
/// where the word is `cat-file`.
pub fn stood_in_behind(
    repo: &Repo,
    word: &str,
    reply: &[u8],
    error: &str,
    exit: u8,
    first: bool,
) -> Environ {
    let stand = crate::pre_push_checks::push::fresh(&repo.temp, "stand-in-");
    if first {
        std::fs::write(stand.join("first"), "").expect("the mark is written");
    }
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
        ("STAND_FIRST", stand.join("first").into_os_string()),
        ("PATH", stand.into_os_string()),
    ] {
        kestrike_tools::environ::set(&mut environ, name, value);
    }
    environ
}
