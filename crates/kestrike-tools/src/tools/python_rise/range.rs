//! [`read`] walks the first-parent line from a base to a head and judges each commit's Python
//! changes against the commit's first parent.
//!
//! Every Git child starts through [`crate::git`] in the environment the caller gives, and Git
//! finds the repository from that environment and the process's working directory. An
//! unexpected format triggers a [`Refusal`]. Each reader passes only records it parses
//! completely.

use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fmt;

use super::exceptions::{EXCEPTIONS, named};
use super::rows::{feeds, row_path, rowed};
use super::rule::{Before, Change, Counts, Row, fault, frozen, raised, shown};
use super::script::{Kind, NAMES_PYTHON, faults, kind};
use crate::environ::Environ;
use crate::git::{self, GitError, blob_bytes, is_object_id};
use crate::text::Text;

/// Why a range has no verdict.
#[derive(Debug)]
pub enum Refusal {
    /// Git did not start or exited with a failure.
    Git(GitError),
    /// `Input` covers unsupported ranges and malformed Git replies.
    Input(String),
}

impl From<GitError> for Refusal {
    fn from(error: GitError) -> Self {
        Self::Git(error)
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git(error) => error.fmt(f),
            Self::Input(text) => f.write_str(text),
        }
    }
}

/// The verdict of one range.
#[derive(Debug, PartialEq, Eq)]
pub struct Range {
    /// The base commit's full object ID.
    pub base: String,
    /// The head commit's full object ID.
    pub head: String,
    /// The count of commits on the first-parent line from the head down to but excluding the
    /// base.
    pub commits: usize,
    /// The count of distinct paths ending in `.py` that those commits add, change or delete.
    pub files: usize,
    /// One line per fault of each commit, oldest commit first and by path within a commit: the
    /// commit's full id, a space, the path and the fault.
    pub faults: Vec<String>,
}

/// One record of `git diff-tree --raw`: whether the entry is a regular file at the first parent
/// (`was`) and at the commit (`regular`), its two object ids and its status letter.
struct Entry {
    was: bool,
    regular: bool,
    old: String,
    new: String,
    status: u8,
}

fn other(command: &str, parent: &str, commit: &str) -> Refusal {
    Refusal::Input(format!(
        "git diff-tree {command} {parent} {commit}: a record has another form"
    ))
}

/// `commit` returns the full id of the commit `rev` names. `--end-of-options` keeps a `rev` that
/// opens with `-` a revision, and `^{commit}` peels a tag.
///
/// # Errors
///
/// `commit` returns Git's failure for a `rev` that Git resolves to no commit. It refuses a reply
/// other than one full object id and one line feed, as Git gives for a negated revision.
fn commit(environ: &Environ, option: &str, rev: &OsStr) -> Result<String, Refusal> {
    let mut named = rev.to_owned();
    named.push("^{commit}");
    let args = [
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--end-of-options"),
        &named,
    ];
    let reply = git::git(environ, &args)?;
    match reply.strip_suffix('\n') {
        Some(id) if is_object_id(id) => Ok(id.to_owned()),
        _ => Err(Refusal::Input(format!(
            "{option} {} names no single commit",
            Text::from_os(rev).repr()
        ))),
    }
}

/// `line` returns the commits on the first-parent path from `head` down to but excluding `base`,
/// oldest first, each as the pair of its first parent and itself. A `head` that is `base` holds
/// no commit. For any other `head`, `line` lists the first-parent path of `head` with `base`
/// excluded, and takes the listing only as an unbroken chain: the first row's commit is `head`,
/// each next row's commit is the first parent of the row before, and the last row's first parent
/// is `base`. That chain is the first-parent path from `head` to `base` whatever rows Git's
/// exclusion leaves in the listing for a `base` off the path.
///
/// # Errors
///
/// `line` refuses a `base` that the walk from `head` along first parents does not reach: a
/// listing that is empty, or whose last row's first parent is absent or another commit. It
/// refuses a listing whose last line lacks its line feed, whose next commit is not the first
/// parent of the one before, that lists `base`, or that holds a word other than a full object
/// id.
fn line(environ: &Environ, base: &str, head: &str) -> Result<Vec<(String, String)>, Refusal> {
    if base == head {
        return Ok(Vec::new());
    }
    let excluded = format!("^{base}");
    let args = [
        "rev-list",
        "--first-parent",
        "--parents",
        head,
        &excluded,
        "--",
    ];
    let listed = git::git(environ, &args)?;
    let form = || {
        Refusal::Input(format!(
            "git rev-list --first-parent --parents {head} ^{base}: a line has another form"
        ))
    };
    let rows = match listed.strip_suffix('\n') {
        Some(rows) => rows.split('\n').collect(),
        None if listed.is_empty() => Vec::new(),
        None => return Err(form()),
    };
    let mut pairs = Vec::new();
    let mut next = Some(head);
    for row in rows {
        let mut ids = row.split(' ');
        let commit = ids.next().unwrap_or_default();
        if next != Some(commit) || commit == base || !row.split(' ').all(is_object_id) {
            return Err(form());
        }
        next = ids.next();
        if let Some(parent) = next {
            pairs.push((parent.to_owned(), commit.to_owned()));
        }
    }
    if next != Some(base) {
        return Err(Refusal::Input(format!(
            "the base {base} is not on the first-parent line of the head {head}"
        )));
    }
    pairs.reverse();
    Ok(pairs)
}

fn stdout(environ: &Environ, args: &[&str]) -> Result<Vec<u8>, Refusal> {
    let output = git::output(environ, args)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(git::failed(args, &output.stderr).into())
    }
}

/// `records` splits a reply written under `-z` at its NUL bytes, or returns `None` for a reply
/// whose last record lacks a terminating NUL.
fn records(reply: &[u8]) -> Option<Vec<&[u8]>> {
    if reply.is_empty() {
        return Some(Vec::new());
    }
    let whole = reply.strip_suffix(b"\0")?;
    Some(whole.split(|&byte| byte == 0).collect())
}

/// The options both differences take. `--no-renames` lists a rename as a deletion and an
/// addition, `--no-relative` keeps each path whole under `diff.relative`, and
/// `--ignore-submodules=none` lists a gitlink under `diff.ignoreSubmodules`.
const COMPARED: [&str; 6] = [
    "diff-tree",
    "-r",
    "-z",
    "--no-renames",
    "--no-relative",
    "--ignore-submodules=none",
];

/// `entries` reads `git diff-tree --raw` of `parent` and `commit`: each changed path with its
/// record.
fn entries(
    environ: &Environ,
    parent: &str,
    commit: &str,
) -> Result<HashMap<Vec<u8>, Entry>, Refusal> {
    let mut args = COMPARED.to_vec();
    args.extend(["--raw", "--no-abbrev", parent, commit, "--"]);
    let reply = stdout(environ, &args)?;
    let refused = || other("--raw", parent, commit);
    let fields = records(&reply).ok_or_else(refused)?;
    let mut found = HashMap::new();
    for pair in fields.chunks(2) {
        let [record, path] = pair else {
            return Err(refused());
        };
        let record = std::str::from_utf8(record).map_err(|_| refused())?;
        let parts: Vec<&str> = record.split(' ').collect();
        let [before, after, old, new, status] = parts.as_slice() else {
            return Err(refused());
        };
        let mode = |mode: &str| mode.len() == 6 && mode.bytes().all(|byte| byte.is_ascii_digit());
        let formed = before.strip_prefix(':').is_some_and(mode)
            && mode(after)
            && is_object_id(old)
            && is_object_id(new)
            && matches!(*status, "A" | "D" | "M" | "T")
            && !path.is_empty();
        let file = |mode: &str| matches!(mode, "100644" | "100755");
        let entry = Entry {
            was: before.strip_prefix(':').is_some_and(file),
            regular: file(after),
            old: (*old).to_owned(),
            new: (*new).to_owned(),
            status: status.as_bytes().first().copied().unwrap_or_default(),
        };
        if !formed || found.insert(path.to_vec(), entry).is_some() {
            return Err(refused());
        }
    }
    Ok(found)
}

/// `counts` reads `git diff-tree --numstat` of `parent` and `commit`: each changed path with the
/// lines Git counts as added and as removed, or `None` for a path Git prints `-` for, as it does
/// for binary files. `--no-textconv` and `--no-ext-diff` keep the counts those of the two blobs,
/// and `--diff-algorithm=myers` keeps them the same under any `diff.algorithm`.
fn counts(
    environ: &Environ,
    parent: &str,
    commit: &str,
) -> Result<HashMap<Vec<u8>, Counts>, Refusal> {
    let mut args = COMPARED.to_vec();
    args.extend([
        "--numstat",
        "--no-textconv",
        "--no-ext-diff",
        "--diff-algorithm=myers",
        parent,
        commit,
        "--",
    ]);
    let reply = stdout(environ, &args)?;
    let refused = || other("--numstat", parent, commit);
    let mut found = HashMap::new();
    for record in records(&reply).ok_or_else(refused)? {
        let mut fields = record.splitn(3, |&byte| byte == b'\t');
        let (Some(added), Some(removed), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            return Err(refused());
        };
        let count = |digits: &[u8]| {
            let plain = !digits.is_empty() && digits.iter().all(u8::is_ascii_digit);
            let text = std::str::from_utf8(digits).ok().filter(|_| plain)?;
            text.parse::<u64>().ok()
        };
        let counted = match (added, removed) {
            (b"-", b"-") => None,
            _ => Some((
                count(added).ok_or_else(refused)?,
                count(removed).ok_or_else(refused)?,
            )),
        };
        if path.is_empty() || found.insert(path.to_vec(), counted).is_some() {
            return Err(refused());
        }
    }
    Ok(found)
}

/// `row` returns the state of the row file of the Python file at `path`, whose record is
/// `python`, among the `changed` records of one commit. Where the commit adds the row file or
/// changes its bytes, `row` returns `Row::Irregular` if either file is irregular at the commit.
/// Otherwise, `row` reads both blobs at the commit by their object ids, and with them the row
/// file's blob at the first parent where that entry is a regular file.
fn row(
    environ: &Environ,
    changed: &HashMap<Vec<u8>, Entry>,
    path: &[u8],
    python: &Entry,
) -> Result<Row, Refusal> {
    let Some(set) = changed
        .get(&row_path(path))
        .filter(|row| row.status != b'D' && row.old != row.new)
    else {
        return Ok(Row::Kept);
    };
    if !(set.regular && python.regular) {
        return Ok(Row::Irregular);
    }
    let mut ids = vec![set.new.clone(), python.new.clone()];
    if set.was {
        ids.push(set.old.clone());
    }
    let mut blobs = blob_bytes(environ, &ids)?.into_iter();
    let mut blob = || {
        blobs.next().flatten().ok_or_else(|| {
            Refusal::Input(format!(
                "git cat-file --batch: {} is no blob Git reads",
                ids.join(" or ")
            ))
        })
    };
    let (held, file) = (blob()?, blob()?);
    let before = match (set.status, set.was) {
        (b'A', _) => Before::Absent,
        (_, false) => Before::Irregular,
        (_, true) => Before::Held(blob()?),
    };
    Ok(Row::Set {
        held,
        lines: feeds(&file),
        before,
    })
}

/// `excepted` returns the paths that [`EXCEPTIONS`] names in the tree of the commit `base`. When
/// `base` lacks [`EXCEPTIONS`], `excepted` returns an empty set. `excepted` returns
/// `Refusal::Input` if the [`EXCEPTIONS`] entry has a Git mode other than `100644` or `100755`.
fn excepted(environ: &Environ, base: &str) -> Result<BTreeSet<Vec<u8>>, Refusal> {
    let refused =
        |reason: &str| Refusal::Input(format!("{EXCEPTIONS} at the base {base} {reason}"));
    let args = ["ls-tree", "-z", "--full-tree", base, "--", EXCEPTIONS];
    let listed = stdout(environ, &args)?;
    if listed.is_empty() {
        return Ok(BTreeSet::new());
    }
    let entry = listed.strip_suffix(format!("\t{EXCEPTIONS}\0").as_bytes());
    let entry = entry.and_then(|entry| std::str::from_utf8(entry).ok());
    let file = entry.and_then(|entry| {
        let modes = ["100644 blob ", "100755 blob "];
        modes.iter().find_map(|mode| entry.strip_prefix(mode))
    });
    let id = file.filter(|id| is_object_id(id));
    let id = id.ok_or_else(|| refused("is no regular file"))?;
    let held = blob_bytes(environ, &[id.to_owned()])?.pop().flatten();
    let held = held.ok_or_else(|| refused("is a blob Git does not give"))?;
    named(&held).map_err(|reason| refused(&reason))
}

/// `unnamed` closes the fault of a path that the base's exceptions do not name.
fn unnamed(path: &[u8]) -> String {
    format!("; {EXCEPTIONS} at the base does not name {}", shown(path))
}

/// `judged` returns the faults of `commit` against `parent` among the `changed` records, each
/// with its path. A Python path counts as added where the commit adds it or changes its type.
/// Each Python path that the commit adds or changes and `named` omits gets the fault of
/// [`frozen`] and `unnamed(path)`. If the initial [`fault`] check of a Python file in `named`
/// finds a fault, `judged` checks the row. For
/// each surviving non-Python path whose blob or regular-file status changes, `judged` reads
/// the blob at the commit and the blob at the first parent, each where the entry is a regular
/// file and one path at a time. `judged` applies [`raised`] to row files for unlisted Python
/// paths and [`faults`] to every other file under review, the row file of a Python path in
/// `named` among them. `judged` requires a regular file when the commit sets [`EXCEPTIONS`].
fn judged(
    environ: &Environ,
    named: &BTreeSet<Vec<u8>>,
    (parent, commit): (&str, &str),
    changed: &HashMap<Vec<u8>, Entry>,
) -> Result<Vec<(Vec<u8>, String)>, Refusal> {
    let set = |(_, entry): &(&Vec<u8>, &Entry)| entry.status != b'D';
    let (python, rest): (Vec<_>, Vec<_>) = changed
        .iter()
        .filter(set)
        .partition(|(path, _)| path.ends_with(b".py"));
    let mut found = Vec::new();
    for (path, entry) in changed.iter().filter(set) {
        let below = path.strip_prefix(EXCEPTIONS.as_bytes());
        if below.is_some_and(|rest| rest.first().map_or(!entry.regular, |byte| *byte == b'/')) {
            let fault = "the commit leaves the exceptions file as no regular file";
            found.push((path.clone(), format!("{}: {fault}", shown(path))));
        }
    }
    let counted = match python.is_empty() {
        true => HashMap::new(),
        false => counts(environ, parent, commit)?,
    };
    for (path, entry) in python {
        let Some(counts) = counted.get(path) else {
            return Err(other("--numstat", parent, commit));
        };
        let change = Change {
            path: path.clone(),
            added: matches!(entry.status, b'A' | b'T'),
            counts: *counts,
            row: Row::Kept,
        };
        let text = if !named.contains(path) {
            Some(frozen(&change) + &unnamed(path))
        } else if fault(&change).is_some() {
            fault(&Change {
                row: row(environ, changed, path, entry)?,
                ..change
            })
        } else {
            None
        };
        found.extend(text.map(|text| (path.clone(), text)));
    }
    let rest = rest
        .into_iter()
        .filter(|(_, entry)| entry.old != entry.new || entry.was != entry.regular);
    for (path, entry) in rest {
        let added = entry.status == b'A';
        let mut ids = Vec::new();
        ids.extend(entry.regular.then(|| entry.new.clone()));
        ids.extend((entry.was && !added).then(|| entry.old.clone()));
        let mut blobs = blob_bytes(environ, &ids)?.into_iter();
        let mut blob = |held: bool| match held.then(|| blobs.next().flatten()) {
            Some(None) => Err(Refusal::Input(
                "git cat-file --batch: a changed entry is no blob Git reads".to_owned(),
            )),
            Some(read) => Ok(read),
            None => Ok(None),
        };
        let (held, before) = (blob(entry.regular)?, blob(entry.was && !added)?);
        let (held, before) = (held.as_deref(), before.as_deref());
        let (subject, reasons) = match rowed(path).filter(|python| !named.contains(*python)) {
            Some(python) => (python, raised(added, held, before).into_iter().collect()),
            None => {
                let old = if added {
                    Kind::default()
                } else {
                    kind(path, before)
                };
                let new = kind(path, held);
                (path.as_slice(), faults(new, old, named.contains(path)))
            }
        };
        for reason in reasons {
            let close = if reason == NAMES_PYTHON {
                String::new()
            } else {
                unnamed(subject)
            };
            found.push((path.clone(), format!("{}: {reason}{close}", shown(path))));
        }
    }
    found.sort();
    Ok(found)
}

/// `read` judges the commits on the first-parent line from `base`, excluded, to `head`,
/// included, each against its first parent, with every Git child started in `environ`, under
/// the paths that the exceptions file names in the tree of `base`. It counts the lines of a
/// commit only where the commit adds or changes a path ending in `.py`, and reads the count in
/// the row file of a named Python path only where that path's change fails without it. `read`
/// also judges a changed row file with [`raised`] when the base exceptions omit its Python
/// path, and every remaining path whose bytes the commit sets with [`faults`]. For each such
/// path, `read` reads the whole blob at each revision where the entry is a regular file. Each
/// child gets an empty
/// `GIT_GRAFT_FILE` and an empty `GIT_SHALLOW_FILE`, each a path that names no file, so Git
/// reads each commit's stored parents in a repository with grafts and in a shallow one, and
/// `--` behind the revisions of each listing keeps a file named as a commit's id out of them.
/// A commit of the range that a shallow repository lacks ends the read with Git's failure.
///
/// # Errors
///
/// `read` returns a [`Refusal`] for a `base` or `head` that names no single commit, for a `base`
/// off the first-parent line of `head`, for an exceptions file of another form than
/// [`named`] reads, for a changed regular file whose blob Git does not give, for a Git child
/// that does not start or exits with a failure, and for a reply of another form than its reader
/// takes.
pub fn read(environ: &Environ, base: &OsStr, head: &OsStr) -> Result<Range, Refusal> {
    let mut stored = environ.clone();
    for name in ["GIT_GRAFT_FILE", "GIT_SHALLOW_FILE"] {
        crate::environ::set(&mut stored, name, OsString::new());
    }
    let environ = &stored;
    let base = commit(environ, "--base", base)?;
    let head = commit(environ, "--head", head)?;
    let pairs = line(environ, &base, &head)?;
    let named = excepted(environ, &base)?;
    let mut files = BTreeSet::new();
    let mut faults = Vec::new();
    for (parent, commit) in &pairs {
        let changed = entries(environ, parent, commit)?;
        files.extend(
            changed
                .keys()
                .filter(|path| path.ends_with(b".py"))
                .cloned(),
        );
        for (_, text) in judged(environ, &named, (parent, commit), &changed)? {
            faults.push(format!("{commit} {text}"));
        }
    }
    Ok(Range {
        base,
        head,
        commits: pairs.len(),
        files: files.len(),
        faults,
    })
}
