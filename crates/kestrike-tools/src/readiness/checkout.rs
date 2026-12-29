//! `git::drained` reads both output streams of each `git` child of [`modified_files`] and of
//! [`stored_bytes`] until the child exits.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt::Write;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};

use crate::environ::{self, Environ};
use crate::git::{self, drained};
use crate::hardware_host::{RevisionError, git_revision};
use crate::hit_gate::{Refusal, Seen, found_no_room};
use crate::paths::pure_bytes;
use crate::python;
use crate::red_green::tree::{EXECUTABLE, FILE, named_entries};
use crate::text::{Text, strip_str, text};

/// The look [`drained`] calls for a child's status while none is known.
type Look<'a> = &'a mut dyn FnMut(&mut Child) -> io::Result<Option<ExitStatus>>;

/// `checkout_commit` returns the commit of the checkout at `top` as [`git_revision`] reads it in
/// `environ`. `checkout_commit` normalizes `top` lexically for `git_revision`: it drops empty and `.`
/// components and retains `..` and each link's name; exactly two leading slashes stay as `//` while
/// one or three or more stand as `/`, and a relative path with no component left is `.`.
///
/// # Errors
///
/// A `git` that exits other than 0 with both outputs in UTF-8 is a refusal: `the checkout's commit
/// cannot be read: ` and the text of [`RevisionError::Exited`]. Output that is no UTF-8 on either
/// stream is a fault whatever the exit code, and so are a `git` that cannot start or be waited on and
/// a refused environment, each with the text of its [`RevisionError`]. Where a buffer for an output
/// of `git` finds no room, the fault is [`Refusal::unfit`], which holds no sentence.
pub fn checkout_commit(top: &Path, environ: &Environ) -> Result<String, Refusal> {
    git_revision(&pure(top), environ).map_err(unrevised)
}

/// `unrevised` is the refusal or the fault of [`checkout_commit`] for `error`.
fn unrevised(error: RevisionError) -> Refusal {
    match &error {
        RevisionError::Exited { .. } => Refusal::refused(text!(
            "the checkout's commit cannot be read: ",
            error.to_string()
        )),
        RevisionError::Start(cause) if found_no_room(cause) => Refusal::unfit(),
        RevisionError::Start(_) | RevisionError::Undecodable => {
            Refusal::fault(text!(error.to_string()))
        }
    }
}

/// `modified_files` returns the names from two `git` commands at `root`: each line of
/// `git status --porcelain --untracked-files=no` after its first three bytes, and each entry of
/// `git ls-files -v -z` after its first two bytes whose tag differs from `H`, which covers entries
/// marked assume-unchanged or skip-worktree. [`Text::from_os`] decodes each name as UTF-8, with each
/// byte outside a well-formed sequence as its escape surrogate, and the list holds each name once, in
/// [`Text`]'s order.
///
/// [`git::spawned`] starts each child as `git --no-optional-locks -C <root> <args>`, with `root` spelled as
/// [`checkout_commit`] spells `top`, the variables of `environ`, the caller's standard input and working
/// directory, and a pipe for each output; the second starts once the first exits 0. A `GIT_DIR` in
/// `environ` selects the repository and its index, and a `GIT_WORK_TREE` selects the working tree `git`
/// compares with that index. The status child also runs with `-c core.fsmonitor=false` and
/// `GIT_NO_REPLACE_OBJECTS=1`, which turn off the clone's file monitor and its replace refs for
/// that comparison. Each child can run indefinitely,
/// and `modified_files` holds every byte of each child's standard output and standard error in
/// memory.
///
/// # Errors
///
/// The refusal starts with `the checkout's state cannot be read: `, followed by the system error
/// where a child fails to start or `git::drained` fails, `the exit status of git <command> was lost`
/// where `git::drained` returns no status, and `git <command> exited <code>: ` with the child's
/// standard error, stripped, where the code differs from 0. The code of a signal is its number
/// negated, and `modified_files` decodes standard error as UTF-8 and renders each invalid byte as `\x`
/// and two lowercase hexadecimal digits. If `git::drained` fails before any status is lost,
/// `modified_files` calls [`Child::try_wait`] once, and kills and reaps the child where that call
/// returns `Ok(None)` or an error other than `ECHILD`; a failed kill or wait replaces the read's error
/// in the refusal. Where a buffer for a child's output finds no room and no kill or wait fails, the
/// error is [`Refusal::unfit`], which holds no sentence. A name of `environ` that holds `=` after its first byte makes `modified_files`
/// return a fault before it spawns `git`. A NUL byte in `root`, or in a name of `environ` or the
/// first value of that name, which the standard library refuses at the spawn, is a fault; a later
/// value of a repeated name reaches no child. A stop is the fault `process stopped by delivery of
/// signal ` and the signal's number, and another status that is neither an exit nor a signal's end
/// the fault `invalid wait status: ` and the raw status, each returned once `git::drained` has killed
/// and reaped the child.
pub fn modified_files(root: &Path, environ: &Environ) -> Result<Vec<Text>, Refusal> {
    listed(root, environ, &mut Child::try_wait)
}

/// `listed` is [`modified_files`] with `look` as the look [`drained`] calls for each child.
fn listed(root: &Path, environ: &Environ, look: Look<'_>) -> Result<Vec<Text>, Refusal> {
    environ::check(environ).map_err(|error| Refusal::fault(text!(error.to_string())))?;
    let root = pure(root);
    let mut names = BTreeSet::new();
    {
        let mut apart = environ.clone();
        environ::set(&mut apart, "GIT_NO_REPLACE_OBJECTS", "1".into());
        let changed = printed(
            &root,
            &apart,
            look,
            &["-c", "core.fsmonitor=false"],
            &["status", "--porcelain", "--untracked-files=no"],
        )?;
        for line in lines(&changed) {
            names.insert(named(line.get(3..).unwrap_or_default()));
        }
    }
    let entries = printed(&root, environ, look, &[], &["ls-files", "-v", "-z"])?;
    for entry in entries.split(|&byte| byte == 0) {
        if entry.first().is_some_and(|&tag| tag != b'H') {
            names.insert(named(entry.get(2..).unwrap_or_default()));
        }
    }
    Ok(names.into_iter().collect())
}

fn named(bytes: &[u8]) -> Text {
    Text::from_os(OsStr::from_bytes(bytes))
}

/// `stored_bytes` checks the blob IDs in `reads` against the entries at the corresponding paths
/// in `revision`. It lists the commit's tree with `git ls-tree -r -z --full-tree <revision>`
/// under `GIT_NO_REPLACE_OBJECTS=1`, which gives the commit's own entries under a replace ref. A
/// path the tree lacks passes where `git ls-files -z` lists no index entry for it or each read
/// of it found no file.
/// `stored_bytes` returns `Ok(())` before starting Git when `reads` is empty.
///
/// # Errors
///
/// `stored_bytes` reports the first failing path in [`Text`] order and appends `: judge reads the
/// revision's own bytes` to the refusal.
pub fn stored_bytes(
    root: &Path,
    environ: &Environ,
    revision: &str,
    reads: &[Seen],
) -> Result<(), Refusal> {
    const OWN: &str = ": judge reads the revision's own bytes";
    let mut read: BTreeMap<Text, BTreeSet<Option<&str>>> = BTreeMap::new();
    for (path, blob) in reads {
        let path = Text::from_os(path.as_os_str());
        read.entry(path).or_default().insert(blob.as_deref());
    }
    if read.is_empty() {
        return Ok(());
    }
    environ::check(environ).map_err(|error| Refusal::fault(text!(error.to_string())))?;
    let root = pure(root);
    let mut apart = environ.clone();
    environ::set(&mut apart, "GIT_NO_REPLACE_OBJECTS", "1".into());
    let look: Look<'_> = &mut Child::try_wait;
    let tree = ["ls-tree", "-r", "-z", "--full-tree", revision];
    let listed = printed(&root, &apart, look, &[], &tree)?;
    let stored = named_entries(&listed).map_err(|record| {
        Refusal::fault(text!(
            "git ls-tree printed a record of another form: ",
            escaped(&record.0)
        ))
    })?;
    let mut tracked: Option<BTreeSet<Text>> = None;
    for (path, blobs) in &read {
        let Some(entry) = stored.get(path) else {
            if blobs.iter().all(Option::is_none) {
                continue;
            }
            if tracked.is_none() {
                let names = printed(&root, environ, look, &[], &["ls-files", "-z"])?;
                tracked = Some(names.split(|&byte| byte == 0).map(named).collect());
            }
            if tracked.as_ref().is_some_and(|names| names.contains(path)) {
                return Err(Refusal::refused(text!(
                    "judge read ",
                    path.repr(),
                    ", which the index tracks and commit ",
                    revision,
                    " does not hold",
                    OWN
                )));
            }
            continue;
        };
        let regular = entry.mode == FILE || entry.mode == EXECUTABLE;
        let differs = |blob: &&Option<&str>| !regular || blob.is_none_or(|blob| entry.id != blob);
        let Some(blob) = blobs.iter().find(differs) else {
            continue;
        };
        let found = match blob {
            Some(blob) => text!("judge read ", path.repr(), " as blob ", *blob),
            None => text!("judge found no file at ", path.repr()),
        };
        let held = match regular {
            true => text!("blob ", entry.id),
            false => text!("an entry of mode ", entry.mode),
        };
        return Err(Refusal::refused(text!(
            found,
            " and commit ",
            revision,
            " stores ",
            held,
            " at that path",
            OWN
        )));
    }
    Ok(())
}

fn pure(path: &Path) -> PathBuf {
    PathBuf::from(OsString::from_vec(pure_bytes(path.as_os_str().as_bytes())))
}

/// `lines` splits `bytes` at each line feed, each carriage return and each carriage return with the
/// line feed behind it. A break at the end of `bytes` ends the last line and opens no further one.
fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = bytes;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let Some(at) = rest.iter().position(|&byte| matches!(byte, b'\n' | b'\r')) else {
            return Some(std::mem::take(&mut rest));
        };
        let line = &rest[..at];
        let pair = rest[at] == b'\r' && rest.get(at + 1) == Some(&b'\n');
        rest = &rest[at + 1 + usize::from(pair)..];
        Some(line)
    })
}

/// `printed` returns the standard output of the `git` child for `args`. The first of `args` names the
/// command in the refusals for a lost status and for an exit other than 0.
fn printed(
    root: &Path,
    environ: &Environ,
    look: Look<'_>,
    settings: &[&str],
    args: &[&str],
) -> Result<Vec<u8>, Refusal> {
    let unreadable =
        |reason: Text| Refusal::refused(text!("the checkout's state cannot be read: ", reason));
    let spawned = git::spawned(environ, "git", |git| {
        git.arg("--no-optional-locks")
            .arg("-C")
            .arg(root)
            .args(settings)
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let mut child = spawned.map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidInput && error.raw_os_error().is_none() {
            Refusal::fault(text!(error.to_string()))
        } else {
            unreadable(text!(error.to_string()))
        }
    })?;
    let mut lost = false;
    let mut looked = |child: &mut Child| {
        let found = look(child);
        lost |= found
            .as_ref()
            .is_err_and(|error| error.raw_os_error() == Some(libc::ECHILD));
        found
    };
    let (status, printed, said) = match drained(&mut child, &mut looked) {
        Ok(read) => read,
        Err(error) if lost => return Err(undrained(&error)),
        Err(error) => {
            let error = ended(&mut child).err().unwrap_or(error);
            return Err(undrained(&error));
        }
    };
    let Some(status) = status else {
        return Err(unreadable(text!(
            "the exit status of git ",
            args[0],
            " was lost"
        )));
    };
    if let Some(signal) = status.stopped_signal() {
        return Err(Refusal::fault(text!(
            "process stopped by delivery of signal ",
            signal
        )));
    }
    if status.code().is_none() && status.signal().is_none() {
        return Err(Refusal::fault(text!(
            "invalid wait status: ",
            status.into_raw()
        )));
    }
    let code = python::returncode(status);
    if code != 0 {
        return Err(unreadable(text!(
            "git ",
            args[0],
            " exited ",
            code,
            ": ",
            strip_str(&escaped(&said))
        )));
    }
    Ok(printed)
}

/// `undrained` is the refusal for `error`, a failed read of a child's outputs or the failed kill or
/// wait that stands in its place: `the checkout's state cannot be read: ` and the error, or
/// [`Refusal::unfit`], which builds no sentence, where a buffer for an output found no room.
fn undrained(error: &io::Error) -> Refusal {
    if found_no_room(error) {
        return Refusal::unfit();
    }
    Refusal::refused(text!(
        "the checkout's state cannot be read: ",
        error.to_string()
    ))
}

/// `ended` returns `Ok(())` where `child.try_wait()` reports a status, a stop included, or `ECHILD`;
/// a child it finds stopped stays stopped and unreaped. Otherwise it
/// calls `child.kill()` and then `child.wait()`. A wait error takes precedence over a kill error;
/// `ESRCH` from the kill and `ECHILD` from the wait count as success.
fn ended(child: &mut Child) -> io::Result<()> {
    match child.try_wait() {
        Ok(Some(_)) => return Ok(()),
        Err(error) if error.raw_os_error() == Some(libc::ECHILD) => return Ok(()),
        Ok(None) | Err(_) => {}
    }
    let killed = child.kill().or_else(|error| match error.raw_os_error() {
        Some(libc::ESRCH) => Ok(()),
        _ => Err(error),
    });
    let waited = child
        .wait()
        .map(drop)
        .or_else(|error| match error.raw_os_error() {
            Some(libc::ECHILD) => Ok(()),
            _ => Err(error),
        });
    waited.and(killed)
}

fn escaped(bytes: &[u8]) -> String {
    let mut text = String::new();
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        for byte in chunk.invalid() {
            let _ = write!(text, "\\x{byte:02x}");
        }
    }
    text
}

#[cfg(test)]
#[path = "checkout_tests.rs"]
mod tests;
