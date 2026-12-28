//! [`scan`] reads one commit's tree and the attribute lines of its Rust files through Git, and writes
//! the refusals the rules give.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt;

use super::TOOL;
use super::admissions::{ADMISSIONS, MANIFEST, admissions};
use super::manifests::{self, on_stack};
use super::rules::{Entry, Finding, PROFILE, RECORD, findings, marked_lines, tree_entries};
use crate::environ::{Environ, set};
use crate::git;
use crate::json::{self, Value};
use crate::python::hexdigest;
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

/// The word that asks `git grep` for one search thread, the count at which Git starts no search
/// thread and searches in its main thread. With no count on its command line Git takes the count
/// `grep.threads` names, or one thread for each processor of the host, and a caller's bound on
/// address space can refuse what those threads map. With the word, neither the host's processors nor
/// `grep.threads` sets what the search needs under such a bound, and no caller gets more search
/// threads than Git gave it without the word. The search is slower for it on a host of several
/// processors. Git may still start threads of its own for other work.
const THREADS: &str = "--threads=1";

/// Why a scan ends with no verdict: the variant gives the exit code, and the text the line [`scan`]
/// writes to `summary` as `{TOOL}: {text}`.
enum Unjudged {
    /// Exit 1: Git that cannot start, a name of the commit that is no UTF-8, or a `git grep` record of
    /// no form Git writes.
    Uncaught(String),
    /// Exit 2: a Git command that exits with a status the step does not pass, or a manifest or the
    /// admissions file the scan cannot read or judge.
    Failed(String),
}

/// `scan` judges the tree of the commit `head` names and returns 0 for no refusal, 1 for a refusal, 2
/// for a Git command that exits with a status its step rejects or a manifest or an admissions file the
/// scan cannot read, 1 for a Git the scan needs that cannot start or whose wait fails, a name of the commit that is no
/// UTF-8 or a `git grep` record of no form Git writes (a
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
/// on a thread with a stack of 64 MiB. `git grep` searches with one thread, by the word of `THREADS`,
/// whose doc says why. Ahead of the first read one `git cat-file --batch-check` resolves
/// `<commit>:<path>` of each blob the scan reads; where an answer differs from the listing's object
/// id or the command fails, the scan resolves each path again before reading its blob, and returns 2
/// where Git rejects that lookup or names another object.
/// Where `git grep` exits 0 or 1 beside an error for a blob Git cannot read, the scan judges that file
/// by its path alone. `git grep` reads the commit's tree from its top: the scan gives one verdict from
/// every directory of the checkout, under every work tree that `GIT_WORK_TREE` or `core.worktree`
/// names and under `GIT_LITERAL_PATHSPECS`, and an entry of the work tree named as the commit's id
/// leaves the commit a revision. With `GIT_GLOB_PATHSPECS` and `GIT_NOGLOB_PATHSPECS` both set, Git
/// refuses every pathspec and `scan` returns 2.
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
/// unquoted. `git grep` searches a tree below the place its directory has in the work tree, so its
/// pathspec `:(top)` names the top of the tree and `--full-name` writes each path from there,
/// whatever directory the scan runs in and whatever work tree the caller or the repository's
/// configuration names. `--no-literal-pathspecs` keeps the pathspec's magic under
/// `GIT_LITERAL_PATHSPECS`, and `--` ahead of the pathspec keeps the commit a revision beside a work
/// tree entry of its name. [`THREADS`] asks Git for one search thread, whatever the host's processors
/// and `grep.threads` name. The other options hold the record's layout and the pattern's syntax
/// whatever `color.*`, `grep.column` and `grep.patternType` set, and `--text` searches a file an
/// attribute marks as binary.
fn judged(environ: &Environ, head: &OsStr) -> Result<(String, Vec<Finding>), Unjudged> {
    let mut revision = head.to_os_string();
    revision.push("^{commit}");
    let words = [
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--end-of-options"),
        &revision,
    ];
    let named = read(environ, &words, &[0])?;
    let commit = std::str::from_utf8(&named)
        .map(|named| strip_str(named).to_owned())
        .map_err(|_| {
            Unjudged::Uncaught("git rev-parse: the commit's name is no UTF-8".to_owned())
        })?;
    let words = ["ls-tree", "-r", "-z", "-l", "--full-tree", &commit];
    let entries = tree_entries(&read(environ, &words, &[0])?);
    let reads: Vec<&Entry> = entries
        .iter()
        .filter(|entry| {
            let named = [ADMISSIONS, PROFILE, RECORD];
            named.iter().any(|path| entry.path == path.as_bytes()) || manifest(entry)
        })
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
    let words = [
        "--no-literal-pathspecs",
        "grep",
        THREADS,
        "--no-color",
        "--no-column",
        "--text",
        "--full-name",
        "-z",
        "-n",
        "-E",
        "-e",
        ATTRIBUTE_LINES,
        &commit,
        "--",
        ":(top)",
    ];
    let mut bytewise = environ.clone();
    set(&mut bytewise, "LC_ALL", OsString::from("C"));
    let marked = {
        let records = read(&bytewise, &words, &[0, 1])?;
        marked_lines(&records, &commit).map_err(|at| {
            Unjudged::Uncaught(format!(
                "git grep: the record at byte {at} is of no form Git writes"
            ))
        })?
    };
    let sealed = sealed(environ, &entries, lookup);
    Ok((
        commit,
        findings(&entries, &marked, &admitted, &parsed, sealed),
    ))
}

/// The scan reads a profile of at most this many bytes.
const PROFILE_BOUND: u64 = 4 << 20;

/// `sealed` is `true` where the tree lists [`PROFILE`] and [`RECORD`] once each, both regular files,
/// the record is a JSON object with no repeated key whose `sha256` is a string, and that string is
/// the SHA-256 of the profile's blob in lowercase hexadecimal digits. A blob the scan cannot read, a
/// profile above [`PROFILE_BOUND`] and a record of another form give `false`, so the profile keeps
/// its refusal: only a complete read of both blobs admits it.
fn sealed(environ: &Environ, entries: &[Entry], lookup: Option<&str>) -> bool {
    let one = |path: &str| {
        let mut listed = entries.iter().filter(|entry| entry.path == path.as_bytes());
        listed.next().filter(|_| listed.next().is_none())
    };
    let (Some(profile), Some(record)) = (one(PROFILE), one(RECORD)) else {
        return false;
    };
    let Ok(text) = blob_text(environ, record, &Text::from(RECORD), lookup) else {
        return false;
    };
    let stated = on_stack(|| match json::parse_unique(&text) {
        Ok(Value::Object(record)) => match record.get("sha256") {
            Some(Value::String(digest)) => digest.to_str().map(str::to_owned),
            _ => None,
        },
        _ => None,
    });
    let Ok(Some(stated)) = stated else {
        return false;
    };
    blob(
        environ,
        profile,
        &Text::from(PROFILE),
        lookup,
        PROFILE_BOUND,
    )
    .is_ok_and(|bytes| hexdigest(&bytes) == stated)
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

/// The scan rejects a manifest, an admissions file or a profile's record whose listed size or whose
/// read exceeds this many bytes.
const BOUND: u64 = 1 << 20;

/// `blob_text` returns the text of the blob [`blob`] reads under [`BOUND`], and refuses what `blob`
/// refuses, then invalid UTF-8. Each error displays `path` using [`Text`]'s `Display` implementation.
fn blob_text(
    environ: &Environ,
    entry: &Entry,
    path: &Text,
    lookup: Option<&str>,
) -> Result<String, Unjudged> {
    String::from_utf8(blob(environ, entry, path, lookup, BOUND)?)
        .map_err(|error| Unjudged::Failed(format!("{path}: {}", error.utf8_error())))
}

/// `blob` reads the blob of `entry` by its object id and returns its bytes. It refuses, in this
/// order, a non-regular entry, a listed size above `bound`, a missing object id, a `<lookup>:<path>`
/// that `git rev-parse` fails on or resolves to another object where `lookup` names a commit, a failed
/// read and returned bytes above `bound`.
fn blob(
    environ: &Environ,
    entry: &Entry,
    path: &Text,
    lookup: Option<&str>,
    bound: u64,
) -> Result<Vec<u8>, Unjudged> {
    if !entry.regular {
        return Err(Unjudged::Failed(format!(
            "{path} is a link or a submodule, and no regular file"
        )));
    }
    if let Some(size) = entry.size.filter(|&size| size > bound) {
        return Err(over(path, size, bound));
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
        let answer = read(environ, &words, &[0]).map_err(at_path)?;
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
    let bytes = read(environ, &words, &[0]).map_err(at_path)?;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > bound {
        return Err(over(path, size, bound));
    }
    Ok(bytes)
}

fn over(path: &Text, size: u64, bound: u64) -> Unjudged {
    Unjudged::Failed(format!(
        "{path} holds {size} bytes, over the {bound} the scan reads"
    ))
}

/// `read` returns the standard output of `git --no-replace-objects <words>` where Git exits
/// with a code in `passing`. From Git 2.42 on, `--no-replace-objects` reads each object as stored whatever the
/// environment and the configuration set. Git that cannot start is [`Unjudged::Uncaught`] with the
/// start's error; any other exit is [`Unjudged::Failed`] with the command named by `words` and Git's
/// standard error.
fn read<S: AsRef<OsStr>>(
    environ: &Environ,
    words: &[S],
    passing: &[i32],
) -> Result<Vec<u8>, Unjudged> {
    let mut args: Vec<OsString> = vec!["--no-replace-objects".into()];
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
