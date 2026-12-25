//! The file steps of the system, each passed first through the plants a case set: a plant sees the
//! step and the plane's state, may change the state or deliver a signal, and may fail the step with
//! a system error.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use kestrike_tools::gameday::{FileId, ReadError, Standing};
use kestrike_tools::host_stop::{Disk, Files, Links};
use kestrike_tools::text::Text;

use super::plane::{Shared, State};

/// One file step and what it acts on.
#[derive(Debug)]
pub(crate) enum Step<'p> {
    OpenDirectory,
    OpenUnnamed(&'p Path),
    Write,
    /// The sync of the file open on this descriptor.
    Fsync(i32),
    /// The sync of the directory at this path.
    FsyncDirectory(PathBuf),
    /// A read of the file at this path, before its open.
    Read(PathBuf),
    /// A read of the open file past the page cache at this offset into a buffer of this length.
    ReadAt(&'p File, u64, usize),
    Link(&'p OsStr),
    /// The look at this name after a link to it returned an error.
    Standing(&'p OsStr),
    LinkCount,
    Unlink(&'p OsStr),
    /// The `flock` of the directory open on this file, before the lock is attempted.
    TryLock(&'p File),
    Lstat(&'p Path),
    Exists(&'p Path),
    Mkdir(&'p Path),
    Rmdir,
    FileSystem(PathBuf),
}

pub(crate) type Plant = Box<dyn FnMut(&mut State, &Step<'_>) -> Option<io::Error>>;
pub(crate) type Plants = Rc<RefCell<Vec<Plant>>>;

/// The payload of the error [`late`] builds: the system error a link returns once its entry stands.
#[derive(Debug)]
struct Late(i32);

impl std::fmt::Display for Late {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the system error {} behind a link that was made", self.0)
    }
}

impl std::error::Error for Late {}

/// The error a plant returns at [`Step::Link`] so that the link creates its entry and then returns
/// the system error `code`.
pub(crate) fn late(code: i32) -> io::Error {
    io::Error::other(Late(code))
}

/// What storage holds for one file, told by its device and inode, in place of what it was written.
#[derive(Clone, Debug)]
pub(crate) struct Held {
    device: u64,
    inode: u64,
    bytes: Vec<u8>,
}

impl Held {
    /// Storage that holds `bytes` for the file at `path`.
    pub(crate) fn at(path: &Path, bytes: Vec<u8>) -> Self {
        let info = fs::metadata(path).expect("the held file stands");
        Self {
            device: info.dev(),
            inode: info.ino(),
            bytes,
        }
    }

    /// Whether `file` is the held file.
    pub(crate) fn holds(&self, file: &File) -> bool {
        file.metadata()
            .is_ok_and(|info| (info.dev(), info.ino()) == (self.device, self.inode))
    }

    /// A read at `offset` into `buffer` from the held bytes.
    fn read_at(&self, buffer: &mut [u8], offset: u64) -> usize {
        let start = usize::try_from(offset).expect("an offset fits a usize");
        let part = self.bytes.get(start..).unwrap_or_default();
        let taken = part.len().min(buffer.len());
        buffer[..taken].copy_from_slice(&part[..taken]);
        taken
    }
}

/// The file steps of one case. `cap` bounds the bytes one write takes, `stall` makes each write
/// take none, and `held` answers each read past the page cache of its file from the bytes it holds.
pub(crate) struct Steps {
    pub(crate) state: Shared,
    pub(crate) plants: Plants,
    pub(crate) cap: Rc<Cell<Option<usize>>>,
    pub(crate) stall: Rc<Cell<bool>>,
    pub(crate) held: Rc<RefCell<Option<Held>>>,
    /// Set by a case that holds the lock on purpose, so a taken lock is refused at once.
    pub(crate) contended: Rc<Cell<bool>>,
    pub(crate) kind: Rc<Cell<Option<u32>>>,
}

impl Steps {
    fn enter(&self, step: &Step<'_>) -> io::Result<()> {
        let mut state = self.state.borrow_mut();
        for plant in self.plants.borrow_mut().iter_mut() {
            if let Some(error) = plant(&mut state, step) {
                return Err(error);
            }
        }
        Ok(())
    }
}

fn named(file: &File) -> PathBuf {
    named_fd(file.as_raw_fd())
}

/// The path the descriptor `fd` of this process names, or an empty path once it is closed.
pub(crate) fn named_fd(fd: i32) -> PathBuf {
    fs::read_link(format!("/proc/self/fd/{fd}")).unwrap_or_default()
}

impl Files for Steps {
    fn open_directory(&self, path: &Path, links: Links) -> io::Result<File> {
        self.enter(&Step::OpenDirectory)?;
        Disk.open_directory(path, links)
    }

    fn open_unnamed(&self, directory: &Path) -> io::Result<File> {
        self.enter(&Step::OpenUnnamed(directory))?;
        Disk.open_unnamed(directory)
    }

    fn write(&self, file: &File, bytes: &[u8]) -> io::Result<usize> {
        self.enter(&Step::Write)?;
        if self.stall.get() {
            return Ok(0);
        }
        let taken = self
            .cap
            .get()
            .map_or(bytes.len(), |cap| cap.min(bytes.len()));
        Disk.write(file, &bytes[..taken])
    }

    fn fsync(&self, file: &File) -> io::Result<()> {
        self.enter(&Step::Fsync(file.as_raw_fd()))?;
        Disk.fsync(file)
    }

    fn read_at(&self, file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
        self.enter(&Step::ReadAt(file, offset, buffer.len()))?;
        match self.held.borrow().as_ref() {
            Some(held) if held.holds(file) => Ok(held.read_at(buffer, offset)),
            _ => Disk.read_at(file, buffer, offset),
        }
    }

    fn fsync_directory(&self, directory: &File) -> io::Result<()> {
        self.enter(&Step::FsyncDirectory(named(directory)))?;
        Disk.fsync_directory(directory)
    }

    fn link(&self, file: &File, directory: &File, name: &OsStr) -> io::Result<()> {
        let Err(planted) = self.enter(&Step::Link(name)) else {
            return Disk.link(file, directory, name);
        };
        let made = planted
            .get_ref()
            .and_then(|payload| payload.downcast_ref::<Late>());
        let Some(Late(code)) = made else {
            return Err(planted);
        };
        Disk.link(file, directory, name)?;
        Err(errno(*code))
    }

    fn standing(&self, directory: &File, created: FileId, name: &OsStr) -> io::Result<Standing> {
        self.enter(&Step::Standing(name))?;
        Disk.standing(directory, created, name)
    }

    fn link_count(&self, file: &File) -> io::Result<u64> {
        self.enter(&Step::LinkCount)?;
        Disk.link_count(file)
    }

    fn unlink(&self, directory: &File, name: &OsStr) -> io::Result<()> {
        self.enter(&Step::Unlink(name))?;
        Disk.unlink(directory, name)
    }

    /// A lock that another process of the test run holds through a descriptor it inherited
    /// between its fork and its exec is taken again for up to [`LOCK_WAIT`], unless the case
    /// holds the lock on purpose.
    fn try_lock(&self, directory: &File) -> io::Result<()> {
        self.enter(&Step::TryLock(directory))?;
        retried(&self.contended, LOCK_WAIT, || Disk.try_lock(directory))
    }

    fn lstat(&self, path: &Path) -> io::Result<fs::Metadata> {
        self.enter(&Step::Lstat(path))?;
        Disk.lstat(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.enter(&Step::Exists(path)).is_ok() && Disk.exists(path)
    }

    fn mkdir(&self, path: &Path) -> io::Result<()> {
        self.enter(&Step::Mkdir(path))?;
        Disk.mkdir(path)
    }

    fn rmdir(&self, path: &Path) -> io::Result<()> {
        self.enter(&Step::Rmdir)?;
        Disk.rmdir(path)
    }

    fn file_system(&self, file: &File) -> io::Result<u32> {
        self.enter(&Step::FileSystem(named(file)))?;
        match self.kind.get() {
            Some(kind) => Ok(kind),
            None => Disk.file_system(file),
        }
    }

    fn read_synced(
        &self,
        name: &Path,
        directory: &File,
        what: &Text,
        limit: u64,
    ) -> Result<Vec<u8>, ReadError> {
        if let Err(error) = self.enter(&Step::Read(named(directory).join(name))) {
            panic!("a plant failed the read of {}: {error}", name.display());
        }
        Reader(self).read_synced(name, directory, what, limit)
    }
}

/// The seal's read over [`Files`]'s own reader, its sync and its reads past the page cache passed
/// through the case's file steps.
struct Reader<'s>(&'s Steps);

impl Files for Reader<'_> {
    fn fsync(&self, file: &File) -> io::Result<()> {
        self.0.fsync(file)
    }

    fn read_at(&self, file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
        self.0.read_at(file, buffer, offset)
    }
}

/// How long a lock that no case holds on purpose is taken again before its refusal stands.
pub(crate) const LOCK_WAIT: Duration = Duration::from_secs(2);

/// Runs `attempt` again each 5 ms while it is refused with `EWOULDBLOCK`, `contended` is clear and
/// less than `limit` has passed since the call began, and returns the first other outcome: a
/// success, another error, or the `EWOULDBLOCK` that stands.
fn retried(
    contended: &Cell<bool>,
    limit: Duration,
    mut attempt: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    let until = Instant::now() + limit;
    loop {
        match attempt() {
            Err(error)
                if error.raw_os_error() == Some(libc::EWOULDBLOCK)
                    && !contended.get()
                    && Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            other => return other,
        }
    }
}

/// The attempts are scripted, so each count is exact: with `contended` clear, a refusal of
/// `EWOULDBLOCK` is answered by a second attempt, which succeeds; with it set, the refusal stands
/// at the first attempt. Another error ends the wait at the first attempt, and a refusal that
/// never ends stands once the limit has passed, after more than one attempt.
#[test]
fn a_taken_lock_is_attempted_again_unless_the_case_holds_it_on_purpose() {
    let scripted = |contended: bool, limit: Duration, replies: &[Option<i32>]| {
        let attempts = Cell::new(0);
        let ended = retried(&Cell::new(contended), limit, || {
            let reply = replies[attempts.get().min(replies.len() - 1)];
            attempts.set(attempts.get() + 1);
            reply.map_or(Ok(()), |code| Err(errno(code)))
        });
        (attempts.get(), ended.map_err(|error| error.raw_os_error()))
    };
    let taken = Some(libc::EWOULDBLOCK);
    assert_eq!(scripted(false, LOCK_WAIT, &[taken, None]), (2, Ok(())));
    assert_eq!(scripted(true, LOCK_WAIT, &[taken, None]), (1, Err(taken)));
    let failed = Some(libc::EIO);
    assert_eq!(
        scripted(false, LOCK_WAIT, &[failed, None]),
        (1, Err(failed))
    );
    let limit = Duration::from_millis(20);
    let (attempts, ended) = scripted(false, limit, &[taken]);
    assert_eq!(ended, Err(taken));
    assert!(attempts > 1, "{attempts}");
}

/// What file steps built apart from a case do with a lock they find taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TakenLock {
    /// The lock is taken again for up to [`LOCK_WAIT`]: no caller holds it on purpose.
    Retried,
    /// The refusal stands at the first attempt: the caller holds the lock on purpose.
    Refused,
}

/// The system error `code`.
pub(crate) fn errno(code: i32) -> io::Error {
    io::Error::from_raw_os_error(code)
}

/// Whether a link names the mark `name`.
pub(crate) fn links(step: &Step<'_>, name: &str) -> bool {
    matches!(step, Step::Link(linked) if *linked == OsString::from(name).as_os_str())
}

/// Whether the step syncs a file or a directory, as `fsync(2)` counts both.
pub(crate) fn syncs(step: &Step<'_>) -> bool {
    matches!(step, Step::Fsync(_) | Step::FsyncDirectory(_))
}
