//! [`install_digest`] names an install tree by the SHA-256 of a manifest, one line for each entry under
//! the root that [`walk`] lists and that `lstat` names no directory, each line ended by a line feed:
//! `link <target> <path>` for a symbolic link, whatever it names, `x <sha256> <path>` for a file with a
//! bit of 0o111 set and `- <sha256> <path>` for one with none, `<path>` relative to the root. The lines
//! stand in the order of their paths compared component by component, each component by code point with
//! a byte outside UTF-8 read as its surrogate, so `a/b` stands ahead of `a-b`. A space or a line feed in
//! a name or a link target reads as a field or line boundary of the manifest, so two trees can share a
//! manifest and its digest. [`walk`] trusts the root its caller names. A digest describes the tree
//! only while the tree, its root's resolution and the working directory stay unchanged for the whole
//! call, by every thread and process: `O_NOFOLLOW` guards the last component of each open, and the walk
//! stops at each entry its `lstat` named a link.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use sha2::{Digest, Sha256};

use crate::fixtures::close;
use crate::genmc::refusal::{Error, tool_failure};
use crate::genmc::sources::walk;
use crate::json::Value;
use crate::measure::sha256::is_hex;
use crate::ownership::PathError;
use crate::python;
use crate::text::Text;

/// The most threads that hash files at once, the calling thread among them.
pub(crate) const HASHERS: usize = 8;

const BLOCK: usize = 1 << 16;

/// `sha256` digests an install tree's manifest; `files` counts the manifest's `x` and `-` lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallDigest {
    sha256: String,
    files: usize,
}

impl InstallDigest {
    /// The manifest's SHA-256 as 64 lowercase hexadecimal digits.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn files(&self) -> usize {
        self.files
    }
}

#[derive(Debug)]
pub enum DigestError {
    /// The error [`walk`] returns for a listing under the root; `root` is the walked root, also where
    /// the failing listing stands below it.
    Walk { root: PathBuf, error: io::Error },
    /// The lookup of the root or of an entry, the link read, the open, the read or the close of the
    /// entry at the error's path failed, or that entry's lookup named a FIFO, a socket or a device, which
    /// `install_digest` refuses with `ENXIO` before any open.
    Entry(PathError),
    /// The manifest line of the entry at `path` holds a name or a link target outside UTF-8.
    NameNotUtf8 { path: PathBuf },
}

impl fmt::Display for DigestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Walk { root, error } => {
                write!(f, "walking {}: {error}", Text::from_os(root.as_os_str()))
            }
            Self::Entry(error) => error.fmt(f),
            Self::NameNotUtf8 { path } => write!(
                f,
                "the manifest line of {} is not UTF-8",
                Text::from_os(path.as_os_str())
            ),
        }
    }
}

impl std::error::Error for DigestError {}

/// What an entry of the walk adds to the manifest: a link with its target, or a file, `regular` where
/// `lstat` names a regular file.
enum Listed {
    Link(PathBuf),
    File { regular: bool },
}

fn entry(path: &Path, error: io::Error) -> DigestError {
    DigestError::Entry(PathError::new(path, error))
}

fn utf8(path: &Path, part: &Path) -> Result<(), DigestError> {
    std::str::from_utf8(part.as_os_str().as_bytes())
        .map(drop)
        .map_err(|_| DigestError::NameNotUtf8 {
            path: path.to_path_buf(),
        })
}

fn opened(path: &Path, flags: libc::c_int) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(flags | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open(path)
}

fn hashed_file(path: &Path, regular: bool, block: &mut [u8]) -> io::Result<(bool, String)> {
    hashed_through(path, regular, block, |flags| opened(path, flags), close)
}

/// `hashed_through` returns `ENXIO` for an entry whose `lstat` named a FIFO, a socket or a device, ahead
/// of any open. It opens a regular file through `open` with `O_NONBLOCK`. Where that open fails with
/// `EWOULDBLOCK`, as under another process's write lease, and the entry's `lstat` still names a regular
/// file, `hashed_through` calls `open(0)`, which waits until the holder releases or downgrades the
/// lease or the kernel breaks it; with `fs.lease-break-time` at 0 or below the kernel sets no deadline,
/// and the wait lasts until the holder acts. Where `lstat` names another kind, the entry gives `ENXIO`
/// unopened. A FIFO renamed over the entry between that `lstat` and `open(0)` makes the open wait for a
/// writer. `fstat` of the opened
/// descriptor decides: another kind of file gives `ENXIO`; for a regular file, the result is whether
/// any execute bit is set and the hex SHA-256 digest of the bytes read from that descriptor. `close`
/// then closes the descriptor, and its error takes the place of the result.
fn hashed_through<O, C>(
    path: &Path,
    regular: bool,
    block: &mut [u8],
    open: O,
    close: C,
) -> io::Result<(bool, String)>
where
    O: Fn(libc::c_int) -> io::Result<File>,
    C: FnOnce(File) -> io::Result<()>,
{
    let special = || io::Error::from_raw_os_error(libc::ENXIO);
    if !regular {
        return Err(special());
    }
    let mut file = match open(libc::O_NONBLOCK) {
        Err(error) if error.raw_os_error() == Some(libc::EWOULDBLOCK) => {
            match fs::symlink_metadata(path) {
                Ok(status) if status.file_type().is_file() => open(0)?,
                Ok(_) => return Err(special()),
                Err(_) => return Err(error),
            }
        }
        opened => opened?,
    };
    let hashed = digested(&mut file, block);
    close(file)?;
    hashed
}

fn digested(file: &mut File, block: &mut [u8]) -> io::Result<(bool, String)> {
    let status = file.metadata()?;
    if !status.is_file() {
        return Err(io::Error::from_raw_os_error(libc::ENXIO));
    }
    let mut digest = Sha256::new();
    loop {
        match file.read(block) {
            Ok(0) => break,
            Ok(count) => digest.update(&block[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok((status.mode() & 0o111 != 0, python::hex(&digest.finalize())))
}

/// `hashed` returns `hash`'s result for each of `files` in their order, or the error of the first file
/// in that order whose `hash` fails. Each thread takes the next index from one counter. A failure moves
/// the counter past the last index, so the indices taken form a prefix of `files` holding the failing
/// index and every index below it. A helper thread that fails to start leaves its share to the others,
/// the calling thread among them.
fn hashed<H>(files: &[(&Path, bool)], hash: H) -> Result<Vec<(bool, String)>, DigestError>
where
    H: Fn(&Path, bool, &mut [u8]) -> io::Result<(bool, String)> + Sync,
{
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        let mut block = vec![0; BLOCK];
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(&(path, regular)) = files.get(at) else {
                return done;
            };
            let result = hash(path, regular, &mut block);
            if result.is_err() {
                next.store(files.len(), Ordering::Relaxed);
            }
            done.push((at, result));
        }
    };
    let done = thread::scope(|scope| {
        let helpers: Vec<_> = (1..HASHERS.min(files.len()))
            .filter_map(|_| thread::Builder::new().spawn_scoped(scope, work).ok())
            .collect();
        let mut done = work();
        for helper in helpers {
            done.extend(
                helper
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            );
        }
        done
    });
    in_order(files, done)
}

/// `in_order` returns the results of `done` in the order of their indices into `files`, or the error of
/// the lowest index whose result is an error, under the path of `files` at that index.
fn in_order(
    files: &[(&Path, bool)],
    mut done: Vec<(usize, io::Result<(bool, String)>)>,
) -> Result<Vec<(bool, String)>, DigestError> {
    done.sort_unstable_by_key(|&(at, _)| at);
    done.into_iter()
        .map(|(at, result)| result.map_err(|error| entry(files[at].0, error)))
        .collect()
}

/// `walked` maps the error [`walk`] gives for a failed lookup of its root, which wraps a [`PathError`],
/// to [`DigestError::Entry`], and every other error to [`DigestError::Walk`].
fn walked(root: &Path, error: io::Error) -> DigestError {
    match error.downcast::<PathError>() {
        Ok(error) => DigestError::Entry(error),
        Err(error) => DigestError::Walk {
            root: root.to_path_buf(),
            error,
        },
    }
}

/// `decoded` maps each component of `path` through [`Text::from_os`], which reads a byte outside UTF-8
/// as U+DC00 plus the byte, so the keys compare by code point.
fn decoded(path: &Path) -> Vec<Text> {
    path.components()
        .map(|part| Text::from_os(part.as_os_str()))
        .collect()
}

/// The root `install_digest` walks and strips from each entry's path: `.` for the empty path, as
/// Python's `Path("")` reads it, and `root` as spelled otherwise.
fn spelled_root(root: &Path) -> &Path {
    if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    }
}

fn below<'a>(path: &'a Path, root: &Path) -> &'a Path {
    path.strip_prefix(root)
        .expect("walk joins each name to the path of its directory, which starts at root")
}

pub(crate) fn listed_whole(root: &Path) -> Result<(), DigestError> {
    let mut pending = vec![spelled_root(root).to_path_buf()];
    while let Some(directory) = pending.pop() {
        let failed = |error| entry(&directory, error);
        for found in fs::read_dir(&directory).map_err(failed)? {
            let found = found.map_err(failed)?;
            if found.file_type().map_err(failed)?.is_dir() {
                pending.push(found.path());
            }
        }
    }
    Ok(())
}

/// `install_digest` sorts the entries [`walk`] lists under `root`, reads each link's target and each
/// file's hash, and digests the manifest. The empty path names the working directory, as Python's
/// `Path("")` reads it. A `root` that is no directory gives the digest of the empty
/// text and the count 0. The digest describes the tree while the tree, the resolution of `root` and,
/// for a relative `root`, the working directory stay unchanged by every thread and process for the
/// whole call, since each open guards only the last component of its path.
///
/// Each file's first open passes `O_NONBLOCK`. On Linux, an open that conflicts with another process's
/// write lease makes the kernel notify the lease holder; where that open fails with `EWOULDBLOCK`,
/// `install_digest` opens it once more where `lstat` still names a regular file, and that open waits
/// until the holder releases or downgrades the lease or the kernel breaks it, which
/// `fs.lease-break-time` bounds where it is positive (45 seconds by default); at 0 or below the kernel
/// sets no deadline, and the wait lasts until the holder acts. The call returns once every hashing
/// thread has returned.
///
/// # Errors
///
/// `install_digest` returns [`DigestError::Entry`] for a failed lookup of `root` and
/// [`DigestError::Walk`], naming `root`, for another error of [`walk`], a failed listing below the root
/// among them. It then looks up every entry and reads every link in sorted order, returning the first
/// failure. It then hashes the files concurrently and returns the first hashing error in sorted file
/// order. If hashing succeeds, it returns [`DigestError::NameNotUtf8`] for the first line outside UTF-8.
pub fn install_digest(root: &Path) -> Result<InstallDigest, DigestError> {
    let root = spelled_root(root);
    let mut paths = walk(root).map_err(|error| walked(root, error))?;
    // UTF-8 bytes order as their code points, so `Path`'s order of components is the decoded order.
    if paths
        .iter()
        .all(|path| std::str::from_utf8(below(path, root).as_os_str().as_bytes()).is_ok())
    {
        paths.sort();
    } else {
        paths.sort_by_cached_key(|path| decoded(below(path, root)));
    }
    let mut entries = Vec::with_capacity(paths.len());
    for path in paths {
        let found = fs::symlink_metadata(&path).map_err(|error| entry(&path, error))?;
        let kind = found.file_type();
        if kind.is_symlink() {
            let target = fs::read_link(&path).map_err(|error| entry(&path, error))?;
            entries.push((path, Listed::Link(target)));
        } else if !kind.is_dir() {
            let regular = kind.is_file();
            entries.push((path, Listed::File { regular }));
        }
    }
    let files: Vec<(&Path, bool)> = entries
        .iter()
        .filter_map(|(path, listed)| match listed {
            Listed::File { regular } => Some((path.as_path(), *regular)),
            Listed::Link(_) => None,
        })
        .collect();
    let mut hashes = hashed(&files, hashed_file)?.into_iter();
    let mut manifest = Sha256::new();
    for (path, listed) in &entries {
        let relative = below(path, root);
        match listed {
            Listed::Link(target) => {
                utf8(path, target)?;
                manifest.update(b"link ");
                manifest.update(target.as_os_str().as_bytes());
            }
            Listed::File { .. } => {
                let (executable, sha256) = hashes.next().expect("hashed gives one result a file");
                manifest.update(if executable { b"x " } else { b"- " });
                manifest.update(sha256.as_bytes());
            }
        }
        utf8(path, relative)?;
        manifest.update(b" ");
        manifest.update(relative.as_os_str().as_bytes());
        manifest.update(b"\n");
    }
    Ok(InstallDigest {
        sha256: python::hex(&manifest.finalize()),
        files: files.len(),
    })
}

/// `digest_member` gives back `value`, which `holder` names: the digest of an install tree or of an archive
/// that a declaration or a record holds.
///
/// # Errors
///
/// `digest_member` refuses a value other than a text of 64 lowercase hexadecimal digits as a tool failure.
/// Two values of that kind, such as a `null` on each side, would compare as equal and name no tree.
pub(crate) fn digest_member<'v>(holder: &str, value: &'v Value) -> Result<&'v Value, Error> {
    match value {
        Value::String(text) if text.to_str().is_some_and(is_hex) => Ok(value),
        _ => Err(tool_failure(format!(
            "{holder} is {}, not 64 lowercase hexadecimal digits",
            python::repr(value)
        ))),
    }
}

#[cfg(test)]
#[path = "install_digest_tests.rs"]
pub(crate) mod tests;
