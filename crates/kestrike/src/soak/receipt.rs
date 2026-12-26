//! A receipt file is distinct from every state record before the soak truncates or writes it.
//!
//! - RECEIPT-NOT-A-RECORD: the soak refuses a receipt that aliases the mappings, an authority file, a retained
//!   refusal record, a single-reach hold file, their staging files, the mark of the boot, an entry that a removal
//!   of the mark set aside or a soak-store entry before it truncates or
//!   writes the receipt.
//!   `open_receipt` preserves the contents of an existing regular file.
//!   A run refused before its first receipt write therefore keeps the receipt of an earlier run.
//! - STATE-PATH-AT-THE-OPEN: the soak refuses a receipt, ahead of its create or truncation, where the state
//!   directory's path names another directory than the one the owner lock holds, so a receipt addressed through
//!   the path is compared with the records it can reach.
//! - FIRST-OPEN-NONBLOCKING: the soak holds the owner lock across `open_receipt`, so the first open of an existing
//!   receipt takes `O_NONBLOCK` and returns without waiting for a FIFO's reader or for a lease break. A FIFO with
//!   no reader and a socket fail that open with `ENXIO`. A file under a conflicting lease fails it with
//!   `EWOULDBLOCK`, and the break that the open starts continues after the refusal. `open_receipt` returns the
//!   refusal immediately, so the lock holder waits for neither the lease break nor a reader on a replacement FIFO.
//! - STAGED-PUBLISH: when the receipt name is absent, `open_receipt` creates an unnamed file (`O_TMPFILE`) in the
//!   opened parent directory, checks that file and links it at the receipt name as its last step. `linkat` fails
//!   when an entry exists at the name. A refusal preserves existing entries.
//! - HELD-STORE: `open_receipt` requires the alias scan to list the store directory that the run opened first.

use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::time::{Duration, Instant};

use super::inputs::InForce;
use super::output::{Descriptor, Threaded};
use super::store::{Hold, Locked, PRIVATE_STORE, RESTORE, STORE_DIR};
use crate::bind::{
    ASSIGNMENT_NAME, AUTHORITY_NAME, BOOT_MARK_NAME, HOST_KEY_NAME, HeldDirectory, MAPPINGS_NAME,
    OPEN_RETRIES, OwnerLock, OwnerLockShare, Place, REFUSAL_PREFIX, STAGING_SUFFIX,
    UNCONFIRMED_PREFIX, kept_record, kept_stage, staged_record,
};

impl Locked<'_> {
    /// `open_receipt` resolves every state-record lookup through the directory the owner lock holds. After those lookups and
    /// before creating the receipt, `open_receipt` verifies that the state directory's path still names the held
    /// directory. Its first open of an existing entry follows FIRST-OPEN-NONBLOCKING.
    /// The returned [`Receipt`] truncates an existing regular file ahead of its first line.
    ///
    /// # Errors
    ///
    /// - `receipt: the owner lock: <error>` when duplicating the owner lock's descriptor fails.
    /// - `receipt: <path>: another run holds this receipt` when another open of the regular file holds its lock.
    /// - `KESTRIKE_SOAK_RECEIPT names a block device` when `path` or the opened entry is a block device.
    /// - `KESTRIKE_SOAK_RECEIPT names the <record> record` when [`placed`], [`alias`] or [`resolved`] matches the
    ///   receipt to a state record or a soak-store entry.
    /// - `receipt: the soak-store name resolves otherwise at the alias scan than at this run's first open of it`
    ///   when the scanned and held store directories differ in device, inode, or mount, or only one exists.
    /// - `receipt: the soak-store directory: <error>` when the run's first open of [`STORE_DIR`] failed.
    /// - `receipt: the state directory: the listing holds more than <limit> entries` when the state directory
    ///   lists more than [`LISTED`] names. If a scanned store directory exceeds [`LISTED`] names, its name
    ///   replaces `state` in the error.
    /// - `KESTRIKE_SOAK_RECEIPT names no path` when `path` is empty.
    /// - `receipt: the path holds <n> bytes, and a path holds at most <limit> bytes` when `path` is at least
    ///   `PATH_MAX` bytes long; `<limit>` is `PATH_MAX - 1`.
    /// - `<path> cannot be created: <cause>` when [`Entry::of`] fails, when creating the unnamed file fails with
    ///   an error other than `EOPNOTSUPP` or `EISDIR`, or when the link at the receipt name fails with `EEXIST`.
    /// - `<path> cannot be created: <cause>` with `EEXIST` when the receipt path names a dangling symbolic link.
    /// - `KESTRIKE_SOAK_RECEIPT names a FIFO with no reader or a socket: <path> is <kind>` when the first open of an
    ///   existing entry fails with `ENXIO` at a FIFO or a socket; `<kind>` is `a FIFO with no reader` or `a socket`.
    /// - `receipt: <path>: <error>` when the first open of an existing entry fails with any other error, as with
    ///   `EWOULDBLOCK` under a conflicting lease.
    /// - `receipt: /proc/thread-self/status: <error>` when the receipt name is absent and reading the calling
    ///   thread's umask fails.
    /// - `receipt: <path>: the default ACL of the receipt's directory: <error>` when the receipt name is absent and
    ///   [`HeldDirectory::inherits_acl`] fails.
    /// - `receipt: <path>: a receipt that does not exist yet needs a directory whose file system makes a file with
    ///   no name (O_TMPFILE): <error>; create the file first, which the run then opens and empties, or name a
    ///   directory of another file system` when creating the unnamed file fails with `EOPNOTSUPP` or `EISDIR`.
    /// - `<path> has no room for a first line: <error>` when [`room`] returns an error for a regular file.
    /// - `receipt: publishing <path>: <error>` when the link at the receipt name fails with an error other than
    ///   `EEXIST`.
    pub fn open_receipt(&self, path: &Path, inputs: &InForce) -> Result<Receipt, String> {
        let share = (self.share()).map_err(|error| format!("receipt: the owner lock: {error}"))?;
        let file = opened(path, self, self.store())?;
        Ok(Receipt::over(
            file,
            Some(share),
            inputs.receipt_line(),
            super::SMOKE.patience,
        ))
    }
}

#[cfg(test)]
fn open_receipt(path: &Path, state: &OwnerLock) -> Result<File, String> {
    let state = Locked::under(state);
    opened(path, &state, state.store())
}

/// A `Receipt` opened on an existing regular file preserves its contents until truncation succeeds.
pub struct Receipt {
    stage: Stage,
    line: Vec<u8>,
    patience: Duration,
}

enum Stage {
    Untouched {
        output: Descriptor,
        first: String,
    },
    Writing {
        writer: Threaded,
        until: Option<Instant>,
    },
    Ended,
}

pub(super) const LINE_LIMIT: usize = libc::PIPE_BUF;

fn ended() -> io::Error {
    io::Error::other("an earlier line of the receipt was not written whole")
}

impl Receipt {
    pub(crate) fn over(
        file: File,
        lock: Option<OwnerLockShare>,
        first: String,
        patience: Duration,
    ) -> Self {
        let output = Descriptor::emptying(file, lock);
        Self {
            stage: Stage::Untouched { output, first },
            line: Vec::new(),
            patience,
        }
    }

    fn hand(&mut self, line: Vec<u8>) -> io::Result<()> {
        self.taken(true)?;
        let line = String::from_utf8(line)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let (mut writer, text) = match std::mem::replace(&mut self.stage, Stage::Ended) {
            Stage::Untouched { output, first } => {
                (Threaded::new(output, self.patience)?, first + &line)
            }
            Stage::Writing { writer, .. } => (writer, line),
            Stage::Ended => return Err(ended()),
        };
        let until = Some(writer.begin(text)?);
        self.stage = Stage::Writing { writer, until };
        Ok(())
    }

    fn taken(&mut self, wait: bool) -> io::Result<()> {
        let (writer, until) = match &mut self.stage {
            Stage::Untouched { .. } => return Ok(()),
            Stage::Writing { writer, until } => (writer, until),
            Stage::Ended => return Err(ended()),
        };
        let Some(deadline) = *until else {
            return Ok(());
        };
        let heard = match wait {
            true => writer.heard(deadline),
            false => (writer.ended(deadline)).ok_or(io::ErrorKind::WouldBlock)?,
        };
        *until = None;
        if heard.is_err() {
            self.stage = Stage::Ended;
        }
        heard
    }
}

impl Write for Receipt {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let end = bytes.iter().position(|&byte| byte == b'\n');
        let taken = end.map_or(bytes.len(), |at| at + 1);
        if taken > LINE_LIMIT.saturating_sub(self.line.len()) {
            self.stage = Stage::Ended;
            let long = format!("a line of the receipt passes {LINE_LIMIT} bytes");
            return Err(io::Error::new(io::ErrorKind::InvalidData, long));
        }
        self.line.extend_from_slice(&bytes[..taken]);
        if end.is_some() {
            let line = std::mem::take(&mut self.line);
            self.hand(line)?;
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.line.is_empty() {
            let open = "a line of the receipt has no line feed";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, open));
        }
        self.taken(false)
    }
}

fn opened(path: &Path, state: &OwnerLock, store: &Hold) -> Result<File, String> {
    let block = "KESTRIKE_SOAK_RECEIPT names a block device";
    if std::fs::metadata(path).is_ok_and(|named| named.file_type().is_block_device()) {
        return Err(block.to_owned());
    }
    let cannot = |cause: &dyn std::fmt::Display| {
        format!("{} cannot be created: {cause}", path.to_string_lossy())
    };
    let length = path.as_os_str().len();
    if length == 0 {
        return Err("KESTRIKE_SOAK_RECEIPT names no path".to_owned());
    }
    if length >= libc::PATH_MAX as usize {
        return Err(format!(
            "receipt: the path holds {length} bytes, and a path holds at most {} bytes",
            libc::PATH_MAX - 1
        ));
    }
    let entry = Entry::of(path).map_err(|unplaced| cannot(&unplaced))?;
    #[cfg(test)]
    if let Some(pause) = BEHIND_PARENT.take() {
        pause();
    }
    let (file, staged) = match entry.open(libc::O_WRONLY | libc::O_NONBLOCK) {
        Ok(file) => (file, false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(record) = entry.record(state, store, None)? {
                return Err(named(path, &record));
            }
            still_named(state)?;
            entry.still_parent()?;
            entry.vacant().map_err(|held| cannot(&held))?;
            let mask = umask().map_err(|error| format!("receipt: {UMASK_SOURCE}: {error}"))?;
            #[cfg(test)]
            if let Some(change) = BEHIND_UMASK.take() {
                change();
            }
            let mode = entry.mode(mask).map_err(|error| {
                format!(
                    "receipt: {}: the default ACL of the receipt's directory: {error}",
                    path.display()
                )
            })?;
            let file = entry.stage(mode).map_err(|error| unstaged(path, &error))?;
            (file, true)
        }
        Err(error) => {
            let stream = (error.raw_os_error() == Some(libc::ENXIO))
                .then(|| entry.stream())
                .flatten();
            return Err(match stream {
                Some(kind) => format!("{NO_READER}: {} is {kind}", path.display()),
                None => format!("receipt: {}: {error}", path.display()),
            });
        }
    };
    let own = file
        .metadata()
        .map_err(|error| format!("receipt: {error}"))?;
    if own.file_type().is_block_device() {
        return Err(block.to_owned());
    }
    #[cfg(test)]
    if let Some(pause) = BEHIND_OPEN.take() {
        pause();
    }
    let scanned = alias(state, &own, path)?;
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
        return Err(named(path, &record));
    }
    if own.is_file() {
        file.try_lock().map_err(|error| {
            let why = match error {
                std::fs::TryLockError::WouldBlock => "another run holds this receipt".to_owned(),
                std::fs::TryLockError::Error(error) => error.to_string(),
            };
            format!("receipt: {}: {why}", path.display())
        })?;
        if !staged && let Some(record) = resolved(path, &own, state, store, scanned.as_ref())? {
            return Err(named(path, &record));
        }
        room(&file, staged).map_err(|error| {
            format!(
                "{} has no room for a first line: {error}",
                path.to_string_lossy()
            )
        })?;
    }
    if staged {
        entry.still_parent()?;
        if let Err(error) = entry.publish(&file) {
            let failed = || match error.kind() {
                io::ErrorKind::AlreadyExists => cannot(&error),
                _ => format!("receipt: publishing {}: {error}", path.display()),
            };
            let may_stand = |seen: &dyn std::fmt::Display| {
                format!(
                    "receipt: publishing {}: {error}, and the receipt may stand: {seen}",
                    path.display()
                )
            };
            // A link can install its entry and still return an error. `file` stays open through these reads, so
            // its device and inode identify the staged file alone. Its link count is 0 until a link installs an
            // entry and stays above 0 while an entry names the file, under the receipt's name or a renamed one.
            match entry.published(&file) {
                Ok(Some(true)) => {}
                Ok(Some(false) | None) => match file.metadata().map(|meta| meta.nlink()) {
                    Ok(0) => return Err(failed()),
                    Ok(_) => return Err(may_stand(&LINKED)),
                    Err(count) => return Err(may_stand(&count)),
                },
                Err(look) => return Err(may_stand(&look)),
            }
        }
    }
    Ok(file)
}

struct Entry<'p> {
    directory: HeldDirectory,
    name: &'p OsStr,
    path: &'p Path,
}

impl<'p> Entry<'p> {
    fn of(path: &'p Path) -> Result<Self, Unplaced> {
        let (parent, name) = HeldDirectory::split(path).map_err(|_| Unplaced::Name)?;
        let directory = HeldDirectory::open(parent).map_err(Unplaced::Directory)?;
        // `of` requires read permission on the receipt's directory.
        directory.readable().map_err(Unplaced::Unread)?;
        Ok(Self {
            directory,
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

    /// `vacant` returns `EEXIST` even when a dangling symbolic link occupies the receipt name.
    fn vacant(&self) -> io::Result<()> {
        match self.directory.link_metadata(self.name) {
            Ok(_) => Err(io::Error::from_raw_os_error(libc::EEXIST)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// `stream` follows a final symbolic link and names the kind of stream there, [`FIFO`] or [`SOCKET`], and
    /// answers `None` for every other kind and for a failed lookup. The lookup follows the failed open, so
    /// replacing the entry between open and lookup can change the refusal text; the caller refuses the open
    /// either way.
    fn stream(&self) -> Option<&'static str> {
        let kind = self.directory.target_metadata(self.name).ok()?.file_type();
        if kind.is_fifo() {
            Some(FIFO)
        } else if kind.is_socket() {
            Some(SOCKET)
        } else {
            None
        }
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

    /// `mode` returns the mode the receipt's create requests: `0o666` where the receipt's directory carries a
    /// default ACL, which the file system applies in the umask's place, and `0o666 & !mask` elsewhere, so the
    /// staged file takes the mode of a file created at the name with `O_CREAT` and `0o666`. `mask` is the
    /// calling thread's umask.
    fn mode(&self, mask: u32) -> io::Result<u32> {
        #[cfg(test)]
        if let Some(code) = UNREAD_ACL.take() {
            return Err(io::Error::from_raw_os_error(code));
        }
        Ok(if self.directory.inherits_acl()? {
            0o666
        } else {
            0o666 & !mask
        })
    }

    fn stage(&self, mode: u32) -> io::Result<File> {
        #[cfg(test)]
        STAGE_CALLS.set(STAGE_CALLS.get() + 1);
        self.directory.unnamed_with(mode)
    }

    /// `published` opens the receipt's name as the link itself and compares the opened entry with `file` by
    /// device and inode. It returns `Ok(None)` only when that open returns `NotFound`.
    ///
    /// # Errors
    ///
    /// `published` propagates every other error of the open and each error of the two metadata reads.
    fn published(&self, file: &File) -> io::Result<Option<bool>> {
        let flags = libc::O_PATH | libc::O_NOFOLLOW;
        let named = match self.directory.entry(self.name, flags, 0) {
            Ok(named) => named,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        #[cfg(test)]
        if let Some(code) = UNREAD_NAME.take() {
            return Err(io::Error::from_raw_os_error(code));
        }
        let (named, own) = (named.metadata()?, file.metadata()?);
        Ok(Some((named.dev(), named.ino()) == (own.dev(), own.ino())))
    }

    fn publish(&self, file: &File) -> io::Result<()> {
        let made = self.directory.link(file, self.name);
        #[cfg(test)]
        let made = match BEHIND_LINK.take() {
            Some(change) => change(made),
            None => made,
        };
        made
    }
}

/// [`Entry::of`] returns `Unplaced` on failure. Its `Display` text supplies `<cause>` in
/// `<path> cannot be created: <cause>`.
#[derive(Debug)]
enum Unplaced {
    Name,
    Directory(io::Error),
    Unread(io::Error),
}

impl std::fmt::Display for Unplaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name => f.write_str("the path ends in no file name"),
            Self::Directory(error) => write!(f, "its directory: {error}"),
            Self::Unread(error) => write!(f, "its directory cannot be read: {error}"),
        }
    }
}

fn unstaged(path: &Path, error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(libc::EOPNOTSUPP | libc::EISDIR) => format!(
            "receipt: {}: a receipt that does not exist yet needs a directory whose file system makes a file with \
             no name (O_TMPFILE): {error}; create the file first, which the run then opens and empties, or name a \
             directory of another file system",
            path.display()
        ),
        _ => format!("{} cannot be created: {error}", path.to_string_lossy()),
    }
}

const ROOM: u64 = 4096;

/// For a staged file, `room` attempts to write [`ROOM`] zero bytes at offset 0, then attempts to truncate the file
/// to length 0, whether or not the write succeeded. For a standing file, `room` requests a reservation of
/// [`ROOM`] bytes starting at the file's end with `FALLOC_FL_KEEP_SIZE`, which preserves the file's contents and
/// length. After every reservation attempt, `room` tries to restore the file's saved access and modification
/// times.
///
/// # Errors
///
/// For a staged file, `room` returns the write's error, or the truncation's error when the write succeeded. For
/// a standing file, `room` returns `EFBIG` when the file's end plus [`ROOM`] exceeds the soft file size limit,
/// the error of reading the file's times, and the reservation's error except `EOPNOTSUPP`, which it reports as
/// success.
fn room(file: &File, staged: bool) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    if staged {
        use std::os::unix::fs::FileExt;
        let written = file.write_all_at(&[0; ROOM as usize], 0);
        let reset = file.set_len(0);
        return written.and(reset);
    }
    let end = file.metadata()?.len();
    #[cfg(test)]
    if let Some(pause) = BEHIND_END.take() {
        pause();
    }
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is an initialized `rlimit` that `getrlimit` writes during the call.
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let past = io::Error::from_raw_os_error(libc::EFBIG);
    if end.saturating_add(ROOM) > limit.rlim_cur {
        return Err(past);
    }
    let Ok(offset) = libc::off_t::try_from(end) else {
        return Err(past);
    };
    let keep = libc::FALLOC_FL_KEEP_SIZE;
    let stood = file.metadata()?;
    let times = std::fs::FileTimes::new()
        .set_accessed(stood.accessed()?)
        .set_modified(stood.modified()?);
    // SAFETY: `file` keeps its descriptor open throughout the `fallocate` call.
    let reserved = unsafe { libc::fallocate(file.as_raw_fd(), keep, offset, ROOM.cast_signed()) };
    let error = io::Error::last_os_error();
    #[cfg(test)]
    let (reserved, error) = match BEHIND_RESERVATION.take() {
        Some(refused) => (-1, refused(file)),
        None => (reserved, error),
    };
    // A file system can set the modification time before its allocation fails. `futimens` requires file
    // ownership or appropriate privilege to set explicit timestamps.
    let _ = file.set_times(times);
    match (reserved, error.raw_os_error()) {
        (0, _) | (_, Some(libc::EOPNOTSUPP)) => Ok(()),
        _ => Err(error),
    }
}

const MOVED: &str = "receipt: the receipt's path names another entry than the one opened";
const LINKED: &str = "the staged file holds a link";
const NO_READER: &str = "KESTRIKE_SOAK_RECEIPT names a FIFO with no reader or a socket";
const FIFO: &str = "a FIFO with no reader";
const SOCKET: &str = "a socket";
const UMASK_SOURCE: &str = "/proc/thread-self/status";

const UMASK_BYTES: usize = 64 * 1024;

/// `umask` reads the calling thread's file mode creation mask from [`UMASK_SOURCE`].
fn umask() -> io::Result<u32> {
    #[cfg(test)]
    if let Some(source) = UMASK_AT.take() {
        return umask_at(&source);
    }
    umask_at(Path::new(UMASK_SOURCE))
}

/// `O_NONBLOCK` lets `umask_at` reach the file-type check even when a FIFO has no writer.
///
/// # Errors
///
/// `umask_at` returns `InvalidInput` when the opened `source` is a directory or special file, and `InvalidData`
/// when it holds more than [`UMASK_BYTES`] bytes. It propagates the errors of the open, the metadata read,
/// [`read_retried`] and [`umask_of`].
fn umask_at(source: &Path) -> io::Result<u32> {
    let (directory, name) = HeldDirectory::containing(source)?;
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY;
    let file = directory.entry(name, flags, 0)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut status = Vec::new();
    let mut block = [0; 4096];
    loop {
        let read = read_retried(&file, &mut block)?;
        if read == 0 {
            break;
        }
        status.extend_from_slice(&block[..read]);
        if status.len() > UMASK_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("holds more than {UMASK_BYTES} bytes"),
            ));
        }
    }
    umask_of(&status)
}

/// # Errors
///
/// `read_retried` returns `Interrupted` when `EINTR` ends the first `read` call and each of its [`OPEN_RETRIES`]
/// retries, and propagates every other `read` error.
fn read_retried(file: &File, block: &mut [u8]) -> io::Result<usize> {
    let mut retries = OPEN_RETRIES;
    loop {
        match read_once(file, block) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted && retries > 0 => {
                retries -= 1;
            }
            read => return read,
        }
    }
}

fn read_once(mut file: &File, block: &mut [u8]) -> io::Result<usize> {
    #[cfg(test)]
    if let Some(left) = INTERRUPTED_READS.get().checked_sub(1) {
        INTERRUPTED_READS.set(left);
        return Err(io::Error::from_raw_os_error(libc::EINTR));
    }
    file.read(block)
}

/// `umask_of` reads the one `Umask:` line of a task's status text: a tab, then one to four octal digits of a value
/// up to `0o777`. It splits `status` at line feeds and accepts arbitrary bytes on every other line.
///
/// # Errors
///
/// `umask_of` returns `InvalidData` for a text that ends outside a line feed, and for a missing, repeated or
/// malformed `Umask:` line.
fn umask_of(status: &[u8]) -> io::Result<u32> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let lines = status.strip_suffix(b"\n").ok_or_else(invalid)?;
    let mut fields = lines
        .split(|byte| *byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"Umask:"));
    let (Some(field), None) = (fields.next(), fields.next()) else {
        return Err(invalid());
    };
    let digits = field.strip_prefix(b"\t").ok_or_else(invalid)?;
    if !(1..=4).contains(&digits.len()) {
        return Err(invalid());
    }
    let mut mask = 0;
    for digit in digits {
        if !(b'0'..=b'7').contains(digit) {
            return Err(invalid());
        }
        mask = mask << 3 | u32::from(digit - b'0');
    }
    if mask > 0o777 {
        return Err(invalid());
    }
    Ok(mask)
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
    let names = state
        .names_within(LISTED, |name| {
            name.eq_ignore_ascii_case(STORE_DIR.as_bytes())
        })
        .map_err(state_lookup)?;
    for opened in spellings(state, &names, beside) {
        let (spelling, directory) = opened?;
        if directory
            .is(own)
            .map_err(|error| spelled_lookup(spelling, error))?
        {
            return Ok(Some(format!("{}/{shown}", spelling.to_string_lossy())));
        }
    }
    Ok(None)
}

/// `spellings` opens, in the order of `names`, each name that matches [`STORE_DIR`] under ASCII case folding as a
/// directory of `state`, and yields the name with the opened directory. If `beside` is true, it skips a name
/// whose open fails with `NotADirectory` or `NotFound`.
///
/// # Errors
///
/// For every other open failure, `spellings` yields an error that includes the matching name.
fn spellings<'a>(
    state: &'a HeldDirectory,
    names: &'a [OsString],
    beside: bool,
) -> impl Iterator<Item = Result<(&'a OsString, HeldDirectory), String>> + 'a {
    names
        .iter()
        .filter(|name| name.as_bytes().eq_ignore_ascii_case(STORE_DIR.as_bytes()))
        .filter_map(move |name| match state.subdirectory(name) {
            Ok(directory) => Some(Ok((name, directory))),
            Err(error)
                if beside
                    && matches!(
                        error.kind(),
                        io::ErrorKind::NotADirectory | io::ErrorKind::NotFound
                    ) =>
            {
                None
            }
            Err(error) => Some(Err(spelled_lookup(name, bare(error)))),
        })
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

/// `listed` is the `state` listing. Where [`STORE_DIR`] names no entry, `listed_store` opens each listed name that
/// matches [`STORE_DIR`] under ASCII case folding as a directory without following a link. A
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
    let spelled = spellings(state, listed, false)
        .map(|opened| opened.map(|(name, directory)| (name.clone(), directory)))
        .collect::<Result<_, String>>()?;
    Ok(Listed::Spelled(spelled))
}

/// `alias` rejects receipts that alias records in the locked state directory `state`: the mappings, an authority
/// file, a retained refusal record, the atomic writer's staging file for any such record, the mark of the boot,
/// an entry that a removal of the mark set aside, or an entry of a scanned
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
fn alias(
    state: &OwnerLock,
    own: &Metadata,
    receipt: &Path,
) -> Result<Option<HeldDirectory>, String> {
    let shown = state.state_dir();
    let state = state.directory();
    let above = state.place().map_err(state_lookup)?.mount;
    let same = |directory: &HeldDirectory, shown: &Path, name: &OsStr, scan: Scan| {
        let scanned = scanned_entry(directory, scan.mount, name, scan.followed);
        match scanned {
            Ok(record) => Ok((record.dev(), record.ino()) == (own.dev(), own.ino())),
            Err(error) if !scan.listed && error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("receipt: {}: {error}", shown.join(name).display())),
        }
    };
    for name in FIXED {
        for staged in [name.to_owned(), format!("{name}{STAGING_SUFFIX}")] {
            if same(state, shown, OsStr::new(&staged), Scan::fixed(above))? {
                return Err(named(receipt, &staged));
            }
        }
    }
    // A retained refusal record, a hold file and their staging files carry a digest in their names, and the mark
    // of the boot and an entry that a removal of it set aside open with the mark's name, so a prefix
    // finds them. The scan compares each listed record and staging file, the fixed ones included, by device and
    // inode.
    #[cfg(test)]
    if let Some(pause) = BEHIND_FIXED.take() {
        pause();
    }
    let names = state.names_within(LISTED, reserved).map_err(state_lookup)?;
    #[cfg(test)]
    if let Some(pause) = BEHIND_STATE_LISTING.take() {
        pause();
    }
    for name in &names {
        let scan = Scan::listed(above, name.as_bytes());
        if listed_record(name.as_bytes()) && same(state, shown, name, scan)? {
            return Err(named(receipt, &name.to_string_lossy()));
        }
    }
    let scan = |directory: &HeldDirectory, spelling: &OsStr| {
        let mount = (directory.place())
            .map_err(|error| spelled_lookup(spelling, error))?
            .mount;
        if mount != above {
            return Err(format!(
                "receipt: {}: {MOUNTED}",
                shown.join(spelling).display()
            ));
        }
        let names = (directory.names_within(LISTED, |_| true))
            .map_err(|error| unlisted(directory, spelling, error))?;
        #[cfg(test)]
        if let Some(pause) = BEHIND_STORE_LISTING.take() {
            pause();
        }
        for name in names {
            if same(directory, &shown.join(spelling), &name, Scan::stored(above))? {
                let record = format!("{}/{}", spelling.to_string_lossy(), name.to_string_lossy());
                return Err(named(receipt, &record));
            }
        }
        Ok(())
    };
    let store = match listed_store(state, &names)? {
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

/// The receipt's open refuses a state directory or a scanned store directory whose listing holds more than
/// `LISTED` names.
const LISTED: usize = 1 << 14;

/// `scanned_entry` opens the directory entry `name` itself and returns the metadata the alias scan compares: the
/// entry's own, or its target's when `followed` is true and the entry is a symbolic link. `mount` is the mount ID
/// of `directory`.
///
/// # Errors
///
/// `scanned_entry` returns an error with the text [`MOUNTED`] when the opened entry's mount ID differs from
/// `mount`. It propagates the errors of the open, of [`Place::of`] and of the metadata reads.
fn scanned_entry(
    directory: &HeldDirectory,
    mount: u64,
    name: &OsStr,
    followed: bool,
) -> io::Result<Metadata> {
    let entry = directory.entry(name, libc::O_PATH | libc::O_NOFOLLOW, 0)?;
    if Place::of(&entry)?.mount != mount {
        return Err(io::Error::other(MOUNTED));
    }
    let own = entry.metadata()?;
    if followed && own.file_type().is_symlink() {
        return directory.target_metadata(name);
    }
    Ok(own)
}

#[derive(Clone, Copy)]
struct Scan {
    mount: u64,
    listed: bool,
    followed: bool,
}

impl Scan {
    fn fixed(mount: u64) -> Self {
        Self {
            mount,
            listed: false,
            followed: true,
        }
    }

    fn listed(mount: u64, name: &[u8]) -> Self {
        Self {
            mount,
            listed: true,
            followed: record_name(name),
        }
    }

    fn stored(mount: u64) -> Self {
        Self {
            mount,
            listed: true,
            followed: true,
        }
    }
}

fn named(receipt: &Path, record: &str) -> String {
    let refusal = format!("KESTRIKE_SOAK_RECEIPT names the {record} record");
    let name = record.rsplit('/').next().unwrap_or(record);
    match kept_stage(name.as_bytes()) {
        Some(_) => format!(
            "{refusal}: kestrike-bind --move-kept keeps a staging entry under that name; give the receipt at {receipt:?} another path"
        ),
        None => refusal,
    }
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
    let line = format!(
        "receipt: the {} directory: {error}",
        spelling.to_string_lossy()
    );
    match error.kind() {
        io::ErrorKind::NotADirectory => format!("{line}; {}", store_act(spelling)),
        _ => line,
    }
}

fn store_act(spelling: &OsStr) -> String {
    if spelling == STORE_DIR {
        return PRIVATE_STORE.to_owned();
    }
    format!(
        "{STORE_DIR} names no entry here: where this volume was soaked before, {RESTORE}; where this is its first run, move {} out of the state directory and run again",
        spelling.to_string_lossy()
    )
}

fn unlisted(directory: &HeldDirectory, spelling: &OsStr, error: io::Error) -> String {
    let denied = error.kind() == io::ErrorKind::PermissionDenied;
    let open = |own: Metadata| {
        let user = std::fs::metadata("/proc/self").map(|user| user.uid());
        own.mode() & 0o777 != 0o700 || user.is_ok_and(|user| user != own.uid())
    };
    let line = spelled_lookup(spelling, error);
    match denied && directory.metadata().is_ok_and(open) {
        true => format!("{line}; {}", store_act(spelling)),
        false => line,
    }
}

const FIXED: [&str; 4] = [
    MAPPINGS_NAME,
    HOST_KEY_NAME,
    ASSIGNMENT_NAME,
    AUTHORITY_NAME,
];
/// The names told by how they open: a retained record's two prefixes, and the name of the mark of the boot, which
/// the entry that a removal of the mark sets aside opens with as well.
const DIGESTED: [&str; 3] = [REFUSAL_PREFIX, UNCONFIRMED_PREFIX, BOOT_MARK_NAME];

pub(crate) fn digested(name: &[u8]) -> bool {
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
fn record_name(name: &[u8]) -> bool {
    let record = staged_record(name).unwrap_or(name);
    FIXED
        .iter()
        .any(|fixed| record.eq_ignore_ascii_case(fixed.as_bytes()))
        || digested(name)
        || name.eq_ignore_ascii_case(STORE_DIR.as_bytes())
}

fn reserved(name: &[u8]) -> bool {
    record_name(name) || kept_record(name)
}

/// `listed_record` selects the listed state names that the alias scan compares by device and inode: the fixed
/// records, their staging files and the names told by how they open. The scan lists the entries inside [`STORE_DIR`] separately.
fn listed_record(name: &[u8]) -> bool {
    reserved(name) && !name.eq_ignore_ascii_case(STORE_DIR.as_bytes())
}

#[cfg(test)]
thread_local! {
    static STAGE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static BEHIND_LINK: std::cell::Cell<Option<Linked>> = const { std::cell::Cell::new(None) };
    static BEHIND_UMASK: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    /// `Entry::published` returns this error number in place of its metadata reads on the calling thread's next
    /// call that opens the receipt's name.
    static UNREAD_NAME: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// When set, `UNREAD_ACL` makes the calling thread's next `Entry::mode` call return an `io::Error` with the
    /// stored OS error code before reading the default ACL.
    static UNREAD_ACL: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// `umask` reads this path in place of [`UMASK_SOURCE`] on the calling thread's next call.
    static UMASK_AT: std::cell::Cell<Option<std::path::PathBuf>> = const { std::cell::Cell::new(None) };
    /// `read_once` simulates `EINTR` for the calling thread's next `INTERRUPTED_READS` attempts, ahead of the
    /// `read` system call.
    static INTERRUPTED_READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static BEHIND_PARENT: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_OPEN: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_FIXED: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STATE_LISTING: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STORE_LOOKUP: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STORE_LISTING: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_ALIAS: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_STILL_STORE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BEHIND_END: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    /// After the calling thread's next `fallocate`, `room` uses the stored callback's error as the reservation
    /// failure and treats `EOPNOTSUPP` as success.
    static BEHIND_RESERVATION: std::cell::Cell<Option<Refused>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
type Refused = Box<dyn FnOnce(&File) -> io::Error>;

#[cfg(test)]
type Linked = Box<dyn FnOnce(io::Result<()>) -> io::Result<()>>;

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
