//! The measurement records check uses [`git_show`] to read a blob at a commit, [`prior_log`] to read the
//! base revision log and [`tracked`] to list tracked files. The report reads a campaign's records
//! through [`held_show`], which holds the campaign's `revision.commit` to a commit's own id with
//! [`own_commit`] before it reads a blob there.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Arc;
use std::time::Duration;

use super::child::{Ended, command_within, startable};
use super::lister::Listed;
use super::vocabulary::{KINDS, RECORDS_PATH};
use crate::environ::{self, Environ, first_of_each};
use crate::git;
use crate::hit_gate::{self, READ_LIMIT, Refusal};
use crate::json::{Integer, Value};
use crate::python::{int, returncode};
use crate::text::{Text, text};
use crate::tools::no_python::STORED;

/// `Tracked` groups tracked file names by directory.
pub type Tracked = BTreeMap<Text, BTreeSet<Text>>;

const LIMIT: Duration = Duration::from_secs(600);

/// `Sources` configures reads from one checkout: the root Git lists and reads, the build directory
/// where Cargo and the lister start, the environment of each child, the Cargo command, the timeout
/// that `with_limit` sets and the limit of a blob. Each Git child starts in that environment
/// without the variables of [`git::REPOSITORY_VARIABLES`], so Git reads the repository it finds
/// from the root whatever those variables name; the Cargo and lister children start in it as it
/// stands. [`tracked`] and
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

/// `git_show` returns the bytes of the blob at `path` in the tree of the commit that `revision`
/// resolves to, or `Ok(None)` where that commit holds no such path. It makes two lookups, each with
/// `--end-of-options` so Git treats a leading `-` as part of the name: `<revision>^{commit}`, and
/// then `<commit>:<path>` through the id the first lookup printed. The frame so reads Git's answer
/// and not its failure, and it reads the path of the commit it first resolved: a name that moves
/// or goes between the two starts changes nothing of the read. Refusals and faults name `revision`
/// as the caller gave it.
///
/// The names `git_show` is held to are a commit's id, a branch, `HEAD`, and a tag's name or id
/// where the tag ends at a commit, to which Git peels it. [`held_show`] is the read that holds
/// `revision` to a commit's own id.
///
/// # Errors
///
/// Refusals: `revision '<revision>' names no commit of this repository` for an empty `revision`,
/// ahead of any start of Git, for one whose lookup Git answers with exit 1, and for one whose
/// lookup prints anything but one full object id; and, for the blob, an entry that is no readable
/// blob, a blob past the limit of `sources`, and a blob Git cannot print.
///
/// Faults: a lookup that ends in any other way than exit 0 or exit 1, a signal among them, with
/// Git's status and its standard error; a Git that does not start; an environment of `sources`
/// that holds a name Git cannot be given; a `revision` that cannot be encoded as an argument and,
/// behind the first lookup, a `path` that cannot; an object id of the path that is no UTF-8; a
/// size that is no decimal number; and a blob whose bytes differ in count from the size Git gave.
pub fn git_show(
    sources: &Sources,
    revision: &Text,
    path: &Text,
) -> Result<Option<Vec<u8>>, Refusal> {
    let Some(commit) = resolved(sources, revision)? else {
        return Err(unnamed(revision));
    };
    blob_at(sources, &commit, revision, path)
}

/// `own_commit` passes where `id` resolves to itself as a commit: Git's lookup of `<id>^{commit}`
/// exits 0 and prints `id`, byte for byte once the white space at both ends of the print is
/// dropped. It makes that one lookup, with `--end-of-options` ahead of the name, in the repository
/// Git finds from the root of `sources`.
///
/// Git peels the id of an annotated tag that ends at a commit, also through a tag of a tag, to
/// that commit, and resolves a unique abbreviation and a branch to a commit: each prints another
/// id than it was given, so `own_commit` refuses each. An id that passes is the id of a commit of
/// that repository. The check establishes the id's kind alone: nothing in it states when the
/// commit was made or what was built from it.
///
/// # Errors
///
/// `own_commit` refuses with `revision '<id>' names no commit of this repository` an empty `id`,
/// ahead of any start of Git, one whose lookup Git answers with exit 1 (an id of no object, as in
/// a clone that lacks the commit, the id of a tree or a blob, and a tag that ends at one), and one
/// for which Git prints anything but one full object id, as it prints an id behind a `^` back. It
/// refuses with `revision '<id>' is the id of no commit: it resolves to commit <commit>` an `id`
/// for which Git prints another id, `<commit>`. Its faults are those of the lookup, as
/// [`git_show`] states them.
pub fn own_commit(sources: &Sources, id: &Text) -> Result<(), Refusal> {
    match resolved(sources, id)? {
        None => Err(unnamed(id)),
        Some(commit) if commit == *id => Ok(()),
        Some(commit) => Err(Refusal::refused(text!(
            "revision ",
            id.repr(),
            " is the id of no commit: it resolves to commit ",
            commit
        ))),
    }
}

/// `held_show` is the read of a blob at a campaign's `revision.commit`: [`own_commit`] for
/// `revision`, and then the blob at `path` in that commit's tree as [`git_show`] reads it,
/// `Ok(None)` where the commit holds no such path. The lookup of `<revision>^{commit}` is made
/// once, by [`own_commit`]. Git starts five times for a read that returns a blob, four for an
/// entry that is no readable blob or a blob past the limit, twice for a path the commit lacks,
/// once for a nonempty `revision` that [`own_commit`] refuses, and not at all for an empty one.
///
/// # Errors
///
/// `held_show` returns the refusals and faults of [`own_commit`] ahead of any read of the blob,
/// and then those of the blob's read, as [`git_show`] states them.
pub fn held_show(
    sources: &Sources,
    revision: &Text,
    path: &Text,
) -> Result<Option<Vec<u8>>, Refusal> {
    own_commit(sources, revision)?;
    blob_at(sources, revision, revision, path)
}

fn unnamed(revision: &Text) -> Refusal {
    Refusal::refused(text!(
        "revision ",
        revision.repr(),
        " names no commit of this repository"
    ))
}

/// `parsed` is Git's answer to `rev-parse --verify --quiet --end-of-options <lookup>`, for which
/// Git takes exactly one name: what Git prints, without the white space at both ends, for exit 0,
/// and `None` for exit 1, Git's negative answer. `named` is the lookup as the caller of the read
/// wrote it, which the faults show.
///
/// # Errors
///
/// A `named` that cannot be encoded as an argument is a fault ahead of any start. Any end of Git
/// other than exit 0 and exit 1, a signal among them, is a fault that carries Git's status and its
/// standard error, so a failing Git reads neither as an absent commit nor as an absent path.
fn parsed(sources: &Sources, lookup: &Text, named: &Text) -> Result<Option<Vec<u8>>, Refusal> {
    argument(named)?;
    let lookup = argument(lookup)?;
    let done = shown(
        sources,
        &["rev-parse", "--verify", "--quiet", "--end-of-options"],
        &lookup,
    )?;
    match done.status.code() {
        Some(0) => Ok(Some(stripped(&done.stdout).to_vec())),
        Some(1) => Ok(None),
        _ => Err(Refusal::fault(text!(
            "git rev-parse of ",
            named.repr(),
            " exited ",
            returncode(done.status),
            ": ",
            lossy(&done.stderr).strip()
        ))),
    }
}

/// `resolved` returns the id of the commit that `revision` resolves to, as Git prints it for
/// `<revision>^{commit}`, or `None` where Git answers that it resolves to none, or prints anything
/// but one full object id. An empty `revision` gives `None` ahead of any start of Git.
fn resolved(sources: &Sources, revision: &Text) -> Result<Option<Text>, Refusal> {
    if revision.is_empty() {
        return Ok(None);
    }
    let lookup = text!(revision, "^{commit}");
    let reply = parsed(sources, &lookup, &lookup)?;
    Ok(reply
        .as_deref()
        .and_then(|reply| std::str::from_utf8(reply).ok())
        .filter(|id| git::is_object_id(id))
        .map(Text::from))
}

/// `blob_at` reads the blob at `path` in the tree of `commit`, the id its caller resolved, and
/// names `revision`, the caller's own name of that commit, in its refusals and faults. It returns
/// `Ok(None)` where Git answers that the commit holds no such path.
fn blob_at(
    sources: &Sources,
    commit: &Text,
    revision: &Text,
    path: &Text,
) -> Result<Option<Vec<u8>>, Refusal> {
    let lookup = text!(commit, ":", path);
    let Some(entry) = parsed(sources, &lookup, &text!(revision, ":", path))? else {
        return Ok(None);
    };
    let blob = String::from_utf8(entry).map_err(|error| {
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
    if !kind.status.success() || stripped(&kind.stdout) != b"blob" || !sized.status.success() {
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
/// it on every later call. The listing is `git --no-optional-locks -C <root> ls-files -z`, run by
/// [`command_within`] under the limit of `sources`, in the caller's working directory and in the
/// environment of `sources` without the variables of [`git::REPOSITORY_VARIABLES`], so it lists
/// the index of the repository Git finds from the root. Until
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
    let done = match command_within(&unredirected(sources), &args, limit)? {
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

/// `unredirected` is the environment of each Git child of the frame: that of `sources` without the
/// variables of [`git::REPOSITORY_VARIABLES`]. A Git child that keeps one of them reads the
/// repository, work tree, index or object store the variable names in place of the one it finds
/// from its `-C` directory.
fn unredirected(sources: &Sources) -> Environ {
    let mut own = sources.environ.clone();
    for name in git::REPOSITORY_VARIABLES {
        environ::remove(&mut own, name);
    }
    own
}

/// `shown` starts `git --no-replace-objects -c core.useReplaceRefs=false -C <root> <args> <last>`
/// in the environment of [`unredirected`], to which [`git::output`] adds
/// `GIT_NO_REPLACE_OBJECTS=1`, so Git reads each object as the repository stores it. From Git 2.42
/// on the flag holds that whatever the configuration sets; [`STORED`] overrides a repository's
/// `core.useReplaceRefs=true` on an earlier Git as well.
fn shown(sources: &Sources, args: &[&str], last: &OsStr) -> Result<Output, Refusal> {
    let mut full = vec![OsStr::new("--no-replace-objects")];
    full.extend(STORED.iter().map(OsStr::new));
    full.extend([OsStr::new("-C"), sources.root.as_os_str()]);
    full.extend(args.iter().map(OsStr::new));
    full.push(last);
    environ::check(&sources.environ)
        .map_err(|error| Refusal::fault(text!("git: ", error.to_string())))?;
    git::output(&unredirected(sources), &full)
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
