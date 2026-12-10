//! Files of the state directory: published by an exclusive create and a rename or installed by a link of a file with no name, read through one descriptor, and removed by a rename aside where the removal names a file.

use std::ffi::CString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::binding::Files;

pub(crate) const OWNER: &str = "cell-owner";
pub(crate) const OWNER_LIMIT: usize = 1 << 20;
pub(crate) const SCOPE: &str = "cell-owner-scope";
pub(crate) const SCOPE_LIMIT: usize = 4096;
pub(crate) const TEXT_LIMIT: usize = 1 << 20;

pub(crate) fn sync_directory(dir: &Path) -> io::Result<()> {
    Files::sync_directory_of(&dir.join(OWNER))
}

/// `publish` replaces a regular file in full and returns an error if `dir/name` is a directory or a symbolic link.
/// It reports success only where the entry at `dir/name` after the rename has the device and inode of the file
/// it wrote. On a device or inode mismatch, `publish` returns an error and leaves the target entry in place.
/// Callers use `replaced` to distinguish that mismatch from other `publish` errors. Where the directory's sync
/// behind the rename fails and the entry at `dir/name` is the file `publish` wrote, it returns an error of the
/// sync's kind that `unsynced` reads true for; every other error leaves the writer of the entry unknown.
pub(crate) fn publish(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let target = dir.join(name);
    if let Ok(meta) = fs::symlink_metadata(&target)
        && !meta.file_type().is_file()
    {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} is no regular file", target.display()),
        ));
    }
    let (written, synced) = Files::write_renamed(&target, bytes).inspect_err(|_| {
        let mut staged = target.clone().into_os_string();
        staged.push(".tmp");
        let _ = fs::remove_file(staged);
    })?;
    match (synced, installed(&target, &written)) {
        (Ok(()), own) => own,
        (Err(error), Ok(())) => Err(io::Error::new(error.kind(), Unsynced(target, error))),
        (Err(_), Err(other)) if replaced(&other) => Err(other),
        (Err(error), Err(_)) => Err(error),
    }
}

/// `Unsynced` is the payload of `publish`'s error for a failed directory sync behind a rename that left the
/// written file at the path.
#[derive(Debug)]
struct Unsynced(PathBuf, io::Error);

impl fmt::Display for Unsynced {
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (path, error) = (self.0.display(), &self.1);
        write!(text, "{path} holds the file written, unsynced: {error}")
    }
}

impl std::error::Error for Unsynced {}

/// `unsynced` returns true for the error of a `publish` whose written file stood at its name behind the rename
/// and whose directory sync failed.
pub(crate) fn unsynced(error: &io::Error) -> bool {
    (error.get_ref()).is_some_and(|payload| payload.is::<Unsynced>())
}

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

/// `another` is the error for an entry of another writer that stands at `dir/name`, which `replaced` reads true for.
pub(crate) fn another(dir: &Path, name: &str) -> io::Error {
    io::Error::other(Replaced(dir.join(name)))
}

/// `replaced` returns true for the device or inode mismatch reported by `installed`.
pub(crate) fn replaced(error: &io::Error) -> bool {
    (error.get_ref()).is_some_and(|payload| payload.is::<Replaced>())
}

#[cfg(test)]
thread_local! {
    /// `PLACING` runs once between an install's file sync and its link.
    pub(crate) static PLACING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    /// `REFUSED` fails an install's next link with this errno, ahead of the call.
    pub(crate) static REFUSED: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// `TAKING` runs once between a removal's check of the entry at the name and its rename of that entry.
    pub(crate) static TAKING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// A held install's key: the device and inode of its directory, and its name.
type Key = (u64, u64, String);

/// `HELD` keeps the open file of each entry that [`lodged_held`] installed in this process, under the key of its
/// directory and name, until [`remove_own`] takes it or a later held install under the same key replaces it.
/// [`own`] and [`remove_own`] compare the entry at the name with that file, so the comparison reads no second name.
static HELD: Mutex<Vec<(Key, fs::File)>> = Mutex::new(Vec::new());

fn key(dir: &Path, name: &str) -> io::Result<Key> {
    let meta = fs::metadata(dir)?;
    Ok((meta.dev(), meta.ino(), name.to_owned()))
}

fn held() -> MutexGuard<'static, Vec<(Key, fs::File)>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

fn hold(key: Key, file: fs::File) {
    let mut held = held();
    held.retain(|(of, _)| *of != key);
    held.push((key, file));
}

fn released(key: &Key) -> Option<fs::File> {
    let mut held = held();
    let at = held.iter().position(|(of, _)| of == key)?;
    Some(held.swap_remove(at).1)
}

/// `lodged` returns `true` where `dir/name` holds the synced file it wrote. An entry that stands at `dir/name` when
/// `lodged` links its file there stays in place, and `lodged` returns `false`. The file has no name until that
/// link, so `lodged` reads, replaces and removes no other entry of `dir`.
pub(crate) fn lodged(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<bool> {
    match linked(dir, name, bytes)? {
        Some(file) => settled(dir, name, &file).map(|()| true),
        None => sync_directory(dir).map(|()| false),
    }
}

/// `lodged_held` installs as [`lodged`] does and, where it links its file to `dir/name`, keeps the file open in
/// this process. [`own`] reads the entry at `dir/name` as this writer's while it is that file. The file stays held
/// behind an error that leaves it at `dir/name`, so [`remove_own`] removes it.
pub(crate) fn lodged_held(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<bool> {
    let key = key(dir, name)?;
    let Some(file) = linked(dir, name, bytes)? else {
        return sync_directory(dir).map(|()| false);
    };
    let settled = settled(dir, name, &file);
    if !settled.as_ref().is_err_and(gone) {
        hold(key, file);
    }
    settled.map(|()| true)
}

/// `gone` reads true for the two errors of [`installed`] that say the name no longer holds the file.
fn gone(error: &io::Error) -> bool {
    replaced(error) || error.kind() == io::ErrorKind::NotFound
}

/// `linked` writes and syncs `bytes` in a file of `dir` that has no name and links that file at `dir/name` by its
/// descriptor. It returns the file where it made the link, and `None` where an entry stood at the name.
fn linked(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<Option<fs::File>> {
    let mut file = OpenOptions::new()
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE)
        .open(dir)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    #[cfg(test)]
    if let Some(between) = PLACING.take() {
        between();
    }
    #[cfg(test)]
    if let Some(errno) = REFUSED.take() {
        return Err(io::Error::from_raw_os_error(errno));
    }
    match super::ledger::linked(&file, &dir.join(name)) {
        Ok(()) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(None),
        Err(error) => Err(error),
    }
}

/// `settled` syncs `dir` and returns `Ok` where `dir/name` then holds `file`.
fn settled(dir: &Path, name: &str, file: &fs::File) -> io::Result<()> {
    sync_directory(dir)?;
    installed(&dir.join(name), file)
}

fn entry(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// `own` returns true where `dir/name` is the file that [`lodged_held`] installed there in this process. A writer
/// that puts its own file at `dir/name` gives that name another inode, so `own` reads false.
pub(crate) fn own(dir: &Path, name: &str) -> io::Result<bool> {
    let key = key(dir, name)?;
    let held = held();
    let Some((_, file)) = held.iter().find(|(of, _)| *of == key) else {
        return Ok(false);
    };
    match installed(&dir.join(name), file) {
        Ok(()) => Ok(true),
        Err(error) if gone(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

/// `remove_own` removes `dir/name` where it is the file [`lodged_held`] installed there in this process, by
/// [`unlinked`]. Where another entry stands at `dir/name` it leaves that entry and returns the error that
/// [`replaced`] reads true for. Behind any other error the file stays held while `dir/name` still is that file.
pub(crate) fn remove_own(dir: &Path, name: &str) -> io::Result<()> {
    let key = key(dir, name)?;
    let Some(file) = released(&key) else {
        return match entry(&dir.join(name))? {
            None => Ok(()),
            Some(_) => Err(another(dir, name)),
        };
    };
    match unlinked(dir, name, &file) {
        Ok(_) => Ok(()),
        Err(error) => {
            if installed(&dir.join(name), &file).is_ok() {
                hold(key, file);
            }
            Err(error)
        }
    }
}

/// `aside` renames `from` to `to` and replaces nothing: an entry at `to` fails the call with `AlreadyExists`.
pub(crate) fn aside(from: &Path, to: &Path) -> io::Result<()> {
    let name = |path: &Path| CString::new(path.as_os_str().as_bytes());
    let (from, to) = (name(from)?, name(to)?);
    let (cwd, flags) = (libc::AT_FDCWD, libc::RENAME_NOREPLACE);
    // SAFETY: `from` and `to` are `CString`s owned by this function, so both pointers name readable NUL-terminated strings until `renameat2` returns.
    match unsafe { libc::renameat2(cwd, from.as_ptr(), cwd, to.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `unlinked` removes the entry at `dir/name` where it is `file` and returns whether it removed one; an absent
/// name returns `false`. An entry that is another file than `file` stays at `dir/name` and the call returns the
/// error [`replaced`] reads true for.
///
/// The removal never unlinks `dir/name`. Behind a first check of the entry it renames the entry to a name of this
/// process, `<name>.<pid>.aside`, by [`aside`], and unlinks it there only where it has the device and inode of
/// `file`. An entry that arrived at `dir/name` between the check and the rename is renamed back by `aside`, so it
/// is absent from `dir/name` between the two renames. Where an entry stands at the process's name, or at
/// `dir/name` when the entry returns, the call fails with the rename's error and the entries stay where they are.
fn unlinked(dir: &Path, name: &str, file: &fs::File) -> io::Result<bool> {
    let target = dir.join(name);
    match installed(&target, file) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }
    #[cfg(test)]
    if let Some(between) = TAKING.take() {
        between();
    }
    let taken = dir.join(format!("{name}.{}.aside", std::process::id()));
    match aside(&target, &taken) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }
    match installed(&taken, file) {
        Ok(()) => Files::discard(&taken).map(|()| true),
        Err(unread) => {
            aside(&taken, &target).map_err(|error| {
                let (taken, target) = (taken.display(), target.display());
                let kept = format!("{taken} keeps the entry taken from {target}: {error}");
                io::Error::new(error.kind(), kept)
            })?;
            sync_directory(dir)?;
            Err(match replaced(&unread) {
                true => another(dir, name),
                false => unread,
            })
        }
    }
}

/// `remove_read` opens `dir/name` once. Where `stale` accepts the bytes read through that descriptor, at most
/// `limit` of them, it removes the entry by [`unlinked`] while the entry is that file, and returns whether it
/// removed it.
pub(crate) fn remove_read(
    dir: &Path,
    name: &str,
    limit: usize,
    stale: impl FnOnce(&[u8]) -> bool,
) -> io::Result<bool> {
    let Some((file, bytes)) = opened(dir, name, limit)? else {
        return Ok(false);
    };
    if bytes.len() > limit || !stale(&bytes) {
        return Ok(false);
    }
    match unlinked(dir, name, &file) {
        Err(error) if replaced(&error) => Ok(false),
        removed => removed,
    }
}

pub(crate) fn read_bounded(dir: &Path, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    Ok(opened(dir, name, limit)?.map(|(_, bytes)| bytes))
}

/// `opened` returns the regular file at `dir/name` with at most `limit + 1` of its bytes, read through the returned
/// descriptor, or `None` where the name is absent.
fn opened(dir: &Path, name: &str, limit: usize) -> io::Result<Option<(fs::File, Vec<u8>)>> {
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
    (&file)
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok(Some((file, bytes)))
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
    match Files::discard(&dir.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => sync_directory(dir),
        done => done,
    }
}

pub(crate) fn retire(dir: &Path, name: &str) -> io::Result<()> {
    match fs::symlink_metadata(dir.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
        Ok(_) => publish(dir, name, b"")?,
    }
    remove(dir, name)
}
