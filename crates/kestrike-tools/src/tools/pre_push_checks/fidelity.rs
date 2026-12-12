//! [`faithful`] compares the receipt replay's inputs in a worktree with commit trees: the whole
//! of `chaos/` with the tree of the commit the worktree was made at, and the paths of the
//! judges' digest with the tree of the pushed tip. Sparse patterns and a checkout filter of the
//! clone give a worktree other bytes than its commit holds, so each arm of the replay's row
//! starts only behind this comparison.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use sha1::{Digest, Sha1};
use sha2::Sha256;

use crate::environ::Environ;
use crate::hook::{argument, short};
use crate::ownership::ignored;
use crate::text::Text;

use super::worktree::{Ended, git_read, unlinked};

/// The directory the replay copies whole, and the directory of it whose entries are the receipts.
const CHAOS: &str = "chaos";
const RECEIPTS: &str = "chaos/receipts";

/// Each blob of a commit's tree by its path: its mode as Git writes it, and its object id.
type Blobs = BTreeMap<String, (String, String)>;

/// `faithful` returns `Ok(Ok(()))` when the replay's inputs in the worktree `tree` are those of
/// their commits. `chaos/receipts` is a directory of `tree`. The regular files of `tree` below
/// `chaos/` are the blobs of `records` there, path for path and byte for byte, and `chaos/`
/// holds no symbolic link and no entry of a further kind. Each path of the judges' digest holds
/// the blob of `judged` in `tree`, and no entry where `judged` holds none. At the tip both
/// commits are the tip. At a base `records` is the base and `judged` the tip, whose digest
/// entries the hook has given the base's worktree. `faithful` opens each file once with symlink
/// following disabled and hashes its raw bytes, the bytes the replay reads, as a Git blob.
///
/// # Errors
///
/// The inner error is a reason that refuses the row: a listing Git refuses or that [`blobs`]
/// refuses, and each refusal of [`whole`] and of [`sourced`]. The outer errors are those of
/// [`git_read`].
pub(super) fn faithful(
    environ: &Environ,
    tree: &Path,
    records: &Text,
    judged: &Text,
) -> Result<Result<(), String>, Ended> {
    let held = match listed(environ, tree, records, &[CHAOS.to_owned()])? {
        Ok(held) => held,
        Err(reason) => return Ok(Err(reason)),
    };
    let files =
        crate::judges::files("chaos_judges").expect("the build hashes the judges' directory");
    let sources: Vec<String> = files
        .iter()
        .map(|file| crate::judges::below_top(file))
        .collect();
    let digest = match listed(environ, tree, judged, &sources)? {
        Ok(digest) => digest,
        Err(reason) => return Ok(Err(reason)),
    };
    Ok(whole(tree, records, &held)
        .and_then(|()| sourced(tree, judged, &digest, &sources))
        .map_err(|reason| {
            format!(
                "the checkout differs from its commit: {reason}; the replay runs only on a \
                 checkout that holds its inputs as the commit does, and sparse patterns or a \
                 checkout filter of this clone change them"
            )
        }))
}

/// `listed` reads the blobs of `commit` at and below `paths` with `git ls-tree -r -z --full-tree`.
fn listed(
    environ: &Environ,
    tree: &Path,
    commit: &Text,
    paths: &[String],
) -> Result<Result<Blobs, String>, Ended> {
    let commit = argument(commit);
    let mut args: Vec<&OsStr> = ["ls-tree", "-r", "-z", "--full-tree"]
        .iter()
        .map(OsStr::new)
        .collect();
    args.push(&commit);
    args.push(OsStr::new("--"));
    args.extend(paths.iter().map(OsStr::new));
    Ok(git_read(environ, tree, &args)?.and_then(|listing| blobs(&listing)))
}

/// `blobs` reads `listing`, the whole standard output of `git ls-tree -r -z`, into each path's
/// mode and object id.
///
/// # Errors
///
/// `blobs` refuses a record that does not end in a NUL, a record of another form than a mode, a
/// space, a type, a space, a full object id, a tab and a path, and a second record of one path.
pub(super) fn blobs(listing: &str) -> Result<Blobs, String> {
    let other = || format!("unexpected git ls-tree listing {listing:?}");
    let mut found = Blobs::new();
    let mut rest = listing;
    while !rest.is_empty() {
        let (record, behind) = rest.split_once('\0').ok_or_else(other)?;
        rest = behind;
        let (entry, path) = record.split_once('\t').ok_or_else(other)?;
        let fields: Vec<&str> = entry.split(' ').collect();
        let [mode, _, id] = fields[..] else {
            return Err(other());
        };
        if path.is_empty() || !crate::git::is_object_id(id) {
            return Err(other());
        }
        let entry = (mode.to_owned(), id.to_owned());
        if found.insert(path.to_owned(), entry).is_some() {
            return Err(other());
        }
    }
    Ok(found)
}

/// `blob_id` is the object id Git gives a blob of `bytes` under the hash whose ids have the
/// length of `like`: SHA-1 for 40 digits, and SHA-256 for 64.
fn blob_id(bytes: &[u8], like: &str) -> String {
    let header = format!("blob {}\0", bytes.len());
    let digest: Vec<u8> = if like.len() == 40 {
        let mut hash = Sha1::new();
        hash.update(header.as_bytes());
        hash.update(bytes);
        hash.finalize().to_vec()
    } else {
        let mut hash = Sha256::new();
        hash.update(header.as_bytes());
        hash.update(bytes);
        hash.finalize().to_vec()
    };
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `whole` compares `chaos/` of `tree` with `held`, every blob of `commit` at and below `chaos`.
///
/// # Errors
///
/// A `chaos/receipts` that `tree` lacks or holds as another entry than a directory, each refusal
/// of [`walked`], the first blob of `held` that [`same`] refuses, and the first regular file
/// below `chaos/` that `held` lacks.
pub(super) fn whole(tree: &Path, commit: &Text, held: &Blobs) -> Result<(), String> {
    unlinked(tree, RECEIPTS)?;
    match fs::symlink_metadata(tree.join(RECEIPTS)) {
        Ok(status) if status.is_dir() => (),
        Ok(status) if status.is_symlink() => return Err(linked(RECEIPTS)),
        Ok(_) => return Err(unlisted("another entry than a directory")),
        Err(error) if ignored(&error) => return Err(unlisted("no entry")),
        Err(error) => return Err(format!("{RECEIPTS}: {error}")),
    }
    let mut found = BTreeSet::new();
    walked(tree, CHAOS, &mut found)?;
    for (path, (mode, id)) in held {
        same(tree, commit, path, mode, id)?;
        found.remove(path);
    }
    found
        .first()
        .map_or(Ok(()), |path| Err(extra(commit, path)))
}

/// `sourced` compares `tree` at `names`, the paths of the judges' digest, with `held`, the blobs
/// of `commit` at and below them.
///
/// # Errors
///
/// A blob of `held` below one of `names`, the refusal of [`unlinked`] for a name, the first name
/// whose blob [`same`] refuses, and the first name that `tree` holds and `held` lacks.
pub(super) fn sourced(
    tree: &Path,
    commit: &Text,
    held: &Blobs,
    names: &[String],
) -> Result<(), String> {
    if let Some(path) = held.keys().find(|path| !names.contains(path)) {
        return Err(format!(
            "the commit {} holds {path} below a path the replay reads as a file",
            short(commit)
        ));
    }
    for name in names {
        unlinked(tree, name)?;
        match held.get(name) {
            Some((mode, id)) => same(tree, commit, name, mode, id)?,
            None => match fs::symlink_metadata(tree.join(name)) {
                Err(error) if ignored(&error) => (),
                Err(error) => return Err(format!("{name}: {error}")),
                Ok(status) if status.is_symlink() => return Err(linked(name)),
                Ok(_) => return Err(extra(commit, name)),
            },
        }
    }
    Ok(())
}

fn extra(commit: &Text, path: &str) -> String {
    format!(
        "the checkout holds {path}, and the commit {} holds no blob there",
        short(commit)
    )
}

fn linked(path: &str) -> String {
    format!("{path} is a symbolic link, and the replay reads its inputs through none")
}

fn unlisted(found: &str) -> String {
    format!(
        "the checkout holds {found} at {RECEIPTS}, and the replay reads a tree without that \
         directory as a tree without receipts"
    )
}

/// `walked` adds each regular file at and below `directory` of `tree` to `found`, by its path
/// from `tree`, and follows no link.
///
/// # Errors
///
/// The first entry that is a symbolic link, the first that is no regular file and no directory,
/// a name that is not UTF-8, and the directory and the error of a listing that fails.
fn walked(tree: &Path, directory: &str, found: &mut BTreeSet<String>) -> Result<(), String> {
    let named = |error: io::Error| format!("{directory}: {error}");
    for entry in fs::read_dir(tree.join(directory)).map_err(named)? {
        let entry = entry.map_err(named)?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| format!("{directory}: an entry's name is not UTF-8"))?;
        let path = format!("{directory}/{name}");
        let kind = entry.file_type().map_err(named)?;
        if kind.is_dir() {
            walked(tree, &path, found)?;
        } else if kind.is_symlink() {
            return Err(linked(&path));
        } else if kind.is_file() {
            found.insert(path);
        } else {
            return Err(format!(
                "{path}: the checkout's entry is no regular file and no directory"
            ));
        }
    }
    Ok(())
}

/// `same` compares the entry of `tree` at `path` with the blob `id` of `commit`, whose mode there
/// is `mode`: the bytes of a regular file, opened once without following a link.
///
/// # Errors
///
/// A `mode` of a symbolic link or of another entry than a file, a `path` that `tree` lacks, holds
/// as a symbolic link or as another entry than a regular file, bytes that hash to another blob,
/// and the path and the error of a read that fails.
fn same(tree: &Path, commit: &Text, path: &str, mode: &str, id: &str) -> Result<(), String> {
    match mode {
        "100644" | "100755" => (),
        "120000" => return Err(linked(path)),
        _ => {
            return Err(format!(
                "{path}: the commit's entry has mode {mode}, no file's"
            ));
        }
    }
    let named = |error: io::Error| {
        if error.raw_os_error() == Some(libc::ELOOP) {
            linked(path)
        } else if ignored(&error) {
            format!(
                "the checkout lacks {path}, and the commit {} holds blob {id} there",
                short(commit)
            )
        } else {
            format!("{path}: {error}")
        }
    };
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(tree.join(path))
        .map_err(named)?;
    if !file.metadata().map_err(named)?.is_file() {
        return Err(format!("{path}: the checkout's entry is no regular file"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(named)?;
    let found = blob_id(&bytes, id);
    if found == id {
        Ok(())
    } else {
        Err(format!(
            "the checkout's {path} hashes to blob {found}, and the commit {} holds blob {id} there",
            short(commit)
        ))
    }
}

#[cfg(test)]
#[path = "fidelity_tests.rs"]
mod tests;
