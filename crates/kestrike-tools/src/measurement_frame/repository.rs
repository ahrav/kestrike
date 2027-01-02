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

use sha1::Sha1;
use sha2::Sha256;

use super::child::{Ended, command_within, startable};
use super::lister::Listed;
use super::vocabulary::{KINDS, RECORDS_PATH};
use crate::environ::{self, Environ, first_of_each};
use crate::git;
use crate::hit_gate::{self, READ_LIMIT, Refusal};
use crate::json::{Integer, Value};
use crate::python::{int, returncode};
use crate::red_green::tree::blob_id;
use crate::text::{Text, text};
use crate::tools::no_python::{STORED, canonical, reported};
use crate::tools::record_places::top::ALTERNATES;

/// `Tracked` groups tracked file names by directory.
pub type Tracked = BTreeMap<Text, BTreeSet<Text>>;

const LIMIT: Duration = Duration::from_secs(600);

/// The pathspec magic that makes Git read the path behind it as a name.
const LITERAL: &str = ":(literal)";

/// The targets of Git's second tracing, which Git's configuration can set as well. The value `0`
/// turns a target off and outranks the configured one.
const UNTRACED: [&str; 3] = ["GIT_TRACE2", "GIT_TRACE2_EVENT", "GIT_TRACE2_PERF"];

/// The most bytes of a reply of Git, or of its standard error, that a fault or a refusal quotes.
/// Two records of a listing at the wider id width fit whole, for a path of up to 434 bytes.
const QUOTED: usize = 1024;

/// The most bytes of a line that Git writes for an error it reports. Git formats the report, the
/// word `error: ` and the message, into 4,096 bytes with the NUL that ends them, and writes the
/// bytes ahead of the NUL and a line feed.
const LINE: usize = 4095;

/// `Sources` configures reads from one checkout: the root Git lists and reads, the build directory
/// where Cargo and the lister start, the environment of each child, the Cargo command, the timeout
/// that `with_limit` sets and the limit of a blob. Each Git child starts in the environment that
/// `unredirected` makes of it, so no variable of [`git::REPOSITORY_VARIABLES`] names the
/// repository Git reads and Git's search for one ends at the root; what the repository that
/// Git finds there points at, by its own files and configuration, is not turned away;
/// the lister child starts in it as it stands, and
/// the Cargo child in it with `CARGO_ENCODED_RUSTFLAGS` set empty. [`tracked`] and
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
/// resolves to, or `Ok(None)` where that commit holds no such path. It asks Git for
/// `<revision>^{commit}`, with `--end-of-options` so Git treats a leading `-` as part of the name,
/// and, for a `revision` that holds a colon, then for the commit of the id Git
/// printed, as `resolved` states; it then lists the entry of `path` in the tree of the commit
/// that lookup printed, with `ls-tree -z --full-tree <commit> -- :(literal)<path>`. A `path` of
/// which a component is empty, `.` or `..` is a fault ahead of the listing: Git folds such a
/// spelling and lists the entry under its own. An empty listing at exit 0 is the absent
/// path. A listing that ends in any other way, or beside which Git reports an error, is a fault:
/// Git lists nothing, at exit 1, below a tree it cannot read, so a failed listing shows nothing
/// about the path. The frame so reads Git's answer and not its failure, and it reads the path of
/// the commit it first resolved: a name that moves or goes between the starts changes nothing of
/// the read. An error that Git reports beside exit 0 or exit 1 of a lookup, of the listing or of a
/// `cat-file` start, a line of its standard error that [`reported`] gives, ends the read as a
/// fault, with the one line apart that `parsed` states. The listing starts without the
/// variables of [`git::PATHSPEC_MODES`]: in the literal mode Git reads the magic `:(literal)` as
/// part of the path's name and lists nothing for a path that stands.
///
/// The listing's output is held to one record of a mode and a kind that Git prints as a pair, a
/// full object id of the width of the first id Git printed for the read, and `path`. The
/// blob is then read by that id with `cat-file -t`, `-s` and `blob`, each status read before its
/// output and before the next start, and its bytes are held to the size Git gave and to the id.
/// Refusals name `revision` as the caller gave it, and so does each fault that carries an end or
/// a reply of Git; the fault of a Git that does not start, of an environment Git cannot be given
/// and of a ceiling that cannot be formed names what failed and no revision. A fault quotes at
/// most [`QUOTED`] bytes of a reply or of Git's standard error, and behind a cut the count of
/// the bytes it leaves out.
///
/// The names `git_show` is held to are a commit's id, a branch, `HEAD`, a tag's name or id
/// where the tag ends at a commit, to which Git peels it, and each other name that Git resolves
/// to a commit with `^{commit}` behind it. A name that resolves to a blob or a tree, as
/// `<revision>:<path>` does for a file or a directory, names no commit, and neither does
/// `<revision>:<path>` at a submodule's entry, a name of a path whatever entry stands at
/// `<path>^{commit}`, nor a name that opens with `:/`, as `resolved` states. Git reads the name
/// under the caller's locale, as `resolved` states. A submodule's entry asked for as `path` is
/// refused as no readable
/// blob. [`held_show`] is the read that holds `revision` to a commit's own id.
///
/// # Errors
///
/// Refusals: `revision '<revision>' names no commit of this repository` for an empty `revision`
/// and for one that opens with `:/`, each ahead of any start of Git, for one whose lookup Git
/// answers with exit 1 and no reported error
/// but the line of an object of another kind, at either start of a name that holds a colon, and
/// for one whose lookup prints anything but one full object id; and, for the blob, `<path> at
/// <revision> is no readable blob` for an entry of another kind than a blob, as a tree and a
/// submodule's commit are, for a `cat-file -t` that exits 1 or prints another kind, and for a
/// `cat-file -s` that exits 1; a blob past the limit of `sources`; and `<path> at <revision>
/// cannot be read` for a `cat-file blob` that exits 1.
///
/// Faults: a lookup that ends in any other way than exit 0 or exit 1, a listing that ends in any
/// other way than exit 0, and a `cat-file` start that ends in any other way than exit 0 or exit
/// 1, a signal among them, and each of the three beside whose exit 0 or exit 1 Git reports an
/// error, each with the command, `<revision>:<path>` or the lookup, Git's status and its standard
/// error; a Git that does not start, or whose output cannot be waited for; an environment of
/// `sources` that holds a name Git cannot be given; a root above which Git's search cannot be
/// ended, as `unredirected` states; a `revision` that cannot be encoded as an argument and,
/// behind the first lookup, a `path` that cannot, or of which a component is empty, `.` or `..`;
/// a name with a colon for which Git prints, at its second start, a full object id of another
/// width than at its first; a listing that is not one record of a mode and a kind that Git prints
/// as a pair, a full object id of the first id's width and `path`, ended by a NUL; a size that is
/// no decimal number or is negative; and a blob whose bytes differ in count from the size Git
/// gave, or are the bytes of another blob than the entry names.
pub fn git_show(
    sources: &Sources,
    revision: &Text,
    path: &Text,
) -> Result<Option<Vec<u8>>, Refusal> {
    let Some(commit) = resolved(sources, as_given, revision)? else {
        return Err(unnamed(revision));
    };
    blob_at(sources, &commit, revision, path)
}

/// `own_commit` passes where `id` resolves to itself as a commit: Git's lookup of `<id>^{commit}`
/// exits 0 and prints `id`, byte for byte once the white space at both ends of the print is
/// dropped. It makes that one lookup, with `--end-of-options` ahead of the name, in the repository
/// that Git finds at the root of `sources`; an `id` that holds a colon, which no object id does,
/// takes the lookups of `resolved`, none where it opens with `:/`, one where the first refuses
/// or fails and two where it prints a full object id, and never passes, since no id Git prints
/// for it equals it.
///
/// Git peels the id of an annotated tag that ends at a commit, also through a tag of a tag, to
/// that commit, and resolves a unique abbreviation and a branch to a commit: each prints another
/// id than it was given, so `own_commit` refuses each. An id that passes is the id of a commit of
/// that repository. The check establishes the id's kind alone: nothing in it states when the
/// commit was made or what was built from it.
///
/// # Errors
///
/// `own_commit` refuses with `revision '<id>' names no commit of this repository` an empty `id`
/// and one that opens with `:/`, each ahead of any start of Git, one whose lookup Git answers
/// with exit 1 (an id of no object, as in
/// a clone that lacks the commit, the id of a tree or a blob, and a tag that ends at one), and one
/// for which Git prints anything but one full object id, as it prints an id behind a `^` back. It
/// refuses with `revision '<id>' is the id of no commit: it resolves to commit <commit>` an `id`
/// for which Git prints another id, `<commit>`. Its faults are those of the lookup, as
/// [`git_show`] states them.
pub fn own_commit(sources: &Sources, id: &Text) -> Result<(), Refusal> {
    match resolved(sources, unredirected, id)? {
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
/// once, by [`own_commit`]. Git starts five times for a read that returns a blob (the lookup, the
/// listing and the three `cat-file` starts), for bytes that differ from the size or the id and
/// for a `cat-file blob` that ends otherwise than with exit 0; four times for a blob past the
/// limit, for a size that is negative or no number and for a `cat-file -s` that ends otherwise
/// than with exit 0; three times for an entry that `cat-file -t` does not read as a blob, by its
/// exit or by its print; twice for a path the commit lacks, for an entry of another kind than a
/// blob, for a listing off its form and for a listing that fails; once for a `path` of which a
/// component is empty, `.` or `..`, and for a nonempty `revision` with no colon that
/// [`own_commit`] refuses or whose lookup fails; not at all for an empty `revision`, for one
/// that opens with `:/` and for a root above which Git's search cannot be ended; and once or
/// twice for every other `revision` that holds a colon, which ends at its first lookup or
/// reaches the second behind a full object id and cannot equal the id Git prints. A start
/// beside which Git reports an error is the read's last.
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
/// and `None` for exit 1, Git's negative answer. `lookup` is encoded once. `named` is the lookup
/// as the caller of the read wrote it, which the fault of a failed Git shows. The lookup starts
/// in the environment that `environment` makes of `sources`: [`as_given`] for the name that a
/// caller of [`git_show`] gives, and [`unredirected`], with its `LC_ALL=C`, for the id of
/// [`own_commit`] and for an id that Git printed.
///
/// # Errors
///
/// A `lookup` that cannot be encoded as an argument is a fault ahead of any start. Any end of Git
/// other than exit 0 and exit 1, a signal among them, is a fault that carries Git's status and its
/// standard error, so a failing Git does not read as an absent commit. An error that Git reports
/// beside exit 0 or exit 1, a line of its standard error that [`reported`] gives, is that fault
/// with that exit: Git ends the lookup of a commit object whose bytes are another's with exit 1
/// and `error: hash mismatch <id>`. One line beside exit 1 is Git's negative answer and no
/// error, as [`other_kind`] reads it; a second reported line beside it is a fault. [`reported`]
/// reads the words `error:` and `fatal:` as Git writes them in English: under a caller's locale
/// in which Git writes them in another language, the lookup in [`as_given`] is read by its exit
/// alone.
fn parsed(
    sources: &Sources,
    environment: fn(&Sources) -> Result<Environ, String>,
    lookup: &Text,
    named: &Text,
) -> Result<Option<Vec<u8>>, Refusal> {
    let name = argument(lookup)?;
    let environ = environment(sources).map_err(unbounded)?;
    let done = started(
        sources,
        &environ,
        &["rev-parse", "--verify", "--quiet", "--end-of-options"],
        &[name.as_os_str()],
    )?;
    if done.status.code() == Some(1) && other_kind(&done.stderr, name.as_bytes()) {
        return Ok(None);
    }
    let printed = answered("rev-parse", named, &done)?;
    Ok(printed.then(|| stripped(&done.stdout).to_vec()))
}

/// `told` is each line of `words`, the standard error of a Git child, that [`reported`] reads as
/// an error of Git, in the order Git wrote them. Each line is handed to `reported` by itself, so
/// the rule for such a line stays that function's.
fn told(words: &[u8]) -> impl Iterator<Item = String> + '_ {
    words.split(|&byte| byte == b'\n').filter_map(reported)
}

/// `erred` is the line that [`reported`] gives for `words`, as the bytes Git wrote: the first
/// line of `words` that function reads as an error of Git, without the line feed that ends it
/// and a carriage return ahead of that line feed, or `None` where no line is one. Each line is
/// handed to `reported` by itself, so the rule for such a line stays that function's.
fn erred(words: &[u8]) -> Option<&[u8]> {
    let line = words
        .split_inclusive(|&byte| byte == b'\n')
        .find(|line| reported(line).is_some())?;
    let Some(ended) = line.strip_suffix(b"\n") else {
        return Some(line);
    };
    Some(ended.strip_suffix(b"\r").unwrap_or(ended))
}

/// `other_kind` holds where the one error that Git reported in `words` is its line for a readable
/// object of another kind than a commit at `lookup`, the name Git was given:
/// `error: <lookup>: expected commit type, but the object dereferences to <kind> type`, with the
/// kind `tree` or `blob`. Git writes it beside exit 1 for the id of a tree or a blob and for a tag
/// that ends at one, under `--quiet` as well, and it peels a tag before it compares, so no other
/// kind stands there. Git writes at most [`LINE`] bytes of that line, so a `lookup` with which
/// the line is longer is held to the line's first [`LINE`] bytes: the opening, the lookup as far
/// as Git wrote it and what the cut left of the words behind it, which is nothing where the
/// lookup reaches the cut. A line that ends inside the lookup shows neither the kind nor the
/// words behind the lookup, and is Git's line for the lookup all the same: the name is turned
/// down and nothing is taken. A line that Git wrote whole is compared whole. The line of another
/// name, as Git writes for an inner expression of `lookup`, is none of these.
fn other_kind(words: &[u8], lookup: &[u8]) -> bool {
    let mut errors = told(words);
    let (Some(line), None) = (errors.next(), errors.next()) else {
        return false;
    };
    ["tree", "blob"].iter().any(|kind| {
        let whole = [
            b"error: ".as_slice(),
            lookup,
            b": expected commit type, but the object dereferences to ",
            kind.as_bytes(),
            b" type",
        ]
        .concat();
        line == String::from_utf8_lossy(&whole[..whole.len().min(LINE)])
    })
}

/// `answered` reads the end of a Git child for which exit 0 is an answer and exit 1 the negative
/// answer: `Ok(true)` for exit 0 and `Ok(false)` for exit 1, each where Git reported no error.
/// `command` and `named` are the words of [`failed`].
///
/// # Errors
///
/// Any other end, a signal among them, is the fault of [`failed`], and so is exit 0 or exit 1
/// beside a line of standard error that [`reported`] gives: Git then supplied no answer that the
/// frame takes.
fn answered(command: &str, named: &Text, done: &Output) -> Result<bool, Refusal> {
    let answer = match done.status.code() {
        Some(0) => true,
        Some(1) => false,
        _ => return Err(failed(command, named, done)),
    };
    match told(&done.stderr).next() {
        Some(_) => Err(failed(command, named, done)),
        None => Ok(answer),
    }
}

/// `failed` is the fault of a Git child that ended in another way than the ends its caller reads
/// as answers, or that reported an error beside such an end: the command's words, `named`, which
/// is the lookup or `<revision>:<path>` as the caller of the read wrote it, Git's status, a
/// signal's number negated, and at most [`QUOTED`] bytes of Git's standard error, stripped, with
/// the count of the bytes left out behind a cut.
fn failed(command: &str, named: &Text, done: &Output) -> Refusal {
    let (shown, more) = cut(&done.stderr);
    Refusal::fault(text!(
        "git ",
        command,
        " of ",
        named.repr(),
        " exited ",
        returncode(done.status),
        ": ",
        lossy(shown).strip(),
        more
    ))
}

/// `cut` is the first [`QUOTED`] bytes of `reply`, a reply of Git, its standard error or a line
/// of it, and the
/// words for the count of the bytes behind them, ` [<count> more bytes]`, which are empty for a
/// reply of at most [`QUOTED`] bytes. A fault converts the cut piece alone, so it copies no more
/// of a reply than it shows, and the count is that of the bytes as Git wrote them. What
/// classifies a reply, as `record`, `blob_size` and [`reported`] do, reads the whole of it.
fn cut(reply: &[u8]) -> (&[u8], String) {
    let shown = &reply[..reply.len().min(QUOTED)];
    let more = match reply.len() - shown.len() {
        0 => String::new(),
        more => format!(" [{more} more bytes]"),
    };
    (shown, more)
}

/// `resolved` returns the id of the commit that `revision` resolves to, or `None` where Git
/// answers that it resolves to none, or prints anything but one full object id. An empty
/// `revision` gives `None` ahead of any start of Git, and so does one that opens with `:/`,
/// which Git reads as a search of every ref for a commit by its message: the frame takes no
/// commit by that name.
///
/// Every other `revision` is looked up as `<revision>^{commit}`, which is the one lookup of a
/// `revision` with no colon. Behind a colon Git reads `^{commit}` as part of a path's name, in
/// `<revision>:<path>` and `:<path>`, so the lookup of `HEAD:notes^{commit}` can print the id
/// of a blob at exit 0.
/// For a `revision` that holds a colon the id Git printed, held to a full object id, is
/// therefore looked up once more, as `<id>^{commit}`: a name for which Git printed the id of a
/// blob or a tree resolves to no commit, and a name that Git resolves to a commit with the peel
/// behind it, as `HEAD@{<a date with a time>}`, keeps that commit. A name that Git resolves to
/// a commit only without the peel, as `<revision>:<path>` and `:<path>` at a submodule's entry,
/// ends at the first lookup and names no commit. The fault of a failed Git names
/// `<revision>^{commit}` at either start. The id Git prints at the second start is held to the
/// width of the id it printed at the first: a full object id of another width is a fault that
/// names `revision` and shows that id.
///
/// Behind both lookups a `revision` that [`names_a_path`] names no commit, whatever Git printed:
/// Git reads such a name as a path in a tree or in the index, and an entry `<path>^{commit}`
/// that is a link to a commit of the store gives both lookups that commit.
///
/// The first lookup starts in the environment that `first` makes of `sources`. [`git_show`]
/// gives [`as_given`], the caller's locale, under which Git matches a search of messages,
/// `^{/<text>}`, by the caller's characters: under a UTF-8 locale `..` spans two characters and
/// not the two bytes of one. [`own_commit`] gives [`unredirected`], whose `LC_ALL=C` the second
/// lookup takes as well.
fn resolved(
    sources: &Sources,
    first: fn(&Sources) -> Result<Environ, String>,
    revision: &Text,
) -> Result<Option<Text>, Refusal> {
    if revision.is_empty() || revision.as_bytes().starts_with(b":/") {
        return Ok(None);
    }
    let peeled = text!(revision, "^{commit}");
    let Some(named) = object_id(parsed(sources, first, &peeled, &peeled)?) else {
        return Ok(None);
    };
    if !revision.as_bytes().contains(&b':') {
        return Ok(Some(named));
    }
    let again = text!(named, "^{commit}");
    match object_id(parsed(sources, unredirected, &again, &peeled)?) {
        Some(commit) if commit.as_bytes().len() != named.as_bytes().len() => {
            Err(Refusal::fault(text!(
                "revision ",
                revision.repr(),
                " resolves to an id of another width than the id Git first printed for it: ",
                commit.repr()
            )))
        }
        Some(_) if names_a_path(revision.as_bytes()) => Ok(None),
        commit => Ok(commit),
    }
}

/// `names_a_path` holds where a colon of `name` stands outside every brace, where `@{` and `^{`
/// open a brace and a `}` closes an open one. So `<revision>:<path>` and `:<path>`, which Git
/// reads as a path in a tree or in the index, are a path's names, also where `<revision>` holds
/// a colon inside a brace, and `HEAD@{<a date with a time>}` and `HEAD^{/<text>}` with a colon
/// in the text are none. The scan is not Git's grammar and is narrower than it: Git takes a
/// date or a searched text to the last `}` of the name, so a name whose date or searched text
/// holds a `}` ahead of a colon, as `HEAD^{/a}b: c}`, is a search of messages to Git and a
/// path's name to this scan.
fn names_a_path(name: &[u8]) -> bool {
    let mut depth = 0_usize;
    let mut bytes = name.iter().peekable();
    while let Some(byte) = bytes.next() {
        match byte {
            b'@' | b'^' if bytes.peek() == Some(&&b'{') => {
                bytes.next();
                depth += 1;
            }
            b'}' if depth > 0 => depth -= 1,
            b':' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// `object_id` is `reply` as a text where it is one full object id, and `None` for any other
/// reply and for no reply.
fn object_id(reply: Option<Vec<u8>>) -> Option<Text> {
    reply
        .as_deref()
        .and_then(|reply| std::str::from_utf8(reply).ok())
        .filter(|id| git::is_object_id(id))
        .map(Text::from)
}

/// `blob_at` reads the blob at `path` in the tree of `commit`, the id its caller resolved, and
/// names `revision`, the caller's own name of that commit, in its refusals and faults. It returns
/// `Ok(None)` where Git's listing of the commit's tree holds no entry at `path`. `path` is encoded
/// once, as the listing's pathspec behind [`LITERAL`], and the listing starts in the environment
/// of [`unredirected`] without the variables of [`git::PATHSPEC_MODES`]. `path` is held to
/// [`canonical`] ahead of the listing, and the record's id to the width of `commit`.
/// [`git_show`] states the refusals and the faults.
fn blob_at(
    sources: &Sources,
    commit: &Text,
    revision: &Text,
    path: &Text,
) -> Result<Option<Vec<u8>>, Refusal> {
    let named = text!(revision, ":", path);
    let width = commit.as_bytes().len();
    let commit = argument(commit)?;
    let Some(asked) = path.to_os() else {
        return Err(unencodable(&named));
    };
    if !canonical(asked.as_bytes()) {
        return Err(Refusal::fault(text!(
            path.repr(),
            " at ",
            revision,
            " is no path of a tree's entry: a component of it is empty, '.' or '..'"
        )));
    }
    let mut spec = OsString::from(LITERAL);
    spec.push(&asked);
    let listing = started(
        sources,
        &git::without_pathspec_modes(unredirected(sources).map_err(unbounded)?),
        &["ls-tree", "-z", "--full-tree"],
        &[commit.as_os_str(), OsStr::new("--"), spec.as_os_str()],
    )?;
    if !answered("ls-tree", &named, &listing)? {
        return Err(failed("ls-tree", &named, &listing));
    }
    if listing.stdout.is_empty() {
        return Ok(None);
    }
    let Some((kind, id)) = record(&listing.stdout, asked.as_bytes(), width) else {
        let (shown, more) = cut(&listing.stdout);
        return Err(Refusal::fault(text!(
            "the entry of ",
            path,
            " at ",
            revision,
            " is no one record of a full object id: ",
            lossy(shown).repr(),
            more
        )));
    };
    let at = |tail: &str| Refusal::refused(text!(path, " at ", revision, tail));
    if kind != "blob" {
        return Err(at(" is no readable blob"));
    }
    let blob = OsStr::new(id);
    let kind = shown(sources, &["cat-file", "-t"], &[blob])?;
    if !answered("cat-file -t", &named, &kind)? || stripped(&kind.stdout) != b"blob" {
        return Err(at(" is no readable blob"));
    }
    let sized = shown(sources, &["cat-file", "-s"], &[blob])?;
    if !answered("cat-file -s", &named, &sized)? {
        return Err(at(" is no readable blob"));
    }
    let size_fault = |tail: &str| {
        let (shown, more) = cut(&sized.stdout);
        Refusal::fault(text!(
            "the size of ",
            path,
            " at ",
            revision,
            tail,
            lossy(shown).repr(),
            more
        ))
    };
    let Some(size) = blob_size(&sized.stdout) else {
        return Err(size_fault(" is no decimal number: "));
    };
    if size < Integer::from(0_u64) {
        return Err(size_fault(" is negative: "));
    }
    if size > Integer::from(sources.blob_limit) {
        return Err(at(&format!(" exceeds {} bytes", sources.blob_limit)));
    }
    let read = shown(sources, &["cat-file", "blob"], &[blob])?;
    if !answered("cat-file blob", &named, &read)? {
        return Err(at(" cannot be read"));
    }
    let held = Integer::from(read.stdout.len());
    if held != size {
        let tail = format!(" holds {held} bytes where Git gave its size as {size}");
        return Err(Refusal::fault(text!(path, " at ", revision, tail)));
    }
    // A full object id of 64 digits is a SHA-256 id, and one of 40 digits a SHA-1 id.
    let stored = if id.len() == 64 {
        blob_id::<Sha256>(&read.stdout)
    } else {
        blob_id::<Sha1>(&read.stdout)
    };
    if stored != id {
        let tail = format!(" holds the bytes of blob {stored} where its entry names {id}");
        return Err(Refusal::fault(text!(path, " at ", revision, tail)));
    }
    Ok(Some(read.stdout))
}

/// `record` reads `listing`, the output of `git ls-tree -z` for one path, as one record: a mode
/// and a kind that Git prints as a pair, a full object id of `width` digits, with one space
/// between them, a tab, `path` byte for byte and one NUL, the listing's last byte. The pairs are
/// `100644`, `100755` and `120000` with `blob`, `040000` with `tree` and `160000` with `commit`:
/// Git folds every other mode that a tree stores for a file to one of these as it lists. It
/// returns the kind and the id, or `None` for a listing of any other form, as a second record
/// behind the first gives, whose bytes then stand in the path's place.
fn record<'l>(listing: &'l [u8], path: &[u8], width: usize) -> Option<(&'l str, &'l str)> {
    let record = listing.strip_suffix(b"\0")?;
    let tab = record.iter().position(|&byte| byte == b'\t')?;
    let (fields, name) = (&record[..tab], &record[tab + 1..]);
    if name != path {
        return None;
    }
    let mut fields = std::str::from_utf8(fields).ok()?.split(' ');
    let (mode, kind, id) = (fields.next()?, fields.next()?, fields.next()?);
    let paired = matches!(
        (mode, kind),
        ("100644" | "100755" | "120000", "blob") | ("040000", "tree") | ("160000", "commit")
    );
    let formed = fields.next().is_none() && paired && id.len() == width && git::is_object_id(id);
    formed.then_some((kind, id))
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
/// it on every later call. The listing is
/// `git --no-replace-objects -c core.useReplaceRefs=false --no-optional-locks -C <root> ls-files -z`,
/// run by [`command_within`] under the limit of `sources`, in the caller's working directory and in
/// the environment of [`unredirected`], so it lists the index of the repository that Git finds at
/// the root, a trace that the caller set writes nothing beside the listing, and Git writes the words
/// `error:` and `fatal:` in English. The flag and [`STORED`] make Git read each object as the
/// repository stores it, as the reads of a blob do. Until
/// the call returns, the caller keeps the conditions of [`output_within`](super::child): the call is
/// the child's only waiter, and SIGCHLD stays at its default disposition or at a handler, with
/// `SA_NOCLDWAIT` clear in both cases.
///
/// # Errors
///
/// `tracked` refuses with `the tracked files cannot be listed: <reason>` a Git that does not start,
/// a root for which [`unredirected`] forms no environment, with its reason,
/// a listing for which [`command_within`] returns [`Ended::Passed`] (`git ls-files timed out after
/// <limit> seconds`), a Git that exits other than 0, with at most [`QUOTED`] bytes of its standard
/// error and the count of the bytes left out, a Git that exits 0 and wrote, on its
/// standard error, a line that opens with `error:` or `fatal:` (`git ls-files exited 0: <that
/// line>`, the line [`reported`] gives, with at most [`QUOTED`] bytes of it and the count of the
/// bytes left out), a listing whose last record has no NUL behind
/// it, and a record that starts with `/`. Git can leave a directory it cannot read out of a
/// listing and exit 0 behind such a line, so that listing is refused ahead of the cache, and the
/// next call starts Git again; a line of another kind, as one that opens with `warning:`, passes.
/// The runner returns [`Ended::Passed`] when a clock reading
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
        OsStr::new("--no-replace-objects"),
        OsStr::new(STORED[0]),
        OsStr::new(STORED[1]),
        OsStr::new("--no-optional-locks"),
        OsStr::new("-C"),
        sources.root.as_os_str(),
        OsStr::new("ls-files"),
        OsStr::new("-z"),
    ];
    environ::check(&sources.environ).map_err(|error| unlisted(Text::from(error.to_string())))?;
    startable(OsStr::new("git"))?;
    let limit = sources.limit;
    let environ = unredirected(sources).map_err(|reason| unlisted(Text::from(reason)))?;
    let done = match command_within(&environ, &args, limit)? {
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
        let (shown, more) = cut(&done.stderr);
        return Err(unlisted(text!(
            "git ls-files exited ",
            returncode(done.status),
            ": ",
            lossy(shown).strip(),
            more
        )));
    }
    if let Some(line) = erred(&done.stderr) {
        let (shown, more) = cut(line);
        return Err(unlisted(text!(
            "git ls-files exited 0: ",
            lossy(shown),
            more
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

/// `unredirected` is the environment that each Git child of the frame starts from, but for the
/// one lookup of [`as_given`]: that of
/// `sources` without the variables of [`git::REPOSITORY_VARIABLES`], without [`ALTERNATES`] and
/// without each variable whose name opens with `GIT_TRACE`, with the three targets of
/// [`UNTRACED`] set to `0`, with
/// `LC_ALL=C`, and with the directory above the resolved root ahead of the entries of
/// `GIT_CEILING_DIRECTORIES`, as `bounded` of [`crate::kani::top`] puts it. A Git child that
/// keeps a variable of the first list reads the repository, work tree, index or object store it
/// names in place of the one at its `-C` directory, and one that keeps [`ALTERNATES`] reads the
/// object stores it lists beside the repository's own, so a commit that only such a store holds
/// would pass as one of the repository at the root. A trace that the caller set writes on the
/// child's standard
/// error, where the name of a directory
/// can put a line that opens with `error:`, and the frame reads that stream for Git's errors.
/// Under `LC_ALL=C` Git writes the words `error:` and `fatal:` in English, which each read of
/// that stream takes; the lookup of the name that a caller of [`git_show`] gives alone starts
/// under the caller's locale, in [`as_given`]. The ceiling ends Git's search for a repository
/// at the root, so a root with
/// no Git directory of its own, below another repository's checkout, reads no commit and no
/// index of that repository: each Git child there ends as Git ends outside a repository. The
/// listing of a path's entry starts in this environment without the variables of
/// [`git::PATHSPEC_MODES`].
///
/// # Errors
///
/// `unredirected` returns the reason of `bounded`, ahead of any start of Git: a root that does
/// not resolve, and a root whose resolved parent's path holds a colon, by which the variable
/// separates its entries.
fn unredirected(sources: &Sources) -> Result<Environ, String> {
    let mut own = sources.environ.clone();
    for name in git::REPOSITORY_VARIABLES {
        environ::remove(&mut own, name);
    }
    environ::remove(&mut own, ALTERNATES);
    own.retain(|(name, _)| !name.as_bytes().starts_with(b"GIT_TRACE"));
    for target in UNTRACED {
        environ::set(&mut own, target, "0".into());
    }
    environ::set(&mut own, "LC_ALL", "C".into());
    crate::kani::top::bounded(&sources.root, &own)
}

/// `unbounded` is the fault of a read whose root [`unredirected`] cannot bound, with its reason.
fn unbounded(reason: String) -> Refusal {
    Refusal::fault(Text::from(reason))
}

/// `as_given` is the environment of the lookup of the name that a caller of [`git_show`] gives:
/// that of
/// [`unredirected`] with `LC_ALL` as `sources` hold it, or with none where they hold none, so
/// each locale variable reaches Git as the caller set it. Git then reads the name under the
/// caller's locale, as it does for the caller, and writes its words in the caller's language.
///
/// # Errors
///
/// `as_given` returns the reason of [`unredirected`].
fn as_given(sources: &Sources) -> Result<Environ, String> {
    let mut own = unredirected(sources)?;
    match environ::get(&sources.environ, "LC_ALL") {
        Some(held) => environ::set(&mut own, "LC_ALL", held.clone()),
        None => environ::remove(&mut own, "LC_ALL"),
    }
    Ok(own)
}

/// `shown` starts `git --no-replace-objects -c core.useReplaceRefs=false -C <root> <args> <last>`
/// in the environment of [`unredirected`], as [`started`] starts it.
fn shown(sources: &Sources, args: &[&str], last: &[&OsStr]) -> Result<Output, Refusal> {
    let environ = unredirected(sources).map_err(unbounded)?;
    started(sources, &environ, args, last)
}

/// `started` starts `git --no-replace-objects -c core.useReplaceRefs=false -C <root> <args> <last>`
/// in `environ`, to which [`git::output`] adds `GIT_NO_REPLACE_OBJECTS=1`, so Git reads each
/// object as the repository stores it. From Git 2.42 on the flag holds that whatever the
/// configuration sets; [`STORED`] overrides a repository's `core.useReplaceRefs=true` on an
/// earlier Git as well. The names of the environment of `sources` are checked ahead of the start.
fn started(
    sources: &Sources,
    environ: &Environ,
    args: &[&str],
    last: &[&OsStr],
) -> Result<Output, Refusal> {
    let mut full = vec![OsStr::new("--no-replace-objects")];
    full.extend(STORED.iter().map(OsStr::new));
    full.extend([OsStr::new("-C"), sources.root.as_os_str()]);
    full.extend(args.iter().map(OsStr::new));
    full.extend(last.iter().copied());
    environ::check(&sources.environ)
        .map_err(|error| Refusal::fault(text!("git: ", error.to_string())))?;
    git::output(environ, &full).map_err(|error| Refusal::fault(Text::from(error.to_string())))
}

fn argument(text: &Text) -> Result<OsString, Refusal> {
    text.to_os().ok_or_else(|| unencodable(text))
}

/// `unencodable` is the fault of a text that cannot be given to Git as an argument, which shows
/// `text`.
fn unencodable(text: &Text) -> Refusal {
    Refusal::fault(text!(
        "the argument ",
        text.repr(),
        " cannot be encoded for git"
    ))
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
