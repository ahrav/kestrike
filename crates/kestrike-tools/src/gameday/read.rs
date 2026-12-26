//! The judge's read of one regular file: opened with no link at its last component and without blocking,
//! refused by type and size before its bytes are read, and refused when it reads longer than its size.
//! A synced read returns the bytes only when a second read of the same open file, past the page cache,
//! returns the same bytes; it names no path again after the open.

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::constants::DIRECT_BLOCK;
use super::refusal::{Refusal, said};
use crate::fixtures::close;
use crate::plants::files::strerror;
use crate::text::Text;

/// A read that [`read_file`] does not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// The path holds a NUL byte, which no system call takes; the caller words the refusal.
    Nul,
    /// The read is refused with the sentence the refusal holds, which names the file.
    Refused(Refusal),
    /// The close of the opened file failed, with the system's text; the caller words it. A failed close
    /// stands in place of every outcome after the open, a refusal included.
    Closed(String),
}

impl From<Refusal> for ReadError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

/// `dir` anchors relative names. An empty `name` refers to `dir` itself; an absolute `name` retains its
/// own root.
pub(super) fn in_dir(dir: BorrowedFd<'_>, name: &Path) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())).join(name)
}

/// When `dir` is present, it anchors each nonempty relative `path`. An absolute or empty `path` stands
/// for itself.
///
/// # Errors
///
/// [`ReadError::Nul`] for a path with a NUL byte.
pub(super) fn opened(path: &Path, dir: Option<BorrowedFd<'_>>) -> Result<PathBuf, ReadError> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(ReadError::Nul);
    }
    Ok(match dir {
        Some(dir) if !path.as_os_str().is_empty() => in_dir(dir, path),
        _ => path.to_path_buf(),
    })
}

/// `read_file` returns the bytes of the regular file at `path`, at most `limit` of them. With `dir`, a
/// relative `path` names an entry of that open directory, reached as `/proc/self/fd/<descriptor>/<path>`;
/// an absolute `path` stands for itself, and an empty `path` names no file. The file opens with
/// `O_RDONLY | O_NOFOLLOW | O_NONBLOCK`: a link at the last component fails the open, which is refused as
/// `<what> cannot be read: <reason>`, and a named pipe opens without waiting for a writer and is refused as
/// no regular file. With `sync`, the file is synced once it is read, `O_DIRECT` joins its status flags
/// until its close, and it is read again from its start past the page cache into a page-aligned buffer of
/// `DIRECT_BLOCK` bytes, one positioned read at a time, until a read ends inside a page or at the end of
/// the file; the bytes are returned only when that second read holds them and no more. The opened file
/// is closed once on every path. Every refusal names `what`.
///
/// # Errors
///
/// In order: [`ReadError::Nul`] for a path with a NUL byte; `<what> cannot be read: <reason>` when the
/// open or the status fails, the reason being the system's text; `<what> is no regular file`;
/// `<what> holds more than <limit> bytes` when the size passes `limit`; `<what> grew while it was read`
/// when the read returns more bytes than the size; `<what> cannot be read: <reason>` when the read fails
/// without `sync`; and with `sync`, `<what> cannot be read and synced: <reason>; <remedy>` when the read,
/// the sync, the flag, the buffer or a read past the cache fails, the remedy being `its file system
/// serves no read past the page cache (O_DIRECT), so seal the evidence on one that does` for `EINVAL`
/// and `storage may not hold its bytes, so write it again from its source before another seal` for
/// every other reason, then `<what> reads back other bytes after its sync, so storage may not hold the
/// bytes written: write it again from its source before another seal` when the read past the cache
/// differs. A read that is interrupted is retried; a read that would block is refused as a failed read.
/// After a successful open, [`ReadError::Closed`] for a failed close replaces each of these.
pub fn read_file(
    path: &Path,
    dir: Option<BorrowedFd<'_>>,
    what: &Text,
    limit: u64,
    sync: bool,
) -> Result<Vec<u8>, ReadError> {
    let all = |file: &File| file.sync_all();
    let pread = |file: &File, buffer: &mut [u8], offset: u64| file.read_at(buffer, offset);
    let steps = SyncSteps::new(&all, &pread);
    read_file_with(path, dir, what, limit, sync.then_some(&steps))
}

type Step<'s> = &'s dyn Fn(&File) -> io::Result<()>;
type ReadAt<'s> = &'s dyn Fn(&File, &mut [u8], u64) -> io::Result<usize>;

/// The steps a synced read takes on its open file once the bytes are read, in this order: the sync, the
/// change of the status flags that sets `O_DIRECT`, and each positioned read past the page cache into
/// the buffer at an offset, which may return fewer bytes than the buffer holds.
pub(crate) struct SyncSteps<'s> {
    sync: Step<'s>,
    direct: Step<'s>,
    read_at: ReadAt<'s>,
}

impl<'s> SyncSteps<'s> {
    /// The steps that sync through `sync` and read past the cache through `read_at`, the flag set by
    /// the system's `fcntl(2)`.
    pub(crate) fn new(sync: Step<'s>, read_at: ReadAt<'s>) -> Self {
        Self {
            sync,
            direct: &direct,
            read_at,
        }
    }
}

/// `read_file_with` reads as [`read_file`] does, and with `sync` it takes the steps that value holds in
/// place of `fsync(2)` and `pread(2)`; the failures and their sentences are [`read_file`]'s.
///
/// # Errors
///
/// Each failure [`read_file`] names, in its order.
pub(crate) fn read_file_with(
    path: &Path,
    dir: Option<BorrowedFd<'_>>,
    what: &Text,
    limit: u64,
    sync: Option<&SyncSteps<'_>>,
) -> Result<Vec<u8>, ReadError> {
    let at = opened(path, dir)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&at)
        .map_err(|error| unread(what, &error))?;
    let outcome = read_open(&file, what, limit, sync);
    closed(outcome, close(file))
}

fn unread(what: &Text, error: &io::Error) -> Refusal {
    Refusal::new(said!(what, " cannot be read: ", strerror(error)))
}

/// The read's outcome once the file is closed: a failed close stands in place of `outcome`.
fn closed(outcome: Result<Vec<u8>, Refusal>, close: io::Result<()>) -> Result<Vec<u8>, ReadError> {
    match close {
        Ok(()) => outcome.map_err(ReadError::Refused),
        Err(error) => Err(ReadError::Closed(strerror(&error))),
    }
}

/// The bytes of the open file when it is a regular file of at most `limit` bytes, with one byte past its
/// size asked for, which tells a file that grew while it was read.
fn read_open(
    file: &File,
    what: &Text,
    limit: u64,
    sync: Option<&SyncSteps<'_>>,
) -> Result<Vec<u8>, Refusal> {
    let info = file.metadata().map_err(|error| unread(what, &error))?;
    if !info.file_type().is_file() {
        return Err(Refusal::new(said!(what, " is no regular file")));
    }
    let size = info.len();
    if size > limit {
        return Err(Refusal::new(said!(
            what,
            " holds more than ",
            limit.to_string(),
            " bytes"
        )));
    }
    read_sized(file, size, what, sync)
}

/// The bytes of the open regular file of `size` bytes, refused when the read returns more than `size`,
/// then synced and read back through `sync`.
fn read_sized(
    file: &File,
    size: u64,
    what: &Text,
    sync: Option<&SyncSteps<'_>>,
) -> Result<Vec<u8>, Refusal> {
    let failed = |error: &io::Error| match sync {
        None => unread(what, error),
        Some(_) => Refusal::new(said!(
            what,
            " cannot be read and synced: ",
            strerror(error),
            "; ",
            remedy(error)
        )),
    };
    let mut data = Vec::new();
    file.take(size.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|error| failed(&error))?;
    let read = u64::try_from(data.len()).expect("a length fits a u64");
    if read > size {
        return Err(Refusal::new(said!(what, " grew while it was read")));
    }
    if read < size {
        return Err(Refusal::new(said!(what, " shrank while it was read")));
    }
    if let Some(steps) = sync {
        (steps.sync)(file).map_err(|error| failed(&error))?;
        if !stored(file, &data, steps).map_err(|error| failed(&error))? {
            return Err(Refusal::new(said!(
                what,
                " reads back other bytes after its sync, so storage may not hold the bytes written: ",
                "write it again from its source before another seal"
            )));
        }
    }
    Ok(data)
}

/// `EINVAL` from any step picks the file system remedy: an unsupported `O_DIRECT` flag or buffer
/// alignment reports `EINVAL`, and so does a sync on a file system with no sync, such as `/proc`.
/// Every other code picks the storage remedy.
fn remedy(error: &io::Error) -> &'static str {
    if error.raw_os_error() == Some(libc::EINVAL) {
        "its file system serves no read past the page cache (O_DIRECT), so seal the evidence on one that does"
    } else {
        "storage may not hold its bytes, so write it again from its source before another seal"
    }
}

/// `stored` checks whether the open regular file matches `data` in reads that bypass the page cache.
/// It sets `O_DIRECT` and reads from offset 0 into a page-aligned buffer of `DIRECT_BLOCK` bytes until
/// a read ends inside a page or at the end of the file. It returns `Ok(false)` if a read extends past
/// the end of `data` or its bytes differ from `data` at the same offset. Each read that returns bytes
/// advances the offset, which `data`'s length bounds; `stored` retries interrupted reads at the same
/// offset.
fn stored(file: &File, data: &[u8], steps: &SyncSteps<'_>) -> io::Result<bool> {
    (steps.direct)(file)?;
    let page = page_size()?;
    mapped(|block| {
        let mut total = 0;
        loop {
            let offset = u64::try_from(total).expect("a length fits a u64");
            let count = match (steps.read_at)(file, block, offset) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                other => other?,
            };
            let rest = &data[total..];
            match block.get(..count) {
                Some(held) if count <= rest.len() && held == &rest[..count] => total += count,
                _ => return Ok(false),
            }
            if count == 0 || count % page != 0 {
                return Ok(total == data.len());
            }
        }
    })
}

/// `fcntl(F_GETFL)`, then `fcntl(F_SETFL)` with `O_DIRECT` added, on the read's own open file, whose
/// reads then pass the page cache until its close.
fn direct(file: &File) -> io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: `fcntl` takes a descriptor that `file` keeps open across both calls and integer
    // arguments, and reads or writes no memory of the process.
    let set = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_DIRECT)
    };
    if set < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A `sysconf(_SC_PAGESIZE)` result of zero or less is an error with no system code, which picks the
/// storage remedy.
fn page_size() -> io::Result<usize> {
    // SAFETY: `sysconf` reads a value of the system and touches no memory of the process.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(page)
        .ok()
        .filter(|&page| page > 0)
        .ok_or_else(|| io::Error::other("the system reports no page size"))
}

/// `body` gets `DIRECT_BLOCK` zero-filled, page-aligned bytes of an anonymous shared mapping, which
/// `Mapping::drop` unmaps when `body` returns or unwinds. The shared mapping keeps parent and child on
/// the same pages if another thread forks during a direct read.
fn mapped<T>(body: impl FnOnce(&mut [u8]) -> io::Result<T>) -> io::Result<T> {
    const _: () = assert!(DIRECT_BLOCK > 0 && DIRECT_BLOCK <= isize::MAX as usize);
    struct Mapping(*mut c_void);
    impl Drop for Mapping {
        fn drop(&mut self) {
            // SAFETY: the pointer is that of a mapping of `DIRECT_BLOCK` bytes this value alone
            // holds, and no borrow of its bytes outlives the body that took it.
            unsafe { libc::munmap(self.0, DIRECT_BLOCK) };
        }
    }
    // SAFETY: a mapping with no address hint, no descriptor and offset 0 takes fresh pages and changes
    // no memory the process holds.
    let at = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            DIRECT_BLOCK,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    if at == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    let mapping = Mapping(at);
    // SAFETY: the mapping holds `DIRECT_BLOCK` readable and writable bytes until `mapping` drops
    // after `body` returns, and this slice is the only reference to them. The assertion above keeps
    // that length above 0 and at most `isize::MAX`, the bound of a slice.
    let bytes = unsafe { std::slice::from_raw_parts_mut(at.cast::<u8>(), DIRECT_BLOCK) };
    let value = body(bytes);
    drop(mapping);
    value
}

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;
