use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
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
    let base = base
        .canonicalize()
        .map_err(|error| refuse(format!("the scratch base {}: {error}", base.display())))?;
    if base.starts_with(root) {
        return Err(refuse(format!(
            "the scratch base {} lies in the root",
            base.display()
        )));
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
