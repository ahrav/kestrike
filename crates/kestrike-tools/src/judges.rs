//! The digest of each judge's production sources, which the build script computes over the files of
//! `src/<judge>/` and compiles in. For a judge of [`SHARING`] the digest also covers the directories
//! and the files that [`shared`] gives and the build inputs that [`inputs`] gives.
//!
//! A digest is the SHA-256, in lowercase hexadecimal, of one line per hashed file in ascending byte order
//! of the paths: the file's SHA-256, two spaces, the file's path relative to the package's directory and
//! a line feed. The path of a build input begins with `../../`, which leads from the package's directory
//! to the repository's top; [`below_top`] gives each hashed path from that top. The build script
//! hashes each file's bytes, with two exceptions that `projection::Input::of` names: the lock file's
//! closure of the tools package and the workflow's line that pins the launcher's toolchain. In the
//! package's directory `LC_ALL=C sha256sum <the paths of files(judge)> | sha256sum` prints the
//! digest of a judge outside [`SHARING`], followed by two spaces and `-`.
//!
//! [`digest`] is the digest of the tree the binary was built from. [`tree_digest`] computes the same
//! digest from the files of a tree it is given, so a reader of a receipt compares the digest the receipt
//! names with the tree it judges. [`listed_files`] applies the build script's selection to the listing
//! of a tree, so a reader of a commit takes the hashed files from that commit's own entries.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::chaos_contract::projection::Input;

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
    Some((beside(judge).collect(), SHARED_FILES))
}

/// `beside` gives the shared directories a judge of [`SHARING`] hashes beside its own, and none
/// for another judge. It allocates nothing.
fn beside(judge: &str) -> impl Iterator<Item = &'static str> + '_ {
    let sharing = SHARING.contains(&judge);
    SHARED_DIRECTORIES
        .iter()
        .copied()
        .filter(move |directory| sharing && directory.strip_prefix("src/") != Some(judge))
}

/// The path from the package's directory to the repository's top, which begins each path of
/// [`inputs`].
const ABOVE: &str = "../../";

/// `inputs` gives the build inputs above the package's directory that the judge's digest covers:
/// Cargo's configuration file, the workflow that pins the toolchain of `scripts/tool.sh`, the lock
/// file, the workspace's manifest and the launcher for a judge of [`SHARING`], none for another judge,
/// and `None` for a name outside [`NAMES`]. Each path is relative to the package's directory and begins
/// with `../../`. The build script hashes the lock file as the closure of the tools package, the
/// workflow as the launcher's pin line, and each other file as it stands.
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

/// `from_top` splits `path`, a hashed path relative to the package's directory, into the directory
/// below the repository's top that holds it and the path below that directory: empty and the rest
/// behind `../../` for a path of [`inputs`] or [`absent`], and [`PACKAGE`] and the path for every
/// other. It allocates nothing.
fn from_top(path: &str) -> (&'static str, &str) {
    match path.strip_prefix(ABOVE) {
        Some(below) => ("", below),
        None => (PACKAGE, path),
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
/// `tree_digest` reads below `root` at the path [`below_top`] gives. It reads the lock file and the
/// workflow whole and hashes the projection `projection::Input` gives of each. The function reads the tree's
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
/// with no hashed file, a lock file or a workflow that `projection::Input::sha256` refuses, or, for a
/// judge of [`SHARING`], an entry of any kind at `.cargo/config` below
/// `root`, which Cargo reads in place of the hashed `.cargo/config.toml`.
/// `tree_digest` reserves each buffer it holds fallibly: the digest's text, each path and name it
/// builds, each growth of the lists of walked directories and hashed paths, and each file's read
/// buffer. For the lock file and the workflow, `tree_digest` reserves the file length plus one
/// byte for the read buffer. A refused reservation yields a [`TreeError::Io`] of kind `OutOfMemory` without a
/// system error number: with the file's path for a read buffer, and with an empty path for every
/// other reservation. The standard library's listing, status, and open calls and the projection
/// reader's lists allocate independently of these reservations.
pub fn tree_digest(judge: &str, root: &Path) -> Result<String, TreeError> {
    tree_digest_read(judge, root, false)
}

/// `tree_digest_reserving` is [`tree_digest`] for the chaos judge tool: it reserves
/// [`READ_BYTES`] bytes at once ahead of each hashed file's first read, as the frozen judges'
/// `read_regular` asks its whole bound, and hashes a longer file in reads of that size.
///
/// # Errors
///
/// `tree_digest_reserving` returns the errors of [`tree_digest`]. A refused reservation of a
/// read's [`READ_BYTES`] bytes is a [`TreeError::Io`] of kind `OutOfMemory` without a system
/// error number, with the file's path.
pub fn tree_digest_reserving(judge: &str, root: &Path) -> Result<String, TreeError> {
    tree_digest_read(judge, root, true)
}

/// `unreserved` gives the error of a refused reservation that names no file. It allocates
/// nothing.
fn unreserved() -> TreeError {
    TreeError::Io {
        path: PathBuf::new(),
        error: io::ErrorKind::OutOfMemory.into(),
    }
}

/// `joined` pushes each nonempty part of `parts` onto an initially empty path, using one fallible
/// reservation.
fn joined(parts: &[&OsStr]) -> Result<PathBuf, TreeError> {
    let mut room = parts.len();
    for part in parts {
        room = room.checked_add(part.len()).ok_or_else(unreserved)?;
    }
    let mut text = OsString::new();
    text.try_reserve_exact(room).map_err(|_| unreserved())?;
    let mut path = PathBuf::from(text);
    for part in parts.iter().filter(|part| !part.is_empty()) {
        path.push(part);
    }
    Ok(path)
}

/// `text_of` gives `parts` as one text in one fallible reservation.
fn text_of(parts: &[&str]) -> Result<String, TreeError> {
    let mut room = 0_usize;
    for part in parts {
        room = room.checked_add(part.len()).ok_or_else(unreserved)?;
    }
    let mut text = String::new();
    text.try_reserve_exact(room).map_err(|_| unreserved())?;
    for part in parts {
        text.push_str(part);
    }
    Ok(text)
}

fn lowercase(digest: [u8; 32]) -> [u8; 64] {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = [0; 64];
    for (at, byte) in digest.iter().enumerate() {
        text[2 * at] = DIGITS[usize::from(byte >> 4)];
        text[2 * at + 1] = DIGITS[usize::from(byte & 0xf)];
    }
    text
}

fn tree_digest_read(judge: &str, root: &Path, reserving: bool) -> Result<String, TreeError> {
    entry(judge).ok_or(TreeError::Name)?;
    let shared_files: &[&str] = if SHARING.contains(&judge) {
        SHARED_FILES
    } else {
        &[]
    };
    let inputs = inputs(judge).ok_or(TreeError::Name)?;
    let mut digest = String::new();
    digest.try_reserve_exact(64).map_err(|_| unreserved())?;
    let home = text_of(&["src/", judge])?;
    let package = joined(&[root.as_os_str(), OsStr::new(PACKAGE)])?;
    let mut hashed: Vec<String> = Vec::new();
    let mut directories: Vec<PathBuf> = Vec::new();
    let mut walked = |directory: &str| -> Result<(), TreeError> {
        held(root, &[PACKAGE, directory])?;
        directories.try_reserve(1).map_err(|_| unreserved())?;
        directories.push(joined(&[OsStr::new(directory)])?);
        Ok(())
    };
    walked(&home)?;
    for directory in beside(judge) {
        walked(directory)?;
    }
    while let Some(directory) = directories.pop() {
        let at = joined(&[package.as_os_str(), directory.as_os_str()])?;
        let listing = match fs::read_dir(&at) {
            Ok(listing) => listing,
            Err(error) => return Err(TreeError::Io { path: at, error }),
        };
        for listed in listing {
            let name = match listed {
                Ok(listed) => listed.file_name(),
                Err(error) => return Err(TreeError::Io { path: at, error }),
            };
            let bytes = name.as_encoded_bytes();
            if bytes.starts_with(b".") {
                continue;
            }
            let path = joined(&[directory.as_os_str(), &name])?;
            let whole = joined(&[package.as_os_str(), path.as_os_str()])?;
            let kind = match fs::symlink_metadata(&whole) {
                Ok(metadata) => metadata.file_type(),
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(TreeError::Io { path: whole, error }),
            };
            if kind.is_dir() {
                directories.try_reserve(1).map_err(|_| unreserved())?;
                directories.push(path);
                continue;
            }
            if !kind.is_file() {
                return Err(TreeError::Entry {
                    path: whole,
                    reason: SPECIAL,
                });
            }
            if !selected(path.to_str(), bytes) {
                continue;
            }
            let named = path.into_os_string().into_string().ok();
            let Some(named) = named.filter(|named| spelled(Some(named)).is_some()) else {
                return Err(TreeError::Entry {
                    path: whole,
                    reason: SPELLED,
                });
            };
            hashed.try_reserve(1).map_err(|_| unreserved())?;
            hashed.push(named);
        }
    }
    let inside = |path: &String| {
        let rest = path.strip_prefix(home.as_str());
        rest.is_some_and(|rest| rest.starts_with('/'))
    };
    if !hashed.iter().any(inside) {
        return Err(TreeError::Entry {
            path: joined(&[package.as_os_str(), OsStr::new(&home)])?,
            reason: EMPTY,
        });
    }
    for path in shared_files.iter().chain(inputs) {
        let (base, below) = from_top(path);
        let above = Path::new(below).parent().and_then(Path::to_str);
        held(root, &[base, above.unwrap_or("")])?;
        hashed.try_reserve(1).map_err(|_| unreserved())?;
        hashed.push(text_of(&[path])?);
    }
    for path in absent(judge).ok_or(TreeError::Name)? {
        let (base, below) = from_top(path);
        let at = joined(&[root.as_os_str(), OsStr::new(base), OsStr::new(below)])?;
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
    let mut lines = Sha256::new();
    for path in &hashed {
        let (base, below) = from_top(path);
        let at = joined(&[root.as_os_str(), OsStr::new(base), OsStr::new(below)])?;
        let read = match Input::of(path) {
            None => file_sha256(&at, reserving),
            Some(input) => projected_sha256(&at, reserving, input),
        };
        let file = match read {
            Ok(file) => file,
            Err(Unread::Io(error)) => return Err(TreeError::Io { path: at, error }),
            Err(Unread::Irregular) => {
                return Err(TreeError::Entry {
                    path: at,
                    reason: IRREGULAR,
                });
            }
            Err(Unread::Refused(reason)) => return Err(TreeError::Entry { path: at, reason }),
        };
        lines.update(lowercase(file));
        lines.update(b"  ");
        lines.update(path.as_bytes());
        lines.update(b"\n");
    }
    for digit in lowercase(lines.finalize().into()) {
        digest.push(char::from(digit));
    }
    Ok(digest)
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

/// `held` passes where each component of each part of `below`, relative paths of ordinary
/// components, is a directory under `root`, one below the other. A symbolic link or another entry
/// at a component yields [`TreeError::Entry`]. `held` builds its path in one fallible reservation.
fn held(root: &Path, below: &[&str]) -> Result<(), TreeError> {
    let mut room = root.as_os_str().len();
    for part in below {
        let more = part.len().checked_add(1);
        let sum = more.and_then(|more| room.checked_add(more));
        room = sum.ok_or_else(unreserved)?;
    }
    let mut at = OsString::new();
    at.try_reserve_exact(room).map_err(|_| unreserved())?;
    at.push(root);
    let mut at = PathBuf::from(at);
    for component in below.iter().flat_map(|part| Path::new(*part).iter()) {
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

/// [`file_sha256`] and [`projected_sha256`] return `Unread::Io` when opening the file, reading its
/// metadata, reserving the buffer, or reading the file fails. They return `Unread::Irregular` when
/// `is_file()` returns `false` for the opened file. [`projected_sha256`] returns
/// `Unread::Refused` with the reason for which the projection refuses the file's bytes.
enum Unread {
    Io(io::Error),
    Irregular,
    Refused(&'static str),
}

/// `opened` opens `path` once, and the open fails on a symbolic link at the last component. It
/// requires the opened file to be regular.
fn opened(path: &Path) -> Result<fs::File, Unread> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(Unread::Io)?;
    if !file.metadata().map_err(Unread::Io)?.is_file() {
        return Err(Unread::Irregular);
    }
    Ok(file)
}

/// `projected_sha256` reads the file [`opened`] gives for `path` whole, from that descriptor, and
/// returns the SHA-256 of `input`'s projection of its bytes. Ahead of the first read it reserves
/// the file's length and one byte, or [`READ_BYTES`] bytes with `reserving`; a file that grows past
/// its length is read on in reservations of at most 64 KiB. The read ends at [`READ_BYTES`] bytes,
/// a length the projection refuses. A failed buffer reservation yields an [`Unread::Io`] of kind
/// `OutOfMemory` without a system error number. The projection's own lists come from the global
/// allocator.
fn projected_sha256(path: &Path, reserving: bool, input: Input) -> Result<[u8; 32], Unread> {
    let unreserved = |_| Unread::Io(io::ErrorKind::OutOfMemory.into());
    let mut file = opened(path)?;
    let room = if reserving {
        READ_BYTES
    } else {
        let length = file.metadata().map_err(Unread::Io)?.len();
        usize::try_from(length).map_or(READ_BYTES, |length| {
            READ_BYTES.min(length.saturating_add(1))
        })
    };
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(room).map_err(unreserved)?;
    loop {
        let spare = buffer.capacity() - buffer.len();
        if spare == 0 {
            let more = (READ_BYTES - buffer.len().min(READ_BYTES)).min(1 << 16);
            if more == 0 {
                break;
            }
            buffer.try_reserve_exact(more).map_err(unreserved)?;
            continue;
        }
        let most = u64::try_from(spare).unwrap_or(u64::MAX);
        match (&mut file).take(most).read_to_end(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => return Err(Unread::Io(error)),
        }
    }
    input
        .sha256(&buffer)
        .map_err(|refused| Unread::Refused(refused.reason()))
}

/// `file_sha256` hashes what it reads from the descriptor [`opened`] gives for `path`, in reads
/// of 64 KiB. With `reserving` it reserves [`READ_BYTES`] bytes at once ahead of the first read
/// and hashes chunks of at most [`READ_BYTES`] bytes. A failed buffer reservation yields an
/// [`Unread::Io`] of kind `OutOfMemory` without a system error number.
fn file_sha256(path: &Path, reserving: bool) -> Result<[u8; 32], Unread> {
    let unreserved = |_| Unread::Io(io::ErrorKind::OutOfMemory.into());
    let mut file = opened(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = Vec::new();
    if reserving {
        buffer.try_reserve_exact(READ_BYTES).map_err(unreserved)?;
        let most = u64::try_from(READ_BYTES).unwrap_or(u64::MAX);
        loop {
            buffer.clear();
            match (&mut file).take(most).read_to_end(&mut buffer) {
                Ok(0) => return Ok(hasher.finalize().into()),
                Ok(_) => hasher.update(&buffer),
                Err(error) => return Err(Unread::Io(error)),
            }
        }
    }
    buffer.try_reserve_exact(1 << 16).map_err(unreserved)?;
    buffer.resize(1 << 16, 0);
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(hasher.finalize().into()),
            Ok(read) => hasher.update(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(Unread::Io(error)),
        }
    }
}

#[cfg(test)]
#[path = "judges_tests.rs"]
mod tests;
