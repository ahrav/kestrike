//! [`judged`] reads one tree out of Git and returns its faults by the rule.
//!
//! A tree is the index of a checkout or the tree of one commit. One Git child lists its entries
//! and one `git cat-file --batch` gives each regular file's bytes. Line checks, the check of a
//! Rust source and the port list require the whole file. For other files, the rule reads the first line if the file
//! starts with `#!` and the first two bytes otherwise. [`WHOLE`] bounds the bytes held of one
//! file. The port list is read from the tree being judged, the file at [`LEFT_PATH`], so a
//! tree is held to its own list whatever checkout built the caller. Every record of a listing
//! and every reply of the batch has the one form Git writes, and a child that fails, a record
//! of another form or a reply that does not open with the id asked for, its type and a size,
//! or does not hold that many bytes and a line feed, is an error with no verdict. The reader
//! holds no byte of a reply to its id: the bytes are taken as Git gives them. Outside its tests
//! the module names only the standard library and the module `rule` beside it, so the build
//! script of the package `no-python` compiles this file as the tool does.

use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, ExitStatus};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use super::rule::{
    Finding, LINE, LISTED, SCRATCH, SHOWN, Spent, bounded, copied, faults_within, forms, kept,
    listed, preview, scanned, shells, source,
};

/// The port list's path from the top of a tree.
pub const LEFT_PATH: &str = "crates/kestrike-tools/src/tools/no_python/left.rs";

/// `GIT_NO_REPLACE_OBJECTS` makes Git read each object as the repository stores it. The empty
/// `GIT_GRAFT_FILE` names no file, so no graft file of the repository gives a commit other
/// parents than it stores. A shallow history still leaves out the parents of the commits at
/// its cut, and Git may read a commit's parents from its commit-graph file, a cache that the
/// rule trusts as it trusts the object store.
/// `GIT_NO_LAZY_FETCH` disables the fetch of an object that a partial clone lacks, and the
/// empty `GIT_ALLOW_PROTOCOL` denies every transport to a Git that starts that fetch anyway.
/// The four pathspec variables keep `:/` matching all paths from the repository root, and
/// `LC_ALL` keeps Git's `error:` and `fatal:` prefixes in English.
pub const SETS: [(&str, &str); 9] = [
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_GRAFT_FILE", ""),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
    ("GIT_LITERAL_PATHSPECS", "0"),
    ("GIT_GLOB_PATHSPECS", "0"),
    ("GIT_NOGLOB_PATHSPECS", "0"),
    ("GIT_ICASE_PATHSPECS", "0"),
    ("LC_ALL", "C"),
];

/// [`STORED`] overrides a repository's `core.useReplaceRefs=true` setting so Git reads the
/// stored object.
pub const STORED: [&str; 2] = ["-c", "core.useReplaceRefs=false"];

/// [`STALL`] caps the wait for the next sign of a Git child.
pub const STALL: Duration = Duration::from_secs(120);

/// [`WHOLE`] caps the bytes of a whole-file read and of a retained first line.
pub const WHOLE: u64 = 1 << 27;

/// The reader keeps up to [`SAID`] bytes from the start of Git's standard error and can also
/// retain one error line that extends past that limit.
const SAID: u64 = 1 << 16;

/// [`WORDS`] caps the wait for a killed child's standard error.
const WORDS: Duration = Duration::from_secs(1);

/// [`REAP`] caps the wait for a killed child's exit.
const REAP: Duration = Duration::from_secs(5);

/// [`FOUND`] caps the bytes charged for the findings of one tree, and the bytes charged for the
/// fault lines that one run holds.
pub const FOUND: u64 = 1 << 27;

/// [`PARENT_LISTING`] caps the bytes of the listing of a first parent's tree that [`started`] reads
/// for the rows that a commit's list gains.
pub const PARENT_LISTING: u64 = 1 << 24;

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

/// A thread that reads or writes one stream of a Git child sends its result as a `Sign`. `T`
/// is what the reader of a batch's replies gives: a tree's [`Held`], or the commits of
/// [`headers`].
enum Sign<T = Held> {
    Output(io::Result<Vec<u8>>),
    Said(io::Result<Vec<u8>>),
    Asked(io::Result<()>),
    /// The reader signals progress behind each reply of the batch that it has read and
    /// judged. The reader of a tree sends it behind each listed entry, so also behind one
    /// that asks Git for no object, as a link.
    Reply,
    Read(Result<T, String>),
}

/// The caller drops the handle so it can continue while a process that outlives a killed Git
/// holds the pipe open. A blocked thread ends when the pipe closes or this process exits.
fn threaded(work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new().spawn(work).map(drop)
}

fn said(errors: impl Read) -> io::Result<Vec<u8>> {
    let mut errors = BufReader::new(errors);
    let mut kept = Vec::new();
    errors.by_ref().take(SAID).read_to_end(&mut kept)?;
    let cut = kept
        .rsplit(|&byte| byte == b'\n')
        .next()
        .unwrap_or_default();
    let mut starts = cut.len() < 8;
    let (mut piece, mut more) = (cut[..cut.len().min(7)].to_vec(), true);
    loop {
        if errors.by_ref().take(256).read_until(b'\n', &mut piece)? == 0 {
            return Ok(kept);
        }
        if more && starts && reported(&piece).is_some() {
            kept.push(b'\n');
            kept.extend_from_slice(&piece);
            more = false;
        }
        starts = piece.ends_with(b"\n");
        piece.clear();
    }
}

fn sign<T>(taken: &Receiver<Sign<T>>, limit: Duration, name: &str) -> Result<Sign<T>, String> {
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

/// What [`stopped`] asks of a child that it stops, and the clock by which it waits for the
/// child's exit behind its signal.
trait Stoppable {
    fn status(&mut self) -> io::Result<Option<ExitStatus>>;
    fn signal(&mut self) -> io::Result<()>;

    /// The reading of the clock.
    fn now(&mut self) -> Instant {
        Instant::now()
    }

    /// `pause` lets `span` pass on the clock.
    fn pause(&mut self, span: Duration) {
        thread::sleep(span);
    }
}

impl Stoppable for Child {
    fn status(&mut self) -> io::Result<Option<ExitStatus>> {
        self.try_wait()
    }

    fn signal(&mut self) -> io::Result<()> {
        self.kill()
    }
}

/// `stopped` signals the child only when the initial status check returns `Ok(None)`: after
/// a status error, the process ID may belong to another process. Behind a signal that
/// failed it asks for nothing more, no pause among it. Behind one that it sent it asks for
/// the child's status and, while the child runs, pauses: 1 millisecond, then twice the
/// pause before, 20 milliseconds at the most, and each pause cut to what the child's clock
/// leaves of `grace` since the signal. It reports a timeout where a status finds the child
/// running and the clock leaves nothing of `grace`, so the pauses it asks for are never
/// longer than `grace` together.
fn stopped(child: &mut impl Stoppable, grace: Duration) -> Option<String> {
    let unread =
        |error: io::Error| format!("Git's exit cannot be read, so it is not killed: {error}");
    match child.status() {
        Ok(Some(_)) => return None,
        Ok(None) => {}
        Err(error) => return Some(unread(error)),
    }
    if let Err(error) = child.signal() {
        return Some(format!("Git cannot be killed: {error}"));
    }
    let began = child.now();
    let mut pause = Duration::from_millis(1);
    loop {
        match child.status() {
            Ok(Some(_)) => return None,
            Ok(None) => {}
            Err(error) => {
                return Some(format!(
                    "Git was killed and its exit cannot be read: {error}"
                ));
            }
        }
        let left = grace.saturating_sub(child.now().saturating_duration_since(began));
        if left.is_zero() {
            return Some(format!(
                "Git did not exit within {} seconds of its kill",
                grace.as_secs_f64()
            ));
        }
        child.pause(pause.min(left));
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

/// Each refusal reuses the result of the first stop attempt, including any error.
struct Git {
    child: Child,
    stop: Option<Option<String>>,
}

impl Git {
    fn stop(&mut self) {
        if self.stop.is_none() {
            self.stop = Some(stopped(&mut self.child, REAP));
        }
    }

    fn refused(&mut self, sentence: String) -> String {
        self.stop();
        match self.stop.iter().flatten().next() {
            Some(note) => format!("{sentence}; {note}"),
            None => sentence,
        }
    }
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

fn reported(words: &[u8]) -> Option<String> {
    let lines = String::from_utf8_lossy(words);
    let told = |line: &&str| line.starts_with("error:") || line.starts_with("fatal:");
    lines.lines().find(told).map(str::to_owned)
}

/// `output` runs Git with `args` and returns Git's standard output on success.
///
/// # Errors
///
/// `output` prefixes errors with the Git command. It reports errors when Git fails to start,
/// when a stream read fails, when Git exits with a failure, when Git writes an `error:` or
/// `fatal:` line on standard error despite a successful exit, and when a wait for a stream
/// result or Git's exit times out after [`STALL`].
pub fn output(start: Start<'_>, args: &[&str]) -> Result<Vec<u8>, String> {
    output_within(start, args, STALL)
}

/// `output_within` runs Git with `args` and returns Git's standard output on success. `limit`
/// bounds each wait for a stream result and the wait for Git's exit.
///
/// # Errors
///
/// `output_within` prefixes errors with the Git command. It reports the system's error when
/// Git or a reader thread fails to start and when a stream read fails, the exit status and
/// standard error when Git exits with a failure, the line that `reported` selects from
/// standard error when Git writes one despite a successful exit, and a timeout when a wait
/// exceeds `limit`. After Git starts, `Git::refused` attempts to stop the child and appends
/// the reason of a failed attempt to the error.
pub fn output_within(start: Start<'_>, args: &[&str], limit: Duration) -> Result<Vec<u8>, String> {
    held_within(start, args, limit, Bound::Free)
}

/// `output_of` runs Git with `args` and returns at most `most` bytes of standard output on
/// success.
///
/// # Errors
///
/// `output_of` returns an error if Git writes more than `most` bytes to standard output.
pub fn output_of(start: Start<'_>, args: &[&str], most: u64) -> Result<Vec<u8>, String> {
    held_within(start, args, STALL, Bound::Whole(most))
}

#[derive(Clone, Copy)]
enum Bound {
    Free,
    Whole(u64),
    Ceiling(u64),
}

/// When `most < u64::MAX`, `capped` reads up to one extra byte so `held_within` can detect
/// output exceeding `most`.
fn capped(stream: impl Read, most: u64) -> io::Result<Vec<u8>> {
    let limit = most.saturating_add(1);
    let mut bytes = Vec::new();
    let fits = usize::try_from(limit).is_ok_and(|room| bytes.try_reserve_exact(room).is_ok());
    if !fits {
        return Err(io::ErrorKind::OutOfMemory.into());
    }
    stream.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn ceiled(stream: impl Read, most: u64) -> io::Result<Vec<u8>> {
    let mut stream = stream.take(most.saturating_add(1));
    let (mut bytes, mut piece) = (Vec::new(), [0_u8; 1 << 16]);
    loop {
        let read = match stream.read(&mut piece) {
            Ok(0) => return Ok(bytes),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if bytes.try_reserve(read).is_err() {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        bytes.extend_from_slice(&piece[..read]);
    }
}

fn held_within(
    start: Start<'_>,
    args: &[&str],
    limit: Duration,
    bound: Bound,
) -> Result<Vec<u8>, String> {
    let most = match bound {
        Bound::Free => None,
        Bound::Whole(most) | Bound::Ceiling(most) => Some(most),
    };
    let name = command(args);
    let failed = |error: io::Error| format!("{name}: {error}");
    let child = start(args, false).map_err(failed)?;
    let mut git = Git { child, stop: None };
    let ended = (|| {
        let streams = (git.child.stdout.take(), git.child.stderr.take());
        let (Some(mut listed), Some(errors)) = streams else {
            return Err(format!("{name}: the child holds no pipe"));
        };
        let (send, taken) = mpsc::channel::<Sign>();
        let listing = send.clone();
        threaded(move || {
            let read = match bound {
                Bound::Whole(most) => capped(listed, most),
                Bound::Ceiling(most) => ceiled(listed, most),
                Bound::Free => {
                    let mut bytes = Vec::new();
                    listed.read_to_end(&mut bytes).map(|_| bytes)
                }
            };
            let _ = listing.send(Sign::Output(read));
        })
        .map_err(failed)?;
        threaded(move || drop(send.send(Sign::Said(said(errors))))).map_err(failed)?;
        let (mut output, mut words) = (None, None);
        while output.is_none() || words.is_none() {
            match sign(&taken, limit, &name)? {
                Sign::Output(read) => {
                    let read = read.map_err(failed)?;
                    let held = u64::try_from(read.len()).unwrap_or(u64::MAX);
                    if let Some(most) = most.filter(|most| held > *most) {
                        return Err(format!(
                            "{name}: Git wrote more than {most} bytes to standard output and is \
                             stopped"
                        ));
                    }
                    output = Some(read);
                }
                Sign::Said(read) => words = Some(read.map_err(failed)?),
                Sign::Asked(_) | Sign::Reply | Sign::Read(_) => {}
            }
        }
        let status = exited(&mut git.child, limit, &name)?;
        let (output, words) = (output.unwrap_or_default(), words.unwrap_or_default());
        if !status.success() {
            let words = String::from_utf8_lossy(&words);
            return Err(format!("{name}: {status}: {}", words.trim()));
        }
        match reported(&words) {
            Some(line) => Err(format!(
                "{name}: Git exited with success and reported: {line}"
            )),
            None => Ok(output),
        }
    })();
    ended.map_err(|sentence| git.refused(sentence))
}

/// One entry of a listing: its path, and its object id where it is a regular file.
pub type Entry = (Vec<u8>, Option<Vec<u8>>);

/// One starting line of a tree: its path and the line without its line feed.
pub type Line = (Vec<u8>, Vec<u8>);

/// What [`started`] charges for the allocator's record of one buffer of a line it keeps: what
/// a fault line is charged for the record of its buffer, [`LINE`] less the size of its
/// `String`, which is what a row of a port list is charged for each of its two buffers.
const RECORD: usize = LINE - size_of::<String>();

/// `entries` reads a listing written under `-z`. A record is `<mode> <id> <stage>`, a tab and
/// the path for the index, and `<mode> <type> <id>`, a tab and the path for a commit. The mode
/// is 100644 or 100755 for a regular file, 120000 for a link, 160000 for a submodule and 040000
/// for a directory of a commit. Directory records participate in order validation. `entries`
/// returns one entry per file, link, or submodule path. Of an unmerged path of the index,
/// `entries` keeps one record: stage 2, else stage 3, else stage 1.
///
/// # Errors
///
/// `entries` returns an error for a malformed record or a record that violates the order Git
/// lists in: paths ascend by their bytes, a directory's path with `/` appended, a path at
/// stage 0 has one record, and the stages of an unmerged path ascend. `entries` also refuses a
/// record at stage 0 whose path extends by `/` the path of a file, a link or a submodule at
/// stage 0. For a commit, `entries` requires each record's name, relative to the deepest
/// listed directory above it or to the root, to be a single path component.
fn entries(listing: &[u8], tree: Tree<'_>) -> Result<Vec<Entry>, String> {
    let form = || "a record has another form".to_owned();
    let Some(whole) = listing.strip_suffix(b"\0") else {
        return listing.is_empty().then(Vec::new).ok_or_else(form);
    };
    let mut found: Vec<Entry> = Vec::new();
    let mut last = b'0';
    let mut before: Vec<u8> = Vec::new();
    // Each length cuts `before` at the path of a file, a link or a submodule at stage 0.
    let mut files: Vec<usize> = Vec::new();
    // Each length cuts `before` at the key of a listed directory of a commit.
    let mut open: Vec<usize> = Vec::new();
    for record in whole.split(|&byte| byte == 0) {
        let tab = record.iter().position(|&byte| byte == b'\t');
        let tab = tab.ok_or_else(form)?;
        let (header, path) = (&record[..tab], &record[tab + 1..]);
        let mut fields = header.split(|&byte| byte == b' ');
        let fields = [fields.next(), fields.next(), fields.next(), fields.next()];
        let (mode, kind, id, stage) = match (tree, fields) {
            (Tree::Staged, [Some(mode), Some(id), Some([stage @ b'0'..=b'3']), None]) => {
                (mode, None, id, *stage)
            }
            (Tree::Commit(_), [Some(mode), Some(kind), Some(id), None]) => {
                (mode, Some(kind), id, b'0')
            }
            _ => return Err(form()),
        };
        let regular = match (mode, kind) {
            (b"100644" | b"100755", None | Some(b"blob")) => Some(true),
            (b"120000", None | Some(b"blob")) | (b"160000", None | Some(b"commit")) => Some(false),
            (b"040000", Some(b"tree")) => None,
            _ => return Err(form()),
        };
        if !is_object_id(id) || !canonical(path) {
            return Err(form());
        }
        if let Tree::Commit(named) = tree
            && named.len() != id.len()
        {
            return Err(format!(
                "the listing's ids have {} digits and the id {named} has {}, so Git read it as \
                 another name",
                id.len(),
                named.len()
            ));
        }
        let key = match regular {
            Some(_) => path.to_vec(),
            None => [path, b"/"].concat(),
        };
        let shared = before.iter().zip(&key);
        let shared = shared.take_while(|(one, other)| one == other).count();
        files.retain(|&length| length <= shared);
        open.retain(|&length| length <= shared);
        let below = stage == b'0' && files.iter().any(|&length| key.get(length) == Some(&b'/'));
        let name = path.get(open.last().copied().unwrap_or(0)..);
        let direct = kind.is_none() || name.is_some_and(|name| !name.contains(&b'/'));
        let ordered = match (regular, found.last_mut()) {
            (Some(regular), Some(kept)) if before == key => {
                let ascends = last != b'0' && last < stage;
                if ascends && (stage == b'2' || last == b'1') {
                    *kept = (path.to_vec(), regular.then(|| id.to_vec()));
                }
                ascends
            }
            _ if before >= key => false,
            (Some(regular), _) => {
                found.push((path.to_vec(), regular.then(|| id.to_vec())));
                true
            }
            (None, _) => true,
        };
        if !ordered || below || !direct {
            return Err(format!(
                "the record of the path {} repeats a path or breaks Git's order",
                preview(path, SHOWN)
            ));
        }
        match regular {
            Some(_) if stage == b'0' => files.push(key.len()),
            Some(_) => {}
            None => open.push(key.len()),
        }
        last = stage;
        before = key;
    }
    Ok(found)
}

fn canonical(path: &[u8]) -> bool {
    let whole = |piece: &[u8]| !matches!(piece, b"" | b"." | b"..");
    path.split(|&byte| byte == b'/').all(whole)
}

fn first_line(batch: &mut impl BufRead, held: &mut Vec<u8>, most: u64) -> io::Result<bool> {
    let mut left = most;
    while left > 0 {
        let chunk = match batch.fill_buf() {
            Ok(chunk) => chunk,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if chunk.is_empty() {
            return Ok(false);
        }
        let span = usize::try_from(left).map_or(chunk.len(), |left| chunk.len().min(left));
        let feed = chunk[..span].iter().position(|&byte| byte == b'\n');
        let taken = feed.map_or(span, |at| at + 1);
        if held.try_reserve(taken).is_err() {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        held.extend_from_slice(&chunk[..taken]);
        batch.consume(taken);
        left = left.saturating_sub(u64::try_from(taken).unwrap_or(u64::MAX));
        if feed.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The sentence for a reply of the batch that is not the header and the bytes of the object
/// `id`, a `kind` of object: `header` is the reply's first line as it was read.
fn another(id: &[u8], kind: &str, header: &[u8]) -> String {
    format!(
        "{BATCH}: the reply for the object {} is {:?}, which is not that {kind}'s header and \
         bytes",
        String::from_utf8_lossy(id),
        String::from_utf8_lossy(header)
    )
}

/// `sized` reads the first line of one reply of `git cat-file --batch` for the object `id`,
/// within 256 bytes, and returns it with the size it names: the line is `<id> <kind> <size>`
/// and a line feed, the size in decimal digits.
fn sized(batch: &mut impl BufRead, id: &[u8], kind: &str) -> Result<(Vec<u8>, u64), String> {
    let mut header = Vec::new();
    batch
        .by_ref()
        .take(256)
        .read_until(b'\n', &mut header)
        .map_err(|error| format!("{BATCH}: {error}"))?;
    let size = header
        .strip_suffix(b"\n")
        .and_then(|line| line.strip_prefix(id))
        .and_then(|rest| rest.strip_prefix(b" "))
        .and_then(|rest| rest.strip_prefix(kind.as_bytes()))
        .and_then(|rest| rest.strip_prefix(b" "))
        .and_then(|size| std::str::from_utf8(size).ok())
        .filter(|size| !size.is_empty() && size.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|size| size.parse::<u64>().ok());
    match size {
        Some(size) => Ok((header, size)),
        None => Err(another(id, kind, &header)),
    }
}

/// `reply` reads one reply of `git cat-file --batch` for the blob `id` at `path`: the line
/// `<id> blob <size>`, that many bytes and one line feed. It returns the blob's bytes where
/// `list` is set or, in a `judged` read, `scanned` or `source` selects the file. When the path
/// alone does not select a `#!` blob, `reply` passes the first line to `scanned` to decide
/// whether a judged read retains the whole blob. Otherwise, `reply` returns the first line,
/// including its line feed if present. For other unselected blobs, `reply` returns the first
/// `min(size, 2)` bytes. A read that is not `judged` is one for the comparison alone and holds
/// no file whole but the port list.
fn reply(
    batch: &mut impl BufRead,
    id: &[u8],
    path: &[u8],
    list: bool,
    bound: u64,
    judged: bool,
) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| format!("{BATCH}: {error}");
    let (header, size) = sized(batch, id, "blob")?;
    let other = || another(id, "blob", &header);
    let large = |part: &str| {
        format!(
            "{}: {part} of the file of {size} bytes is larger than the {bound} bytes the rule \
             holds of one file",
            preview(path, SHOWN)
        )
    };
    let unfit = || {
        format!(
            "{BATCH}: the blob {} of {size} bytes does not fit in memory",
            String::from_utf8_lossy(id)
        )
    };
    let mut held = Vec::new();
    batch
        .by_ref()
        .take(size.min(2))
        .read_to_end(&mut held)
        .map_err(failed)?;
    let mut whole = list || judged && (scanned(path, b"") || source(path));
    if !whole && held == b"#!" {
        let behind = size.saturating_sub(2);
        let most = behind.min(bound.saturating_sub(2));
        let ended = first_line(batch, &mut held, most).map_err(|error| match error.kind() {
            io::ErrorKind::OutOfMemory => unfit(),
            _ => failed(error),
        })?;
        let read = u64::try_from(held.len()).map_err(|_| other())?;
        if !ended && read.saturating_sub(2) == most && most < behind {
            return Err(large("the first line"));
        }
        whole = judged && scanned(path, held.strip_suffix(b"\n").unwrap_or(&held));
    }
    let peeked = u64::try_from(held.len()).map_err(|_| other())?;
    let rest = size.saturating_sub(peeked);
    let taken = if whole {
        if size > bound {
            return Err(large("the whole"));
        }
        let fits = usize::try_from(rest).is_ok_and(|rest| held.try_reserve_exact(rest).is_ok());
        if !fits {
            return Err(unfit());
        }
        let taken = batch.by_ref().take(rest).read_to_end(&mut held);
        taken.map(|taken| u64::try_from(taken).unwrap_or(u64::MAX))
    } else {
        io::copy(&mut batch.by_ref().take(rest), &mut io::sink())
    };
    let taken = taken.map_err(failed)?;
    if taken != rest || !closed(batch)? {
        return Err(other());
    }
    Ok(held)
}

/// `closed` reads the byte behind the bytes of one reply of the batch and tells whether it is
/// the line feed that closes the reply, which the end of the batch there is not.
fn closed(batch: &mut impl BufRead) -> Result<bool, String> {
    let mut end = [0];
    match batch.read_exact(&mut end) {
        Ok(()) => Ok(end == *b"\n"),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(format!("{BATCH}: {error}")),
    }
}

/// `opened` reads one line of `stored`. It puts the line's first bytes behind `kept`, `most`
/// at the most and the line feed aside, and passes the bytes of the line behind them without
/// holding them. It tells whether a line feed ended the line, which the end of `stored` did
/// otherwise.
fn opened(stored: &mut impl BufRead, kept: &mut Vec<u8>, most: usize) -> io::Result<bool> {
    let mut left = most;
    loop {
        let chunk = match stored.fill_buf() {
            Ok(chunk) => chunk,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if chunk.is_empty() {
            return Ok(false);
        }
        let feed = chunk.iter().position(|&byte| byte == b'\n');
        let span = feed.unwrap_or(chunk.len());
        let taken = span.min(left);
        kept.extend_from_slice(&chunk[..taken]);
        left -= taken;
        stored.consume(span + usize::from(feed.is_some()));
        if feed.is_some() {
            return Ok(true);
        }
    }
}

/// The most bytes that [`header`] keeps of a stored commit's first line: `tree `, an object
/// id of 64 digits and three bytes more, so a longer line is kept as one that holds no id.
const FIRST: usize = 72;

/// `header` reads a stored commit from `stored` as far as the empty line that ends its header
/// and returns what tells a root from a commit with a parent: the first line within
/// [`FIRST`] bytes and its line feed, the line `parent ` where a later line of the header
/// opens with that word, and one line feed more where the empty line ends the header. A
/// commit that ends ahead of that empty line is kept as its first line alone, with the line
/// feed where it has one, and so is a commit whose first line is the empty one, which has
/// no header. `header` holds no more than those bytes, whatever the header's
/// lines hold, a signature among them, and reads no byte behind the empty line, which the
/// first line can be as a later one.
pub(super) fn header(stored: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut kept = Vec::with_capacity(FIRST + 10);
    if !opened(stored, &mut kept, FIRST)? {
        return Ok(kept);
    }
    kept.push(b'\n');
    if kept.len() == 1 {
        return Ok(kept);
    }
    let mut parent = false;
    loop {
        let mut word = Vec::with_capacity(7);
        if !opened(stored, &mut word, 7)? {
            return Ok(kept);
        }
        if word.is_empty() {
            if parent {
                kept.extend_from_slice(b"parent \n");
            }
            kept.push(b'\n');
            return Ok(kept);
        }
        parent |= word == b"parent ";
    }
}

/// `headed` reads one reply of `git cat-file --batch` for the commit `id`: the line
/// `<id> commit <size>`, that many bytes and one line feed. It returns what [`header`] keeps
/// of the commit and passes the bytes behind the header, the commit's message, without
/// holding them.
fn headed(batch: &mut impl BufRead, id: &[u8]) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| format!("{BATCH}: {error}");
    let (line, size) = sized(batch, id, "commit")?;
    let mut stored = batch.by_ref().take(size);
    let kept = header(&mut stored).map_err(failed)?;
    io::copy(&mut stored, &mut io::sink()).map_err(failed)?;
    if stored.limit() > 0 || !closed(batch)? {
        return Err(another(id, "commit", &line));
    }
    Ok(kept)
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
            Ok(vec!["ls-tree", "-r", "-t", "-z", "--full-tree", id])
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
    judged: bool,
) -> Result<Held, String> {
    let mut held = Held {
        found: Vec::new(),
        list: None,
    };
    let mut room = FOUND;
    for (path, id) in listed {
        let list = path == LEFT_PATH.as_bytes();
        let bytes = match id {
            Some(id) => Some(reply(&mut replies, id, path, list, WHOLE, judged)?),
            None if list => return Err(format!("{LEFT_PATH} is no regular file")),
            None => None,
        };
        // A read for the comparison alone takes an entry's shell finding from its path and its
        // first line, and runs no other check of the rule on it.
        let first = bytes.as_deref().unwrap_or_default();
        let first = first
            .split(|&byte| byte == b'\n')
            .next()
            .unwrap_or_default();
        let found = match judged {
            true => bounded(path, bytes.as_deref(), &mut room),
            false => shells(path, first, &mut room),
        };
        // The room for the entry's findings among the tree's stands behind a reservation that
        // can fail, as the copies of a line do.
        let found = found.and_then(|found| {
            let reserved = held.found.try_reserve(found.len());
            reserved.map(|()| found).map_err(|_| Spent::Room)
        });
        let found = found.map_err(|spent| match spent {
            Spent::Room | Spent::Listed => {
                format!("the findings of the tree take more than the {FOUND} bytes the rule holds")
            }
            Spent::Scratch => format!(
                "{}: the pieces of the Rust source and the lists read from them take more than the \
                 {SCRATCH} bytes the rule holds for one file, or the memory for them is refused",
                preview(path, SHOWN)
            ),
        })?;
        held.found.extend(found);
        if list {
            held.list = bytes;
        }
        if send.send(Sign::Reply).is_err() {
            return Err(format!("{BATCH}: the caller left"));
        }
    }
    last(&mut replies)?;
    Ok(held)
}

/// `last` holds the batch to its last reply: no byte follows it. A read that a signal
/// interrupts is made again, as every other read of the batch is.
fn last(replies: &mut impl Read) -> Result<(), String> {
    let mut rest = [0];
    loop {
        match replies.read(&mut rest) {
            Ok(0) => return Ok(()),
            Ok(_) => return Err(format!("{BATCH}: bytes follow the last reply")),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(format!("{BATCH}: {error}")),
        }
    }
}

fn worded<T>(
    git: &mut Git,
    taken: &Receiver<Sign<T>>,
    words: Option<Vec<u8>>,
    sentence: String,
) -> String {
    git.stop();
    let began = Instant::now();
    let mut words = words;
    while words.is_none() {
        match taken.recv_timeout(WORDS.saturating_sub(began.elapsed())) {
            Ok(Sign::Said(Ok(read))) => words = Some(read),
            Ok(Sign::Said(Err(_))) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let words = words.unwrap_or_default();
    match String::from_utf8_lossy(&words).trim() {
        "" => sentence,
        words => format!("{sentence}; {BATCH}: {words}"),
    }
}

/// `answered` writes `lines`, the ids of a batch, to the standard input of the batch `git`
/// and gives its standard output to `read`, which reads one reply for each id and sends a
/// [`Sign::Reply`] behind each. `limit` bounds the wait from one sign to the next, a sign
/// being a stream's result or a reply read and judged, and the wait for the exit of a child
/// whose streams have ended. The reader of a tree sends that sign behind each listed entry,
/// one that asks Git for no object among them, so the wait there can end with no reply of
/// Git. It is no bound on one reply or on the whole read. Behind a
/// refusal the waits are [`WORDS`] for standard error and [`REAP`] for the killed child.
///
/// # Errors
///
/// `answered` returns an error where the child holds no pipe, where a thread for one of its
/// streams does not start or ends with no result, where a read of a stream fails, where a
/// write of the ids fails other than by a broken pipe, where a wait exceeds `limit`, where the
/// child's exit cannot be read or is a failure, where standard error holds a line that starts
/// with `error:` or `fatal:`, and where `read` returns one. A broken pipe is no error by
/// itself: `read` reports a reply that is missing.
fn answered<T: Send + 'static>(
    git: &mut Git,
    lines: Vec<u8>,
    limit: Duration,
    read: impl FnOnce(BufReader<ChildStdout>, &Sender<Sign<T>>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let failed = |error: io::Error| format!("{BATCH}: {error}");
    let child = &mut git.child;
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(input), Some(replies), Some(errors)) = pipes else {
        return Err(format!("{BATCH}: the child holds no pipe"));
    };
    let (send, taken) = mpsc::channel();
    let (asking, saying) = (send.clone(), send.clone());
    threaded(move || drop(asking.send(Sign::Asked(asked(input, &lines))))).map_err(failed)?;
    threaded(move || drop(saying.send(Sign::Said(said(errors))))).map_err(failed)?;
    threaded(move || {
        let read = read(BufReader::new(replies), &send);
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
            Sign::Read(Err(sentence)) => return Err(worded(git, &taken, words, sentence)),
        }
    }
    let status = exited(&mut git.child, limit, BATCH)?;
    let words = words.unwrap_or_default();
    match held {
        Some(held) if status.success() && reported(&words).is_none() => Ok(held),
        _ => {
            let words = String::from_utf8_lossy(&words);
            Err(format!("{BATCH}: {status}: {}", words.trim()))
        }
    }
}

/// `read` returns findings for the entries in `tree`. When `tree` contains [`LEFT_PATH`],
/// `read` also returns the port-list bytes.
///
/// # Errors
///
/// `read` returns an error in each case that [`read_within`] lists, with [`STALL`] as `limit`.
pub fn read(start: Start<'_>, tree: Tree<'_>) -> Result<Held, String> {
    read_within(start, tree, STALL)
}

/// `LISTING` caps Git's listing output at 64 MiB for [`entered`].
pub const LISTING: u64 = 64 << 20;

fn entered_within(
    start: Start<'_>,
    tree: Tree<'_>,
    limit: Duration,
    most: u64,
) -> Result<Vec<Entry>, String> {
    let args = listing(tree)?;
    let records = held_within(start, &args, limit, Bound::Ceiling(most))?;
    entries(&records, tree).map_err(|sentence| format!("{}: {sentence}", command(&args)))
}

/// `entered` lists the entries of `tree` from at most [`LISTING`] bytes of Git's listing.
pub fn entered(start: Start<'_>, tree: Tree<'_>) -> Result<Vec<Entry>, String> {
    entered_of(start, tree, LISTING)
}

/// `entered_of` lists the entries of `tree` from at most `most` bytes of Git's listing.
///
/// # Errors
///
/// `entered_of` returns an error if Git's listing exceeds `most` bytes.
pub fn entered_of(start: Start<'_>, tree: Tree<'_>, most: u64) -> Result<Vec<Entry>, String> {
    entered_within(start, tree, STALL, most)
}

/// `read_within` lists the entries of `tree` and reads each regular file from one
/// `git cat-file --batch` child. It returns the entries' findings and, when [`LEFT_PATH`] is
/// present, the port-list bytes. `limit` bounds the wait from one sign of a child to the
/// next, a sign being a stream's result or a listed entry judged, and the wait for
/// the exit of a child whose streams have ended. An entry is judged behind its batch reply,
/// and with no reply where it asks Git for no object, as a link does. It is no bound on
/// one reply or on the whole read.
///
/// # Errors
///
/// `read_within` returns an error when:
///
/// - `tree` is a `Tree::Commit` whose name fails [`is_object_id`].
/// - A Git child fails to start or exits with a failure.
/// - Git's standard error holds a line that starts with `error:` or `fatal:`.
/// - A read of a child's stream fails, or a write of the ids fails other than by a broken
///   pipe, behind which the reader reports the reply that is missing.
/// - A thread for one of a child's streams does not start or ends with no result.
/// - A wait from one sign to the next, or for a child's exit, exceeds `limit`.
/// - A listing record is malformed or repeats a stage-0 path.
/// - Listed paths, or the stages of an unmerged path, appear out of ascending order.
/// - A record at stage 0 lies below the path of a file, a link or a submodule at stage 0.
/// - A commit record's name, relative to its deepest listed directory or the root, holds `/`.
/// - A listed path holds an empty, `.` or `..` component.
/// - A listed id differs in length from the commit id that `tree` names.
/// - The entry at [`LEFT_PATH`] is a link or a submodule.
/// - A file read whole, or a first line, exceeds [`WHOLE`] bytes, or its allocation fails.
/// - The charges for the findings exceed [`FOUND`] bytes, or the allocator refuses the copy
///   of a line or the room for an entry's findings.
/// - The pieces of a Rust source and the lists read from them exceed [`SCRATCH`] bytes, or
///   the allocator refuses the memory for them.
/// - The batch's reply for an id is not the line of that id, the type `blob` and a decimal
///   size, that many bytes and a line feed. The bytes are taken as Git gives them: no byte
///   of a blob is held to its id.
/// - The batch writes a byte after its last reply.
pub fn read_within(start: Start<'_>, tree: Tree<'_>, limit: Duration) -> Result<Held, String> {
    let listed = entered_within(start, tree, limit, LISTING)?;
    batched(start, listed, limit, true)
}

/// `compared` reads of `tree` what the range check compares of a commit's first parent: the
/// port-list bytes, where the tree holds [`LEFT_PATH`], and the `Finding::Shell` of each
/// entry at a path of `shells`, the paths of the commit's shell files. It lists the whole tree
/// and asks Git for no other file. A path that ends in `.sh` tells a shell file by itself, so
/// no byte of that file is read; of a regular file at another path of `shells` it takes the
/// first line where the file opens with `#!`, and the first two bytes otherwise. It holds no
/// file whole but the port list and scans no Rust source.
///
/// # Errors
///
/// `compared` returns an error in each case that [`read_within`] lists, with [`STALL`] as
/// `limit`, where the whole file is the port list alone and a first line is one of a file at a
/// path of `shells`.
pub fn compared(
    start: Start<'_>,
    tree: Tree<'_>,
    shells: &BTreeSet<Vec<u8>>,
) -> Result<Held, String> {
    let mut listed = entered_within(start, tree, STALL, LISTING)?;
    listed.retain(|(path, _)| path == LEFT_PATH.as_bytes() || shells.contains(path));
    for (path, id) in &mut listed {
        if path.ends_with(b".sh") {
            *id = None;
        }
    }
    batched(start, listed, STALL, false)
}

/// `started` is [`started_of`] with [`PARENT_LISTING`] as the cap on the listing's bytes: the range
/// check asks it of a commit's first parent for the paths of the rows that the commit's list
/// gains.
///
/// # Errors
///
/// `started` returns the errors of [`started_of`].
pub fn started(
    start: Start<'_>,
    tree: Tree<'_>,
    paths: &[&[u8]],
    spare: &mut usize,
) -> Result<Vec<Line>, String> {
    started_of(start, tree, paths, PARENT_LISTING, spare)
}

/// `started_of` returns the starting lines of the files that the listing of `tree` gives at
/// `paths`, each with its path, in the listing's order. `paths` holds each path once, ascending.
/// It lists the whole tree, looks no path up in it, asks Git for the regular files listed at
/// those paths alone, each by its listed id, and reads each as [`read`]
/// reads a file of a tree it judges, so a line counts where the rule takes it as a starting
/// line in that file. A line that the class on a program's name takes counts as well where a
/// form of a literal's text or of the code stands on it outside the rule's own two directories
/// or, in a shell text, where the line scan takes it, though the read gives it as a finding of
/// that class alone. So of a file in which the read finds a line of the class, the function
/// reads the bytes a second time, by the file's id and under [`WHOLE`], and the file's lines
/// are those of [`forms`], each once, in the place of the starting lines that the read gave: a
/// line that the class alone takes is none. It reads no other file of the tree, and no file a
/// second time where the read finds no line of the class. The listing is held under a cap of
/// `most` bytes, and a tree whose listing takes more gives an error and no lines. The cap
/// bounds this function's listing alone: [`compared`] and [`read`] list a tree under the cap of
/// [`entered`]. The lines it returns are a list it charges to `spare`, the room of the lists
/// read from port lists, as it keeps each line: the line's two buffers with their bytes and
/// [`RECORD`] each, as a row's are charged, and then its slot as [`kept`] asks for it. A line
/// of a second read is copied behind reservations that can fail.
///
/// # Errors
///
/// `started_of` returns an error in each case that [`read_within`] lists, with [`STALL`] as
/// `limit`, where the files read are those at `paths` alone, the error of [`entered_of`] where
/// the listing takes more than `most` bytes or the memory for it, which grows with what Git
/// writes, is refused, the error of [`output_of`] where the second read of a file fails, and
/// [`full`] where `spare` does not hold the lines or the
/// allocator refuses the copy of one, or of an entry at an asked path: the read is handed a
/// copy of those entries, made behind reservations that can fail, and the listing's own stay
/// here for their ids. Where [`forms`] does not hold the pieces of a source it returns the
/// sentence of a read on such a source, which stands in this function a second time beside
/// the one in the reader of the batch's replies.
pub fn started_of(
    start: Start<'_>,
    tree: Tree<'_>,
    paths: &[&[u8]],
    most: u64,
    spare: &mut usize,
) -> Result<Vec<Line>, String> {
    let mut listed = entered_of(start, tree, most)?;
    listed.retain(|(path, _)| paths.binary_search(&path.as_slice()).is_ok());
    let spent = || full(Spent::Listed);
    let copy = |bytes: &[u8]| copied(bytes).map_err(|_| spent());
    // The entries at the asked paths stay here with their ids, by which a file is read again,
    // and the read is handed a copy of them: its list and each of its buffers stand behind a
    // reservation that can fail.
    let mut handed = Vec::new();
    handed
        .try_reserve_exact(listed.len())
        .map_err(|_| spent())?;
    for (path, id) in &listed {
        handed.push((copy(path)?, id.as_deref().map(copy).transpose()?));
    }
    let mut found = batched(start, handed, STALL, true)?.found;
    let mut lines = Vec::new();
    let mut keep = |path: Vec<u8>, line: Vec<u8>, spare: &mut usize| {
        let buffers = path.len() + line.len() + 2 * RECORD;
        *spare = spare.checked_sub(buffers).ok_or_else(spent)?;
        kept(&mut lines, (path, line), spare).ok_or_else(spent)
    };
    // The findings of one entry stand together, and the entries in the listing's order.
    for entry in found.chunk_by_mut(|one, next| placed(one) == placed(next)) {
        let classed = |finding: &Finding| matches!(finding, Finding::Launches(..));
        if !entry.iter().any(classed) {
            for finding in entry {
                if let Finding::Starts(path, line) = finding {
                    keep(std::mem::take(path), std::mem::take(line), spare)?;
                }
            }
            continue;
        }
        // The read gives a line of the class on a program's name as a finding of that class
        // alone, also where it is a starting line as well. So the file is read a second time,
        // and its starting lines are those of `forms`, in the place of the ones the read gave.
        let path = placed(&entry[0]);
        let at = listed.binary_search_by(|(known, _)| known.as_slice().cmp(path));
        let id = at.ok().and_then(|index| listed[index].1.as_deref());
        let Some(id) = id.and_then(|id| std::str::from_utf8(id).ok()) else {
            return Err(format!(
                "{}: the read gave a line of the file and the listing holds no blob at its path",
                preview(path, SHOWN)
            ));
        };
        let bytes = output_of(start, &["cat-file", "blob", id], WHOLE)?;
        let answer = forms(path, &bytes).ok_or_else(|| {
            format!(
                "{}: the pieces of the Rust source and the lists read from them take more than the \
                 {SCRATCH} bytes the rule holds for one file, or the memory for them is refused",
                preview(path, SHOWN)
            )
        })?;
        for line in answer {
            keep(copy(path)?, copy(line)?, spare)?;
        }
    }
    Ok(lines)
}

/// `placed` returns the path of the entry that gave `finding`.
fn placed(finding: &Finding) -> &[u8] {
    match finding {
        Finding::Named(path)
        | Finding::Interpreter(path)
        | Finding::Shell(path)
        | Finding::Starts(path, _)
        | Finding::Launches(path, _) => path,
    }
}

fn batched(
    start: Start<'_>,
    listed: Vec<Entry>,
    limit: Duration,
    judged: bool,
) -> Result<Held, String> {
    let child =
        start(&["cat-file", "--batch"], true).map_err(|error| format!("{BATCH}: {error}"))?;
    let mut git = Git { child, stop: None };
    let ids = listed.iter().filter_map(|(_, id)| id.as_deref());
    let lines: Vec<u8> = ids.flat_map(|id| id.iter().chain(b"\n")).copied().collect();
    let read = move |replies: BufReader<ChildStdout>, send: &Sender<Sign>| {
        replied(replies, &listed, send, judged)
    };
    answered(&mut git, lines, limit, read).map_err(|sentence| git.refused(sentence))
}

/// `headers` returns, for each commit of `ids` in their order, what [`header`] keeps of the
/// commit as the repository stores it: enough to tell a root from a commit with a parent,
/// within a bound that no header and no message passes. One `git cat-file --batch` child
/// gives every commit, under the settings, the waits and the reading of standard error of
/// every batch.
///
/// # Errors
///
/// `headers` returns an error where the child fails to start or exits with a failure, where
/// its standard error holds a line that starts with `error:` or `fatal:`, where a read of
/// its streams fails or a write of the ids fails other than by a broken pipe, where a thread
/// for one of its streams does not start or ends with no result, where a wait exceeds
/// [`STALL`], where the reply for an id is
/// not the line `<id> commit <size>`, that many bytes and a line feed, and where a byte
/// follows the last reply.
pub fn headers(start: Start<'_>, ids: &[&str]) -> Result<Vec<Vec<u8>>, String> {
    let child =
        start(&["cat-file", "--batch"], true).map_err(|error| format!("{BATCH}: {error}"))?;
    let mut git = Git { child, stop: None };
    let ids: Vec<Vec<u8>> = ids.iter().map(|id| id.as_bytes().to_vec()).collect();
    let lines: Vec<u8> = ids
        .iter()
        .flat_map(|id| id.iter().chain(b"\n"))
        .copied()
        .collect();
    let read = move |mut replies: BufReader<ChildStdout>, send: &Sender<Sign<Vec<Vec<u8>>>>| {
        let mut kept = Vec::new();
        for id in &ids {
            kept.push(headed(&mut replies, id)?);
            if send.send(Sign::Reply).is_err() {
                return Err(format!("{BATCH}: the caller left"));
            }
        }
        last(&mut replies)?;
        Ok(kept)
    };
    answered(&mut git, lines, STALL, read).map_err(|sentence| git.refused(sentence))
}

/// `rows` returns the port-list rows from `held`'s tree, or `Ok(None)` if [`LEFT_PATH`] is absent.
/// A directory at [`LEFT_PATH`] is no entry of a listing, so a tree that holds one there
/// counts as a tree with no port list.
/// It charges the rows to `spare`, the room of the lists read from port lists, [`LISTED`] for
/// a tree.
///
/// # Errors
///
/// `rows` returns an error naming [`LEFT_PATH`] if the port list contains invalid UTF-8 or
/// [`listed`] rejects its text, and [`full`] where `spare` does not hold the rows.
pub fn rows(held: &Held, spare: &mut usize) -> Result<Option<Vec<(String, String)>>, String> {
    let Some(source) = &held.list else {
        return Ok(None);
    };
    std::str::from_utf8(source)
        .ok()
        .and_then(|source| listed(source, spare))
        .ok_or_else(|| format!("{LEFT_PATH}: the port list has another form than the rule reads"))?
        .map(Some)
        .map_err(full)
}

/// `full` is the refusal of a run for the room that `spent` names: the fault lines of the run
/// take more than [`FOUND`] bytes, or the lists read from port lists for one tree take more
/// than [`LISTED`].
pub fn full(spent: Spent) -> String {
    match spent {
        Spent::Listed => format!(
            "the rows read from port lists for one tree and the lists made of them take more \
             than the {LISTED} bytes the rule holds, or the memory for them is refused"
        ),
        Spent::Room | Spent::Scratch => {
            format!("the faults of the trees read take more than the {FOUND} bytes the rule holds")
        }
    }
}

/// `verdict` returns one line per fault in `held`'s tree using the caller-supplied port-list
/// `rows`, and charges each line to `room`, the room of the fault lines that the run holds. The
/// view of the rows and the count that [`faults_within`] makes of them are charged to `spare`,
/// the room of the lists read from port lists.
///
/// # Errors
///
/// `verdict` returns [`full`] where `room` does not hold the lines and where `spare` does not
/// hold the view and the count.
pub fn verdict(
    held: &Held,
    rows: &[(String, String)],
    spare: &mut usize,
    room: &mut u64,
) -> Result<Vec<String>, String> {
    let mut view: Vec<(&str, &str)> = Vec::new();
    for (path, line) in rows {
        kept(&mut view, (path.as_str(), line.as_str()), spare)
            .ok_or_else(|| full(Spent::Listed))?;
    }
    faults_within(&held.found, &view, SHOWN, spare, room).map_err(full)
}

/// `judged` returns the faults of `tree` by the rule, one line each, and no line for a tree
/// that passes. The port list is the one the tree holds at [`LEFT_PATH`], and the lists read from
/// it are charged to a room of [`LISTED`] bytes. The lines are charged
/// to `room`, which a run sets to [`FOUND`] ahead of its first tree.
///
/// # Errors
///
/// `judged` returns the errors of [`read`], of [`rows`] and of [`verdict`], and one sentence
/// where the tree holds no port list.
pub fn judged(start: Start<'_>, tree: Tree<'_>, room: &mut u64) -> Result<Vec<String>, String> {
    let held = read(start, tree)?;
    let mut spare = LISTED;
    let rows = rows(&held, &mut spare)?
        .ok_or_else(|| format!("the tree holds no port list at {LEFT_PATH}"))?;
    verdict(&held, &rows, &mut spare, room)
}

#[cfg(test)]
mod tests {
    use std::io::{self, Cursor, Read};
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;
    use std::time::{Duration, Instant};

    use super::{Stoppable, Tree, entries, headed, header, last, reply, stopped};

    /// A child whose statuses and whose signal's result the case writes, with a clock of its
    /// own: the clock reads `passed` behind `began`, each question about the status adds
    /// `late` to it, and a pause is kept in `pauses` and added to it, with no sleep.
    struct Scripted {
        statuses: Vec<io::Result<Option<ExitStatus>>>,
        asked: usize,
        signal: Option<io::Error>,
        signals: usize,
        began: Instant,
        passed: Duration,
        late: Duration,
        pauses: Vec<Duration>,
    }

    impl Stoppable for Scripted {
        fn status(&mut self) -> io::Result<Option<ExitStatus>> {
            self.asked += 1;
            self.passed += self.late;
            match self.statuses.len() {
                0 => Ok(None),
                _ => self.statuses.remove(0),
            }
        }

        fn signal(&mut self) -> io::Result<()> {
            self.signals += 1;
            self.signal.take().map_or(Ok(()), Err)
        }

        fn now(&mut self) -> Instant {
            self.began + self.passed
        }

        fn pause(&mut self, span: Duration) {
            self.pauses.push(span);
            self.passed += span;
        }
    }

    fn scripted(statuses: Vec<io::Result<Option<ExitStatus>>>) -> Scripted {
        Scripted {
            statuses,
            asked: 0,
            signal: None,
            signals: 0,
            began: Instant::now(),
            passed: Duration::ZERO,
            late: Duration::ZERO,
            pauses: Vec::new(),
        }
    }

    const GRACE: Duration = Duration::from_millis(50);
    #[test]
    fn a_child_whose_status_is_lost_or_read_gets_no_signal() {
        let lost = || io::Error::from_raw_os_error(10);
        let mut child = scripted(vec![Err(lost())]);
        let note = stopped(&mut child, GRACE).expect("the lost status is reported");
        assert!(
            note.starts_with("Git's exit cannot be read, so it is not killed: "),
            "{note}"
        );
        assert_eq!(child.signals, 0);
        let mut child = scripted(vec![Ok(Some(ExitStatus::from_raw(0)))]);
        assert_eq!(stopped(&mut child, GRACE), None);
        assert_eq!(child.signals, 0);
        let mut child = scripted(vec![Ok(None), Err(lost())]);
        let note = stopped(&mut child, GRACE).expect("the lost status is reported");
        assert!(
            note.starts_with("Git was killed and its exit cannot be read"),
            "{note}"
        );
        assert_eq!(child.signals, 1);
    }

    /// A kill that fails is reported at once: the child is asked for its status once, sent
    /// one signal and asked for no pause. A `stopped` that waits out the grace behind a
    /// failed kill asks the child again, or for a pause. The waits behind a kill that was
    /// sent are read on the scripted child's own clock, which moves by the pauses it is
    /// asked for and by nothing else in the second, fourth and fifth rows. A child that
    /// stays is reported at the grace of 50 milliseconds behind pauses of 1, 2, 4, 8, 16 and
    /// 19 milliseconds, which are the grace together, and behind eight questions, the first
    /// among them. A `stopped` that asks for the doubled pause whole asks for 20 milliseconds
    /// last and waits past the grace, one that sleeps the grace at once asks for one pause
    /// of 50, and one that polls on behind the grace asks more often. On a clock that each
    /// question moves by 5 milliseconds, as a thread that runs late does, the pauses are 1,
    /// 2, 4, 8 and 10: the last is what the clock leaves of the grace, and a `stopped` that
    /// counts its own pauses for the time asks for 16 there. Under a grace of 300
    /// microseconds the one pause is that grace. A child that exits at the second question
    /// behind its kill is reported with no note, by three questions, one signal and one
    /// pause of a millisecond: its grace cannot expire.
    #[test]
    fn a_kill_that_fails_or_a_child_that_stays_is_reported_within_the_grace() {
        let millis = |spans: &[u64]| -> Vec<Duration> {
            spans.iter().copied().map(Duration::from_millis).collect()
        };
        let mut child = scripted(vec![Ok(None)]);
        child.signal = Some(io::Error::from_raw_os_error(1));
        let note = stopped(&mut child, GRACE).expect("the failed kill is reported");
        assert!(note.starts_with("Git cannot be killed: "), "{note}");
        assert_eq!((child.asked, child.signals), (1, 1));
        assert_eq!(child.pauses, []);
        let mut child = scripted(Vec::new());
        let note = stopped(&mut child, GRACE);
        let sentence = "Git did not exit within 0.05 seconds of its kill";
        assert_eq!(note.as_deref(), Some(sentence));
        assert_eq!((child.asked, child.signals), (8, 1));
        assert_eq!(child.pauses, millis(&[1, 2, 4, 8, 16, 19]));
        let mut child = scripted(Vec::new());
        child.late = Duration::from_millis(5);
        assert_eq!(stopped(&mut child, GRACE).as_deref(), Some(sentence));
        assert_eq!((child.asked, child.signals), (7, 1));
        assert_eq!(child.pauses, millis(&[1, 2, 4, 8, 10]));
        let mut child = scripted(Vec::new());
        let short = Duration::from_micros(300);
        let sentence = "Git did not exit within 0.0003 seconds of its kill";
        assert_eq!(stopped(&mut child, short).as_deref(), Some(sentence));
        assert_eq!(child.pauses, [short]);
        let mut child = scripted(vec![Ok(None), Ok(None), Ok(Some(ExitStatus::from_raw(9)))]);
        assert_eq!(stopped(&mut child, Duration::MAX), None);
        assert_eq!((child.asked, child.signals), (3, 1));
        assert_eq!(child.pauses, millis(&[1]));
    }

    /// `header` reads a stored commit no further than the empty line that ends its header.
    /// What it kept and what it left unread of each commit are written by hand. Behind a
    /// whole header the message is left, its own empty line among it. Of a commit that
    /// opens with an empty line, which has no header, the one line feed is kept and every
    /// byte behind it is left: a reader that asks for the empty line from the second line
    /// on reads the first line of the message as a header's, keeps a second line feed for
    /// the empty line inside the message and leaves its last line alone.
    #[test]
    fn a_stored_commit_is_read_no_further_than_the_empty_line_that_ends_its_header() {
        let id = "a".repeat(40);
        let message = "a line of the message\n\nparent of none\n";
        let read = |stored: String| {
            let mut left = stored.as_bytes();
            let kept = header(&mut left).expect("a slice reads");
            (kept, String::from_utf8_lossy(left).into_owned())
        };
        let whole = format!("tree {id}\nauthor a <a@b> 1 +0000\n\n{message}");
        let kept = format!("tree {id}\n\n").into_bytes();
        assert_eq!(read(whole), (kept, message.to_owned()));
        let headless = format!("\n{message}");
        assert_eq!(read(headless), (b"\n".to_vec(), message.to_owned()));
    }

    /// The reads that a case writes for the end of a batch: each gives a byte or an error,
    /// and the end of the stream follows the last.
    struct Ending(Vec<io::Result<u8>>);

    impl Read for Ending {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            match self.0.len() {
                0 => Ok(0),
                _ => self.0.remove(0).map(|byte| {
                    bytes[0] = byte;
                    1
                }),
            }
        }
    }

    /// A read behind the last reply that a signal interrupts is made again. The stream that
    /// is interrupted and then ends holds its last reply, where a `last` that takes each
    /// error of that read for the batch's refuses it. The byte that follows an interrupted
    /// read is the fault it is with no interruption, so a `last` that passes behind the
    /// first interruption takes a batch with a byte behind its last reply. Another error of
    /// the read stays the batch's error.
    #[test]
    fn an_interrupted_read_behind_the_last_reply_is_made_again() {
        let interrupted = || Err(io::ErrorKind::Interrupted.into());
        assert_eq!(last(&mut Ending(Vec::new())), Ok(()));
        assert_eq!(last(&mut Ending(vec![interrupted()])), Ok(()));
        let follow = Err("git cat-file --batch: bytes follow the last reply".to_owned());
        assert_eq!(last(&mut Ending(vec![Ok(b'x')])), follow);
        let twice = vec![interrupted(), interrupted(), Ok(b'x')];
        assert_eq!(last(&mut Ending(twice)), follow);
        let reset = io::Error::from(io::ErrorKind::ConnectionReset);
        let sentence = format!("git cat-file --batch: {reset}");
        assert_eq!(last(&mut Ending(vec![Err(reset)])), Err(sentence));
    }

    /// The message of a stored commit is passed and never held. The two replies of the
    /// batch here hold commits of one header, which names a parent, and messages of 100,000
    /// and of 900,000 bytes, so that the first line of each reply, which names the commit's
    /// size, has one length. Each reply is read to its end, what is kept of it is written
    /// by hand, and the two reads ask the allocator for the same count of bytes, which
    /// [`crate::heap::asked`] reads. A reader that holds a commit whole, or a part of its
    /// message that grows with it, asks for more for the longer one. The cases on a commit
    /// with a long message give a root and a child one message, and pass such a reader.
    #[test]
    fn the_bytes_asked_for_a_stored_commit_do_not_grow_with_its_message() {
        let id = "a".repeat(40);
        let header = format!("tree {id}\nparent {id}\nauthor a <a@b> 1 +0000\n\n");
        let asked = |message: usize| {
            let stored = format!("{header}{}", "m".repeat(message));
            let batch = format!("{id} commit {}\n{stored}\n", stored.len());
            let mut left = batch.as_bytes();
            let (kept, asked) = crate::heap::asked(|| headed(&mut left, id.as_bytes()));
            assert_eq!(kept, Ok(format!("tree {id}\nparent \n\n").into_bytes()));
            assert_eq!(left, b"");
            asked
        };
        assert_eq!(asked(100_000), asked(900_000));
    }

    const ID: &str = "0123456789012345678901234567890123456789";

    fn replied(path: &str, body: &[u8], bound: u64) -> Result<Vec<u8>, String> {
        replied_as(path, body, bound, true)
    }

    fn replied_as(path: &str, body: &[u8], bound: u64, judged: bool) -> Result<Vec<u8>, String> {
        let mut batch = format!("{ID} blob {}\n", body.len()).into_bytes();
        batch.extend_from_slice(body);
        batch.extend_from_slice(b"\nnext");
        let mut batch = Cursor::new(batch);
        let (id, path_bytes) = (ID.as_bytes(), path.as_bytes());
        let held = reply(&mut batch, id, path_bytes, false, bound, judged);
        let behind = usize::try_from(batch.position()).expect("the position fits");
        assert!(
            held.is_err() || batch.get_ref()[behind..] == *b"next",
            "{path}"
        );
        held
    }

    #[test]
    fn a_whole_file_and_a_first_line_pass_at_the_bound_and_fail_one_byte_above_it() {
        let larger = |held: Result<Vec<u8>, String>, part: &str| {
            let sentence = held.expect_err("the read is refused");
            assert!(
                sentence.contains(part) && sentence.contains("is larger than the 16 bytes"),
                "{sentence}"
            );
        };
        assert_eq!(replied("scripts/x", &[b'a'; 16], 16), Ok(vec![b'a'; 16]));
        larger(
            replied("scripts/x", &[b'a'; 17], 16),
            "the whole of the file of 17 bytes",
        );
        // A Rust source is held whole as well, whatever its first line.
        assert_eq!(replied("src/x.rs", &[b'a'; 16], 16), Ok(vec![b'a'; 16]));
        larger(
            replied("src/x.rs", &[b'a'; 17], 16),
            "the whole of the file of 17 bytes",
        );
        let line = |length: usize, feed: bool, more: &[u8]| {
            let mut body = b"#![".to_vec();
            body.resize(length - usize::from(feed), b'a');
            if feed {
                body.push(b'\n');
            }
            (body.clone(), [body, more.to_vec()].concat())
        };
        for (feed, more) in [(false, &b""[..]), (true, b""), (true, b"more\nlines\n")] {
            let (first, body) = line(16, feed, more);
            assert_eq!(replied("data/x", &body, 16), Ok(first), "{feed} {more:?}");
            let (_, body) = line(17, feed, more);
            larger(replied("data/x", &body, 16), "the first line of the file");
            let (_, body) = line(18, feed, more);
            larger(replied("data/x", &body, 16), "the first line of the file");
        }
    }

    #[test]
    fn a_file_that_ends_inside_its_first_line_is_read_to_its_end() {
        assert_eq!(replied("data/x", b"#!", 16), Ok(b"#!".to_vec()));
        assert_eq!(replied("data/x", b"#![a]", 16), Ok(b"#![a]".to_vec()));
        assert_eq!(
            replied("data/x", b"#!/bin/python", 16),
            Ok(b"#!/bin/python".to_vec())
        );
    }

    /// A read for the comparison alone holds no file whole. Each file here is larger than the
    /// bound, and a judged read refuses it: a Rust source, a file under `scripts/` and a
    /// script. The comparison takes the first two bytes of the first two and the script's first
    /// line, which the bound holds. A read that only spares the Rust scan refuses all three.
    #[test]
    fn a_read_for_the_comparison_alone_holds_no_file_whole() {
        let script = b"#!/bin/sh\necho more\n";
        for (path, body, held) in [
            ("src/x.rs", &[b'a'; 17][..], &b"aa"[..]),
            ("scripts/x", &[b'a'; 17], b"aa"),
            ("tools/run", script, b"#!/bin/sh\n"),
        ] {
            let refused = replied(path, body, 16).expect_err("the judged read is refused");
            assert!(
                refused.contains("the whole of the file"),
                "{path}: {refused}"
            );
            assert_eq!(
                replied_as(path, body, 16, false),
                Ok(held.to_vec()),
                "{path}"
            );
        }
    }

    fn committed(records: &[(&str, &str)]) -> Result<Vec<String>, String> {
        let id = "a".repeat(40);
        let record = |(kind, path): &(&str, &str)| {
            let mode = match *kind {
                "tree" => "040000",
                "commit" => "160000",
                _ => "100644",
            };
            format!("{mode} {kind} {id}\t{path}\0")
        };
        let listing: String = records.iter().map(record).collect();
        let listed = entries(listing.as_bytes(), Tree::Commit(&id))?;
        let path = |(path, _): (Vec<u8>, _)| String::from_utf8_lossy(&path).into_owned();
        Ok(listed.into_iter().map(path).collect())
    }

    #[test]
    fn a_commit_s_record_below_a_directory_follows_that_directory_s_record() {
        for refused in [
            &[("blob", "src"), ("blob", "src/a.rs")][..],
            &[("blob", "src/a.rs")],
            &[("tree", "a"), ("blob", "a/b/c")],
            &[("tree", "a"), ("blob", "a/b"), ("blob", "c/d")],
            &[
                ("tree", "a"),
                ("tree", "a/b"),
                ("blob", "a/b/c"),
                ("tree", "a/d/e"),
            ],
            &[("tree", "a"), ("blob", "ab/c")],
            &[("blob", "a/x"), ("tree", "a")],
        ] {
            let sentence = committed(refused).expect_err("the record is refused");
            assert!(
                sentence.contains("repeats a path or breaks Git's order"),
                "{refused:?}: {sentence}"
            );
        }
        let nested = [
            ("blob", "a-b"),
            ("tree", "a"),
            ("tree", "a/b"),
            ("blob", "a/b/c"),
            ("blob", "a/d"),
            ("blob", "e"),
        ];
        assert_eq!(
            committed(&nested),
            Ok(["a-b", "a/b/c", "a/d", "e"].map(str::to_owned).to_vec())
        );
    }

    #[test]
    fn a_commit_s_directory_at_a_file_s_path_is_refused() {
        for refused in [
            &[("blob", "src"), ("tree", "src"), ("blob", "src/a.rs")][..],
            &[
                ("blob", "src"),
                ("blob", "src-x"),
                ("tree", "src-y"),
                ("blob", "src-y/z"),
                ("blob", "src.rs"),
                ("tree", "src"),
                ("blob", "src/a.rs"),
            ],
            &[("tree", "a"), ("blob", "a/b"), ("tree", "a/b")],
        ] {
            let sentence = committed(refused).expect_err("the directory is refused");
            assert!(
                sentence.contains("repeats a path or breaks Git's order"),
                "{refused:?}: {sentence}"
            );
        }
        let apart = [
            ("blob", "src-x"),
            ("blob", "src.rs"),
            ("tree", "src"),
            ("blob", "src/a.rs"),
        ];
        let files = ["src-x", "src.rs", "src/a.rs"].map(str::to_owned);
        assert_eq!(committed(&apart), Ok(files.to_vec()));
    }

    #[test]
    fn a_commit_s_directories_ascend_with_a_slash_behind_them_and_are_left_out() {
        let ordered = [
            ("blob", "a-b"),
            ("blob", "a.b"),
            ("tree", "a"),
            ("blob", "a/x"),
            ("blob", "a0"),
            ("tree", "b"),
            ("tree", "b/c"),
            ("blob", "b/c/d"),
        ];
        let files = ["a-b", "a.b", "a/x", "a0", "b/c/d"].map(str::to_owned);
        assert_eq!(committed(&ordered), Ok(files.to_vec()));
        for refused in [
            &[
                ("tree", "src"),
                ("blob", "src/a.rs"),
                ("tree", "src"),
                ("blob", "src/b.rs"),
            ][..],
            &[("tree", "src"), ("tree", "src"), ("blob", "src/b.rs")],
            &[("tree", "b"), ("tree", "a")],
            &[("tree", "a"), ("blob", "a.b")],
        ] {
            let sentence = committed(refused).expect_err("the order is refused");
            assert!(
                sentence.contains("repeats a path or breaks Git's order"),
                "{refused:?}: {sentence}"
            );
        }
        let staged = format!("040000 {} 0\tsrc\0", "a".repeat(40));
        let form = Err("a record has another form".to_owned());
        assert_eq!(entries(staged.as_bytes(), Tree::Staged), form);
    }

    fn staged(stages: &[(u8, char)]) -> Result<Vec<Option<Vec<u8>>>, String> {
        let record = |(stage, digit): &(u8, char)| {
            let id: String = std::iter::repeat_n(*digit, 40).collect();
            format!("100644 {id} {stage}\tnotes.txt\0")
        };
        let listing: String = stages.iter().map(record).collect();
        let listed = entries(listing.as_bytes(), Tree::Staged)?;
        Ok(listed.into_iter().map(|(_, id)| id).collect())
    }

    fn indexed(records: &[(u8, &str)]) -> Result<Vec<String>, String> {
        let id = "a".repeat(40);
        let record = |(stage, path): &(u8, &str)| format!("100644 {id} {stage}\t{path}\0");
        let listing: String = records.iter().map(record).collect();
        let listed = entries(listing.as_bytes(), Tree::Staged)?;
        let path = |(path, _): (Vec<u8>, _)| String::from_utf8_lossy(&path).into_owned();
        Ok(listed.into_iter().map(path).collect())
    }

    #[test]
    fn a_record_at_stage_0_below_the_path_of_a_file_at_stage_0_is_refused() {
        let order = "repeats a path or breaks Git's order";
        for (refused, named) in [
            (&[("blob", "a"), ("tree", "a"), ("blob", "a/x")][..], "a"),
            (&[("blob", "a"), ("blob", "a/x")], "a/x"),
            (&[("commit", "a"), ("tree", "a"), ("blob", "a/x")], "a"),
            (
                &[
                    ("blob", "a"),
                    ("blob", "a-b"),
                    ("blob", "a.b"),
                    ("tree", "a"),
                    ("blob", "a/x"),
                ],
                "a",
            ),
            (
                &[
                    ("tree", "b"),
                    ("blob", "b/c"),
                    ("blob", "b/c.d"),
                    ("tree", "b/c"),
                    ("blob", "b/c/d"),
                ],
                "b/c",
            ),
        ] {
            let sentence = committed(refused).expect_err("the tree is refused");
            let expected = format!("the record of the path {named} {order}");
            assert_eq!(sentence, expected, "{refused:?}");
        }
        let beside = [
            ("blob", "a"),
            ("blob", "a-b"),
            ("tree", "a-b.d"),
            ("blob", "a-b.d/x"),
            ("blob", "a.b"),
            ("blob", "a0"),
        ];
        let files = ["a", "a-b", "a-b.d/x", "a.b", "a0"].map(str::to_owned);
        assert_eq!(committed(&beside), Ok(files.to_vec()));
        let sentence = indexed(&[(0, "a"), (0, "a/x")]).expect_err("the index is refused");
        assert_eq!(sentence, format!("the record of the path a/x {order}"));
        for unmerged in [
            &[(2, "a"), (0, "a/x")][..],
            &[(0, "a"), (3, "a/x")],
            &[(1, "a"), (3, "a"), (2, "a/x")],
        ] {
            let both = ["a", "a/x"].map(str::to_owned);
            assert_eq!(indexed(unmerged), Ok(both.to_vec()), "{unmerged:?}");
        }
    }

    #[test]
    fn a_record_of_a_commit_stands_directly_in_the_directory_listed_last_above_it() {
        let order = "repeats a path or breaks Git's order";
        for (refused, named) in [
            (&[("blob", "src/a.rs")][..], "src/a.rs"),
            (&[("tree", "src"), ("blob", "src/sub/a.rs")], "src/sub/a.rs"),
            (&[("tree", "a"), ("blob", "a/x"), ("blob", "b/y")], "b/y"),
            (&[("tree", "a"), ("blob", "a/x"), ("blob", "a0/y")], "a0/y"),
            (&[("tree", "a/b"), ("blob", "a/b/c")], "a/b"),
        ] {
            let sentence = committed(refused).expect_err("the listing is refused");
            let expected = format!("the record of the path {named} {order}");
            assert_eq!(sentence, expected, "{refused:?}");
        }
        let nested = ["src/a.rs", "src/sub/b.rs"].map(str::to_owned);
        let staged = indexed(&[(0, "src/a.rs"), (0, "src/sub/b.rs")]);
        assert_eq!(staged, Ok(nested.to_vec()));
    }

    #[test]
    fn an_unmerged_path_is_kept_at_stage_2_else_3_else_1_and_its_stages_ascend() {
        let kept = |digit: u8| Ok(vec![Some(vec![digit; 40])]);
        assert_eq!(staged(&[(1, 'a'), (2, 'b'), (3, 'c')]), kept(b'b'));
        assert_eq!(staged(&[(2, 'b'), (3, 'c')]), kept(b'b'));
        assert_eq!(staged(&[(1, 'a'), (3, 'c')]), kept(b'c'));
        for stages in [
            &[(2, 'b'), (3, 'c'), (3, 'd')][..],
            &[(0, 'a'), (0, 'b')],
            &[(0, 'a'), (2, 'b')],
            &[(3, 'c'), (2, 'b')],
            &[(1, 'a'), (1, 'b')],
        ] {
            let refused = staged(stages).expect_err("the order is refused");
            assert!(
                refused.contains("repeats a path or breaks Git's order"),
                "{stages:?}"
            );
        }
    }

    #[test]
    fn a_record_of_more_fields_or_of_a_path_with_an_empty_or_dot_component_is_refused() {
        let id = "a".repeat(40);
        let form = Err("a record has another form".to_owned());
        for path in [
            "./scripts/x",
            "scripts//x",
            "/scripts/x",
            "scripts/x/",
            "a/../x",
            "..",
        ] {
            let staged = format!("100644 {id} 0\t{path}\0");
            assert_eq!(entries(staged.as_bytes(), Tree::Staged), form, "{path}");
            let listed = format!("100644 blob {id}\t{path}\0");
            assert_eq!(
                entries(listed.as_bytes(), Tree::Commit(&id)),
                form,
                "{path}"
            );
        }
        let spaced = format!("100644 {id} 0 \tx\0");
        assert_eq!(entries(spaced.as_bytes(), Tree::Staged), form);
        let dotted = format!("100644 {id} 0\t.github/a..b/...\0");
        assert_eq!(
            entries(dotted.as_bytes(), Tree::Staged).map(|listed| listed.len()),
            Ok(1)
        );
        let named = "b".repeat(64);
        let listed = format!("100644 blob {id}\tx\0");
        let refused = entries(listed.as_bytes(), Tree::Commit(&named)).expect_err("the width");
        assert!(
            refused.contains("so Git read it as another name"),
            "{refused}"
        );
    }

    #[test]
    fn an_error_line_past_the_kept_bytes_of_standard_error_is_kept() {
        let noise = [vec![b'h'; 65_533], b"\nerror: lost\nmore\n".to_vec()].concat();
        let kept = super::said(Cursor::new(noise)).expect("the stream reads");
        assert_eq!(super::reported(&kept).as_deref(), Some("error: lost"));
        assert_eq!(kept.len(), 65_536 + 1 + 12);
    }

    /// The count of a port list's rows is reserved with a refusal, so `faults`, which charges
    /// it to no room, still has a cause to give. The tree here holds a Python file and a list
    /// of one row, and the thread's allocator refuses the count's one reserve, 32 slots of five
    /// words: `faults` gives the cause. A wrapper that takes the refusal for no line gives an
    /// empty list, which reads as a tree that passes. With no limit the same call gives the
    /// file's line and the line of the row that no line takes.
    #[test]
    fn a_refused_reserve_for_the_count_of_rows_gives_a_cause_and_no_empty_list() {
        use super::super::rule::{Finding, Spent, faults};

        let found = [Finding::Named(b"tools/new.py".to_vec())];
        let left = [("a.sh", "python3 x")];
        let limit = 32 * 5 * size_of::<usize>() - 1;
        let refused = crate::heap::limited(limit, || faults(&found, &left));
        assert_eq!(refused, Err(Spent::Listed));
        assert_eq!(faults(&found, &left).map(|lines| lines.len()), Ok(2));
    }

    /// Both bounded reads of a child's output stand behind reservations that can fail. The first
    /// stream here holds 65,536 bytes, and the thread's allocator refuses a request above
    /// 65,535: `ceiled` asks for the 65,536 bytes of its first read, and `capped` for its cap
    /// of 65,535 bytes and one more. Each gives an error of the kind `OutOfMemory`, and with no
    /// limit each gives the stream's bytes. `capped` asks for that room ahead of its first read, so
    /// it gives the error for a stream of one byte as well, where a read that turns to the growing
    /// one behind a refused reservation gives the byte. `ceiled` reserves again as its output
    /// grows. Under a limit of 65,536 bytes it returns a stream of that length, and a stream of one
    /// byte more, which takes a second and larger request, gives an error of the same kind. It
    /// gives that error also where its cap is 65,536 bytes, so that the first piece fills the cap
    /// and the one byte behind it, by which `held_within` tells a listing above the cap, is refused,
    /// and where its cap is 65,538 bytes, which the refused byte would not fill. A stream of 65,536
    /// bytes is returned also where that is its cap: the piece fills the cap, and no byte stands
    /// behind it. The 65,537 bytes under the cap of 65,536 come once more in pieces of 32,768,
    /// 32,768 and 1, as a pipe may give them, and the error is the same. The case holds that kind
    /// and no word of the sentence that `held_within` writes from the error. A read that takes a
    /// refusal for the end of the stream, at every piece or only where it holds its cap already,
    /// gives an empty listing, which reads as a tree with no entry, or the first 65,536 bytes of a
    /// longer one. A read that takes a piece shorter than it has room for as the end of the stream
    /// gives the first 32,768. A read that asks for the room of one byte more as soon as it holds
    /// its cap refuses a listing whose length is the cap. A read that reserves by an allocation
    /// that aborts, for its first piece, for a later one or for each piece that ends below its
    /// cap, ends the test executable.
    #[test]
    fn a_refused_reservation_for_a_child_s_output_is_an_error_under_both_bounds() {
        use std::io::Read;

        use super::{capped, ceiled};

        let stream = vec![b'a'; 65_536];
        let read = || [ceiled(&stream[..], 65_535), capped(&stream[..], 65_535)];
        let refused = crate::heap::limited(65_535, read);
        let kinds = refused.map(|held| held.map_err(|error| error.kind()));
        let memory = io::ErrorKind::OutOfMemory;
        assert_eq!(kinds, [Err(memory), Err(memory)]);
        let short = crate::heap::limited(65_535, || capped(&stream[..1], 65_535));
        assert_eq!(short.map_err(|error| error.kind()), Err(memory));
        for held in read() {
            assert!(held.expect("the memory is given") == stream);
        }
        let longer = vec![b'a'; 65_537];
        let rows = [
            (65_536, 65_537),
            (65_537, 65_537),
            (65_537, 65_536),
            (65_536, 65_536),
            (65_537, 65_538),
        ];
        let grown = || rows.map(|(length, most)| ceiled(&longer[..length], most));
        let lengths = crate::heap::limited(65_536, grown)
            .map(|held| held.map(|bytes| bytes.len()).map_err(|error| error.kind()));
        let (all, none) = (Ok(65_536), Err(memory));
        assert_eq!(lengths, [all, none, none, all, none]);
        let pieces = longer[..32_768].chain(&longer[32_768..65_536]);
        let pieces = pieces.chain(&longer[65_536..]);
        let held = crate::heap::limited(65_536, || ceiled(pieces, 65_536));
        let length = held.map(|bytes| bytes.len()).map_err(|error| error.kind());
        assert_eq!(length, none);
        assert!(ceiled(&longer[..], 65_537).expect("the memory is given") == longer);
    }

    /// The copy of a line that the second read of a first parent's file gives stands behind a
    /// reservation that can fail. The Git of this case is a text of `sh` for each of the three
    /// commands of the read. The listing holds one Rust source, and the batch answers with a
    /// source whose one line starts the interpreter through a constant and holds an `exec` of
    /// it in a literal, so the read gives a finding of the class on a program's name and the
    /// file is read a second time. The second read answers with the same source and a comment
    /// of 4,096 letters behind that line, so the line of the second read is longer than every
    /// other request of the thread: its lists ask for 32 slots at the most, the widest of
    /// them six words a slot. Under a limit of one byte less than that line the copy is
    /// refused and the count ends with the sentence of a commit's lists; with no limit it
    /// gives the line. A count that copies the line by an allocation that aborts ends the
    /// test executable at the refused request.
    #[test]
    fn a_refused_copy_of_a_line_of_the_second_read_is_the_cause_of_a_commit_s_lists() {
        use std::process::{Command, Stdio};

        use super::super::rule::Spent;
        use super::{PARENT_LISTING, full, started_of};

        let id = "a".repeat(40);
        let call = "    Command::new(RUNNER).arg(\"exec python3 run\");";
        let head = format!("const RUNNER: &str = \"python3\";\nfn run() {{\n{call}");
        // Each text writes one answer: the listing's two records, the batch's one reply, whose
        // size counts the three bytes that close the source, and the second read's source.
        let start = |args: &[&str], piped: bool| {
            let text = match args {
                ["ls-tree", ..] => {
                    r#"printf '040000 tree %s\tsrc\0' "$ID"; printf '100644 blob %s\tsrc/run.rs\0' "$ID""#
                }
                ["cat-file", "--batch"] => {
                    r#"read -r id; printf '%s blob %s\n%s\n}\n\n' "$id" "$((${#HEAD} + 3))" "$HEAD""#
                }
                _ => {
                    r#"printf '%s // ' "$HEAD"; head -c 4096 /dev/zero | tr '\000' x; printf '\n}\n'"#
                }
            };
            let mut child = Command::new("/bin/sh");
            child.args(["-c", text]).env_clear();
            child.env("PATH", "/usr/bin:/bin").env("ID", &id);
            child.env("HEAD", &head);
            child.stdin(if piped { Stdio::piped() } else { Stdio::null() });
            child.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        };
        let read = |limit: usize| {
            let paths = [b"src/run.rs".as_slice()];
            let tree = Tree::Commit(&id);
            let mut spare = usize::MAX;
            crate::heap::limited(limit, || {
                started_of(&start, tree, &paths, PARENT_LISTING, &mut spare)
            })
        };
        let long = format!("{call} // {}", "x".repeat(4096));
        assert_eq!(read(long.len() - 1), Err(full(Spent::Listed)));
        let line = (b"src/run.rs".to_vec(), long.into_bytes());
        assert_eq!(read(usize::MAX), Ok(vec![line]));
    }
}
