use std::cell::Cell;
use std::ffi::CString;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Judged, refuse};

pub struct Target {
    receipt: PathBuf,
    evidence: PathBuf,
    reserved: Cell<bool>,
}

impl Target {
    pub fn evidence(&self) -> &Path {
        &self.evidence
    }
}

fn absent(path: &Path) -> Judged<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(refuse(format!("{} exists", path.display()))),
        Err(error) => Err(refuse(format!("{}: {error}", path.display()))),
    }
}

/// `file` must end with a filename in a directory that resolves outside the canonical `root`.
/// `target` rejects any existing entry at `file`, including a dangling symlink.
pub fn target(root: &Path, file: &Path) -> Judged<Target> {
    let written = file.as_os_str().as_bytes();
    let last = written
        .rsplit(|&byte| byte == b'/')
        .next()
        .unwrap_or_default();
    let name = file
        .file_name()
        .filter(|name| name.as_bytes() == last)
        .ok_or_else(|| refuse(format!("the receipt {} names no file", file.display())))?;
    let parent = match file.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let resolve = |path: &Path, what: &str| {
        path.canonicalize()
            .map_err(|error| refuse(format!("{what} {}: {error}", path.display())))
    };
    let root = resolve(root, "the root")?;
    let parent = resolve(parent, "the receipt's directory")?;
    if parent.starts_with(&root) {
        return Err(refuse(format!(
            "the receipt {} lies in the root",
            file.display()
        )));
    }
    let receipt = parent.join(name);
    let mut evidence = receipt.clone().into_os_string();
    evidence.push(".evidence");
    let evidence = PathBuf::from(evidence);
    absent(&receipt)?;
    Ok(Target {
        receipt,
        evidence,
        reserved: Cell::new(false),
    })
}

pub fn reserve(target: &Target) -> Judged<()> {
    DirBuilder::new()
        .mode(0o700)
        .create(&target.evidence)
        .map_err(|error| refuse(format!("{}: {error}", target.evidence.display())))?;
    target.reserved.set(true);
    Ok(())
}

fn text(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("a JSON value serializes");
    text.push('\n');
    text
}

pub fn record(dir: &Path, value: &Value) -> Judged<()> {
    crate::phase::write(&dir.join("record.json"), &text(value))
}

/// Links the open, unnamed file `staged` at `path`. `linkat` fails if an entry already exists
/// at `path`.
fn link(staged: &File, path: &Path) -> io::Result<()> {
    let from = CString::new(format!("/proc/self/fd/{}", staged.as_raw_fd()))?;
    let to = CString::new(path.as_os_str().as_bytes())?;
    let (at, follow) = (libc::AT_FDCWD, libc::AT_SYMLINK_FOLLOW);
    // SAFETY: both names are NUL-terminated paths that outlive the call.
    if unsafe { libc::linkat(at, from.as_ptr(), at, to.as_ptr(), follow) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn publish(target: &Target, value: &Value) -> Judged<()> {
    let path = &target.receipt;
    let fail = |step: &'static str| {
        move |error: io::Error| refuse(format!("the receipt {}: {step}: {error}", path.display()))
    };
    let parent = path.parent().unwrap_or(Path::new("/"));
    let dir = File::open(parent).map_err(fail("its directory"))?;
    if target.reserved.get() {
        File::open(&target.evidence)
            .and_then(|evidence| evidence.sync_all())
            .and_then(|()| dir.sync_all())
            .map_err(fail("the evidence directory"))?;
    }
    let mut staged = File::options()
        .write(true)
        .mode(0o644)
        .custom_flags(libc::O_TMPFILE)
        .open(parent)
        .map_err(fail("an unnamed file"))?;
    staged
        .write_all(text(value).as_bytes())
        .and_then(|()| staged.sync_all())
        .map_err(fail("writing"))?;
    link(&staged, path).map_err(fail("linking"))?;
    dir.sync_all().map_err(|error| {
        refuse(format!(
            "the receipt {} stands, and its directory did not sync: {error}",
            path.display()
        ))
    })
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
