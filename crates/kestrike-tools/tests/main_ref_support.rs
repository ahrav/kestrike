//! The ref names and the entries of the files ref store that the default-base cases of `red-green`
//! and `mutants-diff` put into a fixture repository. Both fixtures make their repository with the
//! files ref store, where a loose ref is the file `<git directory>/<ref name>`.
#![cfg(target_os = "linux")]

use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The remote-tracking ref whose commit the default base is the head's merge base with.
pub const MAIN: &str = "refs/remotes/origin/main";

/// Refs of a clone without [`MAIN`], in this order: two that answer the short name `origin/main`,
/// five that answer Git's revision lookup of the full name, and one below the full name.
pub const LOOKALIKES: [&str; 8] = [
    "refs/heads/origin/main",
    "refs/tags/origin/main",
    "refs/heads/refs/remotes/origin/main",
    "refs/tags/refs/remotes/origin/main",
    "refs/refs/remotes/origin/main",
    "refs/remotes/refs/remotes/origin/main",
    "refs/remotes/refs/remotes/origin/main/HEAD",
    "refs/remotes/origin/main/child",
];

/// The branch and the tag that carry the full name of [`MAIN`].
pub const CARRIERS: [&str; 2] = [LOOKALIKES[2], LOOKALIKES[3]];

/// `other_width` returns a full object ID of the other Git hash width: 64 digits for an ID of 40, and
/// 40 digits otherwise. Git reads an ID of the other width as a name.
pub fn other_width(id: &str) -> String {
    "a".repeat(if id.len() == 40 { 64 } else { 40 })
}

/// `git for-each-ref` lists the refs under `refs/`, so `HEAD` is outside this listing. `%(symref)`
/// expands to the target ref name for a symbolic ref and to an empty string for a direct ref.
pub const REFS: [&str; 2] = [
    "for-each-ref",
    "--format=%(refname) %(objectname) %(symref)",
];

/// `link_main` stores [`MAIN`] in `git_dir` as a symbolic link whose target text is `target`, the form
/// in which Git stores a symbolic ref under `core.preferSymlinkRefs`. Git reads the link's text as the
/// name of the ref that [`MAIN`] points to.
pub fn link_main(git_dir: &Path, target: &str) {
    let link = git_dir.join(MAIN);
    fs::create_dir_all(link.parent().expect("a ref file has a directory"))
        .expect("the directory is made");
    std::os::unix::fs::symlink(target, &link).expect("the link is made");
}

/// `tag_fifo` makes a FIFO at the loose path of the tag named `id` in `git_dir` and returns it open
/// for reading and writing. `git init` creates `refs/tags` for the files ref store, and `tag_fifo`
/// panics if that directory is missing. While the caller holds the returned file, a reader's open of
/// the FIFO returns and its read waits for bytes. When the file closes, at its drop or at the end of
/// the test process, the blocked read returns EOF.
pub fn tag_fifo(git_dir: &Path, id: &str) -> File {
    let path = git_dir.join("refs/tags").join(id);
    let name = CString::new(path.as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `mkfifo` reads the NUL-terminated `name`, which outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .expect("the FIFO opens for reading and writing")
}

/// When the object-ID lookup for [`MAIN`] fails, the stand-in records the reads in this order: the
/// exact read of the object ID, then the quiet read.
pub const READS: [&str; 2] = [
    "show-ref --verify --hash -- refs/remotes/origin/main",
    "show-ref --verify --quiet -- refs/remotes/origin/main",
];

/// A stand-in Git records each call as one line: the subcommand and its operands joined by spaces,
/// after Git's leading `-C DIR` and `-c NAME=VALUE` options. `calls_of` returns the lines of `record`
/// whose first word is `subcommand`.
pub fn calls_of<'a>(record: &'a str, subcommand: &str) -> Vec<&'a str> {
    record
        .lines()
        .filter(|line| line.split(' ').next() == Some(subcommand))
        .collect()
}

/// `anchored_path` returns the test process's `PATH`, or `/usr/bin:/bin` where it is unset, with each
/// entry made absolute against the process's directory. An empty entry names that directory. A fixture
/// that starts Git from another directory then resolves anchored entries as the test process does.
/// `PATH` separates its entries by colons, so an entry whose absolute form holds a colon stays as it
/// was. In a directory whose name holds a colon, the tool under test resolves such a relative or
/// empty entry against its own directory and searches on, while the fixture's setup and the
/// stand-ins start the `git` that [`on_path`] finds by searching `PATH` from the test process's
/// directory.
pub fn anchored_path() -> OsString {
    let path = std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
    let here = std::env::current_dir().expect("the invoking directory is known");
    let entries = std::env::split_paths(&path).map(|entry| {
        let anchored = here.join(&entry);
        if anchored.as_os_str().as_bytes().contains(&b':') {
            entry
        } else {
            anchored
        }
    });
    std::env::join_paths(entries).expect("each entry is free of colons")
}

/// `found_on` returns the first regular file named `program` in an entry of `path` that this process
/// may execute with its effective credentials. `found_on` resolves each entry against `here`,
/// so the returned path is absolute where `here` is, also for an empty entry and for a directory
/// whose name holds a colon.
fn found_on(program: &str, path: &OsStr, here: &Path) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|entry| here.join(entry).join(program))
        .find(|candidate| {
            fs::metadata(candidate).is_ok_and(|status| status.is_file())
                && crate::scratch_support::runnable(candidate)
        })
}

pub fn on_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
    let here = std::env::current_dir().expect("the invoking directory is known");
    found_on(program, &path, &here)
}

/// `programs` returns the scratch directory and one path per `names` entry, in input order. For each
/// name paired with a mode, it creates the directory and writes `git` with that mode.
fn programs(names: &[&str], modes: &[u32]) -> (PathBuf, Vec<PathBuf>) {
    let root = crate::scratch_support::scratch_root();
    let scratch = kestrike_tools::temp_dir::make_temp_dir("main-ref-path-", root)
        .expect("a scratch directory");
    let directories: Vec<PathBuf> = names.iter().map(|name| scratch.join(name)).collect();
    for (directory, mode) in directories.iter().zip(modes) {
        fs::create_dir(directory).expect("the directory is made");
        let program = directory.join("git");
        fs::write(&program, "#!/bin/sh\n").expect("the program is written");
        fs::set_permissions(&program, fs::Permissions::from_mode(*mode)).expect("the mode is set");
    }
    (scratch, directories)
}

/// The invoking directory's name holds a colon and `PATH` opens with an empty entry, which names
/// that directory.
#[test]
fn a_search_from_a_directory_with_a_colon_returns_an_absolute_path() {
    let (scratch, directories) = programs(&["with:colon"], &[0o755]);
    let found = found_on("git", OsStr::new(":/nonexistent"), &directories[0]);
    assert_eq!(found, Some(directories[0].join("git")));
    assert!(found.is_some_and(|path| path.is_absolute()));
    fs::remove_dir_all(scratch).expect("the scratch directory is removed");
}

/// A file of mode 0011 carries execute bits that leave its owner without the right to execute it.
/// The kernel lets the effective user 0 execute a file with any execute bit, so the case makes its
/// assertion for every other effective user. The two entries are relative to the scratch directory,
/// so a colon in the scratch root's path stays outside `path`.
#[test]
fn a_search_passes_a_file_the_process_may_not_execute() {
    let (scratch, directories) = programs(&["first", "second"], &[0o011, 0o755]);
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } != 0 {
        let found = found_on("git", OsStr::new("first:second"), &scratch);
        assert_eq!(found, Some(directories[1].join("git")));
    }
    fs::remove_dir_all(scratch).expect("the scratch directory is removed");
}
