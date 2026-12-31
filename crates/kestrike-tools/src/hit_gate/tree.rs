//! A tree walk that accepts a directory root whose entries below it are directories and regular files
//! of at most [`READ_LIMIT`] bytes, with at most [`TREE_ENTRIES`] entries and directories at most
//! [`TREE_DEPTH`] levels below the root, and refuses any other root or tree with one sentence.
//!
//! The walk reads each listing and each status by path, every status without following a link at the
//! path's last component. It lists one directory at a time, takes at most one entry past the budget left
//! and drops the listing before it reads the status of any entry. Because the walk resolves paths by
//! name, the caller keeps the tree unchanged from the walk's start to the end of the caller's own reads.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::constants::READ_LIMIT;
use super::read::{Form, spelled};
use super::refusal::Refusal;
use crate::plants::files::strerror;
use crate::text::{Text, text};

/// The most entries one walk examines, counted over every directory it lists and without the root.
pub const TREE_ENTRIES: u64 = 1 << 20;

/// The most levels below the root at which the walk accepts a directory.
pub const TREE_DEPTH: u64 = 64;

/// The names a listing yields, in the order the file system gives them.
type Names<'l> = Box<dyn Iterator<Item = io::Result<OsString>> + 'l>;

/// `plain_tree` accepts the directory at `root`, read in its pure POSIX form, when every entry below it
/// is a directory or a regular file of at most [`READ_LIMIT`] bytes, within [`TREE_ENTRIES`] entries,
/// with directories at most [`TREE_DEPTH`] levels below `root`. It takes the directory found last first
/// and examines every entry of a listing before it lists a directory below it. A sentence names an entry
/// by its path below the root, joined by `/` and written by [`Text::repr`], and gives a failed call by
/// the system's text of the error.
///
/// The walk normalizes `root` with [`Form::Path`]: empty and `.` components and a trailing slash drop
/// before the walk checks the root's status, so the walk rejects a symlink root even with `/` or `/.`
/// behind it, and an empty root names `.`, the working directory. The path lookup resolves a link in a
/// component before the root's last one; the walk checks the root's last component and every entry
/// below it without following a link.
///
/// The caller keeps every other writer out of the tree from the call to the end of the caller's own
/// reads, because the walk looks up each entry by name and judges the entry as it then stands. The walk
/// bounds the count of entries, the depth and the size of each regular file; the caller bounds the
/// bytes of the whole tree and the time a listing takes.
///
/// # Errors
///
/// `plain_tree` returns [`Refusal::fault`] `<what> names a path that holds a NUL byte` before any read
/// when `root` holds a NUL byte. Otherwise, `plain_tree` returns [`Refusal::refused`] for the first
/// applicable failure in walk order: `<what> cannot be read: <reason>` when the root's status cannot be
/// read; `<what> is a symbolic link or no directory`; `<what> holds a directory that cannot be listed:
/// <reason>`; `<what> holds more than <TREE_ENTRIES> entries`, ahead of that entry's status;
/// `<what> holds <name>, whose type cannot be read: <reason>`; `<what> holds <name>, deeper than
/// <TREE_DEPTH> levels`, before that directory is listed; `<what> holds <name>, a symbolic link or
/// special file`; and `<what> holds <name>, which exceeds <READ_LIMIT> bytes`.
pub fn plain_tree(root: &Path, what: &Text) -> Result<(), Refusal> {
    bounded(root, what, &system)
}

fn bounded<'l>(
    root: &Path,
    what: &Text,
    listing: &dyn Fn(&Path) -> io::Result<Names<'l>>,
) -> Result<(), Refusal> {
    walk(root, what, TREE_ENTRIES, TREE_DEPTH, listing)
}

fn system<'l>(directory: &Path) -> io::Result<Names<'l>> {
    let listing = fs::read_dir(directory)?;
    Ok(Box::new(
        listing.map(|entry| entry.map(|entry| entry.file_name())),
    ))
}

/// [`plain_tree`] with `budget` entries, `deepest` levels and the names `listing` yields.
fn walk<'l>(
    root: &Path,
    what: &Text,
    budget: u64,
    deepest: u64,
    listing: &dyn Fn(&Path) -> io::Result<Names<'l>>,
) -> Result<(), Refusal> {
    if root.as_os_str().as_bytes().contains(&0) {
        return Err(Refusal::fault(text!(
            what,
            " names a path that holds a NUL byte"
        )));
    }
    let refused = |tail: Text| Refusal::refused(text!(what, tail));
    let root = spelled(root, Form::Path).into_owned();
    match fs::symlink_metadata(&root) {
        Ok(status) if status.is_dir() => {}
        Ok(_) => return Err(refused(text!(" is a symbolic link or no directory"))),
        Err(error) => return Err(refused(text!(" cannot be read: ", strerror(&error)))),
    }
    let mut pending = vec![(PathBuf::new(), 0_u64)];
    let mut entries = 0_u64;
    while let Some((below, depth)) = pending.pop() {
        let directory = if below.as_os_str().is_empty() {
            root.clone()
        } else if root.as_os_str() == "." {
            below.clone()
        } else {
            root.join(&below)
        };
        let most =
            usize::try_from(budget.saturating_sub(entries).saturating_add(1)).unwrap_or(usize::MAX);
        let names = listing(&directory)
            .and_then(|names| names.take(most).collect::<io::Result<Vec<_>>>())
            .map_err(|error| {
                refused(text!(
                    " holds a directory that cannot be listed: ",
                    strerror(&error)
                ))
            })?;
        for name in names {
            entries = entries.saturating_add(1);
            if entries > budget {
                return Err(refused(text!(
                    " holds more than ",
                    budget.to_string(),
                    " entries"
                )));
            }
            let held = |tail: Text| {
                let named = Text::from_os(below.join(&name).as_os_str()).repr();
                refused(text!(" holds ", named, tail))
            };
            let status = fs::symlink_metadata(directory.join(&name))
                .map_err(|error| held(text!(", whose type cannot be read: ", strerror(&error))))?;
            if status.is_dir() {
                let level = depth.saturating_add(1);
                if level > deepest {
                    return Err(held(text!(
                        ", deeper than ",
                        deepest.to_string(),
                        " levels"
                    )));
                }
                pending.push((below.join(&name), level));
            } else if !status.is_file() {
                return Err(held(text!(", a symbolic link or special file")));
            } else if status.len() > READ_LIMIT {
                return Err(held(text!(
                    ", which exceeds ",
                    READ_LIMIT.to_string(),
                    " bytes"
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
