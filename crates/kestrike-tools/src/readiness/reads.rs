//! The reads of a pinned file, a runbook and the runbooks' README beneath a repository's root. The walk
//! opens each component of a path on the descriptor of the directory above it with `O_NOFOLLOW`, so a
//! link at a component below the root ends the walk, and each caller reads the bytes through the file
//! the walk opened.

use std::ffi::{CString, OsStr};
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::constants::{README, RUNBOOKS};
use crate::chaos_replay::opened_at;
use crate::hit_gate::{Form, Refusal, read_file, read_open};
use crate::plants::files::strerror;
use crate::text::{Text, text};

type PinnedFiles = Vec<(&'static str, Option<Vec<u8>>)>;

/// What the walk of [`open_beneath`] reached at a path.
#[derive(Debug)]
pub enum Reached {
    /// The regular file at the path, open read-only, with the root joined with the path.
    Opened(File, PathBuf),
    /// An open of the root or of a component found nothing at its name.
    Absent,
    /// The path has an empty, `.` or `..` component, a component has no encoding or holds a NUL byte,
    /// an open failed for a reason other than finding nothing, or the last entry is no regular file.
    Other,
}

/// `open_beneath` opens the regular file that the relative `path`, cut at each `/`, names under `root`.
/// It opens `root` as a directory, following a link there, then each component on the descriptor of the
/// directory above it with `O_NOFOLLOW`: each middle component as a directory, the last with
/// `O_NONBLOCK`, so a named pipe opens without waiting for a writer. A component is encoded by
/// [`Text::to_os`] when the walk reaches its open. Each descriptor but the returned file is closed.
///
/// # Errors
///
/// A [`Refusal::fault`] when the opened file's status cannot be read.
pub fn open_beneath(root: &Path, path: &Text) -> Result<Reached, Refusal> {
    walked(root, path, &|_| {}, &File::metadata)
}

/// [`open_beneath`] with `before` called ahead of each open with the name it opens: `root`, then each
/// component, and with `status` in place of the opened file's own status.
fn walked(
    root: &Path,
    path: &Text,
    before: &dyn Fn(&Path),
    status: &dyn Fn(&File) -> io::Result<Metadata>,
) -> Result<Reached, Refusal> {
    let parts = components(path);
    if parts
        .iter()
        .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return Ok(Reached::Other);
    }
    before(root);
    let mut folder: OwnedFd = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(root)
    {
        Ok(file) => file.into(),
        Err(error) => return Ok(missed(&error)),
    };
    let mut joined = root.to_path_buf();
    let count = parts.len();
    for (at, part) in parts.iter().enumerate() {
        let Some(name) = part
            .to_os()
            .and_then(|name| CString::new(name.into_vec()).ok())
        else {
            return Ok(Reached::Other);
        };
        let name_path = Path::new(OsStr::from_bytes(name.as_bytes()));
        before(name_path);
        let flags = if at + 1 < count {
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_DIRECTORY
        } else {
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK
        };
        folder = match opened_at(folder.as_fd(), &name, flags) {
            Ok(below) => below,
            Err(error) => return Ok(missed(&error)),
        };
        joined.push(name_path);
    }
    let file = File::from(folder);
    let info = status(&file).map_err(|error| {
        Refusal::fault(text!(
            Text::from_os(joined.as_os_str()).repr(),
            " has no status to read: ",
            strerror(&error)
        ))
    })?;
    if !info.file_type().is_file() {
        return Ok(Reached::Other);
    }
    Ok(Reached::Opened(file, joined))
}

/// `components` splits `path` at each `/` and keeps each empty part, so a leading, trailing or doubled
/// slash gives one.
fn components(path: &Text) -> Vec<Text> {
    let slash = Text::from("/");
    let mut parts = Vec::new();
    let mut rest = path.clone();
    while rest.contains(&slash) {
        let (head, tail) = rest.rpartition(b'/');
        parts.push(tail);
        rest = head;
    }
    parts.push(rest);
    parts.reverse();
    parts
}

fn missed(error: &io::Error) -> Reached {
    if error.kind() == io::ErrorKind::NotFound {
        Reached::Absent
    } else {
        Reached::Other
    }
}

/// `optional_file` returns the bytes of the optional pinned file at the repository path `path` under
/// `root`, or `None` where [`open_beneath`] reaches [`Reached::Absent`], an absent `root` included.
///
/// # Errors
///
/// A [`Refusal::refused`] `optional pinned file <path> is no regular file in its own spelling: a link or
/// another entry stands at its path` for [`Reached::Other`]. For [`Reached::Opened`], `optional_file`
/// returns any refusal of [`read_open`], which names the file `<path> PosixPath('<root>/<path>')` and
/// reads at most `limit` bytes.
pub fn optional_file(root: &Path, path: &str, limit: u64) -> Result<Option<Vec<u8>>, Refusal> {
    match open_beneath(root, &Text::from(path))? {
        Reached::Absent => Ok(None),
        Reached::Other => Err(Refusal::refused(text!(
            "optional pinned file ",
            path,
            " is no regular file in its own spelling: a link or another entry stands at its path"
        ))),
        Reached::Opened(file, at) => {
            read_open(file, &at, Form::Path, &Text::from(path), Some(limit)).map(Some)
        }
    }
}

/// `pinned_files` returns each key of `pins` in its order with its file's bytes, or `None` for an absent
/// optional file. A pin is its key, its repository path and the gate its absence leaves open, or `None`
/// for a file that is always pinned. For an always-pinned file, [`read_file`] opens `root.join(path)`,
/// follows a link at any component and reads at most [`READ_LIMIT`](crate::hit_gate::READ_LIMIT)
/// bytes. For an optional file, [`optional_file`] reads at most `limit` bytes.
///
/// # Errors
///
/// `pinned_files` returns the first refusal in the order of `pins`. For an always-pinned file,
/// [`read_file`] names the file `<path> PosixPath('<root>/<path>')`. For an optional file,
/// [`optional_file`] supplies the refusal.
pub fn pinned_files(
    root: &Path,
    pins: &[(&'static str, &'static str, Option<&'static str>)],
    limit: u64,
) -> Result<PinnedFiles, Refusal> {
    pins.iter()
        .map(|&(key, path, gate)| {
            let data = match gate {
                None => Some(read_file(
                    &root.join(path),
                    Form::Path,
                    &Text::from(path),
                    None,
                )?),
                Some(_) => optional_file(root, path, limit)?,
            };
            Ok((key, data))
        })
        .collect()
}

/// `runbook_file` returns the bytes of runbook `name`'s file at the repository path `path` under `root`,
/// with their text.
///
/// # Errors
///
/// A [`Refusal::refused`] `malformed runbook index: runbook <name> names <path>, which is no file under
/// docs/runbooks/failover/` for a `path` that does not start with [`RUNBOOKS`], the same sentence
/// followed by ` in its own spelling` where [`open_beneath`] reaches [`Reached::Absent`] or
/// [`Reached::Other`], each refusal of [`read_open`] with the subject `runbook <name>` and `limit`, and
/// `malformed runbook index: runbook <name> names <path>, which is no UTF-8 text: the bytes are not
/// UTF-8 from byte <offset>` for bytes that do not decode.
pub fn runbook_file(
    name: &Text,
    path: &Text,
    root: &Path,
    limit: u64,
) -> Result<(Vec<u8>, String), Refusal> {
    runbook_walked(name, path, root, limit, &|_| {})
}

/// `runbook_walked` reads as [`runbook_file`] reads and calls `before` ahead of each open of the walk.
fn runbook_walked(
    name: &Text,
    path: &Text,
    root: &Path,
    limit: u64,
    before: &dyn Fn(&Path),
) -> Result<(Vec<u8>, String), Refusal> {
    let named = text!(
        "malformed runbook index: runbook ",
        name,
        " names ",
        path,
        ", which is no "
    );
    if !path.starts_with(&Text::from(RUNBOOKS)) {
        return Err(Refusal::refused(text!(named, "file under ", RUNBOOKS)));
    }
    let Reached::Opened(file, at) = walked(root, path, before, &File::metadata)? else {
        return Err(Refusal::refused(text!(
            named,
            "file under ",
            RUNBOOKS,
            " in its own spelling"
        )));
    };
    let data = read_open(file, &at, Form::Path, &text!("runbook ", name), Some(limit))?;
    let decoded = utf8(&data)
        .map_err(|reason| Refusal::refused(text!(named, "UTF-8 text: ", reason)))?
        .to_owned();
    Ok((data, decoded))
}

/// `readme_text` returns the text of [`README`] under `root`, or `None` where [`open_beneath`] reaches
/// [`Reached::Absent`].
///
/// # Errors
///
/// A [`Refusal::refused`] `malformed runbook index: docs/runbooks/failover/README.md is no file in its
/// own spelling` for [`Reached::Other`], each refusal of [`read_open`] with the subject `runbook README`
/// and `limit`, and `malformed runbook index: docs/runbooks/failover/README.md is no UTF-8 text: the
/// bytes are not UTF-8 from byte <offset>` for bytes that do not decode.
pub fn readme_text(root: &Path, limit: u64) -> Result<Option<String>, Refusal> {
    let refused = |rest: &str| Refusal::refused(text!("malformed runbook index: ", README, rest));
    let (file, at) = match open_beneath(root, &Text::from(README))? {
        Reached::Absent => return Ok(None),
        Reached::Other => return Err(refused(" is no file in its own spelling")),
        Reached::Opened(file, at) => (file, at),
    };
    let data = read_open(
        file,
        &at,
        Form::Path,
        &Text::from("runbook README"),
        Some(limit),
    )?;
    let decoded = utf8(&data).map_err(|reason| {
        Refusal::refused(text!(
            "malformed runbook index: ",
            README,
            " is no UTF-8 text: ",
            reason
        ))
    })?;
    Ok(Some(decoded.to_owned()))
}

/// The text of `data`, or the reason it is no UTF-8: `the bytes are not UTF-8 from byte <offset>`, the
/// offset counted from the first byte of `data`, a byte order mark included.
fn utf8(data: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(data)
        .map_err(|error| format!("the bytes are not UTF-8 from byte {}", error.valid_up_to()))
}

#[cfg(test)]
#[path = "reads_tests.rs"]
mod tests;
