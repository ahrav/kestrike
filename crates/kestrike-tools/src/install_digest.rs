//! [`install_digest`] names an install tree by the SHA-256 of a manifest, one line for each entry under
//! the root that [`walk`] lists and that `lstat` names no directory, each line ended by a line feed:
//! `link <target> <path>` for a symbolic link, whatever it names, `x <sha256> <path>` for a file with a
//! bit of 0o111 set and `- <sha256> <path>` for one with none, `<path>` relative to the root. The lines
//! stand in the order of `Path`'s `Ord`, which compares component by component, so `a/b` stands ahead
//! of `a-b`. [`walk`] trusts the root its caller names.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use sha2::{Digest, Sha256};

use crate::genmc::sources::walk;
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
    /// The error [`walk`] returns for the listing under the root.
    Walk { root: PathBuf, error: io::Error },
    /// The lookup, the link read, the open or the read of the entry at `path` failed, or the entry is a
    /// FIFO, a socket or a device, which `install_digest` refuses with `ENXIO` before any open.
    Entry { path: PathBuf, error: io::Error },
    /// The manifest line of the entry at `path` holds a name or a link target outside UTF-8.
    NameNotUtf8 { path: PathBuf },
}

impl fmt::Display for DigestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Walk { root, error } => {
                write!(f, "walking {}: {error}", Text::from_os(root.as_os_str()))
            }
            Self::Entry { path, error } => {
                write!(f, "{}: {error}", Text::from_os(path.as_os_str()))
            }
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
    DigestError::Entry {
        path: path.to_path_buf(),
        error,
    }
}

fn utf8(path: &Path, part: &Path) -> Result<(), DigestError> {
    std::str::from_utf8(part.as_os_str().as_bytes())
        .map(drop)
        .map_err(|_| DigestError::NameNotUtf8 {
            path: path.to_path_buf(),
        })
}

/// `hashed_file` returns `ENXIO` for an entry whose `lstat` named a FIFO, a socket or a device, ahead of
/// any open. It opens a regular file once with `O_NOFOLLOW`, `O_NONBLOCK` and `O_NOCTTY`, returns `ENXIO`
/// where `fstat` of that descriptor names another kind of file, and takes the executable bit and the
/// bytes from the same descriptor.
fn hashed_file(path: &Path, regular: bool, block: &mut [u8]) -> io::Result<(bool, String)> {
    let special = || io::Error::from_raw_os_error(libc::ENXIO);
    if !regular {
        return Err(special());
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    let status = file.metadata()?;
    if !status.is_file() {
        return Err(special());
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

type Hashed = io::Result<(bool, String)>;

/// `hashed` returns [`hashed_file`]'s result for each of `files` at that file's index. Each thread takes
/// the next index from one counter, so [`hashed_file`] runs once for each index. A helper thread that
/// fails to start leaves its share to the others, the calling thread among them.
fn hashed(files: &[(&Path, bool)]) -> Vec<Hashed> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        let mut block = vec![0; BLOCK];
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(&(path, regular)) = files.get(at) else {
                return done;
            };
            done.push((at, hashed_file(path, regular, &mut block)));
        }
    };
    thread::scope(|scope| {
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
        done.sort_unstable_by_key(|&(at, _)| at);
        done.into_iter().map(|(_, result)| result).collect()
    })
}

/// `install_digest` sorts the entries [`walk`] lists under `root`, reads each link's target and each
/// file's hash, and digests the manifest. A `root` that is no directory gives the digest of the empty
/// text and the count 0, and the empty path names the working directory, as Python's `Path("")` does.
///
/// # Errors
///
/// `install_digest` returns [`DigestError::Walk`] where [`walk`] fails. It then looks up every entry and
/// reads every link in sorted order, returning the first failure, then hashes every file and returns
/// the first failure in sorted order, and last returns [`DigestError::NameNotUtf8`] for the first line
/// outside UTF-8.
pub fn install_digest(root: &Path) -> Result<InstallDigest, DigestError> {
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let mut paths = walk(root).map_err(|error| DigestError::Walk {
        root: root.to_path_buf(),
        error,
    })?;
    paths.sort();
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
    let mut hashes = Vec::with_capacity(files.len());
    for (result, &(path, _)) in hashed(&files).into_iter().zip(&files) {
        hashes.push(result.map_err(|error| entry(path, error))?);
    }
    let mut hashes = hashes.into_iter();
    let mut manifest = Vec::new();
    for (path, listed) in &entries {
        let relative = path
            .strip_prefix(root)
            .expect("walk joins each name to the path of its directory, which starts at root");
        match listed {
            Listed::Link(target) => {
                utf8(path, target)?;
                manifest.extend_from_slice(b"link ");
                manifest.extend_from_slice(target.as_os_str().as_bytes());
            }
            Listed::File { .. } => {
                let (executable, sha256) = hashes.next().expect("hashed gives one result a file");
                manifest.push(if executable { b'x' } else { b'-' });
                manifest.push(b' ');
                manifest.extend_from_slice(sha256.as_bytes());
            }
        }
        utf8(path, relative)?;
        manifest.push(b' ');
        manifest.extend_from_slice(relative.as_os_str().as_bytes());
        manifest.push(b'\n');
    }
    Ok(InstallDigest {
        sha256: python::hexdigest(&manifest),
        files: files.len(),
    })
}

#[cfg(test)]
#[path = "install_digest_tests.rs"]
pub(crate) mod tests;
