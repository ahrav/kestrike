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
    scratch_in(root, &base)
}

/// The Cargo home a phase's cargo reads: `CARGO_HOME`, else `$HOME/.cargo`.
fn cargo_home() -> Option<PathBuf> {
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")))?;
    Some(home.canonicalize().unwrap_or(home))
}

/// Makes the scratch directory under `base`, refusing a base in the root and a Cargo
/// configuration file (`.cargo/config` or `.cargo/config.toml`) in the base or any ancestor of
/// it other than the Cargo home, since Cargo reads each such file for a build in the copy.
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
    let home = cargo_home();
    for dir in base.ancestors() {
        let cargo = dir.join(".cargo");
        if home.as_deref() == Some(cargo.as_path()) {
            continue;
        }
        for name in ["config", "config.toml"] {
            let file = cargo.join(name);
            match fs::symlink_metadata(&file) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Ok(_) => {
                    return Err(refuse(format!(
                        "the Cargo configuration {} would reach the copy's builds",
                        file.display()
                    )));
                }
                Err(error) => return Err(refuse(format!("{}: {error}", file.display()))),
            }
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
