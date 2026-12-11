//! Files of the state directory: published by an exclusive create and a rename, read through one descriptor.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::binding::{self, Files};

pub(crate) const OWNER: &str = "cell-owner";
pub(crate) const OWNER_LIMIT: usize = 1 << 20;
pub(crate) const SCOPE: &str = "cell-owner-scope";
pub(crate) const SCOPE_LIMIT: usize = 4096;
pub(crate) const TEXT_LIMIT: usize = 1 << 20;
pub(crate) const AUTHORIZATION_LIMIT: usize = OWNER_LIMIT;

pub(crate) fn sync_directory(dir: &Path) -> io::Result<()> {
    Files::sync_directory_of(&dir.join(OWNER))
}

/// `publish` replaces a regular file in full and returns `AlreadyExists` for any other existing entry. A `NotFound` lookup result allows creation; `publish` propagates all other lookup errors before writing.
/// It reports success only where the entry at `dir/name` after the rename has the device and inode of the file
/// it wrote. On a device or inode mismatch, seen by the writer behind its rename or by `publish` behind the
/// writer's return, `publish` returns an error and leaves the target entry in place. Callers use `replaced` to
/// distinguish that mismatch from other `publish` errors.
///
/// A failed write leaves no staging file of this call. Where the writer refuses because the staging name links
/// another file than the one it wrote, that file stays; `foreign_staging` names this refusal.
pub(crate) fn publish(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let target = dir.join(name);
    match fs::symlink_metadata(&target) {
        Ok(meta) if !meta.file_type().is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} is no regular file", target.display()),
            ));
        }
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let written = match Files::write_kept(&target, bytes) {
        Ok(written) => written,
        Err(error) => {
            if binding::install_refused(&error) {
                return Err(io::Error::other(Replaced(target)));
            }
            let foreign =
                binding::staging_refused(&error) || error.kind() == io::ErrorKind::AlreadyExists;
            if foreign {
                return Err(io::Error::new(error.kind(), ForeignStaging(error)));
            }
            binding::unstaged(&target);
            return Err(error);
        }
    };
    installed(&target, &written)
}

/// `foreign_staging` returns true for the refusal of a publish whose staging name linked another file than the
/// one it wrote. That file stands at the staging name, and a further publish under the same name would begin by
/// unlinking it.
pub(crate) fn foreign_staging(error: &io::Error) -> bool {
    (error.get_ref()).is_some_and(|payload| payload.is::<ForeignStaging>())
}

pub(crate) fn staged(dir: &Path, name: &str) -> bool {
    let staging = dir.join(format!("{name}.tmp"));
    !matches!(fs::symlink_metadata(staging), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

#[derive(Debug)]
struct ForeignStaging(io::Error);

impl fmt::Display for ForeignStaging {
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(text)
    }
}

impl std::error::Error for ForeignStaging {}

/// `installed` returns `Ok` where the entry at `path` has the device and inode of `written`, and an error of kind
/// `Other` that names `path` on a device or inode mismatch. `installed` propagates metadata lookup errors.
pub(crate) fn installed(path: &Path, written: &fs::File) -> io::Result<()> {
    let (entry, file) = (fs::symlink_metadata(path)?, written.metadata()?);
    if (entry.dev(), entry.ino()) != (file.dev(), file.ino()) {
        return Err(io::Error::other(Replaced(path.to_owned())));
    }
    Ok(())
}

/// `Replaced` is the payload of `installed`'s mismatch error, so `replaced` tells that error from every other
/// error of kind `Other`.
#[derive(Debug)]
struct Replaced(PathBuf);

impl fmt::Display for Replaced {
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.0.display();
        write!(text, "{path} is another entry than the file written")
    }
}

impl std::error::Error for Replaced {}

/// `replaced` returns true for the device or inode mismatch reported by `installed`.
pub(crate) fn replaced(error: &io::Error) -> bool {
    (error.get_ref()).is_some_and(|payload| payload.is::<Replaced>())
}

fn holds(
    dir: &Path,
    name: &str,
    limit: usize,
    own: impl FnOnce(&[u8]) -> bool,
) -> io::Result<bool> {
    let path = dir.join(name);
    let unread =
        |error: io::Error| io::Error::new(error.kind(), format!("{}: {error}", path.display()));
    match read_bounded(dir, name, limit).map_err(unread)? {
        None => Ok(false),
        Some(held) if own(&held) => Ok(true),
        Some(_) => Err(io::Error::other(Replaced(path))),
    }
}

/// The read by `holds` and the unlink by `remove` are separate steps, so an entry that replaces `dir/name`
/// between them is unlinked.
pub(crate) fn remove_written(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    match holds(dir, name, bytes.len(), |held| held == bytes)? {
        true => remove(dir, name),
        false => sync_directory(dir),
    }
}

pub(crate) fn read_bounded(dir: &Path, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(name))
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let kind = file.metadata()?.file_type();
    if !kind.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} is no regular file"),
        ));
    }
    let mut bytes = Vec::new();
    file.take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

pub(crate) fn read(dir: &Path, name: &str) -> io::Result<Option<String>> {
    let Some(bytes) = read_bounded(dir, name, TEXT_LIMIT)? else {
        return Ok(None);
    };
    if bytes.len() > TEXT_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} is longer than {TEXT_LIMIT} bytes"),
        ));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub(crate) fn remove(dir: &Path, name: &str) -> io::Result<()> {
    binding::removed(dir, name)
}

pub(crate) fn retire(dir: &Path, name: &str) -> io::Result<()> {
    match fs::symlink_metadata(dir.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
        Ok(_) => publish(dir, name, b"")?,
    }
    remove(dir, name)
}

pub(crate) fn held_private(dir: &Path) -> io::Result<bool> {
    private_dir(dir, fs::metadata("/proc/self")?.uid())
}

/// `private_dir` returns `Ok(false)` where no entry stands at `dir` and `Ok(true)` for a directory of mode 0700 that `user` owns. It returns `InvalidData` for any other entry, a symbolic link at `dir` included.
pub(crate) fn private_dir(dir: &Path, user: u32) -> io::Result<bool> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if !meta.is_dir() || meta.uid() != user || meta.mode() & 0o7777 != 0o700 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is no private directory", dir.display()),
        ));
    }
    Ok(true)
}

/// `Install` renames a staged directory onto its live name and returns `AlreadyExists` where an entry stands at the live name.
pub(crate) type Install<'i> = &'i dyn Fn(&Path, &Path) -> io::Result<()>;

pub(crate) type Filled<'f> = &'f dyn Fn(&Path) -> io::Result<bool>;

pub(crate) fn made_private(dir: &Path) -> io::Result<()> {
    made_private_by(dir, &aside, &mut || std::thread::sleep(LOCK_PAUSE))
}

/// `made_private_by` preserves an existing private directory at `dir`. Before returning success, it syncs the parent and verifies that the process's user owns a mode-0700 directory at `dir`.
pub(crate) fn made_private_by(
    dir: &Path,
    install: Install<'_>,
    pause: &mut dyn FnMut(),
) -> io::Result<()> {
    let parent = dir.parent().filter(|parent| !parent.as_os_str().is_empty());
    let parent = parent.unwrap_or(Path::new("."));
    if !held_private(dir)? {
        let lock = lock_file(dir, fs::metadata("/proc/self")?.uid())?;
        locked_by(&lock, pause)?;
        let built = held_private(dir).and_then(|stands| match stands {
            true => Ok(()),
            false => staged_into(dir, install),
        });
        let released = lock.unlock();
        built?;
        released?;
    }
    fs::File::open(parent)?.sync_all()?;
    match held_private(dir)? {
        true => Ok(()),
        false => Err(io::ErrorKind::NotFound.into()),
    }
}

const LOCK_TRIES: u32 = 100;
const LOCK_PAUSE: std::time::Duration = std::time::Duration::from_millis(10);

/// `locked_by` makes up to `LOCK_TRIES` attempts to acquire an exclusive lock on `file` and calls `pause` after each contended attempt except the last. It returns `WouldBlock` if the final attempt encounters contention.
pub(crate) fn locked_by(file: &fs::File, pause: &mut dyn FnMut()) -> io::Result<()> {
    for _ in 1..LOCK_TRIES {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(fs::TryLockError::WouldBlock) => pause(),
            Err(fs::TryLockError::Error(error)) => return Err(error),
        }
    }
    Ok(file.try_lock()?)
}

/// `staged_into` applies [`cleared`] to this process's [`staging`] name, creates the staged directory there, and runs `finished` before `install`: `finished` sets mode 0700, verifies the directory with [`held_private`], and syncs it. If `finished` or `install` fails, `staged_into` attempts to remove the staged directory and propagates the original error unless it is `AlreadyExists`.
fn staged_into(dir: &Path, install: Install<'_>) -> io::Result<()> {
    let staged = staging(dir, std::process::id())?;
    cleared(&staged, fs::metadata("/proc/self")?.uid())?;
    fs::DirBuilder::new().mode(0o700).create(&staged)?;
    let built = finished(&staged).and_then(|()| install(&staged, dir));
    if let Err(error) = built {
        let _ = fs::remove_dir(&staged);
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error);
        }
    }
    Ok(())
}

/// `staging` names the directory that process `pid` builds for `dir`: `.<name>.staging.<pid>` beside it.
pub(crate) fn staging(dir: &Path, pid: u32) -> io::Result<PathBuf> {
    let mut staged = staging_prefix(dir)?;
    staged.push(pid.to_string());
    Ok(dir.with_file_name(staged))
}

pub(crate) fn lock_path(dir: &Path) -> io::Result<PathBuf> {
    let mut name = staging_prefix(dir)?;
    name.push("lock");
    Ok(dir.with_file_name(name))
}

pub(crate) fn lock_file(dir: &Path, user: u32) -> io::Result<fs::File> {
    let path = lock_path(dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != user || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is no private lock file", path.display()),
        ));
    }
    Ok(file)
}

pub(crate) fn staging_prefix(dir: &Path) -> io::Result<OsString> {
    let name = dir.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let mut prefix = OsString::from(".");
    prefix.push(name);
    prefix.push(".staging.");
    Ok(prefix)
}

/// `cleared` removes an empty directory owned by `user` at `staged`. It preserves the entry and returns `InvalidData` if metadata identifies a non-directory or a different owner, or if the directory iterator yields an entry. Errors opening the directory or reading its first entry propagate. The first-entry read precedes `remove_dir`, so the error for a non-empty directory has the kind `InvalidData` and names `staged`.
pub(crate) fn cleared(staged: &Path, user: u32) -> io::Result<()> {
    cleared_by(staged, user, &filled)
}

fn filled(dir: &Path) -> io::Result<bool> {
    Ok(fs::read_dir(dir)?.next().transpose()?.is_some())
}

pub(crate) fn cleared_by(staged: &Path, user: u32, filled: Filled<'_>) -> io::Result<()> {
    let meta = match fs::symlink_metadata(staged) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        meta => meta?,
    };
    let own = meta.is_dir() && meta.uid() == user;
    let filled = match own {
        true => filled(staged)?,
        false => true,
    };
    if filled {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is no empty staged directory", staged.display()),
        ));
    }
    fs::remove_dir(staged)
}

fn finished(staged: &Path) -> io::Result<()> {
    fs::set_permissions(staged, fs::Permissions::from_mode(0o700))?;
    if !held_private(staged)? {
        return Err(io::ErrorKind::NotFound.into());
    }
    fs::File::open(staged)?.sync_all()
}

/// `aside` uses `renameat2` with `RENAME_NOREPLACE` to rename `from` to `to`. Where `to` exists, it keeps both entries and returns `AlreadyExists`.
pub(crate) fn aside(from: &Path, to: &Path) -> io::Result<()> {
    let name = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
    let (from, to) = (name(from)?, name(to)?);
    let (cwd, flags) = (libc::AT_FDCWD, libc::RENAME_NOREPLACE);
    // SAFETY: `from` and `to` are `CString`s owned by this function, so both pointers name readable NUL-terminated strings until `renameat2` returns.
    match unsafe { libc::renameat2(cwd, from.as_ptr(), cwd, to.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
