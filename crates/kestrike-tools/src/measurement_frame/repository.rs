//! The measurement records check uses [`git_show`] to read a blob at a commit, [`prior_log`] to read the
//! base revision log and [`tracked`] to list tracked files.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Arc;
use std::time::Duration;

use super::lister::Listed;
use super::vocabulary::{KINDS, RECORDS_PATH};
use crate::environ::Environ;
use crate::git::{self, GitError};
use crate::hit_gate::{self, READ_LIMIT, Refusal};
use crate::json::Value;
use crate::python::returncode;
use crate::text::{Text, text};

/// `Tracked` groups tracked file names by directory.
pub type Tracked = BTreeMap<Text, BTreeSet<Text>>;

pub const LIMIT: Duration = Duration::from_secs(600);

#[derive(Debug)]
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
            environ,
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

    pub fn with_limit(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self.emptied()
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

/// `git_show` returns the bytes of the blob at `path` in `revision`'s tree, or `Ok(None)` when that tree
/// has no entry at `path`. Both `rev-parse` calls pass `--end-of-options` so Git treats a leading `-` in
/// `revision` as part of the revision name.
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
    let commit = argument(&text!(revision, "^{commit}"))?;
    if !shown(
        sources,
        &["rev-parse", "--verify", "--quiet", "--end-of-options"],
        &commit,
    )?
    .status
    .success()
    {
        return Err(unnamed());
    }
    let named = argument(&text!(revision, ":", path))?;
    let entry = shown(
        sources,
        &["rev-parse", "--verify", "--quiet", "--end-of-options"],
        &named,
    )?;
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
    let kind = shown(sources, &["cat-file", "-t"], &blob)?;
    let size = shown(sources, &["cat-file", "-s"], &blob)?;
    if stripped(&kind.stdout) != b"blob" || !size.status.success() {
        return Err(Refusal::refused(text!(
            path,
            " at ",
            revision,
            " is no readable blob"
        )));
    }
    let Some(digits) = decimal(stripped(&size.stdout)) else {
        return Err(Refusal::fault(text!(
            "the size of ",
            path,
            " at ",
            revision,
            " is no decimal number: ",
            String::from_utf8_lossy(&size.stdout).into_owned()
        )));
    };
    if digits.is_none_or(|size| size > sources.blob_limit) {
        return Err(Refusal::refused(text!(
            path,
            " at ",
            revision,
            " exceeds ",
            sources.blob_limit.to_string(),
            " bytes"
        )));
    }
    let read = shown(sources, &["cat-file", "blob"], &blob)?;
    if !read.status.success() {
        return Err(Refusal::refused(text!(
            path,
            " at ",
            revision,
            " cannot be read"
        )));
    }
    Ok(Some(read.stdout))
}

/// `prior_log` returns `Ok(None)` when `base` names a commit without a revision log.
///
/// # Errors
///
/// `prior_log` propagates errors from [`git_show`] and [`hit_gate::parse`], and refuses a log that lacks
/// a list for one of [`KINDS`].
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
/// it on every later call.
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
    let done = git::output(&sources.environ, &args).map_err(|error| {
        unlisted(Text::from(match error {
            GitError::Start(error) => error.to_string(),
            other => other.to_string(),
        }))
    })?;
    if !done.status.success() {
        return Err(unlisted(text!(
            "git ls-files exited ",
            returncode(done.status),
            ": ",
            lossy(&done.stderr).strip()
        )));
    }
    let mut found = Tracked::new();
    for path in done.stdout.split(|&byte| byte == 0) {
        if path.is_empty() {
            continue;
        }
        let (folder, name) = Text::from_os(OsStr::from_bytes(path)).rpartition(b'/');
        found.entry(folder).or_default().insert(name);
    }
    let found = Arc::new(found);
    sources.tracked = Some(Arc::clone(&found));
    Ok(found)
}

pub fn test_code(parts: &[Text]) -> Result<bool, Refusal> {
    let Some(last) = parts.last() else {
        return Err(Refusal::fault(Text::from(
            "a path of no component names no file",
        )));
    };
    let tested = parts.iter().any(|part| {
        *part == "tests"
            || *part == "tests.rs"
            || part.ends_with(&Text::from("_tests"))
            || part.ends_with(&Text::from("_tests.rs"))
    });
    Ok(tested || last.starts_with(&Text::from("test-")))
}

pub(super) fn lossy(bytes: &[u8]) -> Text {
    Text::from(String::from_utf8_lossy(bytes).into_owned())
}

fn shown(sources: &Sources, args: &[&str], last: &OsStr) -> Result<Output, Refusal> {
    let mut full = vec![
        OsStr::new("--no-replace-objects"),
        OsStr::new("-C"),
        sources.root.as_os_str(),
    ];
    full.extend(args.iter().map(OsStr::new));
    full.push(last);
    git::output(&sources.environ, &full)
        .map_err(|error| Refusal::fault(Text::from(error.to_string())))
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

/// `decimal` reads ASCII digits: `None` for any other byte or no digit, and `Some(None)` for a number past
/// `u64::MAX`.
fn decimal(digits: &[u8]) -> Option<Option<u64>> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(std::str::from_utf8(digits).ok()?.parse().ok())
}

#[cfg(test)]
#[path = "repository_tests.rs"]
mod tests;
