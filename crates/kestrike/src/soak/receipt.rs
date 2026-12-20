//! A receipt file is distinct from every state record before the soak truncates or writes it.
//!
//! - RECEIPT-NOT-A-RECORD: the soak refuses a receipt that aliases the mappings, an authority file, a retained
//!   refusal record, a single-reach hold file, their staging files or a soak-store entry before it truncates or
//!   writes the receipt.
//! - STATE-PATH-AT-THE-OPEN: the soak refuses a receipt, ahead of its create or truncation, where the state
//!   directory's path names another directory than the one the owner lock holds, so a receipt addressed through
//!   the path is compared with the records it can reach.
//! - FIRST-OPEN-NONBLOCKING: the soak holds the owner lock across `open_receipt`, so the first open of an existing
//!   receipt takes `O_NONBLOCK` and returns without waiting for a FIFO's reader or for a lease break. A FIFO with
//!   no reader and a socket fail that open with `ENXIO`. A file under a conflicting lease fails it with
//!   `EWOULDBLOCK`, and the break that the open starts continues after the refusal. `open_receipt` returns the
//!   refusal immediately, so the lock holder waits for neither the lease break nor a reader on a replacement FIFO.
//!   `open_receipt` clears `O_NONBLOCK` after a successful open, so receipt writes use blocking mode. A character
//!   device's driver receives `O_NONBLOCK` at open.
//! - STAGED-PUBLISH: when the receipt name is absent, `open_receipt` creates an unnamed file (`O_TMPFILE`) in the
//!   opened parent directory, checks that file and links it at the receipt name as its last step. `linkat` fails
//!   when an entry exists at the name. A refusal preserves existing entries.
//! - HELD-STORE: `open_receipt` requires the alias scan to list the store directory that the run opened first.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{File, Metadata, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::Path;

use super::store::{Hold, Locked, STORE_DIR};
use crate::bind::{
    ASSIGNMENT_NAME, AUTHORITY_NAME, HOST_KEY_NAME, HeldDirectory, MAPPINGS_NAME, OwnerLock, Place,
    REFUSAL_PREFIX, STAGING_SUFFIX, UNCONFIRMED_PREFIX, staged_record,
};

impl Locked<'_> {
    /// `open_receipt` resolves every state-record lookup through the directory the owner lock holds. After those lookups and
    /// before it creates or truncates the receipt, it verifies that the state directory's path still names the held
    /// directory. Its first open of an existing entry follows FIRST-OPEN-NONBLOCKING.
    ///
    /// # Errors
    ///
    /// Returns an error if the receipt names a block device, cannot be opened or created, or aliases a state record, if
    /// clearing `O_NONBLOCK`, inspecting metadata or truncating the file fails, if the state directory's path names
    /// a different directory, if the final lookup of [`STORE_DIR`] differs from the alias scan in directory identity or
    /// presence, and if the receipt's opened parent is the store directory the alias scan listed, the one [`STORE_DIR`]
    /// names at that check, the store directory this run holds, or the locked directory with the receipt at a
    /// reserved name.
    /// A first open that fails `ENXIO` at an entry that reads as a FIFO or a socket returns the
    /// `NO_READER` text. A first open that fails `EWOULDBLOCK`, as under a conflicting lease, returns
    /// `receipt: <path>: <error>`, and this call leaves the file untruncated. `open_receipt` also propagates
    /// state-directory read errors.
    ///
    /// `open_receipt` reports these errors when checking the store directory or publishing the receipt:
    ///
    /// - `receipt: the soak-store name resolves otherwise at the alias scan than at this run's first open of it`
    ///   when the scanned and held store directories differ in device or inode, or only one exists.
    /// - `receipt: the soak-store directory: <error>` when the run's first open of [`STORE_DIR`] failed.
    /// - `<path> cannot be created` when `path` is at least `PATH_MAX` bytes long or the receipt name already
    ///   exists at publication.
    /// - `receipt: <path>: a receipt that does not exist yet needs a directory whose file system makes a file with
    ///   no name (O_TMPFILE): <error>` when creating the unnamed file fails with `EOPNOTSUPP` or `EISDIR`.
    /// - `receipt: publishing <path>: <error>` when the link at the receipt name fails with an error other than
    ///   `EEXIST`.
    pub fn open_receipt(&self, path: &Path) -> Result<File, String> {
        opened(path, self, self.store())
    }
}

#[cfg(test)]
fn open_receipt(path: &Path, state: &OwnerLock) -> Result<File, String> {
    Locked::under(state).open_receipt(path)
}

fn opened(path: &Path, state: &OwnerLock, store: &Hold) -> Result<File, String> {
    let block = "KESTRIKE_SOAK_RECEIPT names a block device";
    if std::fs::metadata(path).is_ok_and(|named| named.file_type().is_block_device()) {
        return Err(block.to_owned());
    }
    let cannot = || format!("{} cannot be created", path.to_string_lossy());
    if path.as_os_str().len() >= libc::PATH_MAX as usize {
        return Err(cannot());
    }
    let entry = Entry::of(path).map_err(|_| cannot())?;
    #[cfg(test)]
    if let Some(pause) = BEHIND_PARENT.take() {
        pause();
    }
    let (file, staged) = match entry.open(libc::O_WRONLY | libc::O_NONBLOCK) {
        Ok(file) => (blocking(file)?, false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(record) = entry.record(state, store, None)? {
                return Err(format!("KESTRIKE_SOAK_RECEIPT names the {record} record"));
            }
            still_named(state)?;
            entry.still_parent()?;
            let mask = umask().map_err(|error| format!("receipt: {UMASK_SOURCE}: {error}"))?;
            let file = entry.stage(mask).map_err(|error| unstaged(path, &error))?;
            (file, true)
        }
        Err(error) if error.raw_os_error() == Some(libc::ENXIO) && entry.fifo_or_socket() => {
            return Err(NO_READER.to_owned());
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
            return Err(format!("receipt: {}: {error}", path.display()));
        }
        Err(_) => return Err(cannot()),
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
            if !staged {
                still_target(path, &own)?;
            }
            still_store(state, scanned.as_ref())?;
            #[cfg(test)]
            if let Some(pause) = BEHIND_STILL_STORE.take() {
                pause();
            }
            still_held(store, scanned.as_ref())?;
            if let Some(record) = entry.record(state, store, scanned.as_ref())? {
                return Err(format!("KESTRIKE_SOAK_RECEIPT names the {record} record"));
            }
            if staged {
                entry.still_parent()?;
                if let Err(error) = entry.publish(&file) {
                    let failed = || match error.kind() {
                        io::ErrorKind::AlreadyExists => cannot(),
                        _ => format!("receipt: publishing {}: {error}", path.display()),
                    };
                    // A link can install its entry and still return an error. `file` stays open through this
                    // read, so its device and inode identify the staged file alone.
                    match entry.directory.links(entry.name, &file) {
                        Ok(true) => {}
                        Ok(false) => return Err(failed()),
                        Err(look) if look.kind() == io::ErrorKind::NotFound => {
                            return Err(failed());
                        }
                        Err(look) => {
                            return Err(format!(
                                "receipt: publishing {}: {error}, and the receipt may stand: {look}",
                                path.display()
                            ));
                        }
                    }
                }
            } else if own.is_file()
                && let Some(record) = resolved(path, &own, state, store, scanned.as_ref())?
            {
                return Err(format!("KESTRIKE_SOAK_RECEIPT names the {record} record"));
            }
            Ok(own)
        });
    let own = match checked {
        Ok(own) => own,
        Err(error) => {
            #[cfg(test)]
            if staged && let Some(pause) = BEHIND_STAGED_REFUSAL.take() {
                pause();
            }
            return Err(error);
        }
    };
    if !staged && own.is_file() {
        file.set_len(0)
            .map_err(|error| format!("receipt: {error}"))?;
    }
    Ok(file)
}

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
        store: &Hold,
        scanned: Option<&HeldDirectory>,
    ) -> Result<Option<String>, String> {
        placed(&self.directory, self.name, state, store, scanned)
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

    fn stage(&self, mask: u32) -> io::Result<File> {
        #[cfg(test)]
        STAGE_CALLS.set(STAGE_CALLS.get() + 1);
        let file = self.directory.unnamed(0o666)?;
        #[cfg(test)]
        if let Some(change) = BEHIND_UNNAMED.take() {
            change(&file);
        }
        // `stage` applies the calling thread's umask so the staged receipt has mode `0o666 & !mask`.
        file.set_permissions(Permissions::from_mode(0o666 & !mask))?;
        Ok(file)
    }

    fn publish(&self, file: &File) -> io::Result<()> {
        let open = CString::new(format!("/proc/thread-self/fd/{}", file.as_raw_fd()))?;
        let name = CString::new(self.name.as_bytes())?;
        let (cwd, directory) = (libc::AT_FDCWD, self.readable.as_raw_fd());
        // SAFETY: `open` and `name` are NUL-terminated strings that outlive the call, and the borrow of `self`
        // keeps the directory's descriptor open through it.
        let linked = unsafe {
            libc::linkat(
                cwd,
                open.as_ptr(),
                directory,
                name.as_ptr(),
                libc::AT_SYMLINK_FOLLOW,
            )
        };
        let made = if linked == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        };
        #[cfg(test)]
        let made = match BEHIND_LINK.take() {
            Some(change) => change(made),
            None => made,
        };
        made
    }
}

fn unstaged(path: &Path, error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(libc::EOPNOTSUPP | libc::EISDIR) => format!(
            "receipt: {}: a receipt that does not exist yet needs a directory whose file system makes a file with \
             no name (O_TMPFILE): {error}",
            path.display()
        ),
        _ => format!("{} cannot be created", path.to_string_lossy()),
    }
}

const MOVED: &str = "receipt: the receipt's path names another entry than the one opened";
const NO_READER: &str = "KESTRIKE_SOAK_RECEIPT names a FIFO with no reader or a socket";
const UMASK_SOURCE: &str = "/proc/thread-self/status";

/// `umask` reads the calling thread's file mode creation mask from [`UMASK_SOURCE`].
fn umask() -> io::Result<u32> {
    umask_of(&std::fs::read_to_string(UMASK_SOURCE)?)
}

/// `umask_of` parses the one `Umask:` field of a task's status text: a tab, then one to four octal digits.
///
/// # Errors
///
/// `umask_of` returns `InvalidData` for a missing, repeated, or malformed `Umask:` field.
fn umask_of(status: &str) -> io::Result<u32> {
    let mut fields = status
        .lines()
        .filter_map(|line| line.strip_prefix("Umask:"));
    let (Some(field), None) = (fields.next(), fields.next()) else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    let digits = field.strip_prefix('\t').unwrap_or("");
    let octal = (1..=4).contains(&digits.len())
        && digits.bytes().all(|digit| (b'0'..=b'7').contains(&digit));
    if !octal {
        return Err(io::ErrorKind::InvalidData.into());
    }
    u32::from_str_radix(digits, 8).map_err(|_| io::ErrorKind::InvalidData.into())
}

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
/// `placed` matches `directory` against the directory `store` holds.
fn placed(
    directory: &HeldDirectory,
    name: &OsStr,
    state: &OwnerLock,
    store: &Hold,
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
    let held = held(store)?.is_some_and(|held| (held.dev(), held.ino()) == (own.dev(), own.ino()));
    let listed = match scanned {
        Some(scanned) => scanned.is(&own).map_err(store_lookup)?,
        None => false,
    };
    let stored = || Ok(Some(format!("{STORE_DIR}/{shown}")));
    if held || listed {
        return stored();
    }
    let standing = self::store(state).map_err(store_lookup)?;
    if let Some(store) = &standing
        && store.is(&own).map_err(store_lookup)?
    {
        return stored();
    }
    spelled(state, &own, &shown, standing.is_some())
}

/// `spelled` matches `own` by device and inode against each directory that `state` lists under an ASCII-case
/// spelling of [`STORE_DIR`]. If `beside` is true, the caller found a directory at [`STORE_DIR`], and `spelled` skips a
/// spelling whose open fails with `NotADirectory` or `NotFound`.
///
/// # Errors
///
/// `spelled` propagates listing errors and identifies the spelling in any open or metadata error it returns.
fn spelled(
    state: &HeldDirectory,
    own: &Metadata,
    shown: &str,
    beside: bool,
) -> Result<Option<String>, String> {
    for spelling in state.names().map_err(state_lookup)? {
        if !spelling
            .as_bytes()
            .eq_ignore_ascii_case(STORE_DIR.as_bytes())
        {
            continue;
        }
        let directory = match state.subdirectory(&spelling) {
            Ok(directory) => directory,
            Err(error)
                if beside
                    && matches!(
                        error.kind(),
                        io::ErrorKind::NotADirectory | io::ErrorKind::NotFound
                    ) =>
            {
                continue;
            }
            Err(error) => return Err(spelled_lookup(&spelling, bare(error))),
        };
        if directory
            .is(own)
            .map_err(|error| spelled_lookup(&spelling, error))?
        {
            return Ok(Some(format!("{}/{shown}", spelling.to_string_lossy())));
        }
    }
    Ok(None)
}

/// `resolved` applies [`placed`] to the canonical path's final entry after matching its device and inode to `own`,
/// so [`placed`] judges a receipt that is a symbolic link by its target's directory and name. A file with zero
/// links has no directory entry, so `resolved` returns `None`.
fn resolved(
    path: &Path,
    own: &Metadata,
    state: &OwnerLock,
    store: &Hold,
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
    placed(&directory, name, state, store, scanned)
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
/// The refusal for a failed open of a listed name contains that name.
fn listed_store(state: &HeldDirectory, listed: &[OsString]) -> Result<Listed, String> {
    let missing = match state.subdirectory(OsStr::new(STORE_DIR)) {
        Ok(store) => return Ok(Listed::Store(store)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => error,
        Err(error) => return Err(store_lookup(bare(error))),
    };
    #[cfg(test)]
    if let Some(pause) = BEHIND_STORE_LOOKUP.take() {
        pause();
    }
    if listed
        .iter()
        .any(|name| name.as_bytes() == STORE_DIR.as_bytes())
    {
        return Err(store_lookup(missing));
    }
    let spelled = listed
        .iter()
        .map(|name| match state.subdirectory(name) {
            Ok(directory) => Ok((name.clone(), directory)),
            Err(error) => Err(spelled_lookup(name, bare(error))),
        })
        .collect::<Result<_, String>>()?;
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
    let same = |directory: &HeldDirectory, mount: u64, shown: &Path, name: &OsStr, listed: bool| {
        match scanned_entry(directory, mount, name) {
            Ok(record) => Ok((record.dev(), record.ino()) == (own.dev(), own.ino())),
            Err(error) if !listed && error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("receipt: {}: {error}", shown.join(name).display())),
        }
    };
    let state = state.directory();
    let above = state.place().map_err(state_lookup)?.mount;
    for name in FIXED {
        for staged in [name.to_owned(), format!("{name}{STAGING_SUFFIX}")] {
            if same(state, above, shown, OsStr::new(&staged), false)? {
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
        if listed_record(name.as_bytes()) && same(state, above, shown, &name, true)? {
            return Err(format!(
                "KESTRIKE_SOAK_RECEIPT names the {} record",
                name.to_string_lossy()
            ));
        }
    }
    let scan = |directory: &HeldDirectory, spelling: &OsStr| {
        let names = (directory.names()).map_err(|error| spelled_lookup(spelling, error))?;
        let mount = (directory.place())
            .map_err(|error| spelled_lookup(spelling, error))?
            .mount;
        #[cfg(test)]
        if let Some(pause) = BEHIND_STORE_LISTING.take() {
            pause();
        }
        for name in names {
            if same(directory, mount, &shown.join(spelling), &name, true)? {
                return Err(format!(
                    "KESTRIKE_SOAK_RECEIPT names the {}/{} record",
                    spelling.to_string_lossy(),
                    name.to_string_lossy()
                ));
            }
        }
        Ok(())
    };
    let store = match listed_store(state, &listed)? {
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

const MOUNTED: &str = "a mount point stands at this entry";

/// `scanned_entry` opens the directory entry `name` itself and returns the metadata the alias scan compares: the
/// entry's own, or its target's when the entry is a symbolic link. `mount` is the mount ID of `directory`.
///
/// # Errors
///
/// `scanned_entry` returns an error with the text [`MOUNTED`] when the opened entry's mount ID differs from
/// `mount`. It propagates the errors of the open, of [`Place::of`] and of the metadata reads.
fn scanned_entry(directory: &HeldDirectory, mount: u64, name: &OsStr) -> io::Result<Metadata> {
    let entry = directory.entry(name, libc::O_PATH | libc::O_NOFOLLOW, 0)?;
    if Place::of(&entry)?.mount != mount {
        return Err(io::Error::other(MOUNTED));
    }
    let own = entry.metadata()?;
    if own.file_type().is_symlink() {
        return directory.target_metadata(name);
    }
    Ok(own)
}

/// `still_store` requires [`STORE_DIR`] in the locked directory to name the store directory that `alias` listed.
/// When `alias` returns `None`, `still_store` requires the store directory entry to be absent.
fn still_store(state: &OwnerLock, scanned: Option<&HeldDirectory>) -> Result<(), String> {
    let standing = store(state.directory()).map_err(store_lookup)?;
    let listed = match (scanned, standing) {
        (Some(scanned), Some(standing)) => {
            scanned.place().map_err(store_lookup)? == standing.place().map_err(store_lookup)?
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

fn held(store: &Hold) -> Result<Option<Metadata>, String> {
    store.metadata().map_err(|error| store_lookup(bare(error)))
}

/// `still_held` requires the store directory that `alias` listed and the directory `store` holds to have equal
/// [`Place`] values. When `store` holds no directory, `still_held` requires `alias` to have returned `None`.
fn still_held(store: &Hold, scanned: Option<&HeldDirectory>) -> Result<(), String> {
    let held = (store.place()).map_err(|error| store_lookup(bare(error)))?;
    let listed = match (scanned, held) {
        (Some(scanned), Some(held)) => scanned.place().map_err(store_lookup)? == held,
        (None, None) => true,
        _ => false,
    };
    if !listed {
        return Err(format!(
            "receipt: the {STORE_DIR} name resolves otherwise at the alias scan than at this run's first open of it"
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
    spelled_lookup(OsStr::new(STORE_DIR), error)
}

fn spelled_lookup(spelling: &OsStr, error: io::Error) -> String {
    format!(
        "receipt: the {} directory: {error}",
        spelling.to_string_lossy()
    )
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
    static STAGE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static BEHIND_STAGED_REFUSAL: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_LINK: std::cell::Cell<Option<Linked>> = const { std::cell::Cell::new(None) };
    static BEHIND_UNNAMED: std::cell::Cell<Option<Box<dyn FnOnce(&File)>>> = const { std::cell::Cell::new(None) };
    static BEHIND_PARENT: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_OPEN: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_FIXED: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STATE_LISTING: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STORE_LOOKUP: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STORE_LISTING: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_ALIAS: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STILL_STORE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
type Linked = Box<dyn FnOnce(io::Result<()>) -> io::Result<()>>;

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
