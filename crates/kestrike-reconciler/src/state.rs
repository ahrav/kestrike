//! The state directory: the store client's durable watermark (`watermark`, a `storage::store::FileLog`) and the
//! files the service publishes there. A [`State`] holds the directory open and its exclusive `flock` for its life,
//! so one process at a time uses a state directory (ONE-WRITER, which `FileLog` requires of its log).
//!
//! LOCKED-DIRECTORY: `State` anchors entry lookups and directory enumeration to its open directory descriptor.
//! `State` keeps the
//! configured path for messages. [`State::log`] consumes
//! the `State` into the [`Watermarks`] that hold the log, so the lock and the descriptor last as long as the log.
//!
//! WATERMARK: [`State::open`] answers [`StateError::Staging`] where [`FileLog::swept`] keeps an entry at
//! `watermark.tmp`. [`State::init`] keeps an existing watermark and answers [`StateError::Used`] for a
//! directory that lists another entry: it records `Watermark::default` only in an empty directory.
//! [`State::log`] requires a recorded watermark, since a client that opened over a lost log would accept a
//! regressed store as current.
//!
//! A [`StateError`] displays its cause without the directory's path; the binary names the path ahead of it, for
//! `init` and for `run` alike. A watermark file that its load or reload refused reads as the file `watermark`
//! with the condition the read met (`Unloaded`); one of another owner or mode reads in the log's own words.

use std::ffi::OsStr;
use std::fmt;
use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use kestrike::bind::HeldDirectory;
use kestrike::storage::store::{
    FileLog, Key, LogReading, Unloaded, UnreadFormat, Watermark, WatermarkLog,
};

/// The watermark file's name in the state directory.
pub const WATERMARK: &str = "watermark";
/// The entry that a run leaves behind a withdrawn store client. The unit refuses each start while it stands, and a
/// person who has read the cause removes it.
pub const WITHDRAWN: &str = "withdrawn";

#[derive(Debug)]
pub enum StateError {
    Io(io::Error),
    /// The directory belongs to another user or grants a permission to its group or to others.
    Shared,
    /// Another open of the directory holds its lock.
    Busy,
    /// `log` found an empty directory.
    Uninitialized,
    /// `init` found a watermark already recorded.
    Initialized,
    /// The watermark entry is a regular file with more than one hard link.
    Linked,
    /// `init` or `log` found no `watermark` and a nonempty directory. A file of an earlier run and an entry that preceded the service, such as a file system root's
    /// `lost+found`, look alike, and an empty watermark could reset the one an earlier run raised.
    Used,
    /// Opening the directory fails if the staging sweep retains `watermark.tmp` or a sweep step fails. The third
    /// field holds `Some(error)` if loading `watermark` after the sweep fails and `None` if it succeeds.
    Staging(PathBuf, Vec<kestrike::bind::KeptStaging>, Option<io::Error>),
    /// The reader preserves the watermark when it encounters an unreadable format.
    Unread(UnreadFormat),
    Entry(String, io::Error),
}

impl StateError {
    pub(crate) fn log(error: io::Error) -> Self {
        match LogReading::of(&error) {
            LogReading::Unread(cause) => Self::Unread(cause),
            _ => Self::Io(error),
        }
    }
}

const KEPT_STEP: &str = "with the service stopped, move no kept staging entry and put no file in the place of \
                         `watermark` or under a staging name; see RB-control-plane step 3";

const WRITER_FIRST: &str = "with the service stopped, keep the `watermark` and each kept staging entry in place \
                            and run the binary that wrote the `watermark`, which reads it or names its damage; \
                            a staging entry that binary keeps as well goes by that binary's own line";

const KEPT_FAILED: &str = "with the service stopped, keep the `watermark` and each kept staging entry in place \
                           and restore nothing: the read of the `watermark` failed and told no format version";

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => match Unloaded::of(error) {
                None => write!(f, "{error}"),
                Some(condition) => {
                    let met = match condition {
                        Unloaded::Kind => "is no regular file",
                        Unloaded::Length => {
                            "is longer than a watermark file can be, or its read ended short of its length"
                        }
                        Unloaded::Decode => "does not decode as a watermark",
                    };
                    write!(f, "the file `{WATERMARK}` {met}")
                }
            },
            Self::Shared => f.write_str(
                "the directory must belong to this process's user and grant no group or other permission",
            ),
            Self::Busy => f.write_str("another process holds the directory's lock"),
            Self::Uninitialized => f.write_str(
                "no watermark is recorded; run `init` only for the first reconciler the zone has had, and bring \
                 the recorded watermark into a directory whose zone has run before, on this host or another",
            ),
            Self::Initialized => f.write_str("a watermark is already recorded"),
            Self::Linked => f.write_str("the watermark file has more than one hard link"),
            Self::Used => f.write_str(
                "the directory holds no watermark and holds another entry, and `init` records the empty watermark \
                 only in an empty directory; restore the watermark of a directory that has run before, and give a \
                 first initialization an empty directory",
            ),
            Self::Staging(directory, kept, loaded) => {
                let reading = loaded.as_ref().map(|error| (LogReading::of(error), error));
                let act = match reading {
                    None | Some((LogReading::Known, _)) => KEPT_STEP.to_owned(),
                    Some((LogReading::Unread(cause), _)) => {
                        format!("the file `{WATERMARK}` states {cause}; {WRITER_FIRST}")
                    }
                    Some((LogReading::Misplaced, error)) => error.to_string(),
                    Some((LogReading::Failed, error)) => format!("{KEPT_FAILED}: {error}"),
                };
                let joined = kestrike::bind::KeptStaging::joined(kept, directory, &act);
                match kept.iter().any(|kept| kept.entry().is_some()) {
                    true => write!(f, "{joined}"),
                    false => write!(
                        f,
                        "{joined}; open the directory again once the step that failed succeeds"
                    ),
                }
            }
            Self::Unread(cause) => write!(
                f,
                "the file `{WATERMARK}`: {cause}; run the binary that wrote it; the file stands as it was written"
            ),
            Self::Entry(name, error) => write!(
                f,
                "the entry `{name}` could not be compared with the input files: {error}"
            ),
        }
    }
}

/// An open, locked state directory.
#[derive(Debug)]
pub struct State {
    /// The configured path, for messages.
    path: PathBuf,
    /// The open directory, whose `flock` lasts until this value drops and closes it.
    handle: HeldDirectory,
}

/// Syncs the directory that holds the entry `path`, so the entry's creation is durable. The root has no parent, and
/// for it the call returns at once.
fn sync_parent(path: &Path) -> io::Result<()> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(parent)?
        .sync_all()
}

fn opened(path: &Path) -> io::Result<File> {
    // `O_NOFOLLOW` covers the final component only, and Linux follows a symlink named with a trailing `/` or
    // `/.`. The path's components drop both endings, so the flag applies to the directory's own name.
    let named: PathBuf = path.components().collect();
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(named)
}

pub(crate) fn place(path: &Path) -> io::Result<crate::file::Place> {
    let meta = opened(path)?.metadata()?;
    Ok((meta.dev(), meta.ino()))
}

/// `LockedState` holds the directory lock before the staging sweep produces a [`State`].
#[derive(Debug)]
pub struct LockedState {
    state: State,
    /// The device and inode numbers of the locked directory.
    identity: (u64, u64),
}

impl LockedState {
    /// Opens the directory at `path` and takes its exclusive lock.
    ///
    /// # Errors
    ///
    /// [`StateError::Io`] for a failed open or metadata read, a symlink or a non-directory at `path` included, then
    /// [`StateError::Shared`], then [`StateError::Busy`] or the lock call's [`StateError::Io`].
    /// `open` returns the `InvalidData` error of `reaches_held` as [`StateError::Io`], ahead of the lock.
    /// `reaches_held` fails when `/proc/thread-self/fd/<n>/.` reaches another directory than the opened one.
    pub fn open(path: &Path) -> Result<Self, StateError> {
        let directory = opened(path).map_err(StateError::Io)?;
        let meta = directory.metadata().map_err(StateError::Io)?;
        if !crate::file::private(&meta).map_err(StateError::Io)? {
            return Err(StateError::Shared);
        }
        let own = format!("/proc/thread-self/fd/{}/.", directory.as_raw_fd());
        kestrike::bind::reaches_held(Path::new(&own), directory.as_fd()).map_err(StateError::Io)?;
        match directory.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(StateError::Busy),
            Err(TryLockError::Error(error)) => return Err(StateError::Io(error)),
        }
        // The duplicate shares the locked open file description, so the `flock` outlives `directory`.
        let handle = HeldDirectory::duplicate(directory.as_fd()).map_err(StateError::Io)?;
        Ok(Self {
            identity: (meta.dev(), meta.ino()),
            state: State {
                path: path.to_owned(),
                handle,
            },
        })
    }

    /// Makes the directory at `path` with mode 0700 when it is missing (its parent must exist), syncs its parent so
    /// the directory's entry is durable, whether this call or an earlier one made it, then opens it as
    /// [`LockedState::open`] does.
    ///
    /// # Errors
    ///
    /// [`StateError::Io`] for a failed create or parent sync, then [`LockedState::open`]'s errors.
    pub fn create(path: &Path) -> Result<Self, StateError> {
        match DirBuilder::new().mode(0o700).create(path) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                return Err(StateError::Io(error));
            }
            _ => {}
        }
        sync_parent(path).map_err(StateError::Io)?;
        Self::open(path)
    }

    pub fn holds(&self, directory: (u64, u64)) -> bool {
        self.identity == directory
    }

    pub(crate) fn writes(&self, file: (u64, u64)) -> Result<bool, StateError> {
        let names = [WATERMARK, crate::status::JSON, crate::status::SEALED];
        let staged = [crate::status::JSON, crate::status::SEALED].map(crate::status::staged);
        let staging = format!("{WATERMARK}.tmp");
        let displaced = format!("{WATERMARK}.displaced");
        let written = names
            .into_iter()
            .chain([staging.as_str(), displaced.as_str(), WITHDRAWN])
            .chain(staged.iter().map(String::as_str));
        for name in written {
            let (held, entry) = (&self.state.handle, OsStr::new(name));
            for looked in [held.link_metadata(entry), held.target_metadata(entry)] {
                match looked {
                    Ok(found) if (found.dev(), found.ino()) == file => return Ok(true),
                    Ok(_) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(StateError::Entry(name.to_owned(), error)),
                }
            }
        }
        Ok(false)
    }

    pub fn swept(self) -> Result<State, StateError> {
        let path = self.state.path.clone();
        let mut removed = Vec::new();
        let swept = self.swept_into(&mut removed);
        for line in &removed {
            crate::cli::report(format_args!("{}", line.located(&path, "")));
        }
        swept
    }

    /// `swept_into` appends a `KeptStaging` record to `removed` for each entry the watermark's staging sweep
    /// removes. `init` prints the records after the returned `State` drops and releases the directory's lock.
    pub fn swept_into(
        self,
        removed: &mut Vec<kestrike::bind::KeptStaging>,
    ) -> Result<State, StateError> {
        let State { path, handle } = &self.state;
        let log = FileLog::in_dir(handle.as_fd(), WATERMARK).map_err(StateError::Io)?;
        let (gone, kept) = log.swept(handle.as_fd());
        removed.extend(gone);
        if !kept.is_empty() {
            return Err(StateError::Staging(path.clone(), kept, log.load().err()));
        }
        Ok(self.state)
    }
}

impl State {
    pub fn open(path: &Path) -> Result<Self, StateError> {
        LockedState::open(path)?.swept()
    }

    pub fn create(path: &Path) -> Result<Self, StateError> {
        LockedState::create(path)?.swept()
    }

    /// The configured path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The returned descriptor shares the locked directory's open file description, so the lock lasts while either
    /// descriptor is open.
    pub(crate) fn directory(&self) -> Result<HeldDirectory, StateError> {
        self.handle.try_clone().map_err(StateError::Io)
    }

    fn watermark(&self) -> Result<bool, StateError> {
        match self.handle.link_metadata(OsStr::new(WATERMARK)) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(StateError::Io(error)),
        }
    }

    fn used(&self) -> Result<bool, StateError> {
        let mut first = true;
        let listed = self.handle.names_where(|_| std::mem::take(&mut first));
        listed
            .map(|names| !names.is_empty())
            .map_err(StateError::Io)
    }

    /// Records the empty watermark, the one record a host makes before its store client first opens.
    ///
    /// # Errors
    ///
    /// [`StateError::Initialized`] when the directory holds a watermark entry of any kind. [`StateError::Used`] when
    /// `watermark` is missing and the directory is nonempty. [`StateError::Io`] when
    /// listing the directory or recording the empty watermark fails.
    pub fn init(&self) -> Result<(), StateError> {
        if self.watermark()? {
            return Err(StateError::Initialized);
        }
        if self.used()? {
            return Err(StateError::Used);
        }
        let mut log = self.file_log()?;
        log.seed().map_err(StateError::Io)
    }

    /// The log of the recorded watermark, for `storage::store::Client::open`, which reloads and checks it. The
    /// returned [`Watermarks`] own this `State`, so the directory stays locked while the log is in use.
    ///
    /// # Errors
    ///
    /// `log` returns [`StateError::Uninitialized`] when the directory is empty, [`StateError::Used`] when the
    /// directory contains an entry and no watermark entry, or a metadata or listing read's [`StateError::Io`].
    pub fn log(self) -> Result<Watermarks, StateError> {
        if !self.watermark()? {
            return Err(match self.used()? {
                true => StateError::Used,
                false => StateError::Uninitialized,
            });
        }
        let log = self.file_log()?;
        Ok(Watermarks { log, _state: self })
    }

    fn file_log(&self) -> Result<FileLog, StateError> {
        FileLog::in_dir(self.handle.as_fd(), WATERMARK).map_err(StateError::Io)
    }
}

/// `withdrawn` makes the entry [`WITHDRAWN`] with `alarm` as its one line. An entry that stands counts as made. The
/// directory's sync goes ahead of a failed write's error, so an entry that a full disk leaves empty stands as well.
/// The entry outlasts a power loss only behind that sync, which no case of this crate shows.
pub(crate) fn withdrawn(directory: &HeldDirectory, alarm: &str) -> io::Result<()> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
    let written = match directory.entry(OsStr::new(WITHDRAWN), flags, 0o600) {
        Ok(mut file) => writeln!(file, "{alarm}").and_then(|()| file.sync_all()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => return Err(error),
    };
    directory.sync()?;
    written
}

/// The watermark log of a locked state directory: a `FileLog` that names the watermark through the directory's
/// descriptor, beside the [`State`] that holds that descriptor and its lock.
pub struct Watermarks {
    log: FileLog,
    _state: State,
}

impl Watermarks {
    pub fn looked(&self) -> Result<Watermark, StateError> {
        let looked = self.log.looked().map_err(named);
        let (mark, links) = looked.map_err(StateError::log)?;
        linked(links).map(|()| mark)
    }
}

fn linked(links: u64) -> Result<(), StateError> {
    match links {
        0 => Err(StateError::Io(io::Error::other(
            "the watermark file lost its last name while the start read it",
        ))),
        1 => Ok(()),
        _ => Err(StateError::Linked),
    }
}

/// `named` identifies `watermark` within the state directory when reporting raw OS errors.
fn named(error: io::Error) -> io::Error {
    match error.raw_os_error() {
        Some(_) => io::Error::new(error.kind(), format!("the file `{WATERMARK}`: {error}")),
        None => error,
    }
}

impl WatermarkLog for Watermarks {
    fn load(&self) -> io::Result<Watermark> {
        self.log.load().map_err(named)
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        self.log.record(mark).inspect_err(unrecorded)
    }

    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        self.log.raise(mark, keys).inspect_err(unrecorded)
    }

    fn reload(&mut self) -> io::Result<Watermark> {
        self.log.reload().map_err(named)
    }
}

fn unrecorded(error: &io::Error) {
    crate::cli::report(format_args!("the watermark did not record: {error}"));
}

#[cfg(test)]
#[path = "state_tests.rs"]
pub(crate) mod tests;
