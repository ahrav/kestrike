//! [`standing`] matches `words` only within individual lines of `text`.

use std::collections::HashMap;
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::Path;

use crate::tools::no_python::{Start, WHOLE, output};
use crate::tools::tracker_references::{Mode, binary, entries};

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

/// `committed` returns the bytes of each path in the tree of `commit`, in the order of `paths`.
/// A path yields `None` when `entries` omits it, its object is not a blob, or [`binary`] holds
/// for its bytes.
///
/// # Errors
///
/// `committed` propagates errors from `entries` and `output`, and returns an error for a file
/// of more than [`WHOLE`] bytes.
pub(super) fn committed(
    start: Start<'_>,
    commit: &str,
    paths: &[&str],
) -> Result<Vec<Option<Vec<u8>>>, String> {
    let listed = entries(start, &Mode::Commit(commit.to_owned()))?;
    let ids: HashMap<&[u8], &str> = listed
        .iter()
        .map(|entry| (entry.path.as_slice(), entry.id.as_str()))
        .collect();
    let read = |path: &&str| {
        let Some(id) = ids.get(path.as_bytes()) else {
            return Ok(None);
        };
        if output(start, &["cat-file", "-t", id])? != b"blob\n" {
            return Ok(None);
        }
        let bytes = output(start, &["cat-file", "blob", id])?;
        if bytes.len() as u64 > WHOLE {
            return Err(format!("{path}: the file holds more than {WHOLE} bytes"));
        }
        Ok((!binary(&bytes)).then_some(bytes))
    };
    paths.iter().map(read).collect()
}

/// `opened` opens each part of `path` with `O_NOFOLLOW` through the descriptor of its parent
/// directory, starting at `top`. It returns `None` for a missing part, for a symbolic link, and
/// for a last part other than a regular file.
fn opened(top: &Path, path: &str) -> io::Result<Option<File>> {
    let outside = |part: &str| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git");
    if path.split('/').any(outside) {
        return Ok(None);
    }
    let mut held = File::open(top)?;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let name = CString::new(part)?;
        let kind = if parts.peek().is_some() {
            libc::O_DIRECTORY
        } else {
            libc::O_NONBLOCK
        };
        let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NOCTTY | kind;
        // SAFETY: `held` is an open descriptor and `name` is a NUL-terminated string that
        // outlives the call.
        let fd = unsafe { libc::openat(held.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(
                    libc::ENOENT
                    | libc::ENOTDIR
                    | libc::ELOOP
                    | libc::EMLINK
                    | libc::ENAMETOOLONG
                    | libc::ENXIO,
                ) => Ok(None),
                _ => Err(error),
            };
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
/// than [`WHOLE`] bytes.
pub(super) fn in_tree(top: &Path, path: &str) -> Result<Option<Vec<u8>>, String> {
    let failed = |error: io::Error| format!("{path}: {error}");
    let Some(file) = opened(top, path).map_err(failed)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    let limit = WHOLE.saturating_add(1);
    file.take(limit).read_to_end(&mut bytes).map_err(failed)?;
    if bytes.len() as u64 > WHOLE {
        return Err(format!("{path}: the file holds more than {WHOLE} bytes"));
    }
    Ok((!binary(&bytes)).then_some(bytes))
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
