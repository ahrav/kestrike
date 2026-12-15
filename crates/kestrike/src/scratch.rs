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
//! sticky and owned by root, and each FUSE mount that holds that canonical
//! form names root or the owner as its `user_id`. [`temp_base`] returns the
//! canonical form of `std::env::temp_dir()` when [`checked`] accepts it, and
//! otherwise a directory under `$HOME/.tmp` that `prepare_state_dir` creates
//! and checks.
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

/// This file holds the UID the kernel reports for file owners unmapped in the
/// caller's user namespace.
pub(crate) const OVERFLOW_UID: &str = "/proc/sys/kernel/overflowuid";

/// This file lists the mounts of the caller's mount namespace, one per line.
pub(crate) const MOUNT_INFO: &str = "/proc/self/mountinfo";

/// Each call returns the bytes read from [`MOUNT_INFO`], or `None` if the
/// read fails.
pub(crate) type MountTable<'a> = &'a dyn Fn() -> Option<Vec<u8>>;

fn mount_info() -> Option<Vec<u8>> {
    fs::read(MOUNT_INFO).ok()
}

/// `mountinfo` supplies the bytes of [`MOUNT_INFO`]. [`trusted_mounts`]
/// accepts `canonical` when each FUSE mount containing `canonical` has
/// `user_id` 0 or `owner`. A FUSE server reports the owner and mode of each
/// entry it serves, so the account that runs it decides what [`checked`]
/// reads below its mount point.
///
/// The kernel escapes space, tab, line feed and backslash in a mount point
/// and writes every other byte unchanged, so `trusted_mounts` compares the
/// decoded mount point with `canonical` as bytes.
///
/// # Errors
///
/// `trusted_mounts` returns [`MOUNT_INFO`] for `None`, for a line with no
/// ` - ` separator or fewer than five fields before it, and for a FUSE mount
/// point that `unescaped` cannot decode. It returns the mount point of the
/// first FUSE mount that holds `canonical` and whose `user_id` is absent,
/// repeated, malformed, or another account's.
pub(crate) fn trusted_mounts(
    canonical: &Path,
    owner: u32,
    mountinfo: Option<&[u8]>,
) -> Result<(), PathBuf> {
    let malformed = || PathBuf::from(MOUNT_INFO);
    let mountinfo = mountinfo.ok_or_else(malformed)?;
    for line in mountinfo.split_inclusive(|byte| *byte == b'\n') {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let behind = line
            .windows(3)
            .position(|window| window == b" - ")
            .ok_or_else(malformed)?;
        let (mount, filesystem) = (&line[..behind], &line[behind + 3..]);
        let point = mount
            .split(|byte| *byte == b' ')
            .nth(4)
            .ok_or_else(malformed)?;
        let mut filesystem = filesystem.split(|byte| *byte == b' ');
        let kind = filesystem.next().unwrap_or_default();
        let served = [&b"fuse"[..], b"fuseblk"].iter().any(|name| {
            kind.strip_prefix(*name)
                .is_some_and(|subtype| subtype.is_empty() || subtype.starts_with(b"."))
        });
        if !served {
            continue;
        }
        let point = unescaped(point).ok_or_else(malformed)?;
        if !canonical.starts_with(&point) {
            continue;
        }
        let mut ids = filesystem
            .nth(1)
            .into_iter()
            .flat_map(|options| options.split(|byte| *byte == b','))
            .filter_map(|option| option.strip_prefix(b"user_id="));
        let server = ids
            .next()
            .filter(|_| ids.next().is_none())
            .and_then(|id| std::str::from_utf8(id).ok())
            .and_then(|id| id.parse::<u32>().ok());
        if !matches!(server, Some(id) if id == 0 || id == owner) {
            return Err(point);
        }
    }
    Ok(())
}

/// `unescaped` decodes a mount point of [`MOUNT_INFO`]. Each backslash
/// precedes three bytes that parse as a base-8 `u8`, the byte it stands for.
fn unescaped(bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut path = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte != b'\\' {
            path.push(byte);
            at += 1;
            continue;
        }
        let digits = bytes.get(at + 1..at + 4)?;
        let text = std::str::from_utf8(digits).ok()?;
        path.push(u8::from_str_radix(text, 8).ok()?);
        at += 4;
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(path)))
}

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
/// Canonicalization resolves each link, so the check reads the directories
/// that a path under the returned form walks. `checked` reads each entry only
/// after its ancestors pass. It reads [`MOUNT_INFO`] after the walk, so
/// [`trusted_mounts`] judges a table that lists a mount the walk's own
/// lookups brought up.
///
/// # Errors
///
/// [`OVERFLOW_UID`] where [`distinct_owner`] refuses `owner`; `base` when
/// canonicalization fails; the first entry from `/` down to the canonical
/// form whose `lstat` fails, reports a non-directory, or meets neither arm
/// of the rule; otherwise the error of [`trusted_mounts`].
#[allow(
    dead_code,
    reason = "the integration targets that include this file by path reach `checked_on` through `select` alone"
)]
pub(crate) fn checked(base: &Path, owner: u32) -> Result<PathBuf, PathBuf> {
    checked_on(base, owner, &mount_info)
}

pub(crate) fn checked_on(
    base: &Path,
    owner: u32,
    mountinfo: MountTable<'_>,
) -> Result<PathBuf, PathBuf> {
    let overflow = fs::read_to_string(OVERFLOW_UID).ok();
    distinct_owner(owner, overflow.as_deref()).map_err(|_| PathBuf::from(OVERFLOW_UID))?;
    let canonical = fs::canonicalize(base).map_err(|_| base.to_owned())?;
    let chain: Vec<&Path> = canonical.ancestors().collect();
    for entry in chain.into_iter().rev() {
        let meta = fs::symlink_metadata(entry).map_err(|_| entry.to_owned())?;
        let private = (meta.uid() == 0 || meta.uid() == owner) && meta.mode() & 0o022 == 0;
        let sticky_root = meta.uid() == 0 && meta.mode() & 0o1000 != 0;
        if !meta.is_dir() || !(private || sticky_root) {
            return Err(entry.to_owned());
        }
    }
    trusted_mounts(&canonical, owner, mountinfo().as_deref())?;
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
/// `select` reads [`MOUNT_INFO`] for the fallback's deepest existing level
/// before `prepare` runs, and again for the prepared fallback.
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
    select_on(temp, home, owner, prepare, &mount_info)
}

pub(crate) fn select_on(
    temp: &Path,
    home: Option<&Path>,
    owner: u32,
    prepare: Prepare,
    mountinfo: MountTable<'_>,
) -> Result<PathBuf, String> {
    let overflow = fs::read_to_string(OVERFLOW_UID).ok();
    distinct_owner(owner, overflow.as_deref())?;
    let refused = match checked_on(temp, owner, mountinfo) {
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
        .and_then(|level| fs::canonicalize(level).ok())
        .ok_or_else(|| {
            format!(
                "{temp}; fallback {} has no resolvable level",
                fallback.display()
            )
        })?;
    trusted_mounts(&existing, owner, mountinfo().as_deref()).map_err(|entry| {
        format!(
            "{temp}; fallback {} refused at {}",
            fallback.display(),
            entry.display()
        )
    })?;
    prepare(&fallback, owner)
        .map_err(|error| format!("{temp}; fallback {}: {error}", fallback.display()))?;
    checked_on(&fallback, owner, mountinfo).map_err(|entry| {
        format!(
            "{temp}; fallback {} refused at {}",
            fallback.display(),
            entry.display()
        )
    })
}
