//! The comparison of a directory with a commit's entries, `Side::departs` of the pointer rule's
//! sides, over scratch repositories: what it names of a tracked link, and what it reads for it.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::pointer_sides::Tree;
use crate::environ::Environ;
use crate::measurement_frame::tracked_tree::{commit, environ, repository};

/// What the comparison of the directory at `top` with `commit` names.
fn departs(top: &Path, environ: &Environ, commit: &str) -> Option<String> {
    let side = Tree::new(top, environ).at(commit);
    side.departs().expect("the comparison is made")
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
