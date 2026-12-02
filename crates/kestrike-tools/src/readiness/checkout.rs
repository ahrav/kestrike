//! `git::drained` reads both output streams of each `git` child of [`modified_files`] until the child
//! exits.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fmt::Write;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Child, ExitStatus, Stdio};

use crate::environ::{self, Environ};
use crate::git::{command, drained};
use crate::hardware_host::{RevisionError, git_revision};
use crate::hit_gate::Refusal;
use crate::python;
use crate::text::{Text, strip_str, text};

/// The look [`drained`] calls for a child's status while none is known.
type Look<'a> = &'a mut dyn FnMut(&mut Child) -> io::Result<Option<ExitStatus>>;

/// `checkout_commit` returns the commit of the checkout at `top` as [`git_revision`] reads it in
/// `environ`.
///
/// # Errors
///
/// A `git` that exits other than 0 is a refusal: `the checkout's commit cannot be read: ` and the
/// text of [`RevisionError::Exited`]. A `git` that cannot start or be waited on, a refused
/// environment and output that is no UTF-8 are faults with the text of their [`RevisionError`].
pub fn checkout_commit(top: &Path, environ: &Environ) -> Result<String, Refusal> {
    git_revision(top, environ).map_err(|error| match error {
        RevisionError::Exited { .. } => Refusal::refused(text!(
            "the checkout's commit cannot be read: ",
            error.to_string()
        )),
        RevisionError::Start(_) | RevisionError::Undecodable => {
            Refusal::fault(text!(error.to_string()))
        }
    })
}

/// `modified_files` returns the names from two `git` commands at `root`: each line of
/// `git status --porcelain --untracked-files=no` after its first three bytes, and each entry of
/// `git ls-files -v -z` after its first two bytes whose tag differs from `H`, which covers entries
/// marked assume-unchanged or skip-worktree. [`Text::from_os`] decodes each name, and the list holds
/// each name once, in [`Text`]'s order.
///
/// [`command`] starts each child as `git --no-optional-locks -C <root> <args>` with the variables of
/// `environ`, the caller's standard input and working directory, and a pipe for each output; the
/// second starts once the first exits 0. A `GIT_DIR` or `GIT_WORK_TREE` in `environ` selects the
/// repository `git` reads.
///
/// # Errors
///
/// The refusal starts with `the checkout's state cannot be read: `, followed by the system error
/// where a child fails to start or `git::drained` fails, `the exit status of git <command> was lost`
/// where `git::drained` returns no status, and `git <command> exited <code>: ` with the child's
/// standard error, stripped, where the code differs from 0. The code of a signal is its number
/// negated, and `modified_files` decodes standard error as UTF-8 and renders each invalid byte as `\x`
/// and two lowercase hexadecimal digits. If `git::drained` fails before any status is lost,
/// `modified_files` kills and reaps the child, and a failed kill or wait replaces the read's error in
/// the refusal. A name of `environ` that holds `=` after its first byte is a fault, and no `git`
/// starts.
pub fn modified_files(root: &Path, environ: &Environ) -> Result<Vec<Text>, Refusal> {
    listed(root, environ, &mut Child::try_wait)
}

/// `listed` is [`modified_files`] with `look` as the look [`drained`] calls for each child.
fn listed(root: &Path, environ: &Environ, look: Look<'_>) -> Result<Vec<Text>, Refusal> {
    environ::check(environ).map_err(|error| Refusal::fault(text!(error.to_string())))?;
    let changed = printed(
        root,
        environ,
        look,
        &["status", "--porcelain", "--untracked-files=no"],
    )?;
    let entries = printed(root, environ, look, &["ls-files", "-v", "-z"])?;
    let mut names = BTreeSet::new();
    for line in lines(&changed) {
        names.insert(named(line.get(3..).unwrap_or_default()));
    }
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

/// `lines` splits `bytes` at each line feed, each carriage return and each carriage return with the
/// line feed behind it. A break at the end of `bytes` ends the last line and opens no further one.
fn lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut rest = bytes;
    while let Some(at) = rest.iter().position(|&byte| matches!(byte, b'\n' | b'\r')) {
        lines.push(&rest[..at]);
        let pair = rest[at] == b'\r' && rest.get(at + 1) == Some(&b'\n');
        rest = &rest[at + 1 + usize::from(pair)..];
    }
    if !rest.is_empty() {
        lines.push(rest);
    }
    lines
}

/// `printed` returns the standard output of the `git` child for `args`. The first of `args` names the
/// command in the refusals for a lost status and for an exit other than 0.
fn printed(
    root: &Path,
    environ: &Environ,
    look: Look<'_>,
    args: &[&str],
) -> Result<Vec<u8>, Refusal> {
    let unreadable =
        |reason: Text| Refusal::refused(text!("the checkout's state cannot be read: ", reason));
    let mut git = command(environ, "git");
    git.arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = git
        .spawn()
        .map_err(|error| unreadable(text!(error.to_string())))?;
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
        Err(error) if lost => return Err(unreadable(text!(error.to_string()))),
        Err(error) => {
            let error = ended(&mut child).err().unwrap_or(error);
            return Err(unreadable(text!(error.to_string())));
        }
    };
    let Some(status) = status else {
        return Err(unreadable(text!(
            "the exit status of git ",
            args[0],
            " was lost"
        )));
    };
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

/// `ended` kills `child` and then reaps it. Its error is the wait's where the wait fails, and
/// otherwise the kill's; `ESRCH` from the kill and `ECHILD` from the wait count as success.
fn ended(child: &mut Child) -> io::Result<()> {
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
