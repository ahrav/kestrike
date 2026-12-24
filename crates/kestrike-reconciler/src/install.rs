use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::{fmt, fs};

use crate::check::{self, Checked, Held, Refused, Words};
use crate::directory::LIMIT;
use crate::file::{self, Access};
use crate::{cli, config};

pub struct Order<'a> {
    pub config: &'a Path,
    pub candidate: &'a Path,
    pub sha256: &'a str,
    pub lock: &'a Path,
    pub words: &'a Words,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Kept,
    Candidate,
    Entries,
    Renamed,
}

pub trait Disk {
    fn sync(&mut self, file: &File, _step: Step) -> io::Result<()> {
        file.sync_all()
    }

    fn rename(&mut self, from: &Path, to: &Path, replace: bool) -> io::Result<()> {
        rename(from, to, replace)
    }
}

pub struct Real;

impl Disk for Real {}

fn rename(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    if replace {
        return fs::rename(from, to);
    }
    let [from, to] = [from, to].map(|path| CString::new(path.as_os_str().as_bytes()));
    let (from, to) = (from?, to?);
    let (at, flags) = (libc::AT_FDCWD, libc::RENAME_NOREPLACE);
    // SAFETY: both strings are NUL-terminated and outlive the call.
    match unsafe { libc::renameat2(at, from.as_ptr(), at, to.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Installed {
    pub checked: Checked,
    pub configured: PathBuf,
    pub kept: Option<PathBuf>,
}

impl fmt::Display for Installed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (configured, digest) = (self.configured.display(), &self.checked.digest);
        write!(
            f,
            "installed as directory file {configured}, SHA-256 of its bytes {digest}; "
        )?;
        match &self.kept {
            Some(kept) => write!(f, "the former file stands as {}", kept.display()),
            None => f.write_str("no file stood there before"),
        }
    }
}

#[derive(Debug)]
pub enum Stopped {
    Refused(Option<PathBuf>, Refused),
    LockFile(PathBuf, io::Error),
    Locked(PathBuf, PathBuf),
    Digest {
        configured: PathBuf,
        read: String,
        asked: String,
    },
    Device(PathBuf),
    Unplaced {
        configured: PathBuf,
        step: &'static str,
        error: String,
    },
    Unsynced {
        configured: PathBuf,
        error: io::Error,
        kept: Option<PathBuf>,
    },
}

impl Stopped {
    pub fn code(&self) -> u8 {
        match self {
            Self::Refused(..) | Self::LockFile(..) => cli::EXIT_CONFIG,
            Self::Locked(..) => cli::EXIT_LOCKED,
            Self::Digest { .. } => cli::EXIT_DIGEST,
            Self::Device(_) => cli::EXIT_DEVICE,
            Self::Unplaced { .. } => cli::EXIT_UNPLACED,
            Self::Unsynced { .. } => cli::EXIT_UNSYNCED,
        }
    }
}

fn stood(configured: &Path) -> String {
    format!(
        "nothing was renamed, so {} holds what it held",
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
            Self::LockFile(lock, error) => write!(
                f,
                "the lock file {}: {error}; nothing was renamed",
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
            Self::Device(configured) => write!(
                f,
                "it stands on another file system than the directory of {}, so no rename puts it there; {}",
                configured.display(),
                stood(configured)
            ),
            Self::Unplaced {
                configured,
                step,
                error,
            } => write!(f, "{step} failed: {error}; {}", stood(configured)),
            Self::Unsynced {
                configured,
                error,
                kept,
            } => {
                write!(
                    f,
                    "the rename put it at {} and the sync of that directory failed: {error}; the new file stands \
                     there, and a crash can still leave the former one",
                    configured.display()
                )?;
                match kept {
                    Some(kept) => write!(f, ", which stands as {}", kept.display()),
                    None => Ok(()),
                }
            }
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

fn lock(lock: &Path, configured: &Path) -> Result<File, Stopped> {
    let refused = |error| Stopped::LockFile(lock.to_owned(), error);
    let opened = || {
        let flags = libc::O_NONBLOCK | libc::O_NOCTTY;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(lock)?;
        match file.metadata()?.is_file() {
            true => Ok(file),
            false => Err(io::Error::other("not a regular file")),
        }
    };
    let file = handed(lock).map_or_else(opened, Ok).map_err(refused)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => {
            Err(Stopped::Locked(lock.to_owned(), configured.to_owned()))
        }
        Err(fs::TryLockError::Error(error)) => Err(refused(error)),
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn keep(configured: &Path, former: &[u8], disk: &mut impl Disk) -> Result<PathBuf, String> {
    let text = |error: io::Error| error.to_string();
    let digest = file::sha256(former);
    let kept = suffixed(configured, &format!(".kept.{}", &digest[..8]));
    match file::read_held(&kept, LIMIT, Access::Private) {
        Ok((file, bytes)) if bytes == former => {
            disk.sync(&file, Step::Kept).map_err(text)?;
            return Ok(kept);
        }
        Ok(_) => return Err(format!("{} holds other bytes", kept.display())),
        Err(_) if kept.symlink_metadata().is_ok() => {
            return Err(format!("{} is no private regular file", kept.display()));
        }
        Err(_) => {}
    }
    let staged = suffixed(&kept, ".staged");
    match fs::remove_file(&staged) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(text(error)),
        _ => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .map_err(text)?;
    file.write_all(former).map_err(text)?;
    disk.sync(&file, Step::Kept).map_err(text)?;
    rename(&staged, &kept, false).map_err(text)?;
    Ok(kept)
}

pub fn install(order: &Order<'_>, disk: &mut impl Disk) -> Result<Installed, Stopped> {
    let (zone, configured) = config::target(order.config)
        .map_err(|error| Stopped::Refused(None, Refused::Config(error)))?;
    let _lock = lock(order.lock, &configured)?;
    let refused = |refused| Stopped::Refused(Some(configured.clone()), refused);
    let private = |path: &Path| file::read_held(path, LIMIT, Access::Private);
    let (candidate, bytes) = private(order.candidate)
        .map_err(|error| refused(Refused::Candidate(check::unread(error))))?;
    let read = file::sha256(&bytes);
    if read != order.sha256 {
        return Err(Stopped::Digest {
            configured,
            read,
            asked: order.sha256.to_owned(),
        });
    }
    let standing = private(&configured).map(|(_, bytes)| bytes);
    let standing = Held::of(&configured, true, standing);
    let (first, former, unread) = match &standing {
        Held::Absent => (true, None, None),
        Held::Bytes(bytes) => (false, Some(bytes.clone()), None),
        Held::Failed(error) => (false, None, Some(error.to_string())),
    };
    let (compared, held) = match &order.words.prior {
        Some(prior) => {
            let read = file::read(prior, LIMIT, Access::Private);
            (prior.clone(), Held::of(prior, false, read))
        }
        None => (configured.clone(), standing),
    };
    let checked = check::judge(zone, &bytes, compared, held, order.words).map_err(refused)?;
    let unplaced = |step, error: String| Stopped::Unplaced {
        configured: configured.clone(),
        step,
        error,
    };
    let text = |error: io::Error| error.to_string();
    if let Some(error) = unread {
        return Err(unplaced("the read of the former file for its copy", error));
    }
    let parent = configured.parent().unwrap_or(Path::new("/"));
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(parent)
        .map_err(|error| unplaced("the open of the directory", text(error)))?;
    let place = |file: &File| {
        let meta = file.metadata();
        let place = meta.map(|meta| (meta.dev(), meta.ino()));
        place.map_err(|error| unplaced("the read of the candidate's file system", text(error)))
    };
    let ((at, inode), (beside, _)) = (place(&candidate)?, place(&directory)?);
    if at != beside {
        return Err(Stopped::Device(configured));
    }
    let kept = match &former {
        Some(former) => {
            let kept = keep(&configured, former, disk);
            Some(kept.map_err(|error| unplaced("the copy of the former file", error))?)
        }
        None => None,
    };
    disk.sync(&candidate, Step::Candidate)
        .map_err(|error| unplaced("the sync of the candidate", text(error)))?;
    disk.sync(&directory, Step::Entries)
        .map_err(|error| unplaced("the sync of the directory ahead of the rename", text(error)))?;
    let named = order.candidate.symlink_metadata();
    if !named.is_ok_and(|named| (named.dev(), named.ino()) == (at, inode)) {
        let error = "its path names another file than the one read".to_owned();
        return Err(unplaced("the rename", error));
    }
    disk.rename(order.candidate, &configured, !first)
        .map_err(|error| unplaced("the rename", text(error)))?;
    if let Err(error) = disk.sync(&directory, Step::Renamed) {
        return Err(Stopped::Unsynced {
            configured,
            error,
            kept,
        });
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
