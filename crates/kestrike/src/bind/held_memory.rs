//! Named files in the owner's hugetlbfs directory retain pages the device can access.
//!
//! The kernel frees a hugetlbfs page when its file's last name, descriptor and mapping are gone, so a
//! named file retains its pages after the mapping process exits as long as the pool stays mounted and a
//! directory entry names the file.
//!
//! Invariants:
//!
//! - ONE-NAME: [`named`] alone names the directory, from the device and inode numbers of the owner's state
//!   directory.
//! - UNDER-THE-OWNER-LOCK: The opener holds the owner lock.
//! - POOL-KEPT: [`started`] takes a pool directory that root or the calling thread's user owns and whose sticky bit is set or whose write right is its
//!   owner's alone.
//! - OWN-DIRECTORY: Creation is exclusive and sets mode 0700. For an existing entry, the opener uses
//!   `O_NOFOLLOW` and requires a directory on the pool's file system owned by the calling thread's user,
//!   with mode bits for the group and other users clear.
//! - REMOVED-BEHIND-A-STOP: [`HeldMemory::clear_released`] unlinks entries in the held directory. Its caller
//!   shows each device stopped that could write them. For a process of several owners [`HeldMemory::proven`] states so
//!   on the start's directory ahead of the first removal, and [`OwnerLock::admit_over`] removes what such a removal
//!   left and nothing else: a mark of the boot that is absent shows no stop, since a person can remove it. The start of
//!   one owner notes nothing and tries nothing again: what its lift leaves stays until the host boots.

use std::ffi::{CString, OsStr, OsString};
use std::fmt;
use std::fs::{self, File, Metadata, Permissions};
use std::io;
use std::num::NonZeroU32;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::boot_mark::BootMarkRefusal;
use super::held_directory::HeldDirectory;
use super::local_fs;
use super::lock::{OwnerLock, alone_on};

const PREFIX: &str = "kestrike-held-";

/// The directory-length check reserves 34 bytes of the native library's 4,096-byte path budget.
pub(super) const LIBRARY_PATH: usize = 4096 - 34;

/// The native library's start unlinks each unlocked entry of its hugepage directory whose name contains
/// this text.
pub const SWEPT: &str = "map_";

fn named(state: &Metadata) -> String {
    format!("{PREFIX}{:x}-{:x}", state.dev(), state.ino())
}

const LOCKED: u32 = 0o1000;

/// The mode bit of a start's directory whose files no device writes any more. Linux gives it no meaning on a
/// directory.
const PROVEN: u32 = 0o4000;

const RANGE: &str = "owner.";

fn of_a_range(name: &[u8]) -> bool {
    name.starts_with(RANGE.as_bytes())
}

#[cfg(test)]
thread_local! {
    pub(crate) static KILLED_AT: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// A case refuses the record of a proof on every directory of the calling thread.
    pub(crate) static UNRECORDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A case sets the page size that the directories read which the calling thread opens in a pool of ordinary files.
    pub(crate) static PAGED_RANGES: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn step() {
    let left = KILLED_AT.get();
    KILLED_AT.set(left.and_then(|left| left.checked_sub(1)));
    assert_ne!(left, Some(0), "killed at this step of the removal");
}

pub(super) fn owner_named(part: &OsStr) -> bool {
    part.as_bytes().starts_with(PREFIX.as_bytes())
}

/// `apart` resolves the hugepage directory of a start that holds no memory there. It refuses a directory that
/// does not resolve and one whose resolved path has a component with the owner directories' prefix: the native
/// library's start unlinks each unlocked [`SWEPT`] entry of its directory, and a killed start's entries are
/// unlocked.
pub fn apart(directory: &Path) -> io::Result<PathBuf> {
    let why = match fs::canonicalize(directory) {
        Ok(resolved) if !resolved.iter().any(owner_named) => return Ok(resolved),
        Ok(resolved) => format!(
            "{} is or lies in a held start's directory, where the native library's start unlinks the files \
             a killed start left",
            resolved.display()
        ),
        Err(error) => format!("the directory does not resolve ({error})"),
    };
    let why = format!("{why}; name the mount of the hugepage pool");
    Err(refused(directory, &why))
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

    fn plus(self, other: Self) -> Self {
        Self {
            files: self.files.saturating_add(other.files),
            bytes: self.bytes.saturating_add(other.bytes),
        }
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
        let noun = if *files == 1 { "file" } else { "files" };
        write!(f, "{files} {noun} of {bytes} bytes in length")
    }
}

struct Directory {
    above: HeldDirectory,
    name: OsString,
    held: HeldDirectory,
    path: PathBuf,
    /// The page size on hugetlbfs, and `None` elsewhere.
    page: Option<u64>,
    living: Mutex<Option<File>>,
}

impl Directory {
    fn ended(&self) -> Option<File> {
        self.living.lock().ok()?.take()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        if let Some(living) = self.ended() {
            std::mem::forget(living);
        }
    }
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

impl Standing {
    fn none(path: PathBuf) -> Self {
        let held = Held::default();
        Self { path, held }
    }
}

/// `under` sums the files in the start directories of `owner`: those of the start whose directory is or holds `own`, and
/// those of every other start.
fn under(owner: &Path, own: Option<&Path>) -> io::Result<(Held, Held)> {
    let (mut mine, mut others) = (Held::default(), Held::default());
    for start in fs::read_dir(owner)? {
        let start = start?.path();
        let held = match own.is_some_and(|own| own.starts_with(&start)) {
            true => &mut mine,
            false => &mut others,
        };
        for entry in fs::read_dir(start)? {
            let entry = entry?;
            if !of_a_range(entry.file_name().as_bytes()) {
                *held = held.with(entry.metadata()?.len());
                continue;
            }
            for file in fs::read_dir(entry.path())? {
                *held = held.with(file?.metadata()?.len());
            }
        }
    }
    Ok((mine, others))
}

fn sized(dir: &HeldDirectory, name: &OsStr) -> io::Result<u64> {
    let flags = libc::O_PATH | libc::O_NOFOLLOW;
    Ok(dir.entry(name, flags, 0)?.metadata()?.len())
}

fn listed(dir: &HeldDirectory) -> io::Result<Vec<(OsString, u64)>> {
    let names = dir.names_where(|name| !of_a_range(name))?;
    let sized = |name: OsString| sized(dir, &name).map(|bytes| (name, bytes));
    names.into_iter().map(sized).collect()
}

impl fmt::Display for Standing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verb = if self.held.files == 1 {
            "stands"
        } else {
            "stand"
        };
        write!(f, "{} {verb} in {}", self.held, self.path.display())
    }
}

fn refused(path: &Path, why: &str) -> io::Error {
    let line = format!("{}: {why}", path.display());
    io::Error::new(io::ErrorKind::PermissionDenied, line)
}

/// The end `removed` of a removal under a proof, whose note for a later start ended `noted`. A note that failed is told
/// where something stays, since no later start tries that again.
fn told<T>(noted: io::Result<()>, removed: io::Result<T>) -> io::Result<T> {
    removed.map_err(|stays| match noted {
        Ok(()) => stays,
        Err(unset) => {
            let both = format!(
                "{stays}; no later start tries what stays again: its directory took no record of the proof ({unset})"
            );
            io::Error::new(stays.kind(), both)
        }
    })
}

/// The refusal `refused` of a step behind the creation of the directory `at`, with the error of its removal beside it.
fn undone(refused: io::Error, at: &Path, removed: io::Result<()>) -> io::Error {
    let Err(stays) = removed else {
        return refused;
    };
    let both = format!(
        "{refused}; the new directory {} stays: {stays}",
        at.display()
    );
    io::Error::new(refused.kind(), both)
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
    if found.mode() & 0o077 != 0 {
        return Err(refused(
            &path,
            "the directory grants its group or other users a right",
        ));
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
    shared: bool,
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

    /// Writes the made directory's name beside the entry that the calling thread holds in the host's table of
    /// budgets, so the entry counts while a file stands in the directory. A thread that holds no entry writes nothing.
    ///
    /// # Errors
    ///
    /// `beside_entry` returns the table's error and `InvalidInput` for an entry that names a directory already.
    pub fn beside_entry(&self) -> io::Result<()> {
        let made = self.made();
        made.map_or(Ok(()), |made| super::owner_budgets::names_held(made.path()))
    }

    /// `free` gives the reported pool total in pages; each `nodes` entry pairs a memory node ID with its free
    /// page count. The words ask for a reboot only where the pages of this owner's earlier starts would make up what is
    /// missing.
    pub fn short_pool(
        &self,
        wanted: u64,
        page: u64,
        free: Option<u64>,
        nodes: &[(u32, u64)],
    ) -> String {
        let pool = self.pool.display();
        let count = free.map_or("an unread count of".to_owned(), |free| free.to_string());
        let mut stood = Vec::new();
        let listed = fs::read_dir(&self.pool).map(|entries| {
            let named = |entry: io::Result<fs::DirEntry>| entry.ok().map(|entry| entry.path());
            let held = |path: &PathBuf| {
                let name = path.file_name().and_then(OsStr::to_str);
                name.is_some_and(|name| name.starts_with(PREFIX))
            };
            let mut owners: Vec<PathBuf> = entries.filter_map(named).filter(held).collect();
            owners.sort();
            owners
        });
        let (own, made) = (self.pool.join(&self.owner), self.made.get());
        let mut earlier = Held::default();
        for owner in listed.unwrap_or_default() {
            let ours = owner == own;
            let at = owner.display();
            match under(&owner, made.map(HeldMemory::path).filter(|_| ours)) {
                Ok((mine, others)) => {
                    if !mine.is_empty() {
                        stood.push(format!("this start itself holds {mine} under {at}"));
                    }
                    if !others.is_empty() && ours {
                        earlier = others;
                        stood.push(format!(
                            "earlier starts of this owner left {others} under {at}"
                        ));
                    } else if !others.is_empty() {
                        stood.push(format!(
                            "{others} of another owner of this host, running or ended, under {at}"
                        ));
                    }
                }
                Err(error) => stood.push(format!("{at} did not read ({error})")),
            }
        }
        let back = earlier.bytes / page.max(1);
        // Whether `free` pages and those of the earlier starts hold the arena.
        let enough = |free: u64| back > 0 && free.saturating_add(back) >= wanted;
        let stood: String = stood.iter().map(|part| format!("; {part}")).collect();
        let asked = format!("the arena takes {wanted} pages of {page} bytes and {count} are free");
        let by_node: Vec<String> = nodes
            .iter()
            .map(|(node, count)| format!("{count} on node {node}"))
            .collect();
        let under = nodes.len() > 1 && nodes.iter().any(|(_, count)| *count < wanted);
        match free {
            Some(free) if free >= wanted && under => {
                let least = nodes.iter().map(|(_, count)| *count).min();
                let reboot = match least.is_some_and(enough) {
                    true => {
                        "; this owner's earlier files keep their pages until the instance reboots by a \
                         platform reset, the reboot that step M1 of RB-hold-device asks for, and a stop and \
                         start of the instance loses a local disk"
                    }
                    false => "",
                };
                format!(
                    "the hugepage pool {pool} holds the pages and the mapping still ended for want of \
                     memory: {asked}, {}{stood}; the mapping met a shortage on the memory nodes this start \
                     takes pages from, or a limit on this start, as the hugetlb limit of its control group, \
                     and a reboot of the host lifts a shortage that files keep and no limit of a control \
                     group{reboot}",
                    by_node.join(" and ")
                )
            }
            Some(free) if free >= wanted => format!(
                "the hugepage pool {pool} holds the pages and the mapping still ended for want of memory: \
                 {asked}{stood}; the mapping met a limit on this start, as the hugetlb limit of its control \
                 group, and a reboot of the host lifts no such limit"
            ),
            Some(free) if enough(free) => format!(
                "the hugepage pool {pool} is short: {asked}{stood}; this owner's earlier files keep their \
                 pages until the instance reboots by a platform reset, the reboot that step M1 of \
                 RB-hold-device asks for, and a stop and start of the instance loses a local disk"
            ),
            Some(free) if !earlier.is_empty() => format!(
                "the hugepage pool {pool} is short: {asked}{stood}; the earlier files hold {back} of its \
                 pages, so a reboot alone leaves it short by {}: give the pool more pages",
                wanted - free - back
            ),
            _ => format!("the hugepage pool {pool} is short: {asked}{stood}"),
        }
    }

    /// `directory_of` returns the start's directory when it resides on a hugetlbfs mount with `page`-byte pages.
    pub fn directory_of(&self, page: u64) -> Result<&HeldMemory, String> {
        let pool = self.pool.display();
        let made = self.directory().map_err(|error| {
            format!("the start's directory under the hugepage pool {pool}: {error}")
        })?;
        match made.page_bytes() {
            Some(found) if found == page => Ok(made),
            Some(found) => Err(format!(
                "the hugepage pool {pool} is a mount of {found}-byte pages, and the arena takes \
                 {page}-byte pages"
            )),
            None => Err(format!(
                "the hugepage pool {pool} stands on a file system other than hugetlbfs, and the arena \
                 takes {page}-byte hugepages"
            )),
        }
    }

    pub fn clear_behind(&self, released: bool) -> io::Result<Option<Held>> {
        match (released, self.made.get()) {
            (true, Some(made)) if !self.shared => made.clear_released().map(Some),
            _ => Ok(None),
        }
    }

    pub(crate) fn retire(&self, name: &str) -> io::Result<()> {
        let Some(made) = self.made.get() else {
            return Ok(());
        };
        match made.0.held.unlink(OsStr::new(name)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            ended => ended,
        }
    }

    #[cfg(test)]
    pub(crate) fn paged(mut self, page: u64) -> Self {
        self.page = Some(page);
        self
    }
}

/// `kept` refuses a pool directory of mode `mode` that `owner` owns for a start of the user `own`. The sticky
/// bit leaves a directory's owner the right to rename each entry, so the owner is root or `own`.
fn kept(mode: u32, owner: u32, own: u32) -> Result<(), &'static str> {
    if owner != 0 && owner != own {
        return Err(
            "a user other than root and this owner's owns the pool and can rename this owner's directory",
        );
    }
    if mode & 0o022 != 0 && mode & 0o1000 == 0 {
        return Err(
            "the pool's group or other users can write it and its sticky bit is clear, so another user can \
                    rename this owner's directory",
        );
    }
    Ok(())
}

/// `kept_pool` returns `PermissionDenied` with the refusal of [`kept`].
fn kept_pool(above: &HeldDirectory, pool: &Path) -> io::Result<()> {
    let found = above.metadata()?;
    let own = fs::metadata("/proc/thread-self")?.uid();
    kept(found.mode(), found.uid(), own).map_err(|why| refused(pool, why))
}

fn started(pool: &Path, owner: &str) -> io::Result<HeldMemory> {
    let above = HeldDirectory::open(pool)?;
    kept_pool(&above, pool)?;
    match make(&above, OsStr::new(owner)) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let (owner, at) = own(&above, pool, OsStr::new(owner))?;
    let numbers = owner.names_where(|_| true)?;
    let highest = numbers
        .iter()
        .filter_map(|name| super::canonical_number::<u64>(name.as_bytes()))
        .max()
        .max(super::owner_budgets::named_under(&at)?);
    let next = match highest {
        None => 0,
        Some(highest) => highest
            .checked_add(1)
            .ok_or_else(|| io::Error::other("every directory number is taken"))?,
    };
    let name = OsString::from(next.to_string());
    fits(&at, &name)?;
    make(&owner, &name)?;
    if let Err(refused) = super::owner_budgets::names_held(&at.join(&name)) {
        let _ = owner.remove_directory(&name);
        return Err(refused);
    }
    locked(HeldMemory::opened(owner, &at, name)?)
}

fn locked(start: HeldMemory) -> io::Result<HeldMemory> {
    let living = start.0.held.readable()?;
    if !alone_on(&living, 0)? {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    living.set_permissions(Permissions::from_mode(0o700 | LOCKED))?;
    *start
        .0
        .living
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(living);
    Ok(start)
}

fn fits(at: &Path, name: &OsStr) -> io::Result<()> {
    let long = at.as_os_str().len().saturating_add(name.len() + 1);
    if long > LIBRARY_PATH {
        let refused = format!(
            "the start's directory {}/{} is {long} bytes long, and the native library takes {LIBRARY_PATH}",
            at.display(),
            name.display()
        );
        return Err(io::Error::new(io::ErrorKind::InvalidInput, refused));
    }
    Ok(())
}

fn cleared<'a>(
    directories: impl IntoIterator<Item = &'a HeldMemory>,
    removed: &mut Held,
) -> io::Result<()> {
    let mut first = Ok(());
    for directory in directories {
        let held = directory.clear_released();
        first = first.and(held.map(|held| *removed = removed.plus(held)));
    }
    first
}

#[derive(Debug)]
pub struct HeldRanges {
    start: Arc<HeldStart>,
    ranges: Vec<Arc<HeldStart>>,
}

impl HeldRanges {
    #[must_use]
    pub fn start(&self) -> &Arc<HeldStart> {
        &self.start
    }

    #[must_use]
    pub fn range(&self, k: u32) -> Option<&Arc<HeldStart>> {
        self.ranges.get(usize::try_from(k).ok()?)
    }

    pub fn clear_behind(&self, closed: bool) -> io::Result<Option<Held>> {
        closed.then(|| self.clear()).transpose()
    }

    fn clear(&self) -> io::Result<Held> {
        let mut removed = Held::default();
        let noted = self.start.made().map_or(Ok(()), HeldMemory::proven);
        let all = self.ranges.iter().chain([&self.start]);
        told(
            noted,
            cleared(all.filter_map(|held| held.made()), &mut removed),
        )?;
        Ok(removed)
    }

    #[cfg(test)]
    pub(crate) fn killed(self) -> PathBuf {
        self.killed_but(u32::MAX);
        self.start.made().unwrap().path().to_owned()
    }

    #[cfg(test)]
    pub(crate) fn killed_but(&self, living: u32) {
        drop(self.start.made().unwrap().0.ended());
        for (k, range) in (0..).zip(&self.ranges) {
            if k != living {
                drop(range.made().unwrap().0.ended());
            }
        }
    }
}

impl OwnerLock {
    pub fn held_memory(&self, pool: &Path) -> io::Result<HeldMemory> {
        started(pool, &named(&self.directory().metadata()?))
    }

    pub fn held_ranges(&self, pool: &Path, ranges: NonZeroU32) -> io::Result<HeldRanges> {
        let owner = named(&self.directory().metadata()?);
        let start = started(pool, &owner)?;
        let shared = |made| {
            Arc::new(HeldStart {
                pool: pool.to_owned(),
                owner: owner.clone(),
                made: OnceLock::from(made),
                shared: true,
                #[cfg(test)]
                page: None,
            })
        };
        let mut held = HeldRanges {
            start: shared(start.clone()),
            ranges: Vec::new(),
        };
        for k in 0..ranges.get() {
            let made = start.lay_range(k);
            let made =
                made.map_err(|refused| undone(refused, start.path(), held.clear().map(drop)))?;
            held.ranges.push(shared(made));
        }
        Ok(held)
    }

    pub fn held_start(&self, pool: &Path) -> io::Result<HeldStart> {
        Ok(HeldStart {
            pool: pool.to_owned(),
            owner: named(&self.directory().metadata()?),
            made: OnceLock::new(),
            shared: false,
            #[cfg(test)]
            page: None,
        })
    }

    /// Gives back the files of this directory's earlier starts under the proofs of a lift. Where `again` holds, each
    /// start's directory takes the note by which [`OwnerLock::admit_over`] tries again what stays.
    #[cfg(any(test, kestrike_lab))]
    pub(crate) fn clear_earlier(
        &self,
        pool: &Path,
        _proven: &crate::storage::device::QuietProven,
        again: bool,
    ) -> (Held, io::Result<()>) {
        self.clear_ended(pool, |start| match again {
            true => Ok(start.proven()),
            false => Ok(Ok(())),
        })
    }

    /// Admits the boot as [`OwnerLock::admit_boot`] does and then gives back the files that a lift, or an end with
    /// each stop proven, left of this directory's earlier starts. It answers with the line of what went back and what
    /// stays, or `None` where nothing stood. What stays keeps no start from going on: the next one tries it again.
    ///
    /// # Errors
    ///
    /// The refusal of the admission, with each file left.
    pub fn admit_over(
        &self,
        boot: Option<&str>,
        pool: &Path,
    ) -> Result<Option<String>, BootMarkRefusal> {
        self.admit_boot(boot)?;
        let (gone, cleared) = self.clear_ended(pool, |start| start.shown_proven().map(Ok));
        let said: Vec<String> = self.given_back(pool, gone, &cleared, true).collect();
        Ok((!said.is_empty()).then(|| said.join("; ")))
    }

    /// The words on `gone`, which went back to the pool, and on what `cleared` left there. `again` says that later
    /// starts try that again.
    pub(crate) fn given_back(
        &self,
        pool: &Path,
        gone: Held,
        cleared: &io::Result<()>,
        again: bool,
    ) -> impl Iterator<Item = String> {
        let went = (!gone.is_empty())
            .then(|| format!("{gone} of this owner's earlier starts went back to the pool"));
        let stayed = cleared.as_ref().err().map(|error| {
            if !again {
                let pool = pool.display();
                return format!("files of this owner's earlier starts under {pool} stay: {error}");
            }
            let own = self.directory().metadata().map(|state| named(&state));
            let at = own.map_or(pool.to_owned(), |own| pool.join(own));
            format!(
                "files of this owner's earlier starts under {} stay: {error}; each later start tries again \
                 what holds the record of a proof, and a reboot of the host gives every page back",
                at.display()
            )
        });
        went.into_iter().chain(stayed)
    }

    /// `proof` refuses a start whose devices are not shown stopped, and answers with the end of the note that a later
    /// start goes by.
    fn clear_ended(
        &self,
        pool: &Path,
        proof: impl Fn(&HeldMemory) -> io::Result<io::Result<()>>,
    ) -> (Held, io::Result<()>) {
        let mut removed = Held::default();
        let cleared = self.each_earlier(pool, |start| {
            let noted = proof(&start)?;
            let mut clear = || {
                let ranges = start.ranges()?;
                let all = || ranges.iter().chain([&start]);
                let _ended =
                    (all().map(HeldMemory::shown_ended)).collect::<io::Result<Vec<_>>>()?;
                cleared(all(), &mut removed)
            };
            told(noted, clear())
        });
        (removed, cleared)
    }

    #[cfg(any(test, kestrike_lab))]
    pub(crate) fn earlier_ranges(&self, pool: &Path) -> io::Result<Vec<u32>> {
        let mut found = std::collections::BTreeSet::new();
        self.each_earlier(pool, |start| {
            for name in start.0.held.names_where(of_a_range)? {
                let number = name.to_str().and_then(|name| name.strip_prefix(RANGE));
                let number = number.and_then(|number| number.parse::<u32>().ok());
                let unnumbered = || refused(start.path(), "a range's directory names no owner");
                found.insert(number.ok_or_else(unnumbered)?);
            }
            Ok(())
        })?;
        Ok(found.into_iter().collect())
    }

    fn each_earlier(
        &self,
        pool: &Path,
        mut each: impl FnMut(HeldMemory) -> io::Result<()>,
    ) -> io::Result<()> {
        let name = named(&self.directory().metadata()?);
        let opened =
            HeldDirectory::open(pool).and_then(|above| own(&above, pool, OsStr::new(&name)));
        let (owner, at) = match opened {
            Ok(opened) => opened,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let mut first = Ok(());
        for start in owner.names_where(|_| true)? {
            let opened = HeldMemory::opened(owner.try_clone()?, &at, start);
            first = first.and(opened.and_then(&mut each));
        }
        first
    }

    pub fn held_note(&self, pool: &Path) -> Option<String> {
        match self.held_standing(pool) {
            Ok(standing) if standing.held.is_empty() => None,
            Ok(standing) => Some(format!(
                "{standing} from an earlier start, and stay while the pool stays mounted and the files are \
                 left"
            )),
            Err(error) => Some(format!(
                "what stands of this owner's memory under {} did not read: {error}",
                pool.display()
            )),
        }
    }

    pub fn held_standing(&self, pool: &Path) -> io::Result<Standing> {
        let owner = named(&self.directory().metadata()?);
        let path = pool.join(&owner);
        let absent = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
        let above = match HeldDirectory::open(pool) {
            Ok(above) => above,
            Err(error) if absent(&error) => return Ok(Standing::none(path)),
            Err(error) => return Err(error),
        };
        let (owner, at) = match own(&above, pool, OsStr::new(&owner)) {
            Ok(opened) => opened,
            Err(error) if absent(&error) => return Ok(Standing::none(path)),
            Err(error) => return Err(error),
        };
        let mut held = Held::default();
        for name in owner.names_where(|_| true)? {
            let start = HeldMemory::opened(owner.try_clone()?, &at, name)?;
            for directory in start.ranges()?.iter().chain([&start]) {
                held = held.plus(directory.stands()?);
            }
        }
        Ok(Standing { path, held })
    }
}

impl HeldMemory {
    fn opened(above: HeldDirectory, at: &Path, name: OsString) -> io::Result<Self> {
        let (held, path) = own(&above, at, &name)?;
        let (kind, block) = local_fs::kind_and_block(held.as_fd())?;
        let page = (kind == libc::HUGETLBFS_MAGIC).then_some(block);
        #[cfg(test)]
        let page = PAGED_RANGES.get().or(page);
        Ok(Self(Arc::new(Directory {
            above,
            name,
            held,
            path,
            page,
            living: Mutex::default(),
        })))
    }

    fn lay_range(&self, k: u32) -> io::Result<Self> {
        let name = OsString::from(format!("{RANGE}{k}"));
        fits(self.path(), &name)?;
        make(&self.0.held, &name)?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("rangeOpen");
        let above = self.0.held.try_clone();
        let opened = above.and_then(|above| Self::opened(above, self.path(), name.clone()));
        opened.and_then(locked).map_err(|refused| {
            let removed = self.0.held.remove_directory(&name);
            undone(refused, &self.path().join(&name), removed)
        })
    }

    fn ranges(&self) -> io::Result<Vec<Self>> {
        let names = self.0.held.names_where(of_a_range)?.into_iter();
        let opened = |name| Self::opened(self.0.held.try_clone()?, self.path(), name);
        names.map(opened).collect()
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
        let entries = listed(&self.0.held)?;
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

    /// After an unlink fails, `clear_released` leaves the failed entry and directory in place and attempts
    /// to unlink each remaining entry.
    pub fn clear_released(&self) -> io::Result<Held> {
        let mut removed = Held::default();
        let mut first = None;
        for name in self.0.held.names_where(|_| true)? {
            #[cfg(test)]
            step();
            let bytes = sized(&self.0.held, &name).unwrap_or(0);
            match self.0.held.unlink(&name) {
                Ok(()) => removed = removed.with(bytes),
                Err(error) => first = first.or(Some(error)),
            }
        }
        if let Some(error) = first {
            return Err(error);
        }
        #[cfg(test)]
        step();
        let entry = CString::new(self.0.name.as_bytes())?;
        let above = self.0.above.as_fd().as_raw_fd();
        // SAFETY: `entry` is NUL-terminated and outlives the call, and `self` keeps `above` open.
        match unsafe { libc::unlinkat(above, entry.as_ptr(), libc::AT_REMOVEDIR) } {
            0 => {
                drop(self.0.ended());
                Ok(removed)
            }
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// States on the start's directory that no device writes its files any more.
    pub(crate) fn proven(&self) -> io::Result<()> {
        #[cfg(test)]
        if UNRECORDED.get() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let held = self.0.held.readable()?;
        let mode = held.metadata()?.mode() & 0o7777;
        held.set_permissions(Permissions::from_mode(mode | PROVEN))
    }

    fn shown_proven(&self) -> io::Result<()> {
        match self.0.held.metadata()?.mode() & PROVEN {
            0 => Err(refused(
                &self.0.path,
                "no lift and no clean end proved its devices stopped",
            )),
            _ => Ok(()),
        }
    }

    fn shown_ended(&self) -> io::Result<File> {
        let living = self.0.held.readable()?;
        let locks = living.metadata()?.mode() & LOCKED != 0;
        let free = matches!(alone_on(&living, 0), Ok(true));
        if free && (locks || self.0.held.names_where(|_| true)?.is_empty()) {
            return Ok(living);
        }
        Err(refused(&self.0.path, "no lock shows that its start ended"))
    }

    #[cfg(test)]
    pub(crate) fn killed(self) -> PathBuf {
        drop(self.0.ended());
        self.path().to_owned()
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
            living: Mutex::new(self.0.ended()),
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
