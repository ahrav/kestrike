use std::ffi::{CString, OsStr, OsString};
use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::{fmt, fs};

use kestrike_aws::sha256_hex;

use crate::check::{self, Checked, Held, Place, Refused, Words};
use crate::directory::LIMIT;
use crate::file::{self, Access, FileError};
use crate::{cli, config};

pub struct Order<'a> {
    pub config: &'a Path,
    pub candidate: &'a Path,
    pub sha256: &'a str,
    pub lock: &'a Path,
    pub directory: &'a Path,
    pub words: &'a Words,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Kept,
    New,
    Entries,
    Placed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Name {
    Kept,
    Stage,
    First,
}

pub trait Placing {
    fn sync(&mut self, file: &File, _step: Step) -> io::Result<()> {
        file.sync_all()
    }

    fn link(&mut self, file: &File, directory: &File, name: &OsStr, _as: Name) -> io::Result<()> {
        link(file, directory, name)
    }

    fn rename(&mut self, directory: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
        rename(directory, from, to)
    }
}

pub struct Real;

impl Placing for Real {}

fn link(file: &File, directory: &File, name: &OsStr) -> io::Result<()> {
    let from = CString::new(format!("/proc/thread-self/fd/{}", file.as_raw_fd()))?;
    let to = CString::new(name.as_bytes())?;
    let (at, follow) = (libc::AT_FDCWD, libc::AT_SYMLINK_FOLLOW);
    // SAFETY: both strings are NUL-terminated and outlive the call, and the borrows keep both descriptors open.
    match unsafe {
        libc::linkat(
            at,
            from.as_ptr(),
            directory.as_raw_fd(),
            to.as_ptr(),
            follow,
        )
    } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn rename(directory: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
    let [from, to] = [from, to].map(|name| CString::new(name.as_bytes()));
    let (from, to, at) = (from?, to?, directory.as_raw_fd());
    // SAFETY: both strings are NUL-terminated and outlive the call, and the borrow keeps the descriptor open.
    match unsafe { libc::renameat(at, from.as_ptr(), at, to.as_ptr()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn written(place: &Place, bytes: &[u8]) -> io::Result<File> {
    let mut file = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .mode(0o600)
        .open(place.at(OsStr::new(".")))?;
    file.set_permissions(Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    Ok(file)
}

fn identity(file: &File) -> io::Result<file::Place> {
    let meta = file.metadata()?;
    Ok((meta.dev(), meta.ino()))
}

fn names(place: &Place, file: &File, name: &OsStr) -> bool {
    let named = fs::symlink_metadata(place.at(name));
    let held = identity(file);
    matches!((named, held), (Ok(named), Ok(held)) if (named.dev(), named.ino()) == held)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub path: PathBuf,
    pub digest: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Installed {
    pub checked: Checked,
    pub configured: PathBuf,
    pub kept: Option<Kept>,
}

/// What an `installed` line and a line of exit 10 say of the file that stood at the name. `new` is the SHA-256 of
/// the bytes this run put in place: a copy with that digest holds what the run installed and no earlier content,
/// as the copy of a second run over one candidate does, and the line says so in the place of the copy's digest.
fn former(kept: Option<&Kept>, new: &str) -> String {
    match kept {
        Some(Kept { path, digest }) if digest == new => format!(
            "the former file held the same bytes, and a copy of it stands as {}",
            path.display()
        ),
        Some(Kept { path, digest }) => format!(
            "the former file stands as {}, SHA-256 of its bytes {digest}",
            path.display()
        ),
        None => "no file stood there before".to_owned(),
    }
}

impl fmt::Display for Installed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (configured, digest) = (self.configured.display(), &self.checked.digest);
        let former = former(self.kept.as_ref(), digest);
        write!(
            f,
            "installed as directory file {configured}, SHA-256 of its bytes {digest}; {former}"
        )
    }
}

#[derive(Debug)]
pub enum Stopped {
    Refused(Option<PathBuf>, Refused),
    Destination {
        configured: PathBuf,
        asked: PathBuf,
    },
    LockFile(PathBuf, io::Error),
    Locked(PathBuf, PathBuf),
    Digest {
        configured: PathBuf,
        read: String,
        asked: String,
    },
    Unplaced {
        configured: PathBuf,
        step: &'static str,
        error: String,
        kept: Option<Kept>,
    },
    Unconfirmed {
        configured: PathBuf,
        cause: String,
        /// The SHA-256 of the bytes the run put at the name.
        digest: String,
        kept: Option<Kept>,
    },
}

impl Stopped {
    pub fn code(&self) -> u8 {
        match self {
            Self::Refused(..) | Self::Destination { .. } | Self::LockFile(..) => cli::EXIT_CONFIG,
            Self::Locked(..) => cli::EXIT_LOCKED,
            Self::Digest { .. } => cli::EXIT_DIGEST,
            Self::Unplaced { .. } => cli::EXIT_UNPLACED,
            Self::Unconfirmed { .. } => cli::EXIT_UNCONFIRMED,
        }
    }
}

fn stood(configured: &Path) -> String {
    format!(
        "nothing was put in place, so {} holds what it held",
        configured.display()
    )
}

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(None, refused) => write!(f, "{refused}"),
            Self::Refused(Some(configured), refused) => {
                write!(f, "{refused}; {}", stood(configured))
            }
            Self::Destination { configured, asked } => write!(
                f,
                "the configuration names directory file {}, and `--directory` names {}; nothing was put in place",
                configured.display(),
                asked.display()
            ),
            Self::LockFile(lock, error) => write!(
                f,
                "the lock file {}: {error}; nothing was put in place",
                lock.display()
            ),
            Self::Locked(lock, configured) => write!(
                f,
                "another process holds the lock on {}; {}",
                lock.display(),
                stood(configured)
            ),
            Self::Digest {
                configured,
                read,
                asked,
            } => write!(
                f,
                "its bytes have SHA-256 {read}, and `--sha256` names {asked}; {}",
                stood(configured)
            ),
            Self::Unplaced {
                configured,
                step,
                error,
                kept,
            } => {
                write!(f, "{step} failed: {error}; {}", stood(configured))?;
                match kept {
                    Some(Kept { path, .. }) => {
                        write!(f, "; this run's copy of it stands as {}", path.display())
                    }
                    None => Ok(()),
                }
            }
            Self::Unconfirmed {
                configured,
                cause,
                digest,
                kept,
            } => write!(
                f,
                "a file of its bytes was put at {} and {cause}; {}",
                configured.display(),
                former(kept.as_ref(), digest)
            ),
        }
    }
}

fn handed(lock: &Path) -> Option<File> {
    let named = fs::metadata(lock).ok()?;
    let file = File::from(io::stdin().as_fd().try_clone_to_owned().ok()?);
    let meta = file.metadata().ok()?;
    let same = (meta.dev(), meta.ino()) == (named.dev(), named.ino());
    (meta.is_file() && same).then_some(file)
}

fn locked(lock: &Path, configured: &Path) -> Result<File, Stopped> {
    let refused = |error| Stopped::LockFile(lock.to_owned(), error);
    let file = match handed(lock) {
        Some(file) => file,
        None => file::regular(lock).map_err(refused)?,
    };
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => {
            Err(Stopped::Locked(lock.to_owned(), configured.to_owned()))
        }
        Err(fs::TryLockError::Error(error)) => Err(refused(error)),
    }
}

const NAMES: u32 = 64;

fn suffixed(name: &OsStr, suffix: &str, attempt: u32) -> OsString {
    let mut name = name.to_owned();
    name.push(suffix);
    if attempt > 0 {
        name.push(format!(".{attempt}"));
    }
    name
}

fn linked(
    place: &Place,
    file: &File,
    suffix: &str,
    kind: Name,
    placing: &mut impl Placing,
) -> Result<OsString, String> {
    for attempt in 0..NAMES {
        let name = suffixed(&place.name, suffix, attempt);
        match placing.link(file, &place.directory, &name, kind) {
            Ok(()) if names(place, file, &name) => return Ok(name),
            Ok(()) => {
                let shown = place.parent.join(&name);
                return Err(format!(
                    "{} names another file than the one written",
                    shown.display()
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    let shown = place.parent.join(suffixed(&place.name, suffix, 0));
    Err(format!(
        "{} and its {NAMES} numbered names are taken",
        shown.display()
    ))
}

fn keep(place: &Place, former: &[u8], placing: &mut impl Placing) -> Result<Kept, String> {
    let text = |error: io::Error| error.to_string();
    let digest = sha256_hex(former);
    let file = written(place, former).map_err(text)?;
    placing.sync(&file, Step::Kept).map_err(text)?;
    let suffix = format!(".kept.{}", &digest[..8]);
    let name = linked(place, &file, &suffix, Name::Kept, placing)?;
    let path = place.parent.join(name);
    Ok(Kept { path, digest })
}

fn put(place: &Place, new: &File, first: bool, placing: &mut impl Placing) -> Result<(), String> {
    if first {
        let linked = placing.link(new, &place.directory, &place.name, Name::First);
        return linked.map_err(|error| error.to_string());
    }
    let suffix = format!(".install.{}", std::process::id());
    let stage = linked(place, new, &suffix, Name::Stage, placing)?;
    let renamed = placing.rename(&place.directory, &stage, &place.name);
    if renamed.is_err() && names(place, new, &stage) {
        let _ = fs::remove_file(place.at(&stage));
    }
    renamed.map_err(|error| error.to_string())
}

pub fn install(order: &Order<'_>, placing: &mut impl Placing) -> Result<Installed, Stopped> {
    let target = config::target(order.config)
        .map_err(|error| Stopped::Refused(None, Refused::Config(error)))?;
    let configured = target.directory.clone();
    if configured != order.directory {
        return Err(Stopped::Destination {
            configured,
            asked: order.directory.to_owned(),
        });
    }
    let lock = locked(order.lock, &configured)?;
    let refused = |refused| Stopped::Refused(Some(configured.clone()), refused);
    let place = check::place(&target).map_err(refused)?;
    match place.directory.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => {
            return Err(Stopped::Locked(place.parent.clone(), configured.clone()));
        }
        Err(fs::TryLockError::Error(error)) => {
            return Err(Stopped::LockFile(place.parent.clone(), error));
        }
    }
    let read = file::read_held(order.candidate, LIMIT, Access::Private);
    let (candidate, bytes) =
        read.map_err(|error| refused(Refused::Candidate(check::unread(error))))?;
    let digest = sha256_hex(&bytes);
    if digest != order.sha256 {
        return Err(Stopped::Digest {
            configured: configured.clone(),
            read: digest,
            asked: order.sha256.to_owned(),
        });
    }
    let mine = identity(&lock).map_err(|error| Stopped::LockFile(order.lock.to_owned(), error))?;
    let stands = fs::metadata(place.at(&place.name)).map(|meta| (meta.dev(), meta.ino()));
    for (other, what) in [
        (identity(&candidate).ok(), "the candidate"),
        (stands.ok(), "the directory file"),
    ] {
        if other == Some(mine) {
            let cause = format!("it is {what}, which is no lock file of its own");
            return Err(Stopped::LockFile(
                order.lock.to_owned(),
                io::Error::other(cause),
            ));
        }
    }
    let standing = place.standing();
    let copied = match &standing {
        Held::Absent => Ok(None),
        Held::Bytes(bytes) => Ok(Some(bytes.clone())),
        Held::Failed(FileError::Shared) => {
            file::read(&place.at(&place.name), LIMIT, Access::Readable).map(Some)
        }
        Held::Failed(error) => Err(FileError::Io(io::Error::other(error.to_string()))),
    };
    let first = matches!(standing, Held::Absent);
    let prior = check::prior(order.words).map_err(refused)?;
    let checked = check::judge(&target, &bytes, standing, prior, order.words).map_err(refused)?;
    let unplaced = |step, error: String, kept: Option<&Kept>| Stopped::Unplaced {
        configured: configured.clone(),
        step,
        error,
        kept: kept.cloned(),
    };
    let text = |error: io::Error| error.to_string();
    let copied = copied.map_err(|error| {
        unplaced(
            "the read of the former file for its copy",
            error.to_string(),
            None,
        )
    })?;
    let kept = match &copied {
        Some(former) => {
            let kept = keep(&place, former, placing);
            Some(kept.map_err(|error| unplaced("the copy of the former file", error, None))?)
        }
        None => None,
    };
    let made = kept.as_ref();
    let new = written(&place, &bytes)
        .map_err(|error| unplaced("the write of the new file", text(error), made))?;
    placing
        .sync(&new, Step::New)
        .map_err(|error| unplaced("the sync of the new file", text(error), made))?;
    placing
        .sync(&place.directory, Step::Entries)
        .map_err(|error| {
            unplaced(
                "the sync of the directory ahead of the placing",
                text(error),
                made,
            )
        })?;
    put(&place, &new, first, placing)
        .map_err(|error| unplaced("the placing of the new file", error, made))?;
    let unconfirmed = |cause: String, kept| Stopped::Unconfirmed {
        configured: configured.clone(),
        cause,
        digest: digest.clone(),
        kept,
    };
    if !names(&place, &new, &place.name) {
        let cause = "another file than that one stands at the name now";
        return Err(unconfirmed(cause.to_owned(), kept));
    }
    if let Err(error) = placing.sync(&place.directory, Step::Placed) {
        let cause = format!(
            "the sync of its directory failed: {error}; a crash can still leave what stood there"
        );
        return Err(unconfirmed(cause, kept));
    }
    let parent = fs::metadata(&place.parent).map(|meta| (meta.dev(), meta.ino()));
    if !matches!((parent, place.identity()), (Ok(named), Ok(held)) if named == held) {
        let cause = format!(
            "{} names another directory than at the start, where the file stands",
            place.parent.display()
        );
        return Err(unconfirmed(cause, kept));
    }
    Ok(Installed {
        checked,
        configured,
        kept,
    })
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
