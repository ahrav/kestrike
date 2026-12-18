//! The comparison of a directory with a commit's entries, `Side::departs` of the pointer rule's
//! sides, over scratch repositories: what it names of a tracked link, and what it reads for it.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::contract_tests::stand_in;
use super::pointer_sides::Tree;
use crate::environ::Environ;
use crate::measurement_frame::tracked_tree::{commit, environ, git, repository, starts};
use crate::paths::tests::Scratch;

/// What the comparison of the directory at `top` with `commit` names.
fn departs(top: &Path, environ: &Environ, commit: &str) -> Option<String> {
    let side = Tree::new(top, environ).at(commit);
    let named = side.departs().expect("the comparison is made");
    named.map(|(file, _)| file)
}

/// A tracked link is read where the commit lists it: in its directory, opened through no link.
/// A directory that became a link to another directory, which holds a link of the same target's
/// text, is no directory of the commit, so the entry is named, where a read of the joined path
/// follows the link above the entry and finds the commit's target. A link at the top is read as
/// before: one that stands as the commit lists it passes, and one to another target is named.
#[test]
fn a_tracked_link_is_read_below_a_directory_that_no_link_stands_for() {
    let scratch = repository("sides-link-parent", &[("plain.txt", b"text\n")]);
    let top = scratch.0.as_path();
    fs::create_dir(top.join("held")).expect("the directory is made");
    symlink("../plain.txt", top.join("held/alias")).expect("the link is made");
    symlink("plain.txt", top.join("near")).expect("the link is made");
    let base = commit(top, "base");
    let environ = environ();
    assert_eq!(departs(top, &environ, &base), None);

    fs::rename(top.join("held"), top.join("moved")).expect("the directory moves");
    symlink("moved", top.join("held")).expect("a link takes the directory's place");
    let through = fs::read_link(top.join("held/alias")).expect("the joined path reads a link");
    assert_eq!(through, Path::new("../plain.txt"));
    assert_eq!(
        departs(top, &environ, &base).as_deref(),
        Some("\"held/alias\"")
    );

    fs::remove_file(top.join("held")).expect("the link is removed");
    fs::rename(top.join("moved"), top.join("held")).expect("the directory moves back");
    assert_eq!(departs(top, &environ, &base), None);
    fs::remove_file(top.join("near")).expect("the link is removed");
    symlink("held/alias", top.join("near")).expect("a link to another target is made");
    assert_eq!(departs(top, &environ, &base).as_deref(), Some("\"near\""));
}

/// The words that commit the index as it stands, with no file of the directory added to it.
const COMMITTING: [&str; 9] = [
    "-c",
    "user.name=case",
    "-c",
    "user.email=case@example.com",
    "commit",
    "--quiet",
    "--no-verify",
    "-m",
    "a listed link",
];
/// The bytes of the longest target a link holds, as the case states it: the system's bound on
/// a path counts the byte that ends one.
const TARGET: usize = libc::PATH_MAX as usize - 1;

/// An entry the commit lists as a link is read as a target only where a link can hold its
/// blob: a blob of more bytes than the longest target is the target of no link, so the entry is
/// named ahead of any read of the blob, whatever stands at its name. The reads are counted by
/// a stand-in for Git that logs each child: one child prints the blob of a link that stands as
/// listed and of a listed link of the longest target, where a regular file stands at the name,
/// and no child prints a blob of one byte more.
#[test]
fn a_listed_link_s_blob_that_no_target_holds_is_named_ahead_of_its_read() {
    let scratch = repository("sides-link-size", &[("plain.txt", b"text\n")]);
    let top = scratch.0.as_path();
    symlink("plain.txt", top.join("near")).expect("the link is made");
    let short = commit(top, "a link");
    let bin = Scratch::new("sides-link-size-bin");
    let log = bin.0.join("git.log");
    let given = stand_in(&bin.0, &log, "");
    let printed = |commit: &str| {
        let _ = fs::remove_file(&log);
        let named = departs(top, &given, commit);
        let prints = |line: &String| line.starts_with("cat-file blob ");
        (named, starts(&log).into_iter().filter(prints).count())
    };
    assert_eq!(printed(&short), (None, 1));

    let lists = |bytes: usize| {
        fs::write(top.join("long"), vec![b'a'; bytes]).expect("the file is written");
        let id = git(top, &["hash-object", "-w", "long"]).stdout;
        let entry = format!("120000,{},long", String::from_utf8_lossy(&id).trim());
        git(top, &["update-index", "--add", "--cacheinfo", &entry]);
        git(top, &COMMITTING);
        let head = git(top, &["rev-parse", "HEAD"]).stdout;
        String::from_utf8_lossy(&head).trim().to_owned()
    };
    let named = Some("\"long\"".to_owned());
    assert_eq!(printed(&lists(TARGET)), (named.clone(), 1));
    assert_eq!(printed(&lists(TARGET + 1)), (named, 0));
}
