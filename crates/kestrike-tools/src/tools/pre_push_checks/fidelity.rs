//! [`faithful`] compares the receipt replay's inputs in a worktree with commit trees: the whole
//! inventory of `chaos/`, each directory and each file, with the tree of the commit the
//! worktree was made at, and the paths of the judges' digest with the tree of the pushed tip.
//! Sparse patterns, a checkout filter and a checkout hook of the clone give a worktree other
//! entries than its commit holds, so each arm of the replay's row starts only behind this
//! comparison. A process that a checkout started can outlive the checkout and write the
//! worktree behind the comparison, so [`faithful`] also writes a copy of what it compared, from
//! the bytes it hashed, and the row replays that copy.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path};

use sha1::{Digest, Sha1};
use sha2::Sha256;

use crate::environ::Environ;
use crate::hook::{argument, short};
use crate::json::{self, Value};
use crate::ownership::ignored;
use crate::text::Text;

use super::shown;
use super::worktree::{Ended, git_read, unlinked};

/// The directory the replay copies whole, and the directory of it whose entries are the receipts.
const CHAOS: &str = "chaos";
const RECEIPTS: &str = "chaos/receipts";

/// The mode Git writes for a tree, a directory of a commit.
const TREE: &str = "040000";

/// The mode Git writes for a regular file that its owner can execute.
const EXECUTABLE: &str = "100755";

/// Each listed entry of a commit's tree by its path: its mode as Git writes it, and its object
/// id. A listing with trees holds each directory at mode [`TREE`] beside the blobs.
type Held = BTreeMap<String, (String, String)>;

/// A file [`same`] compared with its commit: its path, whether the commit's mode is an
/// executable's, and the bytes that hashed to the commit's blob.
type Compared = (String, bool, Vec<u8>);

/// `faithful` returns `Ok(Ok(()))` when the replay's inputs in the worktree `tree` are those of
/// their commits. `chaos/receipts` is a directory of `records` and of `tree`. The inventory of
/// `tree` at and below `chaos/` is that of `records`: a directory at each tree's path and
/// nowhere else, an empty one included, and a regular file at each blob's path and nowhere
/// else, byte for byte. `chaos/` holds no symbolic link and no entry of a further kind, in
/// `records` and in `tree`, and the walk follows none. Each receipt the replay judges names its
/// run's evidence below `chaos/`. Each path of the judges' digest holds the blob of `judged` in
/// `tree`, and no entry where `judged` holds none; `judged` holds a file or no entry at each
/// such path and a directory or no entry at each directory above one, read by the type Git
/// records for the entry, so a link or a directory that a checkout leaves out refuses as one
/// the checkout holds. At the tip both commits are the tip. At a
/// base `records` is the base and `judged` the tip, whose digest entries the hook has given the
/// base's worktree: that overlay is the one place where an arm's worktree holds other entries
/// than the arm's own commit. `faithful` opens each file once with symlink following disabled
/// and hashes its raw bytes as a Git blob.
///
/// Where `copy` names a directory and the comparison passes, `faithful` writes the replay's
/// inputs there with [`copied`]: a directory at each tree the two listings hold, and at each
/// blob's path a file of the bytes it hashed to that blob in the one read. `copy` is an empty
/// directory of the caller's own that no checkout was given, so a process a checkout started
/// that writes the clone's worktrees leaves the copy as the commits hold it.
///
/// # Errors
///
/// The inner error is a reason that refuses the row: a listing Git refuses or that [`entries`]
/// refuses, and each refusal of [`whole`] and of [`sourced`]. The outer errors are those of
/// [`git_read`], and [`Ended::Fault`] for a write of the copy that fails.
pub(super) fn faithful(
    environ: &Environ,
    tree: &Path,
    records: &Text,
    judged: &Text,
    copy: Option<&Path>,
) -> Result<Result<(), String>, Ended> {
    let held = match listed(environ, tree, records, &[CHAOS.to_owned()], WITH_TREES)? {
        Ok(held) => held,
        Err(reason) => return Ok(Err(reason)),
    };
    let files =
        crate::judges::files("chaos_judges").expect("the build hashes the judges' directory");
    let sources: Vec<String> = files
        .iter()
        .map(|file| crate::judges::below_top(file))
        .collect();
    let mut digest = match listed(environ, tree, judged, &sources, WITH_TREES)? {
        Ok(digest) => digest,
        Err(reason) => return Ok(Err(reason)),
    };
    // Git lists a tree above a source and no other entry there, so each directory above a
    // source that the listing lacks is read by its own path: a link, a file or no entry.
    let unread: Vec<String> = unread(&digest, &sources).into_iter().collect();
    if !unread.is_empty() {
        match listed(environ, tree, judged, &unread, &[])? {
            Ok(above) => {
                if let Some(path) = above.keys().find(|path| !unread.contains(path)) {
                    return Ok(Err(format!("unexpected git ls-tree record of {path}")));
                }
                digest.extend(above);
            }
            Err(reason) => return Ok(Err(reason)),
        }
    }
    let read = whole(tree, records, &held).and_then(|mut files| {
        files.extend(sourced(tree, judged, &digest, &sources)?);
        Ok(files)
    });
    let files = match read {
        Ok(files) => files,
        Err(reason) => {
            return Ok(Err(format!(
                "the checkout differs from its commit: {reason}; the replay runs only on a \
                 checkout that holds its inputs as the commit does, and sparse patterns or a \
                 checkout filter of this clone change them"
            )));
        }
    };
    if let Some(copy) = copy {
        let trees = held.iter().chain(&digest);
        let trees = trees.filter_map(|(path, (mode, _))| (mode == TREE).then_some(path.as_str()));
        copied(copy, trees, &files)
            .map_err(|error| Ended::Fault(format!("{}: {error}", shown(copy))))?;
    }
    Ok(Ok(()))
}

/// `copied` makes below `copy` each directory of `trees` at mode 0700 and each file of `files`,
/// created exclusively with the file's bytes, under the process umask at mode 0777 for an
/// executable and 0666 otherwise. `copy` is an empty directory, and each directory above a file
/// is one of `trees`. Each path is one of plain names, so each entry stands below `copy`.
///
/// # Errors
///
/// The path and the error of a directory creation or of a file creation or write that fails,
/// and a path that holds a part that is no plain name, ahead of its creation.
fn copied<'a>(
    copy: &Path,
    trees: impl Iterator<Item = &'a str>,
    files: &[Compared],
) -> io::Result<()> {
    let named =
        |path: &str, error: io::Error| io::Error::new(error.kind(), format!("{path}: {error}"));
    let below = |path: &str| {
        let mut parts = Path::new(path).components();
        if path.is_empty() || !parts.all(|part| matches!(part, Component::Normal(_))) {
            let part = io::Error::other("the path holds a part that is no name");
            return Err(named(path, part));
        }
        Ok(copy.join(path))
    };
    for path in trees {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(below(path)?)
            .map_err(|error| named(path, error))?;
    }
    for (path, executable, bytes) in files {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if *executable { 0o777 } else { 0o666 })
            .open(below(path)?)
            .and_then(|mut file| file.write_all(bytes))
            .map_err(|error| named(path, error))?;
    }
    Ok(())
}

/// The options with which [`listed`] reads each blob at and below its paths, each tree at and
/// below them and each tree above them.
const WITH_TREES: &[&str] = &["-r", "-t"];

/// `listed` reads the entries of `commit` at `paths` with `git ls-tree -z --full-tree` and
/// `options`: with [`WITH_TREES`] each blob and each tree at, below and above a path, and with
/// no option the entry at each path alone, where no path lies below another.
fn listed(
    environ: &Environ,
    tree: &Path,
    commit: &Text,
    paths: &[String],
    options: &[&str],
) -> Result<Result<Held, String>, Ended> {
    let commit = argument(commit);
    let mut args: Vec<&OsStr> = ["ls-tree", "-z", "--full-tree"]
        .iter()
        .chain(options)
        .map(OsStr::new)
        .collect();
    args.push(&commit);
    args.push(OsStr::new("--"));
    args.extend(paths.iter().map(OsStr::new));
    Ok(git_read(environ, tree, &args)?.and_then(|listing| entries(&listing)))
}

/// `held` holds where the tree of `commit` holds an entry at `path`, a path of plain names, read
/// with one `git ls-tree -z --full-tree` whose output goes to an unlinked file in `tree`. Git
/// reads the commit's trees alone and lists no entry below a symbolic link, so the answer rests
/// on no entry of a worktree and follows no link of one.
///
/// # Errors
///
/// The inner error is a reason that refuses the row: a listing Git refuses or that [`entries`]
/// refuses, and a listing that holds a record of another path than `path`. The outer errors are
/// those of [`git_read`].
pub(super) fn held(
    environ: &Environ,
    tree: &Path,
    commit: &Text,
    path: &str,
) -> Result<Result<bool, String>, Ended> {
    let commit = argument(commit);
    let args = ["ls-tree", "-z", "--full-tree"].map(OsStr::new);
    let args = [&args[..], &[&commit, OsStr::new("--"), OsStr::new(path)]].concat();
    Ok(git_read(environ, tree, &args)?
        .and_then(|listing| entries(&listing))
        .and_then(|found| match found.keys().find(|name| *name != path) {
            Some(name) => Err(format!("unexpected git ls-tree record of {name}")),
            None => Ok(!found.is_empty()),
        }))
}

/// `entries` reads `listing`, the whole standard output of `git ls-tree -r -z`, into each path's
/// mode and object id.
///
/// # Errors
///
/// `entries` refuses a record that does not end in a NUL, a record of another form than a mode,
/// a space, a type, a space, a full object id, a tab and a path, a record whose type is `tree`
/// at another mode than [`TREE`] or whose mode is [`TREE`] at another type, and a second record
/// of one path.
pub(super) fn entries(listing: &str) -> Result<Held, String> {
    let other = || format!("unexpected git ls-tree listing {listing:?}");
    let mut found = Held::new();
    let mut rest = listing;
    while !rest.is_empty() {
        let (record, behind) = rest.split_once('\0').ok_or_else(other)?;
        rest = behind;
        let (entry, path) = record.split_once('\t').ok_or_else(other)?;
        let fields: Vec<&str> = entry.split(' ').collect();
        let [mode, kind, id] = fields[..] else {
            return Err(other());
        };
        if path.is_empty() || !crate::git::is_object_id(id) || (mode == TREE) != (kind == "tree") {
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

/// `whole` compares the inventory of `tree` at and below `chaos` with `held`, every tree and
/// every blob of `commit` there, and returns each file it compared.
///
/// # Errors
///
/// In this order: a `chaos/receipts` that `tree` lacks or holds as another entry than a
/// directory; a `chaos/receipts` that `held` lacks or holds as another entry than a tree; each
/// refusal of [`walked`]; the first blob of `held` that [`same`] refuses or whose receipt
/// [`evidenced`] refuses; the first tree of `held` where `tree` holds no directory; and the
/// first entry of `tree` that `held` lacks, a directory with no entry below it included.
pub(super) fn whole(tree: &Path, commit: &Text, held: &Held) -> Result<Vec<Compared>, String> {
    unlinked(tree, RECEIPTS)?;
    match fs::symlink_metadata(tree.join(RECEIPTS)) {
        Ok(status) if status.is_dir() => (),
        Ok(status) if status.is_symlink() => return Err(linked(RECEIPTS)),
        Ok(_) => return Err(unlisted("another entry than a directory")),
        Err(error) if ignored(&error) => return Err(unlisted("no entry")),
        Err(error) => return Err(format!("{RECEIPTS}: {error}")),
    }
    match held.get(RECEIPTS) {
        Some((mode, _)) if mode == TREE => (),
        Some((mode, _)) if mode == "120000" => return Err(linked(RECEIPTS)),
        found => {
            return Err(format!(
                "the commit {} holds {} at {RECEIPTS}, and the checkout a directory; the replay \
                 reads receipts only from a directory its commit holds",
                short(commit),
                found.map_or("no entry", |_| "another entry than a directory"),
            ));
        }
    }
    let mut found = BTreeMap::from([(CHAOS.to_owned(), Kind::Directory)]);
    walked(tree, CHAOS, &mut found)?;
    let mut files = Vec::new();
    for (path, (mode, id)) in held {
        if mode != TREE {
            let bytes = same(tree, commit, path, mode, id)?;
            evidenced(path, &bytes)?;
            found.remove(path);
            files.push((path.clone(), mode == EXECUTABLE, bytes));
        }
    }
    for (path, (mode, _)) in held {
        if mode == TREE && found.remove(path) != Some(Kind::Directory) {
            return Err(format!(
                "the checkout holds no directory at {path}, and the commit {} holds one there",
                short(commit)
            ));
        }
    }
    match found.first_key_value() {
        None => Ok(files),
        Some((path, Kind::File)) => Err(extra(commit, path)),
        Some((path, Kind::Directory)) => Err(format!(
            "the checkout holds the directory {path}, and the commit {} holds none there",
            short(commit)
        )),
    }
}

/// The kind of an entry [`walked`] accepts below `chaos/`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Directory,
    File,
}

/// `evidenced` reads `bytes`, the bytes of the worktree's file at `path`, where `path` is a
/// receipt the replay judges: `chaos/receipts/<run>/<name>.json` with another `<run>` than
/// `fences`. The replay hands the receipt's judge the evidence path `chaos/runs/<run id>` in a
/// copy of `chaos/`, or the run id itself where it starts with a slash, and resolves no `..`.
/// `evidenced` accepts a run id that names a path below `chaos/runs`: one that starts with no
/// slash and holds no part `..`. It reads the bytes as the replay does, as UTF-8 and with
/// [`json::parse`], and accepts a receipt the replay starts no judge for: bytes of no JSON, and
/// a document whose member `run` holds no string `run_id`.
///
/// # Errors
///
/// The receipt's path and its run id, where the run id names evidence outside `chaos/`.
fn evidenced(path: &str, bytes: &[u8]) -> Result<(), String> {
    let parts: Vec<&str> = path.split('/').collect();
    let judged = matches!(
        parts[..],
        [CHAOS, "receipts", run, name] if run != "fences" && name.ends_with(".json")
    );
    if !judged {
        return Ok(());
    }
    let Some(Value::Object(receipt)) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| json::parse(text).ok())
    else {
        return Ok(());
    };
    let Some(Value::Object(run)) = receipt.get("run") else {
        return Ok(());
    };
    let Some(Value::String(run_id)) = run.get("run_id") else {
        return Ok(());
    };
    let (slash, dot) = (u32::from('/'), u32::from('.'));
    let codes: Vec<u32> = run_id.code_points().collect();
    let outside = codes.first() == Some(&slash)
        || codes
            .split(|&code| code == slash)
            .any(|part| part == [dot, dot]);
    if outside {
        Err(format!(
            "{path} names the run {}, whose evidence lies outside {CHAOS}/, and the replay \
             judges evidence only of the tree it compares",
            run_id.repr()
        ))
    } else {
        Ok(())
    }
}

/// The directories above `name`, a path of plain names, from the top down.
pub(super) fn above(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('/').map(|(at, _)| &name[..at])
}

/// `unread` gives, for each of `names`, the first directory above it at which `held`, a listing
/// of `names` with trees, holds no tree. Git lists each tree it passes on the way to a path and
/// no entry of another type there, so the commit holds at such a directory a link, a file,
/// another entry that is no tree, or no entry. No path of the result lies below another.
pub(super) fn unread(held: &Held, names: &[String]) -> BTreeSet<String> {
    names
        .iter()
        .filter_map(|name| {
            above(name).find(|directory| held.get(*directory).is_none_or(|(mode, _)| mode != TREE))
        })
        .map(str::to_owned)
        .collect()
}

/// `sourced` compares `tree` at `names`, the paths of the judges' digest, with `held`: the
/// entries of `commit` at and below them with each tree above one, and the entry at each
/// directory of [`unread`]. The commit holds a directory or no entry at each directory above a
/// name, and a file or no entry at the name. `tree` holds a directory at each directory the
/// commit holds above a name and no entry at the first one the commit lacks, the commit's blob
/// at a name, and no entry at a name the commit lacks. `sourced` returns each file it compared.
///
/// # Errors
///
/// An entry of `held` below one of `names`. Then for each name in turn: the refusal of
/// [`unlinked`]; the first directory above it where `commit` holds a symbolic link or another
/// entry than a directory, or holds a directory where `tree` holds another entry than one; a
/// name `commit` holds as a directory; a name whose blob [`same`] refuses; a name that `tree`
/// holds and `commit` lacks; and the first directory above the name that one of `commit` and
/// `tree` holds and the other lacks.
pub(super) fn sourced(
    tree: &Path,
    commit: &Text,
    held: &Held,
    names: &[String],
) -> Result<Vec<Compared>, String> {
    let directories: BTreeSet<&str> = names.iter().flat_map(|name| above(name)).collect();
    let below = held
        .keys()
        .find(|path| !names.contains(path) && !directories.contains(path.as_str()));
    if let Some(path) = below {
        return Err(format!(
            "the commit {} holds {path} below a path the replay reads as a file",
            short(commit)
        ));
    }
    let mut files = Vec::new();
    for name in names {
        unlinked(tree, name)?;
        // The first directory above `name` that one of the commit and the checkout holds and
        // the other lacks. It refuses behind the name's own entry, whose reasons name the file.
        let mut differs = None;
        for directory in above(name) {
            let found = match fs::symlink_metadata(tree.join(directory)) {
                Ok(status) => Some(status),
                Err(error) if ignored(&error) => None,
                Err(error) => return Err(format!("{directory}: {error}")),
            };
            match held.get(directory) {
                None => {
                    if found.is_some() && differs.is_none() {
                        differs = Some(format!(
                            "the checkout holds {directory}, above {name}, and the commit {} \
                             holds no entry there",
                            short(commit)
                        ));
                    }
                    break;
                }
                Some((mode, _)) if mode == TREE => match found {
                    Some(status) if status.is_dir() => (),
                    Some(_) => {
                        return Err(format!(
                            "the checkout holds another entry than a directory at {directory}, \
                             above {name}, and the commit {} holds a directory there",
                            short(commit)
                        ));
                    }
                    None if differs.is_none() => {
                        differs = Some(format!(
                            "the checkout holds no directory at {directory}, above {name}, and \
                             the commit {} holds one there",
                            short(commit)
                        ));
                    }
                    None => (),
                },
                Some((mode, _)) => {
                    return Err(format!(
                        "the commit {} holds {} at {directory}, above {name}, and the replay \
                         reads a judged source only below directories of its commit",
                        short(commit),
                        if mode == "120000" {
                            "a symbolic link"
                        } else {
                            "another entry than a directory"
                        }
                    ));
                }
            }
        }
        match held.get(name) {
            Some((mode, _)) if mode == TREE => {
                return Err(format!(
                    "the commit {} holds a directory at {name}, a path the replay reads as a file",
                    short(commit)
                ));
            }
            Some((mode, id)) => {
                let bytes = same(tree, commit, name, mode, id)?;
                files.push((name.clone(), mode == EXECUTABLE, bytes));
            }
            None => match fs::symlink_metadata(tree.join(name)) {
                Err(error) if ignored(&error) => (),
                Err(error) => return Err(format!("{name}: {error}")),
                Ok(status) if status.is_symlink() => return Err(linked(name)),
                Ok(_) => return Err(extra(commit, name)),
            },
        }
        if let Some(reason) = differs {
            return Err(reason);
        }
    }
    Ok(files)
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

/// `walked` adds each directory and each regular file below `directory` of `tree` to `found`,
/// by its path from `tree`, and follows no link.
///
/// # Errors
///
/// The first entry that is a symbolic link, the first that is no regular file and no directory,
/// a name that is not UTF-8, and the directory and the error of a listing that fails.
fn walked(tree: &Path, directory: &str, found: &mut BTreeMap<String, Kind>) -> Result<(), String> {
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
            found.insert(path, Kind::Directory);
        } else if kind.is_symlink() {
            return Err(linked(&path));
        } else if kind.is_file() {
            found.insert(path, Kind::File);
        } else {
            return Err(format!(
                "{path}: the checkout's entry is no regular file and no directory"
            ));
        }
    }
    Ok(())
}

/// `same` compares the entry of `tree` at `path` with the blob `id` of `commit`, whose mode there
/// is `mode`: the bytes of a regular file, opened once without following a link. It returns the
/// bytes it hashed.
///
/// # Errors
///
/// A `mode` of a symbolic link or of another entry than a file, a `path` that `tree` lacks, holds
/// as a symbolic link or as another entry than a regular file, bytes that hash to another blob,
/// and the path and the error of a read that fails.
fn same(tree: &Path, commit: &Text, path: &str, mode: &str, id: &str) -> Result<Vec<u8>, String> {
    match mode {
        "100644" | EXECUTABLE => (),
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
        Ok(bytes)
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
