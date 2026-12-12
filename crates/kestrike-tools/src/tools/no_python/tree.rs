//! [`judged`] reads one tree out of Git and returns its faults by the rule.
//!
//! A tree is the index of a checkout or the tree of one commit. One Git child lists its entries
//! and one `git cat-file --batch` gives each regular file's bytes. Line checks require the
//! whole file. For other files, the rule reads the first line if the file starts with `#!` and
//! the first two bytes otherwise. [`WHOLE`] bounds the bytes held of one file. The port list is read from the tree being judged, the file at [`LEFT_PATH`], so a
//! tree is held to its own list whatever checkout built the caller. Every record of a listing
//! and every reply of the batch has the one form Git writes, and a child that fails, a record
//! of another form or a reply for another object is an error with no verdict. The module names
//! only the standard library, so the build script of the package `no-python` compiles this
//! file as the tool does.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ExitStatus};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use super::rule::{Finding, faults, findings, listed, scanned, shown};

/// The port list's path from the top of a tree.
pub const LEFT_PATH: &str = "crates/kestrike-tools/src/tools/no_python/left.rs";

/// Git child processes run with these environment settings.
pub const SETS: [(&str, &str); 3] = [
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
];

/// [`STALL`] caps the wait for the next sign of a Git child.
pub const STALL: Duration = Duration::from_secs(120);

/// [`WHOLE`] caps the bytes of a whole-file read and of a retained first line.
pub const WHOLE: u64 = 1 << 27;

/// [`SAID`] caps the bytes kept of a Git child's standard error.
const SAID: u64 = 1 << 16;

/// [`WORDS`] caps the wait for a killed child's standard error.
const WORDS: Duration = Duration::from_secs(1);

/// `Start` starts `git` with the arguments it is given in the entry's environment and working
/// directory, with pipes as standard output and standard error. Standard input is a pipe where
/// the flag is set and the null device otherwise.
pub type Start<'a> = &'a dyn Fn(&[&str], bool) -> io::Result<Child>;

/// The tree an entry judges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tree<'a> {
    /// The whole index of the work tree `Start` runs Git in or below. An unmerged path is read
    /// once: at its stage 2, the side of the branch being merged into, and where that side
    /// holds none, at the other side's stage or the common ancestor's.
    Staged,
    /// The tree of the commit, or of the tag or tree, whose full object id this is.
    Commit(&'a str),
}

/// `is_object_id` holds for 40 or 64 lowercase hexadecimal digits.
pub fn is_object_id(text: &[u8]) -> bool {
    let digit = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
    matches!(text.len(), 40 | 64) && text.iter().all(digit)
}

fn command(args: &[&str]) -> String {
    format!("git {}", args.join(" "))
}

/// A thread that reads or writes one stream of a Git child sends its result as a `Sign`.
enum Sign {
    Output(io::Result<Vec<u8>>),
    Said(io::Result<Vec<u8>>),
    Asked(io::Result<()>),
    /// The reader signals progress after each complete batch reply.
    Reply,
    Read(Result<Held, String>),
}

fn threaded(work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new().spawn(work).map(drop)
}

fn said(mut errors: impl Read) -> io::Result<Vec<u8>> {
    let mut kept = Vec::new();
    errors.by_ref().take(SAID).read_to_end(&mut kept)?;
    io::copy(&mut errors, &mut io::sink())?;
    Ok(kept)
}

fn sign(taken: &Receiver<Sign>, limit: Duration, name: &str) -> Result<Sign, String> {
    taken.recv_timeout(limit).map_err(|error| match error {
        RecvTimeoutError::Timeout => format!(
            "{name}: Git gave no sign for {} seconds and is stopped",
            limit.as_secs_f64()
        ),
        RecvTimeoutError::Disconnected => {
            format!("{name}: a thread that reads Git ended with no result")
        }
    })
}

fn exited(child: &mut Child, limit: Duration, name: &str) -> Result<ExitStatus, String> {
    let began = Instant::now();
    let mut pause = Duration::from_millis(1);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if began.elapsed() < limit => {}
            Ok(None) => {
                return Err(format!(
                    "{name}: Git closed its streams, did not exit within {} seconds and is stopped",
                    limit.as_secs_f64()
                ));
            }
            Err(error) => return Err(format!("{name}: {error}")),
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

fn stopped(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

pub fn output(start: Start<'_>, args: &[&str]) -> Result<Vec<u8>, String> {
    output_within(start, args, STALL)
}

/// `output_within` returns the standard output of `git args`.
///
/// # Errors
///
/// `output_within` returns the command and the system's error where Git does not start, a
/// thread does not start or a stream cannot be read. A failed Git exit reports the command,
/// the exit status and the trimmed standard error. Each wait for a stream result and the
/// subsequent wait for Git to exit have separate `limit` intervals. On a wait error,
/// `output_within` calls `stopped` before returning the error unchanged.
pub fn output_within(start: Start<'_>, args: &[&str], limit: Duration) -> Result<Vec<u8>, String> {
    let name = command(args);
    let failed = |error: io::Error| format!("{name}: {error}");
    let mut child = start(args, false).map_err(failed)?;
    let ended = (|| {
        let (Some(mut listed), Some(errors)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(format!("{name}: the child holds no pipe"));
        };
        let (send, taken) = mpsc::channel();
        let listing = send.clone();
        threaded(move || {
            let mut bytes = Vec::new();
            let read = listed.read_to_end(&mut bytes).map(|_| bytes);
            let _ = listing.send(Sign::Output(read));
        })
        .map_err(failed)?;
        threaded(move || drop(send.send(Sign::Said(said(errors))))).map_err(failed)?;
        let (mut output, mut words) = (None, None);
        while output.is_none() || words.is_none() {
            match sign(&taken, limit, &name)? {
                Sign::Output(read) => output = Some(read.map_err(failed)?),
                Sign::Said(read) => words = Some(read.map_err(failed)?),
                Sign::Asked(_) | Sign::Reply | Sign::Read(_) => {}
            }
        }
        let status = exited(&mut child, limit, &name)?;
        Ok((
            status,
            output.unwrap_or_default(),
            words.unwrap_or_default(),
        ))
    })();
    match ended {
        Ok((status, output, _)) if status.success() => Ok(output),
        Ok((status, _, words)) => {
            let words = String::from_utf8_lossy(&words);
            Err(format!("{name}: {status}: {}", words.trim()))
        }
        Err(sentence) => {
            stopped(&mut child);
            Err(sentence)
        }
    }
}

/// One entry of a listing: its path, and its object id where it is a regular file.
type Entry = (Vec<u8>, Option<Vec<u8>>);

/// `entries` reads a listing written under `-z`. A record is `<mode> <id> <stage>`, a tab and
/// the path for the index, and `<mode> <type> <id>`, a tab and the path for a commit. The mode
/// is 100644 or 100755 for a regular file, 120000 for a link and 160000 for a submodule. Of an
/// unmerged path of the index, `entries` keeps one record: stage 2, else stage 3, else stage 1.
///
/// # Errors
///
/// `entries` returns an error for a malformed record or a record that violates the order Git
/// lists in: paths ascend by their bytes, a path at stage 0 has one record, and the stages of
/// an unmerged path ascend.
fn entries(listing: &[u8], tree: Tree<'_>) -> Result<Vec<Entry>, String> {
    let form = || "a record has another form".to_owned();
    let Some(whole) = listing.strip_suffix(b"\0") else {
        return listing.is_empty().then(Vec::new).ok_or_else(form);
    };
    let mut found: Vec<(Entry, u8)> = Vec::new();
    let mut last = b'0';
    for record in whole.split(|&byte| byte == 0) {
        let tab = record.iter().position(|&byte| byte == b'\t');
        let tab = tab.ok_or_else(form)?;
        let (fields, path) = (&record[..tab], &record[tab + 1..]);
        let fields: Vec<&[u8]> = fields.split(|&byte| byte == b' ').collect();
        let (mode, kind, id, stage) = match (tree, fields.as_slice()) {
            (Tree::Staged, [mode, id, [stage @ b'0'..=b'3']]) => (mode, None, id, *stage),
            (Tree::Commit(_), [mode, kind, id]) => (mode, Some(*kind), id, b'0'),
            _ => return Err(form()),
        };
        // A submodule's entry names a commit and every other entry a blob.
        let regular = match (*mode, kind) {
            (b"100644" | b"100755", None | Some(b"blob")) => true,
            (b"120000", None | Some(b"blob")) | (b"160000", None | Some(b"commit")) => false,
            _ => return Err(form()),
        };
        if !is_object_id(id) || path.is_empty() {
            return Err(form());
        }
        let entry = (path.to_vec(), regular.then(|| id.to_vec()));
        let ordered = match found.last_mut() {
            Some((kept, taken)) if kept.0 == path => {
                let ascends = last != b'0' && last < stage;
                if ascends && (stage == b'2' || *taken == b'1') {
                    (*kept, *taken) = (entry, stage);
                }
                ascends
            }
            Some((kept, _)) if kept.0.as_slice() > path => false,
            _ => {
                found.push((entry, stage));
                true
            }
        };
        if !ordered {
            return Err(format!(
                "the record of the path {} repeats a path or breaks Git's order",
                shown(path)
            ));
        }
        last = stage;
    }
    Ok(found.into_iter().map(|(entry, _)| entry).collect())
}

/// `reply` reads one reply of `git cat-file --batch` for the blob `id` at `path`: the line
/// `<id> blob <size>`, that many bytes and one line feed. It returns the blob's bytes where
/// `list` is set or `scanned` selects the file. When the path alone does not select a `#!`
/// blob, `reply` passes the first line to `scanned` to decide whether to retain the whole
/// blob. Otherwise, `reply` returns the first line, including its line feed if present. For
/// other unselected blobs, `reply` returns the first `min(size, 2)` bytes.
fn reply(batch: &mut impl BufRead, id: &[u8], path: &[u8], list: bool) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| format!("git cat-file --batch: {error}");
    let mut header = Vec::new();
    batch
        .by_ref()
        .take(256)
        .read_until(b'\n', &mut header)
        .map_err(failed)?;
    let other = || {
        format!(
            "git cat-file --batch: the reply for the object {} is {:?}, which is not that \
             blob's header and bytes",
            String::from_utf8_lossy(id),
            String::from_utf8_lossy(&header)
        )
    };
    let size = header
        .strip_suffix(b"\n")
        .and_then(|line| line.strip_prefix(id))
        .and_then(|rest| rest.strip_prefix(b" blob "))
        .and_then(|size| std::str::from_utf8(size).ok())
        .filter(|size| !size.is_empty() && size.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|size| size.parse::<u64>().ok())
        .ok_or_else(other)?;
    let large = |part: &str| {
        format!(
            "{}: {part} of the file of {size} bytes is larger than the {WHOLE} bytes the rule \
             holds of one file",
            shown(path)
        )
    };
    let mut held = Vec::new();
    batch
        .by_ref()
        .take(size.min(2))
        .read_to_end(&mut held)
        .map_err(failed)?;
    let mut whole = list || scanned(path, b"");
    if !whole && held == b"#!" {
        let most = size.saturating_sub(2).min(WHOLE);
        let line = batch.by_ref().take(most).read_until(b'\n', &mut held);
        let read = u64::try_from(line.map_err(failed)?).map_err(|_| other())?;
        let first = held.strip_suffix(b"\n");
        if first.is_none() && read == most && most < size.saturating_sub(2) {
            return Err(large("the first line"));
        }
        whole = scanned(path, first.unwrap_or(&held));
    }
    let peeked = u64::try_from(held.len()).map_err(|_| other())?;
    let rest = size.saturating_sub(peeked);
    let taken = if whole {
        if size > WHOLE {
            return Err(large("the whole"));
        }
        let fits = usize::try_from(rest).is_ok_and(|rest| held.try_reserve_exact(rest).is_ok());
        if !fits {
            return Err(format!(
                "git cat-file --batch: the blob {} of {size} bytes does not fit in memory",
                String::from_utf8_lossy(id)
            ));
        }
        let taken = batch.by_ref().take(rest).read_to_end(&mut held);
        taken.map(|taken| u64::try_from(taken).unwrap_or(u64::MAX))
    } else {
        io::copy(&mut batch.by_ref().take(rest), &mut io::sink())
    };
    let taken = taken.map_err(failed)?;
    let mut end = [0];
    let ended = match batch.read_exact(&mut end) {
        Ok(()) => end == *b"\n",
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => false,
        Err(error) => return Err(failed(error)),
    };
    if taken != rest || !ended {
        return Err(other());
    }
    Ok(held)
}

/// `asked` writes `lines`, each id of the batch and a line feed, to the batch's standard input
/// and closes it. `asked` treats `BrokenPipe` as success; the reader reports any missing reply.
fn asked(mut input: ChildStdin, lines: &[u8]) -> io::Result<()> {
    match input.write_all(lines) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        written => written,
    }
}

/// What [`read`] takes from one tree.
#[derive(Debug, PartialEq, Eq)]
pub struct Held {
    /// The findings of every entry, in the listing's order.
    pub found: Vec<Finding>,
    /// The bytes of the regular file at [`LEFT_PATH`], where the tree holds one.
    pub list: Option<Vec<u8>>,
}

/// Both listings use paths relative to the repository root. For the index, the pathspec `:/`
/// selects the whole work tree from any directory of it, and `--no-literal-pathspecs` makes
/// Git read that pathspec's magic whatever pathspec mode the environment sets.
fn listing(tree: Tree<'_>) -> Result<Vec<&str>, String> {
    match tree {
        Tree::Commit(id) if is_object_id(id.as_bytes()) => {
            Ok(vec!["ls-tree", "-r", "-z", "--full-tree", id])
        }
        Tree::Commit(id) => Err(format!("{id:?} is no full object id")),
        Tree::Staged => Ok(vec![
            "--no-literal-pathspecs",
            "ls-files",
            "--stage",
            "-z",
            "--full-name",
            "--",
            ":/",
        ]),
    }
}

const BATCH: &str = "git cat-file --batch";

fn replied(
    mut replies: impl BufRead,
    listed: &[Entry],
    send: &Sender<Sign>,
) -> Result<Held, String> {
    let mut held = Held {
        found: Vec::new(),
        list: None,
    };
    for (path, id) in listed {
        let list = path == LEFT_PATH.as_bytes();
        let bytes = match id {
            Some(id) => Some(reply(&mut replies, id, path, list)?),
            None if list => return Err(format!("{LEFT_PATH} is no regular file")),
            None => None,
        };
        held.found.extend(findings(path, bytes.as_deref()));
        if list {
            held.list = bytes;
        }
        let _ = send.send(Sign::Reply);
    }
    let mut rest = [0];
    match replies.read(&mut rest) {
        Ok(0) => Ok(held),
        Ok(_) => Err(format!("{BATCH}: bytes follow the last reply")),
        Err(error) => Err(format!("{BATCH}: {error}")),
    }
}

/// On success, `answered` waits for the ID writer and both readers to finish and for `child`
/// to exit. After a refused reply it kills the child and waits at most [`WORDS`] for Git's
/// standard error. `answered` appends the trimmed text to the refusal when the text is
/// nonempty.
fn answered(child: &mut Child, listed: Vec<Entry>, limit: Duration) -> Result<Held, String> {
    let failed = |error: io::Error| format!("{BATCH}: {error}");
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(input), Some(replies), Some(errors)) = pipes else {
        return Err(format!("{BATCH}: the child holds no pipe"));
    };
    let ids = listed.iter().filter_map(|(_, id)| id.as_deref());
    let lines: Vec<u8> = ids.flat_map(|id| id.iter().chain(b"\n")).copied().collect();
    let (send, taken) = mpsc::channel();
    let (asking, saying) = (send.clone(), send.clone());
    threaded(move || drop(asking.send(Sign::Asked(asked(input, &lines))))).map_err(failed)?;
    threaded(move || drop(saying.send(Sign::Said(said(errors))))).map_err(failed)?;
    threaded(move || {
        let read = replied(BufReader::new(replies), &listed, &send);
        let _ = send.send(Sign::Read(read));
    })
    .map_err(failed)?;
    let (mut held, mut words, mut written) = (None, None, false);
    while held.is_none() || words.is_none() || !written {
        match sign(&taken, limit, BATCH)? {
            Sign::Reply | Sign::Output(_) => {}
            Sign::Asked(asked) => {
                asked.map_err(failed)?;
                written = true;
            }
            Sign::Said(read) => words = Some(read.map_err(failed)?),
            Sign::Read(Ok(read)) => held = Some(read),
            Sign::Read(Err(sentence)) => {
                stopped(child);
                let began = Instant::now();
                while words.is_none() {
                    let left = WORDS.saturating_sub(began.elapsed());
                    match taken.recv_timeout(left) {
                        Ok(Sign::Said(Ok(read))) => words = Some(read),
                        Ok(Sign::Said(Err(_))) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
                let words = words.unwrap_or_default();
                return Err(match String::from_utf8_lossy(&words).trim() {
                    "" => sentence,
                    words => format!("{sentence}; {BATCH}: {words}"),
                });
            }
        }
    }
    let status = exited(child, limit, BATCH)?;
    let words = words.unwrap_or_default();
    match held {
        Some(held) if status.success() => Ok(held),
        _ => {
            let words = String::from_utf8_lossy(&words);
            Err(format!("{BATCH}: {status}: {}", words.trim()))
        }
    }
}

pub fn read(start: Start<'_>, tree: Tree<'_>) -> Result<Held, String> {
    read_within(start, tree, STALL)
}

pub fn read_within(start: Start<'_>, tree: Tree<'_>, limit: Duration) -> Result<Held, String> {
    let args = listing(tree)?;
    let records = output_within(start, &args, limit)?;
    let listed =
        entries(&records, tree).map_err(|sentence| format!("{}: {sentence}", command(&args)))?;
    let mut child =
        start(&["cat-file", "--batch"], true).map_err(|error| format!("{BATCH}: {error}"))?;
    let held = answered(&mut child, listed, limit);
    if held.is_err() {
        stopped(&mut child);
    }
    held
}

/// `rows` returns the port-list rows from `held`'s tree, or `Ok(None)` if [`LEFT_PATH`] is absent.
///
/// # Errors
///
/// `rows` returns an error naming [`LEFT_PATH`] if the port list contains invalid UTF-8 or
/// [`listed`] rejects its text.
pub fn rows(held: &Held) -> Result<Option<Vec<(String, String)>>, String> {
    let Some(source) = &held.list else {
        return Ok(None);
    };
    std::str::from_utf8(source)
        .ok()
        .and_then(listed)
        .map(Some)
        .ok_or_else(|| format!("{LEFT_PATH}: the port list has another form than the rule reads"))
}

/// `verdict` returns one line per fault in `held`'s tree using the caller-supplied port-list
/// `rows`.
pub fn verdict(held: &Held, rows: &[(String, String)]) -> Vec<String> {
    let rows: Vec<(&str, &str)> = rows
        .iter()
        .map(|(path, line)| (path.as_str(), line.as_str()))
        .collect();
    faults(&held.found, &rows)
}

/// `judged` returns the faults of `tree` by the rule, one line each, and no line for a tree
/// that passes. The port list is the one the tree holds at [`LEFT_PATH`].
///
/// # Errors
///
/// `judged` returns the errors of [`read`], and one sentence where the tree holds no port list
/// and where its port list has another form than [`listed`] reads.
pub fn judged(start: Start<'_>, tree: Tree<'_>) -> Result<Vec<String>, String> {
    let held = read(start, tree)?;
    let rows = rows(&held)?.ok_or_else(|| format!("the tree holds no port list at {LEFT_PATH}"))?;
    Ok(verdict(&held, &rows))
}
