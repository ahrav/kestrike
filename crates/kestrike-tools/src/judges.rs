//! The digest of each judge's production sources, which the build script computes over the files of
//! `src/<judge>/` and compiles in. For a judge of [`SHARING`] the digest also covers the directories
//! and the files that [`shared`] gives and the build inputs that [`inputs`] gives.
//!
//! A digest is the SHA-256, in lowercase hexadecimal, of one line per hashed file in ascending byte order
//! of the paths: the file's SHA-256, two spaces, the file's path relative to the package's directory and
//! a line feed. The path of a build input begins with `../../`, which leads from the package's directory
//! to the repository's top; [`below_top`] gives each hashed path from that top. In the
//! package's directory `LC_ALL=C sha256sum <the paths of files(judge)> | sha256sum` prints it, followed
//! by two spaces and `-`.
//!
//! [`digest`] is the digest of the tree the binary was built from. [`tree_digest`] computes the same
//! digest from the files of a tree it is given, so a reader of a receipt compares the digest the receipt
//! names with the tree it judges. [`listed_files`] applies the build script's selection to the listing
//! of a tree, so a reader of a commit takes the hashed files from that commit's own entries.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::python::hex;

include!(concat!(env!("OUT_DIR"), "/judges.rs"));

/// The package's directory below a repository's top level; the hashed paths are relative to it.
pub const PACKAGE: &str = "crates/kestrike-tools";

/// The judges' names, in ascending order of their bytes.
pub const NAMES: [&str; JUDGES.len()] = {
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

/// The judges of the chaos tools. The digest of each covers, beside its own directory, the directories
/// and the files [`shared`] gives, the modules of this package that a chaos tool's verdict runs through
/// with the crate's root and the package's manifest, and the build inputs [`inputs`] gives.
pub const SHARING: &[&str] = SHARING_JUDGES;

/// `shared` gives the directories and the files of the package outside `src/<judge>/` that the judge's
/// digest covers, relative to the package's directory: both empty for a judge outside [`SHARING`], and
/// `None` for a name outside [`NAMES`]. The build script hashes a directory's files by the rule of the
/// judge's own directory and each file as it stands. [`inputs`] gives the build inputs above the
/// package, and [`files`] the whole ordered list.
pub fn shared(judge: &str) -> Option<(Vec<&'static str>, &'static [&'static str])> {
    entry(judge)?;
    if !SHARING.contains(&judge) {
        return Some((Vec::new(), &[]));
    }
    let own = format!("src/{judge}");
    let directories = SHARED_DIRECTORIES
        .iter()
        .copied()
        .filter(|directory| *directory != own)
        .collect();
    Some((directories, SHARED_FILES))
}

/// The path from the package's directory to the repository's top, which begins each path of
/// [`inputs`].
const ABOVE: &str = "../../";

/// `inputs` gives the build inputs above the package's directory that the judge's digest covers:
/// Cargo's configuration file, the workflow that pins the toolchain of `scripts/tool.sh`, the lock
/// file, the workspace's manifest and the launcher for a judge of [`SHARING`], none for another judge,
/// and `None` for a name outside [`NAMES`]. Each path is relative to the package's directory and begins
/// with `../../`. The build script hashes each file as it stands.
pub fn inputs(judge: &str) -> Option<&'static [&'static str]> {
    entry(judge)?;
    Some(if SHARING.contains(&judge) {
        SHARED_INPUTS
    } else {
        &[]
    })
}

/// `absent` gives the paths at which the build script stops on an entry of any kind for a judge of
/// [`SHARING`]: `../../.cargo/config`, which Cargo reads in place of the hashed
/// `.cargo/config.toml`. It gives none for another judge and `None` for a name outside [`NAMES`].
/// Each path is relative to the package's directory, and [`below_top`] gives it below the
/// repository's top.
pub fn absent(judge: &str) -> Option<&'static [&'static str]> {
    entry(judge)?;
    Some(if SHARING.contains(&judge) {
        SHARED_ABSENT
    } else {
        &[]
    })
}

/// `below_top` gives `path`, a hashed path relative to the package's directory, as the path of the same
/// file below the repository's top: the rest of a path of [`inputs`] or [`absent`] behind its `../../`, and
/// [`PACKAGE`], a slash and the path for every other.
pub fn below_top(path: &str) -> String {
    match path.strip_prefix(ABOVE) {
        Some(below) => below.to_owned(),
        None => format!("{PACKAGE}/{path}"),
    }
}

fn entry(judge: &str) -> Option<&'static (&'static str, &'static str, &'static [&'static str])> {
    JUDGES.iter().find(|(name, _, _)| *name == judge)
}

/// Why [`tree_digest`] or [`listed_files`] gives no result. An `Entry` path of [`tree_digest`]
/// starts with the `root` it was given; an `Entry` or `Io` path of [`listed_files`] starts at the
/// repository's top.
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

impl TreeError {
    /// `unhashed` holds where the judge's directory holds no hashed file.
    pub fn unhashed(&self) -> bool {
        matches!(self, Self::Entry { reason, .. } if *reason == EMPTY)
    }
}

const LINKED: &str = "a directory above a hashed file is a link or another entry";
const SPECIAL: &str = "the entry of a judge's directory is neither a regular file nor a directory";
const SPELLED: &str = "a hashed path is UTF-8 and holds no backslash, line feed or carriage return and \
                       no trailing whitespace";
const EMPTY: &str = "the judge's directory holds no hashed file";
const IRREGULAR: &str = "the hashed file is no regular file";
const REPLACED: &str = "Cargo reads this entry in place of a file the chaos judges hash";

/// `tree_digest` computes the judge's digest from the files under `root`, the top level of a
/// repository's tree. The result equals what [`digest`] returns in a build of that tree when the
/// tree's build script holds the lists this binary was built with. For a judge of [`SHARING`] a tree
/// with another build script gives another digest, since the script is a hashed file.
///
/// The hashed files are those the build script takes. Under `PACKAGE/src/<judge>/` and under each
/// directory of [`shared`] it takes each regular file at every depth whose name ends in `.rs` or
/// `.json` if `test_named` returns `false` and [`TEST_ONLY`] omits the path, plus each walked regular
/// file on the build script's list `PRODUCTION`, whatever its name. The walk skips names beginning with
/// `.`. The build script also hashes each file of [`shared`] and each build input of [`inputs`], which
/// `tree_digest` reads below `root` at the path [`below_top`] gives. The function reads the tree's
/// files and the lists this binary was built with; the lists stand in the build script, which is itself
/// a shared file of each judge of [`SHARING`].
///
/// # Errors
///
/// A name outside [`NAMES`] yields [`TreeError::Name`]. During the walk of a directory,
/// `tree_digest` skips a listed entry whose status call returns `NotFound`. Every other failed status
/// call, listing, open or read yields [`TreeError::Io`]. An absent directory above a shared file or
/// a build input fails at that directory's status call, and an absent file under its directories
/// fails at its open. The open follows no link at the file's own name, so a symbolic link at the path
/// of a shared file or a build input fails there with `ELOOP`. [`TreeError::Entry`] names a condition at which the build script stops: a symbolic link
/// or other non-directory entry among the components of `PACKAGE` or the directories above a hashed
/// file, an entry whose name does not begin with `.` and whose type is neither a regular file nor a
/// directory, a hashed path with invalid UTF-8, a backslash, a line feed, a carriage return or trailing
/// whitespace, a hashed file that opens as something other than a regular file, a judge's directory
/// with no hashed file, or, for a judge of [`SHARING`], an entry of any kind at `.cargo/config` below
/// `root`, which Cargo reads in place of the hashed `.cargo/config.toml`.
pub fn tree_digest(judge: &str, root: &Path) -> Result<String, TreeError> {
    tree_digest_read(judge, root, false)
}

/// `tree_digest_reserving` is [`tree_digest`] for the chaos judge tool: it reserves
/// [`READ_BYTES`] bytes at once ahead of each hashed file's first read, as the frozen judges'
/// `read_regular` asks its whole bound, and hashes a longer file in reads of that size.
///
/// # Errors
///
/// `tree_digest_reserving` returns the errors of [`tree_digest`]. A refused reservation is a
/// [`TreeError::Io`] of kind `OutOfMemory` without a system error number.
pub fn tree_digest_reserving(judge: &str, root: &Path) -> Result<String, TreeError> {
    tree_digest_read(judge, root, true)
}

fn tree_digest_read(judge: &str, root: &Path, reserving: bool) -> Result<String, TreeError> {
    let (shared_directories, shared_files) = shared(judge).ok_or(TreeError::Name)?;
    let inputs = inputs(judge).ok_or(TreeError::Name)?;
    let home = format!("src/{judge}");
    let package = root.join(PACKAGE);
    let mut hashed = Vec::new();
    let mut directories = Vec::new();
    for directory in [home.as_str()].into_iter().chain(shared_directories) {
        held(root, &Path::new(PACKAGE).join(directory))?;
        directories.push(PathBuf::from(directory));
    }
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
            if !selected(named, bytes) {
                continue;
            }
            match spelled(named) {
                Some(named) => hashed.push(named.to_owned()),
                None => return Err(refused(&package, &path, SPELLED)),
            }
        }
    }
    let inside = format!("{home}/");
    if !hashed.iter().any(|path: &String| path.starts_with(&inside)) {
        return Err(refused(&package, Path::new(&home), EMPTY));
    }
    for path in shared_files.iter().chain(inputs) {
        let below = below_top(path);
        if let Some(above) = Path::new(&below)
            .parent()
            .filter(|above| *above != Path::new(""))
        {
            held(root, above)?;
        }
        hashed.push((*path).to_owned());
    }
    for path in absent(judge).ok_or(TreeError::Name)? {
        let at = root.join(below_top(path));
        match fs::symlink_metadata(&at) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(TreeError::Io { path: at, error }),
            Ok(_) => {
                return Err(TreeError::Entry {
                    path: at,
                    reason: REPLACED,
                });
            }
        }
    }
    hashed.sort_unstable();
    let mut lines = String::new();
    for path in &hashed {
        let at = root.join(below_top(path));
        lines.push_str(&format!("{}  {path}\n", file_sha256(&at, reserving)?));
    }
    Ok(hex(&Sha256::digest(lines.as_bytes())))
}

/// `listed_files` returns the judge's hashed paths from `tree`, relative to the package's directory
/// and in the order of the digest's lines. `tree` holds every entry of a tree at or below the
/// package's directory that is no directory: its path relative to the package's directory, and
/// whether it is a regular file. The result names the files [`tree_digest`] hashes in a checkout of
/// that tree.
///
/// The selection is the build script's. Under `src/<judge>/` and under each directory of [`shared`]
/// it takes each regular file whose name ends in `.rs` or `.json` if `test_named` returns `false` and
/// [`TEST_ONLY`] omits the path, plus each file on the build script's list `PRODUCTION`. It passes
/// over an entry with a name beginning with `.` at or above it inside the directory. It names each
/// file of [`shared`], whether the listing holds it or not, and each build input of [`inputs`], which
/// stands above the package and so outside the listing: the caller reads an input's entry at the path
/// [`below_top`] gives. The
/// lists are those this binary was built with.
///
/// # Errors
///
/// A name outside [`NAMES`] yields [`TreeError::Name`]. [`TreeError::Entry`] names a condition at
/// which the build script stops, with the entry's path below the repository's top: an entry at the
/// path of a walked directory or of a directory above a hashed file, an entry of a
/// walked directory or a file of [`shared`] that is no regular file, a hashed path with invalid
/// UTF-8, a backslash, a line feed, a carriage return or trailing whitespace, and a judge's directory
/// with no hashed file, for which [`TreeError::unhashed`] holds. A directory of [`shared`] with no
/// entry in `tree` yields [`TreeError::Io`] with `NotFound`, as [`tree_digest`] gives for a
/// checkout that lacks the directory.
pub fn listed_files<'a>(
    judge: &str,
    tree: impl IntoIterator<Item = (&'a [u8], bool)>,
) -> Result<Vec<String>, TreeError> {
    let (shared_directories, shared_files) = shared(judge).ok_or(TreeError::Name)?;
    let inputs = inputs(judge).ok_or(TreeError::Name)?;
    let home = format!("src/{judge}/");
    let walked: Vec<String> = std::iter::once(home.clone())
        .chain(
            shared_directories
                .iter()
                .map(|directory| format!("{directory}/")),
        )
        .collect();
    let package = Path::new(PACKAGE);
    let mut hashed = Vec::new();
    let mut reached = vec![false; walked.len()];
    for (path, regular) in tree {
        let at = Path::new(OsStr::from_bytes(path));
        let above = |below: &str| {
            let rest = below.as_bytes().strip_prefix(path);
            rest.is_some_and(|rest| rest.starts_with(b"/"))
        };
        if walked.iter().any(|directory| above(directory))
            || shared_files.iter().any(|file| above(file))
        {
            return Err(refused(package, at, LINKED));
        }
        if shared_files.iter().any(|file| file.as_bytes() == path) {
            if !regular {
                return Err(refused(package, at, IRREGULAR));
            }
            continue;
        }
        let below = shared_files.iter().find(|file| {
            let rest = path.strip_prefix(file.as_bytes());
            rest.is_some_and(|rest| rest.starts_with(b"/"))
        });
        if let Some(file) = below {
            return Err(refused(package, Path::new(file), IRREGULAR));
        }
        let inside = walked
            .iter()
            .enumerate()
            .find_map(|(index, directory)| Some((index, path.strip_prefix(directory.as_bytes())?)));
        let Some((index, inside)) = inside else {
            continue;
        };
        reached[index] = true;
        let mut names = inside.split(|&byte| byte == b'/');
        if names.clone().any(|name| name.starts_with(b".")) {
            continue;
        }
        if !regular {
            return Err(refused(package, at, SPECIAL));
        }
        let name = names.next_back().unwrap_or(inside);
        let named = std::str::from_utf8(path).ok();
        if !selected(named, name) {
            continue;
        }
        match spelled(named) {
            Some(named) => hashed.push(named.to_owned()),
            None => return Err(refused(package, at, SPELLED)),
        }
    }
    if !hashed.iter().any(|path| path.starts_with(&home)) {
        return Err(refused(
            package,
            Path::new(home.trim_end_matches('/')),
            EMPTY,
        ));
    }
    if let Some(index) = reached.iter().position(|reached| !reached) {
        return Err(TreeError::Io {
            path: package.join(walked[index].trim_end_matches('/')),
            error: io::Error::from(io::ErrorKind::NotFound),
        });
    }
    hashed.extend(
        shared_files
            .iter()
            .chain(inputs)
            .map(|path| (*path).to_owned()),
    );
    hashed.sort_unstable();
    Ok(hashed)
}

fn refused(package: &Path, path: &Path, reason: &'static str) -> TreeError {
    TreeError::Entry {
        path: package.join(path),
        reason,
    }
}

/// `selected` applies the build script's selection to a regular file of a walked directory: `path`
/// is its path relative to the package's directory where that is UTF-8, and `name` its last
/// component. `selected` returns `true` for every match in `PRODUCTION_PATHS`. For other files, it
/// returns `true` when the name ends in `.rs` or `.json`, `test_named` returns `false` for it and
/// `TEST_ONLY_PATHS` omits the path.
fn selected(path: Option<&str>, name: &[u8]) -> bool {
    let on = |list: &[&str]| path.is_some_and(|path| list.contains(&path));
    let by_name = (name.ends_with(b".rs") || name.ends_with(b".json")) && !test_named(name);
    on(PRODUCTION_PATHS) || (by_name && !on(TEST_ONLY_PATHS))
}

fn spelled(path: Option<&str>) -> Option<&str> {
    path.filter(|path| !path.contains(['\\', '\n', '\r']) && path.trim_end() == *path)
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

/// The most bytes one read of a hashed file asks for under [`tree_digest_reserving`]: one more
/// than the bound the frozen chaos judges set for a judge file, `SOURCE_BYTES` of
/// `chaos/judges/core/common.py`.
const READ_BYTES: usize = (1 << 22) + 1;

/// `file_sha256` opens `path` once, and the open fails on a symbolic link at the last component. It
/// requires the opened file to be regular and hashes what it reads from that descriptor, in reads
/// of 64 KiB. With `reserving` it reserves [`READ_BYTES`] bytes at once ahead of the first read
/// and hashes a longer file in reads of that size; a refused reservation is a [`TreeError::Io`]
/// of kind `OutOfMemory` without a system error number.
fn file_sha256(path: &Path, reserving: bool) -> Result<String, TreeError> {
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
    let mut buffer = Vec::new();
    if reserving {
        buffer
            .try_reserve_exact(READ_BYTES)
            .map_err(|_| failed(io::ErrorKind::OutOfMemory.into()))?;
        let most = u64::try_from(READ_BYTES).unwrap_or(u64::MAX);
        loop {
            buffer.clear();
            match (&mut file).take(most).read_to_end(&mut buffer) {
                Ok(0) => return Ok(hex(&hasher.finalize())),
                Ok(_) => hasher.update(&buffer),
                Err(error) => return Err(failed(error)),
            }
        }
    }
    buffer.resize(1 << 16, 0);
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(hex(&hasher.finalize())),
            Ok(read) => hasher.update(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(failed(error)),
        }
    }
}
