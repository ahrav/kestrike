//! [`faithful`] compares the receipt replay's inputs in a worktree with commit trees: the
//! ledger, `chaos/runs/` and `chaos/receipts/` with the tree of the commit the worktree was made
//! at, and the paths of the judges' digest with the tree of the pushed tip. Sparse patterns and a
//! checkout filter of the clone give a worktree other bytes than its commit holds, so each arm
//! of the replay's row starts only behind this comparison.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use sha1::{Digest, Sha1};
use sha2::Sha256;

use crate::environ::Environ;
use crate::hook::{argument, short};
use crate::ownership::ignored;
use crate::text::Text;

use super::worktree::{Ended, git_read, unlinked};

/// The ledger, and the two directories whose every entry the replay lists.
const LEDGER: &str = "chaos/ledger.json";
const LISTED: [&str; 2] = ["chaos/runs", "chaos/receipts"];

/// Each blob of a commit's tree by its path: its mode as Git writes it, and its object id.
type Blobs = BTreeMap<String, (String, String)>;

/// `faithful` returns `Ok(Ok(()))` when the replay's inputs in the worktree `tree` match their
/// commits. The ledger and every entry below `chaos/runs` and `chaos/receipts` match `records`,
/// and the two directories hold no further entry. Each path of the judges' digest matches
/// `judged` where `judged` holds a blob there; the hook's rows give a tree without a lockfile
/// the working copy's. At the tip both commits are the tip. At a base `records` is the base and `judged` the tip, whose digest entries the hook has
/// given the base's worktree. `faithful` opens each file once with symlink following disabled
/// and hashes its raw bytes, the bytes the replay reads, as a Git blob.
///
/// # Errors
///
/// The inner error is a reason that refuses the row: a listing Git refuses or that [`blobs`]
/// refuses, a path whose parent in `tree` is a symbolic link, a blob the worktree lacks or holds
/// with other bytes or as another kind of entry, an entry the commit lacks, and a read that
/// fails. The outer errors are those of [`git_read`].
pub(super) fn faithful(
    environ: &Environ,
    tree: &Path,
    records: &Text,
    judged: &Text,
) -> Result<Result<(), String>, Ended> {
    let mut paths = vec![LEDGER.to_owned()];
    paths.extend(LISTED.map(str::to_owned));
    let held = match listed(environ, tree, records, &paths)? {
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
    let names: Vec<&str> = sources.iter().map(String::as_str).collect();
    Ok(absent(tree, records, &held, LEDGER)
        .and_then(|()| matched(tree, records, &held, &[LEDGER], &LISTED))
        .and_then(|()| matched(tree, judged, &digest, &names, &[]))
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

/// `matched` compares `tree` with `held`, the blobs of `commit` at `files` and below
/// `directories`: each blob stands in `tree` with its bytes, and each entry of `tree` below
/// `directories` that is no directory is one of the blobs.
///
/// # Errors
///
/// The first difference, with its path, and the path and the error of a read that fails. A blob
/// of `held` at another path than `files` and `directories` give is a difference.
pub(super) fn matched(
    tree: &Path,
    commit: &Text,
    held: &Blobs,
    files: &[&str],
    directories: &[&str],
) -> Result<(), String> {
    let below = |path: &str| {
        directories.iter().any(|directory| {
            path.strip_prefix(directory)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    };
    for (path, (mode, id)) in held {
        if !files.contains(&path.as_str()) && !below(path) {
            return Err(format!(
                "the commit {} holds {path} below a path the replay reads as a file",
                short(commit)
            ));
        }
        same(tree, commit, path, mode, id)?;
    }
    for directory in directories {
        unlinked(tree, directory)?;
        walked(tree, commit, held, directory)?;
    }
    Ok(())
}

fn extra(commit: &Text, path: &str) -> String {
    format!(
        "the checkout holds {path}, and the commit {} holds no blob there",
        short(commit)
    )
}

/// `absent` refuses an entry of `tree` at `file` where `held`, the blobs of `commit`, holds none
/// there.
fn absent(tree: &Path, commit: &Text, held: &Blobs, file: &str) -> Result<(), String> {
    if held.contains_key(file) {
        return Ok(());
    }
    unlinked(tree, file)?;
    match fs::symlink_metadata(tree.join(file)) {
        Err(error) if ignored(&error) => Ok(()),
        Err(error) => Err(format!("{file}: {error}")),
        Ok(_) => Err(extra(commit, file)),
    }
}

/// `walked` refuses each entry below `directory` of `tree` that is no directory and no blob of
/// `held`. A `directory` that `tree` lacks has no entry.
fn walked(tree: &Path, commit: &Text, held: &Blobs, directory: &str) -> Result<(), String> {
    let at = tree.join(directory);
    let named = |error: io::Error| format!("{directory}: {error}");
    let status = match fs::symlink_metadata(&at) {
        Ok(status) => status,
        Err(error) if ignored(&error) => return Ok(()),
        Err(error) => return Err(named(error)),
    };
    if !status.is_dir() {
        return Err(extra(commit, directory));
    }
    for entry in fs::read_dir(&at).map_err(named)? {
        let entry = entry.map_err(named)?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| format!("{directory}: an entry's name is not UTF-8"))?;
        let path = format!("{directory}/{name}");
        if entry.file_type().map_err(named)?.is_dir() {
            walked(tree, commit, held, &path)?;
        } else if !held.contains_key(&path) {
            return Err(extra(commit, &path));
        }
    }
    Ok(())
}

/// `same` compares the entry of `tree` at `path` with the blob `id` of `commit`, whose mode there
/// is `mode`: a regular file's bytes, or a symbolic link's target.
fn same(tree: &Path, commit: &Text, path: &str, mode: &str, id: &str) -> Result<(), String> {
    unlinked(tree, path)?;
    let at = tree.join(path);
    let named = |error: io::Error| {
        if ignored(&error) {
            format!(
                "the checkout lacks {path}, and the commit {} holds blob {id} there",
                short(commit)
            )
        } else {
            format!("{path}: {error}")
        }
    };
    let bytes = match mode {
        "100644" | "100755" => {
            let mut file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&at)
                .map_err(named)?;
            if !file.metadata().map_err(named)?.is_file() {
                return Err(format!("{path}: the checkout's entry is no regular file"));
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(named)?;
            bytes
        }
        "120000" => fs::read_link(&at)
            .map_err(named)?
            .as_os_str()
            .as_bytes()
            .to_vec(),
        _ => {
            return Err(format!(
                "{path}: the commit's entry has mode {mode}, no file's and no link's"
            ));
        }
    };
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
