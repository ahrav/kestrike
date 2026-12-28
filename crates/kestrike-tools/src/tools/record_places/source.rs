//! [`standing`] matches `words` within individual lines of `text` and returns `None` if more
//! than `most` lines match.
//!
//! [`in_tree`] and [`committed`] return one file as a [`Body`] of at most `most` bytes.
//! [`in_tree`] reads up to `most.saturating_add(1)` bytes to detect an oversized file.
//! [`committed`] compares the object's size with `most` before it reads the object's bytes.

use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::mem::MaybeUninit;
use std::ops::Deref;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::tools::no_python::{Start, output_of};
use crate::tools::tracker_references::binary;

#[cfg(test)]
thread_local! {
    /// In tests, `LIVE` holds the count of live [`Body`] values on this thread and its peak.
    pub(super) static LIVE: std::cell::Cell<(usize, usize)> =
        const { std::cell::Cell::new((0, 0)) };
}

/// `Body` owns the bytes of one file.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Body(Vec<u8>);

impl Body {
    fn new(bytes: Vec<u8>) -> Self {
        #[cfg(test)]
        LIVE.with(|live| {
            let (alive, peak) = live.get();
            live.set((alive + 1, peak.max(alive + 1)));
        });
        Self(bytes)
    }
}

#[cfg(test)]
impl Drop for Body {
    fn drop(&mut self) {
        LIVE.with(|live| {
            let (alive, peak) = live.get();
            live.set((alive.saturating_sub(1), peak));
        });
    }
}

impl Deref for Body {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

/// `position` returns the byte offset of the first occurrence of `needle` in `text`.
fn position(text: &[u8], needle: &[u8]) -> Option<usize> {
    // SAFETY: each pointer is valid for reads of the length passed with it, and `memmem` reads
    // only those bytes.
    let found = unsafe {
        libc::memmem(
            text.as_ptr().cast(),
            text.len(),
            needle.as_ptr().cast(),
            needle.len(),
        )
    };
    (!found.is_null()).then(|| found.addr() - text.as_ptr().addr())
}

/// `standing` returns the 1-based line numbers in `text` that contain `words`, or `None` if
/// more than `most` lines contain them. Empty `words` and `words` that hold a line feed match
/// nothing.
pub(super) fn standing(text: &[u8], words: &str, most: usize) -> Option<Vec<usize>> {
    let needle = words.as_bytes();
    if needle.is_empty() || needle.contains(&b'\n') {
        return Some(Vec::new());
    }
    let mut found = Vec::new();
    // `rest` starts at the first byte of line `line`.
    let (mut line, mut rest) = (1_usize, text);
    while let Some(at) = position(rest, needle) {
        let (mut ahead, behind) = rest.split_at(at);
        while let Some(feed) = position(ahead, b"\n") {
            line += 1;
            ahead = &ahead[feed + 1..];
        }
        if found.len() == most {
            return None;
        }
        found.push(line);
        let Some(feed) = position(behind, b"\n") else {
            break;
        };
        line += 1;
        rest = &behind[feed + 1..];
    }
    Some(found)
}

const ONE_LINE: u64 = 128;

/// `commit` succeeds when `id` is the full id of a commit in the object store.
///
/// # Errors
///
/// `commit` includes the `rev-parse` error in its message when verification fails.
pub(super) fn commit(start: Start<'_>, id: &str) -> Result<(), String> {
    let peeled = format!("{id}^{{commit}}");
    let args = ["rev-parse", "--verify", "--end-of-options", &peeled];
    let reply = output_of(start, &args, ONE_LINE)
        .map_err(|said| format!("the object store holds no commit {id}: {said}"))?;
    match reply.strip_suffix(b"\n") {
        Some(found) if found == id.as_bytes() => Ok(()),
        _ => Err(format!("{id} is the id of no commit")),
    }
}

/// `resolved` succeeds when Git's look-up of `path` in the tree of `commit` names the object
/// `id`, the id that the commit's listing gives for `path`.
///
/// # Errors
///
/// `resolved` propagates the error of `output` when the look-up fails, and names both ids when
/// the look-up names another object.
pub(crate) fn resolved(start: Start<'_>, commit: &str, path: &str, id: &str) -> Result<(), String> {
    let place = format!("{commit}:{path}");
    let args = ["rev-parse", "--verify", "--default", &place];
    let reply = output_of(start, &args, ONE_LINE)?;
    match reply.strip_suffix(b"\n") {
        Some(found) if found == id.as_bytes() => Ok(()),
        _ => {
            let named = String::from_utf8_lossy(&reply[..reply.len().min(120)]);
            Err(format!(
                "{path}: git ls-tree lists the object {id} at commit {commit} and git rev-parse \
                 names {named:?}"
            ))
        }
    }
}

/// `committed` reads the blob identified by `id` and uses `path` in diagnostics. It returns
/// `None` when the object's type is not `blob` or [`binary`] holds for its bytes.
///
/// # Errors
///
/// `committed` propagates errors from `output`. It returns an error before reading the blob's
/// bytes when `git cat-file -s` reports more than `most` bytes or a malformed size, and after
/// the read when the byte count differs from the reported size.
pub(super) fn committed(
    start: Start<'_>,
    id: &str,
    path: &str,
    most: u64,
) -> Result<Option<Body>, String> {
    let kind = output_of(start, &["cat-file", "-t", id], ONE_LINE)?;
    match kind.as_slice() {
        b"blob\n" => {}
        b"tag\n" | b"tree\n" | b"commit\n" => return Ok(None),
        _ => {
            let kind = String::from_utf8_lossy(&kind[..kind.len().min(120)]);
            return Err(format!("{path}: git cat-file -t states the type {kind:?}"));
        }
    }
    let stated = output_of(start, &["cat-file", "-s", id], ONE_LINE)?;
    let size = stated
        .strip_suffix(b"\n")
        .filter(|size| size.iter().all(u8::is_ascii_digit))
        .and_then(|size| std::str::from_utf8(size).ok()?.parse::<u64>().ok())
        .ok_or_else(|| format!("{path}: git cat-file -s states no size of the file"))?;
    if size > most {
        return Err(format!("{path}: the file holds more than {most} bytes"));
    }
    let bytes = output_of(start, &["cat-file", "blob", id], size)?;
    if u64::try_from(bytes.len()).ok() != Some(size) {
        return Err(format!(
            "{path}: git cat-file blob gives {} bytes of a file of {size}",
            bytes.len()
        ));
    }
    Ok((!binary(&bytes)).then(|| Body::new(bytes)))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
const WALKED: libc::c_int = libc::O_PATH | libc::O_DIRECTORY;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const WALKED: libc::c_int = libc::O_DIRECTORY | libc::O_NONBLOCK;

/// `opened` opens each part of `path` with `O_NOFOLLOW` through the descriptor of its parent
/// directory, starting at `top`. It returns `None` for a missing part, for a symbolic link, and
/// for a last part other than a regular file. `opened` calls `openat` for the final name only
/// if `fstatat` reports a regular file. The directory entry can change between calls.
fn opened(top: &Path, path: &str) -> io::Result<Option<File>> {
    let outside = |part: &str| {
        let trimmed = part.trim_end_matches(['.', ' ']);
        matches!(part, "" | "." | "..") || trimmed.eq_ignore_ascii_case(".git")
    };
    if path.split('/').any(outside) {
        return Ok(None);
    }
    let absent = |error: io::Error| match error.raw_os_error() {
        Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::EMLINK | libc::ENAMETOOLONG) => {
            Ok(None)
        }
        _ => Err(error),
    };
    let root = CString::new(top.as_os_str().as_bytes())?;
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | WALKED;
    // SAFETY: `root` is a NUL-terminated string that outlives the call.
    let fd = unsafe { libc::openat(libc::AT_FDCWD, root.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openat` returned `fd` as a new descriptor that no other value owns.
    let mut held = unsafe { File::from_raw_fd(fd) };
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let name = CString::new(part)?;
        let kind = if parts.peek().is_some() {
            WALKED
        } else {
            let mut status = MaybeUninit::<libc::stat>::uninit();
            // SAFETY: `held` is an open descriptor, `name` is a NUL-terminated string that
            // outlives the call, and `status` points to memory for one `stat`.
            let read = unsafe {
                libc::fstatat(
                    held.as_raw_fd(),
                    name.as_ptr(),
                    status.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if read != 0 {
                return absent(io::Error::last_os_error());
            }
            // SAFETY: `fstatat` returned 0 and so wrote the whole `stat`.
            let status = unsafe { status.assume_init() };
            if status.st_mode & libc::S_IFMT != libc::S_IFREG {
                return Ok(None);
            }
            libc::O_NONBLOCK
        };
        let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NOCTTY | kind;
        // SAFETY: `held` is an open descriptor and `name` is a NUL-terminated string that
        // outlives the call.
        let fd = unsafe { libc::openat(held.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return absent(io::Error::last_os_error());
        }
        // SAFETY: `openat` returned `fd` as a new descriptor that no other value owns.
        held = unsafe { File::from_raw_fd(fd) };
    }
    Ok(held.metadata()?.is_file().then_some(held))
}

/// `in_tree` returns the bytes of `path` below `top`, or `None` when [`opened`] finds no
/// regular file or the bytes are binary by [`binary`].
///
/// # Errors
///
/// `in_tree` names `path` in the error of a failed open or read, and refuses a file of more
/// than `most` bytes.
pub(super) fn in_tree(top: &Path, path: &str, most: u64) -> Result<Option<Body>, String> {
    let failed = |error: io::Error| format!("{path}: {error}");
    let Some(file) = opened(top, path).map_err(failed)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    let limit = most.saturating_add(1);
    file.take(limit).read_to_end(&mut bytes).map_err(failed)?;
    if u64::try_from(bytes.len()).is_ok_and(|held| held <= most) {
        Ok((!binary(&bytes)).then(|| Body::new(bytes)))
    } else {
        Err(format!("{path}: the file holds more than {most} bytes"))
    }
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
