//! [`materialize`] extracts one commit's library files into a caller-supplied directory, the
//! tree in which the selection rule places each plant's proof as it stood at the merge base.
//!
//! Every entry it creates stands inside that directory. Each name Git lists is a relative path
//! under `crates/kestrike/` whose components are plain names. For each directory, file or link,
//! `materialize` uses the final component to create the entry relative to a parent directory
//! descriptor it opened with `O_NOFOLLOW`. Extraction stops if a name is already taken or an
//! ancestor is a non-directory. Each write therefore traverses only directories. `materialize`
//! refuses a link that resolves outside the directory in the finished tree.

use std::ffi::{CString, OsStr};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Stdio;
use std::range::Range;

use crate::chaos_replay::opened_at;
use crate::git::{self, Bodyless};
use crate::paths;
use crate::text::Text;

use super::LIBRARY;

/// With these flags an open succeeds only where the last name itself is a directory.
const DIRECTORY: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;

/// One blob of the listed tree.
struct Entry<'a> {
    id: String,
    /// The entry's path from the tree's top, as Git lists it.
    name: &'a [u8],
    /// Whether the entry's mode is a symbolic link's, whose blob holds the target.
    link: bool,
}

/// `shown` writes the bytes of a name or of a link's target for a refusal, each byte outside UTF-8
/// as an escape.
fn shown(bytes: &[u8]) -> String {
    Text::from_os(OsStr::from_bytes(bytes)).repr()
}

/// `listed` reads the records of `git ls-tree -r -z`: `<mode> <type> <id>`, a tab and the name,
/// each ended by a NUL. It returns the blobs in the listing's order and passes over a record of
/// another type, which is a submodule's commit.
///
/// # Errors
///
/// `listed` refuses a listing whose last record lacks its NUL, a record without a tab or without
/// three fields ahead of it, and a blob whose id is no full object id.
fn listed(records: &[u8]) -> Result<Vec<Entry<'_>>, String> {
    let mut entries = Vec::new();
    if records.is_empty() {
        return Ok(entries);
    }
    let whole = records
        .strip_suffix(b"\0")
        .ok_or("git ls-tree printed a listing that ends inside a record")?;
    for record in whole.split(|&byte| byte == 0) {
        let unfit = || format!("git ls-tree printed the record {}", shown(record));
        let tab = record
            .iter()
            .position(|&byte| byte == b'\t')
            .ok_or_else(unfit)?;
        let fields: Vec<&[u8]> = record[..tab].split(|&byte| byte == b' ').collect();
        let [mode, kind, id] = fields[..] else {
            return Err(unfit());
        };
        if kind != b"blob" {
            continue;
        }
        let id = std::str::from_utf8(id)
            .ok()
            .filter(|id| git::is_object_id(id))
            .ok_or_else(unfit)?;
        entries.push(Entry {
            id: id.to_owned(),
            name: &record[tab + 1..],
            link: mode == b"120000",
        });
    }
    Ok(entries)
}

/// `components` returns the parent components of `name` followed by its basename.
///
/// # Errors
///
/// `components` requires a path under `crates/kestrike/`. It rejects empty components from leading,
/// doubled, or trailing `/`, the components `.` and `..`, and any component that holds a NUL.
fn components(name: &[u8]) -> Result<(Vec<&OsStr>, &OsStr), String> {
    let mut names: Vec<&OsStr> = name
        .split(|&byte| byte == b'/')
        .map(OsStr::from_bytes)
        .collect();
    let under = name.starts_with(format!("{LIBRARY}/").as_bytes());
    match names.pop() {
        Some(last)
            if under && paths::single(last) && names.iter().all(|name| paths::single(name)) =>
        {
            Ok((names, last))
        }
        _ => Err(format!(
            "the merge base's tree lists {}, which is no path of plain names under {LIBRARY}/",
            shown(name)
        )),
    }
}

/// `Held` retains the extraction root's descriptor and one descriptor for each parent component of
/// the last name placed, outermost first.
struct Held<'a> {
    root: OwnedFd,
    below: Vec<(&'a OsStr, OwnedFd)>,
}

impl<'a> Held<'a> {
    fn new(root: &Path) -> io::Result<Self> {
        let root = OpenOptions::new()
            .read(true)
            .custom_flags(DIRECTORY)
            .open(root)?;
        Ok(Self {
            root: root.into(),
            below: Vec::new(),
        })
    }

    fn innermost(&self) -> BorrowedFd<'_> {
        self.below
            .last()
            .map_or(self.root.as_fd(), |(_, held)| held.as_fd())
    }

    /// `entered` resolves `parents` relative to the extraction root and returns the resulting
    /// directory descriptor. It keeps the descriptors for the shared prefix and opens each remaining
    /// directory, creating it if absent, relative to its parent's descriptor.
    fn entered(&mut self, parents: &[&'a OsStr]) -> io::Result<BorrowedFd<'_>> {
        let shared = self
            .below
            .iter()
            .zip(parents)
            .take_while(|((held, _), name)| held == *name)
            .count();
        self.below.truncate(shared);
        for &name in &parents[shared..] {
            let directory = directory_at(self.innermost(), name)?;
            self.below.push((name, directory));
        }
        Ok(self.innermost())
    }
}

/// `directory_at` makes the directory `name` in `parent` where the name is free and opens the entry
/// only where it is a directory itself.
fn directory_at(parent: BorrowedFd<'_>, name: &OsStr) -> io::Result<OwnedFd> {
    let name = CString::new(name.as_bytes())?;
    // SAFETY: `name` is NUL-terminated and outlives the call, and `parent` is open for its borrow.
    if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o777) } != 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error);
        }
    }
    opened_at(parent, &name, DIRECTORY)
}

/// `file_at` creates the regular file `name` in `parent`, open for writing, and fails where the name
/// is taken.
pub(crate) fn file_at(parent: BorrowedFd<'_>, name: &OsStr) -> io::Result<File> {
    let name = CString::new(name.as_bytes())?;
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `name` is NUL-terminated and outlives the call, `parent` is open for its borrow, and
    // `O_CREAT` reads the fourth argument as the new file's mode.
    let made = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags,
            0o666 as libc::c_uint,
        )
    };
    if made < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a return of 0 or more is a new descriptor that this call alone owns.
    Ok(unsafe { File::from_raw_fd(made) })
}

/// `link_at` creates the symbolic link `name` to `target` in `parent` and fails where the name is
/// taken.
fn link_at(parent: BorrowedFd<'_>, name: &OsStr, target: &[u8]) -> io::Result<()> {
    let (name, target) = (CString::new(name.as_bytes())?, CString::new(target)?);
    // SAFETY: both strings are NUL-terminated and outlive the call, and `parent` is open for its
    // borrow.
    if unsafe { libc::symlinkat(target.as_ptr(), parent.as_raw_fd(), name.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `answered` returns the standard output of one `git cat-file --batch` that runs in `top` and
/// reads `ids`, one to a line. Git runs with `GIT_NO_REPLACE_OBJECTS=1`, so it answers each id
/// with that id's own object.
fn answered(top: &Path, ids: &[String]) -> Result<Vec<u8>, String> {
    let child = git::git_spawned(&git::caller_environ(), |git| {
        git.current_dir(top)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(|error| format!("git cat-file --batch cannot start: {error}"))?;
    let request: String = ids.iter().map(|id| format!("{id}\n")).collect();
    let output = git::fed(child, request.as_bytes())
        .map_err(|error| format!("git cat-file --batch: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git cat-file --batch ended with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim_end()
        ));
    }
    Ok(output.stdout)
}

/// `bodies` returns the range of `reply` that holds each blob of `ids`, in the order of `ids`, so
/// that `reply` stays the one copy of the blobs' bytes.
///
/// # Errors
///
/// `bodies` propagates batch framing errors from [`git::replies`] and refuses an answer that gives
/// no blob for an id.
fn bodies(reply: &[u8], ids: &[String]) -> Result<Vec<Range<usize>>, String> {
    let found = git::replies(reply, ids, Bodyless::Absent, |_, kind, body| {
        Ok(reply.subslice_range(body).filter(|_| kind == b"blob"))
    })
    .map_err(|error| error.to_string())?;
    found
        .into_iter()
        .zip(ids)
        .map(|(range, id)| {
            range
                .flatten()
                .ok_or_else(|| format!("git cat-file --batch holds no blob {id}"))
        })
        .collect()
}

/// `materialize` writes the library's tree at `commit` under the existing directory `before`:
/// each regular file with its bytes and each link under the library's `src/` as a link. It
/// passes over every other link.
///
/// # Errors
///
/// `materialize` returns the error of a `git ls-tree` that cannot start or exits other than 0. An
/// empty listing contributes no entries. `materialize` returns an error for a malformed
/// listing, for a batch reply it cannot read, for a name that [`components`] refuses, for a name
/// that is taken or that stands below an entry other than a directory, for a failed write, and for
/// a link under `src/` whose target is absolute, leaves `before` by its text, or resolves outside
/// `before` in the finished tree. On an error the entries placed so far remain under `before` for
/// the caller to remove.
pub(super) fn materialize(top: &Path, commit: &str, before: &Path) -> Result<(), String> {
    let listing = ["ls-tree", "-r", "-z", "--full-tree", commit, "--", LIBRARY];
    let records = super::git(top, &listing)?;
    let source = format!("{LIBRARY}/src/");
    let mut entries = Vec::new();
    for entry in listed(&records)? {
        let (parents, last) = components(entry.name)?;
        if !entry.link || entry.name.starts_with(source.as_bytes()) {
            entries.push((entry, parents, last));
        }
    }
    let ids: Vec<String> = entries.iter().map(|(entry, ..)| entry.id.clone()).collect();
    let reply = answered(top, &ids)?;
    let mut held = Held::new(before).map_err(|error| format!("{}: {error}", before.display()))?;
    let mut links = Vec::new();
    for ((entry, parents, last), range) in entries.iter().zip(bodies(&reply, &ids)?) {
        let (name, body) = (entry.name, &reply[range]);
        let placed = before.join(OsStr::from_bytes(name));
        let failed = |error: io::Error| format!("{}: {error}", placed.display());
        let parent = held.entered(parents).map_err(failed)?;
        if entry.link {
            let from = &name[..name.len() - last.len()];
            let reached = paths::normalize(&[from, body].concat());
            if body.starts_with(b"/") || reached == b".." || reached.starts_with(b"../") {
                return Err(format!(
                    "{} is a link to {}, outside the extraction's directory",
                    shown(name),
                    shown(body)
                ));
            }
            link_at(parent, last, body).map_err(failed)?;
            links.push((placed, name, body));
        } else {
            file_at(parent, last)
                .and_then(|mut file| file.write_all(body))
                .map_err(failed)?;
        }
    }
    for (placed, name, body) in links {
        if paths::within(before, &placed).is_err() {
            return Err(format!(
                "{} is a link to {}, which resolves outside the extraction's directory",
                shown(name),
                shown(body)
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "base_tree_tests.rs"]
mod tests;
