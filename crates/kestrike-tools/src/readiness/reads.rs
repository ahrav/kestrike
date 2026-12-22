//! The reads of a pinned file, a runbook and the runbooks' README beneath a repository's root. The walk
//! opens each component of a path on the descriptor of the directory above it with `O_NOFOLLOW`, so a
//! link at a component below the root ends the walk. Each caller of the walk reads the bytes through
//! the file the walk opened. `pinned_files` reads an always-pinned file by its path.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::constants::{README, RUNBOOKS};
use crate::chaos_replay::opened_at;
use crate::hit_gate::{Form, Refusal, read_file, read_open};
use crate::paths::pure_bytes;
use crate::plants::files::strerror;
use crate::text::{Text, text};

type PinnedFiles = Vec<(&'static str, Option<Vec<u8>>)>;

pub(super) type Walk<'a> = &'a dyn Fn(&Path, &Text) -> Result<Reached, Refusal>;

/// What the walk of [`open_beneath`] reached at a path.
#[derive(Debug)]
pub enum Reached {
    /// `Opened` holds the read-only regular file and its diagnostic path: `path` joined to the pure form of
    /// `root`, or `path` alone when that form is `.`. The diagnostic path can name another entry once the
    /// walk returns, so a caller reads the bytes through the `File`, as [`read_open`] does with a limit.
    Opened(File, PathBuf),
    /// An open of the root or of a component found nothing at its name.
    Absent,
    /// The path has an empty, `.` or `..` component, a component has no encoding or holds a NUL byte,
    /// an open failed for a reason other than finding nothing, or the last entry is no regular file.
    Other,
}

/// `open_beneath` opens the regular file that the relative `path`, cut at each `/`, names under `root`.
/// It opens `root` in its pure form as a directory, following a link there, then each component on the
/// descriptor of the directory above it with `O_NOFOLLOW`: each middle component as a directory, the last
/// with `O_NONBLOCK`, so a named pipe opens without waiting for a writer. The walk retries interrupted
/// opens and calls [`Text::to_os`] on each component just before opening it. The walk closes every
/// descriptor except the file it returns. The returned path is the pure form of `root` joined with
/// `path`, and `path` alone where that form is `.`.
///
/// An empty, `.` or `..` component gives [`Reached::Other`] before any open, the root's included. A
/// component with no encoding or with a NUL byte gives [`Reached::Other`] at its own turn, once the root and
/// every component ahead of it have opened, so an absent entry ahead of it gives [`Reached::Absent`].
/// [`Text::to_os`] encodes each of U+DC80 to U+DCFF as one byte, so surrogates that spell the UTF-8 bytes
/// of a name open the same entry as that name.
///
/// # Errors
///
/// A [`Refusal::fault`] when the opened file's status cannot be read.
pub fn open_beneath(root: &Path, path: &Text) -> Result<Reached, Refusal> {
    walked(root, path, &|_| {}, &File::metadata)
}

/// `walked` is the walk of [`open_beneath`]. It calls `before` once with each name ahead of that name's
/// open, however often an interrupted open is retried: the pure form of `root`, then each component the
/// walk reaches whose encoding holds no NUL byte. It reads the opened file's status with `status`.
pub(super) fn walked(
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
    let spelled = PathBuf::from(OsString::from_vec(pure_bytes(root.as_os_str().as_bytes())));
    before(&spelled);
    let mut folder: OwnedFd = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(&spelled)
    {
        Ok(file) => file.into(),
        Err(error) => return Ok(missed(&error)),
    };
    let mut joined = if spelled == Path::new(".") {
        PathBuf::new()
    } else {
        spelled
    };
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
        folder = match opened_retrying(&|| opened_at(folder.as_fd(), &name, flags)) {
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
    let mut parts = Vec::new();
    let mut part = Text::new();
    for code in path.code_points() {
        if code == u32::from(b'/') {
            parts.push(std::mem::take(&mut part));
        } else {
            part.push_code_point(code)
                .expect("a code point of a text is at most U+10FFFF");
        }
    }
    parts.push(part);
    parts
}

fn missed(error: &io::Error) -> Reached {
    if error.kind() == io::ErrorKind::NotFound {
        Reached::Absent
    } else {
        Reached::Other
    }
}

fn opened_retrying(open: &dyn Fn() -> io::Result<OwnedFd>) -> io::Result<OwnedFd> {
    loop {
        match open() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            outcome => return outcome,
        }
    }
}

/// `optional_file` returns the bytes of the optional pinned file at the repository path `path` under
/// `root`, or `None` where [`open_beneath`] reaches [`Reached::Absent`], an absent `root` included.
///
/// # Errors
///
/// A [`Refusal::refused`] `optional pinned file <path> is no regular file in its own spelling: a link or
/// another entry stands at its path` for [`Reached::Other`], and the [`Refusal::fault`] of
/// [`open_beneath`] where the opened file's status cannot be read. For [`Reached::Opened`],
/// `optional_file` returns any refusal of [`read_open`], which names the file
/// `<path> PosixPath('<root>/<path>')`, with `<root>/` the pure form of `root` and empty where that form
/// is `.`. [`read_open`] refuses a file whose size exceeds `limit` before reading it, so the bytes
/// returned number at most `limit`.
pub fn optional_file(root: &Path, path: &str, limit: u64) -> Result<Option<Vec<u8>>, Refusal> {
    optional_walked(root, path, limit, &open_beneath)
}

/// `optional_walked` reads as [`optional_file`] reads, with `walk` in place of [`open_beneath`].
fn optional_walked(
    root: &Path,
    path: &str,
    limit: u64,
    walk: Walk<'_>,
) -> Result<Option<Vec<u8>>, Refusal> {
    match walk(root, &Text::from(path))? {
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
/// follows a link at any component and returns at most [`READ_LIMIT`](crate::hit_gate::READ_LIMIT)
/// bytes. For an optional file, [`optional_file`] returns at most `limit` bytes.
///
/// # Errors
///
/// `pinned_files` returns the first refusal in the order of `pins`. For an always-pinned file,
/// [`read_file`] names the file `<path> PosixPath('<root>/<path>')`, with `<root>/` the pure form of
/// `root` and empty where that form is `.`. For an optional file,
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

/// Who names a runbook's path to [`runbook_file`]. The reader's refusal of a path that reads as no
/// runbook is worded for the one who named it.
#[derive(Clone, Copy, Debug)]
pub enum Asker<'a> {
    /// The index entry of this name, whose `file` member holds the path.
    Entry(&'a Text),
    /// The command `digest`, whose argument is the path.
    Digest,
}

/// `runbook_file` returns the bytes of the runbook's file at the repository path `path` under `root`,
/// with their text. `asker` is the index entry or the command that names `path`.
///
/// # Errors
///
/// For [`Asker::Entry`] of `name`, a [`Refusal::refused`] `malformed runbook index: runbook <name> names
/// <path>, which is no file under docs/runbooks/failover/` for a `path` that does not start with
/// [`RUNBOOKS`], the same sentence followed by ` in its own spelling` where [`open_beneath`] reaches
/// [`Reached::Absent`] or [`Reached::Other`], and `malformed runbook index: runbook <name> names <path>,
/// which is no UTF-8 text: the bytes are not UTF-8 from byte <offset>` for bytes that do not decode.
///
/// For [`Asker::Digest`] the three sentences name no index. Each opens with the one spelling the command
/// takes, which the working directory does not change, and the path's repr: `digest takes a runbook as
/// its path from the checkout's top, docs/runbooks/failover/<file>, in any working directory, and
/// '<path>' is no `. A `path` that does not start with [`RUNBOOKS`] then reads `path that starts with
/// docs/runbooks/failover/`, which holds of an absolute path to a runbook as well, and the two other
/// sentences end as the entry's do.
///
/// For either, the [`Refusal::fault`] of [`open_beneath`] where the opened file's status cannot be read,
/// and each refusal of [`read_open`] with `limit` and the subject `runbook <name>`, or `runbook <path>`
/// for the command.
pub fn runbook_file(
    asker: Asker<'_>,
    path: &Text,
    root: &Path,
    limit: u64,
) -> Result<(Vec<u8>, String), Refusal> {
    runbook_walked(asker, path, root, limit, &open_beneath)
}

/// `runbook_walked` reads as [`runbook_file`] reads, with `walk` in place of [`open_beneath`].
fn runbook_walked(
    asker: Asker<'_>,
    path: &Text,
    root: &Path,
    limit: u64,
    walk: Walk<'_>,
) -> Result<(Vec<u8>, String), Refusal> {
    let refused = |rest: Text| {
        Refusal::refused(match asker {
            Asker::Entry(name) => text!(
                "malformed runbook index: runbook ",
                name,
                " names ",
                path,
                ", which is no ",
                rest
            ),
            Asker::Digest => text!(
                "digest takes a runbook as its path from the checkout's top, ",
                RUNBOOKS,
                "<file>, in any working directory, and ",
                path.repr(),
                " is no ",
                rest
            ),
        })
    };
    let outside = |spelling: &str| refused(text!("file under ", RUNBOOKS, spelling));
    if !path.starts_with(&Text::from(RUNBOOKS)) {
        return Err(match asker {
            Asker::Entry(_) => outside(""),
            Asker::Digest => refused(text!("path that starts with ", RUNBOOKS)),
        });
    }
    let Reached::Opened(file, at) = walk(root, path)? else {
        return Err(outside(" in its own spelling"));
    };
    let name = match asker {
        Asker::Entry(name) => name,
        Asker::Digest => path,
    };
    let data = read_open(file, &at, Form::Path, &text!("runbook ", name), Some(limit))?;
    let decoded = std::str::from_utf8(&data)
        .map_err(|error| refused(text!("UTF-8 text: ", reason(error))))?
        .to_owned();
    Ok((data, decoded))
}

/// `readme_text` returns the text of [`README`] under `root`, or `None` where [`open_beneath`] reaches
/// [`Reached::Absent`].
///
/// # Errors
///
/// A [`Refusal::refused`] `malformed runbook index: docs/runbooks/failover/README.md is no file in its
/// own spelling` for [`Reached::Other`], the [`Refusal::fault`] of [`open_beneath`] where the opened file's
/// status cannot be read, each refusal of [`read_open`] with the subject `runbook README`
/// and `limit`, and `malformed runbook index: docs/runbooks/failover/README.md is no UTF-8 text: the
/// bytes are not UTF-8 from byte <offset>` for bytes that do not decode.
pub fn readme_text(root: &Path, limit: u64) -> Result<Option<String>, Refusal> {
    readme_walked(root, limit, &open_beneath)
}

/// `readme_walked` reads as [`readme_text`] reads, with `walk` in place of [`open_beneath`].
fn readme_walked(root: &Path, limit: u64, walk: Walk<'_>) -> Result<Option<String>, Refusal> {
    let refused = |rest: Text| Refusal::refused(text!("malformed runbook index: ", README, rest));
    let (file, at) = match walk(root, &Text::from(README))? {
        Reached::Absent => return Ok(None),
        Reached::Other => return Err(refused(Text::from(" is no file in its own spelling"))),
        Reached::Opened(file, at) => (file, at),
    };
    let data = read_open(
        file,
        &at,
        Form::Path,
        &Text::from("runbook README"),
        Some(limit),
    )?;
    String::from_utf8(data)
        .map(Some)
        .map_err(|error| refused(text!(" is no UTF-8 text: ", reason(error.utf8_error()))))
}

fn reason(error: std::str::Utf8Error) -> String {
    format!("the bytes are not UTF-8 from byte {}", error.valid_up_to())
}

#[cfg(test)]
#[path = "reads_tests.rs"]
mod tests;
