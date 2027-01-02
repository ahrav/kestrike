//! A Cargo build of the crate's shared library: its run, and the one file
//! of its own directory that it names.

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use super::{named, recorded};

/// Runs `cargo`, a Cargo build of the crate's shared library from the
/// manifest `manifest` into the directory `target`, which the caller set
/// as the command's target directory, with the command's messages as JSON,
/// and returns the library's path as [`taken`] reads it from them.
///
/// Fails with Cargo's error stream where the build failed, and as
/// [`taken`] fails.
pub fn built(cargo: &mut Command, manifest: &Path, target: &Path) -> Result<PathBuf, String> {
    cargo.arg("--manifest-path").arg(manifest);
    cargo.arg("--message-format=json-render-diagnostics");
    let run = cargo.output();
    let run = run.map_err(|error| format!("Cargo did not start: {error}"))?;
    if !run.status.success() {
        let written = String::from_utf8_lossy(&run.stderr);
        return Err(format!("{cargo:?} failed with {}: {written}", run.status));
    }
    taken(&run.stdout, manifest, target)
}

/// The library that `printed` names, the bytes a Cargo build of the
/// manifest `manifest` into the directory `target` printed as its
/// messages: the one file the build's own artifact message names
/// ([`named`]), with no path composed. The file lies inside the build's
/// own directory, as an absolute path: it is `release/libkestrike_c.so`
/// below `target`, or below one directory of `target`, where a build under
/// a named target triple leaves it. It is a regular file there and no
/// link, and it records the library's file name as its own
/// ([`recorded`]).
///
/// Fails where the bytes are no UTF-8; where the messages name no one
/// library of that name; where the file they name lies elsewhere or is no
/// regular file; and where the library records another name or none.
pub fn taken(printed: &[u8], manifest: &Path, target: &Path) -> Result<PathBuf, String> {
    let messages = str::from_utf8(printed);
    let messages = messages.map_err(|error| format!("the build printed no UTF-8: {error}"))?;
    let library = named(messages, manifest)?;
    let below = library.strip_prefix(target).unwrap_or(Path::new(""));
    let names: Vec<&OsStr> = below.iter().collect();
    let plain = below
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    let placed = matches!(names[..], [release, _] | [_, release, _] if release == "release");
    if !(library.is_absolute() && plain && placed) {
        return Err(format!(
            "the build names {}, which is no `release/` file of its own directory {}",
            library.display(),
            target.display()
        ));
    }
    if !fs::symlink_metadata(&library).is_ok_and(|file| file.is_file()) {
        return Err(format!("the build left no file {}", library.display()));
    }
    recorded(&library).map(|()| library)
}
