//! Files of the state directory: published by an exclusive create and a rename or installed by a link of a file with no name, read through one descriptor, and removed by a rename aside where the removal names a file.
//! [`unlinked`] and [`unlinked_unsynced`] compare the device and inode at the process-specific aside name with those of `file`. After a match, they unlink whichever entry occupies the aside name at the second lookup. On a mismatch, they try to rename the entry back to `dir/name`. If the rename fails, they return an error that [`unreturned`] reads true for.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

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
/// writer's return, also where the writer's directory sync failed, `publish` returns an error and leaves the
/// target entry in place. Callers use `replaced` to distinguish that mismatch from other `publish` errors.
/// Behind every other error that `foreign_staging` reads false for, the writer of the entry at `dir/name` is
/// unknown: the rename may or may not have run.
///
/// A failed write leaves no staging file of this call. Where the writer refuses because the staging name links
/// another file than the one it wrote, that file stays; `foreign_staging` names this refusal.
pub(crate) fn publish(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    published(dir, name, bytes).1
}

/// `published` is the write of [`publish`] with the written file returned beside its result. The file is the
/// one this call wrote, returned where the writer handed it back: beside success, beside an error of this
/// call's own look behind the writer's return, and beside an error of the writer that follows its rename. It is
/// `None` behind an error ahead of a completed rename. An error that [`replaced`] reads true for says that one
/// look at `dir/name` behind the rename, the writer's or this call's own, read another device or inode than the
/// returned file's; it says nothing of the entry at `dir/name` when the call returns.
///
/// This call looks at `dir/name` wherever the writer handed the file back. Behind an error of the writer that
/// follows its rename, that of a failed directory sync or a failed unlock among them, a mismatch is returned in that
/// error's place, so
/// the caller does not learn of the writer's error. An absent name and a look that fails are no mismatch: the
/// writer's error is returned behind them, a mismatch that the writer saw included. Where the writer's look
/// itself failed, that error is the look's, or the directory sync's where that failed as well.
pub(crate) fn published(
    dir: &Path,
    name: &str,
    bytes: &[u8],
) -> (Option<fs::File>, io::Result<()>) {
    let target = dir.join(name);
    match fs::symlink_metadata(&target) {
        Ok(meta) if !meta.file_type().is_file() => {
            let held = format!("{} is no regular file", target.display());
            return (
                None,
                Err(io::Error::new(io::ErrorKind::AlreadyExists, held)),
            );
        }
        Err(error) if error.kind() != io::ErrorKind::NotFound => return (None, Err(error)),
        _ => {}
    }
    // An `AlreadyExists` that follows the rename would read as a staging conflict as well. No open or sync of a
    // directory is known to return it.
    let refused = |error: io::Error| {
        if binding::install_refused(&error) {
            return io::Error::other(Replaced(target.clone()));
        }
        let foreign =
            binding::staging_refused(&error) || error.kind() == io::ErrorKind::AlreadyExists;
        if foreign {
            return io::Error::new(error.kind(), ForeignStaging(error));
        }
        error
    };
    match binding::written(&target, bytes) {
        Err(error) => (None, Err(refused(error))),
        Ok((written, Err(error))) => {
            let another = installed(&target, &written).err().filter(replaced);
            let error = another.unwrap_or_else(|| refused(error));
            (Some(written), Err(error))
        }
        Ok((written, Ok(()))) => {
            let installed = installed(&target, &written);
            (Some(written), installed)
        }
    }
}

/// `named` opens the entry at `dir/name` itself, with no link followed, on a descriptor that reads no byte of it
/// (`O_PATH`): the descriptor names the entry by its device and inode, a link's own included, for a later
/// [`unlinked`]. It returns `None` for an absent name, for a directory, which no unlink removes, and where the
/// open or the read of the entry's type fails.
pub(crate) fn named(dir: &Path, name: &str) -> Option<fs::File> {
    let flags = libc::O_PATH | libc::O_NOFOLLOW;
    let entry = (OpenOptions::new().read(true).custom_flags(flags)).open(dir.join(name));
    entry
        .ok()
        .filter(|entry| entry.metadata().is_ok_and(|meta| !meta.is_dir()))
}

/// `foreign_staging` returns true for either staging-name conflict: a publish whose staging name linked another
/// file than the one it wrote, or a [`lodged_first`] that found an entry there ahead of its install. That entry
/// stands at the staging name, and it refuses a further publish under the same name while it stands there.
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

/// `another` is the error for an entry of another writer that stands at `dir/name`, which `replaced` reads true for.
pub(crate) fn another(dir: &Path, name: &str) -> io::Error {
    io::Error::other(Replaced(dir.join(name)))
}

/// `replaced` returns true for the device or inode mismatch reported by `installed`.
pub(crate) fn replaced(error: &io::Error) -> bool {
    (error.get_ref()).is_some_and(|payload| payload.is::<Replaced>())
}

/// `unlinked_by` returns an error carrying `RestoredUnsynced` when it takes aside a different file, renames that
/// file back to its name, and the directory sync behind the rename fails.
#[derive(Debug)]
struct RestoredUnsynced(PathBuf, io::Error);

impl fmt::Display for RestoredUnsynced {
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (path, error) = (self.0.display(), &self.1);
        write!(
            text,
            "{path} is another entry than the file written, and the directory sync behind its return failed: {error}"
        )
    }
}

impl std::error::Error for RestoredUnsynced {}

/// `restored_unsynced` identifies a directory sync failure after `unlinked_by` restores a different file to its
/// original name.
pub(crate) fn restored_unsynced(error: &io::Error) -> bool {
    (error.get_ref()).is_some_and(|payload| payload.is::<RestoredUnsynced>())
}

/// `unlinked_by` returns an error carrying `Unreturned` when `installed` or `decides` returns an error and
/// `returned` fails. The payload holds what the comparison found and the rename error.
#[derive(Debug)]
struct Unreturned(String, io::Error);

impl fmt::Display for Unreturned {
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (found, error) = (&self.0, &self.1);
        write!(text, "{found}, and its return failed: {error}")
    }
}

impl std::error::Error for Unreturned {}

/// `unreturned` identifies errors from `unlinked_by` when `installed` or `decides` fails and `returned` then fails
/// to rename `taken` back to `target`.
pub(crate) fn unreturned(error: &io::Error) -> bool {
    (error.get_ref()).is_some_and(|payload| payload.is::<Unreturned>())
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
    /// After `aside` moves the entry, `unlinked_by` takes the callback stored in `COMPARING` and runs it before
    /// the comparison at the aside name.
    pub(crate) static COMPARING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    /// After `installed` succeeds at the aside name, `unlinked_by` takes the callback stored in `DISCARDING` and
    /// runs it before `discard`.
    pub(crate) static DISCARDING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    /// After the comparison at the aside name fails, `unlinked_by` takes the callback stored in `RETURNING` and
    /// runs it before the rename back to `dir/name`.
    pub(crate) static RETURNING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    /// `UNSEEN` fails the next look by which an attempt at the record of this name takes a reported file, with this errno.
    pub(crate) static UNSEEN: std::cell::RefCell<Option<(String, i32)>> =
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

/// `lodged` returns `Ok(true)` when the directory sync succeeds and the subsequent check finds the linked file at
/// `dir/name`. Where the link finds an entry at `dir/name`, `lodged` preserves that entry and returns `Ok(false)` at
/// once. The link gives the file its first name, at `dir/name`; `lodged` leaves every other entry in `dir`
/// untouched.
pub(crate) fn lodged(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<bool> {
    match linked(dir, name, bytes)? {
        Some(file) => settled(dir, name, &file).map(|()| true),
        None => Ok(false),
    }
}

/// `lodged_first` installs a record's first write and preserves existing entries. If `<name>.tmp` exists,
/// `lodged_first` returns an error recognized by [`foreign_staging`] before writing. If the link encounters an
/// existing entry or the check after the directory sync finds a different file at `dir/name`, `lodged_first`
/// returns an error recognized by [`replaced`], which takes precedence over a directory sync error.
pub(crate) fn lodged_first(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    first_published(dir, name, bytes).1
}

/// `first_published` is the write of [`lodged_first`] with the file that it linked at `dir/name` beside its result, as
/// [`published`] hands back the file that it renamed there: beside success and beside an error behind the link.
pub(crate) fn first_published(
    dir: &Path,
    name: &str,
    bytes: &[u8],
) -> (Option<fs::File>, io::Result<()>) {
    let staging = dir.join(format!("{name}.tmp"));
    let ahead = entry(&staging).and_then(|stands| match stands {
        Some(_) => {
            let held = format!("{} holds another writer's entry", staging.display());
            let held = io::Error::new(io::ErrorKind::AlreadyExists, held);
            let foreign = ForeignStaging(held);
            Err(io::Error::new(io::ErrorKind::AlreadyExists, foreign))
        }
        None => linked(dir, name, bytes),
    });
    match ahead {
        Ok(Some(file)) => {
            let settled = settled(dir, name, &file);
            (Some(file), settled)
        }
        Ok(None) => (None, Err(another(dir, name))),
        Err(error) => (None, Err(error)),
    }
}

/// What a call is to publish, and the file that its write installed there.
struct Slot {
    dir: PathBuf,
    name: String,
    file: Option<fs::File>,
    /// Whether [`Attempt::closed`] has run, behind which the slot takes no file.
    closed: bool,
}

thread_local! {
    /// The slots of the attempts that stand open on this thread, the innermost last.
    static ATTEMPTS: std::cell::RefCell<Vec<Slot>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `Attempt` is one call's try to publish the record `name` of `dir`, from [`begin`](Self::begin) to its drop. Until
/// [`closed`](Self::closed), a write of
/// that record that reports through [`reported`] leaves the file that it installed with the attempt, also
/// where the publisher around it then fails or does not return. So a cleanup acts on the file of its own call.
///
/// The ready record is such a call. The attempt stays open across both writes. A failed pending write retains its file for
/// withdrawal; after pending success the saved file closes before admission. Any file still in the slot closes when the
/// attempt ends.
///
/// The whole call runs on one thread, its publisher included, as each caller does: a write on another thread reports to
/// no attempt of this one, and the cleanup then leaves its file. The path `dir` has to name one directory for the whole
/// call, which is sure only where the caller pinned it. Where another directory took the path, the cleanup judges the
/// entry that stands in that one and says nothing of the file that was written.
///
/// A publisher that has installed no file of its own yet can leave this attempt the file of another write inside itself:
/// one of the same record, by a call whose attempt has ended, and one of another record with no attempt of its own open,
/// where the look at this record's name fails or a further link of that file stands there. A command's publisher has to
/// make no such link and no such write. An attempt that is dropped ahead of a later one closes that one's slot with its
/// own, and the later guard is then good for nothing.
#[must_use = "the attempt ends where this value drops"]
pub(crate) struct Attempt {
    /// The place of this attempt's slot among the thread's.
    depth: usize,
    _thread: std::marker::PhantomData<*const ()>,
}

impl Attempt {
    pub(crate) fn begin(dir: &Path, name: &str) -> Self {
        let slot = Slot {
            dir: dir.to_owned(),
            name: name.to_owned(),
            file: None,
            closed: false,
        };
        let depth = ATTEMPTS.with_borrow_mut(|open| {
            open.push(slot);
            open.len() - 1
        });
        Self {
            depth,
            _thread: std::marker::PhantomData,
        }
    }

    /// `withdrawn` removes the record where it is the file that this attempt's write installed, as [`unlinked`] does. An
    /// attempt whose write installed nothing removes nothing. Another entry stays at the name, with the error that
    /// [`replaced`] reads true for.
    ///
    /// # Panics
    ///
    /// Where the thread holds another count of open attempts than right behind this one's begin: one that began later still
    /// stands open, or one that began earlier was dropped ahead of this one and no other took its place.
    pub(crate) fn withdrawn(self) -> io::Result<()> {
        let (dir, name, file) = ATTEMPTS.with_borrow_mut(|open| {
            assert_eq!(open.len(), self.depth + 1, "the innermost attempt");
            let slot = &mut open[self.depth];
            (slot.dir.clone(), slot.name.clone(), slot.file.take())
        });
        match file {
            Some(file) => unlinked(&dir, &name, &file).map(drop),
            None => vacant(&dir, &name),
        }
    }

    /// `closed` closes the file that this attempt's write installed. The slot takes no file any more, and while the
    /// attempt stands it keeps the file of a later write from a caller's attempt.
    pub(crate) fn closed(&self) {
        ATTEMPTS.with_borrow_mut(|open| {
            let slot = &mut open[self.depth];
            (slot.file, slot.closed) = (None, true);
        });
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        ATTEMPTS.with_borrow_mut(|open| open.truncate(self.depth));
    }
}

/// `reported` returns the result of a write and leaves the file that it installed with the innermost [`Attempt`] of this
/// thread, where that one holds no file yet and the entry at its own directory and name is that file, by device and
/// inode and however the write spelled its target. Where the look at that entry ends in another error than that none or
/// another one stands there, it says nothing of the write, so the attempt takes the file there too, and its cleanup looks
/// again. Otherwise the returned file is closed and the slot is
/// unchanged: a publisher that installs two files of its own leaves the first one. Behind [`Attempt::closed`] the file is
/// closed at once, with no look at the entry and at no other attempt.
pub(crate) fn reported((file, written): (Option<fs::File>, io::Result<()>)) -> io::Result<()> {
    if let Some(file) = file {
        ATTEMPTS.with_borrow_mut(|open| {
            let free = |slot: &&mut Slot| slot.file.is_none() && !slot.closed;
            let Some(slot) = open.last_mut().filter(free) else {
                return;
            };
            let looked = installed(&slot.dir.join(&slot.name), &file);
            #[cfg(test)]
            let unseen =
                UNSEEN.with_borrow_mut(|unseen| unseen.take_if(|(name, _)| *name == slot.name));
            #[cfg(test)]
            let looked = match unseen {
                Some((_, errno)) => Err(io::Error::from_raw_os_error(errno)),
                None => looked,
            };
            if !looked.is_err_and(|error| gone(&error)) {
                slot.file = Some(file);
            }
        });
    }
    written
}

/// `lodged_held` installs as [`lodged`] does and, where it links its file to `dir/name`, keeps the file open in
/// this process. [`own`] reads the entry at `dir/name` as this writer's while it is that file. The file stays held
/// behind an error that leaves it at `dir/name`, so [`remove_own`] removes it.
pub(crate) fn lodged_held(dir: &Path, name: &str, bytes: &[u8]) -> Result<bool, Unlodged> {
    let unlinked = |error| Unlodged {
        linked: false,
        error,
    };
    let key = key(dir, name).map_err(unlinked)?;
    let Some(file) = linked(dir, name, bytes).map_err(unlinked)? else {
        return Ok(false);
    };
    let settled = settled(dir, name, &file);
    if !settled.as_ref().is_err_and(gone) {
        hold(key, file);
    }
    let linked = true;
    settled
        .map(|()| true)
        .map_err(|error| Unlodged { linked, error })
}

/// `linked` is true when the failed [`lodged_held`] call linked its own file at the name before `error`. A caller removes the entry through [`remove_own`] only then, since the held file under that name can belong to an earlier call.
#[derive(Debug)]
pub(crate) struct Unlodged {
    pub(crate) linked: bool,
    pub(crate) error: io::Error,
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

/// `settled` syncs `dir` and then checks that `dir/name` holds `file`. An error recognized by [`replaced`] takes
/// precedence over a sync error, and a sync error over the check's other errors.
fn settled(dir: &Path, name: &str, file: &fs::File) -> io::Result<()> {
    let synced = sync_directory(dir);
    match installed(&dir.join(name), file) {
        Err(error) if replaced(&error) => Err(error),
        checked => synced.and(checked),
    }
}

fn entry(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// `vacant` returns the error that [`replaced`] reads true for where an entry stands at `dir/name`.
fn vacant(dir: &Path, name: &str) -> io::Result<()> {
    match entry(&dir.join(name))? {
        None => Ok(()),
        Some(_) => Err(another(dir, name)),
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
        return vacant(dir, name);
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

/// `unlinked` removes the entry at `dir/name` where it is `file` and returns whether it removed one; an absent
/// name returns `false`. If the initial check finds a different file at `dir/name`, `unlinked` returns the
/// mismatch error, which [`replaced`] reads true for. If the check at the aside name finds a different file,
/// `unlinked` tries to restore the entry to `dir/name`. `unlinked` syncs `dir` behind the unlink, so an error of
/// that sync follows a completed unlink.
///
/// The removal never unlinks `dir/name`. Behind a first check of the entry it renames the entry to a name of this
/// process, `<name>.<pid>.aside`, by [`aside`], and unlinks it there only where it has the device and inode of
/// `file`. An entry that arrived at `dir/name` between the check and the rename is renamed back by `aside`, so it
/// is absent from `dir/name` between the two renames. Where an entry stands at the process's name, or at
/// `dir/name` when the entry returns, the call fails with the rename's error and the entries stay where they are.
///
/// After the comparison at the process's name matches, the removal looks up that name again to unlink it. It
/// unlinks whichever entry occupies the name at that second lookup and returns `true`.
pub(crate) fn unlinked(dir: &Path, name: &str, file: &fs::File) -> io::Result<bool> {
    unlinked_by_way(dir, (name, aside_name(name)), file)
}

/// `unlinked_unsynced` removes the entry at `dir/name` by the checks and renames of [`unlinked`]. It returns
/// `Ok(true)` after unlinking the aside name, and the caller syncs `dir`.
/// After restoring a different file to `dir/name`, `unlinked_unsynced` syncs `dir`. If the sync succeeds,
/// [`replaced`] returns `true` for the resulting error. If the sync fails, [`restored_unsynced`] returns `true` for it.
/// If the rename of a different file back to `dir/name` fails, [`unreturned`] returns `true` for the error.
pub(crate) fn unlinked_unsynced(dir: &Path, name: &str, file: &fs::File) -> io::Result<bool> {
    let names = (name, aside_name(name));
    unlinked_by(dir, names, file, &|_| Ok(true), |taken| {
        fs::remove_file(taken)
    })
}

/// `unlinked_by_way` is [`unlinked`] with `way` in the place of [`aside_name`], for a name so long that the suffix of
/// that one could pass the file system's limit.
pub(crate) fn unlinked_by_way(
    dir: &Path,
    (name, way): (&str, String),
    file: &fs::File,
) -> io::Result<bool> {
    unlinked_by(dir, (name, way), file, &|_| Ok(true), Files::discard)
}

/// `aside_name` is the name of this process that a removal takes the entry `name` aside to,
/// `<name>.<pid>.aside`. The removals of this module rename to it without replacing, so an entry that an
/// earlier process of this number left there refuses each of them. The measure's sweep ahead of a run
/// removes the record's and the samples' through this name, and the merge and the batch refuse their start
/// beside one ([`left_aside`]).
pub(crate) fn aside_name(name: &str) -> String {
    format!("{name}.{}.aside", std::process::id())
}

/// The refusal of a start beside an entry at the name aside `name`. A removal of this process number uses that name, so
/// the entry can be the only link of a file, an earlier process's own or another writer's, and a process that starts
/// holds no file to tell the two apart.
pub(crate) fn left_aside(name: &str) -> String {
    format!(
        "{name}: an entry stands at this name, which a removal of this process would use; it is left as it is"
    )
}

fn unlinked_by(
    dir: &Path,
    (name, way): (&str, String),
    file: &fs::File,
    decides: &dyn Fn(&fs::File) -> io::Result<bool>,
    discard: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<bool> {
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
    let taken = dir.join(way);
    match aside(&target, &taken) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }
    #[cfg(test)]
    if let Some(between) = COMPARING.take() {
        between();
    }
    match installed(&taken, file).and_then(|()| decides(file)) {
        Ok(true) => {
            #[cfg(test)]
            if let Some(between) = DISCARDING.take() {
                between();
            }
            discard(&taken).map(|()| true)
        }
        Ok(false) => restored(dir, &taken, &target).map(|()| false),
        Err(unread) => {
            #[cfg(test)]
            if let Some(between) = RETURNING.take() {
                between();
            }
            let foreign = replaced(&unread);
            if let Err(kept) = returned(&taken, &target) {
                let named = target.display();
                let found = match foreign {
                    true => format!("{named} is another entry than the file written"),
                    false => format!("the entry taken from {named} is unread: {unread}"),
                };
                return Err(io::Error::new(kept.kind(), Unreturned(found, kept)));
            }
            match (foreign, sync_directory(dir)) {
                (true, Ok(())) => Err(another(dir, name)),
                (true, Err(unsynced)) => {
                    let kind = unsynced.kind();
                    Err(io::Error::new(kind, RestoredUnsynced(target, unsynced)))
                }
                (false, Ok(())) => Err(unread),
                (false, Err(unsynced)) => Err(unsynced),
            }
        }
    }
}

/// `restored` uses [`aside`] to move `taken` back to `target` only if `target` is vacant, then syncs `dir`. A
/// failed rename leaves the entry at `taken` and returns an error that names both paths.
fn restored(dir: &Path, taken: &Path, target: &Path) -> io::Result<()> {
    returned(taken, target)?;
    sync_directory(dir)
}

fn returned(taken: &Path, target: &Path) -> io::Result<()> {
    aside(taken, target).map_err(|error| {
        let (taken, target) = (taken.display(), target.display());
        let kept = format!("the entry taken from {target} to {taken} was not returned: {error}");
        io::Error::new(error.kind(), kept)
    })
}

/// `remove_read` opens `dir/name` once and accepts a read through that descriptor only if its length is at most
/// `limit` and `stale` accepts its bytes. On an accepted first read it takes the entry aside by [`unlinked`] while
/// the entry is that file and reads the file again from offset 0 through the same descriptor. `remove_read`
/// removes the entry only if the second read also meets the length and `stale` checks. If the second read exceeds
/// `limit` or `stale` rejects its bytes, `remove_read` returns `Ok(false)` after the entry's successful restoration
/// to `dir/name`; a restoration error takes precedence over the read result.
pub(crate) fn remove_read(
    dir: &Path,
    name: &str,
    limit: usize,
    stale: impl Fn(&[u8]) -> bool,
) -> io::Result<bool> {
    let Some((file, bytes)) = opened(dir, name, limit)? else {
        return Ok(false);
    };
    let accepts = |bytes: &[u8]| bytes.len() <= limit && stale(bytes);
    if !accepts(&bytes) {
        return Ok(false);
    }
    let again = |file: &fs::File| head(file, limit).map(|bytes| accepts(&bytes));
    match unlinked_by(dir, (name, aside_name(name)), &file, &again, Files::discard) {
        Err(error) if replaced(&error) => Ok(false),
        removed => removed,
    }
}

pub(crate) fn read_bounded(dir: &Path, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    Ok(opened(dir, name, limit)?.map(|(_, bytes)| bytes))
}

/// `opened` returns the regular file at `dir/name` with at most `limit + 1` of its bytes, read through the returned
/// descriptor by [`head`], or `None` where the name is absent.
pub(crate) fn opened(
    dir: &Path,
    name: &str,
    limit: usize,
) -> io::Result<Option<(fs::File, Vec<u8>)>> {
    let Some(file) = unfollowed(dir, name)? else {
        return Ok(None);
    };
    let kind = file.metadata()?.file_type();
    if !kind.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} is no regular file"),
        ));
    }
    let bytes = head(&file, limit)?;
    Ok(Some((file, bytes)))
}

/// `unfollowed` pins `dir/name` with `O_PATH | O_NOFOLLOW` and reads the entry's type on the pin. It returns
/// `ELOOP` for a symbolic link. For a regular file it returns a read-only open made through the pin's
/// `/proc/thread-self/fd` path. For every other type it returns the pin, whose `metadata` answers and whose
/// reads fail with `EBADF`. Only regular files receive a data open.
pub(crate) fn unfollowed(dir: &Path, name: &str) -> io::Result<Option<fs::File>> {
    use std::os::fd::AsRawFd;
    let pin = libc::O_PATH | libc::O_NOFOLLOW;
    let pinned = match (OpenOptions::new().read(true).custom_flags(pin)).open(dir.join(name)) {
        Ok(pinned) => pinned,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let entry = pinned.metadata()?;
    if entry.file_type().is_symlink() {
        return Err(io::Error::from_raw_os_error(libc::ELOOP));
    }
    if !entry.is_file() {
        return Ok(Some(pinned));
    }
    let through = format!("/proc/thread-self/fd/{}", pinned.as_raw_fd());
    let file = (OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK)).open(through)?;
    let opened = file.metadata()?;
    match (opened.dev(), opened.ino()) == (entry.dev(), entry.ino()) {
        true => Ok(Some(file)),
        false => Err(io::Error::other(format!(
            "{name} opened as another file than the entry pinned"
        ))),
    }
}

/// `head` reads at most `limit + 1` bytes of `file` from offset 0 through its descriptor.
/// The extra byte distinguishes an oversized file from one exactly `limit` bytes long.
/// Each read names its own offset, so the offset `file` shares with its duplicates stays where it stood.
pub(crate) fn head(file: &fs::File, limit: usize) -> io::Result<Vec<u8>> {
    use std::os::unix::fs::FileExt;
    let bound = limit.saturating_add(1);
    let (mut bytes, mut block) = (Vec::new(), [0u8; 4096]);
    while bytes.len() < bound {
        let wanted = block.len().min(bound - bytes.len());
        let at = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        match file.read_at(&mut block[..wanted], at) {
            Ok(0) => break,
            Ok(read) => bytes.extend_from_slice(&block[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(bytes)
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
    if !private(&meta, user) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is no private directory", dir.display()),
        ));
    }
    Ok(true)
}

pub(crate) fn private(meta: &fs::Metadata, user: u32) -> bool {
    meta.is_dir() && meta.uid() == user && meta.mode() & 0o7777 == 0o700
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
    sync_parent(dir)?;
    match held_private(dir)? {
        true => Ok(()),
        false => Err(io::ErrorKind::NotFound.into()),
    }
}

pub(crate) fn sync_parent(dir: &Path) -> io::Result<()> {
    let parent = dir.parent().filter(|parent| !parent.as_os_str().is_empty());
    fs::File::open(parent.unwrap_or(Path::new(".")))?.sync_all()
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
