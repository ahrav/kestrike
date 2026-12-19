//! A receipt file is distinct from every state record before the soak truncates or writes it.
//!
//! - RECEIPT-NOT-A-RECORD: the soak refuses a receipt that aliases the mappings, an authority file, a retained
//!   refusal record, a single-reach hold file, their staging files or a soak-store entry before it truncates or
//!   writes the receipt.
//! - STATE-PATH-AT-THE-OPEN: the soak refuses a receipt, ahead of its create or truncation, where the state
//!   directory's path names another directory than the one the owner lock holds, so a receipt addressed through
//!   the path is compared with the records it can reach.
//! - CREATED-ONLY-REMOVAL: if validation fails for a receipt created by this open, cleanup uses the receipt's
//!   name in the directory [`Entry`] holds and the created file's device and inode, read by `fstat` of the
//!   created descriptor. Cleanup stays bound to that directory even if a link in the receipt path changes.
//!   Cleanup renames the entry at the name to `<name>.<pid>.aside` with `RENAME_NOREPLACE` and unlinks the aside
//!   entry only if its device and inode both match. If either differs or the metadata lookup fails, cleanup
//!   attempts to restore the receipt name with `RENAME_NOREPLACE`. The first rename frees the receipt name before
//!   the metadata lookup, and another entry can claim it then. That entry keeps the name, and the entry set aside
//!   stays at the aside name if the restore encounters that entry. The aside name carries this process's ID. The
//!   lookup compares the entry it observes, and a successful unlink removes whichever entry occupies the aside
//!   name at unlink time; the restore likewise moves whichever entry occupies the aside name at restore time. A
//!   receipt name that leaves no room for the suffix under the file system's name limit fails the first rename
//!   with `ENAMETOOLONG`, which leaves the entry at the receipt name unchanged. If the process exits after the
//!   first rename and before the unlink or the restore, the entry set aside can remain at the aside name. The
//!   refusal diagnostic identifies the receipt by `Entry`'s path and the aside entry by that path with the aside
//!   name. Both names stand in the directory `Entry` holds, so after a link in the receipt path changes, the
//!   printed paths can resolve in another directory. The directory sync follows a completed unlink or restore, so
//!   a host crash before that sync can leave the entry set aside at either name.
//! - FIRST-OPEN-NONBLOCKING: the soak holds the owner lock across `open_receipt`, so the first open of an existing
//!   receipt takes `O_NONBLOCK` and returns without waiting for a FIFO's reader or for a lease break. A FIFO with
//!   no reader and a socket fail that open with `ENXIO`. A file under a conflicting lease fails it with
//!   `EWOULDBLOCK`, and the break that the open starts continues after the refusal. `open_receipt` returns the
//!   refusal immediately, so the lock holder waits for neither the lease break nor a reader on a replacement FIFO.
//!   `open_receipt` clears `O_NONBLOCK` after a successful open, so receipt writes use blocking mode. A character
//!   device's driver receives `O_NONBLOCK` at open.
//! - `open_receipt` probes a regular receipt for space with [`room`] before truncating it. If the probe fails,
//!   `open_receipt` returns the refusal, attempts to remove a receipt this open created, and leaves an existing
//!   receipt untruncated.

use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt};
use std::path::Path;

use super::store::STORE_DIR;
use crate::bind::record_step::sync_directory;
use crate::bind::{
    ASSIGNMENT_NAME, AUTHORITY_NAME, HOST_KEY_NAME, HeldDirectory, MAPPINGS_NAME, OwnerLock,
    REFUSAL_PREFIX, STAGING_SUFFIX, UNCONFIRMED_PREFIX, staged_record,
};

/// `open_receipt` resolves every state-record lookup through the directory `state` holds. After those lookups and
/// before it creates or truncates the receipt, it verifies that the state directory's path still names the held
/// directory. Its first open of an existing entry follows FIRST-OPEN-NONBLOCKING.
///
/// # Errors
///
/// Returns an error if the receipt names a block device, cannot be opened or created, or aliases a state record, if
/// clearing `O_NONBLOCK`, inspecting metadata or truncating the file fails, if the state directory's path names
/// a different directory, if the final lookup of [`STORE_DIR`] differs from the alias scan in directory identity or
/// presence, and if the receipt's opened parent is the store directory the alias scan listed, the one [`STORE_DIR`]
/// names at that check, or the locked directory with the receipt at a reserved name.
/// A first open that fails `ENXIO` at an entry that reads as a FIFO or a socket returns the
/// `NO_READER` text. A first open that fails `EWOULDBLOCK`, as under a conflicting lease, returns
/// `receipt: <path>: <error>`, and this call leaves the file untruncated. `open_receipt` also propagates
/// state-directory read errors and appends cleanup failures to the original error.
pub fn open_receipt(path: &Path, state: &OwnerLock) -> Result<File, String> {
    let block = "KESTRIKE_SOAK_RECEIPT names a block device";
    if std::fs::metadata(path).is_ok_and(|named| named.file_type().is_block_device()) {
        return Err(block.to_owned());
    }
    let cannot =
        |error: io::Error| format!("{} cannot be created: {error}", path.to_string_lossy());
    let entry = Entry::of(path).map_err(cannot)?;
    #[cfg(test)]
    if let Some(pause) = BEHIND_PARENT.take() {
        pause();
    }
    let (file, created) = match entry.open(libc::O_WRONLY | libc::O_NONBLOCK) {
        Ok(file) => (blocking(file)?, false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(record) = entry.record(state, None)? {
                return Err(format!("KESTRIKE_SOAK_RECEIPT names the {record} record"));
            }
            still_named(state)?;
            entry.still_parent()?;
            let file = entry
                .open(libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
                .map_err(cannot)?;
            #[cfg(test)]
            if let Some(pause) = BEHIND_CREATE.take() {
                pause();
            }
            (file, true)
        }
        Err(error) if error.raw_os_error() == Some(libc::ENXIO) && entry.fifo_or_socket() => {
            return Err(NO_READER.to_owned());
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
            return Err(format!("receipt: {}: {error}", path.display()));
        }
        Err(error) => {
            return Err(format!(
                "{} cannot be opened for writing: {error}",
                path.to_string_lossy()
            ));
        }
    };
    let checked = file
        .metadata()
        .map_err(|error| format!("receipt: {error}"))
        .and_then(|own| {
            if own.file_type().is_block_device() {
                return Err(block.to_owned());
            }
            #[cfg(test)]
            if let Some(pause) = BEHIND_OPEN.take() {
                pause();
            }
            let scanned = alias(state, &own)?;
            #[cfg(test)]
            if let Some(pause) = BEHIND_ALIAS.take() {
                pause();
            }
            still_named(state)?;
            still_target(path, &own)?;
            still_store(state, scanned.as_ref())?;
            #[cfg(test)]
            if let Some(pause) = BEHIND_STILL_STORE.take() {
                pause();
            }
            if let Some(record) = entry.record(state, scanned.as_ref())? {
                return Err(format!("KESTRIKE_SOAK_RECEIPT names the {record} record"));
            }
            if own.is_file()
                && let Some(record) = resolved(path, &own, state, scanned.as_ref())?
            {
                return Err(format!("KESTRIKE_SOAK_RECEIPT names the {record} record"));
            }
            Ok(own)
        });
    let own = match checked {
        Ok(own) => own,
        Err(error) if created => {
            #[cfg(test)]
            if let Some(pause) = BEFORE_REMOVAL.take() {
                pause();
            }
            let own = file
                .metadata()
                .map_err(|failed| format!("{error}; receipt: {failed}"))?;
            return Err(match entry.remove(&own) {
                Ok(()) => error,
                Err(failed) => format!("{error}; removing the receipt: {failed}"),
            });
        }
        Err(error) => return Err(error),
    };
    if own.is_file() {
        if let Err(error) = room(&file, own.len()) {
            let refusal = format!(
                "{} has no room for a first line: {error}",
                path.to_string_lossy()
            );
            if !created {
                return Err(refusal);
            }
            return Err(match entry.remove(&own) {
                Ok(()) => refusal,
                Err(failed) => format!("{refusal}; removing the receipt: {failed}"),
            });
        }
        file.set_len(0)
            .map_err(|error| format!("receipt: {error}"))?;
    }
    Ok(file)
}

/// `ReceiptError` preserves the error kind and any raw OS code from a receipt write or flush failure.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReceiptError {
    kind: io::ErrorKind,
    code: Option<i32>,
}

impl ReceiptError {
    pub(crate) fn of(error: &io::Error) -> Self {
        Self {
            kind: error.kind(),
            code: error.raw_os_error(),
        }
    }
}

impl std::fmt::Debug for ReceiptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.code {
            Some(code) => write!(f, "{}", io::Error::from_raw_os_error(code)),
            None => write!(f, "{}", self.kind),
        }
    }
}

/// [`room`] uses this byte count to probe for space before `open_receipt` truncates a regular receipt.
const ROOM: usize = 4096;

/// `room` probes for space at `len`, the original end of `file`, then attempts to restore that length.
///
/// # Errors
///
/// If the probe write fails, `room` returns the write error even if the length reset also fails. If the write
/// succeeds, `room` returns the result of the length reset.
fn room(file: &File, len: u64) -> io::Result<()> {
    let written = file.write_all_at(&[0; ROOM], len);
    let reset = file.set_len(len);
    written.and(reset)
}

/// `Entry` anchors receipt opens and cleanup to the same opened directory.
struct Entry<'p> {
    directory: HeldDirectory,
    readable: File,
    name: &'p OsStr,
    path: &'p Path,
}

impl<'p> Entry<'p> {
    fn of(path: &'p Path) -> io::Result<Self> {
        let (directory, name) = HeldDirectory::containing(path)?;
        let readable = directory.readable()?;
        Ok(Self {
            directory,
            readable,
            name,
            path,
        })
    }

    fn record(
        &self,
        state: &OwnerLock,
        scanned: Option<&HeldDirectory>,
    ) -> Result<Option<String>, String> {
        placed(&self.directory, self.name, state, scanned)
    }

    fn open(&self, flags: libc::c_int) -> io::Result<File> {
        self.directory.entry(self.name, flags, 0o666)
    }

    /// `fifo_or_socket` follows a final symbolic link and answers `true` for a FIFO or a socket. The lookup follows
    /// the failed open, so replacing the entry between open and lookup can change the refusal text; the caller
    /// refuses the open either way. A failed lookup answers `false`.
    fn fifo_or_socket(&self) -> bool {
        self.directory
            .target_metadata(self.name)
            .is_ok_and(|named| {
                let kind = named.file_type();
                kind.is_fifo() || kind.is_socket()
            })
    }

    fn still_parent(&self) -> Result<(), String> {
        let parent = (self.path.parent())
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let named = std::fs::metadata(parent)
            .and_then(|named| self.directory.is(&named))
            .map_err(|error| format!("receipt: {error}"))?;
        if !named {
            return Err(MOVED.to_owned());
        }
        Ok(())
    }

    /// `remove` renames the receipt entry aside. If lookup at the aside name finds `own`'s device and inode,
    /// `remove` unlinks whichever entry then occupies that name.
    ///
    /// # Errors
    ///
    /// `remove` returns the cleanup's diagnostic, which [`open_receipt`] joins to the check's refusal. If the receipt
    /// name is absent, the aside name is occupied, or the aside name passes the file system's name limit, the
    /// initial rename leaves all entries unchanged. If the no-replace rename is refused with `EINVAL`, the receipt
    /// name retains the created receipt or its replacement. If the aside entry disappears after the metadata check,
    /// the unlink returns `NotFound`. If the device or inode differs from `own`, or the metadata lookup fails,
    /// `remove` renames the entry at the aside name back to the receipt name under no-replace. If another entry
    /// occupies the receipt name, it keeps that name and the set-aside entry keeps the aside name. If the aside entry
    /// has disappeared, the restoration rename returns `NotFound`. A directory sync error can follow a successful
    /// unlink or restoration.
    fn remove(&self, own: &Metadata) -> Result<(), String> {
        let mut aside = self.name.to_os_string();
        aside.push(format!(".{}.aside", std::process::id()));
        let named = self.path.display();
        let aside_path = self.path.with_file_name(&aside);
        let shown = aside_path.display();
        if let Err(error) = self.directory.rename_noreplace(self.name, &aside) {
            return Err(unmoved(&error, self.path, &aside_path));
        }
        let created = self
            .directory
            .link_metadata(&aside)
            .map(|taken| (taken.dev(), taken.ino()) == (own.dev(), own.ino()));
        #[cfg(test)]
        if let Some(pause) = BEHIND_COMPARE.take() {
            pause();
        }
        let (why, back) = match created {
            Ok(true) => {
                if let Err(error) = self.directory.unlink(&aside) {
                    return Err(match error {
                        error if error.kind() == io::ErrorKind::NotFound => {
                            format!("{shown} names no entry at the unlink")
                        }
                        error => format!(
                            "{error}; the entry at {shown}, which the lookup read as the created receipt, \
                             stays"
                        ),
                    });
                }
                return sync_directory(&self.readable).map_err(|error| {
                    format!(
                        "the entry at {shown}, which the lookup read as the created receipt, is unlinked; \
                         syncing the receipt's directory: {error}"
                    )
                });
            }
            Ok(false) => (
                "the entry set aside is another file than the created receipt".to_owned(),
                "its name links another file, which stays".to_owned(),
            ),
            Err(error) => {
                let why = format!("{shown}: {error}");
                let back = format!("{why}; the entry at {shown} is renamed back to {named}");
                (why, back)
            }
        };
        let refusal = match self.directory.rename_noreplace(&aside, self.name) {
            Ok(()) => match sync_directory(&self.readable) {
                Ok(()) => back,
                Err(error) => format!("{back}; syncing the receipt's directory: {error}"),
            },
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                format!(
                    "{why}, and another entry took {named}, so the entry set aside stays at {shown}"
                )
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                format!("{why}, and {shown} names no entry, so nothing returns to {named}")
            }
            Err(error) => format!("{why}; the entry set aside stays at {shown}: {error}"),
        };
        Err(refusal)
    }
}

/// `unmoved` describes why the initial rename failed: an absent receipt name, a taken aside name, an `EINVAL`
/// refusal of the no-replace rename, or another error, whose text it carries. `EINVAL` comes from a file system
/// that refuses `RENAME_NOREPLACE`, or from a C library that reports a kernel's `ENOSYS` as `EINVAL`.
fn unmoved(error: &io::Error, receipt: &Path, aside: &Path) -> String {
    let (named, shown) = (receipt.display(), aside.display());
    match error.kind() {
        io::ErrorKind::NotFound => {
            format!("{named} names no entry, so the cleanup removes nothing")
        }
        io::ErrorKind::AlreadyExists => {
            format!("{shown} names an entry, so it and the entry at {named} stay")
        }
        _ if error.raw_os_error() == Some(libc::EINVAL) => format!(
            "a no-replace rename is refused ({error}), so the created receipt, or an entry that replaced it, \
             stays at {named}"
        ),
        _ => format!("{error}; the cleanup moved no entry"),
    }
}

const MOVED: &str = "receipt: the receipt's path names another entry than the one opened";
const NO_READER: &str = "KESTRIKE_SOAK_RECEIPT names a FIFO with no reader or a socket";

/// `blocking` clears `O_NONBLOCK` from the open file description of `file`, which every duplicate of its
/// descriptor shares.
///
/// # Errors
///
/// `blocking` returns `receipt: <error>` with the `fcntl` error.
fn blocking(file: File) -> Result<File, String> {
    let fd = file.as_raw_fd();
    // SAFETY: `file` owns `fd` for the call's duration. `F_GETFL` reads no third argument, and `F_SETFL` reads one
    // `int`, which `flags & !libc::O_NONBLOCK` is.
    let cleared = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) >= 0
    };
    if !cleared {
        return Err(format!("receipt: {}", io::Error::last_os_error()));
    }
    Ok(file)
}

fn still_target(path: &Path, own: &Metadata) -> Result<(), String> {
    let named = std::fs::metadata(path).map_err(|error| format!("receipt: {error}"))?;
    if (named.dev(), named.ino()) != (own.dev(), own.ino()) {
        return Err(MOVED.to_owned());
    }
    Ok(())
}

/// `placed` identifies a record by its parent directory and entry name: a reserved name in the locked directory, or
/// any name in the soak store's directory. It matches `directory` by device and inode against the locked directory,
/// against `scanned`, the store directory the alias scan listed, and against the store directory that [`STORE_DIR`]
/// names at this call.
fn placed(
    directory: &HeldDirectory,
    name: &OsStr,
    state: &OwnerLock,
    scanned: Option<&HeldDirectory>,
) -> Result<Option<String>, String> {
    let own = directory
        .metadata()
        .map_err(|error| format!("receipt: {error}"))?;
    let shown = name.to_string_lossy();
    let state = state.directory();
    if state.is(&own).map_err(state_lookup)? && reserved(name.as_bytes()) {
        return Ok(Some(shown.into_owned()));
    }
    let listed = match scanned {
        Some(scanned) => scanned.is(&own).map_err(store_lookup)?,
        None => false,
    };
    let within = listed
        || match store(state).map_err(store_lookup)? {
            Some(store) => store.is(&own).map_err(store_lookup)?,
            None => false,
        };
    Ok(within.then(|| format!("{STORE_DIR}/{shown}")))
}

/// `resolved` applies [`placed`] to the canonical path's final entry after matching its device and inode to `own`,
/// so [`placed`] judges a receipt that is a symbolic link by its target's directory and name. A file with zero
/// links has no directory entry, so `resolved` returns `None`.
fn resolved(
    path: &Path,
    own: &Metadata,
    state: &OwnerLock,
    scanned: Option<&HeldDirectory>,
) -> Result<Option<String>, String> {
    if own.nlink() == 0 {
        return Ok(None);
    }
    let failed = |error: io::Error| format!("receipt: {error}");
    let target = std::fs::canonicalize(path).map_err(failed)?;
    let (directory, name) = HeldDirectory::containing(&target).map_err(failed)?;
    let named = directory.link_metadata(name).map_err(failed)?;
    if (named.dev(), named.ino()) != (own.dev(), own.ino()) {
        return Err(MOVED.to_owned());
    }
    placed(&directory, name, state, scanned)
}

/// # Errors
///
/// `store` returns `Ok(None)` for `NotFound`, returns `NotADirectory` for a symlink or file at [`STORE_DIR`], and
/// propagates remaining lookup errors.
fn store(state: &HeldDirectory) -> io::Result<Option<HeldDirectory>> {
    match state.subdirectory(OsStr::new(STORE_DIR)) {
        Ok(store) => Ok(Some(store)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(bare(error)),
    }
}

fn bare(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::NotADirectory {
        return io::ErrorKind::NotADirectory.into();
    }
    error
}

/// `Listed` identifies the directories the alias scan checks.
enum Listed {
    Store(HeldDirectory),
    Spelled(Vec<(OsString, HeldDirectory)>),
}

/// `listed` contains the names from the `state` listing that match [`STORE_DIR`] under ASCII case folding. Where
/// [`STORE_DIR`] names no entry, `listed_store` opens each listed name as a directory without following a link. A
/// case-folding directory resolves each such spelling to the store, so the alias scan checks each directory opened.
///
/// # Errors
///
/// If `listed` holds [`STORE_DIR`] itself and its lookup returns `NotFound`, `listed_store` propagates that error.
/// Otherwise it propagates [`store`]'s errors and the first failed open of a listed name: `NotFound` for an absent
/// entry, and `NotADirectory` for a symlink or other non-directory entry.
fn listed_store(state: &HeldDirectory, listed: &[OsString]) -> io::Result<Listed> {
    let missing = match state.subdirectory(OsStr::new(STORE_DIR)) {
        Ok(store) => return Ok(Listed::Store(store)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => error,
        Err(error) => return Err(bare(error)),
    };
    #[cfg(test)]
    if let Some(pause) = BEHIND_STORE_LOOKUP.take() {
        pause();
    }
    if listed
        .iter()
        .any(|name| name.as_bytes() == STORE_DIR.as_bytes())
    {
        return Err(missing);
    }
    let spelled = listed
        .iter()
        .map(|name| Ok((name.clone(), state.subdirectory(name).map_err(bare)?)))
        .collect::<io::Result<_>>()?;
    Ok(Listed::Spelled(spelled))
}

/// `alias` rejects receipts that alias records in the locked state directory `state`: the mappings, an authority
/// file, a retained refusal record, the atomic writer's staging file for any such record, or an entry of a scanned
/// directory, matched by device and inode through any link. The scanned directories are the store, or, where
/// [`STORE_DIR`] names no entry, the directories that [`listed_store`] returns for other spellings of
/// [`STORE_DIR`]. `alias` returns the store directory it scanned, or `None` where [`STORE_DIR`] names no entry.
///
/// # Errors
///
/// `alias` returns an error if the receipt aliases a state record or an entry of a scanned directory, if
/// [`listed_store`] returns an error, or if listing the state directory or a scanned directory fails. It propagates
/// the metadata errors of the fixed records and their staging files other than `NotFound`, and every metadata
/// error, including `NotFound`, for listed state records and listed entries in scanned directories.
fn alias(state: &OwnerLock, own: &Metadata) -> Result<Option<HeldDirectory>, String> {
    let shown = state.state_dir();
    let same = |directory: &HeldDirectory, shown: &Path, name: &OsStr, listed: bool| match directory
        .target_metadata(name)
    {
        Ok(record) => Ok((record.dev(), record.ino()) == (own.dev(), own.ino())),
        Err(error) if !listed && error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("receipt: {}: {error}", shown.join(name).display())),
    };
    let state = state.directory();
    for name in FIXED {
        for staged in [name.to_owned(), format!("{name}{STAGING_SUFFIX}")] {
            if same(state, shown, OsStr::new(&staged), false)? {
                return Err(format!("KESTRIKE_SOAK_RECEIPT names the {staged} record"));
            }
        }
    }
    // A retained refusal record, a hold file and their staging files carry a digest in their names, so a prefix
    // finds them. The scan compares each listed record and staging file, the fixed ones included, by device and
    // inode.
    #[cfg(test)]
    if let Some(pause) = BEHIND_FIXED.take() {
        pause();
    }
    let names = state.names().map_err(state_lookup)?;
    #[cfg(test)]
    if let Some(pause) = BEHIND_STATE_LISTING.take() {
        pause();
    }
    let listed: Vec<OsString> = names
        .iter()
        .filter(|name| name.as_bytes().eq_ignore_ascii_case(STORE_DIR.as_bytes()))
        .cloned()
        .collect();
    for name in names {
        if listed_record(name.as_bytes()) && same(state, shown, &name, true)? {
            return Err(format!(
                "KESTRIKE_SOAK_RECEIPT names the {} record",
                name.to_string_lossy()
            ));
        }
    }
    let scan = |directory: &HeldDirectory, spelling: &OsStr| {
        let names = directory.names().map_err(store_lookup)?;
        #[cfg(test)]
        if let Some(pause) = BEHIND_STORE_LISTING.take() {
            pause();
        }
        for name in names {
            if same(directory, &shown.join(spelling), &name, true)? {
                return Err(format!(
                    "KESTRIKE_SOAK_RECEIPT names the {}/{} record",
                    spelling.to_string_lossy(),
                    name.to_string_lossy()
                ));
            }
        }
        Ok(())
    };
    let store = match listed_store(state, &listed).map_err(store_lookup)? {
        Listed::Store(store) => store,
        Listed::Spelled(spelled) => {
            for (spelling, directory) in &spelled {
                scan(directory, spelling)?;
            }
            return Ok(None);
        }
    };
    scan(&store, OsStr::new(STORE_DIR))?;
    Ok(Some(store))
}

/// `still_store` requires [`STORE_DIR`] in the locked directory to name the store directory that `alias` listed, or
/// to be absent if `alias` returned `None`. A stand-in directory present at that name through the scan and this
/// lookup passes, and the store client resolves the name again when it opens the store.
fn still_store(state: &OwnerLock, scanned: Option<&HeldDirectory>) -> Result<(), String> {
    let standing = store(state.directory()).map_err(store_lookup)?;
    let listed = match (scanned, standing) {
        (Some(scanned), Some(standing)) => {
            let standing = standing.metadata().map_err(store_lookup)?;
            scanned.is(&standing).map_err(store_lookup)?
        }
        (None, None) => true,
        _ => false,
    };
    if !listed {
        return Err(format!(
            "receipt: the {STORE_DIR} name resolves otherwise than at the alias scan"
        ));
    }
    Ok(())
}

/// The guards above compare a receipt with the records of the directory the lock holds. `still_named` requires the
/// state directory's path, read without following a final link, to name that directory, so a receipt addressed
/// through the path is judged against the records it could reach. The answer describes the path at this read.
fn still_named(state: &OwnerLock) -> Result<(), String> {
    let held = state.directory();
    let canonical = std::fs::symlink_metadata(state.state_dir())
        .and_then(|named| held.is(&named))
        .map_err(state_lookup)?;
    let given = std::fs::metadata(state.named())
        .and_then(|named| held.is(&named))
        .map_err(state_lookup)?;
    if !(canonical && given) {
        return Err(
            "receipt: the state directory's path names another directory than the locked one"
                .to_owned(),
        );
    }
    Ok(())
}

fn state_lookup(error: io::Error) -> String {
    format!("receipt: the state directory: {error}")
}

fn store_lookup(error: io::Error) -> String {
    format!("receipt: the {STORE_DIR} directory: {error}")
}

const FIXED: [&str; 4] = [
    MAPPINGS_NAME,
    HOST_KEY_NAME,
    ASSIGNMENT_NAME,
    AUTHORITY_NAME,
];
const DIGESTED: [&str; 2] = [REFUSAL_PREFIX, UNCONFIRMED_PREFIX];

fn digested(name: &[u8]) -> bool {
    DIGESTED.iter().any(|prefix| {
        let mut ascii = name.iter().filter(|byte| byte.is_ascii());
        prefix.bytes().all(|expected| {
            ascii
                .next()
                .is_some_and(|byte| byte.eq_ignore_ascii_case(&expected))
        })
    })
}

/// A case-folding directory resolves every ASCII spelling of a record's name to that record, so the match ignores
/// the case of ASCII letters. `STORE_DIR` is reserved because the soak store creates its directory under that name.
fn reserved(name: &[u8]) -> bool {
    let record = staged_record(name).unwrap_or(name);
    FIXED
        .iter()
        .any(|fixed| record.eq_ignore_ascii_case(fixed.as_bytes()))
        || digested(name)
        || name.eq_ignore_ascii_case(STORE_DIR.as_bytes())
}

/// `listed_record` selects the listed state names that the alias scan compares by device and inode: the fixed
/// records, their staging files and the digested names. The scan lists the entries inside [`STORE_DIR`] separately.
fn listed_record(name: &[u8]) -> bool {
    reserved(name) && !name.eq_ignore_ascii_case(STORE_DIR.as_bytes())
}

#[cfg(test)]
thread_local! {
    static BEFORE_REMOVAL: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_PARENT: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_CREATE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_OPEN: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_FIXED: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STATE_LISTING: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STORE_LOOKUP: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STORE_LISTING: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_ALIAS: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STILL_STORE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_COMPARE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
