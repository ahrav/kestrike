//! The digest of each judge's production sources, which the build script computes over the files of
//! `src/<judge>/` and compiles in.
//!
//! A digest is the SHA-256, in lowercase hexadecimal, of one line per hashed file in ascending byte order
//! of the paths: the file's SHA-256, two spaces, the path `src/<judge>/<file>` and a line feed. In the
//! package's directory `LC_ALL=C sha256sum <the paths of files(judge)> | sha256sum` prints it, followed
//! by two spaces and `-`.
//!
//! [`digest`] is the digest of the tree the binary was built from. [`tree_digest`] computes the same
//! digest from the files of a tree it is given, so a reader of a receipt compares the digest the receipt
//! names with the tree it judges.

use std::fmt;
use std::fs;
use std::io::{self, Read as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::python::hex;

include!(concat!(env!("OUT_DIR"), "/judges.rs"));

/// The package's directory below a repository's top level; the hashed paths are relative to it.
pub const PACKAGE: &str = "crates/kestrike-tools";

/// The judges' names, in ascending order of their bytes.
pub const NAMES: [&str; 10] = {
    let mut names = [""; JUDGES.len()];
    let mut at = 0;
    while at < names.len() {
        names[at] = JUDGES[at].0;
        at += 1;
    }
    names
};

/// `digest` gives the judge's digest, 64 lowercase hexadecimal digits, or `None` for a name outside
/// [`NAMES`].
pub fn digest(judge: &str) -> Option<&'static str> {
    entry(judge).map(|(_, digest, _)| *digest)
}

/// `files` gives the judge's hashed paths, relative to the package's directory, in the order of the
/// digest's lines, or `None` for a name outside [`NAMES`].
pub fn files(judge: &str) -> Option<&'static [&'static str]> {
    entry(judge).map(|(_, _, files)| *files)
}

/// The files of the judges' directories that test code alone reads and that the build script's name rule
/// would hash, which the build script leaves out by this list.
pub const TEST_ONLY: &[&str] = TEST_ONLY_PATHS;

fn entry(judge: &str) -> Option<&'static (&'static str, &'static str, &'static [&'static str])> {
    JUDGES.iter().find(|(name, _, _)| *name == judge)
}

/// Why [`tree_digest`] gives no digest.
#[derive(Debug)]
pub enum TreeError {
    /// The name is outside [`NAMES`].
    Name,
    /// A status call, a listing, an open or a read of `path` failed with `error`.
    Io { path: PathBuf, error: io::Error },
    /// The build script stops at `path` for `reason`, so no build has a digest of this tree.
    Entry { path: PathBuf, reason: &'static str },
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name => f.write_str("the name is no judge's"),
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
            Self::Entry { path, reason } => write!(f, "{}: {reason}", path.display()),
        }
    }
}

impl std::error::Error for TreeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { error, .. } => Some(error),
            Self::Name | Self::Entry { .. } => None,
        }
    }
}

const LINKED: &str = "a directory above a hashed file is a link or another entry";
const SPECIAL: &str = "the entry of a judge's directory is neither a regular file nor a directory";
const SPELLED: &str = "a hashed path is UTF-8 and holds no backslash, line feed or carriage return and \
                       no trailing whitespace";
const EMPTY: &str = "the judge's directory holds no hashed file";
const IRREGULAR: &str = "the hashed file is no regular file";

/// `tree_digest` computes the judge's digest from the files under `root`, the top level of a
/// repository's tree. The result equals what [`digest`] returns in a build of that tree.
///
/// The hashed files are those the build script takes. Under `PACKAGE/src/<judge>/` it takes each
/// regular file at every depth whose name ends in `.rs` or `.json`, apart from the test files its name
/// rule and [`TEST_ONLY`] exclude, plus the listed production files the name rule excludes. It skips
/// names beginning with `.`. It also takes each path of [`files`] that lies outside the judge's
/// directory, read from `root`. The function reads the tree's files and the lists this binary was built
/// with; the lists stand in the build script, which is itself a hashed file of each judge that hashes
/// files outside its directory.
///
/// # Errors
///
/// A name outside [`NAMES`] yields [`TreeError::Name`]. During the walk of the judge's directory,
/// `tree_digest` skips a listed entry whose status call returns `NotFound`. Every other failed status
/// call, listing, open or read yields [`TreeError::Io`]; a path of [`files`] outside the judge's
/// directory that the tree lacks fails at its open. [`TreeError::Entry`] names a condition at which the
/// build script stops: a symbolic link or other non-directory entry among the components of `PACKAGE`
/// or the directories above a hashed file, an entry of the judge's directory that is neither a regular
/// file nor a directory, a hashed path with invalid UTF-8, a backslash, a line feed, a carriage return
/// or trailing whitespace, a hashed file that is not regular, or a judge's directory with no hashed
/// file.
pub fn tree_digest(judge: &str, root: &Path) -> Result<String, TreeError> {
    let (_, _, built) = entry(judge).ok_or(TreeError::Name)?;
    let home = format!("src/{judge}");
    let package = root.join(PACKAGE);
    held(root, &Path::new(PACKAGE).join(&home))?;
    let mut hashed = Vec::new();
    let mut directories = vec![PathBuf::from(&home)];
    while let Some(directory) = directories.pop() {
        let at = package.join(&directory);
        let failed = |error| TreeError::Io {
            path: at.clone(),
            error,
        };
        for listed in fs::read_dir(&at).map_err(failed)? {
            let name = listed.map_err(failed)?.file_name();
            let bytes = name.as_encoded_bytes();
            if bytes.starts_with(b".") {
                continue;
            }
            let path = directory.join(&name);
            let kind = match fs::symlink_metadata(package.join(&path)) {
                Ok(metadata) => metadata.file_type(),
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(TreeError::Io {
                        path: package.join(&path),
                        error,
                    });
                }
            };
            if kind.is_dir() {
                directories.push(path);
                continue;
            }
            if !kind.is_file() {
                return Err(refused(&package, &path, SPECIAL));
            }
            let named = path.to_str();
            let on = |list: &[&str]| named.is_some_and(|named| list.contains(&named));
            let by_name =
                (bytes.ends_with(b".rs") || bytes.ends_with(b".json")) && !test_named(bytes);
            if !(on(PRODUCTION_PATHS) || (by_name && !on(TEST_ONLY_PATHS))) {
                continue;
            }
            match named {
                Some(named) if !named.contains(['\\', '\n', '\r']) && named.trim_end() == named => {
                    hashed.push(named.to_owned());
                }
                _ => return Err(refused(&package, &path, SPELLED)),
            }
        }
    }
    if hashed.is_empty() {
        return Err(refused(&package, Path::new(&home), EMPTY));
    }
    let inside = format!("{home}/");
    for path in built.iter().filter(|path| !path.starts_with(&inside)) {
        if let Some(above) = Path::new(path)
            .parent()
            .filter(|above| *above != Path::new(""))
        {
            held(root, &Path::new(PACKAGE).join(above))?;
        }
        hashed.push((*path).to_owned());
    }
    hashed.sort_unstable();
    let mut lines = String::new();
    for path in &hashed {
        lines.push_str(&format!("{}  {path}\n", file_sha256(&package.join(path))?));
    }
    Ok(hex(&Sha256::digest(lines.as_bytes())))
}

fn refused(package: &Path, path: &Path, reason: &'static str) -> TreeError {
    TreeError::Entry {
        path: package.join(path),
        reason,
    }
}

/// `test_named` applies the build script's rule for the name of a test file.
fn test_named(name: &[u8]) -> bool {
    [b"_tests.rs".as_slice(), b"_support.rs", b"_recorded.json"]
        .iter()
        .any(|ending| name.ends_with(ending))
        || (name.starts_with(b"recorded") && name.ends_with(b".json"))
}

/// `held` passes where each component of `below`, a relative path of ordinary components, is a
/// directory under `root`. A symbolic link or another entry at a component yields [`TreeError::Entry`].
fn held(root: &Path, below: &Path) -> Result<(), TreeError> {
    let mut at = root.to_owned();
    for component in below {
        at.push(component);
        match fs::symlink_metadata(&at) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(TreeError::Entry {
                    path: at,
                    reason: LINKED,
                });
            }
            Err(error) => return Err(TreeError::Io { path: at, error }),
        }
    }
    Ok(())
}

/// `file_sha256` opens `path` once, and the open fails on a symbolic link at the last component. It
/// requires the opened file to be regular and hashes what it reads from that descriptor.
fn file_sha256(path: &Path) -> Result<String, TreeError> {
    let failed = |error| TreeError::Io {
        path: path.to_owned(),
        error,
    };
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(failed)?;
    if !file.metadata().map_err(failed)?.is_file() {
        return Err(TreeError::Entry {
            path: path.to_owned(),
            reason: IRREGULAR,
        });
    }
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(hex(&hasher.finalize())),
            Ok(read) => hasher.update(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(failed(error)),
        }
    }
}
