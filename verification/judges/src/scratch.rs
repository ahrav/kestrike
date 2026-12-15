use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{Judged, refuse};

pub struct Scratch(PathBuf);

impl Scratch {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("the scratch directory {} stands: {error}", self.0.display());
        }
    }
}

pub fn scratch(root: &Path) -> Judged<Scratch> {
    let base = std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    scratch_in(root, &base)
}

/// Refuses a directory that another user than root owns or that a group or other users may
/// write, where another user could add a file.
pub(crate) fn private(dir: &Path) -> Judged<()> {
    // SAFETY: `geteuid` takes no operands and cannot fail.
    let own = unsafe { libc::geteuid() };
    let meta = fs::metadata(dir).map_err(|error| refuse(format!("{}: {error}", dir.display())))?;
    if (meta.uid() != 0 && meta.uid() != own) || meta.mode() & 0o022 != 0 {
        return Err(refuse(format!(
            "{} is writable by another user",
            dir.display()
        )));
    }
    Ok(())
}

/// Applies [`private`] to `path`, resolved through its links, and to each directory above it;
/// a `path` that does not exist is judged by its nearest existing ancestor, and a link that
/// does not resolve is refused.
pub(crate) fn owned(path: &Path) -> Judged<()> {
    let mut nearest = path;
    let resolved = loop {
        match nearest.canonicalize() {
            Ok(resolved) => break resolved,
            Err(error) if fs::symlink_metadata(nearest).is_ok() => {
                return Err(refuse(format!(
                    "{} is a link that does not resolve: {error}",
                    nearest.display()
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                nearest = nearest.parent().ok_or_else(|| {
                    refuse(format!("{} has no existing ancestor", path.display()))
                })?;
            }
            Err(error) => return Err(refuse(format!("{}: {error}", nearest.display()))),
        }
    };
    resolved.ancestors().try_for_each(private)
}

/// Makes the scratch directory under `base`. It refuses a base in the root, a base with an
/// ancestor that [`private`] refuses, and a `.cargo` entry of an ancestor that [`owned`]
/// refuses, since another user could then add a Cargo configuration above the copy after the
/// judge's check of it.
pub(crate) fn scratch_in(root: &Path, base: &Path) -> Judged<Scratch> {
    let base = base
        .canonicalize()
        .map_err(|error| refuse(format!("the scratch base {}: {error}", base.display())))?;
    if base.starts_with(root) {
        return Err(refuse(format!(
            "the scratch base {} lies in the root",
            base.display()
        )));
    }
    let cure = |verdict: crate::Verdict| {
        refuse(format!(
            "{}; set TMPDIR to a directory of the grader's own",
            verdict.detail
        ))
    };
    for dir in base.ancestors() {
        private(dir).map_err(cure)?;
        let cargo = dir.join(".cargo");
        if fs::symlink_metadata(&cargo).is_ok() {
            owned(&cargo).map_err(cure)?;
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    for attempt in 0..64u32 {
        let dir = base.join(format!(
            "kestrike-judge.{}.{nanos:x}.{attempt}",
            std::process::id()
        ));
        match DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(Scratch(dir)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(refuse(format!("{}: {error}", dir.display()))),
        }
    }
    Err(refuse(format!(
        "no fresh scratch directory under {}",
        base.display()
    )))
}
