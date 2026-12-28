//! Named files in the owner's hugetlbfs directory retain pages the device can access.
//!
//! The kernel frees a hugetlbfs page when its file's last name, descriptor and mapping are gone, so a
//! named file's pages stay allocated after the mapping process ends.
//!
//! Invariants:
//!
//! - ONE-NAME: [`named`] alone names the directory, from the device and inode numbers of the owner's state
//!   directory.
//! - UNDER-THE-OWNER-LOCK: [`OwnerLock::held_memory`] and [`OwnerLock::standing_held_memory`] alone open
//!   the directory.
//! - OWN-DIRECTORY: Creation is exclusive and sets mode 0700. For an existing entry, the opener uses
//!   `O_NOFOLLOW` and requires a directory on the pool's file system owned by the calling thread's user,
//!   with mode bits within 0700.
//! - REMOVED-BEHIND-A-STOP: [`HeldMemory::clear_released`] alone unlinks entries in the held directory.

use std::ffi::{CString, OsStr, OsString};
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use super::held_directory::HeldDirectory;
use super::local_fs;
use super::lock::OwnerLock;

const PREFIX: &str = "kestrike-held-";

/// The native library's start unlinks each unlocked entry of its hugepage directory whose name contains
/// this text.
pub const SWEPT: &str = "map_";

fn named(state: &Metadata) -> String {
    format!("{PREFIX}{:x}-{:x}", state.dev(), state.ino())
}

/// The entry count of a directory and the sum of the entries' lengths in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Held {
    pub files: u64,
    pub bytes: u64,
}

impl Held {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.files == 0
    }

    fn with(self, bytes: u64) -> Self {
        Self {
            files: self.files.saturating_add(1),
            bytes: self.bytes.saturating_add(bytes),
        }
    }
}

impl fmt::Display for Held {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { files, bytes } = self;
        write!(f, "{files} files of {bytes} bytes")
    }
}

struct Directory {
    above: HeldDirectory,
    name: OsString,
    held: HeldDirectory,
    path: PathBuf,
    /// The page size on hugetlbfs, and `None` elsewhere.
    page: Option<u64>,
}

/// One owner's directory, held by a descriptor. A clone holds the same directory.
#[derive(Clone)]
pub struct HeldMemory(Arc<Directory>);

impl fmt::Debug for HeldMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldMemory")
            .field("path", &self.0.path)
            .field("page", &self.0.page)
            .finish()
    }
}

#[derive(Debug)]
pub struct Standing {
    pub path: PathBuf,
    pub held: Held,
}

impl fmt::Display for Standing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} stand in {}", self.held, self.path.display())
    }
}

fn refused(path: &Path, why: &str) -> io::Error {
    let line = format!("{}: {why}", path.display());
    io::Error::new(io::ErrorKind::PermissionDenied, line)
}

fn make(above: &HeldDirectory, name: &OsStr) -> io::Result<()> {
    let entry = CString::new(name.as_bytes())?;
    // SAFETY: `entry` is NUL-terminated and outlives the call, and `above` keeps its descriptor open.
    match unsafe { libc::mkdirat(above.as_fd().as_raw_fd(), entry.as_ptr(), 0o700) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn own(above: &HeldDirectory, at: &Path, name: &OsStr) -> io::Result<(HeldDirectory, PathBuf)> {
    let held = above.subdirectory(name)?;
    let path = at.join(name);
    let (found, over) = (held.metadata()?, above.metadata()?);
    if found.uid() != fs::metadata("/proc/thread-self")?.uid() {
        return Err(refused(&path, "the directory belongs to another user"));
    }
    if found.mode() & 0o7777 & !0o700 != 0 {
        return Err(refused(&path, "the directory's mode exceeds 0700"));
    }
    if found.dev() != over.dev() {
        return Err(refused(
            &path,
            "the directory stands on another file system",
        ));
    }
    Ok((held, path))
}

/// The first successful call to [`directory`](Self::directory) caches the start's directory.
#[derive(Debug)]
pub struct HeldStart {
    pool: PathBuf,
    owner: String,
    made: OnceLock<HeldMemory>,
    #[cfg(test)]
    page: Option<u64>,
}

impl HeldStart {
    pub fn directory(&self) -> io::Result<&HeldMemory> {
        if let Some(made) = self.made.get() {
            return Ok(made);
        }
        let made = started(&self.pool, &self.owner)?;
        #[cfg(test)]
        let made = match self.page {
            Some(page) => made.paged(page),
            None => made,
        };
        Ok(self.made.get_or_init(|| made))
    }

    #[must_use]
    pub fn made(&self) -> Option<&HeldMemory> {
        self.made.get()
    }

    #[cfg(test)]
    pub(crate) fn paged(mut self, page: u64) -> Self {
        self.page = Some(page);
        self
    }
}

fn started(pool: &Path, owner: &str) -> io::Result<HeldMemory> {
    let above = HeldDirectory::open(pool)?;
    match make(&above, OsStr::new(owner)) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let (owner, at) = own(&above, pool, OsStr::new(owner))?;
    super::owner_budgets::names_held(&at)?;
    let numbers = owner.names_where(|_| true)?;
    let highest = numbers
        .iter()
        .filter_map(|name| super::canonical_number::<u64>(name.as_bytes()))
        .max();
    let next = match highest {
        None => 0,
        Some(highest) => highest
            .checked_add(1)
            .ok_or_else(|| io::Error::other("every directory number is taken"))?,
    };
    let name = OsString::from(next.to_string());
    make(&owner, &name)?;
    HeldMemory::opened(owner, &at, name)
}

impl OwnerLock {
    pub fn held_memory(&self, pool: &Path) -> io::Result<HeldMemory> {
        started(pool, &named(&self.directory().metadata()?))
    }

    pub fn held_start(&self, pool: &Path) -> io::Result<HeldStart> {
        Ok(HeldStart {
            pool: pool.to_owned(),
            owner: named(&self.directory().metadata()?),
            made: OnceLock::new(),
            #[cfg(test)]
            page: None,
        })
    }

    pub fn standing_held_memory(&self, pool: &Path) -> io::Result<(PathBuf, Vec<HeldMemory>)> {
        let owner = named(&self.directory().metadata()?);
        let above = match HeldDirectory::open(pool) {
            Ok(above) => above,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok((pool.join(owner), Vec::new()));
            }
            Err(error) => return Err(error),
        };
        let (owner, at) = match own(&above, pool, OsStr::new(&owner)) {
            Ok(opened) => opened,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok((pool.join(owner), Vec::new()));
            }
            Err(error) => return Err(error),
        };
        let mut starts = Vec::new();
        for name in owner.names_where(|_| true)? {
            starts.push(HeldMemory::opened(owner.try_clone()?, &at, name)?);
        }
        Ok((at, starts))
    }

    pub fn held_standing(&self, pool: &Path) -> io::Result<Standing> {
        let (path, starts) = self.standing_held_memory(pool)?;
        let mut held = Held::default();
        for start in starts {
            let found = start.stands()?;
            held.files = held.files.saturating_add(found.files);
            held.bytes = held.bytes.saturating_add(found.bytes);
        }
        Ok(Standing { path, held })
    }
}

impl HeldMemory {
    fn opened(above: HeldDirectory, at: &Path, name: OsString) -> io::Result<Self> {
        let (held, path) = own(&above, at, &name)?;
        let (kind, block) = local_fs::kind_and_block(held.as_fd())?;
        let page = (kind == libc::HUGETLBFS_MAGIC).then_some(block);
        Ok(Self(Arc::new(Directory {
            above,
            name,
            held,
            path,
            page,
        })))
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0.path
    }

    #[must_use]
    pub fn page_bytes(&self) -> Option<u64> {
        self.0.page
    }

    pub fn stands(&self) -> io::Result<Held> {
        let entries = self.entries()?;
        Ok(entries
            .iter()
            .fold(Held::default(), |held, (_, bytes)| held.with(*bytes)))
    }

    pub(crate) fn mapped<T>(
        &self,
        name: &str,
        len: u64,
        map: impl FnOnce(BorrowedFd<'_>) -> Result<T, i32>,
    ) -> Result<T, i32> {
        let code = |error: io::Error| error.raw_os_error().unwrap_or(libc::EIO);
        let file = self.file(name, len).map_err(code)?;
        map(file.as_fd()).inspect_err(|_| {
            let _ = self.0.held.unlink(OsStr::new(name));
        })
    }

    fn file(&self, name: &str, len: u64) -> io::Result<File> {
        if name.contains(SWEPT) {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        let flags =
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let file = self.0.held.entry(OsStr::new(name), flags, 0o600)?;
        if let Err(error) = file.set_len(len) {
            let _ = self.0.held.unlink(OsStr::new(name));
            return Err(error);
        }
        Ok(file)
    }

    pub fn clear_released(&self) -> io::Result<Held> {
        let mut removed = Held::default();
        for (name, bytes) in self.entries()? {
            self.0.held.unlink(&name)?;
            removed = removed.with(bytes);
        }
        let entry = CString::new(self.0.name.as_bytes())?;
        let above = self.0.above.as_fd().as_raw_fd();
        // SAFETY: `entry` is NUL-terminated and outlives the call, and `self` keeps `above` open.
        match unsafe { libc::unlinkat(above, entry.as_ptr(), libc::AT_REMOVEDIR) } {
            0 => Ok(removed),
            _ => Err(io::Error::last_os_error()),
        }
    }

    fn entries(&self) -> io::Result<Vec<(OsString, u64)>> {
        let names = self.0.held.names_where(|_| true)?;
        let sized = |name: OsString| {
            let flags = libc::O_PATH | libc::O_NOFOLLOW;
            let bytes = self.0.held.entry(&name, flags, 0)?.metadata()?.len();
            Ok((name, bytes))
        };
        names.into_iter().map(sized).collect()
    }

    /// The returned handle uses the supplied hugetlbfs page size for the same ordinary directory.
    #[cfg(test)]
    pub(crate) fn paged(&self, page: u64) -> Self {
        Self(Arc::new(Directory {
            above: self.0.above.try_clone().unwrap(),
            name: self.0.name.clone(),
            held: self.0.held.try_clone().unwrap(),
            path: self.0.path.clone(),
            page: Some(page),
        }))
    }
}

#[cfg(test)]
pub(crate) struct ScratchStart {
    pub(crate) lock: OwnerLock,
    pub(crate) held: HeldMemory,
    made: [PathBuf; 2],
}

#[cfg(test)]
impl ScratchStart {
    pub(crate) fn new(tag: &str) -> Self {
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let base = super::authority_tests::states(owner);
        let made = [(); 2].map(|()| crate::scratch::own_dir(&base, tag, 0o700));
        let lock = OwnerLock::acquire(&made[0]).unwrap();
        let held = lock.held_memory(&made[1]).unwrap();
        Self { lock, held, made }
    }

    pub(crate) fn pool(&self) -> &Path {
        &self.made[1]
    }
}

#[cfg(test)]
impl Drop for ScratchStart {
    fn drop(&mut self) {
        for made in &self.made {
            let _ = fs::remove_dir_all(made);
        }
    }
}

#[cfg(test)]
#[path = "held_memory_tests.rs"]
mod tests;
