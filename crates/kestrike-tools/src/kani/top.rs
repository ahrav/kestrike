//! Git reads the repository identified by the `.git` entry at the checkout's top.
//!
//! The source check of the Quint lane, the Quint runner's record and the listing of the compiled
//! sources pin Git's work tree to the top, so Git compares the top's files with the index of the
//! repository it finds. When the top holds no `.git` entry, Git's search can find the repository
//! of a directory above it, whose index names paths from that directory. [`ceiling`] ends the
//! search at the top, so that read fails. [`below`] names the top and the top level of the
//! repository above it in the refusal.

use std::process::Command;

use crate::git::REPOSITORY_VARIABLES;
pub(crate) use crate::tools::record_places::top::{CEILING, LEVEL, below, ceiling};

/// A Git child that keeps one of [`REPOSITORY_VARIABLES`] reads the repository, index or work
/// tree that variable names in place of the one it finds from its `-C` directory.
pub(crate) fn unredirected(git: &mut Command) {
    for name in REPOSITORY_VARIABLES {
        git.env_remove(name);
    }
}
