//! [`standing`] matches `words` only within individual lines of `text`. [`running`] finds
//! `words` across white space, a line break included, for the line of a quotation that
//! stands on no line.
//!
//! [`in_tree`] and [`committed`] return one file as a [`Body`] of at most `most` bytes.
//! [`in_tree`] reads up to `most.saturating_add(1)` bytes to detect an oversized file.
//! [`committed`] compares the object's size with `most` before it reads the object's bytes.

use std::collections::VecDeque;
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::mem::MaybeUninit;
use std::ops::Deref;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::tools::no_python::{Start, output, output_of};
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

/// `standing` returns the 1-based line numbers in `text` that contain `words`. Empty `words`
/// match nothing.
pub(super) fn standing(text: &[u8], words: &str) -> Vec<usize> {
    let needle = words.as_bytes();
    if needle.is_empty() {
        return Vec::new();
    }
    text.split(|&byte| byte == b'\n')
        .enumerate()
        .filter(|(_, line)| line.windows(needle.len()).any(|window| window == needle))
        .map(|(at, _)| at + 1)
        .collect()
}

/// `worded` yields each word of `text`, a run of bytes that are no ASCII white space, with the
/// 1-based number of its line. With `leaders`, a line's opening `//`, `///` or `//!` is taken
/// off ahead of its words.
fn worded(text: &[u8], leaders: bool) -> impl Iterator<Item = (usize, &[u8])> {
    text.split(|&byte| byte == b'\n')
        .enumerate()
        .flat_map(move |(at, line)| {
            let line = match line.trim_ascii_start() {
                [b'/', b'/', b'/' | b'!', rest @ ..] | [b'/', b'/', rest @ ..] if leaders => rest,
                line => line,
            };
            line.split(u8::is_ascii_whitespace)
                .filter(|word| !word.is_empty())
                .map(move |word| (at + 1, word))
        })
}

/// `running` returns the first and the last 1-based line of the first place of `text` that
/// holds `words` once each run of ASCII white space, a line break included, reads as one
/// space in both. It reads `text` as it stands and, where that holds no such place, once more
/// without the `//`, `///` or `//!` that opens a line. `words` without a word match nothing.
///
/// The place may start and end inside a word of `text`, as a place of [`standing`] may. The
/// search holds the last words of `text`, as many as `words` has, and no copy of `text`.
pub(super) fn running(text: &[u8], words: &str) -> Option<(usize, usize)> {
    let sought: Vec<&[u8]> = words.split_ascii_whitespace().map(str::as_bytes).collect();
    let (first, rest) = sought.split_first()?;
    let place = |held: &VecDeque<(usize, &[u8])>| {
        let (&(from, front), &(to, back)) = (held.front()?, held.back()?);
        if held.len() != sought.len() {
            return None;
        }
        let whole = match rest.split_last() {
            None => front.windows(first.len()).any(|run| run == *first),
            Some((last, inner)) => {
                let between = held.iter().skip(1).take(inner.len());
                front.ends_with(first)
                    && back.starts_with(last)
                    && inner.iter().eq(between.map(|(_, word)| word))
            }
        };
        whole.then_some((from, to))
    };
    [false, true].into_iter().find_map(|leaders| {
        let mut held = VecDeque::with_capacity(sought.len());
        worded(text, leaders).find_map(|word| {
            if held.len() == sought.len() {
                held.pop_front();
            }
            held.push_back(word);
            place(&held)
        })
    })
}

/// `commit` succeeds when `id` is the full id of a commit in the object store.
///
/// # Errors
///
/// `commit` includes the `rev-parse` error in its message when verification fails.
pub(super) fn commit(start: Start<'_>, id: &str) -> Result<(), String> {
    let peeled = format!("{id}^{{commit}}");
    let args = ["rev-parse", "--verify", "--end-of-options", &peeled];
    let reply = output(start, &args)
        .map_err(|said| format!("the object store holds no commit {id}: {said}"))?;
    match reply.strip_suffix(b"\n") {
        Some(found) if found == id.as_bytes() => Ok(()),
        _ => Err(format!("{id} is the id of no commit")),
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
    let kind = output(start, &["cat-file", "-t", id])?;
    match kind.as_slice() {
        b"blob\n" => {}
        b"tag\n" | b"tree\n" | b"commit\n" => return Ok(None),
        _ => {
            let kind = String::from_utf8_lossy(&kind[..kind.len().min(120)]);
            return Err(format!("{path}: git cat-file -t states the type {kind:?}"));
        }
    }
    let stated = output(start, &["cat-file", "-s", id])?;
    let size = stated
        .strip_suffix(b"\n")
        .filter(|size| !size.is_empty() && size.iter().all(u8::is_ascii_digit))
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
const WALKED: libc::c_int = libc::O_DIRECTORY;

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
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK | WALKED;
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
            if read < 0 {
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
