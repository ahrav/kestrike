//! [`scan`] reads one commit's tree and the attribute lines of its Rust files through Git, and writes
//! the refusals the rules give.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::TOOL;
use super::admissions::{ADMISSIONS, MANIFEST, admissions};
use super::manifests::{self, on_stack};
use super::rules::{Entry, Finding, findings, marked_lines, shown, tree_entries};
use crate::environ::{Environ, set};
use crate::git;
use crate::stream::emit;
use crate::text::{Text, strip_str};

const HINT: &str = "AGENTS.md states the rule under \"What gets committed\", and \
                    verification/end-to-end-benchmarks.json admits an end-to-end benchmark by name with \
                    its reason";

/// What `git grep` selects under `LC_ALL=C`: a line whose bytes ahead of its first `#` are ASCII
/// spaces, ASCII control bytes or bytes from 0x80 up, with `bench` or `feature` behind that `#` and no
/// NUL between them. Each
/// character of Python's `\s` encodes in UTF-8 to such bytes, so the selection holds every line the
/// attribute patterns can refuse. The selection's time stays linear in a line's length because `^`
/// anchors each match at the line's first byte and `LC_ALL=C` makes each class match one byte.
const ATTRIBUTE_LINES: &str = "^[^[:graph:]]*#.*(bench|feature)";

/// Why a scan ends with no verdict: the variant gives the exit code, and the text the line [`scan`]
/// writes to `summary` as `{TOOL}: {text}`.
enum Unjudged {
    /// Exit 1: Git that cannot start, a name of the commit that is no UTF-8, a work tree's top that
    /// cannot be entered, or a `git grep` record of no form Git writes.
    Uncaught(String),
    /// Exit 2: a Git command that exits with a status the step does not pass, or a manifest or the
    /// admissions file the scan cannot read or judge.
    Failed(String),
}

/// `scan` judges the tree of the commit `head` names and returns 0 for no refusal, 1 for a refusal, 2
/// for a Git command that exits with a status its step rejects or a manifest or an admissions file the
/// scan cannot read, 1 for a Git the scan needs that cannot start or whose wait fails, a name of the commit that is no
/// UTF-8, a work tree's top that cannot be entered or a `git grep` record of no form Git writes (a
/// counted line's number is ASCII digits behind an optional `-`), and 120 for a write that failed.
/// When the tree holds no
/// refusal, `scan` returns 0 without writing. Otherwise it joins the refusal lines, writes them to
/// `refusals`, then writes the summary to `summary`. The line of a scan with no verdict goes to
/// `summary`, and so does the error of a failed write to `refusals`.
///
/// Git starts in `environ` and the process's working directory, with `--no-replace-objects`; the
/// start tries each candidate along the `PATH` of `environ` by the rule of [`git::spawned`], and a
/// start that fails returns 1, except the start of the one `git cat-file --batch-check`, behind
/// whose failure the scan reads each path again. The
/// `git grep` child alone takes a copy of `environ` with `LC_ALL=C`, so its pattern reads bytes: it
/// selects lines with `bench` or `feature` after the first `#` when the bytes before `#` are ASCII
/// spaces, ASCII control bytes or bytes from 0x80 up, and `scan` then judges each selected line from
/// its first byte by the attribute patterns. `head` resolves to a commit, directly or through a tag.
/// The scan holds the tree's whole listing and the whole output of `git grep` in memory, with no size
/// limit, and reads the admissions file and then each manifest, one blob at a time: it refuses a blob
/// listed above 1,048,576 bytes ahead of its read, and a blob whose bytes read pass that count once
/// it holds them whole. The scan parses and drops the admissions file's JSON and each manifest's TOML
/// on a thread with a stack of 64 MiB. Ahead of the first read one `git cat-file --batch-check` resolves
/// `<commit>:<path>` of each blob the scan reads; where an answer differs from the listing's object
/// id or the command fails, the scan resolves each path again before reading its blob, and returns 2
/// where Git rejects that lookup or names another object.
/// Where `git grep` exits 0 or 1 beside an error for a blob Git cannot read, the scan judges that file
/// by its path alone. An entry of the work tree's top named as the commit's id makes the revision of
/// `git grep` ambiguous, and `scan` returns 2.
///
/// The caller catches or ignores SIGXFSZ and ignores SIGPIPE, so a write past the soft file size limit
/// fails with `EFBIG`, a write to a pipe with no reader fails with `EPIPE`, and `scan` returns 120. The
/// caller also leaves SIGCHLD at a disposition that keeps a child's status, without `SA_NOCLDWAIT`, and
/// reaps no Git child of the scan itself: otherwise, on Linux, the wait for a Git child the scan
/// needs that started fails and `scan` returns 1, and a failed wait for the one
/// `git cat-file --batch-check` makes the scan resolve each path again. On a target other than
/// Linux, a Git start that fails behind the standard library's fork under an ignored SIGCHLD or
/// `SA_NOCLDWAIT`, or whose forked child another thread reaps, panics in the standard library.
pub fn scan(
    environ: &Environ,
    head: &OsStr,
    refusals: BorrowedFd<'_>,
    summary: BorrowedFd<'_>,
) -> u8 {
    let (commit, found) = match judged(environ, head) {
        Ok(judged) => judged,
        Err(unjudged) => {
            let (code, text) = match unjudged {
                Unjudged::Uncaught(text) => (1, text),
                Unjudged::Failed(text) => (2, text),
            };
            return emit(summary, &format!("{TOOL}: {text}\n")).map_or(120, |()| code);
        }
    };
    if found.is_empty() {
        return 0;
    }
    let lines: String = found.iter().map(Finding::line).collect();
    if let Err(error) = emit(refusals, &lines) {
        let _ = emit(summary, &format!("{TOOL}: the refusal lines: {error}\n"));
        return 120;
    }
    let short: String = commit.chars().take(12).collect();
    let line = format!("{TOOL}: {short} holds {} refused; {HINT}\n", found.len());
    emit(summary, &line).map_or(120, |()| 1)
}

/// `judged` returns the commit `head` names and the findings of its tree. `--end-of-options` keeps a
/// `head` that opens with `-` a revision. `ls-tree` takes `--full-tree` because from a subdirectory it
/// lists that subtree alone, with paths relative to it, and `-z` so that each path stands as its bytes,
/// unquoted. `git grep` runs at the work tree's top, passed as `-C` where `--show-cdup` answers a path,
/// because a tree search from a subdirectory covers that subtree alone. Its options hold the record's
/// layout and the pattern's syntax whatever `color.*`, `grep.column` and `grep.patternType` set, and
/// `--text` searches a file an attribute marks as binary.
fn judged(environ: &Environ, head: &OsStr) -> Result<(String, Vec<Finding>), Unjudged> {
    let mut revision = head.to_os_string();
    revision.push("^{commit}");
    let words = [
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--end-of-options"),
        &revision,
    ];
    let named = read(environ, None, &words, &[0])?;
    let commit = std::str::from_utf8(&named)
        .map(|named| strip_str(named).to_owned())
        .map_err(|_| {
            Unjudged::Uncaught("git rev-parse: the commit's name is no UTF-8".to_owned())
        })?;
    let words = ["ls-tree", "-r", "-z", "-l", "--full-tree", &commit];
    let entries = tree_entries(&read(environ, None, &words, &[0])?);
    let reads: Vec<&Entry> = entries
        .iter()
        .filter(|entry| entry.path == ADMISSIONS.as_bytes() || manifest(entry))
        .collect();
    let lookup = (!listed(environ, &commit, &reads)).then_some(commit.as_str());
    let twice = |path: &[u8]| {
        let path = Text::from_os(OsStr::from_bytes(path));
        Unjudged::Failed(format!("git ls-tree: the tree lists {path} twice"))
    };
    let mut admissions_records = entries
        .iter()
        .filter(|entry| entry.path == ADMISSIONS.as_bytes());
    let admitted = match (admissions_records.next(), admissions_records.next()) {
        (Some(_), Some(_)) => return Err(twice(ADMISSIONS.as_bytes())),
        (Some(entry), None) => {
            let text = blob_text(environ, entry, &Text::from(ADMISSIONS), lookup)?;
            on_stack(|| admissions(&text))
                .map_err(|error| {
                    Unjudged::Failed(format!(
                        "{ADMISSIONS}: the admissions reader thread does not start: {error}"
                    ))
                })?
                .map_err(Unjudged::Failed)?
        }
        (None, _) => Vec::new(),
    };
    let mut listed = HashSet::new();
    let mut parsed = Vec::new();
    for entry in entries.iter().filter(|entry| manifest(entry)) {
        let repeated = || {
            entries
                .iter()
                .filter(|other| other.path == entry.path)
                .count()
                > 1
        };
        if !listed.insert(&entry.path) || (!entry.regular && repeated()) {
            return Err(twice(&entry.path));
        }
        let path = Text::from_os(OsStr::from_bytes(&entry.path));
        let manifest = manifests::read(&blob_text(environ, entry, &path, lookup)?)
            .map_err(|error| {
                Unjudged::Failed(format!(
                    "{path}: the manifest's reader thread does not start: {error}"
                ))
            })?
            .map_err(|error| Unjudged::Failed(format!("{path} is not TOML: {error}")))?;
        parsed.push((path, manifest));
    }
    let top = top(&read(environ, None, &["rev-parse", "--show-cdup"], &[0])?);
    if let Some(top) = &top {
        entered(top)?;
    }
    let words = [
        "grep",
        "--no-color",
        "--no-column",
        "--text",
        "-z",
        "-n",
        "-E",
        "-e",
        ATTRIBUTE_LINES,
        &commit,
    ];
    let mut bytewise = environ.clone();
    set(&mut bytewise, "LC_ALL", OsString::from("C"));
    let marked = {
        let records = read(&bytewise, top.as_deref(), &words, &[0, 1])?;
        marked_lines(&records, &commit).map_err(|at| {
            Unjudged::Uncaught(format!(
                "git grep: the record at byte {at} is of no form Git writes"
            ))
        })?
    };
    Ok((commit, findings(&entries, &marked, &admitted, &parsed)))
}

fn manifest(entry: &Entry) -> bool {
    entry.path.rsplit(|&byte| byte == b'/').next() == Some(MANIFEST.as_bytes())
}

fn spelled(commit: &str, path: &[u8]) -> OsString {
    let mut word = OsString::from(format!("{commit}:"));
    word.push(OsStr::from_bytes(path));
    word
}

/// `listed` returns `true` for empty `reads`. Otherwise it resolves each `<commit>:<path>` of `reads`
/// in one `git cat-file --batch-check=%(objectname) -Z` call, with NUL-terminated names, and returns `true` only where Git exits 0 and its answers are the
/// records' object ids in order.
fn listed(environ: &Environ, commit: &str, reads: &[&Entry]) -> bool {
    if reads.is_empty() {
        return true;
    }
    let mut names = Vec::new();
    for entry in reads {
        names.extend_from_slice(spelled(commit, &entry.path).as_bytes());
        names.push(0);
    }
    let words = ["cat-file", "--batch-check=%(objectname)", "-Z"];
    let started = git::git_spawned(environ, |git| {
        git.arg("--no-replace-objects")
            .args(words)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        Ok(())
    });
    started
        .and_then(|child| git::fed(child, &names))
        .is_ok_and(|output| {
            let ids = reads
                .iter()
                .map(|entry| entry.id.as_deref().unwrap_or_default());
            output.status.success()
                && output
                    .stdout
                    .split(|&byte| byte == 0)
                    .eq(ids.chain([&[][..]]))
        })
}

/// The scan rejects a manifest or an admissions file whose listed size or whose read exceeds this
/// many bytes.
const BOUND: u64 = 1 << 20;

/// `blob_text` reads the blob of `entry` by its object id and returns its text. It refuses, in this
/// order, a non-regular entry, a listed size above [`BOUND`], a missing object id, a `<lookup>:<path>`
/// that `git rev-parse` fails on or resolves to another object where `lookup` names a commit, a failed
/// read, returned bytes above [`BOUND`] and invalid UTF-8. Each error displays `path` using
/// [`Text`]'s `Display` implementation.
fn blob_text(
    environ: &Environ,
    entry: &Entry,
    path: &Text,
    lookup: Option<&str>,
) -> Result<String, Unjudged> {
    if !entry.regular {
        return Err(Unjudged::Failed(format!(
            "{path} is a link or a submodule, and no regular file"
        )));
    }
    if let Some(size) = entry.size.filter(|&size| size > BOUND) {
        return Err(over(path, size));
    }
    let Some(id) = &entry.id else {
        return Err(Unjudged::Failed(format!(
            "git ls-tree: the record of {path} is of no form Git writes"
        )));
    };
    let at_path = |error| match error {
        Unjudged::Uncaught(text) => Unjudged::Uncaught(format!("{path}: {text}")),
        Unjudged::Failed(text) => Unjudged::Failed(format!("{path}: {text}")),
    };
    if let Some(commit) = lookup {
        let mut words = ["rev-parse", "--verify", "--default"]
            .map(OsString::from)
            .to_vec();
        words.push(spelled(commit, &entry.path));
        let answer = read(environ, None, &words, &[0]).map_err(at_path)?;
        let answer = answer.strip_suffix(b"\n").unwrap_or(&answer);
        if answer != id.as_slice() {
            return Err(Unjudged::Failed(format!(
                "{path}: {commit}:{path} names {}, and the listing {}",
                answer.escape_ascii(),
                String::from_utf8_lossy(id)
            )));
        }
    }
    let words = [
        OsStr::new("cat-file"),
        OsStr::new("blob"),
        OsStr::from_bytes(id),
    ];
    let bytes = read(environ, None, &words, &[0]).map_err(at_path)?;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > BOUND {
        return Err(over(path, size));
    }
    String::from_utf8(bytes)
        .map_err(|error| Unjudged::Failed(format!("{path}: {}", error.utf8_error())))
}

fn over(path: &Text, size: u64) -> Unjudged {
    Unjudged::Failed(format!(
        "{path} holds {size} bytes, over the {BOUND} the scan reads"
    ))
}

/// `entered` resolves `top/.`, which needs search permission on `top`, so it fails where `git -C top`
/// cannot change to `top`: a missing path, an entry that is no directory, or a directory this process
/// may not search.
fn entered(top: &OsStr) -> Result<(), Unjudged> {
    match std::fs::metadata(Path::new(top).join(".")) {
        Ok(_) => Ok(()),
        // Joining `.` adds one byte where `top` ends in `/` and two otherwise, so a `top` that fits
        // the path length limit can still give `ENAMETOOLONG` here; a `top` that resolves to a
        // directory then goes to `git -C`.
        Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => {
            match std::fs::metadata(top) {
                Ok(status) if status.is_dir() => Ok(()),
                Ok(_) => Err(io::Error::from_raw_os_error(libc::ENOTDIR)),
                Err(own) => Err(own),
            }
        }
        Err(error) => Err(error),
    }
    .map_err(|error| {
        let top = Text::from_os(top);
        Unjudged::Uncaught(format!("the work tree's top {}: {error}", shown(&top)))
    })
}

/// `top` strips the answer of `git rev-parse --show-cdup` as `str.strip` strips its `surrogateescape`
/// decoding and returns the bytes that remain, or `None` for an empty answer.
fn top(cdup: &[u8]) -> Option<OsString> {
    let top = Text::from_os(OsStr::from_bytes(cdup)).strip();
    (!top.is_empty()).then(|| {
        top.to_os()
            .expect("a surrogateescape decoding encodes back to its bytes")
    })
}

/// `read` returns the standard output of `git --no-replace-objects [-C top] <words>` where Git exits
/// with a code in `passing`. From Git 2.42 on, `--no-replace-objects` reads each object as stored whatever the
/// environment and the configuration set. Git that cannot start is [`Unjudged::Uncaught`] with the
/// start's error; any other exit is [`Unjudged::Failed`] with the command named by `words` and Git's
/// standard error.
fn read<S: AsRef<OsStr>>(
    environ: &Environ,
    top: Option<&OsStr>,
    words: &[S],
    passing: &[i32],
) -> Result<Vec<u8>, Unjudged> {
    let mut args: Vec<OsString> = vec!["--no-replace-objects".into()];
    if let Some(top) = top {
        args.extend(["-C".into(), top.to_os_string()]);
    }
    args.extend(words.iter().map(|word| word.as_ref().to_os_string()));
    let output =
        git::output(environ, &args).map_err(|error| Unjudged::Uncaught(error.to_string()))?;
    if output
        .status
        .code()
        .is_some_and(|code| passing.contains(&code))
    {
        Ok(output.stdout)
    } else {
        Err(Unjudged::Failed(
            git::failed(words, &output.stderr).to_string(),
        ))
    }
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
