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
//! sticky and owned by root, and is on a file system type that
//! `local_fs::local` accepts. [`temp_base`] returns the
//! canonical form of `std::env::temp_dir()` when [`checked`] accepts it, and
//! otherwise a directory under `$HOME/.tmp` that `prepare_state_dir` creates
//! and checks.
//!
//! The integration test includes `scratch.rs` by path.

use std::ffi::CString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

#[path = "bind/local_fs.rs"]
#[allow(
    clippy::duplicate_mod,
    reason = "the integration targets that include this file by path reach `local_fs` through it"
)]
mod local_fs;

/// Name draws [`own_dir`] makes before it gives up.
const OWN_DIR_DRAWS: u32 = 16;

/// The fallback base of [`temp_base`], relative to the home directory.
pub(crate) const HOME_BASE: &str = ".tmp/kestrike-scratch";

/// This file holds the UID the kernel reports for file owners unmapped in the
/// caller's user namespace.
pub(crate) const OVERFLOW_UID: &str = "/proc/sys/kernel/overflowuid";

pub(crate) type ReadType<'a> = &'a dyn Fn(BorrowedFd<'_>) -> io::Result<local_fs::Magic>;

/// Accepts `owner` where `overflow`, the text of [`OVERFLOW_UID`], holds one
/// user ID followed by a newline and that ID differs from `owner` and from
/// root. If the overflow UID equals `owner` or `0`, that reported UID can
/// represent either the matching owner or an unmapped owner.
///
/// # Errors
///
/// The error names `owner` and shows `overflow` when parsing fails or the
/// parsed UID equals `owner` or `0`.
pub(crate) fn distinct_owner(owner: u32, overflow: Option<&str>) -> Result<(), String> {
    let parsed = overflow
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u32>().ok());
    match parsed {
        Some(id) if id != owner && id != 0 => Ok(()),
        _ => Err(format!(
            "scratch owner {owner} is refused: {OVERFLOW_UID} reads {overflow:?}"
        )),
    }
}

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

/// Returns the canonical form of `base` where each entry from `/` down to
/// that form is a directory that root or `owner` owns with its group and
/// other write bits clear, or a sticky directory that root owns.
///
/// Canonicalization makes [`checked_on`] check the resolved `base` and its
/// ancestors. [`checked_on`] passes the same directory descriptor to
/// [`admitted`] and, on acceptance, to the next `level_below` call.
///
/// # Errors
///
/// [`checked`] returns the error path from [`checked_on`]: [`OVERFLOW_UID`]
/// for a refused `owner`, `base` on canonicalization failure, or the first
/// level that fails to open or pass [`admitted`].
#[allow(
    dead_code,
    reason = "the integration targets that include this file by path reach `checked_on` through `select` alone"
)]
pub(crate) fn checked(base: &Path, owner: u32) -> Result<PathBuf, PathBuf> {
    checked_on(base, owner, &local_fs::type_of)
}

/// [`checked_on`] opens `/` with [`LEVEL`] and passes each child name to
/// `level_below` with the admitted parent's descriptor.
pub(crate) fn checked_on(
    base: &Path,
    owner: u32,
    read_type: ReadType<'_>,
) -> Result<PathBuf, PathBuf> {
    let overflow = fs::read_to_string(OVERFLOW_UID).ok();
    distinct_owner(owner, overflow.as_deref()).map_err(|_| PathBuf::from(OVERFLOW_UID))?;
    let canonical = fs::canonicalize(base).map_err(|_| base.to_owned())?;
    let mut level = PathBuf::new();
    let mut held: Option<File> = None;
    for component in canonical.components() {
        level.push(component);
        let opened = match (&held, component) {
            (None, Component::RootDir) => {
                OpenOptions::new().read(true).custom_flags(LEVEL).open("/")
            }
            (Some(parent), Component::Normal(name)) => level_below(parent, name),
            _ => Err(ErrorKind::InvalidInput.into()),
        };
        let file = opened
            .ok()
            .filter(|file| admitted(file, owner, read_type))
            .ok_or_else(|| level.clone())?;
        held = Some(file);
    }
    Ok(canonical)
}

/// A successful [`LEVEL`] open yields an `O_PATH` descriptor for the
/// directory named by the final component itself.
const LEVEL: libc::c_int = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;

fn level_below(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    let name =
        CString::new(name.as_bytes()).map_err(|_| io::Error::from(ErrorKind::InvalidInput))?;
    // SAFETY: `name` is NUL-terminated and outlives the call, the borrow of
    // `parent` keeps its descriptor open through it, and `openat` reads no
    // mode argument without `O_CREAT` or `O_TMPFILE`.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), LEVEL | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a nonnegative result is a descriptor this process now owns.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn admitted(level: &File, owner: u32, read_type: ReadType<'_>) -> bool {
    if !read_type(level.as_fd()).is_ok_and(local_fs::local) {
        return false;
    }
    let Ok(meta) = level.metadata() else {
        return false;
    };
    let private = (meta.uid() == 0 || meta.uid() == owner) && meta.mode() & 0o022 == 0;
    let sticky_root = meta.uid() == 0 && meta.mode() & 0o1000 != 0;
    meta.is_dir() && (private || sticky_root)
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
/// fallback failed: `home` is absent or relative, [`checked`] refuses the
/// fallback's deepest existing level, `prepare` fails, or [`checked`]
/// refuses the prepared directory.
pub(crate) fn select(
    temp: &Path,
    home: Option<&Path>,
    owner: u32,
    prepare: Prepare,
) -> Result<PathBuf, String> {
    select_on(temp, home, owner, prepare, &local_fs::type_of)
}

pub(crate) fn select_on(
    temp: &Path,
    home: Option<&Path>,
    owner: u32,
    prepare: Prepare,
    read_type: ReadType<'_>,
) -> Result<PathBuf, String> {
    let overflow = fs::read_to_string(OVERFLOW_UID).ok();
    distinct_owner(owner, overflow.as_deref())?;
    let refused = match checked_on(temp, owner, read_type) {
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
    let existing = fallback
        .ancestors()
        .find(|level| fs::symlink_metadata(level).is_ok())
        .ok_or_else(|| {
            format!(
                "{temp}; fallback {} has no resolvable level",
                fallback.display()
            )
        })?;
    let refused_at = |entry: PathBuf| {
        format!(
            "{temp}; fallback {} refused at {}",
            fallback.display(),
            entry.display()
        )
    };
    checked_on(existing, owner, read_type).map_err(refused_at)?;
    prepare(&fallback, owner)
        .map_err(|error| format!("{temp}; fallback {}: {error}", fallback.display()))?;
    checked_on(&fallback, owner, read_type).map_err(refused_at)
}
