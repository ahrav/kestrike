//! The measurement records check uses [`git_show`] to read a blob at a commit, [`prior_log`] to read the
//! base revision log and [`tracked`] to list tracked files.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Arc;
use std::time::Duration;

use super::child::{Ended, command_within, startable};
use super::lister::Listed;
use super::vocabulary::{KINDS, RECORDS_PATH};
use crate::environ::{self, Environ, first_of_each};
use crate::hit_gate::{self, READ_LIMIT, Refusal};
use crate::json::{Integer, Value};
use crate::python::{int, returncode};
use crate::text::{Text, text};

/// `Tracked` groups tracked file names by directory.
pub type Tracked = BTreeMap<Text, BTreeSet<Text>>;

const LIMIT: Duration = Duration::from_secs(600);

/// `Sources` configures reads from one checkout: the root Git lists and reads, the build directory
/// where Cargo and the lister start, the environment of each child, the Cargo command, the timeout
/// that `with_limit` sets and the limit of a blob. [`tracked`] and
/// `rust_declarations` cache in it the first successful listing of tracked files, the lister's path
/// and the rows of each distinct source.
pub struct Sources {
    root: PathBuf,
    build: PathBuf,
    environ: Environ,
    cargo: OsString,
    limit: Duration,
    blob_limit: u64,
    tracked: Option<Arc<Tracked>>,
    listed: Listed,
}

impl Sources {
    pub fn new(root: PathBuf, build: PathBuf, environ: Environ) -> Self {
        Self {
            root,
            build,
            environ: first_of_each(environ),
            cargo: OsString::from("cargo"),
            limit: LIMIT,
            blob_limit: READ_LIMIT,
            tracked: None,
            listed: Listed::default(),
        }
    }

    pub fn with_cargo(mut self, cargo: OsString) -> Self {
        self.cargo = cargo;
        self.emptied()
    }

    /// `with_limit` sets the timeout, measured from when spawn returns, for Cargo, the lister
    /// and Git's listing of tracked files, and clears both caches.
    pub fn with_limit(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self.emptied()
    }

    /// `limit_to` preserves the state that [`Sources::with_limit`] clears.
    #[cfg(test)]
    pub(crate) fn limit_to(&mut self, limit: Duration) {
        self.limit = limit;
    }

    pub fn with_blob_limit(mut self, limit: u64) -> Self {
        self.blob_limit = limit;
        self.emptied()
    }

    fn emptied(mut self) -> Self {
        self.tracked = None;
        self.listed = Listed::default();
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn build(&self) -> &Path {
        &self.build
    }

    pub fn environ(&self) -> &Environ {
        &self.environ
    }

    pub fn cargo(&self) -> &OsStr {
        &self.cargo
    }

    pub fn limit(&self) -> Duration {
        self.limit
    }

    pub fn blob_limit(&self) -> u64 {
        self.blob_limit
    }

    pub(super) fn listed(&mut self) -> &mut Listed {
        &mut self.listed
    }
}

/// `git_show` returns the bytes of the blob at `path` in `revision`'s tree, or `Ok(None)` when Git's lookup
/// of `revision:path` exits other than 0 after the commit check. Both `rev-parse` calls pass `--end-of-options` so Git treats a leading `-` in
/// `revision` as part of the revision name. Each of its up to five reads of Git runs through
/// [`command_within`] with no deadline, so `git_show` waits for each Git with no bound and does not
/// read the limit of `sources`. Until the call returns, the caller keeps the conditions of
/// [`output_within`](super::child): the call is each Git's only waiter, and SIGCHLD stays at its
/// default disposition or at a handler, with `SA_NOCLDWAIT` clear in both cases.
///
/// # Errors
///
/// `git_show` refuses a `revision` that is empty or names no commit, and a path that is no
/// readable blob, exceeds the blob limit of `sources` or cannot be read. It faults where the
/// object id is not UTF-8, the size is no decimal number or the bytes read differ in count from
/// that size. A read of Git faults with `git: <error>` for a variable name that holds `=` behind
/// its first byte and for a Git that does not start, and with the runner's own sentence under a
/// disposition of SIGCHLD that the runner refuses, ahead of the start, and for a failure of Git's
/// pipes or of its end. `git_show` returns [`Refusal::unfit`] where Git's output finds no room.
pub fn git_show(
    sources: &Sources,
    revision: &Text,
    path: &Text,
) -> Result<Option<Vec<u8>>, Refusal> {
    let unnamed = || {
        Refusal::refused(text!(
            "revision ",
            revision.repr(),
            " names no commit of this repository"
        ))
    };
    if revision.is_empty() {
        return Err(unnamed());
    }
    let parsed = |name: &Text| {
        let name = argument(name)?;
        shown(
            sources,
            &["rev-parse", "--verify", "--quiet", "--end-of-options"],
            &name,
        )
    };
    if !parsed(&text!(revision, "^{commit}"))?.status.success() {
        return Err(unnamed());
    }
    let entry = parsed(&text!(revision, ":", path))?;
    if !entry.status.success() {
        return Ok(None);
    }
    let blob = String::from_utf8(entry.stdout).map_err(|error| {
        Refusal::fault(text!(
            "the object id of ",
            path,
            " at ",
            revision,
            " is not UTF-8: ",
            error.utf8_error().to_string()
        ))
    })?;
    let blob = argument(&Text::from(blob).strip())?;
    let at = |tail: &str| Refusal::refused(text!(path, " at ", revision, tail));
    let kind = shown(sources, &["cat-file", "-t"], &blob)?;
    let sized = shown(sources, &["cat-file", "-s"], &blob)?;
    if stripped(&kind.stdout) != b"blob" || !sized.status.success() {
        return Err(at(" is no readable blob"));
    }
    let Some(size) = blob_size(&sized.stdout) else {
        return Err(Refusal::fault(text!(
            "the size of ",
            path,
            " at ",
            revision,
            " is no decimal number: ",
            lossy(&sized.stdout).repr()
        )));
    };
    if size > Integer::from(sources.blob_limit) {
        return Err(at(&format!(" exceeds {} bytes", sources.blob_limit)));
    }
    let read = shown(sources, &["cat-file", "blob"], &blob)?;
    if !read.status.success() {
        return Err(at(" cannot be read"));
    }
    let held = Integer::from(read.stdout.len());
    if held != size {
        let tail = format!(" holds {held} bytes where Git gave its size as {size}");
        return Err(Refusal::fault(text!(path, " at ", revision, tail)));
    }
    Ok(Some(read.stdout))
}

/// `prior_log` returns `Ok(None)` where [`git_show`] gives `Ok(None)` for the log's path at `base`.
/// It reads Git through [`git_show`], with no deadline, and its caller keeps the conditions that
/// [`git_show`] states.
///
/// # Errors
///
/// `prior_log` propagates errors from [`git_show`] and [`hit_gate::parse`], the faults of a read
/// of Git and [`Refusal::unfit`] among them, and refuses a log that lacks a list for one of
/// [`KINDS`].
pub fn prior_log(sources: &Sources, base: &Text) -> Result<Option<Value>, Refusal> {
    let Some(data) = git_show(sources, base, &text!(RECORDS_PATH, "/revisions.json"))? else {
        return Ok(None);
    };
    let named = text!("the revision log at ", base);
    let log = hit_gate::parse(&data, &named)?;
    let listed = match &log {
        Value::Object(members) => KINDS
            .iter()
            .all(|kind| matches!(members.get(kind), Some(Value::Array(_)))),
        _ => false,
    };
    if !listed {
        let kinds: Vec<String> = KINDS.iter().map(|kind| Text::from(*kind).repr()).collect();
        return Err(Refusal::refused(text!(
            named,
            " does not list every kind of (",
            kinds.join(", "),
            ")"
        )));
    }
    Ok(Some(log))
}

/// Each `Sources` caches the first successful listing of its root's Git index, and `tracked` returns
/// it on every later call. The listing is `git --no-optional-locks -C <root> ls-files -z`, run by
/// [`command_within`] under the limit of `sources`, in the caller's working directory. Until
/// the call returns, the caller keeps the conditions of [`output_within`](super::child): the call is
/// the child's only waiter, and SIGCHLD stays at its default disposition or at a handler, with
/// `SA_NOCLDWAIT` clear in both cases.
///
/// # Errors
///
/// `tracked` refuses with `the tracked files cannot be listed: <reason>` a Git that does not start,
/// a listing for which [`command_within`] returns [`Ended::Passed`] (`git ls-files timed out after
/// <limit> seconds`), a Git that exits other than 0, a listing whose last record has no NUL behind
/// it, and a record that starts with `/`. The runner returns [`Ended::Passed`] when a clock reading
/// reaches the limit while an output stream of Git is still open, which includes a Git that has
/// exited while a descendant still holds a stream open, or before a look finds Git ended. After
/// both streams end, the runner looks for Git's exit before it reads the clock, so it accepts an
/// exit first seen in the turn that reaches the limit. A fault of [`command_within`] passes through.
/// Behind a cached listing and the check of the environment's names, `tracked` makes the runner's
/// check of SIGCHLD ahead of the start, so no Git starts under a disposition the runner refuses.
pub fn tracked(sources: &mut Sources) -> Result<Arc<Tracked>, Refusal> {
    if let Some(tracked) = &sources.tracked {
        return Ok(Arc::clone(tracked));
    }
    let unlisted =
        |reason: Text| Refusal::refused(text!("the tracked files cannot be listed: ", reason));
    let args = [
        OsStr::new("--no-optional-locks"),
        OsStr::new("-C"),
        sources.root.as_os_str(),
        OsStr::new("ls-files"),
        OsStr::new("-z"),
    ];
    environ::check(&sources.environ).map_err(|error| unlisted(Text::from(error.to_string())))?;
    startable(OsStr::new("git"))?;
    let limit = sources.limit;
    let done = match command_within(&sources.environ, &args, limit)? {
        Ended::Exited(done) => done,
        Ended::Unstarted(error) => return Err(unlisted(Text::from(error.to_string()))),
        Ended::Passed(_) => {
            let seconds = limit.as_secs_f64().to_string();
            return Err(unlisted(text!(
                "git ls-files timed out after ",
                seconds,
                " seconds"
            )));
        }
    };
    if !done.status.success() {
        return Err(unlisted(text!(
            "git ls-files exited ",
            returncode(done.status),
            ": ",
            lossy(&done.stderr).strip()
        )));
    }
    let found = grouped(&done.stdout).map_err(|reason| unlisted(Text::from(reason)))?;
    let found = Arc::new(found);
    sources.tracked = Some(Arc::clone(&found));
    Ok(found)
}

/// `grouped` reads the records of `git ls-files -z`, each ended by a NUL, into the file names of each
/// directory, with the empty text as the key of the root.
///
/// # Errors
///
/// `grouped` returns the reason for a last record with no NUL behind it and for a record that starts
/// with `/`.
fn grouped(listing: &[u8]) -> Result<Tracked, &'static str> {
    if listing.last().is_some_and(|&last| last != 0) {
        return Err("git ls-files ended its last record with no NUL");
    }
    let mut found = Tracked::new();
    for path in listing.split(|&byte| byte == 0) {
        if path.is_empty() {
            continue;
        }
        if path.starts_with(b"/") {
            return Err("git ls-files listed a record that starts with `/`");
        }
        let (folder, name) = Text::from_os(OsStr::from_bytes(path)).rpartition(b'/');
        found.entry(folder).or_default().insert(name);
    }
    Ok(found)
}

/// `test_code` holds when `parts`, the components of a repository-relative path, place a file in test
/// code: a component is `tests` or `tests.rs` or ends in `_tests` or `_tests.rs`, or the last
/// component starts with `test-`.
///
/// # Errors
///
/// `test_code` returns a fault for `parts` without a component.
pub fn test_code(parts: &[Text]) -> Result<bool, Refusal> {
    let Some(last) = parts.last() else {
        return Err(Refusal::fault(Text::from(
            "a path of no component names no file",
        )));
    };
    let tested = parts.iter().any(|part| {
        *part == "tests"
            || *part == "tests.rs"
            || part.as_bytes().ends_with(b"_tests")
            || part.as_bytes().ends_with(b"_tests.rs")
    });
    Ok(tested || last.as_bytes().starts_with(b"test-"))
}

pub(super) fn lossy(bytes: &[u8]) -> Text {
    Text::from(String::from_utf8_lossy(bytes).into_owned())
}

const NO_DEADLINE: &str = "git: a read of Git has no deadline, and the runner stopped it at one";

/// `shown` returns the exit status and both streams of
/// `git --no-replace-objects -C <root> <args> <last>`, whatever the status. It runs Git through
/// [`command_within`] with a limit that sets no deadline, so a read waits for Git with no bound and
/// the limit of `sources` is not read. One wait ends without Git's own end: a Git that stands
/// stopped under trace behind the end of both streams is killed and reaped, and `shown` returns
/// that status. The caller keeps the conditions of [`command_within`].
///
/// # Errors
///
/// `shown` returns the fault `git: <error>` for a variable name that holds `=` behind its first
/// byte and for a Git that does not start. A fault of [`command_within`] passes through as it
/// came, [`Refusal::unfit`] for output that finds no room among them.
fn shown(sources: &Sources, args: &[&str], last: &OsStr) -> Result<Output, Refusal> {
    let mut full = vec![
        OsStr::new("--no-replace-objects"),
        OsStr::new("-C"),
        sources.root.as_os_str(),
    ];
    full.extend(args.iter().map(OsStr::new));
    full.push(last);
    environ::check(&sources.environ).map_err(|error| unshown(&error))?;
    match command_within(&sources.environ, &full, Duration::MAX)? {
        Ended::Exited(output) => Ok(output),
        Ended::Unstarted(error) => Err(unshown(&error)),
        Ended::Passed(_) => Err(Refusal::fault(Text::from(NO_DEADLINE))),
    }
}

/// `unshown` is the fault of a Git command that did not start: `git: ` and the error's text.
fn unshown(error: &io::Error) -> Refusal {
    Refusal::fault(text!("git: ", error.to_string()))
}

fn argument(text: &Text) -> Result<OsString, Refusal> {
    text.to_os().ok_or_else(|| {
        Refusal::fault(text!(
            "the argument ",
            text.repr(),
            " cannot be encoded for git"
        ))
    })
}

/// `blob_size` reads Git's reply to `cat-file -s` as a decimal number in ASCII. `int` strips white
/// space outside ASCII from both ends of a text, so the reply passes to it only when every byte is
/// ASCII.
fn blob_size(reply: &[u8]) -> Option<Integer> {
    std::str::from_utf8(reply)
        .ok()
        .filter(|size| size.is_ascii())
        .and_then(|size| int(&Value::String(Text::from(size))).ok())
}

/// `stripped` drops the bytes Python's `bytes.strip()` drops at both ends: space, tab, line feed,
/// carriage return, vertical tab and form feed.
fn stripped(bytes: &[u8]) -> &[u8] {
    let space = |byte: &u8| b" \t\n\r\x0b\x0c".contains(byte);
    let start = bytes
        .iter()
        .position(|byte| !space(byte))
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|byte| !space(byte))
        .map_or(start, |at| at + 1);
    &bytes[start..end]
}

#[cfg(test)]
#[path = "repository_tests.rs"]
mod tests;
