//! A Python path outside the base's exceptions: a commit passes for it only where it deletes
//! it, and each case reads the verdict from a repository it writes.

use kestrike_tools::tools::python_rise::{CHANGED, EXCEPTIONS};

use super::exceptions::unnamed;
use super::history::{excepting, faults, judged, removed, row, started};
use crate::scan_research_artifacts::Repo;

const FILE: &str = "scripts/a.py";
const HELD: &str = "one\ntwo\nthree\n";

/// `held` makes a repository whose head holds [`FILE`] with three lines and an exceptions file
/// that names `scripts/other.py` alone, and returns it with that commit, the base of the case's
/// range.
fn held(name: &str) -> (Repo, String) {
    let repo = Repo::new(name);
    let listed = excepting(&["scripts/other.py"]);
    let base = repo.commit(&[(FILE, HELD), (EXCEPTIONS, listed.as_str())]);
    (repo, base)
}

/// `line` is the fault line of `commit` for the Python file at `path`, with `counted` as the
/// lines Git counts and the fault.
fn line(commit: &str, path: &str, counted: &str) -> String {
    format!("{commit} {path}: {counted}{}", unnamed(path))
}

#[test]
fn a_commit_that_adds_a_python_file_fails() {
    let (repo, base) = held("frozen-added");
    let head = repo.commit(&[("scripts/new.py", "a = 1\nb = 2\n")]);
    assert_eq!(
        faults(&repo, &base, &head),
        [line(
            &head,
            "scripts/new.py",
            "+2 -0 lines: the commit adds the file"
        )]
    );
}

#[test]
fn a_commit_that_adds_more_lines_than_it_removes_fails() {
    let (repo, base) = held("frozen-grown");
    let head = repo.commit(&[(FILE, "one\n2\n2b\nthree\n")]);
    assert_eq!(
        faults(&repo, &base, &head),
        [line(
            &head,
            FILE,
            "+2 -1 lines: the commit adds more lines than it removes"
        )]
    );
}

#[test]
fn a_commit_that_removes_lines_fails_whatever_it_does_to_the_row_file() {
    let (repo, base) = held("frozen-shrunk");
    let head = repo.commit(&[(FILE, "one\nthree\n")]);
    let shrunk = line(&head, FILE, &format!("+0 -1 lines: {CHANGED}"));
    assert_eq!(faults(&repo, &base, &head), [shrunk]);
    let emptied = repo.commit(&[(FILE, "")]);
    assert_eq!(
        faults(&repo, &head, &emptied),
        [line(&emptied, FILE, &format!("+0 -2 lines: {CHANGED}"))],
        "a file left with no line is a changed file"
    );
    let rowed = Repo::new("frozen-shrunk-rowed");
    let base = rowed.commit(&[(FILE, HELD), (row(FILE).as_str(), "3\n")]);
    let head = rowed.commit(&[(FILE, "one\nthree\n"), (row(FILE).as_str(), "2\n")]);
    assert_eq!(
        faults(&rowed, &base, &head),
        [line(&head, FILE, &format!("+0 -1 lines: {CHANGED}"))],
        "the row file lowered to the file's count passes and lifts nothing"
    );
}

#[test]
fn a_commit_that_changes_a_line_in_place_fails() {
    let (repo, base) = held("frozen-edited");
    let head = repo.commit(&[(FILE, "one\n2\nthree\n")]);
    assert_eq!(
        faults(&repo, &base, &head),
        [line(&head, FILE, &format!("+1 -1 lines: {CHANGED}"))]
    );
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files), (1, 1));
}

#[test]
fn a_commit_that_renames_a_python_file_fails_for_the_new_path() {
    let (repo, base) = held("frozen-renamed");
    repo.git(&["mv", FILE, "scripts/b.py"]);
    let head = repo.commit(&[] as &[(&str, &str)]);
    assert_eq!(
        faults(&repo, &base, &head),
        [line(
            &head,
            "scripts/b.py",
            "+3 -0 lines: the commit adds the file"
        )],
        "the same bytes under a new name are an added file, and the old path is a deleted one"
    );
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files), (1, 2));
}

#[test]
fn a_commit_that_changes_the_mode_alone_fails() {
    let (repo, base) = held("frozen-mode");
    let same = repo.blob(HELD.as_bytes());
    repo.stage("100755", &same, FILE.as_bytes());
    let head = repo.commit(&[] as &[(&str, &str)]);
    assert_eq!(
        faults(&repo, &base, &head),
        [line(&head, FILE, &format!("+0 -0 lines: {CHANGED}"))]
    );
}

/// The empty-file control distinguishes deleting the path from removing all its lines.
#[test]
fn a_commit_that_deletes_a_python_file_passes() {
    let (repo, base) = held("frozen-deleted");
    let head = removed(&repo, FILE);
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults), (1, 1, Vec::new()));
    let (kept, base) = held("frozen-emptied");
    let head = kept.commit(&[(FILE, "")]);
    assert_eq!(
        faults(&kept, &base, &head),
        [line(&head, FILE, &format!("+0 -3 lines: {CHANGED}"))]
    );
}

/// Both arms commit the same two changes of [`FILE`] over a base whose exceptions file holds
/// one entry, and the arms differ in the path that entry names.
#[test]
fn an_entry_of_the_base_s_exceptions_file_passes_a_change_of_the_file_it_names() {
    let changed = |name: &str, entry: &str| {
        let repo = Repo::new(name);
        let base = repo.commit(&[(FILE, HELD), (EXCEPTIONS, excepting(&[entry]).as_str())]);
        let edited = repo.commit(&[(FILE, "one\n2\nthree\n")]);
        let shrunk = repo.commit(&[(FILE, "one\nthree\n")]);
        let read = judged(&repo, &base, &shrunk).expect("the range has a verdict");
        (read, edited, shrunk)
    };
    let (read, _, _) = changed("frozen-entry", FILE);
    assert_eq!((read.commits, read.files, read.faults), (2, 1, Vec::new()));
    let (read, edited, shrunk) = changed("frozen-entry-other", "scripts/other.py");
    assert_eq!(
        read.faults,
        [
            line(&edited, FILE, &format!("+1 -1 lines: {CHANGED}")),
            line(&shrunk, FILE, &format!("+0 -1 lines: {CHANGED}")),
        ]
    );
}

#[test]
fn an_entry_passes_no_rise_of_the_file_it_names_without_the_row_file() {
    let repo = Repo::new("frozen-entry-rise");
    let base = repo.commit(&[(FILE, HELD), (EXCEPTIONS, excepting(&[FILE]).as_str())]);
    let grown = repo.commit(&[(FILE, "one\n2\n2b\nthree\n")]);
    assert_eq!(
        faults(&repo, &base, &grown),
        [format!(
            "{grown} {FILE}: +2 -1 lines: the commit adds more lines than it removes"
        )]
    );
    let rowed = repo.commit(&[
        (FILE, "one\n2\n2b\n2c\nthree\n"),
        (row(FILE).as_str(), "5\n"),
    ]);
    assert_eq!(faults(&repo, &grown, &rowed), [] as [&str; 0]);
}

/// A side line edits [`FILE`] and then deletes it. The merge of the side differs from its first
/// parent by the deletion alone, and the side's own line holds the edit as a commit.
#[test]
fn a_merge_whose_side_changes_and_then_deletes_a_python_file_passes_as_a_deletion() {
    let (repo, base) = held("frozen-merged");
    repo.git(&["checkout", "-q", "-b", "side"]);
    let edited = repo.commit(&[(FILE, "one\n2\nthree\n")]);
    let gone = removed(&repo, FILE);
    repo.git(&["checkout", "-q", "main"]);
    repo.commit(&[("crates/demo/src/lib.rs", "// one\n")]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join the side", "side"]);
    let merged = repo.git(&["rev-parse", "HEAD"]);
    let read = judged(&repo, &base, &merged).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults), (2, 1, Vec::new()));
    assert_eq!(
        faults(&repo, &base, &gone),
        [line(&edited, FILE, &format!("+1 -1 lines: {CHANGED}"))],
        "the range along the side's own line reads the edit"
    );
}

#[test]
fn the_command_exits_1_for_a_line_changed_in_place_and_0_for_the_file_s_deletion() {
    let (repo, base) = held("frozen-command");
    let edited = repo.commit(&[(FILE, "one\n2\nthree\n")]);
    let run = started(&repo, &["--base", &base]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            Some(1),
            "",
            format!(
                "python-rise: {edited} {FILE}: +1 -1 lines: the commit changes the file, and \
                 only its deletion passes; {EXCEPTIONS} at the base does not name {FILE}\n"
            )
            .as_str()
        )
    );
    let gone = removed(&repo, FILE);
    let run = started(&repo, &["--base", &edited]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            Some(0),
            format!("python-rise: {edited}..{gone}: 1 commit read, 1 Python file changed\n")
                .as_str(),
            ""
        )
    );
}
