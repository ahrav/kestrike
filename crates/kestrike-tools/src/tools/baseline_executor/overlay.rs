//! The start tree and what is laid over it. [`laid`] makes the start tree as a worktree of the checkout
//! at the kind's start commit, with no hook run, refuses a tree in which a link stands on a path it
//! is about to write (`unlinked`), writes each file that `head` holds under the kind's
//! module into it, copies the start form over the cell's form and adds the one line that declares the
//! module. It then holds the tree to four checks: the tree's commit, the one changed file with its one
//! added line, the tree's status with its ignored entries, and each file of the module as a regular
//! file that holds `head`'s
//! blob. A tree that passes was the start commit with the overlay and nothing else, as the checkout's
//! own Git read it, when the checks read it: they are reads made ahead of the build, by each path's
//! name, and hold out no writer that changes the tree behind them. Each Git of these reads starts with the hooks' path at `/dev/null`, as a
//! configuration value of its environment, and with no optional lock (`environment::children`), and
//! the tool refuses a Git too old to read that value ahead of them (`environment::supported`), so
//! a read that refreshes the tree's index runs no hook of
//! the checkout's hooks' directory in the tree behind the entries it has collected. Two things inside
//! the checkout stay the operator's: a checkout filter that the
//! checkout's configuration and attributes name converts tracked files at the worktree's making, and
//! the checks read the tree through the same filter; and an exclude rule of the checkout that covers
//! a file of the overlay makes the status check refuse.

use std::ffi::OsStr;
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use super::kind::Kind;
use super::repository::{bytes, text, whole, words};
use crate::environ::Environ;

/// A regular file that `head` holds under the kind's module.
struct Listed {
    /// The file's path below the checkout's top level.
    path: String,
    /// The id of the file's blob in `head`.
    id: String,
    executable: bool,
}

fn failed(path: &Path, error: &io::Error) -> String {
    format!("{}: {:?}", path.display(), error.kind())
}

/// `listed` reads the files of the kind's module from `head`'s tree.
///
/// # Errors
///
/// Git's refusal, and `PATH is no regular file of head's module` for an entry that is a link or a
/// commit of another repository.
fn listed(
    kind: &Kind<'_>,
    top: &Path,
    head: &str,
    children: &Environ,
) -> Result<Vec<Listed>, String> {
    let read = words(["ls-tree", "-r", "-z", head, "--", kind.module]);
    let listing = text(children, top, &read)?;
    let entries = listing.split_terminator('\0').map(|entry| {
        let (facts, path) = entry.split_once('\t').unwrap_or((entry, ""));
        let mut facts = facts.split(' ');
        let fact = [facts.next(), facts.next(), facts.next(), facts.next()];
        match fact {
            [
                Some(mode @ ("100644" | "100755")),
                Some("blob"),
                Some(id),
                None,
            ] => Ok(Listed {
                path: path.to_owned(),
                id: id.to_owned(),
                executable: mode == "100755",
            }),
            _ => Err(format!("{path} is no regular file of head's module")),
        }
    });
    entries.collect()
}

/// `declared` adds the kind's line to the start tree's file of test modules, behind each line that
/// is the line the kind names.
fn declared(kind: &Kind<'_>, tree: &Path) -> Result<(), String> {
    let path = tree.join(kind.tests);
    let before = fs::read_to_string(&path).map_err(|error| failed(&path, &error))?;
    let mut after = String::with_capacity(before.len() + kind.added.len() + 1);
    for line in before.split_inclusive('\n') {
        after.push_str(line);
        match line.strip_suffix('\n') {
            Some(whole) if whole == kind.behind => {
                after.push_str(kind.added);
                after.push('\n');
            }
            None if line == kind.behind => {
                after.push('\n');
                after.push_str(kind.added);
            }
            _ => {}
        }
    }
    fs::write(&path, after).map_err(|error| failed(&path, &error))
}

/// `checked` holds the start tree at `tree` to the overlay of `head`. Its checks are reads made
/// ahead of the build, each by a path's name: they say what stood in the tree when they read it and
/// hold no writer out that changes the tree behind them.
///
/// # Errors
///
/// Git's refusal of a read, the refusal of [`listed`], and one refusal for each check: `the start
/// tree is at another commit`, `the tests' file gained another change than the one line`, `the added
/// line is not the module's`, the status read's command with Git's words where Git warns beside its
/// answer, as of a directory it could not open, since such a status lists less than the tree holds,
/// `the start tree's status is not the overlay's`, `PATH is no regular
/// file of the start tree` for a file of the module whose entry in the start tree is a link or
/// another entry than a regular file, read with no link followed, and `PATH is not head's
/// blob of FROM` for a file of the module whose bytes are not the blob `head` holds at `FROM`, which
/// is the start form for the cell's form and `PATH` for every other file. The status is read with
/// its ignored entries, each file by itself, so a file that an exclude rule covers refuses the tree
/// as an untracked one does: Cargo reads such a file where it stands in the tree. The status lists
/// a link at a file's path as it lists a file, and the hash read follows a link, so the entry's
/// type is read by itself, ahead of the hash read.
pub(super) fn checked(
    kind: &Kind<'_>,
    top: &Path,
    head: &str,
    tree: &Path,
    children: &Environ,
) -> Result<(), String> {
    let listed = listed(kind, top, head, children)?;
    let at = text(children, tree, &words(["rev-parse", "HEAD"]))?;
    if at.trim_end() != kind.start {
        return Err("the start tree is at another commit".to_owned());
    }
    let counted = text(children, tree, &words(["diff", "--numstat"]))?;
    if counted != format!("1\t0\t{}\n", kind.tests) {
        return Err("the tests' file gained another change than the one line".to_owned());
    }
    let changed = text(children, tree, &words(["diff"]))?;
    let added = format!("+{}", kind.added);
    if !changed.lines().any(|line| line == added) {
        return Err("the added line is not the module's".to_owned());
    }
    let read = words([
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--ignored",
        "-z",
    ]);
    let status = whole(children, tree, &read)?;
    let mut found: Vec<&str> = status.split_terminator('\0').collect();
    found.sort_unstable();
    let mut expected = vec![format!(" M {}", kind.tests)];
    expected.extend(listed.iter().map(|file| format!("?? {}", file.path)));
    expected.sort_unstable();
    if found != expected {
        return Err("the start tree's status is not the overlay's".to_owned());
    }
    let files: Vec<_> = listed.iter().map(|file| tree.join(&file.path)).collect();
    for (file, entry) in listed.iter().zip(&files) {
        let regular = fs::symlink_metadata(entry).is_ok_and(|entry| entry.file_type().is_file());
        if !regular {
            return Err(format!(
                "{} is no regular file of the start tree",
                file.path
            ));
        }
    }
    let mut hash = words(["hash-object", "--no-filters", "--"]).to_vec();
    hash.extend(files.iter().map(|file| file.as_os_str()));
    let hashed = text(children, top, &hash)?;
    let [form, start_form] = kind.form.map(|name| format!("{}/{name}", kind.module));
    let mut ids = hashed.lines();
    for file in &listed {
        let from = match file.path == form {
            true => &start_form,
            false => &file.path,
        };
        let held = listed.iter().find(|other| other.path == *from);
        if ids.next() != held.map(|other| other.id.as_str()) {
            return Err(format!("{} is not head's blob of {from}", file.path));
        }
    }
    Ok(())
}

/// `laid` makes `tree` as a worktree of the checkout at `top`, at the kind's start commit, lays the
/// overlay of `head` over it ([`overlaid`]) and holds the tree to the four checks of [`checked`]. `tree` names no
/// entry, which the caller has read, and stays the caller's alone, with each directory above it,
/// until the tool returns. The worktree is made with the hooks' path at `/dev/null` on
/// Git's command line, beside the same value in the environment of every child, so no hook of a
/// hooks' directory, the checkout's or the caller's, runs at its checkout and writes into the tree.
/// Behind its release check the tool starts no Git older than the release that reads the
/// environment's value
/// (`environment::supported`), and the command line states the same value once more.
///
/// # Errors
///
/// Git's refusal of the worktree, and the refusals of [`overlaid`]. A refusal behind the
/// worktree's making leaves the start tree where it stands.
pub(super) fn laid(
    kind: &Kind<'_>,
    top: &Path,
    head: &str,
    tree: &Path,
    children: &Environ,
) -> Result<(), String> {
    let add = words([
        "-c",
        "core.hooksPath=/dev/null",
        "worktree",
        "add",
        "--detach",
    ]);
    let made = [&add[..], &[tree.as_os_str(), OsStr::new(kind.start)]].concat();
    bytes(children, top, &made)?;
    overlaid(kind, top, head, tree, children)
}

/// `unlinked` refuses a start tree in which a write of the overlay would leave the tree or change
/// an entry the overlay did not make, ahead of the first write. Each entry is read with
/// `fs::symlink_metadata`, so no link is followed at its name. The kind's module is new behind the
/// start commit, so nothing stands at its path and the overlay makes the module's directory itself:
/// every file of the module is then written into a directory the overlay made. The overlay rewrites
/// the file of test modules where it stands, so a second name of that file, inside the tree or
/// outside it, would read the rewritten bytes: the file is held to one name. These are reads by
/// name of the tree as it stands when they are made, and hold out no writer that changes the tree
/// behind them.
///
/// # Errors
///
/// `TREE is no directory` for a tree's root that is a link or another entry than a directory;
/// `PATH is a link in the start tree` for a directory between the tree and the module's parent that
/// is a link; `PATH stands in the start tree` for an entry of any kind at the module's path; `PATH is
/// no regular file of the start tree` for a file of test modules that is a link or another entry
/// than a regular file, or that cannot be read; `PATH has a second name` for a file of test modules
/// that is a regular file with another count of names than one; and the path with the error's kind
/// for the tree's root, a directory above the module or the module's path where it cannot be read,
/// but for a directory above the module that is absent, which the overlay makes.
fn unlinked(kind: &Kind<'_>, tree: &Path) -> Result<(), String> {
    match fs::symlink_metadata(tree) {
        Ok(root) if root.file_type().is_dir() => {}
        Ok(_) => return Err(format!("{} is no directory", tree.display())),
        Err(error) => return Err(failed(tree, &error)),
    }
    let module = Path::new(kind.module);
    let mut above = std::path::PathBuf::new();
    for part in module.parent().into_iter().flat_map(Path::components) {
        above.push(part);
        let at = tree.join(&above);
        match fs::symlink_metadata(&at) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(failed(&at, &error)),
            Ok(entry) if entry.file_type().is_symlink() => {
                return Err(format!("{} is a link in the start tree", above.display()));
            }
            Ok(_) => {}
        }
    }
    let at = tree.join(module);
    match fs::symlink_metadata(&at) {
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(failed(&at, &error)),
        Ok(_) => return Err(format!("{} stands in the start tree", kind.module)),
    }
    match fs::symlink_metadata(tree.join(kind.tests)) {
        Ok(entry) if entry.file_type().is_file() && entry.nlink() == 1 => Ok(()),
        Ok(entry) if entry.file_type().is_file() => {
            Err(format!("{} has a second name", kind.tests))
        }
        _ => Err(format!(
            "{} is no regular file of the start tree",
            kind.tests
        )),
    }
}

/// `overlaid` lays the overlay of `head` over the start tree at `tree`, a worktree at the kind's
/// start commit, and holds the tree to the four checks of [`checked`]: behind the refusals of
/// [`unlinked`], which come ahead of its first write, it writes each file of the module from its
/// blob, copies the start form over the cell's form and adds the module's line. It writes by each
/// path's name: [`unlinked`] refuses a link that stands on one of those paths when the writes
/// start, and holds out no writer that changes a directory of the tree between that read and a
/// write.
///
/// # Errors
///
/// The refusals of [`unlinked`], Git's refusal of a read, the path and the error's kind for a file
/// that cannot be read or written, and the refusals of [`listed`] and [`checked`].
pub(super) fn overlaid(
    kind: &Kind<'_>,
    top: &Path,
    head: &str,
    tree: &Path,
    children: &Environ,
) -> Result<(), String> {
    unlinked(kind, tree)?;
    let listed = listed(kind, top, head, children)?;
    for file in &listed {
        let blob = bytes(children, top, &words(["cat-file", "blob", &file.id]))?;
        let path = tree.join(&file.path);
        let directory = path.parent().unwrap_or(tree);
        fs::create_dir_all(directory).map_err(|error| failed(directory, &error))?;
        fs::write(&path, blob).map_err(|error| failed(&path, &error))?;
        if file.executable {
            fs::set_permissions(&path, Permissions::from_mode(0o755))
                .map_err(|error| failed(&path, &error))?;
        }
    }
    let [form, start_form] = kind.form.map(|name| tree.join(kind.module).join(name));
    fs::copy(&start_form, &form).map_err(|error| failed(&start_form, &error))?;
    declared(kind, tree)?;
    checked(kind, top, head, tree, children)
}
