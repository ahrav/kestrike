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
//!   stays at the aside name if the restore encounters that entry.
//! - FIRST-OPEN-NONBLOCKING: the soak holds the owner lock across `open_receipt`, so the first open of an existing
//!   receipt takes `O_NONBLOCK` and returns without waiting for a FIFO's reader or for a lease break. A FIFO with
//!   no reader and a socket fail that open with `ENXIO`. A file under a conflicting lease fails it with
//!   `EWOULDBLOCK`, and the break that the open starts continues after the refusal. `open_receipt` returns the
//!   refusal immediately, so the lock holder waits for neither the lease break nor a reader on a replacement FIFO.
//!   `open_receipt` clears `O_NONBLOCK` after a successful open, so receipt writes use blocking mode. A character
//!   device's driver receives `O_NONBLOCK` at open.

use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;

use super::store::STORE_DIR;
use crate::bind::{
    ASSIGNMENT_NAME, AUTHORITY_NAME, HOST_KEY_NAME, HeldDirectory, MAPPINGS_NAME, OwnerLock,
    REFUSAL_PREFIX, STAGING_SUFFIX, UNCONFIRMED_PREFIX,
};

/// `open_receipt` resolves every state-record lookup through the directory `state` holds. After those lookups and
/// before it creates or truncates the receipt, it verifies that the state directory's path still names the held
/// directory. Its first open of an existing entry follows FIRST-OPEN-NONBLOCKING.
///
/// # Errors
///
/// Returns an error if the receipt names a block device, cannot be opened or created, or aliases a state record, if
/// clearing `O_NONBLOCK`, inspecting metadata or truncating the file fails, and if the state directory's path names
/// a different directory. A first open that fails `ENXIO` at an entry that reads as a FIFO or a socket returns the
/// `NO_READER` text. A first open that fails `EWOULDBLOCK`, as under a conflicting lease, returns
/// `receipt: <path>: <error>`, and this call leaves the file untruncated. `open_receipt` also propagates
/// state-directory read errors and appends cleanup failures to the original error.
pub fn open_receipt(path: &Path, state: &OwnerLock) -> Result<File, String> {
    let block = "KESTRIKE_SOAK_RECEIPT names a block device";
    if std::fs::metadata(path).is_ok_and(|named| named.file_type().is_block_device()) {
        return Err(block.to_owned());
    }
    let cannot = || format!("{} cannot be created", path.to_string_lossy());
    let entry = Entry::of(path).map_err(|_| cannot())?;
    #[cfg(test)]
    if let Some(pause) = BEHIND_PARENT.take() {
        pause();
    }
    let (file, created) = match entry.open(libc::O_WRONLY | libc::O_NONBLOCK) {
        Ok(file) => (blocking(file)?, false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(record) = entry.record(state)? {
                return Err(format!("KESTRIKE_SOAK_RECEIPT names the {record} record"));
            }
            still_named(state)?;
            entry.still_parent(path)?;
            let file = entry
                .open(libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
                .map_err(|_| cannot())?;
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
        Err(_) => return Err(cannot()),
    };
    let checked = file
        .metadata()
        .map_err(|error| format!("receipt: {error}"))
        .and_then(|own| {
            if own.file_type().is_block_device() {
                return Err(block.to_owned());
            }
            alias(state, &own)?;
            still_named(state)?;
            still_target(path, &own)?;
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
                Err(failed) => format!("{error}; {failed}"),
            });
        }
        Err(error) => return Err(error),
    };
    if own.is_file() {
        file.set_len(0)
            .map_err(|error| format!("receipt: {error}"))?;
    }
    Ok(file)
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

    /// The record an absent entry of this name would stand for: a reserved name in `state`, or any name in the soak
    /// store's directory under `state`, each matched by the opened parent's device and inode.
    ///
    /// # Errors
    ///
    /// `record` propagates errors from metadata lookups for `state` and the opened parent, and from [`store`].
    fn record(&self, state: &OwnerLock) -> Result<Option<String>, String> {
        let own = self
            .directory
            .metadata()
            .map_err(|error| format!("receipt: {error}"))?;
        let name = self.name.to_string_lossy();
        let state = state.directory();
        if state.is(&own).map_err(state_lookup)? && reserved(self.name.as_bytes()) {
            return Ok(Some(name.into_owned()));
        }
        let within = match store(state).map_err(store_lookup)? {
            Some(store) => store.is(&own).map_err(store_lookup)?,
            None => false,
        };
        Ok(within.then(|| format!("{STORE_DIR}/{name}")))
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

    fn still_parent(&self, path: &Path) -> Result<(), String> {
        let parent = path
            .parent()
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

    /// `remove` renames the receipt's name aside and unlinks the aside entry only where its device and inode match
    /// `own`.
    ///
    /// # Errors
    ///
    /// An absent name, or an entry at the aside name, leaves every entry where it stands. A file system that
    /// refuses `RENAME_NOREPLACE` leaves the created receipt at its name. If the device or inode differs from
    /// `own`, or the metadata lookup fails, `remove` renames the aside entry back to the receipt name under
    /// no-replace; if that rename fails, the entry stays at the aside name. A directory sync error can follow a
    /// successful unlink or restoration.
    fn remove(&self, own: &Metadata) -> Result<(), String> {
        let mut aside = self.name.to_os_string();
        aside.push(format!(".{}.aside", std::process::id()));
        let (named, kept) = (self.path.display(), self.path.with_file_name(&aside));
        let kept = kept.display();
        let failed = |error: io::Error| format!("removing the receipt: {error}");
        let synced = || {
            (self.readable.sync_all())
                .map_err(|error| format!("syncing the receipt's directory: {error}"))
        };
        match self.directory.rename_noreplace(self.name, &aside) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(format!(
                    "removing the receipt: {named} names no entry, so the cleanup removes nothing"
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(format!(
                    "removing the receipt: {kept} names an entry, so it and the entry at {named} stay"
                ));
            }
            Err(error) if error.raw_os_error() == Some(libc::EINVAL) => {
                return Err(format!(
                    "removing the receipt: the file system refuses a no-replace rename, so the created receipt \
                     stays at {named}"
                ));
            }
            Err(error) => return Err(format!("{}; {named} keeps its entry", failed(error))),
        }
        let created = self
            .directory
            .link_metadata(&aside)
            .map(|taken| (taken.dev(), taken.ino()) == (own.dev(), own.ino()));
        #[cfg(test)]
        if let Some(pause) = BEHIND_COMPARE.take() {
            pause();
        }
        if let Ok(true) = created {
            self.directory.unlink(&aside).map_err(failed)?;
            return synced();
        }
        let unread = match created {
            Err(error) => format!("removing the receipt: {kept}: {error}"),
            Ok(_) => "removing the receipt: its name links another file, which stays".to_owned(),
        };
        match self.directory.rename_noreplace(&aside, self.name) {
            Ok(()) => Err(match synced() {
                Ok(()) => unread,
                Err(unsynced) => format!("{unread}; {unsynced}"),
            }),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(format!(
                "{unread}; another entry took {named}, so the entry taken from it stays at {kept}"
            )),
            Err(error) => Err(format!(
                "{unread}; the entry taken from {named} stays at {kept}: {error}"
            )),
        }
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

/// `store` returns a held directory for [`STORE_DIR`] under `state`, or `None` on `NotFound`.
///
/// # Errors
///
/// `store` returns `NotADirectory` for a symlink or a file at that path and propagates other lookup errors.
fn store(state: &HeldDirectory) -> io::Result<Option<HeldDirectory>> {
    match state.subdirectory(OsStr::new(STORE_DIR)) {
        Ok(store) => Ok(Some(store)),
        Err(error) if error.kind() == io::ErrorKind::NotADirectory => {
            Err(io::ErrorKind::NotADirectory.into())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// `alias` rejects receipts that alias records in the locked state directory `state`: the mappings, an authority
/// file, a retained refusal record, the atomic writer's staging file of one of them, or an entry of the soak
/// store, matched by device and inode through any link.
///
/// # Errors
///
/// `alias` returns an error if the receipt aliases a state record, listing the state directory fails, [`store`]
/// returns an error, listing the store directory fails, reading a record's metadata fails with an error other than
/// `NotFound`, or reading a store entry fails.
fn alias(state: &OwnerLock, own: &Metadata) -> Result<(), String> {
    let shown = state.state_dir();
    let same = |directory: &HeldDirectory, shown: &Path, name: &OsStr| match directory
        .target_metadata(name)
    {
        Ok(record) => Ok((record.dev(), record.ino()) == (own.dev(), own.ino())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("receipt: {}: {error}", shown.join(name).display())),
    };
    let state = state.directory();
    for name in FIXED {
        for staged in [name.to_owned(), format!("{name}{STAGING_SUFFIX}")] {
            if same(state, shown, OsStr::new(&staged))? {
                return Err(format!("KESTRIKE_SOAK_RECEIPT names the {staged} record"));
            }
        }
    }
    // A retained refusal record, a hold file and their staging files carry a digest in their names, so a prefix
    // finds them.
    for name in state.names().map_err(state_lookup)? {
        if digested(name.as_bytes()) && same(state, shown, &name)? {
            return Err(format!(
                "KESTRIKE_SOAK_RECEIPT names the {} record",
                name.to_string_lossy()
            ));
        }
    }
    let Some(store) = store(state).map_err(store_lookup)? else {
        return Ok(());
    };
    for name in store.names().map_err(store_lookup)? {
        if same(&store, &shown.join(STORE_DIR), &name)? {
            return Err(format!(
                "KESTRIKE_SOAK_RECEIPT names the {STORE_DIR}/{} record",
                name.to_string_lossy()
            ));
        }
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
        name.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
    })
}

/// A case-folding directory resolves every ASCII spelling of a record's name to that record, so the match ignores
/// the case of ASCII letters. `STORE_DIR` is reserved because the soak store creates its directory under that name.
fn reserved(name: &[u8]) -> bool {
    let record = match name.len().checked_sub(STAGING_SUFFIX.len()) {
        Some(at) if name[at..].eq_ignore_ascii_case(STAGING_SUFFIX.as_bytes()) => &name[..at],
        _ => name,
    };
    FIXED
        .iter()
        .any(|fixed| record.eq_ignore_ascii_case(fixed.as_bytes()))
        || digested(name)
        || name.eq_ignore_ascii_case(STORE_DIR.as_bytes())
}

#[cfg(test)]
thread_local! {
    static BEFORE_REMOVAL: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_PARENT: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_CREATE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_COMPARE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
