//! `apply ROOT COPY TREE` copies `ROOT/patches/*.patch` into the new directory `COPY/patches`,
//! runs `git -C TREE apply` on each copy in byte order of the names under `LC_ALL=C`, and prints
//! the digest `patches` prints for the copied bytes.
//!
//! Each apply patches working-tree files by paths relative to TREE, including files in
//! submodules, and leaves the indexes of TREE and its submodules unchanged.
//! `patch_set` writes every copy before the first `git apply`, so Git reads the hashed bytes
//! even when `ROOT/patches` changes during the apply.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use super::sums::patch_set;
use crate::environ::set;
use crate::git::{caller_environ, git};
use crate::tools::json_field::document::Stop;

fn made(directory: &Path) -> Result<(), String> {
    let created = DirBuilder::new().mode(0o700).create(directory);
    created.map_err(|error| format!("{} cannot be made: {error}", directory.display()))
}

pub fn applied(root: &OsStr, copy: &OsStr, tree: &OsStr) -> Result<String, Stop> {
    let copies = Path::new(copy).join("patches");
    made(Path::new(copy))
        .and_then(|()| made(&copies))
        .map_err(Stop::refused)?;
    // Git resolves a relative patch path against TREE.
    let copies = fs::canonicalize(&copies).map_err(|error| {
        Stop::refused(format!("{} cannot be resolved: {error}", copies.display()))
    })?;
    let created = |name: &str| -> Result<File, String> {
        let path = copies.join(name);
        let mut options = OpenOptions::new();
        let opened = options.write(true).create_new(true).mode(0o600).open(&path);
        opened.map_err(|error| format!("{} cannot be made: {error}", path.display()))
    };
    let (names, digest) = patch_set(Path::new(root), created).map_err(Stop::refused)?;
    let mut environ = caller_environ();
    // `LC_ALL=C` keeps Git's refusal of a patch in English.
    set(&mut environ, "LC_ALL", "C".into());
    for name in &names {
        let patch = copies.join(name);
        let words = [
            OsStr::new("-C"),
            tree,
            OsStr::new("apply"),
            patch.as_os_str(),
        ];
        git(&environ, &words).map_err(|error| Stop::refused(error.to_string()))?;
    }
    Ok(format!("{digest}\n"))
}
