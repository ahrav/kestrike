//! Scratch directories for tests that share a base directory with other test
//! processes.
//!
//! Test processes in separate PID namespaces can run with one temporary
//! directory, one home directory and one `/dev/shm`, and two of them can hold
//! the same PID number. A path formed from the PID is then one path for both.
//! [`own_dir`] gives each caller a directory that its call alone created.
//!
//! Mode `0o700` restricts ordinary directory access to the owner. When only
//! root and the directory's owner can rename entries on the path to it, other
//! users cannot redirect the path by renaming an entry. [`checked`] accepts a
//! base when each directory from its canonical form up to `/` is owned by
//! root or the given owner with its group and other write bits clear, or is
//! sticky and owned by root. [`temp_base`] returns the canonical form of
//! `std::env::temp_dir()` when [`checked`] accepts it, and otherwise a
//! directory under `$HOME/.tmp` that `prepare_state_dir` creates and checks.
//!
//! The integration test includes `scratch.rs` by path.

use std::fs::{self, DirBuilder, File};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

/// Name draws [`own_dir`] makes before it gives up.
const OWN_DIR_DRAWS: u32 = 16;

/// The fallback base of [`temp_base`], relative to the home directory.
pub(crate) const HOME_BASE: &str = ".tmp/kestrike-scratch";

/// `prepare_state_dir`: creates a directory where it is missing and checks
/// that only root or the given owner can reach or write it.
pub(crate) type Prepare = fn(&Path, u32) -> io::Result<()>;

/// Creates a directory of this caller's own under `base`, with `mode` before
/// the umask, and returns its path, `<prefix>-<pid>-<random>`.
///
/// The directory is made with one exclusive `mkdir`, so its path belongs to
/// this call alone, whichever PID namespace another process sharing `base`
/// runs in. A name some other entry already holds is passed over and that
/// entry is left in place. The 64-bit random part comes from `/dev/urandom`,
/// fresh for each draw.
///
/// # Panics
///
/// When `/dev/urandom` cannot be read, when `mkdir` fails for a reason other
/// than a taken name, or when [`OWN_DIR_DRAWS`] draws all find their names
/// taken.
pub(crate) fn own_dir(base: &Path, prefix: &str, mode: u32) -> PathBuf {
    let mut urandom = File::open("/dev/urandom").expect("/dev/urandom opens");
    for _ in 0..OWN_DIR_DRAWS {
        let mut random = [0; 8];
        urandom.read_exact(&mut random).expect("/dev/urandom reads");
        let path = base.join(format!(
            "{prefix}-{}-{:016x}",
            std::process::id(),
            u64::from_ne_bytes(random)
        ));
        match DirBuilder::new().mode(mode).create(&path) {
            Ok(()) => return path,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => panic!("create {}: {error}", path.display()),
        }
    }
    panic!(
        "{OWN_DIR_DRAWS} names under {} were all taken",
        base.display()
    );
}

/// Returns the canonical form of `base` where each entry from that form up
/// to `/` is a directory that root or `owner` owns with its group and other
/// write bits clear, or a sticky directory that root owns.
///
/// Canonicalization resolves each link, so the check reads the directories
/// that a path under the returned form walks. The check reads metadata alone.
///
/// # Errors
///
/// `base` when its canonical form cannot be resolved; otherwise the first
/// entry from the canonical form up to `/` whose `lstat` fails, shows another
/// file type than a directory, or meets neither arm of the rule.
pub(crate) fn checked(base: &Path, owner: u32) -> Result<PathBuf, PathBuf> {
    let canonical = fs::canonicalize(base).map_err(|_| base.to_owned())?;
    for entry in canonical.ancestors() {
        let meta = fs::symlink_metadata(entry).map_err(|_| entry.to_owned())?;
        let private = (meta.uid() == 0 || meta.uid() == owner) && meta.mode() & 0o022 == 0;
        let sticky_root = meta.uid() == 0 && meta.mode() & 0o1000 != 0;
        if !meta.is_dir() || !(private || sticky_root) {
            return Err(entry.to_owned());
        }
    }
    Ok(canonical)
}

/// Returns the base for the scratch directories of a test whose effective
/// user ID is `owner`, as [`select`] chooses it from `std::env::temp_dir()`
/// and `$HOME`.
///
/// # Panics
///
/// `temp_base` panics with the error message from [`select`] if selection fails.
pub(crate) fn temp_base(owner: u32, prepare: Prepare) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    select(&std::env::temp_dir(), home.as_deref(), owner, prepare)
        .unwrap_or_else(|refusal| panic!("{refusal}"))
}

/// Returns the canonical form of `temp` when [`checked`] accepts it for
/// `owner`. When [`checked`] refuses `temp` and `home` is absolute, `select`
/// calls `prepare` on `home.join(HOME_BASE)` with `owner` and returns the
/// canonical form that [`checked`] gives for that directory.
///
/// # Errors
///
/// Each error identifies the refused `temp` entry and the reason the
/// fallback failed: `home` is absent or relative, `prepare` fails, or
/// [`checked`] refuses the prepared directory.
pub(crate) fn select(
    temp: &Path,
    home: Option<&Path>,
    owner: u32,
    prepare: Prepare,
) -> Result<PathBuf, String> {
    let refused = match checked(temp, owner) {
        Ok(base) => return Ok(base),
        Err(entry) => entry,
    };
    let temp = format!(
        "scratch base {} refused at {}",
        temp.display(),
        refused.display()
    );
    let Some(home) = home.filter(|home| home.is_absolute()) else {
        return Err(format!("{temp}; HOME names no absolute fallback"));
    };
    let fallback = home.join(HOME_BASE);
    prepare(&fallback, owner)
        .map_err(|error| format!("{temp}; fallback {}: {error}", fallback.display()))?;
    checked(&fallback, owner).map_err(|entry| {
        format!(
            "{temp}; fallback {} refused at {}",
            fallback.display(),
            entry.display()
        )
    })
}
